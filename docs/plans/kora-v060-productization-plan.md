# Kora v0.6.0 Engineering & Productization Plan (RFC)

- **Version Target**: `0.6.0`
- **Owner**: Architect + Cursor Worker (`cursor-grok-4.6-xhigh-fast`)
- **Governance**: Strictly follows `docs/rules.md` (Rules 1–14, including `#![forbid(unsafe_code)]`, lock granularity, neutral cross-agent copy, and mandatory Rule 14 real-dataset release gate).
- **Goal**: Graduate Kora from a developer-tested local build (`v0.5.2`) into a **consumer-ready, zero-friction, open-source-ready Personal Context OS** that any new user (or any AI Agent given the GitHub URL) can install, connect, and verify in under 2 minutes.

---

## 1. Problems to Solve (From Real Dogfooding)

| # | Observed Symptom | Root Cause | v0.6.0 Fix |
|---|---|---|---|
| 1 | Two unrelated memories (`general` vs `uav-mec-rl`) flagged as "Conflict" in Inbox | Conflict cosine threshold (`0.45`) was tuned for Hash vectors; `bge-small-zh-v1.5` assigns `0.50–0.65` to same-language profile statements across different domains | Calibrate threshold to `0.78` when `embedder.is_neural()` is true, and default conflict matching to the **same `space`** |
| 2 | External MCP proposals & recall updates didn't appear in Desktop until manual click/refresh | Desktop had no background sync on window focus or lightweight change detection | Refresh on `window` `focus` / `visibilitychange` + lightweight 4s `/health` signature poll (only triggers view reload when counts/revision change) |
| 3 | Ebbinghaus recall reinforcement (`access_count`) wasn't visible on Memory cards | `MemoryCard` showed strength bar (already near 1.0 when newly approved) without highlighting `access_count` | Show clear `"Recalled N× / 已召回 N 次"` badge on `MemoryCard` + manual Refresh button on Inbox & Memories headers |
| 4 | New `uav-mec-rl` entities didn't appear in Graph default `"All"` view | `"All"` view caps at top 60 entities by `mention_count`; 1-mention new space entities ranked below 60 | Keep `"All"` clean & fast, and show an informative space-switcher hint whenever graph is truncated (`nodes.length >= maxNodes`) across multiple spaces |
| 5 | Cursor MCP failed on Windows path with spaces & pointed to developer repo build | NSIS installer didn't bundle `kora-mcp.exe`; fallback pointed to `D:\VscodeProject\...\personal knowledge base\...` | Bundle `kora-mcp.exe` inside NSIS installer (`resources/kora-mcp.exe` + `onnxruntime.dll`), add safe User `PATH` registration, and ship **One-Click Connect Agent** UI |
| 6 | No Agent-First onboarding or GitHub Release pipeline | Missing `AGENT_SETUP.md`, `llms.txt`, `skills/kora/SKILL.md`, `install.ps1`, `--self-check`, and CI/Release workflows | Add complete open-source + Agent-First release kit and graduate Kora out of `.worktrees/kora-v2` into standalone `D:\VscodeProject\Python\Project\kora` |

---

## 2. Implementation Slices & Acceptance Gates

### Slice 1 — Rust Core, MCP CLI & Tauri Native Agent Connector
- **`crates/kora-core`**:
  - Calibrate `find_conflict_candidates` default threshold: `0.78` when `embedder.is_neural()`, `0.55` when hash; scope Inbox conflict lookup strictly to `item.memory.space` (same domain space) so cross-domain facts never false-positive.
  - Add unit test proving neural-mode conflict detection rejects cross-space or `0.60`-similarity unrelated text while catching `>= 0.80` true conflicts in the same space.
- **`crates/kora-mcp`**:
  - Bump crate/server version reported to `"0.6.0"`.
  - Add `--version` (prints `kora-mcp 0.6.0` and exits 0) and `--self-check` CLI flag (opens `$KORA_HOME`, verifies SQLite WAL + embedder + counts, prints compact JSON `{ ok: true, version, kora_home, embedder_model, note_count, active_memory_count, inbox_count }` to stdout and exits 0).
- **`crates/kora-server`**:
  - Bump `SERVER_VERSION` to `"0.6.0"`.
  - Add `last_updated_at` (or monotonically increasing `change_seq` / `MAX(updated_at)` across `documents` and `memories`) to `GET /health` so Desktop can detect external MCP writes (including `access_count` bumps and memory edits!) with zero false reloads!
