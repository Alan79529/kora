"""Pydantic training configuration loaded from versioned experiment YAML files."""

from __future__ import annotations

from pathlib import Path
from typing import Any, Literal

import yaml
from pydantic import BaseModel, Field, field_validator

TrackName = Literal["causal_single_step", "causal_dpo", "cross_encoder"]

ML_ROOT = Path(__file__).resolve().parents[3]


class TrainConfig(BaseModel):
    """Single experiment recipe for Kora-Gate Colab / local training."""

    exp_name: str
    track: TrackName
    base_model: str
    init_adapter_path: str | None = None
    train_jsonl: str
    cal_val_jsonl: str
    dpo_jsonl: str | None = None
    bench_dir: str
    guard_path: str
    output_dir: str
    seed: int = 20261227
    epochs: int = 3
    batch_size: int = 4
    grad_accum: int = 8
    lr: float = 2e-4
    warmup_ratio: float = 0.03
    weight_decay: float = 0.01
    max_length: int = 768
    lora_r: int = 16
    lora_alpha: int = 32
    lora_dropout: float = 0.05
    lora_targets: list[str] = Field(
        default_factory=lambda: [
            "q_proj",
            "k_proj",
            "v_proj",
            "o_proj",
            "gate_proj",
            "up_proj",
            "down_proj",
        ]
    )
    label_smoothing: float = 0.0
    brier_weight: float = 0.0
    dpo_beta: float = 0.1
    dpo_margin: float = 0.0
    dpo_mode: Literal["logp", "logodds_cal"] = "logp"
    sft_anchor_weight: float = 0.25
    hf_repo_id: str | None = None
    gradient_checkpointing: bool = True

    @field_validator("label_smoothing", "brier_weight")
    @classmethod
    def _unit_interval(cls, value: float) -> float:
        if not 0.0 <= float(value) <= 1.0:
            raise ValueError(f"expected value in [0, 1], got {value}")
        return float(value)

    @field_validator("dpo_beta")
    @classmethod
    def _positive_beta(cls, value: float) -> float:
        if float(value) <= 0.0:
            raise ValueError(f"dpo_beta must be > 0, got {value}")
        return float(value)


def ml_root() -> Path:
    """Return the `ml/` package root (parent of `src/`, `configs/`, `scripts/`)."""
    return ML_ROOT


def resolve_ml_path(path: str | Path, *, root: Path | None = None) -> Path:
    """Resolve a config path against `ml/` unless it is already absolute."""
    candidate = Path(path)
    if candidate.is_absolute():
        return candidate
    return ((root or ML_ROOT) / candidate).resolve()


def load_train_config(path: str | Path) -> TrainConfig:
    """Load and validate a `TrainConfig` from a YAML experiment file."""
    cfg_path = Path(path)
    if not cfg_path.is_file():
        resolved = resolve_ml_path(cfg_path)
        if resolved.is_file():
            cfg_path = resolved
        else:
            raise FileNotFoundError(f"Train config not found: {path}")
    payload: Any = yaml.safe_load(cfg_path.read_text(encoding="utf-8"))
    if not isinstance(payload, dict):
        raise TypeError(f"Train config {cfg_path} must be a YAML mapping")
    return TrainConfig.model_validate(payload)
