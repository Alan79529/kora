"""Single-step prefill logits backend for Qwen3-0.6B/1.7B and Cross-Encoder rerankers.

Runs zero-decode single forward passes:
- Track B (Causal LM, e.g. Qwen3-0.6B / Qwen3-1.7B): computes exact last-token logits
  over the fixed single-token ASCII option IDs and applies temperature-scaled softmax.
- Track A (Cross-Encoder, e.g. BAAI/bge-reranker-v2-m3): evaluates pairwise relevance
  and cosine/sigmoid scoring for `score` and baseline comparisons.
"""

from __future__ import annotations

import time
from typing import Any

import numpy as np

from kora_gate.metrics import softmax_logits
from kora_gate.precision import resolve_training_precision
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


class SingleStepCausalBackend:
    """Zero-decode single-prefill evaluator for Qwen3 / causal LMs (Track B Mini-Jev)."""

    def __init__(
        self,
        model_id: str,
        *,
        adapter_path: str | None = None,
        temperature: float = 1.0,
        max_length: int = 768,
        device: str | None = None,
    ) -> None:
        import torch
        from transformers import AutoModelForCausalLM, AutoTokenizer

        self.torch = torch
        self.model_id = model_id
        self.name = model_id.split("/")[-1] + (f"+{adapter_path.split('/')[-1]}" if adapter_path else "")
        self.temperature = temperature
        self.max_length = max_length
        self.device = device or ("cuda" if torch.cuda.is_available() else "cpu")

        prec = resolve_training_precision(torch, prefer_bf16=True)
        dtype = torch.bfloat16 if prec["bf16"] else (torch.float16 if prec["fp16"] else torch.float32)

        self.tokenizer = AutoTokenizer.from_pretrained(model_id, trust_remote_code=True)
        if self.tokenizer.pad_token_id is None:
            self.tokenizer.pad_token = self.tokenizer.eos_token
        self.model = AutoModelForCausalLM.from_pretrained(
            model_id,
            torch_dtype=dtype,
            trust_remote_code=True,
        ).to(self.device)
        if adapter_path:
            from peft import PeftModel

            self.model = PeftModel.from_pretrained(self.model, adapter_path)
        self.model.eval()
        self.model.config.use_cache = False

        # Pre-resolve single-token option IDs for each task (try bare and leading-space variants).
        self._option_ids: dict[TaskType, list[tuple[str, int]]] = {}
        for task, pairs in TASK_OPTIONS.items():
            resolved: list[tuple[str, int]] = []
            for code, _ in pairs:
                ids = self.tokenizer.encode(" " + code, add_special_tokens=False)
                if len(ids) != 1:
                    ids = self.tokenizer.encode(code, add_special_tokens=False)
                if len(ids) != 1:
                    raise ValueError(f"Option code {code!r} is not single-token for {model_id}: {ids}")
                resolved.append((code, int(ids[0])))
            self._option_ids[task] = resolved

    def _score_prompt(self, task: TaskType, prompt: str) -> tuple[str, dict[str, float], list[float], float]:
        torch = self.torch
        enc = self.tokenizer(
            prompt,
            return_tensors="pt",
            truncation=True,
            max_length=self.max_length,
        ).to(self.device)

        if self.device.startswith("cuda"):
            torch.cuda.synchronize()
        t0 = time.perf_counter()
        with torch.no_grad():
            out = self.model(**enc, use_cache=False)
            last_logits = out.logits[0, -1, :].float()
        if self.device.startswith("cuda"):
            torch.cuda.synchronize()
        latency_ms = (time.perf_counter() - t0) * 1000.0

        opt_pairs = self._option_ids[task]
        opt_logits = np.array([float(last_logits[tid].item()) for _, tid in opt_pairs], dtype=np.float64)
        probs_arr = softmax_logits(opt_logits, temperature=self.temperature)
        code_to_lbl = CODE_TO_LABEL[task]
        probs = {
            code_to_lbl[code]: round(float(probs_arr[i]), 6)
            for i, (code, _) in enumerate(opt_pairs)
        }
        best_idx = int(np.argmax(probs_arr))
        pred = code_to_lbl[opt_pairs[best_idx][0]]
        return pred, probs, [round(float(x), 5) for x in opt_logits.tolist()], round(latency_ms, 2)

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

    def predict_score_group(self, group: ScoreGroupSample) -> dict[str, Any]:
        scores: dict[str, float] = {}
        cand_preds: dict[str, dict[str, Any]] = {}
        total_lat = 0.0
        for cand in group.candidates:
            prompt = format_score_prompt(
                group.query,
                cand.text,
                query_timestamp=group.query_timestamp,
                candidate_timestamp=cand.timestamp,
                candidate_kind=cand.kind,
            )
            pred, probs, logits, lat = self._score_prompt("score", prompt)
            scores[cand.cand_id] = float(probs["RELEVANT"])
            cand_preds[cand.cand_id] = {"pred": pred, "probs": probs, "logits": logits}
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


class CrossEncoderRerankerBackend:
    """Off-the-shelf Cross-Encoder baseline (e.g., BAAI/bge-reranker-v2-m3) for `score`."""

    def __init__(self, model_id: str = "BAAI/bge-reranker-v2-m3", *, device: str | None = None) -> None:
        import torch
        from transformers import AutoModelForSequenceClassification, AutoTokenizer

        self.torch = torch
        self.model_id = model_id
        self.name = model_id.split("/")[-1]
        self.device = device or ("cuda" if torch.cuda.is_available() else "cpu")
        self.tokenizer = AutoTokenizer.from_pretrained(model_id)
        self.model = AutoModelForSequenceClassification.from_pretrained(model_id).to(self.device)
        self.model.eval()

    def predict_score_group(self, group: ScoreGroupSample) -> dict[str, Any]:
        torch = self.torch
        pairs = [[group.query, cand.text] for cand in group.candidates]
        enc = self.tokenizer(
            pairs,
            padding=True,
            truncation=True,
            max_length=512,
            return_tensors="pt",
        ).to(self.device)
        if self.device.startswith("cuda"):
            torch.cuda.synchronize()
        t0 = time.perf_counter()
        with torch.no_grad():
            raw_logits = self.model(**enc).logits.view(-1).float()
            probs = torch.sigmoid(raw_logits).cpu().numpy()
        if self.device.startswith("cuda"):
            torch.cuda.synchronize()
        latency_ms = (time.perf_counter() - t0) * 1000.0

        scores: dict[str, float] = {}
        cand_preds: dict[str, dict[str, Any]] = {}
        for cand, p in zip(group.candidates, probs, strict=True):
            pf = float(p)
            scores[cand.cand_id] = round(pf, 6)
            cand_preds[cand.cand_id] = {
                "pred": "RELEVANT" if pf >= 0.5 else "IRRELEVANT",
                "probs": {"RELEVANT": round(pf, 6), "IRRELEVANT": round(1.0 - pf, 6)},
            }
        ranked_ids = sorted(scores, key=lambda cid: scores[cid], reverse=True)
        cand_map = {c.cand_id: c for c in group.candidates}
        ranked_grades = [cand_map[cid].relevance_grade for cid in ranked_ids]
        return {
            "id": group.id,
            "ranked_ids": ranked_ids,
            "scores": scores,
            "cand_preds": cand_preds,
            "ranked_grades": ranked_grades,
            "latency_ms": round(latency_ms, 2),
        }