- **`apps/kora-desktop/src-tauri`**:
  - Bump version to `"0.6.0"` (`Cargo.toml`, `tauri.conf.json`, `DESKTOP_VERSION`).
  - Update `tauri.conf.json` `bundle.resources` to include `resources/kora-mcp.exe` alongside `resources/onnxruntime.dll` and `resources/onnxruntime_providers_shared.dll`.
  - Update `detect_mcp_exe_path()` to prefer `<exe_dir>/kora-mcp.exe` → `<exe_dir>/resources/kora-mcp.exe` → `kora-mcp` (if on `PATH`) before dev fallback.
  - Add `src/agent_connect.rs` (`#![forbid(unsafe_code)]`) exposing Tauri commands:
    - `list_agent_clients()` -> detects Cursor (`~/.cursor/mcp.json`), Claude Desktop (`%APPDATA%\Claude\claude_desktop_config.json`), Claude Code (`~/.claude.json`), Windsurf (`~/.codeium/windsurf/mcp_config.json`), Antigravity (`~/.gemini/antigravity/mcp_config.json`), returning `{ id, name, config_path, status: "connected" | "available" | "not_found", has_space_warning: bool }`.
    - `connect_agent_client(client_id)` -> creates `.kora.bak` backup if file exists, non-destructively merges `mcpServers.kora` (`command`: `"kora-mcp"` if on PATH else installed path, `args: []`, `env: { KORA_HOME }`), preserves all other MCP entries, writes atomically.
    - `disconnect_agent_client(client_id)` -> cleanly removes only `mcpServers.kora`.
    - `register_kora_in_user_path()` -> safely appends `<kora_mcp_dir>` to Windows User `PATH` via PowerShell `[Environment]::SetEnvironmentVariable` (avoiding `setx` 1024-char truncation) so `kora-mcp` works globally with zero spaces!
  - Full Rust unit tests + `cargo clippy --all-targets -- -D warnings` (0 warnings).

### Slice 2 — Frontend Auto-Refresh, Recall Count Badges, Graph Hint & One-Click Agent Connect UI
- **`App.tsx`**:
  - Lightweight 4s background `/health` check (only when `document.visibilityState === "visible"`) + immediate refresh on `window` `focus`; bumps `revision` whenever `note_count`, `inbox_count`, `active_memory_count`, `entity_count`, or `state_fingerprint` changes — external MCP writes appear live with zero flicker!
- **`InboxView.tsx` & `MemoriesView.tsx`**:
  - Add clean Refresh button in header; prominently display `"已召回 N 次 / Recalled N×"` pill on every `MemoryCard` (including strength percentage tooltip).
- **`GraphView.tsx`**:
  - When `space === null` (All) and `spaces.length > 1` and `snapshot.nodes.length >= maxNodes`, display a subtle informative pill inviting the user to filter by a specific Space tab for a complete single-domain graph.
- **`SettingsView.tsx` & `OnboardingModal.tsx`**:
  - Add **One-Click Connect Detected Agents** list (Cursor / Claude Desktop / Claude Code / Windsurf / Antigravity) with status pill (`已接入` / `未接入`) and 1-click **一键接入 / Connect** & **断开 / Disconnect** buttons + **注册全局 `kora-mcp` 命令 (PATH)** button!
  - Keep manual `mcp.json` snippet collapsible/copyable for any other MCP client.
- All `zh-CN` & `en` i18n keys updated + Vitest unit/UX tests + `tsc --noEmit` + `vite build` 100% green.

### Slice 3 — Agent-First Onboarding & Open-Source Release Kit
- `README.md` (bilingual, featuring the 1-sentence Agent-Install prompt + architecture + Quickstart).
- `AGENT_SETUP.md` & `llms.txt` (deterministic 4-step SOP for AI Agents given the GitHub URL).
- `skills/kora/SKILL.md` (universal cross-agent behavior skill for Kora).
- `scripts/install.ps1` (Windows zero-compile installer to `%LOCALAPPDATA%\Kora` + safe User `PATH` setup).
- `.github/workflows/ci.yml` (Rust + Frontend CI gate) & `.github/workflows/release.yml` (automated tag-triggered GitHub Release builds for Windows NSIS + standalone `kora-mcp.exe`).

### Slice 4 — Rule 14 Mandatory Real-Dataset Gate & Graduation to Standalone Repo
- Rebuild release `kora-mcp.exe`, stage into `apps/kora-desktop/src-tauri/resources/kora-mcp.exe`, build **`Kora_0.6.0_x64-setup.exe`**.
- Execute **Rule 14 Gate**:
  1. `kora-mcp.exe --version` & `kora-mcp.exe --self-check` exit 0 with valid JSON;
  2. Real `1.15 MB` (36 files) folder import `< 3.0 s` + concurrent `/health` p99 `< 100 ms` + background C++ ONNX completion;
  3. Verify `Kora_0.6.0_x64-setup.exe` bundles `kora-mcp.exe` + `onnxruntime.dll`.
- Graduate `feat/kora-v2` cleanly into standalone **`D:\VscodeProject\Python\Project\kora`** (`main` branch, tag `v0.6.0`, zero `.worktrees` nesting, zero untracked/runtime files), ready to push straight to GitHub!
