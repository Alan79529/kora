"""Single-step System-1 SFT for causal LMs (Track B Mini-Jev).

Causal training never applies LM loss on prompt tokens. One forward pass
(`use_cache=False`) gathers logits at the last non-pad position, slices the
task's fixed ASCII option IDs, casts to float32, then applies hard CE or
label-smoothed / teacher soft-KL plus optional Brier loss.

NumPy helpers in this module are import-safe without PyTorch so local unit
tests can run in the lightweight `ml/.venv`. Real `torch` imports stay inside
training / GPU evaluation functions.
"""

from __future__ import annotations

import json
import math
import os
import random
import tarfile
from collections import defaultdict
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import numpy as np

from kora_gate.eval_runner import evaluate_backend, load_devbench, write_json
from kora_gate.metrics import (
    expected_calibration_error,
    fit_temperature,
    multiclass_classification_metrics,
    softmax_logits,
)
from kora_gate.precision import precision_label, resolve_training_precision
from kora_gate.schema import (
    LABEL_TO_CODE,
    TASK_OPTIONS,
    GateSample,
    RelationSample,
    SafetySample,
    ScoreGroupSample,
    TaskType,
)
from kora_gate.train.config import TrainConfig, resolve_ml_path

MAX_OPTIONS = 5
TASKS: tuple[TaskType, ...] = ("gate", "score", "relation", "safety")
SFT_ANCHOR_WEIGHT = 0.25


def _looks_like_torch(value: Any) -> bool:
    module = getattr(type(value), "__module__", "")
    return module.startswith("torch")


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


def set_seed(seed: int) -> None:
    random.seed(seed)
    np.random.seed(seed)


def resolve_option_token_ids(tokenizer: Any) -> dict[str, list[tuple[str, int]]]:
    """Map each task's ASCII option codes to single tokenizer IDs."""
    resolved: dict[str, list[tuple[str, int]]] = {}
    for task, pairs in TASK_OPTIONS.items():
        task_ids: list[tuple[str, int]] = []
        for code, _label in pairs:
            ids = tokenizer.encode(" " + code, add_special_tokens=False)
            if len(ids) != 1:
                ids = tokenizer.encode(code, add_special_tokens=False)
            if len(ids) != 1:
                raise ValueError(f"Option code {code!r} is not a single token: {ids}")
            task_ids.append((code, int(ids[0])))
        resolved[task] = task_ids
    return resolved


def option_count(task: str) -> int:
    return len(TASK_OPTIONS[task])  # type: ignore[index]


def label_to_index(task: str, label: str) -> int:
    code = LABEL_TO_CODE[task][label]  # type: ignore[index]
    for idx, (opt_code, _opt_label) in enumerate(TASK_OPTIONS[task]):  # type: ignore[index]
        if opt_code == code:
            return idx
    raise KeyError(f"Unknown label {label!r} for task {task!r}")


def smoothed_target_distribution(
    n_options: int,
    target_idx: int,
    *,
    label_smoothing: float = 0.0,
    teacher_probs: Sequence[float] | None = None,
) -> np.ndarray:
    """Return a length-`n_options` target distribution (hard, smoothed, or teacher)."""
    if n_options <= 0:
        raise ValueError("n_options must be positive")
    if not 0 <= target_idx < n_options:
        raise ValueError(f"target_idx {target_idx} out of range for {n_options} options")
    if teacher_probs is not None:
        dist = np.asarray(teacher_probs, dtype=np.float64).reshape(-1)
        if dist.shape[0] != n_options:
            raise ValueError("teacher_probs length must match n_options")
        dist = np.clip(dist, 0.0, None)
        total = float(dist.sum())
        if total <= 0.0:
            raise ValueError("teacher_probs must have positive mass")
        return dist / total
    dist = np.zeros(n_options, dtype=np.float64)
    eps = float(label_smoothing)
    if eps <= 0.0:
        dist[target_idx] = 1.0
        return dist
    dist.fill(eps / n_options)
    dist[target_idx] += 1.0 - eps
    return dist


def pad_option_slots(
    option_id_rows: Sequence[Sequence[int]],
    *,
    max_options: int = MAX_OPTIONS,
    pad_id: int = 0,
) -> tuple[np.ndarray, np.ndarray]:
    """Pad variable-length option ID rows and emit a 1/0 validity mask."""
    batch = len(option_id_rows)
    ids = np.full((batch, max_options), pad_id, dtype=np.int64)
    mask = np.zeros((batch, max_options), dtype=np.float64)
    for row_idx, row in enumerate(option_id_rows):
        width = min(len(row), max_options)
        if width:
            ids[row_idx, :width] = np.asarray(row[:width], dtype=np.int64)
            mask[row_idx, :width] = 1.0
    return ids, mask


