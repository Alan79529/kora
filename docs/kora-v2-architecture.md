# Kora v2 — Clean-Sheet Product & System Architecture (Agent-Oriented Spec)

> **Product Name**: **Kora** (*Personal Context OS — "Your local vault. Every agent's memory."*)  
> **Audience**: Architect & coding agents (Cursor Grok 4.7).  
> **Mandate**: Clean-sheet v2 rebuild. Do **NOT** carry forward v1 DSH-plugin coupling or per-repo `.pkb/` silos.

---

## 1. Product Definition (Frozen)

1. **Human-Centered, Not Repo-Centered**:
   - **No per-`.git`-repository splitting.** Repo-local coding rules belong in Cursor Rules / `AGENTS.md` / `.cursor/rules`.
   - **Kora belongs to the PERSON**, organized by **Spaces / Domains** (e.g. `agent-pkb`, `small-model-rl`, `uav-mec-rl`, `general`) rather than git worktrees.
2. **Zero External LLM API Keys Inside the Desktop App**:
   - The native Windows desktop app (**`Kora.exe`**, Tauri 2, macOS-inspired 3-pane aesthetic) is a **100% offline, zero-API-key** local vault, hybrid search workbench, knowledge graph explorer, local voice capture pad (wired to local `whisper-cs-asr`), and **Memory Governance / Inbox Triage Console**.
   - **External AI Agents (Cursor, Antigravity, Claude Code)** connected via **`kora-mcp`** serve as the interchangeable reasoning brain that reads notes, distills memories, detects conflicts, and proposes memory cards into Kora's **Memory Inbox**.
3. **Strict Complement to Agent-Native Memory (Zero Conflict)**:
   - Agent-native memory = *"how to code in THIS repo / IDE"*.
   - Kora MCP = *"who YOU are across all agents, your long-term preferences & principles, your research/domain vault, and your evolving conclusions"*.
   - Pull-on-demand retrieval (never bloats system prompts), `< 500 token` Pinned Briefing, and **Inbox-first agent writes** (`status = 'inbox'` by default; human clicks Approve / Edit / Supersede / Reject in `Kora.exe`).

---

## 2. Three-Layer Personal Context Model

| Layer | Name | Source of Truth | Purpose |
| :--- | :--- | :--- | :--- |
| **L1** | **Vault (Knowledge)** | Files under `$KORA_HOME/notes/` (Markdown with YAML frontmatter) + `$KORA_HOME/originals/` (content-hashed PDFs/docs) | Raw notes, papers, voice transcripts, experiment logs. Unlimited size; searched on demand. |
| **L2** | **Evolving Memory** | SQLite `memories` table (`$KORA_HOME/index/kora.sqlite`, WAL mode) | Concise distilled cards (`profile`, `preference`, `principle`, `conclusion`, `fact`) with lifecycle `inbox -> active -> superseded -> archived`, Ebbinghaus decay, `pinned`, `source_agent`, `source_doc_ids`, and `supersedes_id`. |
| **L3** | **Domain Graph & Glossary** | SQLite `entities` + `edges` tables | Lightweight automatic entity/acronym/wikilink/tag graph linking L1 notes and L2 memories across Spaces; exports token-budgeted `domain_glossary` to local `whisper-cs-asr`. |

---

## 3. Clean-Sheet Workspace & Crate Architecture

```text
crates/
  kora-core/        # Pure Rust core library (zero UI/HTTP deps):
                    #   - Storage: SQLite WAL (rusqlite bundled + fts5) + busy_timeout=5000ms
                    #   - Vault: Markdown frontmatter CRUD, [[wikilink]] + #tag parsing, PDF text ingest
                    #   - Hybrid Search: CJK-bigram + ASCII FTS5 BM25 + local dense vectors + RRF (k=60)
                    #   - Embeddings: pluggable local offline Embedder (deterministic bilingual char/word hash
                    #     baseline + optional local ONNX Runtime model in $HF_HOME/models/embeddings/)
                    #   - Evolving Memory: Inbox triage, Approve/Reject/Supersede, Ebbinghaus strength decay,
                    #     conflict candidate detection, <500 token Briefing compiler
                    #   - Knowledge Graph: entity/acronym extraction, co-occurrence edges, 1-2 hop traversal,
                    #     domain_glossary(budget_tokens) for whisper-cs-asr
  kora-mcp/         # Standalone stdio MCP Server (kora-mcp.exe) — MCP 2024-11-05 JSON-RPC:
                    #   - Resources: kora://profile/briefing, kora://spaces, kora://glossary
                    #   - Tools (9): kora_briefing, kora_search, kora_read_note, kora_list_notes,
                    #       kora_save_note, kora_recall_memory, kora_propose_memory,
                    #       kora_graph_neighbors, kora_get_glossary
                    #   - Prompts (3): distill-space, audit-memory-conflicts, session-briefing
  kora-server/      # Lightweight local Axum HTTP/JSON + SSE server (127.0.0.1:7788):
                    #   - Full REST API mirroring kora-core for web dev & whisper-cs-asr bridge
                    #   - GET /v1/glossary (100% compatible with whisper-cs-asr/scripts/ptt_client.py!)
                    #   - POST /v1/asr/transcribe proxy -> local whisper-cs-asr (default http://127.0.0.1:8000)
apps/
  kora-desktop/     # Tauri 2 + React 19 + TypeScript + Tailwind v4 -> native Kora.exe / NSIS installer
    src-tauri/      # Embeds kora-core directly in Rust + spawns optional local HTTP glossary bridge
    src/            # macOS-inspired 3-pane workspace (Arke / Bear / Apple Notes aesthetic):
                    #   - Win11 Mica/Acrylic translucent sidebar, subtle 1px hairlines, SF/Inter/Noto CJK typography
                    #   - Ctrl+K Spotlight Hybrid Search Command Palette
                    #   - Notes Markdown Editor (split view, [[wikilinks]], drag-drop MD/PDF, "Copy Distill Prompt")
                    #   - Memory Inbox Triage Console (live count badge, Approve / Edit / Supersede / Reject)
                    #   - Memories & Evolution Timeline (Pinned Profile cards + decay bar + superseded chain)
                    #   - Interactive Knowledge Graph (force-directed canvas/SVG, filter by Space, click-to-open)
                    #   - Local Voice Capture (Push-to-Talk / file drop -> whisper-cs-asr + Kora glossary + Save Note)
skills/
  kora-pkb/SKILL.md # Portable cross-agent skill for Cursor / Antigravity / Claude Code
```

