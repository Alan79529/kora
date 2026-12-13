# Kora v2 — Phased Development Plan (Cursor Grok 4.7 Slices)

> Read `docs/kora-v2-architecture.md` and `docs/rules.md` before coding any slice.  
> Every slice owns a strictly disjoint set of files and has a hard automated verification gate.

---

## Milestone K1: `kora-core` Clean-Sheet Rust Engine & `memory-eval-v1`

### Slice K1-A: Rust Workspace, SQLite WAL Storage, Vault & CJK+EN Hybrid Search (`grok-4.7-xhigh-fast`)
- **Files**:
  - `Cargo.toml` (add workspace members `crates/kora-core`, `crates/kora-mcp`, `crates/kora-server` cleanly alongside legacy crates or clean v2 members)
  - `crates/kora-core/Cargo.toml`
  - `crates/kora-core/src/{lib,error,paths,db,tokenizer,embedder,vault,search}.rs`
  - `crates/kora-core/tests/{vault_tests,search_tests}.rs`
- **Deliverables**:
  - SQLite WAL + FTS5 schema (`documents`, `chunks`, `chunks_fts`, `chunk_vectors`, `memories`, `entities`, `edges`, `schema_meta`).
  - Vault Markdown CRUD (YAML frontmatter `id`, `title`, `space`, `tags`, `source`, `created_at`, `updated_at`), content-hashed file/PDF ingestion (`pdf-extract` or pure-Rust PDF text extractor with graceful fallback), paragraph-aware chunker.
  - CJK-bigram + ASCII tokenizer feeding FTS5 BM25 + `Embedder` trait (`LocalBilingualEmbedder` 384-d) + RRF (`k=60`) hybrid search with `space` filtering & mode (`hybrid | bm25 | vector`).
- **Gate**: `cargo test -p kora-core` 100% pass, including concurrent multi-connection WAL stress test and CJK+EN hybrid recall test.

### Slice K1-B: Evolving Memory Engine, Knowledge Graph & `memory-eval-v1` (`grok-4.7-high-fast`)
- **Files**:
  - `crates/kora-core/src/{memory,graph,glossary,engine}.rs`
  - `crates/kora-core/tests/{memory_tests,graph_tests,memory_eval_v1}.rs`
- **Deliverables**:
  - Full `KoraEngine` facade combining Vault + Hybrid Search + Evolving Memory + Knowledge Graph + Glossary.
  - Memory lifecycle: `propose_memory` (`inbox`), `create_memory` (`active`), `approve_inbox_item(id, supersedes_id)`, `reject_inbox_item`, `supersede_memory`, `set_pin`, `touch_memory`, `effective_strength`, `find_conflict_candidates`, `compile_briefing(budget_tokens=500)` (strictly excludes `inbox`/`superseded`/`archived`, enforces token budget!).
  - Knowledge Graph: automatic extraction of `[[wikilinks]]`, `#tags`, capitalized/technical English terms & acronyms (`MAPPO`, `CTranslate2`, `dsh-pkb`, `UAV`, `MEC`, `sqlite-vec`), co-occurrence edges, `graph_snapshot(space)`, `graph_neighbors(entity, hops=2)`, `export_domain_glossary(space, budget_tokens=180)`.
  - **`memory-eval-v1`** integration test suite asserting:
    1. Hybrid RRF beats or matches BM25-only on bilingual technical queries (`Recall@5 >= 0.85`).
    2. Superseded memories never appear in active briefing or default recall.
    3. Inbox candidates never leak into `compile_briefing`.
    4. Multi-threaded concurrent WAL read/write (16 threads × 20 ops) completes with 0 lock errors.
- **Gate**: `cargo test -p kora-core` + `cargo clippy -p kora-core --all-targets -- -D warnings` clean.

---

## Milestone K2: `kora-mcp` (Stdio MCP Server) & `kora-server` (Local HTTP + SSE + ASR Bridge)

### Slice K2-A: Standalone `kora-mcp` Binary + Cross-Agent Skill (`grok-4.7-high-fast`)
- **Files**:
  - `crates/kora-mcp/Cargo.toml`
  - `crates/kora-mcp/src/{main,protocol,handlers}.rs`
  - `crates/kora-mcp/tests/mcp_integration.rs`
  - `skills/kora-pkb/SKILL.md`
- **Deliverables**:
  - Zero-bloat Rust stdio JSON-RPC 2.0 MCP Server (`protocolVersion: "2024-11-05"`):
    - `initialize`, `notifications/initialized`, `ping`
    - `resources/list`, `resources/read` (`kora://profile/briefing`, `kora://spaces`, `kora://glossary`)
    - `tools/list`, `tools/call` (9 tools with anti-conflict descriptions: `kora_briefing`, `kora_search`, `kora_read_note`, `kora_list_notes`, `kora_save_note`, `kora_recall_memory`, `kora_propose_memory`, `kora_graph_neighbors`, `kora_get_glossary`)
    - `prompts/list`, `prompts/get` (`distill-space`, `audit-memory-conflicts`, `session-briefing`)
  - Integration test spawning the compiled `kora-mcp` binary over stdin/stdout and running a full end-to-end agent workflow (save note → search → propose memory to Inbox → verify briefing does NOT leak Inbox until approved!).
