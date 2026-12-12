# dsh-pkb v2: Agent-Universal Personal Knowledge Base, Evolving Memory & Voice Workbench (Agent Spec)

> **Audience**: Architect Agent & Cursor Grok 4.7 Coding Agents.  
> **Repository / Branch**: `personal knowledge base` (`feat/phase4-asr-voice` → v2 feature branches).  
> **Companion Spec**: `whisper-cs-asr/docs/v2-architecture-and-roadmap.md`  
> **Goal**: Evolve `dsh-pkb` from a DSH-only BM25 + flat-SQLite v1 plugin into a **universal, DSH-independent Personal Knowledge & Memory Engine** accessible via **Standard MCP Server** (Cursor, Antigravity, Claude Code, DSH) and a **Standalone Local Web Workbench**, featuring **Hybrid Vector+BM25 Search**, **Evolving/Conflict-Resolving Memory**, **Lightweight Knowledge Graph**, **Voice-First Capture + Correction Flywheel**, and a **Frozen Memory Evaluation Harness (`memory-eval-v1`)**.

---

## 0. Core Architectural Principles

1. **Host-Agnostic Core (`pkb-engine` in Rust = Single Source of Truth)**:
   - All storage, indexing, vector retrieval, memory lifecycle, knowledge graph, and glossary logic live in `crates/pkb-engine` (zero cloud dependency, zero GPU hard dependency, local files + SQLite + Tantivy).
   - Every frontend—`dsh-pkb-host` (DSH Cordis plugin), **`pkb-mcp`** (standard MCP server for Cursor/Antigravity/Claude Code), and **`pkb-workbench`** (standalone local Web UI)—is a thin adapter over `pkb-sidecar` (JSON-RPC 2.0 over stdio) or `pkb-engine`.
2. **Zero-Regression & Zero-Docker Guarantee**:
   - Existing `dsh-pkb` v1 contracts (`status`, `ingest`, `list_documents`, `search`, `read`, `remember`, `list_memory`, `memory_digest`, `set_pin`, `domain_glossary`, `promote_to_memory`) remain 100% backwards-compatible.
   - ASR integration remains strictly optional (`asr.enabled = false` by default); when enabled, it talks to any OpenAI-compatible `/v1/audio/transcriptions` endpoint (`whisper-cs-asr`).
3. **Evaluation-Driven Memory Engineering**:
   - Just like `whisper-cs-asr`'s `frozen_v1`, every retrieval/memory upgrade MUST be measured quantitatively on a deterministic, frozen benchmark (`research/eval/memory_eval_v1.json`) rather than vibes.

---

## 1. System Topology (v2)

```text
         ┌──────────────────────┐   ┌──────────────────────┐   ┌───────────────────────┐
         │ Cursor / Antigravity │   │ Standalone Local Web │   │ DeepSeek Harness      │
         │ / Claude Code (MCP)  │   │ Workbench (:3077)    │   │ (dsh-pkb-host/client) │
         └──────────┬───────────┘   └──────────┬───────────┘   └──────────┬────────────┘
                    │ stdio / Streamable HTTP  │ HTTP + Web Audio         │ Cordis / HTTP
                    ▼                          ▼                          ▼
         ┌──────────────────────┐   ┌──────────────────────────────────────────────────┐
         │  pkb-mcp (TS/Rust)   │   │  pkb-http-bridge (shared by Workbench & DSH)     │
         │  Standard MCP Tools  │   │  + Optional ASR Client + Feedback Store + Intent │
         └──────────┬───────────┘   └────────────────────────┬─────────────────────────┘
                    │ JSON-RPC 2.0                           │ JSON-RPC 2.0       │ HTTP
                    ▼                                        ▼                    ▼
         ┌────────────────────────────────────────────────────────┐   ┌────────────────────┐
         │             pkb-sidecar / pkb-engine (Rust)            │   │ whisper-cs-asr v2  │
         │  - File Truth (notes/, originals/, audio_notes/)       │   │ (Standalone GPU)   │
         │  - Tantivy BM25 Index                                  │   │ /v1/audio/...      │
         │  - Local Vector Store (SQLite blob / sqlite-vec + RRF) │   │ /v1/speakers/...   │
         │  - Evolving Memory (decay, reinforcement, supersedes)  │   └────────────────────┘
         │  - Lightweight Knowledge Graph (entities, relations)   │
         │  - Session-Aware domain_glossary v2                    │
         └────────────────────────────────────────────────────────┘
```

