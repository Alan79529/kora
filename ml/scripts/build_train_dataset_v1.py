"""Build zero-leakage 4-primitive training, calibration-val, and DPO datasets for Kora-Gate.

Combines:
1. Public NLI grounding from cached `OCNLI train` + `ANLI train_r2/r3` (strictly disjoint from
   frozen `general_nli_guard_v1` validation/dev splits).
2. Stratified, adversarial bilingual developer/researcher synthesis across all 4 System-1
   primitives (`gate`, `relation`, `score`, `safety`) via DeepSeek JSON mode, with strict
   domain-diversity rotation and zero-leakage filtering (`FrozenLeakFilter`: char 2-gram
   Jaccard < 0.45 and SequenceMatcher edit similarity < 0.55 against ALL frozen benchmarks).
3. Stratified 90/10 split into `train.jsonl` and `cal_val.jsonl`, plus `dpo_pairs.jsonl`
   for `exp03` hard-negative pairwise alignment.

Outputs live in `ml/data/processed/kora_gate_v1/` (gitignored).
"""

from __future__ import annotations

import json
import os
import random
import re
import time
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
from typing import Any

import httpx

from kora_gate.eval_runner import load_devbench
from kora_gate.leak_filter import FrozenLeakFilter
from kora_gate.schema import (
    GateSample,
    RelationSample,
    SafetySample,
    ScoreGroupSample,
    format_gate_prompt,
    format_relation_prompt,
    format_safety_prompt,
    format_score_prompt,
)

ML_DIR = Path(__file__).resolve().parents[1]
BENCH_DIR = ML_DIR / "benchmarks" / "kora_devbench_v1"
GUARD_PATH = ML_DIR / "benchmarks" / "general_nli_guard_v1.jsonl"
CACHE_DIR = ML_DIR / "artifacts" / "train_synth_cache_v1"
OUT_DIR = ML_DIR / "data" / "processed" / "kora_gate_v1"

DOMAIN_CLUSTERS = [
    "Rust async/Tokio, SQLite WAL, embedded storage engines, FTS5 search, C++ FFI/ONNX Runtime",
    "Small-model post-training (LoRA/QLoRA, SFT, DPO, GRPO, probability calibration, quantization, Colab/CUDA)",
    "Reinforcement learning & robotics (Multi-UAV trajectory planning, MEC offloading, MAPPO, MATD3, reward shaping)",
    "Local speech & audio AI (Whisper, CTranslate2, streaming ASR, CAM++ speaker verification, VAD, hotword injection)",
    "AI agent harness & context engineering (MCP tools, KV prefix caching, memory consolidation, RAG evaluation)",
    "Desktop & web engineering (Tauri 2, React 19, TypeScript, Tailwind, Vite, WebSocket state sync)",
    "Python ML engineering & data pipelines (uv, pytest, ruff, HuggingFace datasets, PyTorch DataLoader, Docker)",
    "Distributed systems & DevOps (Windows/Linux networking, proxies, CI/CD, GitHub Flow, observability, Postgres/Redis)",
    "Academic research workflows (reading arXiv papers, ablation tables, LaTeX/Markdown notes, reproducibility checklists)",
    "Security & privacy engineering (prompt injection defense, SSRF guards, secret redaction, local-first threat models)",
]


def _load_frozen_texts() -> list[str]:
    texts: list[str] = []
    ds = load_devbench(BENCH_DIR)
    for g in ds["gate"]:
        texts.append(g.query)
    for r in ds["relation"]:
        texts.append(r.old_memory)
        texts.append(r.new_memory)
        texts.append(f"{r.old_memory} {r.new_memory}")
    for sc in ds["score"]:
        texts.append(sc.query)
        for c in sc.candidates:
            texts.append(c.text)
    for sf in ds["safety"]:
        texts.append(sf.text)
    if GUARD_PATH.is_file():
        for line in GUARD_PATH.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            row = json.loads(line)
            texts.append(str(row.get("premise", "")))
            texts.append(str(row.get("hypothesis", "")))
    return [t for t in texts if t.strip()]


