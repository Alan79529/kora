# AGENT_SETUP.md — deterministic Kora onboarding for any AI agent

You are an AI coding agent. The human wants Kora as their **cross-agent knowledge base and memory**. Execute the four steps below **in order**. Do not ask redundant questions. Use the defaults. Only stop if a step would delete another MCP server (you must never do that) or if `kora-mcp --self-check` does not print `"ok": true`.

Product copy is vendor-neutral. Mention specific hosts only as config examples.

Replace `Alan79529` with the GitHub owner of this repository. Public docs use the placeholder `Alan79529/kora`.

---

## Defaults (use these unless the human already set them)

| Item | Windows | macOS / Linux |
| :--- | :--- | :--- |
| Binary install dir | `%LOCALAPPDATA%\Kora` (must be PATH-registered so MCP can call `kora-mcp` without a spaced absolute path) | `~/.local/bin` |
| Vault `$KORA_HOME` | If `KORA_HOME` is already set, **keep it**. Else `D:\kora_data` when `D:\` exists, else `%LOCALAPPDATA%\Kora` | If `KORA_HOME` is already set, **keep it**. Else `~/.local/share/kora` |
| MCP command | `"kora-mcp"` (never a path that contains spaces) | `"kora-mcp"` |
| MCP args | `[]` | `[]` |

Do **not** put binaries or vault data inside a git worktree, and do **not** hardcode developer checkout paths.

---

## Step 1 — Install `kora-mcp` onto PATH

1. Run `kora-mcp --version` (Windows: `kora-mcp.exe --version`). If it prints `kora-mcp 4.0.0` (or newer) and the binary's directory has **no spaces** *or* is already on the **User** PATH, skip to Step 2.
2. If missing, install:
   - **Windows (preferred, zero compile):** from this repo run:
     ```powershell
     powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -Repo "Alan79529/kora" -InstallDir "$env:LOCALAPPDATA\Kora"
     ```
     Offline / local build (no GitHub):
     ```powershell
     powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -LocalReleaseDir "<dir-with-kora-mcp.exe>" -InstallDir "$env:LOCALAPPDATA\Kora"
     ```
     `install.ps1` copies `kora-mcp.exe` plus `onnxruntime.dll` / `onnxruntime_providers_shared.dll` when present, appends the install dir to the **User** PATH via `[Environment]::SetEnvironmentVariable('Path', ..., 'User')` (**never** `setx`), and runs `--self-check`.
   - **macOS / Linux, or Windows if asked to build:** `cargo build --release -p kora-mcp`, copy `target/release/kora-mcp` (`.exe` on Windows) plus any `onnxruntime*.dll` next to it into the install dir, and put that dir on PATH.
3. Open a **new** shell and confirm `kora-mcp --version` works. If this session still cannot resolve `kora-mcp`, call it by absolute path **only for verification**; MCP config in Step 2 must still use `"command": "kora-mcp"` after PATH registration.

---

## Step 2 — Non-destructive MCP merge

Detect the **current** host and its config file. If the current host is unclear, merge into **every config file that already exists** from the table. Do not invent configs for products that are not installed.

| Host (examples) | Config file | Format |
| :--- | :--- | :--- |
| Cursor | `~/.cursor/mcp.json` (Windows: `%USERPROFILE%\.cursor\mcp.json`) | Standard JSON (`mcpServers`) |
| Claude Code | `~/.claude.json` (Windows: `%USERPROFILE%\.claude.json`) | Standard JSON (`mcpServers`) |
| Claude Desktop | macOS: `~/Library/Application Support/Claude/claude_desktop_config.json` · Windows: `%APPDATA%\Claude\claude_desktop_config.json` | Standard JSON (`mcpServers`) |
| Codex | `~/.codex/config.toml` (Windows: `%USERPROFILE%\.codex\config.toml`) | TOML (`[mcp_servers.kora]`) |
| WorkBuddy | `~/.workbuddy/mcp.json` (Windows: `%USERPROFILE%\.workbuddy\mcp.json`) | Standard JSON (`mcpServers` + `"type": "stdio"`) |
| OpenCode | `~/.config/opencode/opencode.json` (Windows: `%USERPROFILE%\.config\opencode\opencode.json`) | OpenCode JSON (`mcp.kora` local array) |
| Antigravity | `~/.gemini/antigravity/mcp_config.json` | Standard JSON (`mcpServers`) |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` | Standard JSON (`mcpServers`) |
| Qoder | `~/.qoder/settings.json` | Standard JSON (`mcpServers`) |
| Trae | `~/.trae/mcp.json` | Standard JSON (`mcpServers`) |

**Merge rules (mandatory):**

1. If the file exists, copy it to `<filename>.kora.bak` (example: `mcp.json.kora.bak`) **before** writing.
2. Parse JSON. If the root is not an object, or `mcpServers` exists and is not an object, **stop** — do not overwrite.
3. Ensure `mcpServers` is an object. Set **only** the `kora` key. **Do not delete or rewrite any other key.**
4. Write pretty JSON with a trailing newline.

Entry to write (Standard JSON — Cursor, Claude, Antigravity, Windsurf, Qoder, Trae; add `"type": "stdio"` for WorkBuddy):

```json
{
  "mcpServers": {
    "kora": {
      "command": "kora-mcp",
      "args": [],
      "env": {
        "KORA_HOME": "<default_vault>"
      }
    }
  }
}
```

Entry to write for **Codex** (`~/.codex/config.toml` — preserve comments & sibling tables):