- **Gate**: `cargo test -p kora-mcp` + `cargo clippy -p kora-mcp --all-targets -- -D warnings` clean.

### Slice K2-B: `kora-server` Local Axum HTTP/SSE + `whisper-cs-asr` Proxy (`grok-4.7-high-fast`)
- **Files**:
  - `crates/kora-server/Cargo.toml`
  - `crates/kora-server/src/{lib,main,routes,asr_bridge}.rs`
  - `crates/kora-server/tests/http_api.rs`
- **Deliverables**:
  - Binds `127.0.0.1:7788` (configurable `KORA_PORT`), serves:
    - `GET /health`, `GET /v1/briefing`, `GET /v1/spaces`, `GET /v1/glossary` (compatible with `whisper-cs-asr/scripts/ptt_client.py`!)
    - Notes CRUD + file/PDF upload (`GET/POST /v1/notes`, `GET/PUT/DELETE /v1/notes/:id`)
    - Hybrid Search (`GET /v1/search?q=...&space=...&mode=hybrid`)
    - Memories & Inbox Triage (`GET /v1/memories`, `POST /v1/memories`, `GET /v1/inbox`, `POST /v1/inbox/:id/approve`, `POST /v1/inbox/:id/reject`, `POST /v1/memories/:id/pin`, `POST /v1/memories/:id/supersede`)
    - Knowledge Graph (`GET /v1/graph?space=...`, `GET /v1/graph/neighbors?entity=...`)
    - Local ASR Proxy (`POST /v1/asr/transcribe` forwarding multipart audio + auto-fetched Kora glossary to `ASR_SERVER_URL`, default `http://127.0.0.1:8000`, plus optional `save_as_note=true`!).
- **Gate**: `cargo test -p kora-server` + `cargo clippy -p kora-server --all-targets -- -D warnings` clean.

---

## Milestone K3: `Kora.exe` — Tauri 2 macOS-Style Native Windows Desktop App

### Slice K3-A: Tauri 2 Shell + macOS 3-Pane Design System + Vault & Spotlight (`grok-4.7-high-fast`)
- **Files**:
  - `apps/kora-desktop/package.json`, `vite.config.ts`, `tsconfig.json`, `index.html`, `src/**`
  - `apps/kora-desktop/src-tauri/{Cargo.toml,tauri.conf.json,build.rs,src/main.rs,src/lib.rs,src/commands.rs}`
- **Deliverables**:
  - Tauri 2 Rust backend embedding `kora-core` directly via Tauri IPC commands + background `kora-server` listener on `127.0.0.1:7788` (graceful if port busy) + Win11 Mica/Acrylic window styling + System Tray.
  - macOS-inspired 3-pane React 19 + TypeScript + Tailwind v4 UI:
    - Frosted left sidebar: `All Notes`, `Memory Inbox` (live badge), `Memories`, `Knowledge Graph`, `Voice Capture`, `Domain Spaces`
    - Crisp middle note list + `Ctrl+K` Spotlight Hybrid Search modal (BM25 + Vector RRF)
    - Focus Markdown Editor with live preview toggle, `[[wikilink]]` click navigation, Space/Tag chips, drag-and-drop MD/PDF import, and **"Copy Distill Prompt for Agent"** button (zero LLM API!).

### Slice K3-B: Memory Inbox Triage, Evolution Timeline, Interactive Graph & Voice Capture (`grok-4.7-high-fast`)
- **Files**:
  - `apps/kora-desktop/src/views/{InboxView,MemoriesView,GraphView,VoiceView}.tsx`
  - `apps/kora-desktop/src/components/**`
  - `apps/kora-desktop/src/__tests__/**` (Vitest unit & component tests)
- **Deliverables**:
  - **Memory Inbox Triage**: Approve, Edit-before-Approve, **Supersede existing memory** (auto-suggests conflict candidates!), Reject; shows `source_agent` pill (`Cursor`, `Antigravity`, `Voice`, `Human`) & clickable `source_doc_ids`.
  - **Memories & Evolution**: Pinned Core Profile section, strength/decay indicator bars, click to inspect `superseded_by` history chain, live `< 500 token` Briefing preview.
  - **Interactive Knowledge Graph**: Smooth pan/zoom force-directed Canvas/SVG graph colored by entity type/space, click node to highlight neighbors and jump straight to linked notes/memories.
  - **Local Voice Capture**: WebAudio microphone recorder + audio file drop -> sends to local `whisper-cs-asr` (`127.0.0.1:8000`) with auto-injected Kora glossary + optional CAM++ `speaker_profile` + 1-click **"Save Transcript as Note"** + correction feedback button (`POST /v1/feedback`!).

### Slice K3-C: Bespoke macOS App Icon, Real `Kora.exe` Build & Live Full-Stack Verification
- Generate sleek macOS-style `Kora` app icon (`image-generator`), convert to Tauri icon set (`32x32`, `128x128`, `icon.ico`).
- Build real Windows executable & installer via `cargo tauri build` (`Kora.exe` + NSIS `.exe` installer).
- Live end-to-end verification on this Windows machine: `Kora.exe` + `kora-mcp.exe` (concurrent SQLite WAL) + `whisper-cs-asr` RTX 4060 working together seamlessly!