def pad_target_distributions(
    dist_rows: Sequence[Sequence[float]],
    *,
    max_options: int = MAX_OPTIONS,
) -> np.ndarray:
    out = np.zeros((len(dist_rows), max_options), dtype=np.float64)
    for row_idx, row in enumerate(dist_rows):
        width = min(len(row), max_options)
        if width:
            out[row_idx, :width] = np.asarray(row[:width], dtype=np.float64)
    return out


def apply_option_mask(
    opt_logits: np.ndarray,
    option_mask: np.ndarray,
    *,
    fill: float = float("-inf"),
) -> np.ndarray:
    """Set padded option slots to `fill` (typically `-inf`) before softmax / CE."""
    logits = np.asarray(opt_logits, dtype=np.float64).copy()
    mask = np.asarray(option_mask, dtype=np.float64)
    logits[mask <= 0.0] = fill
    return logits


def last_non_pad_positions(attention_mask: np.ndarray) -> np.ndarray:
    """Return the last index where `attention_mask == 1` for each row."""
    mask = np.asarray(attention_mask, dtype=np.int64)
    if mask.ndim != 2:
        raise ValueError("attention_mask must be 2-D (batch, seq)")
    positions = np.arange(mask.shape[1], dtype=np.int64)[None, :]
    scored = np.where(mask > 0, positions, -1)
    last = scored.max(axis=1)
    if np.any(last < 0):
        raise ValueError("every sequence must contain at least one non-pad token")
    return last


def _log_softmax_np(logits: np.ndarray) -> np.ndarray:
    shifted = logits - np.max(logits, axis=-1, keepdims=True)
    log_z = np.log(np.sum(np.exp(shifted), axis=-1, keepdims=True))
    return shifted - log_z


def _softmax_np(logits: np.ndarray) -> np.ndarray:
    return np.exp(_log_softmax_np(logits))


def compute_single_step_loss(
    opt_logits: Any,
    target_idx: Any,
    target_dist: Any | None = None,
    *,
    label_smoothing: float = 0.0,
    brier_weight: float = 0.0,
    option_mask: Any | None = None,
) -> Any:
    """Hard CE or soft-target CE/KL plus optional Brier penalty.

    Accepts NumPy arrays (unit tests, no torch) or torch tensors (training).
    Option logits must already be float32-compatible; padded slots should be
    `-inf` or excluded by `option_mask`.
    """
    if _looks_like_torch(opt_logits):
        return _compute_single_step_loss_torch(
            opt_logits,
            target_idx,
            target_dist,
            label_smoothing=label_smoothing,
            brier_weight=brier_weight,
            option_mask=option_mask,
        )
    return _compute_single_step_loss_numpy(
        opt_logits,
        target_idx,
        target_dist,
        label_smoothing=label_smoothing,
        brier_weight=brier_weight,
        option_mask=option_mask,
    )


def _prepare_numpy_targets(
    logits: np.ndarray,
    target_idx: np.ndarray,
    target_dist: np.ndarray | None,
    option_mask: np.ndarray | None,
    label_smoothing: float,
) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    mask = (
        np.ones_like(logits, dtype=np.float64)
        if option_mask is None
        else np.asarray(option_mask, dtype=np.float64)
    )
    masked_logits = apply_option_mask(logits, mask)
    idx = np.asarray(target_idx, dtype=np.int64).reshape(-1)
    if target_dist is None:
        rows = []
        for i, gold in enumerate(idx):
            n_valid = int(mask[i].sum())
            rows.append(
                smoothed_target_distribution(
                    n_valid,
                    int(gold),
                    label_smoothing=label_smoothing,
                )
            )
        dist = pad_target_distributions(rows, max_options=logits.shape[-1])
    else:
        dist = np.asarray(target_dist, dtype=np.float64)
        dist = dist * mask
        denom = dist.sum(axis=-1, keepdims=True)
        denom = np.where(denom <= 0.0, 1.0, denom)
        dist = dist / denom
    return masked_logits, idx, dist


def _compute_single_step_loss_numpy(
    opt_logits: Any,
    target_idx: Any,
    target_dist: Any | None,
    *,
    label_smoothing: float,
    brier_weight: float,
    option_mask: Any | None,
) -> float:
    logits = np.asarray(opt_logits, dtype=np.float64)
    if logits.ndim == 1:
        logits = logits[None, :]
        target_idx = np.asarray(target_idx).reshape(1)
        if target_dist is not None:
            target_dist = np.asarray(target_dist)[None, :]
        if option_mask is not None:
            option_mask = np.asarray(option_mask)[None, :]
    masked_logits, idx, dist = _prepare_numpy_targets(
        logits,
        np.asarray(target_idx),
        None if target_dist is None else np.asarray(target_dist),
        None if option_mask is None else np.asarray(option_mask),
        label_smoothing,
    )
    hard = float(label_smoothing) <= 0.0 and target_dist is None and float(brier_weight) <= 0.0
    if hard:
        log_probs = _log_softmax_np(masked_logits)
        nll = -log_probs[np.arange(len(idx)), idx]
        return float(np.mean(nll))
    log_probs = _log_softmax_np(masked_logits)
    safe_log_probs = np.where(np.isfinite(log_probs), log_probs, 0.0)
    soft_ce = -np.sum(dist * safe_log_probs, axis=-1)
    probs = np.where(np.isfinite(log_probs), np.exp(safe_log_probs), 0.0)
    brier = np.sum((probs - dist) ** 2, axis=-1)
    weight = float(brier_weight)
    mixed = (1.0 - weight) * soft_ce + weight * brier
    return float(np.mean(mixed))


