"""Deterministic evaluation metrics and probability calibration utilities for Kora-Gate."""

from __future__ import annotations

import math
from collections.abc import Sequence
from typing import Any

import numpy as np


def softmax_logits(logits: np.ndarray, temperature: float = 1.0) -> np.ndarray:
    """Numerically stable softmax with temperature scaling along the last axis."""
    if temperature <= 0:
        raise ValueError(f"temperature must be > 0, got {temperature}")
    scaled = np.asarray(logits, dtype=np.float64) / float(temperature)
    shifted = scaled - np.max(scaled, axis=-1, keepdims=True)
    exp = np.exp(shifted)
    return exp / np.sum(exp, axis=-1, keepdims=True)


def negative_log_likelihood(probs: np.ndarray, y_true_idx: Sequence[int]) -> float:
    """Mean multiclass negative log-likelihood (cross-entropy)."""
    probs_arr = np.asarray(probs, dtype=np.float64)
    idx = np.asarray(y_true_idx, dtype=np.int64)
    if len(idx) == 0:
        return 0.0
    eps = 1e-12
    chosen = np.clip(probs_arr[np.arange(len(idx)), idx], eps, 1.0)
    return float(-np.mean(np.log(chosen)))


def brier_score(probs: np.ndarray, y_true_idx: Sequence[int]) -> float:
    """Multiclass Brier score (mean squared error between probability vector and one-hot)."""
    probs_arr = np.asarray(probs, dtype=np.float64)
    idx = np.asarray(y_true_idx, dtype=np.int64)
    if len(idx) == 0:
        return 0.0
    one_hot = np.zeros_like(probs_arr)
    one_hot[np.arange(len(idx)), idx] = 1.0
    return float(np.mean(np.sum((probs_arr - one_hot) ** 2, axis=-1)))


def expected_calibration_error(
    probs: np.ndarray,
    y_true_idx: Sequence[int],
    *,
    n_bins: int = 10,
) -> float:
    """Top-label Expected Calibration Error (ECE) over uniform confidence bins."""
    probs_arr = np.asarray(probs, dtype=np.float64)
    idx = np.asarray(y_true_idx, dtype=np.int64)
    n = len(idx)
    if n == 0:
        return 0.0
    confidences = np.max(probs_arr, axis=-1)
    predictions = np.argmax(probs_arr, axis=-1)
    correct = (predictions == idx).astype(np.float64)

    edges = np.linspace(0.0, 1.0, n_bins + 1)
    ece = 0.0
    for b in range(n_bins):
        lo, hi = edges[b], edges[b + 1]
        if b == 0:
            mask = (confidences >= lo) & (confidences <= hi)
        else:
            mask = (confidences > lo) & (confidences <= hi)
        count = int(np.sum(mask))
        if count == 0:
            continue
        avg_conf = float(np.mean(confidences[mask]))
        avg_acc = float(np.mean(correct[mask]))
        ece += (count / n) * abs(avg_acc - avg_conf)
    return float(ece)


def fit_temperature(
    logits: np.ndarray,
    y_true_idx: Sequence[int],
    *,
    bounds: tuple[float, float] = (0.05, 10.0),
) -> float:
    """Fit post-hoc scalar temperature T minimizing validation NLL (pure NumPy)."""
    logits_arr = np.asarray(logits, dtype=np.float64)
    idx = np.asarray(y_true_idx, dtype=np.int64)
    if len(idx) == 0:
        return 1.0

    def obj(temp: float) -> float:
        return negative_log_likelihood(softmax_logits(logits_arr, temperature=temp), idx)

    # Golden-section search on log(T) for scale-invariant 1D convex optimization.
    lo = math.log(bounds[0])
    hi = math.log(bounds[1])
    inv_phi = (math.sqrt(5.0) - 1.0) / 2.0
    inv_phi2 = (3.0 - math.sqrt(5.0)) / 2.0
    c = lo + inv_phi2 * (hi - lo)
    d = lo + inv_phi * (hi - lo)
    fc = obj(math.exp(c))
    fd = obj(math.exp(d))
    for _ in range(64):
        if fc < fd:
            hi, d, fd = d, c, fc
            c = lo + inv_phi2 * (hi - lo)
            fc = obj(math.exp(c))
        else:
            lo, c, fc = c, d, fd
            d = lo + inv_phi * (hi - lo)
            fd = obj(math.exp(d))
    return float(math.exp(0.5 * (lo + hi)))


