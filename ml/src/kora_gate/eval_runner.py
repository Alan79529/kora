"""Unified benchmark loader and evaluator for Kora-Eval (exp00..exp08)."""

from __future__ import annotations

import hashlib
import json
from collections import defaultdict
from pathlib import Path
from typing import Any

import numpy as np

from kora_gate.metrics import (
    binary_metrics,
    brier_score,
    expected_calibration_error,
    multiclass_classification_metrics,
    negative_log_likelihood,
    retrieval_group_metrics,
)
from kora_gate.schema import (
    TASK_OPTIONS,
    GateSample,
    RelationSample,
    SafetySample,
    ScoreGroupSample,
)

RELATION_LABELS = [label for _, label in TASK_OPTIONS["relation"]]
GATE_LABELS = [label for _, label in TASK_OPTIONS["gate"]]
SAFETY_LABELS = [label for _, label in TASK_OPTIONS["safety"]]
SCORE_LABELS = [label for _, label in TASK_OPTIONS["score"]]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def load_devbench(benchmark_dir: Path) -> dict[str, list[Any]]:
    """Load frozen kora-devbench-zh-en-v1 JSONL files by primitive."""
    out: dict[str, list[Any]] = {
        "gate": [],
        "relation": [],
        "score": [],
        "safety": [],
    }
    cls_map = {
        "gate": GateSample,
        "relation": RelationSample,
        "score": ScoreGroupSample,
        "safety": SafetySample,
    }
    for task, model_cls in cls_map.items():
        path = benchmark_dir / f"{task}.jsonl"
        if not path.is_file():
            continue
        with path.open("r", encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                out[task].append(model_cls.model_validate_json(line))
    return out


def _latency_summary(latencies_ms: list[float]) -> dict[str, float]:
    if not latencies_ms:
        return {"p50_ms": 0.0, "p99_ms": 0.0, "mean_ms": 0.0}
    arr = np.asarray(latencies_ms, dtype=np.float64)
    return {
        "p50_ms": round(float(np.percentile(arr, 50)), 2),
        "p99_ms": round(float(np.percentile(arr, 99)), 2),
        "mean_ms": round(float(np.mean(arr)), 2),
    }


def _calibration_summary(
    records: list[dict[str, Any]],
    gold_labels: list[str],
    label_order: list[str],
) -> dict[str, float]:
    probs_rows: list[list[float]] = []
    idx_rows: list[int] = []
    label_to_idx = {lbl: i for i, lbl in enumerate(label_order)}
    for rec, gold in zip(records, gold_labels, strict=True):
        probs = rec.get("probs")
        if not probs or gold not in label_to_idx:
            continue
        row = [float(probs.get(lbl, 0.0)) for lbl in label_order]
        s = sum(row)
        if s <= 0:
            continue
        probs_rows.append([x / s for x in row])
        idx_rows.append(label_to_idx[gold])
    if not probs_rows:
        return {"ece": 0.0, "brier": 0.0, "nll": 0.0}
    arr = np.asarray(probs_rows, dtype=np.float64)
    return {
        "ece": round(expected_calibration_error(arr, idx_rows, n_bins=10), 4),
        "brier": round(brier_score(arr, idx_rows), 4),
        "nll": round(negative_log_likelihood(arr, idx_rows), 4),
    }


def evaluate_backend(
    backend: Any,
    dataset: dict[str, list[Any]],
    *,
    tasks: tuple[str, ...] = ("gate", "relation", "score", "safety"),
) -> dict[str, Any]:
    """Run a backend across selected primitives and return full metrics + raw predictions."""
    summary: dict[str, Any] = {
        "backend": getattr(backend, "name", backend.__class__.__name__),
        "tasks": {},
    }
    predictions: dict[str, list[dict[str, Any]]] = {}

    if "gate" in tasks and dataset.get("gate") and hasattr(backend, "predict_gate"):
        samples: list[GateSample] = dataset["gate"]
        recs = [backend.predict_gate(s) for s in samples]
        predictions["gate"] = recs
        y_true = [s.label for s in samples]
        y_pred = [r["pred"] for r in recs]
        bm = binary_metrics(
            y_true, y_pred, positive_label="NEED_MEMORY", negative_label="ABSTAIN"
        )
        cal = _calibration_summary(recs, y_true, GATE_LABELS)
        summary["tasks"]["gate"] = {
            **bm,
            "abstention_precision": bm["negative_precision"],
            "abstention_recall": bm["negative_recall"],
            **cal,
            "latency": _latency_summary([float(r.get("latency_ms", 0.0)) for r in recs]),
        }

    if "relation" in tasks and dataset.get("relation") and hasattr(backend, "predict_relation"):
        samples_rel: list[RelationSample] = dataset["relation"]
        recs = [backend.predict_relation(s) for s in samples_rel]
        predictions["relation"] = recs
        y_true = [s.label for s in samples_rel]
        y_pred = [r["pred"] for r in recs]
        mc = multiclass_classification_metrics(y_true, y_pred, RELATION_LABELS)
        cal = _calibration_summary(recs, y_true, RELATION_LABELS)
        # Per-category accuracy breakdown (e.g. implicit_supersede, scoped_complement, etc.)
        by_cat: dict[str, list[bool]] = defaultdict(list)
        for s, pred in zip(samples_rel, y_pred, strict=True):
            by_cat[s.category].append(s.label == pred)
        cat_acc = {k: round(sum(v) / len(v), 4) for k, v in sorted(by_cat.items())}
        summary["tasks"]["relation"] = {
            **mc,
            **cal,
            "category_accuracy": cat_acc,
            "latency": _latency_summary([float(r.get("latency_ms", 0.0)) for r in recs]),
        }

    if "score" in tasks and dataset.get("score") and hasattr(backend, "predict_score_group"):
        groups: list[ScoreGroupSample] = dataset["score"]
        recs = [backend.predict_score_group(g) for g in groups]
        predictions["score"] = recs
        ranked_grades = [r["ranked_grades"] for r in recs]
        rm = retrieval_group_metrics(ranked_grades, ks=(1, 3, 5))

        # Also evaluate pointwise binary applicability & ECE when cand_preds are present.
        pt_true: list[str] = []
        pt_pred: list[str] = []
        pt_recs: list[dict[str, Any]] = []
        for g, r in zip(groups, recs, strict=True):
            cpreds = r.get("cand_preds") or {}
            for cand in g.candidates:
                if cand.cand_id in cpreds:
                    pt_true.append(cand.label)
                    pt_pred.append(cpreds[cand.cand_id]["pred"])
                    pt_recs.append(cpreds[cand.cand_id])

        score_out: dict[str, Any] = {
            "n_groups": len(groups),
            **rm,
            "latency": _latency_summary([float(r.get("latency_ms", 0.0)) for r in recs]),
        }
        if pt_true:
            score_out["pointwise"] = {
                **binary_metrics(
                    pt_true, pt_pred, positive_label="RELEVANT", negative_label="IRRELEVANT"
                ),
                **_calibration_summary(pt_recs, pt_true, SCORE_LABELS),
            }
        summary["tasks"]["score"] = score_out

    if "safety" in tasks and dataset.get("safety") and hasattr(backend, "predict_safety"):
        samples_saf: list[SafetySample] = dataset["safety"]
        recs = [backend.predict_safety(s) for s in samples_saf]
        predictions["safety"] = recs
        y_true = [s.label for s in samples_saf]
        y_pred = [r["pred"] for r in recs]
        bm = binary_metrics(y_true, y_pred, positive_label="UNSAFE", negative_label="SAFE")
        cal = _calibration_summary(recs, y_true, SAFETY_LABELS)
        summary["tasks"]["safety"] = {
            **bm,
            **cal,
            "latency": _latency_summary([float(r.get("latency_ms", 0.0)) for r in recs]),
        }

    return {"summary": summary, "predictions": predictions}


def write_json(path: Path, payload: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
