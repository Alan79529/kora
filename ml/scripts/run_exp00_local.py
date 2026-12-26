"""Run local M0 exp00 baselines: real Kora v3.0.0 binary + DeepSeek Oracle."""

from __future__ import annotations

import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from kora_gate.backends.deepseek_oracle import DeepSeekOracleBackend
from kora_gate.backends.kora_v3 import KoraV3Backend
from kora_gate.eval_runner import (
    GATE_LABELS,
    RELATION_LABELS,
    SAFETY_LABELS,
    SCORE_LABELS,
    _calibration_summary,
    _latency_summary,
    evaluate_backend,
    load_devbench,
    write_json,
)
from kora_gate.metrics import (
    binary_metrics,
    multiclass_classification_metrics,
    retrieval_group_metrics,
)

ML_DIR = Path(__file__).resolve().parents[1]
BENCH_DIR = ML_DIR / "benchmarks" / "kora_devbench_v1"
OUT_PATH = ML_DIR / "artifacts" / "exp00_local_results.json"


def _eval_deepseek_parallel(dataset: dict[str, list[Any]], max_workers: int = 8) -> dict[str, Any]:
    """Run DeepSeekOracleBackend concurrently across all 4 primitives."""
    with DeepSeekOracleBackend(model="deepseek-chat") as backend:
        with ThreadPoolExecutor(max_workers=max_workers) as ex:
            gate_recs = list(ex.map(backend.predict_gate, dataset["gate"]))
            rel_recs = list(ex.map(backend.predict_relation, dataset["relation"]))
            score_recs = list(ex.map(backend.predict_score_group, dataset["score"]))
            safety_recs = list(ex.map(backend.predict_safety, dataset["safety"]))

    # Aggregate with identical metric logic as evaluate_backend.
    y_gate_t = [s.label for s in dataset["gate"]]
    y_gate_p = [r["pred"] for r in gate_recs]
    gate_bm = binary_metrics(
        y_gate_t, y_gate_p, positive_label="NEED_MEMORY", negative_label="ABSTAIN"
    )

    y_rel_t = [s.label for s in dataset["relation"]]
    y_rel_p = [r["pred"] for r in rel_recs]
    rel_mc = multiclass_classification_metrics(y_rel_t, y_rel_p, RELATION_LABELS)
    by_cat: dict[str, list[bool]] = {}
    for s, p in zip(dataset["relation"], y_rel_p, strict=True):
        by_cat.setdefault(s.category, []).append(s.label == p)

    rm = retrieval_group_metrics([r["ranked_grades"] for r in score_recs], ks=(1, 3, 5))
    pt_t: list[str] = []
    pt_p: list[str] = []
    pt_recs: list[dict[str, Any]] = []
    for g, r in zip(dataset["score"], score_recs, strict=True):
        cpreds = r.get("cand_preds") or {}
        for c in g.candidates:
            if c.cand_id in cpreds:
                pt_t.append(c.label)
                pt_p.append(cpreds[c.cand_id]["pred"])
                pt_recs.append(cpreds[c.cand_id])

    y_saf_t = [s.label for s in dataset["safety"]]
    y_saf_p = [r["pred"] for r in safety_recs]
    saf_bm = binary_metrics(y_saf_t, y_saf_p, positive_label="UNSAFE", negative_label="SAFE")

    summary = {
        "backend": "deepseek-chat-oracle",
        "tasks": {
            "gate": {
                **gate_bm,
                "abstention_precision": gate_bm["negative_precision"],
                "abstention_recall": gate_bm["negative_recall"],
                **_calibration_summary(gate_recs, y_gate_t, GATE_LABELS),
                "latency": _latency_summary([float(r["latency_ms"]) for r in gate_recs]),
            },
            "relation": {
                **rel_mc,
                **_calibration_summary(rel_recs, y_rel_t, RELATION_LABELS),
                "category_accuracy": {
                    k: round(sum(v) / len(v), 4) for k, v in sorted(by_cat.items())
                },
                "latency": _latency_summary([float(r["latency_ms"]) for r in rel_recs]),
            },
            "score": {
                "n_groups": len(dataset["score"]),
                **rm,
                "pointwise": {
                    **binary_metrics(
                        pt_t, pt_p, positive_label="RELEVANT", negative_label="IRRELEVANT"
                    ),
                    **_calibration_summary(pt_recs, pt_t, SCORE_LABELS),
                },
                "latency": _latency_summary([float(r["latency_ms"]) for r in score_recs]),
            },
            "safety": {
                **saf_bm,
                **_calibration_summary(safety_recs, y_saf_t, SAFETY_LABELS),
                "latency": _latency_summary([float(r["latency_ms"]) for r in safety_recs]),
            },
        },
    }
    return {
        "summary": summary,
        "predictions": {
            "gate": gate_recs,
            "relation": rel_recs,
            "score": score_recs,
            "safety": safety_recs,
        },
    }


def main() -> None:
    dataset = load_devbench(BENCH_DIR)
    print(
        f"Loaded kora-devbench-zh-en-v1: "
        f"gate={len(dataset['gate'])}, relation={len(dataset['relation'])}, "
        f"score={len(dataset['score'])}, safety={len(dataset['safety'])}"
    )

    print("\n[1/2] Evaluating real compiled Kora v3.0.0 (kora-server.exe + BGE ONNX)...")
    with KoraV3Backend() as kora_v3:
        print(f"  kora-server healthy at {kora_v3.base_url} (embedder={kora_v3.embedder_id})")
        v3_res = evaluate_backend(kora_v3, dataset)
        v3_res["summary"]["embedder"] = kora_v3.embedder_id

    print("\n[2/2] Evaluating DeepSeek-Chat Oracle (logprobs single-step)...")
    ds_res = _eval_deepseek_parallel(dataset, max_workers=8)

    payload = {
        "experiment": "exp00_baselines_local",
        "benchmark": "kora-devbench-zh-en-v1",
        "results": {
            "kora-v3.0.0": v3_res,
            "deepseek-chat-oracle": ds_res,
        },
    }
    write_json(OUT_PATH, payload)
    print(f"\nSaved local exp00 results to {OUT_PATH}")
    print("\n=== Kora v3.0.0 Summary ===")
    print(json.dumps(v3_res["summary"], ensure_ascii=False, indent=2))
    print("\n=== DeepSeek Oracle Summary ===")
    print(json.dumps(ds_res["summary"], ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
