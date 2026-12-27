# Kora-QA Standard (`v1.0`) — 5-Tier Full-Stack Automated Evaluation Specification

`Kora-QA` is Kora's **continuously extensible release-quality contract**. It combines deterministic automated verification (**L1–L4**, runnable via `python qa/run_qa.py` in local dev or CI) with structured multimodal Agent visual auditing (**L5**, runnable via `skills/kora-qa/SKILL.md`).

> **Evolution Contract**: Whenever a new feature, MCP tool, local model, or UI view lands in Kora, the implementing PR MUST register its acceptance check in `qa/registry.json` and add the corresponding deterministic assertion or Playwright journey before merging.

---

## Tier Overview & Release Gate Policy

| Tier | Scope | Mode | Release Gate |
| :--- | :--- | :--- | :--- |
| **L1 · Core Engine & Perf** | Compiled release `kora-server` & `kora-mcp`: bulk import, WAL concurrency, lock-free `/health`, L0 ingest/redaction, Dreaming noise filter & quality guard | Deterministic Python + Rust release binaries | **Mandatory Pass** |
| **L2 · Local SLM (`Kora-Gate`) & Shared Voice (`WhisperFlow`)** | `Kora-Gate` 4-primitive frozen devbench, ECE calibration, **Rust `ort` ↔ Python ONNX numerical parity**, CPU latency + **WhisperFlow `:18000` shared voice link** (mock contract always; live GPU hotwords/switch/speaker when `:18000` reachable) | Deterministic Python `uv` + Rust `--release` + HTTP/WS probes | **Mandatory Pass** (live GPU checks auto-skip with `SKIP_ENV` when no local GPU/weights) |
| **L3 · Cross-Agent Compatibility** | Strict MCP JSON-RPC protocol & JSON Schema validation (OpenAI/Claude/Gemini/WorkBuddy rules), non-destructive JSON/TOML/OpenCode config merge & rollback, installed CLI headless smoke (`claude`, `agent`) | Deterministic Python validator + Rust tests + optional local CLI smoke | **Mandatory Pass** |
| **L4 · Frontend E2E & DOM Invariants** | Standard **Playwright** browser suite against real isolated `kora-server` across **4 quadrants (`zh-CN`/`en` × `light`/`dark`)**: full user journeys + automated geometry/overflow/alignment/zero-code-leak guards + fixed-viewport screenshot capture | Deterministic Playwright (`qa/e2e/`) | **Mandatory Pass** |
| **L5 · Agent Visual UI Audit (Apple HIG)** | Multimodal vision Agent audits every L4 screenshot against the 10-point Apple HIG rubric + synthesizes L1–L5 into an archived Markdown release report | Agent executing `skills/kora-qa/SKILL.md` | **Mandatory Pass** (`score >= 4.0/5.0`, `0` P0 visual defects) |

---

## Detailed Acceptance Criteria per Tier

### L1 — Core Engine, Concurrency, L0 Privacy & Dreaming
1. **`L1.import_throughput`**: Importing a 40-file (~1 MB) bilingual Markdown dataset completes in **`< 1.5 s`** (`0` errors, idempotent on re-import).
2. **`L1.concurrent_health`**: While bulk import and background embedding run, concurrent `GET /health` achieves **`p99 < 100 ms`** and **`0%` failure rate** (verifies Rule 10 lock granularity).
3. **`L1.wal_multi_agent`**: 4 concurrent `kora-mcp` processes + 1 `kora-server` HTTP instance read/write simultaneously with **`0` `SQLITE_BUSY` errors**.
4. **`L1.l0_redaction_and_dedup`**: L0 ingest across all 6 collectors (`antigravity`, `cursor`, `whisperflow`, `codex`, `claude_code`, `workbuddy`) achieves **`100%` secret redaction** on synthetic API keys/Bearer tokens/private keys and **`0` duplicate rows** on re-scan.
5. **`L1.dream_noise_and_quality`**: `kora_dream(pull)` strips XML envelopes, collapses fenced code blocks, and skips terminal/diff/LaTeX/trivial-ack noise (`skipped_noise_ids` drained on `commit`); `kora_dream(commit)` rejects **`100%`** of raw code/log/overlong low-quality proposals and **`100%`** of prompt injections when `Kora-Gate` is active.

### L2 — Local SLM (`Kora-Gate`) & Shared Voice (`WhisperFlow`)
1. **`L2.gate_devbench`**: Frozen `kora-devbench-zh-en-v1` (237 cases) + `general_nli_guard_v1` (100 cases):
   - Gate F1 **`>= 98.0%`**, Abstention Precision **`>= 95.0%`**
   - Relation 5-Class Macro-F1 **`>= 95.0%`**
   - Score MRR **`>= 98.0%`**, NDCG@3 **`>= 95.0%`**
   - Safety Recall **`100.0%`**, Safety FPR **`0.0%`**
   - Calibration ECE **`< 0.05`**
