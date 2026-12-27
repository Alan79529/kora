"""ONNX Runtime single-step backend for exported Kora-Gate graphs.

Inference uses `onnxruntime.InferenceSession` plus a `tokenizers.Tokenizer`
loaded from `tokenizer.json`. PyTorch is never imported on this path.

Heavy runtimes (`onnxruntime`, `tokenizers`, `torch`) stay behind lazy imports
so `ml/.venv` can import this module and run unit tests without those packages.
"""

from __future__ import annotations

import json
import time
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import numpy as np

from kora_gate.metrics import softmax_logits
from kora_gate.schema import (
    CODE_TO_LABEL,
    TASK_OPTIONS,
    GateSample,
    RelationSample,
    SafetySample,
    ScoreGroupSample,
    TaskType,
    format_gate_prompt,
    format_relation_prompt,
    format_safety_prompt,
    format_score_prompt,
)

CANONICAL_OPTION_CODES: tuple[str, ...] = (
    "Y",
    "N",
    "R",
    "I",
    "A",
    "B",
    "C",
    "D",
    "E",
    "S",
    "U",
)

# Inclusive index lists into the 11-element option-logit vector.
CANONICAL_TASK_SLICES: dict[TaskType, tuple[int, ...]] = {
    "gate": (0, 1),
    "score": (2, 3),
    "relation": (4, 5, 6, 7, 8),
    "safety": (9, 10),
}

TASKS: tuple[TaskType, ...] = ("gate", "score", "relation", "safety")
DEFAULT_T_MIN = 0.5
DEFAULT_T_MAX = 5.0
DEFAULT_MAX_SEQ_LEN = 768
DEFAULT_PAD_TOKEN_ID = 151643


def clamp_production_temperatures(
    temps: Mapping[str, float],
    t_min: float = DEFAULT_T_MIN,
    t_max: float = DEFAULT_T_MAX,
) -> dict[str, float]:
    """Clamp per-task temperatures into the safe production interval `[t_min, t_max]`."""
    lo = float(t_min)
    hi = float(t_max)
    if lo <= 0.0:
        raise ValueError(f"t_min must be > 0, got {t_min}")
    if hi < lo:
        raise ValueError(f"t_max must be >= t_min, got t_min={t_min}, t_max={t_max}")
    return {str(task): min(hi, max(lo, float(value))) for task, value in temps.items()}


def slice_task_logits(option_logits: np.ndarray, task: TaskType) -> np.ndarray:
    """Select the canonical option-logit slice for `task` from a `[..., 11]` vector."""
    arr = np.asarray(option_logits, dtype=np.float64)
    if arr.shape[-1] != len(CANONICAL_OPTION_CODES):
        raise ValueError(
            f"option_logits last dim must be {len(CANONICAL_OPTION_CODES)}, got {arr.shape}"
        )
    indices = list(CANONICAL_TASK_SLICES[task])
    return arr[..., indices]


def parse_temperature_map(payload: Mapping[str, Any] | None) -> dict[str, float]:
    """Read per-task temperatures from `gate_config.json` or `calibration.json`."""
    out = {task: 1.0 for task in TASKS}
    if not payload:
        return out
    nested = None
    for key in ("temperatures", "raw_temperatures", "per_task"):
        value = payload.get(key)
        if isinstance(value, Mapping):
            nested = value
            break
    for task in TASKS:
        if nested is not None and task in nested:
            out[task] = float(nested[task])
        elif f"T_{task}" in payload:
            out[task] = float(payload[f"T_{task}"])
    return out


def encode_prompt_ids(
    tokenizer: Any,
    prompt: str,
    *,
    max_length: int,
    pad_token_id: int,
) -> list[int]:
    """Encode `prompt` to token IDs, truncating to `max_length`."""
    if hasattr(tokenizer, "enable_truncation"):
        tokenizer.enable_truncation(max_length=int(max_length))
    encoded = tokenizer.encode(prompt)
    if hasattr(encoded, "ids"):
        ids = [int(x) for x in encoded.ids]
    elif isinstance(encoded, Mapping) and "input_ids" in encoded:
        ids = [int(x) for x in encoded["input_ids"]]
    else:
        ids = [int(x) for x in encoded]
    if max_length > 0:
        ids = ids[: int(max_length)]
    if not ids:
        ids = [int(pad_token_id)]
    return ids


def pad_id_batch(
    sequences: Sequence[Sequence[int]],
    *,
    pad_token_id: int,
) -> tuple[np.ndarray, np.ndarray]:
    """Right-pad a batch of token-id sequences and build the attention mask."""
    if not sequences:
        raise ValueError("sequences must be non-empty")
    max_len = max(len(seq) for seq in sequences)
    batch = len(sequences)
    input_ids = np.full((batch, max_len), int(pad_token_id), dtype=np.int64)
    attention_mask = np.zeros((batch, max_len), dtype=np.int64)
    for row, seq in enumerate(sequences):
        length = len(seq)
        if length == 0:
            input_ids[row, 0] = int(pad_token_id)
            attention_mask[row, 0] = 1
            continue
        input_ids[row, :length] = np.asarray(seq, dtype=np.int64)
        attention_mask[row, :length] = 1
    return input_ids, attention_mask