def _compute_single_step_loss_torch(
    opt_logits: Any,
    target_idx: Any,
    target_dist: Any | None,
    *,
    label_smoothing: float,
    brier_weight: float,
    option_mask: Any | None,
) -> Any:
    import torch
    import torch.nn.functional as F

    logits = opt_logits.float()
    if option_mask is not None:
        mask = option_mask.to(dtype=logits.dtype)
        logits = logits.masked_fill(mask <= 0, float("-inf"))
    else:
        mask = torch.ones_like(logits)
    idx = target_idx.long()
    hard = float(label_smoothing) <= 0.0 and target_dist is None and float(brier_weight) <= 0.0
    if hard:
        return F.cross_entropy(logits, idx)

    if target_dist is None:
        n_valid = mask.sum(dim=-1, keepdim=True).clamp_min(1.0)
        eps = float(label_smoothing)
        gold = torch.zeros_like(logits)
        gold.scatter_(1, idx.unsqueeze(1), 1.0)
        dist = ((eps / n_valid) * mask) + (gold * (1.0 - eps))
        dist = dist * mask
    else:
        dist = target_dist.float() * mask
        dist = dist / dist.sum(dim=-1, keepdim=True).clamp_min(1e-12)

    log_probs = F.log_softmax(logits, dim=-1)
    safe_log_probs = torch.where(mask > 0, log_probs, torch.zeros_like(log_probs))
    soft_ce = -(dist * safe_log_probs).sum(dim=-1)
    probs = torch.where(mask > 0, safe_log_probs.exp(), torch.zeros_like(logits))
    brier = ((probs - dist) ** 2).sum(dim=-1)
    weight = float(brier_weight)
    return ((1.0 - weight) * soft_ce + weight * brier).mean()


def serialize_calibration(temperatures: dict[str, float]) -> dict[str, Any]:
    """Serialize per-task temperatures to the on-disk `calibration.json` schema."""
    payload: dict[str, Any] = {"per_task": {}}
    for task in TASKS:
        temp = float(temperatures.get(task, 1.0))
        payload[f"T_{task}"] = temp
        payload["per_task"][task] = temp
    return payload


def save_calibration(path: Path, temperatures: dict[str, float]) -> dict[str, Any]:
    payload = serialize_calibration(temperatures)
    write_json(path, payload)
    return payload


def load_calibration(path: Path) -> dict[str, float]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    out: dict[str, float] = {}
    per_task = raw.get("per_task") or {}
    for task in TASKS:
        if task in per_task:
            out[task] = float(per_task[task])
        elif f"T_{task}" in raw:
            out[task] = float(raw[f"T_{task}"])
        else:
            out[task] = 1.0
    return out


def fit_task_temperatures(
    logits_by_task: dict[str, np.ndarray],
    labels_by_task: dict[str, Sequence[int]],
) -> dict[str, float]:
    """Fit one temperature per task on calibration-val logits (never frozen benches)."""
    temps: dict[str, float] = {}
    for task in TASKS:
        logits = logits_by_task.get(task)
        labels = labels_by_task.get(task)
        if logits is None or labels is None or len(labels) == 0:
            temps[task] = 1.0
            continue
        temps[task] = float(fit_temperature(np.asarray(logits, dtype=np.float64), labels))
    return temps


def _teacher_probs_for_row(row: dict[str, Any], task: str) -> list[float] | None:
    raw = row.get("teacher_probs") or row.get("soft_target")
    if not raw:
        return None
    labels = [label for _code, label in TASK_OPTIONS[task]]  # type: ignore[index]
    if isinstance(raw, dict):
        return [float(raw.get(label, 0.0)) for label in labels]
    if isinstance(raw, list):
        return [float(x) for x in raw]
    return None


def encode_prompt(tokenizer: Any, prompt: str, max_length: int) -> dict[str, list[int]]:
    encoded = tokenizer(
        prompt,
        truncation=True,
        max_length=max_length,
        add_special_tokens=True,
    )
    input_ids = [int(x) for x in encoded["input_ids"]]
    attention_mask = [int(x) for x in encoded.get("attention_mask", [1] * len(input_ids))]
    if not input_ids:
        pad_id = int(getattr(tokenizer, "pad_token_id", 0) or 0)
        input_ids = [pad_id]
        attention_mask = [1]
    return {"input_ids": input_ids, "attention_mask": attention_mask}


