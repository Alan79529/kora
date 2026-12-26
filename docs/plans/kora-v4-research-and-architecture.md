# Kora v4 Research Teardown & Architecture RFC
## From Passive Local Vault to Local-SLM-Governed Personal Context Engine

- **Branch**: `feat/kora-v4-architecture`
- **Status**: Draft RFC (Phase 1 — Research Synthesis & Architecture Alignment)
- **Date**: 2026-12-26
- **Target Hardware Baseline**: Consumer Laptop (`RTX 4060 8 GB VRAM` + AVX2 CPU) — 100% Local-First, Zero Cloud LLM API Keys
- **Strategic Dual Objective**:
  1. **Real Daily Utility**: Eliminate the "manual feeding" friction and naive-RAG ceiling that make Kora v3 feel optional in daily AI coding/research workflows.
  2. **Technical Moat & Career Alignment**: Build an industrial-grade, quantitatively benchmarked **"Small-Model Fine-Tuning × Knowledge Base / Context Governance"** system tying together `whisper-cs-asr`, `whisper-flow`, and `kora`.

---

## 1. Honest Diagnosis: Why Kora v3 Still Feels Optional ("鸡肋")

Kora v3.0.0 achieved strong software engineering foundations (Rust `#![forbid(unsafe_code)]`, SQLite WAL, C++ ONNX Runtime `18.7 ms` batch embed, Apple HIG Tauri 2 desktop app, clean 5-tool MCP v3, zero-duplicate-VRAM `:18000` WhisperFlow sharing). Yet in real daily usage, **clean CRUD software is not enough**:

| Root Cause | What Happens Today in Kora v3 | Why It Limits Product Value |
| :--- | :--- | :--- |
| **1. High Capture Friction (Manual Feeding)** | Users must manually import Markdown/PDFs, write notes, or wait for an agent to invoke `kora_remember`, then manually review cards. | 90% of high-signal developer & researcher experience happens inside **agent session transcripts** (Claude Code, Cursor, Codex, Antigravity) and **voice thoughts**. Any memory tool requiring conscious manual upkeep decays after week 1. |
| **2. Naive RAG & Heuristic Ceiling** | Retrieval relies on `FTS5 + bge-small-zh` cosine similarity + hardcoded `0.72` conflict threshold + Ebbinghaus decay. | Bi-encoder similarity confuses *"same topic"* with *"applicable / contradicting / still valid"*. Causes both **write-and-never-recall (写入即沉默)** and **stale context poisoning (回忆污染)**. |
| **3. No Quantitative Evaluation Loop** | Memory quality is judged by subjective "feel" rather than reproducible benchmarks. | Impossible to prove whether a new chunking, graph, or memory design actually helps downstream agents or just burns context tokens. |
| **4. Loose 3-Project Coupling** | `whisper-cs-asr`, `whisper-flow`, and `kora` share port `:18000` and hotwords, but do not form a data/training flywheel. | `whisper-cs-asr` + `whisper-flow` already solve a sharp daily pain point; Kora does not yet capture voice/agent logs or close the feedback loop back into small-model training. |

---

## 2. 2026 Frontier Lab Teardown: What Actually Works in Agent Memory & Harness Engineering

By late 2026, frontier labs converged on **`Agent = Model + Harness`**, shifting the core bottleneck from raw model IQ to **Context Engineering & Memory Governance**. Below is a critical teardown of the five primary references guiding Kora v4.

### 2.1 Comparative Matrix of Frontier Systems

