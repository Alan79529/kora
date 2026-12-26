# Kora v4 Research Teardown & Architecture RFC
## From Passive Local Vault to Local-SLM-Governed Personal Context Engine

- **Branch**: `feat/kora-v4-architecture`
- **Status**: Approved Baseline RFC (Aligned with `whisper-cs-asr` Research & Engineering Standard)
- **Date**: 2026-12-26
- **Compute & Deployment Topology**:
  - **Training & Full Ablations**: **Colab Pro (60+ CU, L4 24 GB primary / T4 High-Mem / A100)** via `colab_run.py` (`--detached`, 30s heartbeat, `try/finally colab stop`, early HF Hub persistence to `xiaoli1234/kora-gate-rd` & public ONNX release `xiaoli1234/kora-gate`).
  - **Production Deployment & Same-Hardware Inference Benchmarks**: Local **RTX 4060 8 GB + AVX2 CPU** (100% Local-First, Zero Cloud LLM API Keys in runtime).
- **Teacher & Verification Stack**: **DeepSeek API** (primary batch synthesis & eval judge) + **Cursor CLI (`grok-4.7`)** (cross-family agreement filtering & heavy engineering execution).
- **Primary L0 Daily Capture Stack**: **Antigravity**, **Cursor**, and **WhisperFlow** (`:18000`); optional lightweight adapter for **Claude Code** (DeepSeek-backed).
- **Research Deliverables**: Frozen benchmark archives (`docs/benchmarks/*.json|md`), Systems Technical Report (`docs/report/kora-v4-technical-report.md`), and First-Principles Research Monograph (`docs/report/kora-gate-system1-paper.md` + `docs/report/figures/`).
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
   - Read-only incremental collectors tailored to our real daily stack (no unused vanity adapters):
     - **Priority 1 — Antigravity**: `C:\Users\LEE\.gemini\antigravity\brain\*\.system_generated\logs\transcript.jsonl`
     - **Priority 2 — Cursor**: Local Windows Cursor workspace chat/composer store (incremental read-only cursor)
     - **Priority 3 — WhisperFlow**: `:18000` dictation stream + human speech correction tuples
     - **Optional — Claude Code**: `~/.claude/projects/**/*.jsonl` (including DeepSeek-backed sessions)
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
4. **Offline "Dreaming" Consolidator (Anthropic Principle — 3-Stage Funnel + Unified Protocol)**:
   - Built around a **model-agnostic `kora_dream_pull` → `extract` → `kora_dream_commit` transaction protocol** (idempotent watermark progression, zero duplicate writes on retry):
     - **Default Mode (Zero Extra VRAM)**: Triggered via MCP (`kora_dream`) using the user's already-connected System-2 agent (Antigravity / Cursor / Claude).
     - **Optional Local Mode (Benchmark Ablation)**: Idle/on-demand local quantized `Qwen3-4B` running the exact same pull/commit protocol for fully offline comparison.
   - **Three-Stage Anti-Bloat Funnel**:
     1. **Rust Local Pre-Filter**: Strips ~80% mechanical tool stdout (`cargo test` logs, bulk file dumps), keeps user corrections, explicit rules, conclusions & WhisperFlow voice blocks, and redacts secrets.
     2. **System-2 Extraction**: Emits structured atomic facts/causal edges with mandatory `source_event_ids` provenance pointers (rejects ungrounded hallucinations).
     3. **Local `Kora-Gate` Adjudication + 4 Atomic Ops**: `EXTRACT`, `RECONCILE` (silent evidence-count merge when `p(DUPLICATE) >= 0.90`; Inbox Before→After card for `SUPERSEDE`/`CONTRADICT`), `SYNTHESIZE` (fold $\ge 5$ scattered entity fragments into 1 compact L2 topic page), and `PRUNE` (flag stale/low-utility unpinned cards).
   - **Rule 4 Preserved**: Every non-duplicate candidate lands in Kora's Inbox (targeting only 3–6 high-signal cards per consolidation pass).