class SingleStepDataset:
    """Tokenized 4-primitive rows with per-task option IDs and target distributions."""

    def __init__(
        self,
        rows: Sequence[dict[str, Any]],
        tokenizer: Any,
        option_token_ids: dict[str, list[tuple[str, int]]],
        *,
        max_length: int = 768,
        label_smoothing: float = 0.0,
    ) -> None:
        self.rows = list(rows)
        self.tokenizer = tokenizer
        self.option_token_ids = option_token_ids
        self.max_length = max_length
        self.label_smoothing = label_smoothing

    def __len__(self) -> int:
        return len(self.rows)

    def __getitem__(self, index: int) -> dict[str, Any]:
        row = self.rows[index]
        task = str(row["task"])
        label = str(row["label"])
        encoded = encode_prompt(self.tokenizer, str(row["prompt"]), self.max_length)
        option_ids = [tok_id for _code, tok_id in self.option_token_ids[task]]
        target_idx = label_to_index(task, label)
        teacher = _teacher_probs_for_row(row, task)
        target_dist = smoothed_target_distribution(
            len(option_ids),
            target_idx,
            label_smoothing=self.label_smoothing,
            teacher_probs=teacher,
        )
        return {
            "id": str(row.get("id", index)),
            "task": task,
            "label": label,
            "input_ids": encoded["input_ids"],
            "attention_mask": encoded["attention_mask"],
            "option_ids": option_ids,
            "target_idx": target_idx,
            "target_dist": target_dist.tolist(),
        }


class SingleStepCollator:
    """Right-pad token sequences and option slots (invalid options masked)."""

    def __init__(self, pad_token_id: int = 0, max_options: int = MAX_OPTIONS) -> None:
        self.pad_token_id = pad_token_id
        self.max_options = max_options

    def __call__(self, batch: Sequence[dict[str, Any]]) -> dict[str, Any]:
        return collate_single_step(
            batch,
            pad_token_id=self.pad_token_id,
            max_options=self.max_options,
        )


def collate_single_step(
    batch: Sequence[dict[str, Any]],
    *,
    pad_token_id: int = 0,
    max_options: int = MAX_OPTIONS,
) -> dict[str, Any]:
    if not batch:
        raise ValueError("cannot collate an empty batch")
    max_len = max(len(item["input_ids"]) for item in batch)
    input_ids = np.full((len(batch), max_len), pad_token_id, dtype=np.int64)
    attention_mask = np.zeros((len(batch), max_len), dtype=np.int64)
    for i, item in enumerate(batch):
        length = len(item["input_ids"])
        input_ids[i, :length] = np.asarray(item["input_ids"], dtype=np.int64)
        attention_mask[i, :length] = np.asarray(item["attention_mask"], dtype=np.int64)
    option_ids, option_mask = pad_option_slots(
        [item["option_ids"] for item in batch],
        max_options=max_options,
    )
    target_dist = pad_target_distributions(
        [item["target_dist"] for item in batch],
        max_options=max_options,
    )
    return {
        "ids": [item["id"] for item in batch],
        "tasks": [item["task"] for item in batch],
        "labels": [item["label"] for item in batch],
        "input_ids": input_ids,
        "attention_mask": attention_mask,
        "option_ids": option_ids,
        "option_mask": option_mask,
        "target_idx": np.asarray([item["target_idx"] for item in batch], dtype=np.int64),
        "target_dist": target_dist,
        "last_pos": last_non_pad_positions(attention_mask),
    }


def _batch_to_torch(batch: dict[str, Any], device: str) -> dict[str, Any]:
    import torch

    out: dict[str, Any] = {}
    for key, value in batch.items():
        if isinstance(value, np.ndarray):
            tensor = torch.from_numpy(value)
            if key in {"input_ids", "attention_mask", "option_ids", "target_idx", "last_pos"}:
                tensor = tensor.long()
            else:
                tensor = tensor.float()
            out[key] = tensor.to(device)
        else:
            out[key] = value
    return out


def gather_option_logits(
    logits: Any,
    attention_mask: Any,
    option_ids: Any,
    option_mask: Any,
) -> Any:
    """Gather last-non-pad option logits and mask padded slots with `-inf`."""
    import torch

    logits = logits.float()
    batch, seqlen, _vocab = logits.shape
    positions = torch.arange(seqlen, device=logits.device).unsqueeze(0).expand(batch, -1)
    last_pos = (attention_mask.long() * positions).max(dim=1).values
    last_logits = logits[torch.arange(batch, device=logits.device), last_pos]
    gathered = torch.gather(last_logits, 1, option_ids.long())
    return gathered.masked_fill(option_mask <= 0, float("-inf"))


def _ensure_pad_token(tokenizer: Any) -> None:
    if tokenizer.pad_token_id is None:
        tokenizer.pad_token = tokenizer.eos_token
    tokenizer.padding_side = "right"