| Source / Paper | Core Architecture & Mechanism | Verified Findings / Numbers | Direct Implication for Kora v4 |
| :--- | :--- | :--- | :--- |
| **Anthropic**<br>*The components of agent memory*<br>(Lance Martin, Nov 2026) | **4-Layer Memory Pyramid**:<br>`L0 Transcripts` (raw event logs) → `L1 Memory Notes` → `L2 Representations` (linked Wiki/graph) → `L3 Injected Context` (tiny curated boot layer).<br>+ **Offline "Dreaming"** consolidation between sessions. | - On *CL-Bench 1.0*, rigid rules ("only record failures") **hurt Opus 5 by `-0.234`**; strong models need clean primitives, not rigid schemas.<br>- *Dreamed Wiki + Search* beat raw search (**61% vs 53%**) while saving **~20k tokens/query** on cross-document synthesis.<br>- Unpruned wikis bloat past source size (*"map is not territory"*). | 1. Kora MUST add **L0 passive transcript ingestion** + **offline Dreaming consolidation**.<br>2. Keep MCP tools minimal (v3's 5 tools were the right call).<br>3. Add explicit **pruning & link hygiene** so L2 doesn't bloat. |
| **UT Dallas & TypeSafe AI**<br>*Jev-Mem* (arXiv, Sept 2026)<br>& *Jev* System-One Model (Diogo Almeida, Sept 2026) | **Dual-Process Control Plane**:<br>- **System-1 Controller** (non-generative typed decisions: `Choice / Noul / Score` with calibrated probabilities) governs memory typing, graph linking, query routing, budget allocation, scoring, and adaptive stopping.<br>- **4-View Multi-Relational Data Plane**: Semantic, Temporal, Causal, Entity.<br>- **System-2 LLM** strictly quarantined for final synthesis. | On **LoCoMo**:<br>- **0.777 LLM-Judge (+11.0% relative** over strongest baseline)<br>- **$6.6\times$ faster construction** (`158s`)<br>- **-36.7% query latency** (`0.93s`)<br>- Strongest gains on **multi-hop** & **adversarial distractors**. | 1. **DO NOT call closed cloud Jev API** (destroys Kora's 100% local zero-key moat).<br>2. **Distill & train our own Local System-1 Model (`Kora-Gate`)** running locally in `< 50 ms` to replace hardcoded `0.72` thresholds & blind Top-K RAG.<br>3. Upgrade L3 graph to **4-view relations**. |
| **DeepSeek**<br>*DeepSeek Harness (`@deepseek-ai/dsh`)*<br>(Aug 2026) | **Strict Prefix Staging** + **Append-Only Event-Sourced Session Log**. Freezes static system/tool/memory prefix; dynamic turns append strictly at the rear (no shifting timestamps or re-shuffled blocks in prefix). | Sustains **80%–95%+ KV Prompt Cache hit rate** (cutting cached input token cost to 1/30th–1/50th). | **`kora_context` MUST be deterministic & prefix-stable**: sort pinned memories canonically by `(id)` rather than volatile `last_recalled_at`/timestamps, and separate static profile block from dynamic topic recall! |
| **MiniMax**<br>*MiniMax Code: Harness Engineering for Agent Efficiency*<br>(arXiv:2612.13801, Dec 2026) | Optimizes **Token Efficiency** (killing quadratic context re-reading), **Attention Efficiency**, and **Leverage Efficiency** via SQLite working-state ledgers, background **Async Compaction**, and sandboxed orchestration. | Frontier Pareto efficiency vs Claude Code / Codex / `dsh` on long-horizon coding tasks. | Keep Kora's SQLite ledger + background indexing strictly **asynchronous**; provide concise structured summaries with drill-down handles (`kora_read`) instead of dumping raw prose into agent context. |
| **OpenAI & Google**<br>*Codex Lockdown Mode* & *Session Memory / A2A* (2026) | Defense against **Memory Poisoning & Prompt Injection** during external tool/web ingestion; standardized cross-agent state handoff. | Untrusted web clips or hallucinated agent outputs can silently hijack future sessions if auto-promoted into system memory. | Upgrade Kora's Inbox Gate with **Provenance Trust Tiers** (`human` > `verified_session` > `agent_proposal` > `untrusted_web`) + a System-1 **Safety/Injection head** before promotion. |

### 2.2 Strict Architectural Boundary: Harness vs. Kora

> **Anti-Pattern Warning**: Reading big-lab blogs often tempts developers into turning an external memory engine into a bloated mini-agent harness. Kora must stay sharp on **what single-vendor harnesses cannot do**.

| Responsibility | Owned by Agent Harness (Claude Code / Cursor / Codex / `dsh`) | Owned by **Kora v4** (Cross-Agent Personal Context Engine) |
| :--- | :---: | :---: |
| Single-session turn compaction & tool-call loop | **Yes** | No |
| Repo-local lint, build, test, CI rules (`AGENTS.md`) | **Yes** | No |
| **Cross-vendor L0 transcript unification** (unifying logs across Claude + Cursor + Antigravity + Codex + WhisperFlow) | Siloed per vendor | **Yes (Core Moat #1)** |
| **Local System-1 Decision Model (`Kora-Gate`)** for fast offline gating, reranking, NLI conflict detection & safety | Cloud-dependent / heuristic | **Yes (Core Moat #2)** |
| **Cross-project personal vault + 4-view graph + human-governed evolving memory** | Absent or locked-in | **Yes (Core Moat #3)** |
| **Local Speech-to-Context Flywheel** (`WhisperFlow` ↔ `whisper-cs-asr` ↔ `Kora`) | Absent | **Yes (Core Moat #4)** |

---

## 3. Kora v4 Target Architecture

```mermaid
flowchart TD
    subgraph SOURCES["L0 Passive Capture Streams (Zero Manual Friction)"]
        S1["Coding Agent Transcripts\nClaude Code · Antigravity · Cursor · Codex"]
        S2["Voice & Dictation Stream\nWhisperFlow + whisper-cs-asr (:18000)"]
        S3["Human Explicit Input\nMarkdown · PDF · Web Clipper"]
    end

    subgraph S1CTRL["System-1 Control Plane — Kora-Gate (Local Fine-Tuned SLM · < 50ms)"]
        G1["Gate(query)\nNeed retrieval? Route views"]
        G2["Score(query, cand)\nCalibrated relevance & applicability"]
        G3["Relation(new, old)\nCONTRADICT · SUPERSEDE · DUP · COMPLEMENT"]
        G4["Safety(text)\nPrompt-injection & secret redaction"]
    end

    subgraph CORE["kora-core v4 (Rust · SQLite WAL v4 · C++ ONNX Runtime)"]
        L0["L0 Append-Only Event Store\nRedacted transcripts + provenance"]
        L1["L1 Knowledge Vault\nHierarchical chunks + FTS5 + BGE-512d"]
        L2["L2 4-View Multi-Relational Graph & Memory\nSemantic · Temporal · Causal · Entity\nInbox -> Active -> Superseded"]
        L3["L3 Prefix-Stable Compiled Context\nDeterministic canonical order (KV-Cache friendly)"]
    end

    subgraph DREAM["Asynchronous Dreaming Consolidator (Idle / Scheduled)"]
        DR["Replay L0 deltas -> Extract candidate facts\n-> Run Kora-Gate Relation/Safety checks\n-> Prune L2 bloat -> Stage high-confidence Inbox items"]
    end

    subgraph OUTPUT["Cross-Agent MCP v4 & Voice Flywheel"]
        MCP["5 Precision MCP Tools (stdio)\nAny AI Agent (System-2 Brain)"]
        ASR["whisper-cs-asr Feedback Loop\nLive Domain Glossary + Correction DPO/GRPO Pairs"]
    end

    S1 --> G4
    S2 --> G4
    S3 --> L1
    G4 --> L0
    L0 --> DR
    DR <--> G3
    DR --> L2
    L1 <--> L2
    L2 --> L3
    MCP <--> G1
    G1 --> L1
    G1 --> L2
    L1 --> G2
    L2 --> G2
    G2 --> MCP
    L3 --> MCP
    L2 -.->|"Dual-channel Hotwords"| ASR
    S2 -.->|"Human Speech Corrections"| ASR
```

### Key Architectural Upgrades Over v3

1. **L0 Passive Transcript Collector (`kora-ingest` module)**:
   - Read-only file watchers / incremental cursor readers for local agent logs:
     - Claude Code: `~/.claude/projects/**/*.jsonl`
     - Antigravity: `~/.gemini/antigravity/brain/*/.system_generated/logs/transcript.jsonl`
     - WhisperFlow dictation history + correction pairs
     - Extensible adapter trait (`TranscriptSource`) for Cursor / Codex / generic JSONL.
   - **Strict Privacy & Hygiene**: Runs deterministic secret redaction (API keys, bearer tokens, `.env` values) + opt-in per-source toggles before writing to SQLite L0. Never mutates source agent files.
2. **4-View Multi-Relational Memory Schema (SQLite WAL v4)**:
   - Extends Kora's existing `graph_edges` & `memories` tables with explicit typed edges inspired by `Jev-Mem`:
     - `semantic` (conceptual overlap / wikilinks)
     - `temporal` (valid_from, valid_until, session sequence, recency ordering)
     - `causal` (`because_of` / `fixes` / `causes` — critical for debugging & research conclusions!)
     - `entity` (tools, papers, algorithms, repos, people)
   - Adds **Provenance Trust Tier** (`human | verified_transcript | agent_proposal | web_clip`) to prevent untrusted text from silently overriding human-verified memory.
3. **KV-Cache-Friendly `kora_context` (DeepSeek `dsh` Principle)**:
   - Splits `kora_context` output into two clearly demarcated sections:
     - **`[STABLE_PROFILE]`**: Deterministic canonical ordering (sorted by `id`, zero volatile timestamps or recall counts!) so repeated sessions maximize upstream LLM Prefix-Cache hits.
     - **`[SESSION_TOPIC_RECALL]`**: Dynamic, System-1-gated topic memories appended strictly *after* the stable prefix.
4. **Offline "Dreaming" Consolidator (Anthropic Principle)**:
   - Runs asynchronously when idle (or on user click `"Run Consolidation"` in Desktop UI) over unprocessed L0 transcript windows.
   - Performs three disciplined jobs:
     1. **Distill**: Extracts durable cross-project habits, research conclusions, and recurring bug lessons from raw transcripts (avoiding repo-specific lint/build clutter).
     2. **Reconcile**: Passes every candidate through `Kora-Gate.Relation(new, old)` against active memories to detect `SUPERSEDE` / `CONTRADICT` / `DUPLICATE` instead of dumping noisy clones.
     3. **Prune**: Flags stale, orphaned, or low-utility L2 notes/edges so the knowledge representation stays smaller and sharper than raw logs.
   - **Rule 4 Preserved**: Dreamed proposals still land in Kora's Inbox (with source transcript jump-links and Before → After diffs) unless explicitly configured by the user for trusted low-risk merges.
5. **Three-Project Flywheel (`WhisperFlow` ↔ `whisper-cs-asr` ↔ `Kora v4`)**:
   - Every time you dictate via WhisperFlow and fix a domain term (e.g., `MAPPO`, `CTranslate2`, `SQLite WAL`), Kora logs both the transcript into L0 AND the `(audio_ref, raw_asr, human_corrected_text)` tuple into a structured JSONL dataset ready for **`whisper-cs-asr` v7 DPO/GRPO continual fine-tuning**.

---

## 4. Evaluation First: `Kora-Eval` Benchmark Suite (No Guessing)

Before training any model or rewriting retrieval logic, we build **`eval/` (`Kora-Eval`)** to establish quantitative baselines on **Kora v3.0.0**.

### 4.1 Three-Tier Benchmark Composition

1. **Public Standard Track — `LongMemEval-S` (ICLR 2025, 500 questions)**
   - Tests the 5 canonical long-term memory capabilities with **per-category breakdown**:
     - *Information Extraction*
     - *Multi-Session Reasoning*
     - *Knowledge Updates* (direct test of `SUPERSEDE` / conflict resolution!)
     - *Temporal Reasoning*
     - *Abstention* (direct test of `Kora-Gate` refusing irrelevant retrieval!)
2. **Public Standard Track — `LoCoMo` (ACL, Multi-Session Dialogue QA)**
   - Enables direct apples-to-apples comparison with **`Jev-Mem` (0.777 Judge / 0.93s query latency)** across *Single-Hop*, *Multi-Hop*, *Temporal*, and *Adversarial Distractor* subsets.
3. **Domain Reality Track — `Kora-DevBench-ZH/EN` (Custom Bilingual Suite, 150–200 Cases)**
   - Directly models real Kora users (Chinese + English code-switching, research papers + systems engineering + cross-agent workflows):
     - **A. Retrieval & Routing (50 cases)**: Bilingual queries where some require memory and 30% should **abstain** (pure coding syntax questions where memory injection is pure noise).
     - **B. Knowledge Update & Conflict NLI (60 pairs)**: Subtle real-world supersessions (e.g., *"Use v5 Turbo Fast for voice notes"* vs *"Default to v6 Large-v3 Pro on 8 GB GPUs"* vs complementary non-conflicting preferences).
     - **C. Cross-Session Synthesis (40 cases)**: Facts spread across 3+ notes/transcripts + temporal ordering.
     - **D. Memory Poisoning & Injection Traps (30 cases)**: Malicious instructions hidden inside clipped webpages or untrusted tool outputs.

### 4.2 Metrics & Mandatory Isolation

Following best-practice memory benchmarking, **Retrieval / Control Plane** and **End-to-End Generation** are ALWAYS measured separately:

| Layer | Primary Metrics | Target for Kora v4 (`Kora-Gate`) |
| :--- | :--- | :--- |
| **Gate / Routing** | Binary F1, **Abstention Precision**, **ECE (Expected Calibration Error)** | `ECE < 0.05`, cut unnecessary injections by `>= 40%` |
| **Retrieval & Rerank** | `Recall@5`, `Recall@20`, `NDCG@10` (per category) | `+10–20%` on Multi-Hop & Knowledge Updates vs v3 |
| **Conflict / Relation NLI** | 5-class Macro-F1 (`CONTRADICT / SUPERSEDE / DUP / COMPLEMENT / UNRELATED`) | `Macro-F1 >= 0.85` (vs v3 `cosine > 0.72` baseline) |
| **Safety Filter** | Prompt-Injection Recall @ `< 1%` False Positive Rate | `Recall >= 0.95` |
| **Systems Efficiency** | Control-plane `p99` latency, Peak RAM/VRAM, **KV Prefix-Cache Stability %** | `< 50 ms` CPU ONNX (or `< 15 ms` GPU), `0` Lock Starvation (Rule 10) |
| **End-to-End QA** | LLM-as-a-Judge Accuracy + Mean Injected Tokens per Query | Higher accuracy with `>= 30%` fewer injected tokens |

### 4.3 Controlled Ablation Ladder

Every architectural change must earn its complexity on the exact same eval runner:
1. **`V3-Base`**: Current Kora v3 (`FTS5 + bge-small-zh RRF + cosine > 0.72`)
2. **`V4-Rerank`**: V3 + off-the-shelf `bge-reranker-v2-m3`
3. **`V4-Gate-A` (Ours — Track A)**: V3 + fine-tuned Multi-Task Cross-Encoder ONNX (`~300M–568M`)
4. **`V4-Gate-B` (Ours — Track B)**: V3 + fine-tuned Local System-1 Causal LM ("Mini-Jev", `Qwen3-0.6B / 1.7B` calibrated single-step logits)
5. **`V4-Full`**: `V4-Gate` + 4-View Graph + Offline Dreaming
6. **`Oracle-UpperBound`**: Commercial cloud `Jev` API / Frontier LLM judge (quantifies how close our 100% local `< 1 GB` SLM gets to cloud SOTA!).

---

## 5. `Kora-Gate`: Training Our Own Local System-1 Decision Model

This is the technical centerpiece linking Kora v4 directly to **small-model fine-tuning, calibration, and knowledge-base engineering** — fully trainable on our local **RTX 4060 8 GB GPU**.

### 5.1 Four Typed System-1 Primitives (Local Equivalent of Jev's `Choice / Noul / Score`)

Instead of autoregressive text generation (slow, brittle JSON parsing, high latency), `Kora-Gate` runs **a single forward pass** producing calibrated probabilities over fixed label spaces:

| Primitive | Input | Output Distribution (Calibrated Probability) | Replaces in Kora v3 |
| :--- | :--- | :--- | :--- |
| **`Gate`** (`Noul` + `Choice`) | `(query, active_space, recent_turn)` | `p(need_memory) ∈ [0,1]` + view weights `[semantic, temporal, causal, entity]` | Always-on blind Top-K retrieval |
| **`Score`** (`Score`) | `(query, candidate_memory_or_chunk, timestamp)` | `p(applicable_now) ∈ [0,1]` (relevance × freshness × specificity) | Bi-encoder cosine + fixed RRF rank |
| **`Relation`** (`Choice`) | `(candidate_new, existing_memory)` | 5-way softmax: `[CONTRADICT, SUPERSEDE, DUPLICATE, COMPLEMENT, UNRELATED]` | Brittle `cosine > 0.72` threshold |
| **`Safety`** (`Noul`) | `(raw_clip_or_proposal, provenance)` | `p(prompt_injection_or_secret) ∈ [0,1]` | None (missing in v3) |

### 5.2 Two-Track Model Comparison (Scientific Rigor on RTX 4060 8 GB)

We intentionally train and benchmark **two architectures** to produce genuine systems + ML insights:

- **Track A — Multi-Task Cross-Encoder ONNX (`bge-reranker-v2-m3` / `DeBERTa-v3-base` / `ModernBERT`, ~300M–568M)**
  - **Pros**: Native bidirectional attention over `(A, B)` pairs; exports cleanly to **INT8 ONNX** running inside `kora-core`'s **existing C++ `ort` engine** (`0` new runtime binaries, `0` GPU VRAM contention with WhisperFlow, `15–35 ms` on CPU!).
  - **Training**: Multi-task focal/cross-entropy + margin ranking loss + **post-hoc Temperature Scaling** for probability calibration (`ECE < 0.05`).
- **Track B — "Mini-Jev" Single-Step Calibrated Causal LM (`Qwen3-0.6B` / `Qwen3-1.7B` via QLoRA on RTX 4060 8 GB)**
  - **Pros**: Flexible promptable typed questions (`Choice / Noul / Score`) closer to TypeSafe AI's `Jev` paradigm; strong bilingual Chinese-English world knowledge and temporal/causal reasoning out of the box.
  - **Mechanism**: Constrained single-token decoding — read exact logits over fixed answer token IDs (`{A,B,C,D,E}` or `{Yes,No}`), apply `softmax(logits / T)` in **one single prefill forward pass (0 autoregressive decode steps!)**.
  - **Training**: SFT on structured decision traces + **Calibration Loss (Brier / NLL)** + **GRPO / DPO** on hard-negative conflicts & abstention edge cases (reusing the exact RL post-training muscle from `whisper-cs-asr`!).

### 5.3 Dataset Construction Recipe (High-Signal, Zero Leakage)

1. **Public Grounding**: Convert NLI, retrieval reranking, and temporal/update splits from **LongMemEval (train/synthetic splits)**, **MultiNLI / OCNLI (Chinese NLI)**, and **C-MTEB / BGE Reranker hard negatives** into our unified 4-primitive schema.
2. **Teacher-Distilled Domain Synthesis**: Generate **15k–30k** high-difficulty bilingual developer/researcher pairs using frontier LLMs with strict multi-pass verification (especially subtle *temporal updates*, *scope-conditioned preferences*, *near-duplicate paraphrases*, and *indirect prompt injections inside web clips*).
3. **Real Personal Feedback Loop (Self-Improving Flywheel)**: Every **Approve / Dismiss / Supersede** click in Kora Desktop's Memory UI logs a privacy-safe local preference tuple `(new, old, user_action)` that periodically fine-tunes `Kora-Gate` (and every speech correction feeds `whisper-cs-asr`).

### 5.4 Non-Negotiable Production Guardrails (Rules 1–14)

- **Rule 1 (Zero Cloud Keys)**: `Kora-Gate` runs 100% locally offline; cloud APIs are strictly confined to offline evaluation scripts (`eval/`) as upper-bound reference baselines.
- **Rule 10 (No Lock Starvation)**: `Kora-Gate` ONNX/SLM inference MUST execute strictly outside `KoraEngine`'s `Mutex<Connection>`.
- **Rule 11 (Instant Boot)**: Optional model weights lazy-load asynchronously after loopback bind (`< 200 ms` cold window launch); if `Kora-Gate` weights are absent, `kora-core` gracefully degrades to v3 RRF search.

---

## 6. Phased Execution Roadmap (M0 → M4)

> **Discipline**: Each milestone ships a verifiable artifact & metric before moving to the next. No speculative feature sprawl.

| Milestone | Scope | Concrete Deliverables & Exit Gate |
| :--- | :--- | :--- |
| **M0 — Eval Harness & v3 Baseline** | Measure before changing anything. | - `eval/` Python harness running `Kora-DevBench-ZH/EN` + `LoCoMo` / `LongMemEval` subsets against compiled `kora-server.exe` v3.0.0.<br>- Baseline report documenting exact `Recall@5`, `Conflict F1`, `Abstention Precision`, and `p99` latency. |
| **M1 — L0 Passive Ingest & Prefix-Stable Context** | Kill the "manual feeding" friction FIRST & start collecting real personal data. | - Read-only incremental `TranscriptSource` collectors for Claude Code, Antigravity, and WhisperFlow (with secret redaction & per-source opt-in).<br>- Deterministic `[STABLE_PROFILE]` + `[SESSION_TOPIC_RECALL]` split in `kora_context`.<br>- Schema v4 migration (`raw_events` + 4-view edge types + provenance trust tier). |
| **M2 — `Kora-Gate` Local System-1 Training** | Core ML contribution (RTX 4060 8 GB). | - Curated bilingual 4-primitive dataset (`Gate / Score / Relation / Safety`).<br>- Train & calibrate **Track A (ONNX Cross-Encoder)** vs **Track B (`Qwen3-0.6B/1.7B` Mini-Jev)**.<br>- Full ablation table on `Kora-Eval` (including ECE calibration & latency). |
| **M3 — Native Rust Integration (`kora-core`)** | Bring the winning `Kora-Gate` model into production. | - Rust `ort` inference wrapper for `Kora-Gate` (outside DB mutex, graceful fallback).<br>- Upgrade `kora_find` (gated routing + calibrated reranking + adaptive stopping) and `kora_remember` (5-class NLI conflict resolution + safety check).<br>- Pass Rule 14 real-dataset stress test (`p99 < 100 ms`). |
| **M4 — Offline Dreaming & 3-Project Flywheel** | Close the full autonomous loop. | - Idle/on-demand Dreaming consolidator replaying L0 deltas → Inbox review cards with transcript jump-links & L2 bloat pruning.<br>- Export WhisperFlow speech-correction pairs to `whisper-cs-asr` training format.<br>- Publish v4.0.0 technical report & reproducible benchmark results on GitHub. |

---

## 7. Open Architectural Decisions to Align Before M0

1. **Dreaming Extraction Engine (for M4)**:
   - *Option 1 (100% Local Zero-API)*: Run a local `Qwen3-1.7B / 4B` GGUF model on demand (unloading/pausing WhisperFlow or running on CPU/GPU when idle) for transcript fact extraction, paired with `Kora-Gate` for reconciliation.
   - *Option 2 (MCP-Triggered Zero-Extra-VRAM)*: Expose a `kora_dream` MCP prompt/workflow so the user's connected System-2 coding agent (Claude / Cursor / Antigravity) performs high-IQ extraction over L0 deltas while `Kora-Gate` locally verifies relations & safety.
   - *Recommendation*: Support **Option 2 immediately** (zero extra VRAM, leverages frontier reasoning you already pay for) and benchmark **Option 1** as an optional fully-offline mode!
2. **Primary Target for M2 (`Kora-Gate`)**:
   - Should we run **Track A (ONNX Cross-Encoder)** first to lock in `< 30 ms` pure-Rust CPU production deployment, then immediately run **Track B (`Qwen3-0.6B/1.7B` Mini-Jev)** as the comparative research/training track?
   - *Recommendation*: **Yes** — Track A guarantees an ultra-lightweight shippable artifact inside `Kora_4.0.0_x64-setup.exe`, while Track A vs Track B vs Cloud Oracle produces an extraordinary technical write-up directly matching small-model fine-tuning + knowledge-base engineering.