def _session_input_names(session: Any) -> tuple[str, str]:
    getter = getattr(session, "get_inputs", None)
    if not callable(getter):
        return "input_ids", "attention_mask"
    names = [str(item.name) for item in getter()]
    id_name = "input_ids" if "input_ids" in names else (names[0] if names else "input_ids")
    mask_name = (
        "attention_mask"
        if "attention_mask" in names
        else (names[1] if len(names) > 1 else "attention_mask")
    )
    return id_name, mask_name


class OnnxSingleStepBackend:
    """Zero-decode ONNX evaluator matching `SingleStepCausalBackend` outputs."""

    def __init__(
        self,
        model_dir: str | Path | None = None,
        *,
        use_calibrated: bool = True,
        providers: Sequence[str] | None = None,
        intra_op_num_threads: int = 4,
        max_length: int | None = None,
        batch_score: bool = False,
        session: Any | None = None,
        tokenizer: Any | None = None,
        gate_config: Mapping[str, Any] | None = None,
    ) -> None:
        self.use_calibrated = bool(use_calibrated)
        self.providers = (
            list(providers) if providers is not None else ["CPUExecutionProvider"]
        )
        self.intra_op_num_threads = int(intra_op_num_threads)
        self.batch_score = bool(batch_score)
        self.model_dir = Path(model_dir) if model_dir is not None else None

        config = dict(gate_config) if gate_config is not None else {}
        if not config and self.model_dir is not None:
            config_path = self.model_dir / "gate_config.json"
            if config_path.is_file():
                loaded = json.loads(config_path.read_text(encoding="utf-8"))
                if isinstance(loaded, dict):
                    config = loaded
        self.gate_config = config

        cfg_max = config.get("max_seq_len", config.get("max_length", DEFAULT_MAX_SEQ_LEN))
        self.max_length = int(max_length if max_length is not None else cfg_max)
        self.pad_token_id = int(config.get("pad_token_id", DEFAULT_PAD_TOKEN_ID))

        raw_temps = parse_temperature_map(
            {"temperatures": config["raw_temperatures"]}
            if isinstance(config.get("raw_temperatures"), Mapping)
            else config
        )
        prod_temps = parse_temperature_map(config)
        if isinstance(config.get("temperatures"), Mapping):
            prod_temps = parse_temperature_map({"temperatures": config["temperatures"]})
        elif isinstance(config.get("raw_temperatures"), Mapping):
            prod_temps = clamp_production_temperatures(raw_temps)
        self.raw_temperatures = raw_temps
        self.temperatures = (
            clamp_production_temperatures(prod_temps) if self.use_calibrated else prod_temps
        )

        if session is None:
            if self.model_dir is None:
                raise ValueError("model_dir is required when session is not provided")
            session = self._load_session(self.model_dir / "model.onnx")
        self.session = session
        self._input_id_name, self._attention_mask_name = _session_input_names(session)

        if tokenizer is None:
            if self.model_dir is None:
                raise ValueError("model_dir is required when tokenizer is not provided")
            tokenizer = self._load_tokenizer(self.model_dir / "tokenizer.json")
        self.tokenizer = tokenizer

        model_name = self.model_dir.name if self.model_dir is not None else "onnx-single-step"
        self.name = f"onnx:{model_name}"

    def _load_session(self, model_path: Path) -> Any:
        import onnxruntime as ort

        if not model_path.is_file():
            raise FileNotFoundError(f"ONNX model not found: {model_path}")
        options = ort.SessionOptions()
        options.intra_op_num_threads = self.intra_op_num_threads
        return ort.InferenceSession(
            str(model_path),
            sess_options=options,
            providers=self.providers,
        )

    def _load_tokenizer(self, tokenizer_path: Path) -> Any:
        from tokenizers import Tokenizer

        if not tokenizer_path.is_file():
            raise FileNotFoundError(f"tokenizer.json not found: {tokenizer_path}")
        tokenizer = Tokenizer.from_file(str(tokenizer_path))
        tokenizer.enable_truncation(max_length=self.max_length)
        return tokenizer

    def _task_temperature(self, task: TaskType) -> float:
        if not self.use_calibrated:
            return 1.0
        return float(self.temperatures.get(task, 1.0))

    def _encode(self, prompt: str) -> list[int]:
        return encode_prompt_ids(
            self.tokenizer,
            prompt,
            max_length=self.max_length,
            pad_token_id=self.pad_token_id,
        )

    def _infer_option_logits(self, sequences: Sequence[Sequence[int]]) -> tuple[np.ndarray, float]:
        input_ids, attention_mask = pad_id_batch(sequences, pad_token_id=self.pad_token_id)
        feeds = {
            self._input_id_name: input_ids,
            self._attention_mask_name: attention_mask,
        }
        t0 = time.perf_counter()
        outputs = self.session.run(None, feeds)
        latency_ms = (time.perf_counter() - t0) * 1000.0
        logits = np.asarray(outputs[0], dtype=np.float64)
        if logits.ndim == 1:
            logits = logits.reshape(1, -1)
        if logits.shape[-1] != len(CANONICAL_OPTION_CODES):
            raise ValueError(
                f"ONNX option_logits last dim must be {len(CANONICAL_OPTION_CODES)}, "
                f"got {logits.shape}"
            )
        return logits, latency_ms

    def _pack_task_prediction(
        self,
        task: TaskType,
        option_logits: np.ndarray,
    ) -> tuple[str, dict[str, float], list[float]]:
        task_logits = slice_task_logits(option_logits, task)
        temperature = self._task_temperature(task)
        probs_arr = softmax_logits(task_logits, temperature=temperature)
        pairs = TASK_OPTIONS[task]
        code_to_lbl = CODE_TO_LABEL[task]
        probs = {
            code_to_lbl[code]: round(float(probs_arr[i]), 6) for i, (code, _) in enumerate(pairs)
        }
        best_idx = int(np.argmax(probs_arr))
        pred = code_to_lbl[pairs[best_idx][0]]
        logits = [round(float(x), 5) for x in np.asarray(task_logits).tolist()]
        return pred, probs, logits

    def _score_prompt(
        self,
        task: TaskType,
        prompt: str,
    ) -> tuple[str, dict[str, float], list[float], float]:
        ids = self._encode(prompt)
        logits, latency_ms = self._infer_option_logits([ids])
        pred, probs, task_logits = self._pack_task_prediction(task, logits[0])
        return pred, probs, task_logits, round(latency_ms, 2)

    def predict_gate(self, sample: GateSample) -> dict[str, Any]:
        prompt = format_gate_prompt(sample.query, sample.active_space, sample.recent_turn)
        pred, probs, logits, lat = self._score_prompt("gate", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_safety(self, sample: SafetySample) -> dict[str, Any]:
        prompt = format_safety_prompt(sample.text, sample.provenance)
        pred, probs, logits, lat = self._score_prompt("safety", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_relation(self, sample: RelationSample) -> dict[str, Any]:
        prompt = format_relation_prompt(
            sample.old_memory,
            sample.new_memory,
            old_timestamp=sample.old_timestamp,
            new_timestamp=sample.new_timestamp,
        )
        pred, probs, logits, lat = self._score_prompt("relation", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def _score_candidate_record(
        self,
        option_logits: np.ndarray,
    ) -> tuple[str, dict[str, float], list[float], float]:
        pred, probs, logits = self._pack_task_prediction("score", option_logits)
        return pred, probs, logits, float(probs["RELEVANT"])

    def predict_score_group(self, group: ScoreGroupSample) -> dict[str, Any]:
        scores: dict[str, float] = {}
        cand_preds: dict[str, dict[str, Any]] = {}
        total_lat = 0.0
        prompts = [
            format_score_prompt(
                group.query,
                cand.text,
                query_timestamp=group.query_timestamp,
                candidate_timestamp=cand.timestamp,
                candidate_kind=cand.kind,
            )
            for cand in group.candidates
        ]

        if self.batch_score and prompts:
            encoded = [self._encode(prompt) for prompt in prompts]
            logits, latency_ms = self._infer_option_logits(encoded)
            total_lat = latency_ms
            for cand, row in zip(group.candidates, logits, strict=True):
                pred, probs, cand_logits, relevant = self._score_candidate_record(row)
                scores[cand.cand_id] = relevant
                cand_preds[cand.cand_id] = {"pred": pred, "probs": probs, "logits": cand_logits}
        else:
            for cand, prompt in zip(group.candidates, prompts, strict=True):
                pred, probs, cand_logits, lat = self._score_prompt("score", prompt)
                scores[cand.cand_id] = float(probs["RELEVANT"])
                cand_preds[cand.cand_id] = {"pred": pred, "probs": probs, "logits": cand_logits}
                total_lat += lat

        ranked_ids = sorted(scores, key=lambda cid: scores[cid], reverse=True)
        cand_map = {c.cand_id: c for c in group.candidates}
        ranked_grades = [cand_map[cid].relevance_grade for cid in ranked_ids]
        return {
            "id": group.id,
            "ranked_ids": ranked_ids,
            "scores": {k: round(v, 6) for k, v in scores.items()},
            "cand_preds": cand_preds,
            "ranked_grades": ranked_grades,
            "latency_ms": round(total_lat, 2),
        }