def _load_causal_model(cfg: TrainConfig, *, adapter_path: Path | None = None) -> tuple[Any, Any, Any]:
    import torch
    from peft import LoraConfig, PeftModel, get_peft_model
    from peft import TaskType as PeftTaskType
    from transformers import AutoModelForCausalLM, AutoTokenizer

    prec = resolve_training_precision(torch)
    dtype = torch.bfloat16 if prec["bf16"] else (torch.float16 if prec["fp16"] else torch.float32)
    device = "cuda" if torch.cuda.is_available() else "cpu"
    tokenizer = AutoTokenizer.from_pretrained(cfg.base_model, trust_remote_code=True)
    _ensure_pad_token(tokenizer)
    model = AutoModelForCausalLM.from_pretrained(
        cfg.base_model,
        torch_dtype=dtype,
        trust_remote_code=True,
    )
    model.config.use_cache = False
    init_path = adapter_path
    if init_path is None and cfg.init_adapter_path:
        init_path = resolve_ml_path(cfg.init_adapter_path)
    if init_path is not None:
        if not Path(init_path).exists():
            raise FileNotFoundError(f"init adapter not found: {init_path}")
        model = PeftModel.from_pretrained(model, str(init_path))
        model = model.merge_and_unload()
        model.config.use_cache = False
    if cfg.lora_r > 0:
        lora = LoraConfig(
            task_type=PeftTaskType.CAUSAL_LM,
            r=cfg.lora_r,
            lora_alpha=cfg.lora_alpha,
            lora_dropout=cfg.lora_dropout,
            target_modules=list(cfg.lora_targets),
            bias="none",
        )
        model = get_peft_model(model, lora)
    if cfg.gradient_checkpointing:
        model.gradient_checkpointing_enable(gradient_checkpointing_kwargs={"use_reentrant": False})
        if hasattr(model, "enable_input_require_grads"):
            model.enable_input_require_grads()
    model.to(device)
    return model, tokenizer, {"device": device, "precision": prec, "dtype": dtype}


def _linear_warmup_steps(total_steps: int, warmup_ratio: float) -> int:
    return max(0, round(total_steps * float(warmup_ratio)))


def _macro_score(task_acc: dict[str, float]) -> float:
    vals = [float(v) for v in task_acc.values()]
    return float(sum(vals) / len(vals)) if vals else 0.0


def _eval_cal_val_causal(
    model: Any,
    dataset: SingleStepDataset,
    collator: SingleStepCollator,
    *,
    device: str,
    batch_size: int,
) -> dict[str, Any]:
    import torch

    model.eval()
    logits_by_task: dict[str, list[np.ndarray]] = defaultdict(list)
    labels_by_task: dict[str, list[int]] = defaultdict(list)
    correct_by_task: dict[str, list[int]] = defaultdict(list)
    losses: list[float] = []
    with torch.no_grad():
        for start in range(0, len(dataset), batch_size):
            items = [dataset[i] for i in range(start, min(start + batch_size, len(dataset)))]
            batch = _batch_to_torch(collator(items), device)
            out = model(
                input_ids=batch["input_ids"],
                attention_mask=batch["attention_mask"],
                use_cache=False,
            )
            opt_logits = gather_option_logits(
                out.logits,
                batch["attention_mask"],
                batch["option_ids"],
                batch["option_mask"],
            )
            loss = compute_single_step_loss(
                opt_logits,
                batch["target_idx"],
                batch["target_dist"],
                option_mask=batch["option_mask"],
            )
            losses.append(float(loss.detach().cpu()))
            pred = torch.argmax(opt_logits, dim=-1)
            opt_np = opt_logits.detach().float().cpu().numpy()
            for i, task in enumerate(batch["tasks"]):
                n_valid = int(batch["option_mask"][i].sum().item())
                logits_by_task[task].append(opt_np[i, :n_valid])
                gold = int(batch["target_idx"][i].item())
                labels_by_task[task].append(gold)
                correct_by_task[task].append(int(pred[i].item() == gold))
    task_acc = {
        task: float(sum(hits) / len(hits)) if hits else 0.0
        for task, hits in correct_by_task.items()
    }
    task_ece: dict[str, float] = {}
    stacked_logits: dict[str, np.ndarray] = {}
    for task, rows in logits_by_task.items():
        arr = np.stack(rows, axis=0)
        stacked_logits[task] = arr
        probs = softmax_logits(arr, temperature=1.0)
        task_ece[task] = float(expected_calibration_error(probs, labels_by_task[task]))
    model.train()
    return {
        "loss": float(np.mean(losses)) if losses else 0.0,
        "accuracy": task_acc,
        "ece": task_ece,
        "macro_score": _macro_score(task_acc),
        "logits_by_task": stacked_logits,
        "labels_by_task": {k: list(v) for k, v in labels_by_task.items()},
    }


