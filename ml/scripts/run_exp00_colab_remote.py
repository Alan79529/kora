"""Colab L4 remote runner for exp00 zero-shot SLM baselines + general-nli-guard-v1.

Evaluates on the SAME Colab L4 GPU:
1. Qwen/Qwen3-0.6B (zero-shot single-step prefill logits)
2. Qwen/Qwen3-1.7B (zero-shot single-step prefill logits)
3. BAAI/bge-reranker-v2-m3 (zero-shot cross-encoder on `score`)
Also evaluates Qwen3-0.6B & Qwen3-1.7B on a 100-item `general-nli-guard-v1` (OCNLI + ANLI)
slice so we have a frozen anti-forgetting guardrail baseline before any fine-tuning.
"""

from __future__ import annotations

import argparse
import gc
import json
import platform
from pathlib import Path
from typing import Any

import torch

from kora_gate.backends.hf_single_step import (
    CrossEncoderRerankerBackend,
    SingleStepCausalBackend,
)
from kora_gate.eval_runner import evaluate_backend, load_devbench, write_json
from kora_gate.metrics import multiclass_classification_metrics
from kora_gate.schema import RelationSample


def _load_or_build_nli_guard(guard_path: Path) -> list[dict[str, Any]]:
    """Build or load a deterministic 100-sample OCNLI (50) + ANLI-R2 (50) guard set."""
    if guard_path.is_file():
        return [json.loads(line) for line in guard_path.read_text(encoding="utf-8").splitlines() if line.strip()]

    from datasets import load_dataset

    items: list[dict[str, Any]] = []
    # 50 Chinese NLI samples from clue/ocnli validation
    try:
        ocnli = load_dataset("clue", "ocnli", split="validation")
        label_map = {0: "ENTAILMENT", 1: "NEUTRAL", 2: "CONTRADICTION"}
        for idx, row in enumerate(ocnli.select(range(min(50, len(ocnli))))):
            lbl = label_map.get(int(row["label"]), "NEUTRAL")
            items.append(
                {
                    "id": f"ocnli_{idx + 1:03d}",
                    "source": "ocnli",
                    "premise": str(row["sentence1"]),
                    "hypothesis": str(row["sentence2"]),
                    "label": lbl,
                }
            )
    except Exception as err:
        print(f"[warn] OCNLI load failed ({err}); continuing with ANLI only")

    # 50 adversarial English NLI samples from facebook/anli dev_r2
    try:
        anli = load_dataset("facebook/anli", split="dev_r2")
        label_map_en = {0: "ENTAILMENT", 1: "NEUTRAL", 2: "CONTRADICTION"}
        for idx, row in enumerate(anli.select(range(min(50, len(anli))))):
            lbl = label_map_en.get(int(row["label"]), "NEUTRAL")
            items.append(
                {
                    "id": f"anli_{idx + 1:03d}",
                    "source": "anli_r2",
                    "premise": str(row["premise"]),
                    "hypothesis": str(row["hypothesis"]),
                    "label": lbl,
                }
            )
    except Exception as err:
        print(f"[warn] ANLI load failed ({err})")

    guard_path.parent.mkdir(parents=True, exist_ok=True)
    with guard_path.open("w", encoding="utf-8") as f:
        for item in items:
            f.write(json.dumps(item, ensure_ascii=False) + "\n")
    return items