---

## 4. Storage, Concurrency & Retrieval Design

### 4.1 Concurrency (Desktop App + Multiple MCP Agents Simultaneously)
- SQLite opened with:
  - `PRAGMA journal_mode = WAL;`
  - `PRAGMA synchronous = NORMAL;`
  - `PRAGMA busy_timeout = 5000;`
  - `PRAGMA foreign_keys = ON;`
- Every write transaction is short and atomic. Both `Kora.exe` and multiple concurrent `kora-mcp.exe` processes safely read & write `$KORA_HOME/index/kora.sqlite` with zero lock errors.
- Default `$KORA_HOME`: env `KORA_HOME`, else `D:\kora_data` (if `D:\` exists on Windows, avoiding C-drive bloat) or platform local data dir (`%LOCALAPPDATA%\Kora` / `~/.local/share/kora`).

### 4.2 Bilingual CJK + English Hybrid Retrieval (`RRF k=60`)
- Standard SQLite FTS5 `unicode61` fails on unspaced Chinese phrases (`无人机轨迹规划`).
- `kora-core` normalizes indexed text via a dedicated **CJK-bigram + ASCII token preprocessor** (`"无人机轨迹 MAPPO"` → `"无人 人机 机轨 轨迹 mappo"`) stored in an FTS5 shadow column (`search_tokens`), giving exact sub-word Chinese AND English acronym BM25 scoring with zero C++ dependencies and sub-millisecond latency!
- Dense channel: stores L2-normalized float32 embeddings per chunk (`chunks_vec` table) computed by a pluggable local `Embedder` trait:
  - Default offline zero-download `LocalBilingualEmbedder` (signed feature-hashed character 2/3-grams + word unigrams in 384-d — fast, deterministic, catches morphological/character overlap & code-switching!).
  - Optional `OnnxEmbedder` when a local ONNX model (e.g. `bge-small-zh-v1.5.onnx` or `multilingual-e5-small.onnx`) is cached under `$HF_HOME/models/embeddings/` — auto-selected with zero external API keys!
- Fusion: **Reciprocal Rank Fusion (`score = w_bm25/(60 + rank_bm25) + w_vec/(60 + rank_vec)`)**.

### 4.3 Evolving Memory Mathematics
- Each active memory has:
  - `importance` $\in [0.1, 1.0]$ (pinned = `1.0`),
  - `decay_half_life_days` (default `90.0` for facts/conclusions, `365.0` for preferences/principles, $\infty$ for `pinned`),
  - Effective retention strength at age $\Delta t$ days since `last_accessed_at` with access count $n$:
    $$S(m) = \begin{cases} 1.0 & \text{if pinned} \\ \text{clamp}\!\left(\text{importance} \cdot 2^{-\Delta t / H} \cdot (1 + 0.15 \ln(1 + n)),\; 0.05,\; 1.0\right) & \text{otherwise} \end{cases}$$
- **Conflict & Supersede**:
  - When a new memory is proposed (or approved with `supersedes_id`), the old memory transitions to `status = 'superseded'`, `superseded_by = new_id`.
  - Superseded memories are **excluded** from `kora_briefing` and default `kora_recall_memory` (so stale decisions never override new ones!), while remaining inspectable in the desktop Evolution Timeline (`include_superseded=true`).
  - `find_conflict_candidates(text, space)` surfaces high-overlap active memories during Inbox triage so the user can 1-click "Supersede Old Memory".

### 4.4 Bidirectional Integration with `whisper-cs-asr`
- `kora-core` exposes `export_domain_glossary(space: Option<&str>, budget_tokens: usize)` returning high-value English technical terms, acronyms, hyphenated tokens, and CJK entities prioritized by `pinned` memories + recent notes + graph degree.
- `kora-server` exposes `GET /v1/glossary` returning `{"terms": [...], "prompt": "..."}` — directly consumed by `whisper-cs-asr/scripts/ptt_client.py --pkb-url http://127.0.0.1:7788` AND by Kora Desktop's built-in Voice Capture panel!
