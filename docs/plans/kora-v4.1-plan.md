# Kora v4.1 RFC — Multi-Agent Ecosystem Adaptation & Continuous `Kora-QA` Evaluation System

- **Status**: Active (`feat/kora-v4.1-ecosystem-qa`)
- **Base**: `v4.0.0` (`main` @ `aadc51c`)
- **Owners**: Lead Architect / Designer + Cursor CLI (`grok-4.7-xhigh-fast`) engineering slices

---

## 1. Motivation & Goals

Kora v4.0.0 established the core architecture (local 0.6B `Kora-Gate` System-1 controller, passive L0 capture, offline Dreaming, and Apple HIG desktop vault). Two gaps block Kora from feeling truly effortless as an everyday cross-agent product:

1. **Cross-Agent Friction Across Overseas & Domestic Hosts**:
   - Currently `agent_connect.rs` only supports 5 JSON-based MCP clients (`Cursor`, `Claude Desktop`, `Claude Code`, `Windsurf`, `Antigravity`).
   - Users actively working across **Codex (`config.toml` TOML)**, **WorkBuddy (Tencent `~/.workbuddy/mcp.json` with `"type": "stdio"`)**, **OpenCode (`~/.config/opencode/opencode.json` local array schema)**, **Qoder**, and **Trae** cannot one-click connect, cannot auto-sync drifted `SKILL.md` files, and their Codex / Claude Code / WorkBuddy sessions are missing from L0 passive Dreaming capture.
2. **No Continuous, Agent-Executable Full-Stack QA Gate**:
   - Unit tests (`cargo test` / `vitest`) passed even when real-machine UI regressions occurred (e.g., raw `##` Markdown in AI Briefing preview, vertically squished `确认删除` button, misaligned multi-relation pills).
   - Kora needs a **continuously extensible 5-Tier QA Standard (`Kora-QA`)** covering backend performance, local SLM (`Kora-Gate` + Rust `ort` parity) & WhisperFlow shared voice link, cross-agent MCP compatibility, Playwright 4-quadrant E2E + DOM geometry/copy invariants, and multimodal Agent Apple HIG visual audits.

---

## 2. Pillar A — Multi-Agent Ecosystem Adaptation

### 2.1 Supported Clients Matrix (`agent_connect.rs`)

| Client ID | Display Name | Config Path (Windows / POSIX) | Format | Skill Sync Path(s) | L0 Transcript Ingest |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `cursor` | Cursor | `~/.cursor/mcp.json` | Standard JSON (`mcpServers`) | `~/.cursor/skills/kora/SKILL.md` | `~/.cursor/projects` (existing) |
| `claude_code` | Claude Code | `~/.claude.json` | Standard JSON (`mcpServers`) | `~/.claude/skills/kora/SKILL.md` | `~/.claude/projects/**/*.jsonl` (**NEW**) |
| `codex` | Codex | `~/.codex/config.toml` | TOML (`[mcp_servers.kora]` via `toml_edit`) | `~/.codex/skills/kora/SKILL.md` + `~/.agents/skills/kora/SKILL.md` | `~/.codex/sessions/**/*.jsonl` (**NEW**) |
| `workbuddy` | WorkBuddy | `~/.workbuddy/mcp.json` | Standard JSON (`mcpServers` + `"type": "stdio"`) | `~/.workbuddy/skills/kora/SKILL.md` | `~/.workbuddy/projects/**/*.jsonl` (**NEW**) |
| `opencode` | OpenCode | `~/.config/opencode/opencode.json` | OpenCode JSON (`mcp` local `command: [...]`, `environment`) | `~/.config/opencode/skills/kora/SKILL.md` | — |
| `antigravity` | Antigravity | `~/.gemini/antigravity/mcp_config.json` | Standard JSON (`mcpServers`) | `~/.gemini/config/skills/kora/SKILL.md` | `~/.gemini/antigravity/brain` (existing) |
| `claude_desktop` | Claude Desktop | `%APPDATA%\Claude\claude_desktop_config.json` | Standard JSON (`mcpServers`) | — | — |
| `windsurf` | Windsurf | `~/.codeium/windsurf/mcp_config.json` | Standard JSON (`mcpServers`) | — | — |
| `qoder` | Qoder | `~/.qoder/settings.json` | Standard JSON (`mcpServers`) | `~/.qoder/skills/kora/SKILL.md` | — |
| `trae` | Trae | `~/.trae/mcp.json` | Standard JSON (`mcpServers`) | `~/.trae/skills/kora/SKILL.md` | — |

**Non-Negotiable Safety Rules for Config Editing**:
- Always create `<config>.kora.bak` before mutating an existing file.
- Use `toml_edit` for Codex `config.toml` so all user comments, `[features]`, `[plugins.*]`, and `[projects.*]` tables survive byte-cleanly.
- Never overwrite invalid JSON/TOML or delete sibling MCP servers.
- Surface `skill_status` (`synced` | `outdated` | `missing` | `unsupported`) so users can refresh all connected agents' `SKILL.md` in one click after every Kora upgrade.