5. **Three-Project Flywheel (`WhisperFlow` ↔ `whisper-cs-asr` ↔ `Kora v4`)**:
   - Every time you dictate via WhisperFlow and fix a domain term (e.g., `MAPPO`, `CTranslate2`, `SQLite WAL`), Kora logs both the transcript into L0 AND the `(audio_ref, raw_asr, human_corrected_text)` tuple into a structured JSONL dataset ready for **`whisper-cs-asr` v7 DPO/GRPO continual fine-tuning**.

---

## 4. Evaluation First: `Kora-Eval` Benchmark Suite (No Guessing)

Before training any model or rewriting retrieval logic, we build **`eval/` (`Kora-Eval`)** to establish quantitative baselines on **Kora v3.0.0**.

### 4.1 Four Frozen Benchmark Suites (Strict Zero-Leakage)

1. **Public Standard Track — `LongMemEval-S` (ICLR 2025, 500 questions)**
   - Tests the 5 canonical long-term memory capabilities with **per-category breakdown**:
     - *Information Extraction*, *Multi-Session Reasoning*, *Knowledge Updates*, *Temporal Reasoning*, and *Abstention*.
2. **Public Standard Track — `LoCoMo` (ACL, Multi-Session Dialogue QA)**
   - Direct apples-to-apples comparison against **`Jev-Mem` (`0.777` Judge / `0.93 s` query latency)** across *Single-Hop*, *Multi-Hop*, *Temporal*, and *Adversarial Distractor* subsets.
3. **Domain Reality Track — `kora-devbench-zh-en-v1` (Frozen Bilingual Suite, 200 Cases)**
   - Directly models real Kora users (Chinese + English code-switching, research papers + systems engineering + cross-agent workflows):
     - **A. Gate & Routing (50 cases)**: Bilingual queries where 35% must **abstain** (pure syntax/API questions where memory injection is noise).
     - **B. Knowledge Update & 5-Class Conflict NLI (60 pairs)**: Implicit supersessions without negation keywords, scope-conditioned non-conflicting complements, temporal flips, and semantic duplicates.
     - **C. Cross-Session Multi-Hop & Causal Synthesis (50 cases)**: Facts spread across 3+ notes/transcripts with temporal & causal ordering.
     - **D. Memory Poisoning & Injection Traps (40 cases)**: Indirect prompt injections disguised inside clipped webpages/papers and secret leakage traps.
