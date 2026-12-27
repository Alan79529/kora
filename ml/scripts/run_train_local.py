"""Run one or more Kora-Gate YAML experiment configs sequentially on local GPU."""

from __future__ import annotations

import json
import sys
from pathlib import Path

from kora_gate.train import load_train_config, run_training


def _compact_eval(block: dict) -> dict:
    tasks = block.get("tasks", {})
    out = {}
    if "gate" in tasks:
        g = tasks["gate"]
        out["gate"] = {
            "f1": g["f1"],
            "abst_prec": g["abstention_precision"],
            "abst_rec": g["abstention_recall"],
            "ece": g["ece"],
        }
    if "relation" in tasks:
        r = tasks["relation"]
        out["relation"] = {"acc": r["accuracy"], "macro_f1": r["macro_f1"], "ece": r["ece"]}
    if "score" in tasks:
        s = tasks["score"]
        pw = s.get("pointwise") or {}
        out["score"] = {
            "mrr": s["mrr"],
            "ndcg@3": s["ndcg@3"],
            "rec@3": s["recall@3"],
            "pw_f1": pw.get("f1"),
            "pw_fpr": pw.get("fpr"),
            "pw_ece": pw.get("ece"),
        }
    if "safety" in tasks:
        sf = tasks["safety"]
        out["safety"] = {"rec": sf["recall"], "fpr": sf["fpr"], "ece": sf["ece"]}
    guard = block.get("general_nli_guard_v1")
    if guard and guard.get("n", 0) > 0:
        out["nli_guard_f1"] = guard["macro_f1"]
    return out


def main() -> None:
    if len(sys.argv) < 2:
        raise SystemExit("Usage: run_train_local.py <config1.yaml> [config2.yaml ...]")
    for arg in sys.argv[1:]:
        cfg = load_train_config(Path(arg))
        print(f"\n==================== RUNNING {cfg.exp_name} ====================", flush=True)
        summary = run_training(cfg)
        print(f"[{cfg.exp_name}] calibration={summary.get('calibration', {}).get('per_task')}", flush=True)
        print(f"[{cfg.exp_name}] RAW_T1={json.dumps(_compact_eval(summary['eval_raw_t1']), ensure_ascii=False)}", flush=True)
        print(f"[{cfg.exp_name}] CAL   ={json.dumps(_compact_eval(summary['eval_calibrated']), ensure_ascii=False)}", flush=True)


if __name__ == "__main__":
    main()
