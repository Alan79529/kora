"""Unit tests for Kora-Gate training math, collators, configs, and calibration I/O.

These tests must pass without PyTorch installed in `ml/.venv`.
"""

from __future__ import annotations

import json
import math
from pathlib import Path

import numpy as np
import pytest

from kora_gate.schema import TASK_OPTIONS
from kora_gate.train.config import load_train_config
from kora_gate.train.dpo_rerank import compute_pairwise_dpo_loss
from kora_gate.train.sft_single_step import (
    apply_option_mask,
    collate_single_step,
    compute_single_step_loss,
    last_non_pad_positions,
    pad_option_slots,
    pad_target_distributions,
    resolve_option_token_ids,
    save_calibration,
    serialize_calibration,
    smoothed_target_distribution,
)

ML_DIR = Path(__file__).resolve().parents[1]
CONFIGS = {
    "exp01": ML_DIR / "configs" / "exp01_qwen06b_sft_hard.yaml",
    "exp02": ML_DIR / "configs" / "exp02_qwen06b_sft_soft_cal.yaml",
    "exp03": ML_DIR / "configs" / "exp03_qwen06b_hardneg_dpo.yaml",
    "exp05": ML_DIR / "configs" / "exp05_bge_reranker_multitask.yaml",
}


class _FakeTokenizer:
    """Minimal tokenizer that maps ASCII option codes to unique single IDs."""

    def __init__(self) -> None:
        codes = ["Y", "N", "R", "I", "A", "B", "C", "D", "E", "S", "U"]
        self._table = {code: idx + 10 for idx, code in enumerate(codes)}
        self._table.update({f" {code}": idx + 10 for idx, code in enumerate(codes)})

    def encode(self, text: str, add_special_tokens: bool = False) -> list[int]:
        del add_special_tokens
        if text in self._table:
            return [self._table[text]]
        return [1, 2]


def test_train_config_yaml_loading_for_all_four_experiments() -> None:
    expected_tracks = {
        "exp01": "causal_single_step",
        "exp02": "causal_single_step",
        "exp03": "causal_dpo",
        "exp05": "cross_encoder",
    }
    loaded = {key: load_train_config(path) for key, path in CONFIGS.items()}
    for key, cfg in loaded.items():
        assert cfg.track == expected_tracks[key]
        assert cfg.train_jsonl.endswith("train.jsonl")
        assert cfg.cal_val_jsonl.endswith("cal_val.jsonl")
        assert cfg.bench_dir.endswith("kora_devbench_v1")
        assert cfg.lora_targets
        assert cfg.epochs >= 1
        assert cfg.batch_size >= 1

    assert loaded["exp01"].base_model == "Qwen/Qwen3-0.6B"
    assert loaded["exp01"].label_smoothing == 0.0
    assert loaded["exp01"].brier_weight == 0.0
    assert loaded["exp02"].label_smoothing > 0.0
    assert loaded["exp02"].brier_weight > 0.0
    assert loaded["exp03"].dpo_jsonl is not None
    assert loaded["exp03"].init_adapter_path is not None
    assert loaded["exp03"].dpo_beta > 0.0
    assert loaded["exp05"].base_model == "BAAI/bge-reranker-v2-m3"
    assert loaded["exp05"].track == "cross_encoder"


def test_resolve_option_token_ids_and_option_mask_padding() -> None:
    resolved = resolve_option_token_ids(_FakeTokenizer())
    assert [code for code, _ in resolved["gate"]] == ["Y", "N"]
    assert [code for code, _ in resolved["relation"]] == ["A", "B", "C", "D", "E"]
    assert all(len(pairs) == len(TASK_OPTIONS[task]) for task, pairs in resolved.items())

    option_ids, mask = pad_option_slots(
        [
            [resolved["gate"][0][1], resolved["gate"][1][1]],
            [tok for _code, tok in resolved["relation"]],
        ],
        max_options=5,
    )
    assert option_ids.shape == (2, 5)
    assert mask[0].tolist() == [1.0, 1.0, 0.0, 0.0, 0.0]
    assert mask[1].tolist() == [1.0, 1.0, 1.0, 1.0, 1.0]
    assert option_ids[0, 2] == 0

    logits = np.array(
        [
            [2.0, 0.5, 9.0, 9.0, 9.0],
            [0.1, 0.2, 0.3, 1.4, 0.0],
        ],
        dtype=np.float64,
    )
    masked = apply_option_mask(logits, mask)
    assert np.isneginf(masked[0, 2:]).all()
    assert masked[0, 0] == 2.0
    assert np.isfinite(masked[1]).all()

    attn = np.array(
        [
            [1, 1, 1, 0, 0],
            [1, 1, 1, 1, 1],
        ],
        dtype=np.int64,
    )
    assert last_non_pad_positions(attn).tolist() == [2, 4]


def test_collator_pads_mixed_task_batch() -> None:
    batch = [
        {
            "id": "g1",
            "task": "gate",
            "label": "NEED_MEMORY",
            "input_ids": [5, 6, 7],
            "attention_mask": [1, 1, 1],
            "option_ids": [10, 11],
            "target_idx": 0,
            "target_dist": [1.0, 0.0],
        },
        {
            "id": "r1",
            "task": "relation",
            "label": "SUPERSEDE",
            "input_ids": [8, 9],
            "attention_mask": [1, 1],
            "option_ids": [20, 21, 22, 23, 24],
            "target_idx": 1,
            "target_dist": [0.0, 1.0, 0.0, 0.0, 0.0],
        },
    ]
    collated = collate_single_step(batch, pad_token_id=0, max_options=5)
    assert collated["input_ids"].shape == (2, 3)
    assert collated["attention_mask"][1].tolist() == [1, 1, 0]
    assert collated["last_pos"].tolist() == [2, 1]
    assert collated["option_mask"][0].tolist() == [1.0, 1.0, 0.0, 0.0, 0.0]
    assert collated["target_dist"][0].tolist() == [1.0, 0.0, 0.0, 0.0, 0.0]
    padded = pad_target_distributions([[0.2, 0.8], [0.1, 0.2, 0.3, 0.4, 0.0]])
    assert padded.shape == (2, 5)
    assert padded[0, 2] == 0.0


