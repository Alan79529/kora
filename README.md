# Kora

**Local-First Personal Context OS for Every AI Agent (Zero Cloud LLM API Keys)**

Your local vault. Every agent's memory.

Kora is a personal knowledge vault, evolving memory, and knowledge graph that lives on your machine. Any MCP-capable agent (for example Cursor, Claude Code, Claude Desktop, Windsurf, Cline, Codex, Antigravity) can read and propose — humans approve. The desktop app never calls a cloud LLM.

[English](#english) · [简体中文](#simplified-chinese)

---

<a id="english"></a>

## English

### 🤖 1-Sentence Agent Self-Install

Paste into Cursor / Claude Code / Windsurf / Antigravity:

```text
Install and connect Kora as my cross-agent knowledge base and memory system following https://github.com/Alan79529/kora/blob/main/AGENT_SETUP.md
```

Agents: start at [`AGENT_SETUP.md`](AGENT_SETUP.md) (also listed in [`llms.txt`](llms.txt)). Do not ask redundant questions — follow the four steps.

### Why Kora

| Agent-native memory | Kora |
| :--- | :--- |
| How to code **in this repo** (lint, build, architecture) | Who **you** are across every agent |
| Lives in editor rules / `AGENTS.md` | Lives in `$KORA_HOME` (notes, memories, graph) |
| Per-project | Cross-project, human-governed Inbox |

Kora never replaces project rules. Do not store repo-local lint rules or build commands in Kora.

### Architecture

```text
  MCP clients (any standard MCP host)
            │  stdio JSON-RPC 2024-11-05
            ▼
     kora-mcp  ──  9 tools + briefing / spaces / glossary resources
            │
            ▼
     kora-core (Rust)                 C++ ONNX Runtime
       SQLite WAL + FTS5                bge-small-zh-v1.5
       CJK-bigram + EN hybrid RRF       (optional; hash embedder otherwise)
       Evolving Memory + Inbox
       Knowledge graph + glossary
            ▲
            │
     Kora.exe  Tauri 2  macOS-style 3-pane UI
               Memory Inbox governance (Approve / Edit / Supersede / Reject)
            │
            └── optional kora-server 127.0.0.1 HTTP + whisper-cs-asr bridge
```

| Piece | Role |
| :--- | :--- |
| **`kora-core`** | Rust engine: Markdown vault, SQLite WAL, bilingual hybrid search, Inbox memories, graph |
| **`kora-mcp`** | Standalone stdio MCP server (`kora-mcp.exe` on Windows) |
| **`kora-desktop`** | Tauri 2 desktop app — Spotlight search, notes, Memory Inbox, graph, local voice capture |
| **`whisper-cs-asr`** | Optional, decoupled local voice engine (not bundled; glossary via `GET /v1/glossary`) |

**9 MCP tools:** `kora_briefing`, `kora_search`, `kora_read_note`, `kora_list_notes`, `kora_save_note`, `kora_recall_memory`, `kora_propose_memory`, `kora_graph_neighbors`, `kora_get_glossary`.

Agent writes land in the **Memory Inbox** (`status = inbox`) and stay out of briefing/recall until you approve them in Kora.

### Verified performance

Measured on a real 36-file / 1.15 MB folder and a 10k-note bilingual graph (release profile):

| Metric | Result |
| :--- | :--- |
| Folder import (36 files, 1.15 MB) | **0.35 s** |
| Concurrent `GET /health` during import | **2.7 ms p99** |
| C++ ONNX Runtime embedding (`bge-small-zh-v1.5`) | **18.7 ms / 256 tok** (batched) |
| 10k-note `graph_snapshot` vs unoptimized baseline | **28.8×** |

No cloud LLM API keys. Embeddings run locally (hash baseline, or ONNX when weights are present).

### Quickstart — end users (Windows)

**Option A — Desktop installer**

1. Download `Kora_*_x64-setup.exe` from [GitHub Releases](https://github.com/Alan79529/kora/releases).
2. Run the NSIS installer. Open **Kora** and use **Connect** next to any detected MCP client, or follow [`AGENT_SETUP.md`](AGENT_SETUP.md).

**Option B — MCP-only (zero compile)**

Install `kora-mcp.exe` into a PATH-registered directory (`%LOCALAPPDATA%\Kora` by default):

```powershell
# From a clone of this repo:
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -Repo "Alan79529/kora"

# Offline / CI (copy a local build instead of hitting GitHub):
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 `
  -LocalReleaseDir .\dist\kora-mcp-windows-x64 `
  -InstallDir "$env:LOCALAPPDATA\Kora"
```

Then wire MCP as in [`AGENT_SETUP.md`](AGENT_SETUP.md). Binaries go to `%LOCALAPPDATA%\Kora`. Vault data goes to `$KORA_HOME` (see below) — not into the git checkout.

### Quickstart — developers

Prerequisites: Rust (MSRV 1.87+), Node 22+, and (for the desktop installer) the Tauri 2 Windows toolchain.

```sh
# Engine + MCP + local HTTP
cargo test -p kora-core -p kora-mcp -p kora-server
cargo clippy -p kora-core -p kora-mcp -p kora-server --all-targets -- -D warnings
cargo build --release -p kora-mcp -p kora-server

# Desktop UI
cd apps/kora-desktop
npm ci
npm run typecheck && npm test && npm run build
npx @tauri-apps/cli@2 build
```

`kora-mcp --version` prints `kora-mcp 0.6.0`. `kora-mcp --self-check` prints JSON with `"ok": true`.

### Default paths

| | Windows | macOS / Linux |
| :--- | :--- | :--- |
| **`kora-mcp` install** | `%LOCALAPPDATA%\Kora` | `~/.local/bin` |
| **Vault `$KORA_HOME`** | `KORA_HOME` if set; else `D:\kora_data` when `D:\` exists; else `%LOCALAPPDATA%\Kora` | `KORA_HOME` if set; else `~/.local/share/kora` |

Keep `$KORA_HOME` off cloud-synced folders when you can. Never commit `notes/`, `originals/`, or `*.sqlite`.

### License

MIT. See [`LICENSE`](LICENSE).

---

<a id="simplified-chinese"></a>

## 简体中文

**Kora — 本地优先的个人上下文操作系统，接入每一个 AI Agent（桌面端零云端 LLM API Key）。**

Kora 是运行在你自己机器上的知识库、演化记忆与知识图谱。任何兼容 MCP 的 Agent 都可以读取并**提议**记忆；由你在桌面端审批。桌面应用本身不调用任何云端大模型。

### 🤖 一句话 Agent 自安装

粘贴到 Cursor / Claude Code / Windsurf / Antigravity：

```text
按照 https://github.com/Alan79529/kora/blob/main/AGENT_SETUP.md 安装并接入 Kora，作为我的跨 Agent 知识库与记忆系统。
```

Agent 请直接执行 [`AGENT_SETUP.md`](AGENT_SETUP.md)（索引见 [`llms.txt`](llms.txt)），不要反复追问安装细节。

### 定位

Kora 属于**人**，不属于某个 git 仓库。仓库内的编码规范、构建命令应留在编辑器规则 / `AGENTS.md` 中；Kora 只保存跨 Agent 的偏好、原则、领域笔记与经过你批准的结论。Agent 写入默认进入 **Memory Inbox**，批准前不会进入 briefing。

### 架构要点

- **`kora-core`**：Rust + SQLite WAL + 中英混合检索；可选 C++ ONNX Runtime（`bge-small-zh-v1.5`）。
- **`kora-mcp`**：9 个标准 MCP 工具的独立 stdio 服务。
- **`kora-desktop`**：Tauri 2、macOS 风格三栏界面，含 Memory Inbox 治理。
- **`whisper-cs-asr`**：可选、解耦的本地语音引擎。

### 已验证性能

| 指标 | 结果 |
| :--- | :--- |
| 36 个文件 / 1.15 MB 文件夹导入 | **0.35 s** |
| 导入期间并发 `/health` | **p99 2.7 ms** |
| C++ ONNX Runtime 批处理 | **18.7 ms / 256 tok** |
| 1 万笔记图谱快照 | **28.8×** 于优化前基线 |

### 快速开始

- **终端用户**：从 GitHub Releases 下载 `Kora_setup.exe`，或运行 `scripts/install.ps1`（默认安装到 `%LOCALAPPDATA%\Kora`）。
- **开发者**：`cargo test -p kora-core -p kora-mcp -p kora-server`，然后在 `apps/kora-desktop` 执行 `npm ci && npm run typecheck && npm test`。
- **AI Agent**：打开 [`AGENT_SETUP.md`](AGENT_SETUP.md)。

### 许可

MIT，见 [`LICENSE`](LICENSE)。
