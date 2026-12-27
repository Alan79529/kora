"""Kora-Gate training tracks: single-step SFT, pairwise DPO, and Track A cross-encoder."""

from __future__ import annotations

from typing import Any

from kora_gate.train.config import TrainConfig, load_train_config, resolve_ml_path
from kora_gate.train.cross_encoder import train_multitask_cross_encoder
from kora_gate.train.dpo_rerank import compute_pairwise_dpo_loss, train_pairwise_dpo
from kora_gate.train.sft_single_step import compute_single_step_loss, train_single_step_sft

__all__ = [
    "TrainConfig",
    "compute_pairwise_dpo_loss",
    "compute_single_step_loss",
    "load_train_config",
    "resolve_ml_path",
    "run_training",
    "train_multitask_cross_encoder",
    "train_pairwise_dpo",
    "train_single_step_sft",
]


def run_training(cfg: TrainConfig) -> dict[str, Any]:
    """Dispatch to the track declared in `cfg.track`."""
    if cfg.track == "causal_single_step":
        return train_single_step_sft(cfg)
    if cfg.track == "causal_dpo":
        return train_pairwise_dpo(cfg)
    if cfg.track == "cross_encoder":
        return train_multitask_cross_encoder(cfg)
    raise ValueError(f"Unsupported track: {cfg.track}")