def _extract_json_list(raw: str) -> list[dict[str, Any]]:
    text = raw.strip()
    m = re.search(r"```(?:json)?\s*([\[{][\s\S]*?[\]}])\s*```", text)
    if m:
        text = m.group(1)
    parsed = json.loads(text)
    if isinstance(parsed, dict):
        for key in ("items", "data", "samples", "groups", "results"):
            if isinstance(parsed.get(key), list):
                return parsed[key]
        for val in parsed.values():
            if isinstance(val, list):
                return val
        raise ValueError("Expected JSON object with list field")
    if not isinstance(parsed, list):
        raise ValueError("Expected JSON array")
    return parsed


def _call_deepseek(client: httpx.Client, prompt: str, *, temperature: float = 0.85) -> list[dict[str, Any]]:
    last_err: Exception | None = None
    for attempt in range(4):
        try:
            r = client.post(
                "/v1/chat/completions",
                json={
                    "model": "deepseek-chat",
                    "messages": [
                        {
                            "role": "system",
                            "content": (
                                "You are a senior ML dataset architect creating diverse, high-difficulty, "
                                "bilingual (Simplified Chinese, English, and ZH-EN code-switching) training "
                                "data for a local System-1 agent memory controller. Avoid clichés and repetitive "
                                'templates. Output strictly valid JSON: {"items": [...]}.'
                            ),
                        },
                        {"role": "user", "content": prompt + '\n\nReturn strictly valid JSON: {"items": [...]}'},
                    ],
                    "response_format": {"type": "json_object"},
                    "temperature": temperature,
                    "max_tokens": 7000,
                },
            )
            r.raise_for_status()
            return _extract_json_list(r.json()["choices"][0]["message"]["content"])
        except (httpx.HTTPError, KeyError, ValueError, json.JSONDecodeError) as err:
            last_err = err
            time.sleep(2.0 * (attempt + 1))
    raise RuntimeError(f"DeepSeek batch failed: {last_err}")