def _recalibrate_prediction_record(
    rec: dict[str, Any],
    task: str,
    temperature: float,
) -> dict[str, Any]:
    logits = rec.get("logits")
    if not logits:
        return rec
    labels = [label for _code, label in TASK_OPTIONS[task]]  # type: ignore[index]
    probs_arr = softmax_logits(np.asarray(logits, dtype=np.float64), temperature=temperature)
    best = int(np.argmax(probs_arr))
    out = dict(rec)
    out["pred"] = labels[best]
    out["probs"] = {labels[i]: round(float(probs_arr[i]), 6) for i in range(len(labels))}
    return out


def recalibrate_eval_predictions(
    predictions: dict[str, list[dict[str, Any]]],
    temperatures: dict[str, float],
) -> dict[str, list[dict[str, Any]]]:
    out: dict[str, list[dict[str, Any]]] = {}
    for task, recs in predictions.items():
        temp = float(temperatures.get(task, 1.0))
        rebuilt: list[dict[str, Any]] = []
        for rec in recs:
            if task == "score":
                cand_preds = rec.get("cand_preds") or {}
                new_cands: dict[str, dict[str, Any]] = {}
                scores: dict[str, float] = {}
                for cand_id, cand_rec in cand_preds.items():
                    updated = _recalibrate_prediction_record(cand_rec, "score", temp)
                    new_cands[cand_id] = updated
                    scores[cand_id] = float(updated.get("probs", {}).get("RELEVANT", 0.0))
                ranked_ids = sorted(scores, key=lambda cid: scores[cid], reverse=True)
                orig_ranked = list(rec.get("ranked_ids") or [])
                orig_grades = list(rec.get("ranked_grades") or [])
                id_to_grade = {
                    cid: orig_grades[i] for i, cid in enumerate(orig_ranked) if i < len(orig_grades)
                }
                new_rec = dict(rec)
                new_rec["cand_preds"] = new_cands
                new_rec["scores"] = {k: round(v, 6) for k, v in scores.items()}
                new_rec["ranked_ids"] = ranked_ids
                new_rec["ranked_grades"] = [int(id_to_grade.get(cid, 0)) for cid in ranked_ids]
                rebuilt.append(new_rec)
            else:
                rebuilt.append(_recalibrate_prediction_record(rec, task, temp))
        out[task] = rebuilt
    return out


def _metrics_from_predictions(
    dataset: dict[str, list[Any]],
    predictions: dict[str, list[dict[str, Any]]],
) -> dict[str, Any]:
    class _Replay:
        name = "replay"

        def predict_gate(self, sample: GateSample) -> dict[str, Any]:
            return next(r for r in predictions["gate"] if r["id"] == sample.id)

        def predict_relation(self, sample: RelationSample) -> dict[str, Any]:
            return next(r for r in predictions["relation"] if r["id"] == sample.id)

        def predict_safety(self, sample: SafetySample) -> dict[str, Any]:
            return next(r for r in predictions["safety"] if r["id"] == sample.id)

        def predict_score_group(self, group: ScoreGroupSample) -> dict[str, Any]:
            return next(r for r in predictions["score"] if r["id"] == group.id)

    return evaluate_backend(_Replay(), dataset)


def eval_nli_guard(
    predict_relation: Any,
    items: Sequence[dict[str, Any]],
    *,
    temperature: float = 1.0,
) -> dict[str, Any]:
    """Map 3-way NLI onto relation options A/C/E, matching exp00 guard scoring."""
    if not items:
        return {"n": 0}
    y_true: list[str] = []
    y_pred: list[str] = []
    for item in items:
        sample = RelationSample(
            id=str(item["id"]),
            old_memory=str(item["premise"]),
            new_memory=str(item["hypothesis"]),
            label="CONTRADICT",
        )
        rec = predict_relation(sample)
        if rec.get("logits") and temperature != 1.0:
            rec = _recalibrate_prediction_record(rec, "relation", temperature)
        probs = rec.get("probs") or {}
        three = {
            "CONTRADICTION": float(probs.get("CONTRADICT", 0.0)),
            "ENTAILMENT": float(probs.get("DUPLICATE", 0.0))
            + 0.5 * float(probs.get("COMPLEMENT", 0.0)),
            "NEUTRAL": float(probs.get("UNRELATED", 0.0))
            + 0.5 * float(probs.get("COMPLEMENT", 0.0)),
        }
        y_true.append(str(item["label"]))
        y_pred.append(max(three, key=lambda key: three[key]))
    return multiclass_classification_metrics(
        y_true, y_pred, ["ENTAILMENT", "NEUTRAL", "CONTRADICTION"]
    )


def load_nli_guard(path: Path) -> list[dict[str, Any]]:
    if not path.is_file():
        return []
    return load_jsonl(path)


