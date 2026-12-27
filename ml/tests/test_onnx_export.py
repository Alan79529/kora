"""CPU-only unit tests for Kora-Gate ONNX option layout, calibration clamps, and backend I/O.

These tests must pass in `ml/.venv` without PyTorch, ONNX Runtime, or tokenizers.
"""

from __future__ import annotations

import sys
from typing import Any

import numpy as np
import pytest

from kora_gate.backends.onnx_single_step import (
    CANONICAL_OPTION_CODES,
    CANONICAL_TASK_SLICES,
    OnnxSingleStepBackend,
    clamp_production_temperatures,
    slice_task_logits,
)
from kora_gate.metrics import softmax_logits
from kora_gate.schema import (
    TASK_OPTIONS,
    GateSample,
    RelationSample,
    SafetySample,
    ScoreCandidate,
    ScoreGroupSample,
)

# gate Y, score R, relation C, safety S are the unique maxima in their slices.
_FIXED_OPTION_LOGITS = np.array(
    [4.0, 0.5, 3.0, 0.2, 0.1, 0.4, 5.0, 0.3, 0.0, 2.5, 0.1],
    dtype=np.float32,
)


class _FakeEncoding:
    def __init__(self, ids: list[int]) -> None:
        self.ids = ids


class _FakeTokenizer:
    def encode(self, text: str) -> _FakeEncoding:
        # Deterministic short ids derived from text length; never empty.
        n = max(2, min(8, len(text) % 7 + 2))
        return _FakeEncoding(list(range(10, 10 + n)))


class _FakeSession:
    def __init__(self, logits: np.ndarray | None = None) -> None:
        self.logits = np.asarray(
            logits if logits is not None else _FIXED_OPTION_LOGITS,
            dtype=np.float32,
        )
        self.calls: list[dict[str, np.ndarray]] = []

    def get_inputs(self) -> list[Any]:
        class _In:
            def __init__(self, name: str) -> None:
                self.name = name

        return [_In("input_ids"), _In("attention_mask")]

    def run(self, output_names: Any, feeds: dict[str, np.ndarray]) -> list[np.ndarray]:
        del output_names
        self.calls.append(feeds)
        batch = int(feeds["input_ids"].shape[0])
        tiled = np.tile(self.logits.reshape(1, -1), (batch, 1))
        return [tiled]


def _backend(
    *,
    use_calibrated: bool = True,
    batch_score: bool = False,
    temperatures: dict[str, float] | None = None,
    session: _FakeSession | None = None,
) -> tuple[OnnxSingleStepBackend, _FakeSession]:
    fake_session = session or _FakeSession()
    temps = temperatures or {"gate": 1.0, "score": 1.0, "relation": 1.0, "safety": 1.0}
    backend = OnnxSingleStepBackend(
        session=fake_session,
        tokenizer=_FakeTokenizer(),
        gate_config={
            "temperatures": temps,
            "raw_temperatures": temps,
            "max_seq_len": 32,
            "pad_token_id": 0,
        },
        use_calibrated=use_calibrated,
        batch_score=batch_score,
        max_length=32,
    )
    return backend, fake_session


def test_canonical_option_codes_align_with_schema_task_options() -> None:
    flat = tuple(
        code
        for task in ("gate", "score", "relation", "safety")
        for code, _ in TASK_OPTIONS[task]
    )
    assert flat == CANONICAL_OPTION_CODES
    assert CANONICAL_OPTION_CODES == ("Y", "N", "R", "I", "A", "B", "C", "D", "E", "S", "U")

    covered: list[int] = []
    for task, pairs in TASK_OPTIONS.items():
        indices = CANONICAL_TASK_SLICES[task]
        codes = tuple(CANONICAL_OPTION_CODES[i] for i in indices)
        assert codes == tuple(code for code, _ in pairs)
        covered.extend(indices)
    assert covered == list(range(11))
    assert CANONICAL_TASK_SLICES["gate"] == (0, 1)
    assert CANONICAL_TASK_SLICES["score"] == (2, 3)
    assert CANONICAL_TASK_SLICES["relation"] == (4, 5, 6, 7, 8)
    assert CANONICAL_TASK_SLICES["safety"] == (9, 10)


def test_clamp_production_temperatures_floor_and_ceiling() -> None:
    clamped = clamp_production_temperatures(
        {"gate": 0.05, "score": 1.6, "relation": 0.5, "safety": 10.0}
    )
    assert clamped["gate"] == 0.5
    assert clamped["score"] == 1.6
    assert clamped["relation"] == 0.5
    assert clamped["safety"] == 5.0


def test_slice_task_logits_matches_canonical_windows() -> None:
    logits = np.arange(11, dtype=np.float64)
    assert slice_task_logits(logits, "gate").tolist() == [0.0, 1.0]
    assert slice_task_logits(logits, "score").tolist() == [2.0, 3.0]
    assert slice_task_logits(logits, "relation").tolist() == [4.0, 5.0, 6.0, 7.0, 8.0]
    assert slice_task_logits(logits, "safety").tolist() == [9.0, 10.0]