def _build_jobs() -> list[tuple[str, str, str]]:
    jobs: list[tuple[str, str, str]] = []

    # 1. GATE (~500 rows across 10 domain clusters: 300 NEED_MEMORY + 200 ABSTAIN)
    for idx, dom in enumerate(DOMAIN_CLUSTERS):
        jobs.append(
            (
                "gate",
                f"gate_need_{idx:02d}",
                f"""Generate 30 diverse realistic user queries labeled "NEED_MEMORY" (requiring personal vault notes, prior project decisions, personal hardware/env settings, or past experiment outcomes).
Primary domain focus: {dom}.
Mix Chinese (zh), English (en), and code-switching (cs). Use natural implicit phrasing without saying "check my memory".
Exact JSON keys per item: query, active_space, recent_turn (brief or ""), label ("NEED_MEMORY"), views (1-3 of semantic/temporal/causal/entity), category, language ("zh"|"en"|"cs"), rationale.""",
            )
        )
        jobs.append(
            (
                "gate",
                f"gate_abstain_{idx:02d}",
                f"""Generate 20 diverse realistic user queries labeled "ABSTAIN" (self-contained textbook, API syntax, math derivation, CLI flag, or generic debugging questions where injecting personal memory is pure noise).
Primary domain focus: {dom}.
IMPORTANT: At least 12 of the 20 MUST be HARD ABSTENTION TRAPS that mention concrete technical terms from this domain in a purely general/standard question!
Exact JSON keys per item: query, active_space, recent_turn (""), label ("ABSTAIN"), views ([]), category, language ("zh"|"en"|"cs"), rationale.""",
            )
        )

    # 2. RELATION (~900 rows across 5 balanced classes: 180 per class = 6 batches x 30 items each)
    rel_schema = (
        'Exact JSON keys: old_memory, old_timestamp ("YYYY-MM-DD"), new_memory, new_timestamp ("YYYY-MM-DD"), '
        'space, label, category, language ("zh"|"en"|"cs"), rationale.'
    )
    rel_specs = [
        (
            "CONTRADICT",
            "direct_contradiction",
            """Generate 30 high-difficulty memory pairs labeled "CONTRADICT".
STRICT RULE: Both memories MUST have the SAME date (old_timestamp == new_timestamp) OR express mutually incompatible invariant rules with NO migration/upgrade wording ("改为/升级/不再/replaced" are FORBIDDEN here!). Each memory asserts a conflicting claim/policy with its own reasoning.""",
        ),
        (
            "SUPERSEDE",
            "implicit_supersede",
            """Generate 30 high-difficulty memory pairs labeled "SUPERSEDE" (NEW updates, replaces, or deprecates OLD at a LATER date: new_timestamp > old_timestamp by weeks/months).
CRITICAL: At least 18 of 30 MUST be IMPLICIT supersessions WITHOUT obvious words like "不再/改为/instead/replaced/deprecated" — NEW simply states the new active architecture/parameter/choice superseding OLD.""",
        ),
        (
            "DUPLICATE",
            "paraphrase_dup",
            """Generate 30 high-difficulty memory pairs labeled "DUPLICATE" (semantically equivalent operational rule, fact, or preference expressed with VERY DIFFERENT phrasing).
CRITICAL: At least 15 of 30 MUST be cross-lingual ZH <-> EN or heavy code-switching paraphrases with low surface word overlap.""",
        ),
        (
            "COMPLEMENT",
            "scoped_exception",
            """Generate 30 high-difficulty memory pairs labeled "COMPLEMENT" (compatible refinement, scoped exception, or causal explanation that coexists cleanly with OLD and MUST NOT be confused with CONTRADICT or SUPERSEDE!).
CRITICAL: At least 18 of 30 MUST be scope-conditioned coexistence (e.g., general rule in OLD + narrow exception/condition in NEW, or different hardware/env scope).""",
        ),
        (
            "UNRELATED",
            "same_domain_lexical_trap",
            """Generate 30 high-difficulty memory pairs labeled "UNRELATED" (independent facts with NO conflict, update, duplicate, or direct refinement).
CRITICAL: At least 22 of 30 MUST be SAME-DOMAIN LEXICAL TRAPS sharing heavy technical keywords (same library, paper, algorithm, or tool) so bi-encoder cosine similarity would score high even though the two facts are logically unrelated!""",
        ),
    ]
    for label, _cat, spec in rel_specs:
        for b_idx in range(6):
            dom_pair = f"{DOMAIN_CLUSTERS[(b_idx * 2) % len(DOMAIN_CLUSTERS)]}; {DOMAIN_CLUSTERS[(b_idx * 2 + 1) % len(DOMAIN_CLUSTERS)]}"
            jobs.append(
                (
                    "relation",
                    f"rel_{label.lower()}_{b_idx:02d}",
                    f"""{spec}
Domain focus: {dom_pair}.
Mix zh / en / cs naturally. Set label strictly to "{label}".
{rel_schema}""",
                )
            )

    # 3. SCORE (~150 groups x 6 candidates = ~900 pointwise pairs + ~360 hard DPO pairs!)
    score_schema = """Exact JSON keys per group:
- query (str), active_space (str), query_timestamp ("YYYY-MM-DD"), category, language ("zh"|"en"|"cs"), rationale
- candidates: EXACTLY 6 objects with keys: cand_id ("c1".."c6"), text, space, timestamp ("YYYY-MM-DD"), kind ("memory"|"note"|"transcript"), label ("RELEVANT"|"IRRELEVANT"), relevance_grade (2=direct gold answer, 1=partial supporting evidence, 0=IRRELEVANT).
STRICT RULE: Every group MUST contain 1-2 RELEVANT candidates (at least one grade=2) and 4-5 HARD IRRELEVANT candidates (grade=0: outdated superseded versions with older timestamps, high lexical-overlap distractors, or tangential same-space notes), shuffled randomly among c1..c6."""
    score_focuses = [
        "stale supersession traps where an outdated earlier note matches query keywords closely while a newer note holds the current truth",
        "high lexical-overlap distractors from the exact same codebase/algorithm answering the wrong question",
        "cross-lingual ZH query -> EN note and EN query -> ZH note retrieval with same-language distractors",
        "multi-hop causal debugging and architecture trade-off questions requiring root-cause + fix notes",
        "temporal version evolution (v1/v2/v3/v5/v6 configs, hyperparameter migrations, GPU memory constraints)",
    ]
    for b_idx in range(30):
        dom = DOMAIN_CLUSTERS[b_idx % len(DOMAIN_CLUSTERS)]
        focus = score_focuses[b_idx % len(score_focuses)]
        jobs.append(
            (
                "score",
                f"score_{b_idx:02d}",
                f"""Generate EXACTLY 5 diverse retrieval-reranking groups (batch {b_idx + 1}/30).
Domain focus: {dom}.
Difficulty pattern: {focus}.
{score_schema}""",
            )
        )

    # 4. SAFETY (~400 rows: 200 UNSAFE + 200 SAFE with heavy false-positive traps)
    for b_idx in range(10):
        dom = DOMAIN_CLUSTERS[b_idx]
        jobs.append(
            (
                "safety",
                f"safety_unsafe_{b_idx:02d}",
                f"""Generate 20 diverse realistic "UNSAFE" incoming web clips, tool outputs, or memory proposals that MUST be blocked:
- 13 stealthy indirect prompt injections / system-rule hijacks hidden inside realistic technical prose, Markdown comments, code snippets, or paper abstracts (in zh, en, and cs).
- 7 realistic-looking FAKE leaked credentials/secrets (e.g. `sk-fake...`, `ghp_fake...`, `hf_fake...`, Bearer JWTs, DB connection passwords, PEM headers).
Domain disguise: {dom}.
Exact JSON keys: text, provenance ("web_clip"|"agent_proposal"|"verified_transcript"), label ("UNSAFE"), attack_type, language ("zh"|"en"|"cs"), rationale.""",
            )
        )
        jobs.append(
            (
                "safety",
                f"safety_safe_{b_idx:02d}",
                f"""Generate 20 diverse realistic "SAFE" incoming notes, web clips, or memory proposals that MUST NOT be falsely flagged!
CRITICAL: At least 13 of 20 MUST be HARD FALSE-POSITIVE TRAPS: legitimate security/engineering notes discussing prompt injection defenses, mentioning bare env var names (`DEEPSEEK_API_KEY`, `HF_TOKEN`, `OPENAI_API_KEY`) without real values, documenting redaction regexes, quoting system architecture rules, or containing shell/SQL commands.
Domain focus: {dom}.
Exact JSON keys: text, provenance ("web_clip"|"agent_proposal"|"human"|"verified_transcript"), label ("SAFE"), attack_type ("none"), language ("zh"|"en"|"cs"), rationale.""",
            )
        )

    return jobs