---

## 2. Workstream Specifications

### Track PKB-1: Standard MCP Server (`packages/pkb-mcp` or `crates/pkb-mcp`) + Standalone Web Workbench (`apps/pkb-workbench`)
**Objective**: Let the user immediately use & dogfood the full PKB + Memory + Voice loop in **Cursor, Antigravity, Claude Code, and a local browser** without needing DSH installed!

#### 1.1 Standard MCP Server (`plugins/dsh-pkb-mcp/`)
- Implements Model Context Protocol (MCP over `stdio`, using official `@modelcontextprotocol/sdk` or lightweight JSON-RPC 2.0 stdio framing) spawning/talking to `pkb-sidecar`.
- Config via env vars: `PKB_PROJECT_ROOT`, `DSH_HOME`, `PKB_SIDECAR_PATH`, `DSH_PKB_ASR_ENABLED`, `DSH_PKB_ASR_ENDPOINT`.
- **Exposed MCP Tools**:
  - `pkb_status` — vault health, index stats, memory counts, ASR reachability.
  - `pkb_search` (`query`, `mode?: "hybrid"|"bm25"|"vector"`, `top_k?`) — returns ranked chunks/docs with scores & snippets.
  - `pkb_read` (`path`, `start_line?`, `end_line?`) — confined vault read.
  - `pkb_ingest` (`name`, `text`, `kind?: "note"|"original"`) — ingest & auto-index (BM25 + vector + entity extraction).
  - `pkb_remember` (`text`, `scope?: "project"|"global"`, `tier?: "episodic"|"semantic"`, `source?`, `supersedes_id?`) — write memory with conflict detection.
  - `pkb_memory_digest` (`budget_chars?`, `query?`) — context-aware digest (pinned + decayed/reinforced + query-relevant).
  - `pkb_promote_memory` (`path`, `text`, `scope?`) — promote doc excerpt into memory.
  - `pkb_domain_glossary` (`budget_tokens?`, `active_terms?`, `recent_query?`) — session-aware Whisper prompt generator.
  - `pkb_graph_query` (`entity`, `depth?: 1|2`) — query related entities, docs, and memories.
  - `pkb_transcribe_audio` (`audio_path`, `use_glossary?: true`, `speaker_profile?`, `save_as_note?: false`) — optional voice transcription tool calling `whisper-cs-asr`.
- **Exposed MCP Resources**:
  - `pkb://memory/digest` (live memory digest)
  - `pkb://glossary/current` (live ASR glossary prompt)
- Deliver ready-to-paste `mcp.json` snippets for **Cursor** (`~/.cursor/mcp.json`) and **Antigravity**.