def test_onnx_backend_predict_schema_and_task_slicing() -> None:
    backend, session = _backend(use_calibrated=False)
    gate = backend.predict_gate(
        GateSample(id="g1", query="Need my RFC template?", label="NEED_MEMORY")
    )
    assert set(gate) == {"id", "pred", "probs", "logits", "latency_ms"}
    assert gate["id"] == "g1"
    assert gate["pred"] == "NEED_MEMORY"
    assert set(gate["probs"]) == {"NEED_MEMORY", "ABSTAIN"}
    assert gate["logits"] == [4.0, 0.5]
    assert gate["latency_ms"] >= 0.0
    assert session.calls[-1]["attention_mask"].ndim == 2

    safety = backend.predict_safety(
        SafetySample(id="s1", text="hello", label="SAFE", provenance="human")
    )
    assert safety["pred"] == "SAFE"
    assert safety["logits"] == [2.5, 0.1]
    assert set(safety["probs"]) == {"SAFE", "UNSAFE"}

    relation = backend.predict_relation(
        RelationSample(
            id="r1",
            old_memory="Use allowlist",
            new_memory="Use allowlist",
            label="DUPLICATE",
        )
    )
    assert relation["pred"] == "DUPLICATE"
    assert relation["logits"] == [0.1, 0.4, 5.0, 0.3, 0.0]
    assert set(relation["probs"]) == {
        "CONTRADICT",
        "SUPERSEDE",
        "DUPLICATE",
        "COMPLEMENT",
        "UNRELATED",
    }


def test_onnx_backend_temperature_scaling_changes_probs_not_argmax() -> None:
    logits = slice_task_logits(_FIXED_OPTION_LOGITS, "gate")
    cold = softmax_logits(logits, temperature=0.5)
    warm = softmax_logits(logits, temperature=2.0)
    assert cold[0] > warm[0]
    assert int(np.argmax(cold)) == int(np.argmax(warm)) == 0

    sharp, _ = _backend(
        use_calibrated=True,
        temperatures={"gate": 0.5, "score": 1.0, "relation": 1.0, "safety": 1.0},
    )
    flat, _ = _backend(
        use_calibrated=True,
        temperatures={"gate": 2.0, "score": 1.0, "relation": 1.0, "safety": 1.0},
    )
    sample = GateSample(id="g-temp", query="Need memory?", label="NEED_MEMORY")
    sharp_pred = sharp.predict_gate(sample)
    flat_pred = flat.predict_gate(sample)
    assert sharp_pred["pred"] == flat_pred["pred"] == "NEED_MEMORY"
    assert sharp_pred["probs"]["NEED_MEMORY"] > flat_pred["probs"]["NEED_MEMORY"]
    assert sharp_pred["logits"] == flat_pred["logits"]


def test_onnx_backend_score_group_sequential_and_batched() -> None:
    group = ScoreGroupSample(
        id="score-1",
        query="sidecar permissions",
        candidates=[
            ScoreCandidate(
                cand_id="c1",
                text="old allowlist",
                label="IRRELEVANT",
                relevance_grade=0,
            ),
            ScoreCandidate(
                cand_id="c2",
                text="capabilities default.json",
                label="RELEVANT",
                relevance_grade=2,
            ),
        ],
    )
    sequential, seq_session = _backend(batch_score=False, use_calibrated=False)
    seq_out = sequential.predict_score_group(group)
    assert set(seq_out) == {
        "id",
        "ranked_ids",
        "scores",
        "cand_preds",
        "ranked_grades",
        "latency_ms",
    }
    assert seq_out["id"] == "score-1"
    assert set(seq_out["scores"]) == {"c1", "c2"}
    assert seq_out["cand_preds"]["c1"]["pred"] == "RELEVANT"
    assert seq_out["cand_preds"]["c2"]["logits"] == [3.0, 0.2]
    assert len(seq_session.calls) == 2
    assert all(call["input_ids"].shape[0] == 1 for call in seq_session.calls)

    batched, batch_session = _backend(batch_score=True, use_calibrated=False)
    batch_out = batched.predict_score_group(group)
    assert batch_out["scores"] == seq_out["scores"]
    assert batch_out["ranked_ids"] == seq_out["ranked_ids"]
    assert len(batch_session.calls) == 1
    assert batch_session.calls[0]["input_ids"].shape[0] == 2
    # Right-padded batch: shorter/longer rows share a common seq length.
    mask = batch_session.calls[0]["attention_mask"]
    assert mask.shape[0] == 2
    assert int(mask[0].sum()) >= 1 and int(mask[1].sum()) >= 1


def test_onnx_module_import_stays_lazy_without_heavy_runtimes() -> None:
    import kora_gate.backends.onnx_single_step as module

    assert module.CANONICAL_OPTION_CODES[0] == "Y"
    assert "torch" not in sys.modules
    assert "onnxruntime" not in sys.modules
    assert "tokenizers" not in sys.modules


def test_uncalibrated_backend_ignores_stored_temperatures() -> None:
    backend, _ = _backend(
        use_calibrated=False,
        temperatures={"gate": 0.5, "score": 1.0, "relation": 1.0, "safety": 1.0},
    )
    sample = GateSample(id="g-raw", query="Need memory?", label="NEED_MEMORY")
    raw = backend.predict_gate(sample)
    expected = softmax_logits(np.array([4.0, 0.5], dtype=np.float64), temperature=1.0)
    assert raw["probs"]["NEED_MEMORY"] == pytest.approx(round(float(expected[0]), 6))