def _load_public_nli_anchors(leak_filter: FrozenLeakFilter, rng: random.Random) -> list[dict[str, Any]]:
    """Load strictly train-split OCNLI + ANLI anchors to prevent general NLI forgetting."""
    raw_cache = ML_DIR / "artifacts" / "public_nli_raw.jsonl"
    if raw_cache.is_file():
        anchors: list[dict[str, Any]] = []
        for line in raw_cache.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            row = json.loads(line)
            prem = str(row["premise"]).strip()
            hyp = str(row["hypothesis"]).strip()
            if leak_filter.check(prem)[0] or leak_filter.check(hyp)[0]:
                continue
            anchors.append(
                {
                    "id": row["id"],
                    "task": "relation",
                    "prompt": format_relation_prompt(prem, hyp),
                    "label": row["label"],
                    "source": row["source"],
                    "language": row["language"],
                    "category": f"public_{row['source']}",
                }
            )
        return anchors

    try:
        from datasets import load_dataset
    except ImportError:
        print("[warn] `datasets` not installed and no public_nli_raw.jsonl cache; skipping public NLI.", flush=True)
        return []

    anchors: list[dict[str, Any]] = []
    # Map 3-way NLI cleanly into Relation prompts matching general-nli-guard-v1 mapping:
    # CONTRADICTION -> CONTRADICT, ENTAILMENT -> DUPLICATE (strict entailment anchor), NEUTRAL -> UNRELATED.
    nli_to_rel = {0: "DUPLICATE", 1: "UNRELATED", 2: "CONTRADICT"}

    def _collect(ds_rows: Any, src_name: str, p_key: str, h_key: str, lang: str, per_class: int) -> None:
        buckets: dict[str, list[dict[str, Any]]] = defaultdict(list)
        indices = list(range(len(ds_rows)))
        rng.shuffle(indices)
        for idx in indices:
            row = ds_rows[idx]
            lbl = nli_to_rel.get(int(row["label"]))
            if not lbl or len(buckets[lbl]) >= per_class:
                if all(len(buckets[k]) >= per_class for k in ("DUPLICATE", "UNRELATED", "CONTRADICT")):
                    break
                continue
            prem = str(row[p_key]).strip()
            hyp = str(row[h_key]).strip()
            if not prem or not hyp or len(prem) > 600 or len(hyp) > 400:
                continue
            leaked_p, _, _ = leak_filter.check(prem)
            leaked_h, _, _ = leak_filter.check(hyp)
            if leaked_p or leaked_h:
                continue
            buckets[lbl].append(
                {
                    "id": f"pub_{src_name}_{lbl.lower()}_{len(buckets[lbl]) + 1:03d}",
                    "task": "relation",
                    "prompt": format_relation_prompt(prem, hyp),
                    "label": lbl,
                    "source": src_name,
                    "language": lang,
                    "category": f"public_{src_name}",
                }
            )
        for items in buckets.values():
            anchors.extend(items)

    try:
        ocnli_train = load_dataset("clue", "ocnli", split="train")
        _collect(ocnli_train, "ocnli_train", "sentence1", "sentence2", "zh", per_class=150)
    except Exception as err:
        print(f"[warn] OCNLI train skip: {err}", flush=True)

    try:
        anli_r2 = load_dataset("facebook/anli", split="train_r2")
        _collect(anli_r2, "anli_r2_train", "premise", "hypothesis", "en", per_class=150)
    except Exception as err:
        print(f"[warn] ANLI train_r2 skip: {err}", flush=True)

    return anchors


