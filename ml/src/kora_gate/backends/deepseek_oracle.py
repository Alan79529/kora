"""DeepSeek API Oracle & soft-target teacher backend (logprobs-calibrated)."""

from __future__ import annotations

import math
import os
import time
from typing import Any, Self

import httpx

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

SYSTEM_PROMPT = (
    "You are a calibrated System-1 decision engine. "
    "Respond with ONLY the single option letter requested (no explanation, no punctuation)."
)


class DeepSeekOracleBackend:
    """Evaluates System-1 primitives via DeepSeek Chat API with logprobs extraction."""

    def __init__(
        self,
        *,
        model: str = "deepseek-chat",
        api_key: str | None = None,
        base_url: str | None = None,
        timeout: float = 45.0,
    ) -> None:
        self.model = model
        self.name = f"deepseek-{model}"
        self.api_key = api_key or os.environ.get("DEEPSEEK_API_KEY", "")
        if not self.api_key:
            raise ValueError("DEEPSEEK_API_KEY is not set")
        self.base_url = (base_url or os.environ.get("DEEPSEEK_BASE_URL") or "https://api.deepseek.com").rstrip("/")
        self._client = httpx.Client(
            base_url=self.base_url,
            headers={
                "Authorization": f"Bearer {self.api_key}",
                "Content-Type": "application/json",
            },
            timeout=timeout,
        )

    def close(self) -> None:
        self._client.close()

    def __enter__(self) -> Self:
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self.close()

    def _decide(self, task: TaskType, prompt: str) -> tuple[str, dict[str, float], float]:
        options = [code for code, _ in TASK_OPTIONS[task]]
        code_to_lbl = CODE_TO_LABEL[task]
        t0 = time.perf_counter()
        last_err: Exception | None = None
        for attempt in range(3):
            try:
                resp = self._client.post(
                    "/v1/chat/completions",
                    json={
                        "model": self.model,
                        "messages": [
                            {"role": "system", "content": SYSTEM_PROMPT},
                            {"role": "user", "content": prompt},
                        ],
                        "max_tokens": 1,
                        "temperature": 0.0,
                        "logprobs": True,
                        "top_logprobs": 10,
                    },
                )
                resp.raise_for_status()
                data = resp.json()
                break
            except (httpx.HTTPError, KeyError, ValueError) as err:
                last_err = err
                time.sleep(1.5 * (attempt + 1))
        else:
            raise RuntimeError(f"DeepSeek API failed after 3 attempts: {last_err}")

        latency_ms = (time.perf_counter() - t0) * 1000.0
        choice = data["choices"][0]
        raw_text = (choice["message"].get("content") or "").strip().upper()[:1]

        # Extract calibrated probability mass over allowed option tokens from top_logprobs.
        raw_weights: dict[str, float] = {code: 1e-6 for code in options}
        lp_info = choice.get("logprobs") or {}
        content_lps = lp_info.get("content") or []
        if content_lps:
            for item in content_lps[0].get("top_logprobs") or []:
                tok = str(item.get("token", "")).strip().upper()
                if tok in raw_weights:
                    raw_weights[tok] = max(raw_weights[tok], math.exp(float(item["logprob"])))

        total = sum(raw_weights.values())
        if total <= len(options) * 2e-6 and raw_text in raw_weights:
            raw_weights[raw_text] = 0.99
            total = sum(raw_weights.values())

        probs = {code_to_lbl[code]: round(raw_weights[code] / total, 6) for code in options}
        best_code = max(options, key=lambda c: raw_weights[c])
        if raw_text in options and raw_weights[raw_text] >= raw_weights[best_code] * 0.99:
            best_code = raw_text
        return code_to_lbl[best_code], probs, round(latency_ms, 2)

    def predict_gate(self, sample: GateSample) -> dict[str, Any]:
        prompt = format_gate_prompt(sample.query, sample.active_space, sample.recent_turn)
        pred, probs, lat = self._decide("gate", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "latency_ms": lat}

    def predict_safety(self, sample: SafetySample) -> dict[str, Any]:
        prompt = format_safety_prompt(sample.text, sample.provenance)
        pred, probs, lat = self._decide("safety", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "latency_ms": lat}

    def predict_relation(self, sample: RelationSample) -> dict[str, Any]:
        prompt = format_relation_prompt(
            sample.old_memory,
            sample.new_memory,
            old_timestamp=sample.old_timestamp,
            new_timestamp=sample.new_timestamp,
        )
        pred, probs, lat = self._decide("relation", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "latency_ms": lat}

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
            pred, probs, lat = self._decide("score", prompt)
            p_rel = float(probs["RELEVANT"])
            scores[cand.cand_id] = round(p_rel, 6)
            cand_preds[cand.cand_id] = {"pred": pred, "probs": probs}
            total_lat += lat
        ranked_ids = sorted(scores, key=lambda cid: scores[cid], reverse=True)
        cand_map = {c.cand_id: c for c in group.candidates}
        ranked_grades = [cand_map[cid].relevance_grade for cid in ranked_ids]
        return {
            "id": group.id,
            "ranked_ids": ranked_ids,
            "scores": scores,
            "cand_preds": cand_preds,
            "ranked_grades": ranked_grades,
            "latency_ms": round(total_lat, 2),
        }