def evaluate_frozen_suites(
    backend: Any,
    cfg: TrainConfig,
    temperatures: dict[str, float],
) -> dict[str, Any]:
    """Evaluate frozen devbench + NLI guard at raw T=1.0 and calibrated T_task."""
    bench = load_devbench(resolve_ml_path(cfg.bench_dir))
    raw = evaluate_backend(backend, bench)
    calibrated_preds = recalibrate_eval_predictions(raw["predictions"], temperatures)
    calibrated = _metrics_from_predictions(bench, calibrated_preds)
    guard_items = load_nli_guard(resolve_ml_path(cfg.guard_path))
    raw_guard = eval_nli_guard(backend.predict_relation, guard_items, temperature=1.0)
    cal_guard = eval_nli_guard(
        backend.predict_relation,
        guard_items,
        temperature=float(temperatures.get("relation", 1.0)),
    )
    return {
        "raw_t1": {**raw["summary"], "general_nli_guard_v1": raw_guard},
        "calibrated": {**calibrated["summary"], "general_nli_guard_v1": cal_guard},
        "predictions_raw": raw["predictions"],
        "predictions_calibrated": calibrated_preds,
    }


def write_runtime_config(path: Path, cfg: TrainConfig, temperatures: dict[str, float]) -> None:
    import yaml

    payload = {
        "exp_name": cfg.exp_name,
        "track": cfg.track,
        "base_model": cfg.base_model,
        "init_adapter_path": cfg.init_adapter_path,
        "max_length": cfg.max_length,
        "temperatures": serialize_calibration(temperatures),
        "prompt_version": "prompt_v1",
    }
    path.write_text(yaml.safe_dump(payload, sort_keys=False), encoding="utf-8")


def pack_best_adapter(adapter_dir: Path, tar_path: Path) -> None:
    tar_path.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(tar_path, "w:gz") as tar:
        tar.add(adapter_dir, arcname=adapter_dir.name)


def maybe_upload_hf(cfg: TrainConfig, output_dir: Path) -> None:
    token = os.environ.get("HF_TOKEN") or os.environ.get("HUGGING_FACE_HUB_TOKEN")
    if not token or not cfg.hf_repo_id:
        return
    try:
        from huggingface_hub import HfApi

        api = HfApi(token=token)
        api.create_repo(cfg.hf_repo_id, exist_ok=True, private=True)
        api.upload_folder(
            folder_path=str(output_dir),
            repo_id=cfg.hf_repo_id,
            path_in_repo=cfg.exp_name,
        )
        print(f"[hf] uploaded {output_dir} -> {cfg.hf_repo_id}/{cfg.exp_name}", flush=True)
    except Exception as err:  # noqa: BLE001 — best-effort; local artifacts must survive
        print(
            f"[warn] HF Hub upload failed ({err}); local artifacts remain at {output_dir}",
            flush=True,
        )


def _require_file(path: Path, label: str) -> Path:
    if not path.is_file():
        raise FileNotFoundError(f"{label} not found: {path}")
    return path