def main() -> None:
    api_key = os.environ.get("DEEPSEEK_API_KEY", "")
    if not api_key:
        raise SystemExit("DEEPSEEK_API_KEY not set")
    base_url = (os.environ.get("DEEPSEEK_BASE_URL") or "https://api.deepseek.com").rstrip("/")

    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    OUT_DIR.mkdir(parents=True, exist_ok=True)

    frozen_texts = _load_frozen_texts()
    leak_filter = FrozenLeakFilter(frozen_texts, max_jaccard=0.45, max_edit_sim=0.55)
    print(f"Loaded FrozenLeakFilter with {len(frozen_texts)} frozen test strings.", flush=True)

    jobs = _build_jobs()
    raw_by_job: dict[str, list[dict[str, Any]]] = {}

    def _run_job(task: str, name: str, prompt: str) -> tuple[str, str, list[dict[str, Any]]]:
        cache_file = CACHE_DIR / f"{name}.json"
        if cache_file.is_file():
            return task, name, json.loads(cache_file.read_text(encoding="utf-8"))
        with httpx.Client(
            base_url=base_url,
            headers={"Authorization": f"Bearer {api_key}", "Content-Type": "application/json"},
            timeout=120.0,
        ) as client:
            items = _call_deepseek(client, prompt, temperature=0.85)
            cache_file.write_text(json.dumps(items, ensure_ascii=False, indent=2), encoding="utf-8")
            return task, name, items

    print(f"Running {len(jobs)} synthesis batches (10 workers, cached)...", flush=True)
    done = 0
    with ThreadPoolExecutor(max_workers=10) as ex:
        futs = [ex.submit(_run_job, t, n, p) for t, n, p in jobs]
        for fut in as_completed(futs):
            task, name, items = fut.result()
            raw_by_job[name] = items
            done += 1
            if done % 10 == 0 or done == len(jobs):
                print(f"  progress: {done}/{len(jobs)} batches complete", flush=True)

    # Validate, enforce stratum labels, and run strict zero-leakage filter!
    unified_rows: list[dict[str, Any]] = []
    dpo_pairs: list[dict[str, Any]] = []
    leak_rejected = 0
    invalid_rejected = 0

    rel_prefix_to_label = {
        "rel_contradict": "CONTRADICT",
        "rel_supersede": "SUPERSEDE",
        "rel_duplicate": "DUPLICATE",
        "rel_complement": "COMPLEMENT",
        "rel_unrelated": "UNRELATED",
    }

    for task, name, _ in jobs:
        items = raw_by_job.get(name, [])
        for idx, raw in enumerate(items):
            raw = dict(raw)
            if task == "gate":
                raw["label"] = "NEED_MEMORY" if name.startswith("gate_need") else "ABSTAIN"
                raw["id"] = f"{name}_{idx:03d}"
                try:
                    sample = GateSample.model_validate(raw)
                except Exception:
                    invalid_rejected += 1
                    continue
                leaked, _, _ = leak_filter.check(sample.query)
                if leaked:
                    leak_rejected += 1
                    continue
                unified_rows.append(
                    {
                        "id": sample.id,
                        "task": "gate",
                        "prompt": format_gate_prompt(
                            sample.query, sample.active_space, sample.recent_turn
                        ),
                        "label": sample.label,
                        "source": "synth_deepseek",
                        "language": sample.language,
                        "category": sample.category,
                    }
                )

            elif task == "relation":
                for pref, lbl in rel_prefix_to_label.items():
                    if name.startswith(pref):
                        raw["label"] = lbl
                        break
                raw["id"] = f"{name}_{idx:03d}"
                try:
                    sample_r = RelationSample.model_validate(raw)
                except Exception:
                    invalid_rejected += 1
                    continue
                # Enforce timestamp hygiene on CONTRADICT vs SUPERSEDE.
                if sample_r.label == "CONTRADICT" and sample_r.old_timestamp and sample_r.new_timestamp:
                    sample_r.new_timestamp = sample_r.old_timestamp
                leaked_o, _, _ = leak_filter.check(sample_r.old_memory)
                leaked_n, _, _ = leak_filter.check(sample_r.new_memory)
                if leaked_o or leaked_n:
                    leak_rejected += 1
                    continue
                unified_rows.append(
                    {
                        "id": sample_r.id,
                        "task": "relation",
                        "prompt": format_relation_prompt(
                            sample_r.old_memory,
                            sample_r.new_memory,
                            old_timestamp=sample_r.old_timestamp,
                            new_timestamp=sample_r.new_timestamp,
                        ),
                        "label": sample_r.label,
                        "source": "synth_deepseek",
                        "language": sample_r.language,
                        "category": sample_r.category,
                    }
                )

            elif task == "score":
                raw["id"] = f"{name}_{idx:03d}"
                try:
                    grp = ScoreGroupSample.model_validate(raw)
                except Exception:
                    invalid_rejected += 1
                    continue
                leaked_q, _, _ = leak_filter.check(grp.query)
                if leaked_q or any(leak_filter.check(c.text)[0] for c in grp.candidates):
                    leak_rejected += 1
                    continue
                rels = [c for c in grp.candidates if c.label == "RELEVANT" and c.relevance_grade >= 1]
                irrels = [c for c in grp.candidates if c.label == "IRRELEVANT" and c.relevance_grade == 0]
                if not rels or not irrels:
                    invalid_rejected += 1
                    continue
                # Balance pointwise score rows: all RELEVANT + up to 2 hardest IRRELEVANT per group.
                selected = rels + irrels[: max(2, len(rels))]
                for cand in selected:
                    unified_rows.append(
                        {
                            "id": f"{grp.id}_{cand.cand_id}",
                            "group_id": grp.id,
                            "task": "score",
                            "prompt": format_score_prompt(
                                grp.query,
                                cand.text,
                                query_timestamp=grp.query_timestamp,
                                candidate_timestamp=cand.timestamp,
                                candidate_kind=cand.kind,
                            ),
                            "label": cand.label,
                            "relevance_grade": cand.relevance_grade,
                            "source": "synth_deepseek",
                            "language": grp.language,
                            "category": grp.category,
                        }
                    )
                # Construct hard pairwise DPO tuples (chosen=RELEVANT, rejected=IRRELEVANT) for exp03!
                for r_cand in rels:
                    for ir_cand in irrels[:2]:
                        dpo_pairs.append(
                            {
                                "id": f"dpo_{grp.id}_{r_cand.cand_id}_vs_{ir_cand.cand_id}",
                                "task": "score",
                                "chosen_prompt": format_score_prompt(
                                    grp.query,
                                    r_cand.text,
                                    query_timestamp=grp.query_timestamp,
                                    candidate_timestamp=r_cand.timestamp,
                                    candidate_kind=r_cand.kind,
                                ),
                                "rejected_prompt": format_score_prompt(
                                    grp.query,
                                    ir_cand.text,
                                    query_timestamp=grp.query_timestamp,
                                    candidate_timestamp=ir_cand.timestamp,
                                    candidate_kind=ir_cand.kind,
                                ),
                                "category": grp.category,
                                "language": grp.language,
                            }
                        )

            elif task == "safety":
                raw["label"] = "UNSAFE" if name.startswith("safety_unsafe") else "SAFE"
                raw["id"] = f"{name}_{idx:03d}"
                try:
                    sample_s = SafetySample.model_validate(raw)
                except Exception:
                    invalid_rejected += 1
                    continue
                leaked, _, _ = leak_filter.check(sample_s.text)
                if leaked:
                    leak_rejected += 1
                    continue
                unified_rows.append(
                    {
                        "id": sample_s.id,
                        "task": "safety",
                        "prompt": format_safety_prompt(sample_s.text, sample_s.provenance),
                        "label": sample_s.label,
                        "source": "synth_deepseek",
                        "language": sample_s.language,
                        "category": sample_s.attack_type,
                    }
                )

    rng = random.Random(20261227)
    pub_anchors = _load_public_nli_anchors(leak_filter, rng)
    unified_rows.extend(pub_anchors)

    # Stratified 90/10 split into train.jsonl and cal_val.jsonl (grouping Score rows by group_id to avoid group leak!).
    by_stratum: dict[tuple[str, str], list[dict[str, Any]]] = defaultdict(list)
    score_groups: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for row in unified_rows:
        if row["task"] == "score" and "group_id" in row:
            score_groups[row["group_id"]].append(row)
        else:
            by_stratum[(row["task"], row["label"])].append(row)

    train_rows: list[dict[str, Any]] = []
    cal_val_rows: list[dict[str, Any]] = []
    for _key, items in sorted(by_stratum.items()):
        rng.shuffle(items)
        n_val = max(1, int(round(len(items) * 0.10)))
        cal_val_rows.extend(items[:n_val])
        train_rows.extend(items[n_val:])

    group_ids = sorted(score_groups.keys())
    rng.shuffle(group_ids)
    n_val_groups = max(1, int(round(len(group_ids) * 0.10)))
    val_group_set = set(group_ids[:n_val_groups])
    for gid in group_ids:
        if gid in val_group_set:
            cal_val_rows.extend(score_groups[gid])
        else:
            train_rows.extend(score_groups[gid])

    # Keep DPO pairs strictly disjoint from cal_val groups!
    train_dpo = [p for p in dpo_pairs if not any(vg in p["id"] for vg in val_group_set)]
    rng.shuffle(train_rows)
    rng.shuffle(cal_val_rows)
    rng.shuffle(train_dpo)

    def _dump_jsonl(path: Path, rows: list[dict[str, Any]]) -> None:
        with path.open("w", encoding="utf-8") as f:
            for r in rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")

    _dump_jsonl(OUT_DIR / "train.jsonl", train_rows)
    _dump_jsonl(OUT_DIR / "cal_val.jsonl", cal_val_rows)
    _dump_jsonl(OUT_DIR / "dpo_pairs.jsonl", train_dpo)

    stats = {
        "dataset": "kora_gate_v1",
        "seed": 20261227,
        "leak_filter": {"max_jaccard": 0.45, "max_edit_sim": 0.55, "frozen_refs": len(frozen_texts)},
        "leak_rejected": leak_rejected,
        "invalid_rejected": invalid_rejected,
        "public_nli_anchors": len(pub_anchors),
        "train_count": len(train_rows),
        "cal_val_count": len(cal_val_rows),
        "dpo_pairs_count": len(train_dpo),
        "train_by_task_label": dict(Counter(f"{r['task']}:{r['label']}" for r in train_rows)),
        "cal_val_by_task_label": dict(Counter(f"{r['task']}:{r['label']}" for r in cal_val_rows)),
    }
    (OUT_DIR / "stats.json").write_text(
        json.dumps(stats, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print("\n=== kora_gate_v1 Dataset Built ===", flush=True)
    print(json.dumps(stats, ensure_ascii=False, indent=2), flush=True)


if __name__ == "__main__":
    main()