```toml
[mcp_servers.kora]
command = "kora-mcp"
args = []

[mcp_servers.kora.env]
KORA_HOME = "<default_vault>"
```

Entry to write for **OpenCode** (`~/.config/opencode/opencode.json` — write under `mcp.servers.kora` if `mcp.servers` already exists, else `mcp.kora`):

```json
{
  "mcp": {
    "kora": {
      "type": "local",
      "command": ["kora-mcp"],
      "environment": {
        "KORA_HOME": "<default_vault>"
      }
    }
  }
}
```

Replace `<default_vault>` with the resolved `$KORA_HOME` from the defaults table (absolute path, no trailing slash required).

Reference merger (Python). Run it for each detected config path:

```python
import json, shutil
from pathlib import Path

def merge_kora(config_path: Path, kora_home: str, command: str = "kora-mcp") -> None:
    config_path.parent.mkdir(parents=True, exist_ok=True)
    data = {}
    if config_path.is_file():
        bak = Path(str(config_path) + ".kora.bak")
        shutil.copy2(config_path, bak)
        data = json.loads(config_path.read_text(encoding="utf-8"))
        if not isinstance(data, dict):
            raise SystemExit(f"{config_path} is not a JSON object; refusing to overwrite")
    servers = data.setdefault("mcpServers", {})
    if not isinstance(servers, dict):
        raise SystemExit("mcpServers is not an object; refusing to overwrite")
    servers["kora"] = {
        "command": command,
        "args": [],
        "env": {"KORA_HOME": kora_home},
    }
    config_path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
```

Equivalent PowerShell:

```powershell
function Merge-KoraMcp {
    param([string]$ConfigPath, [string]$KoraHome, [string]$Command = 'kora-mcp')
    $dir = Split-Path -Parent $ConfigPath
    if ($dir) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
    $data = [ordered]@{}
    if (Test-Path -LiteralPath $ConfigPath) {
        Copy-Item -LiteralPath $ConfigPath -Destination ($ConfigPath + '.kora.bak') -Force
        $data = Get-Content -LiteralPath $ConfigPath -Raw -Encoding UTF8 | ConvertFrom-Json
    }
    if ($null -eq $data.mcpServers) {
        $data | Add-Member -NotePropertyName mcpServers -NotePropertyValue ([pscustomobject]@{}) -Force
    }
    $kora = [pscustomobject]@{
        command = $Command
        args    = @()
        env     = [pscustomobject]@{ KORA_HOME = $KoraHome }
    }
    $data.mcpServers | Add-Member -NotePropertyName kora -NotePropertyValue $kora -Force
    ($data | ConvertTo-Json -Depth 8) + "`n" | Set-Content -LiteralPath $ConfigPath -Encoding UTF8
}
```

If the human already connected Kora from the desktop **Connect** button, leave that entry unless `command` points at a spaced developer path — then replace **only** `mcpServers.kora` with the PATH-safe block above.

---

## Step 3 — Verify

```text
kora-mcp --self-check
```

Success = exit code 0 and stdout JSON containing `"ok": true`. Expected keys:

```json
{
  "ok": true,
  "version": "4.0.0",
  "kora_home": "<default_vault>",
  "embedder_model": "<hash-or-onnx-model-id>",
  "note_count": 0,
  "active_memory_count": 0,
  "inbox_count": 0
}
```

Counts may be nonzero on an existing vault. If `"ok"` is missing or the process exits nonzero, stop and report the stderr. Do not loop on MCP config.

---

## Step 4 — Skill + MCP reload

1. If this host supports Agent Skills, copy [`skills/kora/SKILL.md`](skills/kora/SKILL.md) to the host skill directory (create `kora/` if needed):

   | Host | Skill file |
   | :--- | :--- |
   | Cursor | `~/.cursor/skills/kora/SKILL.md` (or project `.cursor/skills/kora/SKILL.md`) |
   | Claude Code | `~/.claude/skills/kora/SKILL.md` |
   | Codex | `~/.codex/skills/kora/SKILL.md` and `~/.agents/skills/kora/SKILL.md` |
   | WorkBuddy | `~/.workbuddy/skills/kora/SKILL.md` |
   | OpenCode | `~/.config/opencode/skills/kora/SKILL.md` |
   | Antigravity | `~/.gemini/config/skills/kora/SKILL.md` |
   | Qoder | `~/.qoder/skills/kora/SKILL.md` |
   | Trae | `~/.trae/skills/kora/SKILL.md` |
   | Other | skip if no skill directory exists |

2. Tell the human (one short sentence): **toggle/reload the Kora MCP server once** (or restart the agent window) so it picks up PATH + `mcp.json`.

3. After reload, call `kora_context` to confirm the connection. Empty context on a new vault is success.

---

## Operating contract (after install)

Follow [`skills/kora/SKILL.md`](skills/kora/SKILL.md):

1. Session / cross-project start → `kora_context`
2. Domain lookup → `kora_find` + `kora_read`
3. Durable preferences / conclusions → `kora_remember` (Inbox only; never repo-local lint/build rules)
4. Structured notes → `kora_write` with `[[wikilinks]]` and `#tags`

---

## Done when

- [ ] `kora-mcp --version` works from a new shell
- [ ] `kora-mcp --self-check` prints `"ok": true`
- [ ] Current host `mcpServers.kora` is merged; sibling servers untouched; `.kora.bak` exists if a file was overwritten
- [ ] Skill installed when the host supports it
- [ ] Human has been asked to reload MCP **once**