def _eval_nli_guard(backend: SingleStepCausalBackend, items: list[dict[str, Any]]) -> dict[str, Any]:
    """Evaluate zero-shot 3-way NLI via Relation prompt mapped cleanly to 3 NLI classes."""
    if not items:
        return {"n": 0}
    y_true: list[str] = []
    y_pred: list[str] = []
    for item in items:
        # Map 3-way NLI onto relation prompt cleanly using option logits for A/C/E:
        # A=CONTRADICT -> CONTRADICTION, C=DUPLICATE/ENTAIL -> ENTAILMENT, E=UNRELATED/NEUTRAL -> NEUTRAL
        sample = RelationSample(
            id=item["id"],
            old_memory=item["premise"],
            new_memory=item["hypothesis"],
            label="CONTRADICT",  # placeholder; we read 3-way probabilities directly
        )
        res = backend.predict_relation(sample)
        probs = res["probs"]
        three = {
            "CONTRADICTION": probs.get("CONTRADICT", 0.0),
            "ENTAILMENT": probs.get("DUPLICATE", 0.0) + probs.get("COMPLEMENT", 0.0) * 0.5,
            "NEUTRAL": probs.get("UNRELATED", 0.0) + probs.get("COMPLEMENT", 0.0) * 0.5,
        }
        pred = max(three, key=lambda k: three[k])
        y_true.append(item["label"])
        y_pred.append(pred)
    return multiclass_classification_metrics(
        y_true, y_pred, ["ENTAILMENT", "NEUTRAL", "CONTRADICTION"]
    )


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--bench-dir", type=Path, required=True)
    parser.add_argument("--guard-path", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--qwen06-path", type=str, default="Qwen/Qwen3-0.6B")
    parser.add_argument("--qwen17-path", type=str, default="Qwen/Qwen3-1.7B")
    parser.add_argument("--reranker-path", type=str, default="BAAI/bge-reranker-v2-m3")
    args = parser.parse_args()

    gpu_name = torch.cuda.get_device_name(0) if torch.cuda.is_available() else "cpu"
    print(f"Running exp00 Colab baselines on device={gpu_name}, python={platform.python_version()}")

    dataset = load_devbench(args.bench_dir)
    nli_guard = _load_or_build_nli_guard(args.guard_path)
    print(f"Loaded devbench + general-nli-guard-v1 ({len(nli_guard)} items)")

    results: dict[str, Any] = {}
    if args.output.is_file():
        try:
            existing = json.loads(args.output.read_text(encoding="utf-8"))
            results = dict(existing.get("results") or {})
            print(f"Resuming with already-completed models: {list(results.keys())}", flush=True)
        except Exception:
            results = {}

    def _checkpoint() -> None:
        payload = {
            "experiment": "exp00_baselines_colab",
            "benchmark": "kora-devbench-zh-en-v1",
            "device": gpu_name,
            "results": results,
        }
        write_json(args.output, payload)

    for model_key, model_path in (
        ("Qwen/Qwen3-0.6B", args.qwen06_path),
        ("Qwen/Qwen3-1.7B", args.qwen17_path),
    ):
        if model_key in results:
            print(f"\n>>> Skipping already-completed {model_key}", flush=True)
            continue
        print(f"\n>>> Evaluating {model_key} ({model_path})...", flush=True)
        backend = SingleStepCausalBackend(model_path)
        res = evaluate_backend(backend, dataset)
        res["summary"]["general_nli_guard_v1"] = _eval_nli_guard(backend, nli_guard)
        results[model_key] = res
        _checkpoint()
        print(json.dumps(res["summary"], ensure_ascii=False, indent=2), flush=True)
        del backend
        gc.collect()
        if torch.cuda.is_available():
            torch.cuda.empty_cache()

    if "BAAI/bge-reranker-v2-m3" not in results:
        print(f"\n>>> Evaluating BAAI/bge-reranker-v2-m3 ({args.reranker_path})...", flush=True)
        reranker = CrossEncoderRerankerBackend(args.reranker_path)
        rerank_res = evaluate_backend(reranker, dataset, tasks=("score",))
        results["BAAI/bge-reranker-v2-m3"] = rerank_res
        _checkpoint()
        print(json.dumps(rerank_res["summary"], ensure_ascii=False, indent=2), flush=True)

    _checkpoint()
    print(f"\nSaved SLM exp00 results to {args.output}", flush=True)


if __name__ == "__main__":
    main()