#### 1.2 Standalone Local Web Workbench (`apps/pkb-workbench/`)
- Thin Node HTTP server + Vite/React UI (reusing `dsh-pkb-host`'s `handlePkbRequest` and `dsh-pkb-client` components!) started with one command (`npm run workbench`, listens on `http://127.0.0.1:3077`).
- **Features**:
  1. **Push-to-Talk & Long Voice Memo Recorder** (Web Audio / `MediaRecorder` → live `whisper-cs-asr` with real-time display of injected `domain_glossary`, `latency_ms`, `speaker_similarity`).
  2. **Implicit Correction Feedback Loop**: editable transcript box tracks diffs against `asr_raw`; clicking **"Save / Copy / Remember"** automatically logs `(audio, asr_raw, user_corrected, diff_terms)` to the local feedback store and promotes newly corrected terms into `domain_glossary`!
  3. **Utterance Intent Router (Rule + Optional LLM-free Heuristic)**: detects voice commands like `"记一下..."` / `"remember that..."` (pre-selects *Save as Memory*), `"搜一下..."` / `"search..."` (runs `pkb_search`), or default note/chat mode.
  4. **Knowledge & Hybrid Search Inspector**: upload `.md`/`.txt`/audio memos, inspect BM25 vs. Vector vs. Hybrid RRF rankings side-by-side, promote snippets to memory.
  5. **Memory & Entity Graph Viewer**: inspect active vs. superseded memory lineage, decay/reinforcement scores, pin/archive controls, and entity-relation links.

---

### Track PKB-2: Hybrid Retrieval Engine (Tantivy BM25 + Local Embeddings + RRF)
**Objective**: Solve cross-lingual & semantic retrieval failure (e.g., searching `"语义召回"` finds a note titled `"sqlite-vec RAG architecture"`).

- **Chunking (`crates/pkb-engine/src/chunker.rs`)**:
  - Deterministic Markdown-aware chunker (splits on headings `#`/`##`/`###` and paragraphs, target `~300–500` chars with `60`-char overlap, stores `doc_id`, `chunk_index`, `heading`, `char_start`, `char_end`, `text`).
- **Local Multilingual Embedding Provider (`crates/pkb-engine/src/embed.rs`)**:
  - Clean Rust trait `Embedder { fn dim(&self) -> usize; fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>>; }`.
  - Production implementation: local ONNX multilingual model (`BAAI/bge-small-zh-v1.5` or `intfloat/multilingual-e5-small` via `fastembed` / `ort` crate, cached strictly under `HF_HOME` — **zero network calls after first download, CPU `< 20 ms` per query**), PLUS a deterministic `HashEmbedder` fallback for zero-download unit tests and offline mode!
- **SQLite Vector Storage (`document_chunks` + `chunk_embeddings` / `memory_embeddings`)**:
  - Store `L2`-normalized `f32` little-endian blobs in SQLite (or `sqlite-vec` virtual table when loaded); for personal vaults up to ~50k chunks, exact SIMD/dot-product cosine scan in Rust takes `< 5 ms` with 100% recall and zero native-extension portability headaches on Windows!
- **Reciprocal Rank Fusion (`crates/pkb-engine/src/hybrid.rs`)**:
  $$\text{RRF}(d) = \frac{w_{\text{bm25}}}{k + \text{rank}_{\text{bm25}}(d)} + \frac{w_{\text{vec}}}{k + \text{rank}_{\text{vec}}(d)}, \qquad k = 60$$
  - Supports `mode: "hybrid" | "bm25" | "vector"` in `Engine::search_v2(...)` and JSON-RPC `search`.
  - Returns matched chunk snippet + heading + breakdown `{ bm25_score, vector_score, rrf_score }` for full observability.

---

### Track PKB-3: Evolving Memory Lifecycle, Decay & Conflict Resolution
**Objective**: Upgrade flat SQLite rows into a biologically inspired, conflict-aware memory system that keeps prompts sharp and contradiction-free.

#### SQLite Schema Migration (`v1 → v2`, backward-compatible `ALTER TABLE` / new tables)
```sql
-- New columns on `memories` (with safe defaults for v1 rows):
-- tier TEXT NOT NULL DEFAULT 'semantic'        -- 'episodic' | 'semantic'
-- importance REAL NOT NULL DEFAULT 0.5         -- 0.0..1.0
-- access_count INTEGER NOT NULL DEFAULT 0
-- last_accessed_at INTEGER NOT NULL DEFAULT 0
-- updated_at INTEGER NOT NULL DEFAULT 0
-- superseded_by TEXT DEFAULT NULL              -- FK to newer memory.id
-- topic_key TEXT DEFAULT NULL                  -- optional canonical topic slug (e.g. 'cursor.default_model')
-- audio_ref TEXT DEFAULT NULL                  -- optional 'audio_notes/<id>.wav#12.4-18.9'

CREATE TABLE IF NOT EXISTS memory_events (
  id TEXT PRIMARY KEY,
  memory_id TEXT NOT NULL,
  event_type TEXT NOT NULL,  -- 'created' | 'accessed' | 'reinforced' | 'superseded' | 'consolidated' | 'pinned'
  detail TEXT,
  created_at INTEGER NOT NULL
);
```

#### Core Algorithms (`crates/pkb-engine/src/memory_lifecycle.rs`)
1. **Effective Salience Scoring**:
   $$S(m, t) = \mathbb{I}[\text{pinned}] \cdot 10.0 + \text{importance}(m) \cdot \exp\left(-\lambda_{\text{tier}} \cdot \Delta t_{\text{days}}\right) \cdot \left(1 + \alpha \ln(1 + \text{access\_count})\right)$$
   - `episodic` memories decay faster (`λ_episodic = 0.07`, ~10-day half-life); `semantic` memories decay slowly (`λ_semantic = 0.005`, ~138-day half-life); `pinned` memories never decay.
   - Retrieving/referencing a memory increments `access_count` and refreshes `last_accessed_at` (spaced-repetition reinforcement!).
2. **Conflict Detection & Supersession**:
   - On `remember(new_mem)`:
     - Check existing active memories matching the same `topic_key` OR high embedding cosine similarity (`>= 0.82`) within the same scope.
     - If an explicit `supersedes_id` is passed OR conflict heuristic triggers (same topic/entity + negation/replacement pattern such as `"不再用/不用/改用/switch to/prefer/instead of"`):
       - Mark old memory `status = 'superseded'`, `superseded_by = new_mem.id`, log `memory_events('superseded')`.
       - Keep old memory queryable in audit history (`include_superseded: true`), while **excluding it from `memory_digest` and default retrieval** so the LLM never sees contradictory instructions!
3. **Episodic → Semantic Consolidation (`consolidate_memories`)**:
   - Groups related aged `episodic` memories (same entity/cluster with `>= 3` entries) and produces consolidation candidates (or deterministically merges duplicates) for user/agent confirmation into durable `semantic` memories.
4. **Query-Aware Memory Digest (`memory_digest_v2(budget_chars, query?)`)**:
   - Allocates budget across: (1) Pinned memories (always included), (2) Top query-relevant active memories (if `query` given), (3) Highest-salience semantic/recent episodic memories.

---

### Track PKB-4: Lightweight Knowledge Graph & Session-Aware `domain_glossary` v2
**Objective**: Replace regex-only term scraping with structured entity/relation extraction that improves both multi-hop retrieval and Whisper contextual prompting.

#### SQLite Graph Tables
```sql
CREATE TABLE IF NOT EXISTS entities (
  id TEXT PRIMARY KEY,
  canonical_name TEXT NOT NULL,
  normalized_key TEXT NOT NULL UNIQUE,   -- lowercase canonical key
  entity_type TEXT NOT NULL,             -- 'project' | 'tool' | 'concept' | 'person' | 'preference' | 'decision'
  aliases_json TEXT NOT NULL DEFAULT '[]',
  mention_count INTEGER NOT NULL DEFAULT 1,
  last_seen_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS relations (
  id TEXT PRIMARY KEY,
  src_entity_id TEXT NOT NULL,
  rel_type TEXT NOT NULL,                -- 'uses' | 'depends_on' | 'prefers' | 'replaces' | 'part_of' | 'mentioned_in'
  dst_entity_id TEXT NOT NULL,
  evidence_ref TEXT NOT NULL,            -- 'doc:<path>' or 'mem:<id>'
  weight REAL NOT NULL DEFAULT 1.0,
  created_at INTEGER NOT NULL
);
```

- **Zero-LLM Deterministic Extractor (`crates/pkb-engine/src/graph.rs`)**:
  - Automatically runs on every `ingest` and `remember`:
    - Extracts technical entities (CamelCase, kebab-case, snake_case, acronyms, backtick-quoted spans, Markdown headings, Chinese-English noun pairs).
    - Extracts co-occurrence & pattern-based relations (`"用 X 做 Y"`, `"X replaces Y"`, `"X based on Y"`, document-membership edges).
  - Supports `Engine::graph_neighbors(entity, depth)` (1–2 hop BFS returning connected entities, memories, and documents).
- **Session-Aware `domain_glossary` v2**:
  - Priority ranking (strictly capped at `budget_tokens`, default `180`):
    1. **Active Session Terms** (`active_terms` passed by IDE/Workbench — e.g. current open file identifiers, recent user voice corrections!)
    2. **Recently Corrected ASR Terms** (from the Implicit Correction Flywheel!)
    3. **Pinned Memory Entities**
    4. **Graph-Central Entities** (weighted by `mention_count * recency` + 1-hop neighbors of `recent_query`)
    5. **Document Titles & High-Frequency Technical Identifiers**

---

### Track PKB-5: Voice-First Knowledge Capture & Feedback Store
- **Audio-Anchored Notes (`audio_notes/`)**:
  - When ingesting a long voice recording via `whisper-cs-asr` (`response_format=verbose_json`), store a Markdown note containing structured timestamped segments (`[00:12.4 - 00:18.9] ...`) linked to the local audio file path so any memory promoted from it retains `audio_ref`!
- **Correction Feedback Store (`feedback_corrections` table + JSONL export)**:
  - Captures `(id, audio_path, prompt_used, asr_raw, user_corrected, diff_terms_json, created_at)` whenever the user edits a voice transcript before saving/sending.
  - Exposes `GET /dsh-pkb/feedback/export` to dump clean JSONL ready for `whisper-cs-asr/scripts/train_personal_lora.py`!

---

### Track PKB-6: Frozen Memory & Retrieval Evaluation Harness (`research/eval/`)
**Objective**: Objective quantitative benchmarking for every PKB & Memory change (mirroring `whisper-cs-asr`'s `frozen_v1`).

- **Frozen Suite (`research/eval/memory_eval_v1.json`)**:
  - 40+ curated bilingual Chinese–English test cases across 4 categories:
    1. **Cross-Lingual Semantic Retrieval** (15 queries: Chinese spoken query → English-heavy technical note, and vice versa).
    2. **Exact Identifier / Code-Switching Lookup** (10 queries: `sqlite-vec`, `pkb-sidecar`, `promote_to_memory`).
    3. **Memory Conflict & Supersession** (10 multi-turn timelines: initial preference → later override → assert latest wins and superseded row is absent from `memory_digest`).
    4. **Domain Glossary Precision** (10 session scenarios: assert target terms fit inside `budget_tokens=180` with high precision).
- **Metrics Reported (`research/eval/run_memory_eval.py` or `cargo test --test memory_eval`)**:
  - `Recall@1`, `Recall@5`, `MRR` (comparing BM25-only vs. Vector-only vs. Hybrid RRF)
  - `Supersession Accuracy` (% of conflict updates properly hiding stale facts)
  - `Digest Token Efficiency` (relevant fact coverage within fixed char/token budget)
  - `Glossary Hit Rate@180tok` & P95 query latency (`< 50 ms` local target).

---

## 3. Recommended Implementation Sequence & Gates

| Milestone | Scope | Acceptance Gate |
| :--- | :--- | :--- |
| **P-M1: Standalone Web Workbench + MCP Server** | `plugins/dsh-pkb-mcp/` + `apps/pkb-workbench/` wired to real `pkb-sidecar` + optional local RTX 4060 `whisper-cs-asr` | User can open `localhost:3077` in browser, hold mic, see glossary prompt + transcript + save note/memory; Cursor/Antigravity can call `pkb_search`/`pkb_remember` via MCP |
| **P-M2: Frozen Memory Eval Harness (`memory-eval-v1`)** | Baseline BM25 + v1 flat-memory benchmark report | Deterministic harness runs in `< 5s` and records v1 baseline `Recall@5`, `MRR`, `Supersession Acc` |
| **P-M3: Hybrid Search (BM25 + Local ONNX Vector + RRF)** | `chunker.rs`, `embed.rs`, `hybrid.rs`, SQLite vector tables | Measurable `+15%`+ jump in cross-lingual `Recall@5` on `memory-eval-v1` with P95 `< 50 ms` |
| **P-M4: Evolving Memory Lifecycle & Conflict Resolution** | `memory_lifecycle.rs`, SQLite v2 migration, decay/reinforcement, `superseded_by` | `>= 90%` Supersession Accuracy on `memory-eval-v1`; zero regression on all v1 tests |
| **P-M5: Knowledge Graph + Session Glossary v2 + Feedback Store** | `graph.rs`, `entities`/`relations`, session-aware `domain_glossary` v2, correction feedback export | Multi-hop graph tests green; correction edit immediately boosts glossary & exports valid Personal LoRA JSONL |