### 2.2 Strict Cross-Agent MCP Protocol & Schema Hardening (`crates/kora-mcp`)

- **Protocol Version Negotiation**: Support `2024-11-05`, `2025-03-26`, and `2025-06-18` (echo matching client version; default to `2024-11-05`).
- **Strict JSON Schema Compliance**: Ensure all 6 tools (`kora_context`, `kora_find`, `kora_read`, `kora_write`, `kora_remember`, `kora_dream`) declare explicit `"type": "object"`, `"additionalProperties": false`, typed `"items"` for every array, explicit `"required"` lists, and zero unsupported `oneOf`/`anyOf` unions so OpenAI Codex, Anthropic Claude, Gemini, DeepSeek, and Hunyuan tool validators all accept them cleanly.

### 2.3 Expanded L0 Read-Only Collectors (`crates/kora-core/src/ingest.rs`)

Add three incremental, read-only, secret-redacting collectors:
1. **Codex (`source = "codex"`)**: Scans `~/.codex/sessions/**/*.jsonl`; ingests `event_msg` (`user_message` / `agent_message`) with fallback to `response_item` (`message`, roles `user` / `assistant`), skipping `reasoning`, `token_count`, `turn_context`, and `developer` prompts.
2. **Claude Code (`source = "claude_code"`)**: Scans `~/.claude/projects/**/*.jsonl`; ingests `type == "user"` and `type == "assistant"` text blocks (ignoring tool-use / tool-result / `api-request*` / `cost-state` rows).
3. **WorkBuddy (`source = "workbuddy"`)**: Scans `~/.workbuddy/projects/**/*.jsonl` (never descending into `connectors-marketplace-sources` or `tool-results`); ingests `type == "message"` rows for roles `user` and `assistant`, skipping `reasoning`, `function_call`, `function_call_result`, and `file-history-snapshot`.

---

## 3. Pillar B — Continuous Extensible `Kora-QA` 5-Tier System

Detailed specification lives in [`docs/benchmarks/kora-qa-standard.md`](../benchmarks/kora-qa-standard.md).

### Architectural Design for Continuous Iteration
To guarantee `Kora-QA` evolves cleanly with every future feature (v4.1 → v4.2 → v5.0):
- **Declarative Suite Registry (`qa/registry.json`)**: Lists every check ID, tier (`L1`–`L5`), owner subsystem, required environment capability (`core`, `onnx_gate`, `voice_live`, `playwright`), and numeric threshold. Adding a new feature means registering a new check entry + suite test without modifying the orchestrator.
- **Unified Machine-Readable Ledger (`qa-report.json`)**: Every run emits a versioned JSON ledger (`schema_version: "1.0"`) capturing git SHA, pass/fail/skip per check, exact latency/accuracy metrics, DOM invariant diagnostics, and screenshot paths.
- **Regression Diff Engine**: `qa/run_qa.py --compare <prev-report.json>` flags any latency spike (`> +25%`), accuracy drop (`> -1.0 pt`), or newly failing invariant.
- **Agent-Driven Full Automation (`skills/kora-qa/SKILL.md`)**: Any vision-capable AI agent can execute the complete L1–L4 code suites, inspect every L4 screenshot against the 10-point Apple HIG visual rubric (L5), and publish a structured release gate report under `docs/benchmarks/qa-runs/`.

---

## 4. Implementation Slices & Verification Gates

1. **Slice 1 (Cursor CLI)**: `crates/kora-core/src/ingest.rs` (Codex + Claude Code + WorkBuddy L0 collectors) + `crates/kora-mcp/src/handlers.rs` (protocol version negotiation + strict schemas) + tests.
2. **Slice 2 (Cursor CLI)**: `apps/kora-desktop/src-tauri/src/agent_connect.rs` & `lib.rs` (10-client matrix including Codex TOML, WorkBuddy, OpenCode, Qoder, Trae + Skill drift status + `sync_all_connected_skills` command) + unit tests.
3. **Slice 3 (Lead Designer)**: Apple HIG Settings UI updates (`SettingsView.tsx`, `i18n/index.tsx`, `api/types.ts`, `api/desktop.ts`) + `AGENT_SETUP.md` / `skills/kora/SKILL.md` updates.
4. **Slice 4 (Cursor CLI)**: Extensible `qa/` suite (`registry.json`, `run_qa.py`, `L1` core/perf/L0/Dreaming, `L2` `Kora-Gate` + Rust `ort` parity + WhisperFlow `:18000` shared voice checks, `L3` cross-agent MCP schema/config/CLI matrix, `L4` Playwright 4-quadrant E2E + DOM geometry/copy invariants).
5. **Slice 5 (Lead Architect)**: Author `skills/kora-qa/SKILL.md` and run the first complete **L1–L5** live audit on this workstation, archiving the baseline report under `docs/benchmarks/qa-runs/`.