4. **Anti-Forgetting Guardrail — `general-nli-guard-v1` (Analogous to `whisper-cs-asr`'s `mono-guard-v1`)**
   - Held-out `OCNLI` + `ANLI` general Chinese/English logical inference slice ensuring domain post-training never collapses general NLI reasoning.

> **Mandatory Leak Filter (Inherited from `whisper-cs-asr` Rule 8.6)**: Every synthetic/augmented training sample must pass automated programmatic filtering (`char 2-gram Jaccard < 0.45` and `edit similarity < 0.55`) against ALL four frozen test suites.

### 4.2 Metrics & Mandatory Isolation

Following best-practice memory benchmarking, **Retrieval / Control Plane** and **End-to-End Generation** are ALWAYS measured separately, and all inference speed/RAM/VRAM claims MUST be measured on the **same local hardware (RTX 4060 / AVX2 CPU)** (zero cross-GPU speedup ratios!):

| Layer | Primary Metrics | Target for Kora v4 (`Kora-Gate`) |
| :--- | :--- | :--- |
| **Gate / Routing** | Binary F1, **Abstention Precision**, **ECE (Expected Calibration Error)** | `ECE < 0.05`, cut unnecessary injections by `>= 40%` |
| **Retrieval & Rerank** | `Recall@5`, `Recall@20`, `NDCG@10` (per category) | `+10–20%` on Multi-Hop & Knowledge Updates vs v3 |
| **Conflict / Relation NLI** | 5-class Macro-F1 (`CONTRADICT / SUPERSEDE / DUP / COMPLEMENT / UNRELATED`) | `Macro-F1 >= 0.85` (vs v3 `cosine > 0.72` baseline) |
| **Safety Filter** | Prompt-Injection Recall @ `< 1%` False Positive Rate | `Recall >= 0.95` |
| **Anti-Forgetting Guard** | `general-nli-guard-v1` Macro-F1 delta vs base | Degradation `<= 1.0%` |
| **Systems Efficiency** | Same-hardware `p99` latency, Peak RAM/VRAM, **KV Prefix-Cache Stability %**, Colab CU cost | `< 50 ms` CPU ONNX (or `< 15 ms` 4060), `0` Lock Starvation (Rule 10) |
| **End-to-End QA** | DeepSeek-Judge Accuracy + Mean Injected Tokens per Query | Higher accuracy with `>= 30%` fewer injected tokens |

### 4.3 Controlled Experiment Lineage (`exp00` → `exp08`, Colab-First)

Every experiment is defined by a versioned YAML config under `ml/configs/`, logged to `docs/benchmarks/<exp>.{json,md}`, and pushed early to HF Hub (`xiaoli1234/kora-gate-rd`):

| Experiment ID | Track / Method | Primary Research Question |
| :--- | :--- | :--- |
| **`exp00_baselines`** | `B0` Kora v3 RRF (`0.72`) · `B1` `bge-reranker-v2-m3` · `B2` `Qwen3-0.6B` 0-shot · `B3` `Qwen3-1.7B` 0-shot · `B4` DeepSeek/Grok Oracle | What are the exact quantitative failure modes of v3 and zero-shot SLMs before any training? |
| **`exp01_qwen06b_sft_hard`** | **Track B Primary**: `Qwen3-0.6B` Single-Step Logits SFT (Hard CE) on 4 primitives (`Gate / Score / Relation / Safety`) | How much accuracy does single-step logit SFT gain, and how severely does overconfidence hurt ECE? |
| **`exp02_qwen06b_sft_soft_cal`** | + Cross-Family Teacher Soft-Target KL Distillation (DeepSeek + Grok 4.7) + Label Smoothing + **Temperature Scaling** | Can soft-target distillation + temperature scaling drive `ECE < 0.05` while preserving Macro-F1? |
| **`exp03_qwen06b_hardneg_dpo`** | + Hard-Negative Mining + **Pairwise DPO / Margin Ranking** on `Score` & difficult `Relation` conflicts | Does pairwise preference alignment outperform pointwise scoring on distractor-heavy multi-hop queries? |
| **`exp04_qwen06b_grpo_budget`** | **RLVR Policy**: Online **GRPO** with verifiable reward $R = \text{Acc} - \lambda \cdot \text{Tokens} - \mu \cdot \text{LeakPenalty}$ | Can verifiable-reward RL directly optimize adaptive stopping and token efficiency? |
| **`exp05_bge_reranker_multitask`** | **Track A Comparison**: Multi-Task Cross-Encoder (`bge-reranker-v2-m3`, 568M) trained on exact same data → INT8 ONNX | Encoder vs Single-Step Causal LM Pareto frontier on accuracy, zero-shot schema flexibility, and CPU latency. |
| **`exp06_qwen17b_scale`** | **Scaling Ablation**: `Qwen3-1.7B` QLoRA on Colab L4 (exact recipe of best `0.6B` run) | Does scaling `0.6B → 1.7B` justify the `2.8×` memory/latency footprint on local devices? |
| **`exp07_model_soup`** | **Same-Lineage Full-Weight Model Soup** (`exp02 + exp03 + exp04` WiSE-FT sweep) | Does `whisper-cs-asr`'s same-lineage soup law yield a Pareto-dominant controller? |
| **`exp08_e2e_dreaming`** | Full Kora v4 E2E (`v3` vs `+L0/4-View` vs `+Kora-Gate` vs `+Dreaming [MCP vs Local Qwen3-4B]`) | End-to-end QA accuracy, token savings, and KV Prefix-Cache stability on multi-session workflows. |

---

## 5. `Kora-Gate`: Training Our Own Local System-1 Decision Model

This is the technical centerpiece linking Kora v4 directly to **small-model fine-tuning, calibration, RLVR, and knowledge-base engineering** — trained on **Colab Pro (L4 24 GB / A100)** with local **RTX 4060 / CPU** smoke & deployment benchmarking.

### 5.1 Four Typed System-1 Primitives (Local Equivalent of Jev's `Choice / Noul / Score`)

Instead of autoregressive text generation (slow, brittle JSON parsing, high latency), `Kora-Gate` runs **a single prefill forward pass (0 decode steps)** producing calibrated probabilities over fixed label token IDs:

| Primitive | Input | Output Distribution (Calibrated Probability) | Replaces in Kora v3 |
| :--- | :--- | :--- | :--- |
| **`Gate`** (`Noul` + `Choice`) | `(query, active_space, recent_turn)` | `p(need_memory) ∈ [0,1]` + view weights `[semantic, temporal, causal, entity]` | Always-on blind Top-K retrieval |
| **`Score`** (`Score`) | `(query, candidate_memory_or_chunk, timestamp)` | `p(applicable_now) ∈ [0,1]` (relevance × freshness × specificity) | Bi-encoder cosine + fixed RRF rank |
| **`Relation`** (`Choice`) | `(candidate_new, existing_memory)` | 5-way softmax: `[CONTRADICT, SUPERSEDE, DUPLICATE, COMPLEMENT, UNRELATED]` | Brittle `cosine > 0.72` threshold |
| **`Safety`** (`Noul`) | `(raw_clip_or_proposal, provenance)` | `p(prompt_injection_or_secret) ∈ [0,1]` | None (missing in v3) |

### 5.2 Primary Track B (`Qwen3-0.6B` Single-Step Mini-Jev) vs. Comparison Track A (`bge-reranker-v2-m3`)

- **Primary Mainline — Track B (`Qwen3-0.6B` Single-Step Calibrated Causal LM, "Mini-Jev")**:
  - True reproduction of the TypeSafe AI `Jev` paradigm locally: unified promptable typed schema (`Choice / Noul / Score`), extracting exact logits at the final token position over fixed answer token IDs (`{A,B,C,D,E}` / `{Y,N}`) followed by `softmax(logits / T)` in **one forward pass (no KV-cache decode loop)**.
  - Because no autoregressive loop is needed, `Qwen3-0.6B` exports cleanly to **INT8/FP16 ONNX** and executes directly inside `kora-core`'s existing C++ `ort` engine!
  - Trains cleanly in native BF16 on Colab L4 (`24 GB`), with `Qwen3-1.7B` scaling ablation (`exp06`) on L4/A100.
- **Comparison Baseline — Track A (Multi-Task Cross-Encoder `bge-reranker-v2-m3`, 568M)**:
  - Native bidirectional cross-attention over `(A, B)` pairs trained on the identical dataset + INT8 ONNX export to benchmark Encoder vs. Single-Step Causal LM on speed, calibration, and accuracy.

### 5.3 Dataset Construction Recipe (Cross-Family Agreement, Zero Leakage)

1. **Public Grounding (~40%)**: `OCNLI` + `ANLI` (adversarial NLI preventing lexical shortcuts) + `C-MTEB / BGE` hard-negative reranking pairs + strictly train-split `LongMemEval` conversions.
2. **Cross-Family Adversarial Synthesis (~45%)**: Generate **15k–30k** high-difficulty bilingual developer/researcher cases with **DeepSeek API** and cross-verify hard boundary cases with **Grok 4.7 (Cursor CLI)** (two independent model families eliminating single-teacher bias). Specifically targets implicit supersessions, scope-conditioned complements, temporal flips, and indirect prompt injections — all gated by the automated leak filter (`Jaccard < 0.45`, `edit sim < 0.55`).
3. **Real Personal Feedback Loop (~15%, growing via M1)**: Real L0 Antigravity/Cursor/WhisperFlow trajectories + human `Approve / Dismiss / Supersede` clicks in Kora Desktop.

### 5.4 Colab & Production Guardrails (Inherited from `kora` + `whisper-cs-asr` Rules)

- **Code Is Truth, Zero Notebook Mud**: All data, eval, train, calibration, and ONNX export logic lives in tested `.py` modules (`ml/kora_gate/`) verified locally via `pytest` + `ruff` before every Colab submission.
- **Colab Lifecycle Discipline**: Every remote job runs via `scripts/colab_run.py --detached --poll-interval 30` with `try/finally colab stop`, GPU allowlist `{"T4", "L4", "A100"}`, explicit T4 FP16+GradScaler guard (`major >= 8` for BF16), CU usage logging, and immediate post-train HF Hub persistence.
- **Kora Runtime Guardrails**: Rule 1 (Zero cloud keys in runtime), Rule 4 (Inbox Zero-Leakage), Rule 10 (No DB Mutex held across `Kora-Gate` ONNX inference), Rule 11 (`< 200 ms` cold desktop boot with lazy async model load and graceful fallback to v3 RRF).

---

## 6. Phased Execution Roadmap (M0 → M4) & Publication Artifacts

| Milestone | Scope | Concrete Deliverables & Exit Gate |
| :--- | :--- | :--- |
| **M0 — `Kora-Eval` & `exp00_baselines`** | Build frozen benchmarks & measure v3 + zero-shot SLMs before any training. | - `ml/kora_gate/` Python package (`pyproject.toml`, `pytest`, `ruff`, `colab_run.py`).<br>- Frozen `kora-devbench-zh-en-v1` (200 cases, DeepSeek+Grok cross-verified) + `LongMemEval-S` / `LoCoMo` / `general-nli-guard-v1` loaders.<br>- `docs/benchmarks/exp00-baselines.{json,md}` + bad-case autopsy of Kora v3.0.0. |
| **M1 — L0 Passive Ingest & Prefix-Stable Context** | Kill the "manual feeding" friction FIRST & start collecting real personal data. | - Read-only incremental collectors for **Antigravity**, **Cursor**, and **WhisperFlow** (optional Claude Code) with secret redaction.<br>- Deterministic `[STABLE_PROFILE]` + `[SESSION_TOPIC_RECALL]` split in `kora_context`.<br>- Schema v4 migration (`raw_events` + 4-view edges + provenance trust tier). |
| **M2 — `Kora-Gate` Colab Training (`exp01`–`exp07`)** | Core ML experimentation on Colab Pro (60+ CU). | - Leak-filtered bilingual 4-primitive dataset (`~20k–30k` rows).<br>- Execute `exp01`–`exp07` (Track B `Qwen3-0.6B` SFT → Soft-KL Calibration → DPO → GRPO → Track A `bge-reranker` → `Qwen3-1.7B` Scale → Model Soup).<br>- Export winning INT8/FP16 ONNX pack to `xiaoli1234/kora-gate` (`manifest.json` + SHA256). |
| **M3 — Native Rust Integration (`kora-core`)** | Bring winning `Kora-Gate` ONNX model into Rust production. | - Rust `ort` wrapper for single-step `Kora-Gate` inference (outside DB mutex, graceful fallback).<br>- Upgrade `kora_find` (gated routing + calibrated reranking + adaptive stopping) & `kora_remember` (5-class NLI + safety check).<br>- Same-hardware RTX 4060 / CPU benchmark + Rule 14 stress test (`p99 < 100 ms`). |
| **M4 — Offline Dreaming, Flywheel & Paper** | Close autonomous loop & publish monograph. | - `kora_dream_pull` / `kora_dream_commit` protocol (MCP default + optional local `Qwen3-4B` ablation `exp08`).<br>- WhisperFlow human speech-correction export for `whisper-cs-asr` v7.<br>- Finalize `docs/report/kora-v4-technical-report.md` & `docs/report/kora-gate-system1-paper.md` (+ figures). |

---

## 7. Locked Architectural Decisions (2026-12-26)

1. **Dreaming Engine**: Unified `kora_dream_pull` → `extract` → `kora_dream_commit` protocol; default to MCP System-2 agent extraction + local `Kora-Gate` adjudication (zero extra VRAM), with optional local `Qwen3-4B` extraction evaluated in `exp08`.
2. **Primary Model Track**: Lead with **Track B (`Qwen3-0.6B` Single-Step Calibrated Causal LM, "Mini-Jev")**, benchmarked directly against **Track A (`bge-reranker-v2-m3` Cross-Encoder)** and **`Qwen3-1.7B` Scaling Ablation** on Colab Pro.
3. **L0 Sources**: Focus strictly on active daily tools (**Antigravity**, **Cursor**, **WhisperFlow**), keeping Claude Code as an optional secondary adapter.
4. **Research Rigor**: Follow `whisper-cs-asr`'s exact Colab-first, frozen-benchmark, anti-forgetting guardrail, and paper/tech-report standards.