def test_label_smoothed_soft_target_and_brier_loss_math() -> None:
    hard = smoothed_target_distribution(2, 0, label_smoothing=0.0)
    assert hard.tolist() == [1.0, 0.0]
    smooth = smoothed_target_distribution(2, 0, label_smoothing=0.1)
    assert smooth[0] == pytest.approx(0.95)
    assert smooth[1] == pytest.approx(0.05)
    teacher = smoothed_target_distribution(2, 1, teacher_probs=[0.2, 0.8])
    assert teacher[1] == pytest.approx(0.8)

    logits = np.array([[4.0, 0.0]], dtype=np.float64)
    hard_loss = compute_single_step_loss(logits, [0], label_smoothing=0.0, brier_weight=0.0)
    # softmax([4, 0]) ≈ [0.9820, 0.0180], CE ≈ 0.01815
    assert hard_loss == pytest.approx(0.0181499279, rel=1e-5)

    dist = np.array([[0.95, 0.05]], dtype=np.float64)
    soft_ce = compute_single_step_loss(
        logits,
        [0],
        dist,
        label_smoothing=0.1,
        brier_weight=0.0,
    )
    probs = np.exp(logits - logits.max())
    probs = probs / probs.sum()
    expected_ce = float(-np.sum(dist * np.log(probs)))
    expected_brier = float(np.sum((probs - dist) ** 2))
    assert soft_ce == pytest.approx(expected_ce, rel=1e-6)

    mixed = compute_single_step_loss(
        logits,
        [0],
        dist,
        label_smoothing=0.1,
        brier_weight=0.15,
    )
    expected_mixed = 0.85 * expected_ce + 0.15 * expected_brier
    assert mixed == pytest.approx(expected_mixed, rel=1e-6)

    # Perfect confident match has near-zero Brier; a uniform miss does not.
    perfect_logits = np.array([[20.0, -20.0]], dtype=np.float64)
    perfect = compute_single_step_loss(
        perfect_logits,
        [0],
        np.array([[1.0, 0.0]]),
        brier_weight=1.0,
    )
    assert perfect < 1e-6

    masked_logits = np.array([[3.0, 0.0, 50.0, 50.0, 50.0]], dtype=np.float64)
    mask = np.array([[1.0, 1.0, 0.0, 0.0, 0.0]], dtype=np.float64)
    masked_loss = compute_single_step_loss(
        masked_logits,
        [0],
        option_mask=mask,
    )
    unmasked_two = compute_single_step_loss(np.array([[3.0, 0.0]]), [0])
    assert masked_loss == pytest.approx(unmasked_two, rel=1e-6)


def test_dpo_pairwise_log_odds_loss_math() -> None:
    # Identical policy and reference => logit 0 => loss = log(2).
    tied = compute_pairwise_dpo_loss(
        [math.log(0.8)],
        [math.log(0.3)],
        [math.log(0.8)],
        [math.log(0.3)],
        beta=0.1,
        margin=0.0,
    )
    assert tied == pytest.approx(math.log(2.0), rel=1e-6)

    better = compute_pairwise_dpo_loss(
        [math.log(0.9)],
        [math.log(0.2)],
        [math.log(0.6)],
        [math.log(0.4)],
        beta=1.0,
        margin=0.0,
    )
    worse = compute_pairwise_dpo_loss(
        [math.log(0.4)],
        [math.log(0.6)],
        [math.log(0.6)],
        [math.log(0.4)],
        beta=1.0,
        margin=0.0,
    )
    assert better < math.log(2.0) < worse

    pi = (math.log(0.9) - math.log(0.2)) - (math.log(0.6) - math.log(0.4))
    expected = float(np.logaddexp(0.0, -pi))
    assert better == pytest.approx(expected, rel=1e-6)

    with_margin = compute_pairwise_dpo_loss(
        [0.0],
        [0.0],
        [0.0],
        [0.0],
        beta=1.0,
        margin=0.5,
    )
    assert with_margin == pytest.approx(float(np.logaddexp(0.0, 0.5)), rel=1e-6)


def test_per_task_calibration_serialization(tmp_path: Path) -> None:
    temps = {"gate": 1.7, "score": 2.2, "relation": 1.3, "safety": 1.1}
    payload = serialize_calibration(temps)
    assert payload["T_gate"] == 1.7
    assert payload["T_score"] == 2.2
    assert payload["T_relation"] == 1.3
    assert payload["T_safety"] == 1.1
    assert payload["per_task"]["relation"] == 1.3

    path = tmp_path / "calibration.json"
    saved = save_calibration(path, temps)
    loaded = json.loads(path.read_text(encoding="utf-8"))
    assert loaded == saved
    assert loaded["T_gate"] == 1.7

    partial = serialize_calibration({"gate": 1.5})
    assert partial["T_score"] == 1.0
    assert partial["per_task"]["safety"] == 1.0