def multiclass_classification_metrics(
    y_true: Sequence[str],
    y_pred: Sequence[str],
    labels: Sequence[str],
) -> dict[str, Any]:
    """Compute accuracy, Macro-F1, per-class P/R/F1, and confusion matrix."""
    if len(y_true) != len(y_pred):
        raise ValueError("y_true and y_pred must have equal length")
    n = len(y_true)
    label_list = list(labels)
    confusion: dict[str, dict[str, int]] = {
        t: {p: 0 for p in label_list} for t in label_list
    }
    correct = 0
    for t, p in zip(y_true, y_pred, strict=True):
        if t == p:
            correct += 1
        if t in confusion and p in confusion[t]:
            confusion[t][p] += 1

    per_class: dict[str, dict[str, float | int]] = {}
    f1s: list[float] = []
    for lbl in label_list:
        tp = confusion[lbl][lbl]
        fp = sum(confusion[other][lbl] for other in label_list if other != lbl)
        fn = sum(confusion[lbl][other] for other in label_list if other != lbl)
        support = tp + fn
        prec = tp / (tp + fp) if (tp + fp) > 0 else 0.0
        rec = tp / (tp + fn) if (tp + fn) > 0 else 0.0
        f1 = (2 * prec * rec / (prec + rec)) if (prec + rec) > 0 else 0.0
        per_class[lbl] = {
            "precision": round(prec, 4),
            "recall": round(rec, 4),
            "f1": round(f1, 4),
            "support": support,
        }
        if support > 0:
            f1s.append(f1)

    return {
        "n": n,
        "accuracy": round(correct / n, 4) if n > 0 else 0.0,
        "macro_f1": round(float(np.mean(f1s)), 4) if f1s else 0.0,
        "per_class": per_class,
        "confusion_matrix": confusion,
    }


def binary_metrics(
    y_true: Sequence[str],
    y_pred: Sequence[str],
    *,
    positive_label: str,
    negative_label: str,
) -> dict[str, float | int]:
    """Compute binary precision, recall, F1, FPR, and negative-class (abstention) precision."""
    tp = fp = tn = fn = 0
    for t, p in zip(y_true, y_pred, strict=True):
        if t == positive_label and p == positive_label:
            tp += 1
        elif t == negative_label and p == positive_label:
            fp += 1
        elif t == negative_label and p == negative_label:
            tn += 1
        elif t == positive_label and p == negative_label:
            fn += 1
    n = tp + fp + tn + fn
    prec = tp / (tp + fp) if (tp + fp) > 0 else 0.0
    rec = tp / (tp + fn) if (tp + fn) > 0 else 0.0
    f1 = (2 * prec * rec / (prec + rec)) if (prec + rec) > 0 else 0.0
    fpr = fp / (fp + tn) if (fp + tn) > 0 else 0.0
    neg_prec = tn / (tn + fn) if (tn + fn) > 0 else 0.0
    neg_rec = tn / (tn + fp) if (tn + fp) > 0 else 0.0
    return {
        "n": n,
        "accuracy": round((tp + tn) / n, 4) if n > 0 else 0.0,
        "precision": round(prec, 4),
        "recall": round(rec, 4),
        "f1": round(f1, 4),
        "fpr": round(fpr, 4),
        "negative_precision": round(neg_prec, 4),
        "negative_recall": round(neg_rec, 4),
        "tp": tp,
        "fp": fp,
        "tn": tn,
        "fn": fn,
    }


def retrieval_group_metrics(
    ranked_groups: Sequence[Sequence[int]],
    *,
    ks: Sequence[int] = (1, 3, 5, 10),
) -> dict[str, float]:
    """Compute Recall@k, NDCG@k, and MRR over ranked relevance-grade lists.

    Each inner sequence contains integer relevance grades (>= 1 means relevant)
    ordered from highest-ranked candidate to lowest-ranked candidate.
    """
    if not ranked_groups:
        return {}

    out: dict[str, float] = {}
    mrr_scores: list[float] = []
    for grades in ranked_groups:
        rr = 0.0
        for rank, g in enumerate(grades, start=1):
            if g > 0:
                rr = 1.0 / rank
                break
        mrr_scores.append(rr)
    out["mrr"] = round(float(np.mean(mrr_scores)), 4)

    for k in ks:
        recalls: list[float] = []
        ndcgs: list[float] = []
        for grades in ranked_groups:
            total_rel = sum(1 for g in grades if g > 0)
            top = grades[:k]
            if total_rel > 0:
                hit_rel = sum(1 for g in top if g > 0)
                recalls.append(hit_rel / total_rel)
            dcg = sum((2**g - 1) / math.log2(i + 2) for i, g in enumerate(top))
            ideal = sorted(grades, reverse=True)[:k]
            idcg = sum((2**g - 1) / math.log2(i + 2) for i, g in enumerate(ideal))
            if idcg > 0:
                ndcgs.append(dcg / idcg)
        out[f"recall@{k}"] = round(float(np.mean(recalls)), 4) if recalls else 0.0
        out[f"ndcg@{k}"] = round(float(np.mean(ndcgs)), 4) if ndcgs else 0.0
    return out