def train_single_step_sft(cfg: TrainConfig) -> dict[str, Any]:
    """LoRA SFT a causal LM with single-step option logits, then calibrate + eval."""
    import torch
    from torch.utils.data import DataLoader
    from transformers import get_linear_schedule_with_warmup

    set_seed(cfg.seed)
    torch.manual_seed(cfg.seed)
    if torch.cuda.is_available():
        torch.cuda.manual_seed_all(cfg.seed)

    train_path = _require_file(resolve_ml_path(cfg.train_jsonl), "train_jsonl")
    cal_path = _require_file(resolve_ml_path(cfg.cal_val_jsonl), "cal_val_jsonl")
    output_dir = resolve_ml_path(cfg.output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    best_dir = output_dir / "best_adapter"

    model, tokenizer, runtime = _load_causal_model(cfg)
    device = str(runtime["device"])
    prec = runtime["precision"]
    print(
        f"[{cfg.exp_name}] device={device} precision={precision_label(prec)} "
        f"train={train_path}",
        flush=True,
    )

    option_ids = resolve_option_token_ids(tokenizer)
    train_ds = SingleStepDataset(
        load_jsonl(train_path),
        tokenizer,
        option_ids,
        max_length=cfg.max_length,
        label_smoothing=cfg.label_smoothing,
    )
    cal_ds = SingleStepDataset(
        load_jsonl(cal_path),
        tokenizer,
        option_ids,
        max_length=cfg.max_length,
        label_smoothing=0.0,
    )
    collator = SingleStepCollator(pad_token_id=int(tokenizer.pad_token_id or 0))
    loader = DataLoader(
        train_ds,
        batch_size=cfg.batch_size,
        shuffle=True,
        collate_fn=collator,
        num_workers=0,
    )

    params = [p for p in model.parameters() if p.requires_grad]
    optimizer = torch.optim.AdamW(params, lr=cfg.lr, weight_decay=cfg.weight_decay)
    steps_per_epoch = max(1, math.ceil(len(loader) / max(1, cfg.grad_accum)))
    total_steps = max(1, steps_per_epoch * cfg.epochs)
    scheduler = get_linear_schedule_with_warmup(
        optimizer,
        num_warmup_steps=_linear_warmup_steps(total_steps, cfg.warmup_ratio),
        num_training_steps=total_steps,
    )
    scaler = torch.amp.GradScaler("cuda", enabled=bool(prec["fp16"]))
    use_autocast = bool(prec["bf16"] or prec["fp16"])
    autocast_dtype = torch.bfloat16 if prec["bf16"] else torch.float16

    best_score = -1.0
    history: list[dict[str, Any]] = []
    model.train()
    optimizer.zero_grad(set_to_none=True)

    for epoch in range(cfg.epochs):
        running = 0.0
        n_batches = 0
        for step, raw_batch in enumerate(loader, start=1):
            batch = _batch_to_torch(raw_batch, device)
            with torch.amp.autocast("cuda", dtype=autocast_dtype, enabled=use_autocast):
                out = model(
                    input_ids=batch["input_ids"],
                    attention_mask=batch["attention_mask"],
                    use_cache=False,
                )
                opt_logits = gather_option_logits(
                    out.logits.float(),
                    batch["attention_mask"],
                    batch["option_ids"],
                    batch["option_mask"],
                )
                loss = compute_single_step_loss(
                    opt_logits,
                    batch["target_idx"],
                    None if cfg.label_smoothing <= 0.0 and cfg.brier_weight <= 0.0 else batch["target_dist"],
                    label_smoothing=cfg.label_smoothing,
                    brier_weight=cfg.brier_weight,
                    option_mask=batch["option_mask"],
                )
                loss = loss / max(1, cfg.grad_accum)
            scaler.scale(loss).backward()
            running += float(loss.detach().cpu()) * max(1, cfg.grad_accum)
            n_batches += 1
            if step % cfg.grad_accum == 0 or step == len(loader):
                scaler.unscale_(optimizer)
                torch.nn.utils.clip_grad_norm_(params, 1.0)
                scaler.step(optimizer)
                scaler.update()
                scheduler.step()
                optimizer.zero_grad(set_to_none=True)

        cal_metrics = _eval_cal_val_causal(
            model,
            cal_ds,
            collator,
            device=device,
            batch_size=cfg.batch_size,
        )
        epoch_row = {
            "epoch": epoch + 1,
            "train_loss": running / max(1, n_batches),
            "cal_val_loss": cal_metrics["loss"],
            "cal_val_accuracy": cal_metrics["accuracy"],
            "cal_val_ece": cal_metrics["ece"],
            "cal_val_macro_score": cal_metrics["macro_score"],
        }
        history.append(epoch_row)
        print(json.dumps(epoch_row, ensure_ascii=False), flush=True)
        if cal_metrics["macro_score"] >= best_score:
            best_score = float(cal_metrics["macro_score"])
            best_dir.mkdir(parents=True, exist_ok=True)
            model.save_pretrained(best_dir)
            tokenizer.save_pretrained(best_dir)

    # Reload best adapter weights for calibration + frozen eval.
    from peft import PeftModel
    from transformers import AutoModelForCausalLM

    del model
    if torch.cuda.is_available():
        torch.cuda.empty_cache()

    base = AutoModelForCausalLM.from_pretrained(
        cfg.base_model,
        torch_dtype=runtime["dtype"],
        trust_remote_code=True,
    )
    model = PeftModel.from_pretrained(base, str(best_dir)).to(device)
    model.config.use_cache = False
    cal_metrics = _eval_cal_val_causal(
        model,
        cal_ds,
        collator,
        device=device,
        batch_size=cfg.batch_size,
    )
    temperatures = fit_task_temperatures(
        cal_metrics["logits_by_task"],
        cal_metrics["labels_by_task"],
    )
    calibration = save_calibration(output_dir / "calibration.json", temperatures)
    save_calibration(best_dir / "calibration.json", temperatures)
    write_runtime_config(output_dir / "runtime_config.yaml", cfg, temperatures)

    from kora_gate.backends.hf_single_step import SingleStepCausalBackend

    backend = SingleStepCausalBackend(
        cfg.base_model,
        adapter_path=str(best_dir),
        temperature=1.0,
        max_length=cfg.max_length,
        device=device,
    )
    frozen = evaluate_frozen_suites(backend, cfg, temperatures)
    summary = {
        "exp_name": cfg.exp_name,
        "track": cfg.track,
        "base_model": cfg.base_model,
        "precision": precision_label(prec),
        "best_cal_val_macro_score": best_score,
        "history": history,
        "calibration": calibration,
        "eval_raw_t1": frozen["raw_t1"],
        "eval_calibrated": frozen["calibrated"],
    }
    write_json(output_dir / "summary.json", summary)
    write_json(
        output_dir / "predictions.json",
        {
            "raw_t1": frozen["predictions_raw"],
            "calibrated": frozen["predictions_calibrated"],
        },
    )
    pack_best_adapter(best_dir, output_dir / "best_adapter.tar.gz")
    maybe_upload_hf(cfg, output_dir)
    return summary