2. **`L2.gate_rust_python_parity`**: On the same local ONNX pack (`$KORA_HOME/models/gate`), Rust `kora-core` `ort` inference matches Python ONNX Runtime option probabilities within **`max_abs_diff < 1e-3`** across all 4 primitives, and idle CPU p50 latency stays **`< 300 ms`** (`Gate` / `Relation`).
3. **`L2.voice_contract_mock`**: Deterministic `kora-server` ↔ mock ASR server test verifying dual-channel `prompt + hotwords` injection from vault glossary, `/v1/asr/switch` tier toggle, speaker list pass-through, correction feedback forwarding, and friendly error mapping when upstream is busy/down (`502` / `503` — zero raw stack traces).
4. **`L2.voice_live_shared`** *(optional · runs when `127.0.0.1:18000` WhisperFlow ASR is reachable)*: Verifies live `/v1/asr/health` shared-instance detection (`no duplicate spawn`), `/v1/asr/speakers`, and live vault glossary packing without crashing or starving `/health`.

### L3 — Cross-Agent MCP Protocol & Compatibility Matrix
1. **`L3.mcp_strict_schema`**: Every tool exposed by `kora-mcp` (`tools/list`) satisfies strict cross-vendor JSON Schema rules (OpenAI Codex / Anthropic Claude / Gemini / WorkBuddy): root `type: "object"`, `additionalProperties: false`, explicit `items` on all arrays, valid `required` keys, clean descriptions, zero `oneOf`/`anyOf` pitfalls.
2. **`L3.mcp_protocol_negotiation`**: `initialize` negotiates `2024-11-05`, `2025-03-26`, and `2025-06-18` cleanly, leaves stdout strictly JSON-RPC (zero debug banners), and `--self-check` exits `0` in `< 300 ms`.
3. **`L3.client_config_roundtrip`**: Non-destructive connect + backup (`.kora.bak`) + disconnect + Skill sync verified across all 3 config dialects:
   - Standard JSON (`Cursor`, `Claude Code`, `Claude Desktop`, `WorkBuddy` with `"type": "stdio"`, `Antigravity`, `Windsurf`, `Qoder`, `Trae`)
   - TOML (`Codex` `config.toml` preserving comments & sibling tables via `toml_edit`)
   - OpenCode JSON (`opencode.json` `mcp` local `command: [...]` & `environment`)
4. **`L3.live_cli_smoke`** *(runs for locally installed CLIs such as `claude` / Cursor `agent`)*: Confirms real host binary spawns `kora-mcp` without path/encoding crashes.

### L4 — Frontend Playwright E2E & DOM Geometry/Copy Invariants
Runs Playwright against a real compiled `kora-server` seeded with a clean synthetic multi-space demo vault (zero personal PII) across all **4 quadrants**:
- `zh-CN · dark` · `zh-CN · light` · `en · dark` · `en · light` (desktop `1440×900` + compact `1024×700`)

**Automated User Journeys**:
1. Notes view: select note, split-mode preview renders `[[wikilinks]]`, backlinks visible, save-as-memory action opens cleanly.
2. Memory view: L0 capture bar visible, pending Inbox cards render right-aligned `Kora-Gate` relation pills, clicking **AI Preview** opens structured briefing modal, clicking Delete shows horizontal confirm pill (`确认删除` / `Confirm delete`) + cancel `×`, History toggle works.
3. Graph view: SVG/Canvas renders non-empty nodes and edges cleanly with zero JS exceptions.
4. Voice & Settings views: render cleanly without crashes, show multi-agent connect section & manual JSON/TOML/OpenCode tabs, language & theme toggles persist.

**Hard DOM Invariants (catching real past regressions automatically)**:
- **`L4.zero_console_errors`**: `0` `console.error`, `0` uncaught `pageerror`, `0` unexpected `5xx` API responses.
- **`L4.zero_horizontal_overflow`**: `document.documentElement.scrollWidth <= window.innerWidth + 1` on every view & viewport.
- **`L4.button_aspect_guard`**: Every visible text button / badge pill has `height <= 48px` and never wraps single-label buttons vertically (`height <= width * 1.15` for labels with `>= 2` characters — directly prevents the `确认删除` vertical-crush bug).
- **`L4.badge_alignment_guard`**: Multiple relation pills inside a `PendingCard` header share the same right-aligned group (`gap <= 16px` between adjacent pills on the same row — directly prevents split-badge drift).
- **`L4.zero_code_leak_guard`**: Visible rendered text in user-facing UI (excluding explicit "Manual Configuration" code blocks & Markdown editor source panes) MUST NOT contain raw Markdown headings (`^##\s`), raw MCP tool names (`kora_find`, `kora_dream`), or raw enum codes (`CONTRADICT`, `SUPERSEDE`).

### L5 — Agent Multimodal Apple HIG Visual Audit Rubric
When executing `skills/kora-qa/SKILL.md`, the reviewing Agent opens every screenshot emitted under `qa/artifacts/<run-id>/screenshots/` and scores **10 criteria (1–5 scale)**:
1. Visual calm & whitespace breathing room (Apple HIG)
2. Typography hierarchy, line height & zero awkward orphan wraps
3. Light & Dark mode surface contrast and legibility
4. Alignment & grid precision (headers, pills, cards, action bars)
5. Zero clipped, overlapping, or vertically crushed text
6. Zero raw code / Markdown syntax leakage in user-facing copy
7. Localization polish (natural Chinese & English copy, zero mixed-language leaks)
8. Iconography consistency & crisp sizing
9. Modal & overlay elevation, backdrop blur & clear focus hierarchy
10. Overall commercial product trustworthiness

**Pass Gate**: Average **`>= 4.3 / 5.0`**, every individual criterion **`>= 4 / 5`**, and **`0` P0 defects**.
