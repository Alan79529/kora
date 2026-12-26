<div align="center">

# Kora

**Your local vault. Every AI agent's memory.**

*Local-First Personal Context OS — Apple-inspired desktop knowledge base, human-approved evolving memory, and a 5-tool MCP hub. Zero cloud LLM API keys.*

[![Version](https://img.shields.io/badge/release-v3.0.0-007aff?style=flat-square)](https://github.com/Alan79529/kora/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-34c759?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.87%2B-1d1d1f?style=flat-square)](Cargo.toml)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-0a84ff?style=flat-square)](apps/kora-desktop)
[![MCP](https://img.shields.io/badge/MCP-2024--11--05%20%C2%B7%205%20tools-5856d6?style=flat-square)](crates/kora-mcp)

[English](#english) · [简体中文](#简体中文) · [Agent Self-Install](AGENT_SETUP.md) · [v3 Architecture](docs/plans/kora-v3-architecture-and-design.md)

</div>

---

<a id="english"></a>

## English

### Why Kora Exists

Modern AI assistants each trap your preferences, domain notes, and hard-won lessons inside their own vendor silo. **Kora belongs to the person, not to a single editor or git repository.**

- **Keep repo-local rules** (linters, build commands, repo conventions) in `AGENTS.md` or editor project rules.
- **Keep who YOU are** — papers, research notes, clipped documentation, cross-project engineering habits, and evolving conclusions — in **Kora**, stored locally on your disk and shared across Cursor, Claude Desktop, Claude Code, Windsurf, Antigravity, or any standard MCP client.
- **Zero cloud LLM API keys**: your connected AI agents act as the reasoning brain; Kora handles local storage, CJK + English hybrid retrieval (FTS5 + C++ ONNX Runtime), conflict detection, and human approval.

---

### Start in 3 Steps (Zero Compile)

Everything you need is **already bundled inside the desktop installer** (`kora-desktop.exe` with embedded local server, `kora-mcp.exe`, and C++ ONNX Runtime DLLs):

1. **Install**: Download and run `Kora_3.0.0_x64-setup.exe` from [GitHub Releases](https://github.com/Alan79529/kora/releases).
2. **Import**: Open **Kora** → drag in Markdown/PDF folders, clip web pages, or take notes.
3. **One-Click Connect**: Open **Guide** or **Settings → AI Assistants** and click **Connect** next to any detected assistant. Kora non-destructively writes its MCP config **and** installs the latest `SKILL.md` automatically. Reload your assistant once—done.

> **Prefer Agent Self-Install?** Paste this into any MCP-capable coding agent:
> ```text
> Install and connect Kora as my cross-agent knowledge base and memory system following https://github.com/Alan79529/kora/blob/main/AGENT_SETUP.md
> ```

---

### What's New in Kora v3.0.0

| Area | Highlights |
| :--- | :--- |
| **Apple-Inspired Desktop UI** | Seamless frameless window chrome, calm light/dark Sequoia surfaces, streamlined 4+2 navigation (`Notes · Memory · Graph · Voice` + `Guide · Settings`), zero developer jargon, and an evergreen re-openable Guide. |
| **Unified Memory Governance** | Pending agent proposals appear inline at the top of **Memory** with real source note titles and Before → After conflict comparisons, vanish when clear, and **never leak** into active agent context until you approve. |
| **5 Precision MCP v3 Tools** | Replaced 9 fragmented v2 tools with 5 intuitive, high-leverage actions (`kora_context`, `kora_find`, `kora_read`, `kora_write`, `kora_remember`) plus auto-synced `SKILL.md`. |
| **Smarter Offline Vault** | Hierarchical Markdown heading breadcrumbs (`H1 > H2 > H3`), single-embed unified search across notes + memories, backlinks, non-destructive `[[wikilink]]` suggestions, and one-click Extract-to-Memory. |
| **Shared Local Voice (v6)** | Coexists seamlessly with [WhisperFlow](https://github.com/Alan79529/whisper-flow) & [`whisper-cs-asr`](https://github.com/Alan79529/whisper-cs-asr) on port `:18000` with **zero duplicate GPU VRAM**, in-place `v5 Fast ↔ v6 Pro` switching, CAM++ speaker gating, and context-aware `prompt + hotwords` injection. |

---

### Architecture

```mermaid
flowchart LR
    subgraph AGENTS["Any MCP Client (Cursor · Claude · Windsurf · Antigravity)"]
        A["AI Assistant + Kora SKILL.md"]
    end

    subgraph KORA["Kora v3 (100% Local, Zero Cloud LLM Keys)"]
        MCP["kora-mcp.exe (stdio)\n5 tools · 3 resources · 2 prompts"]
        CORE["kora-core (Rust · SQLite WAL v3)\nL1 Vault · L2 Evolving Memory · L3 Graph & Glossary\nFTS5 CJK/EN + C++ ONNX Runtime (bge-small-zh)"]
        APP["Kora Desktop (Tauri 2 + React 19)\nEmbedded HTTP :7788 · Apple HIG UI"]
    end

    subgraph VOICE["Optional Local Voice Ecosystem (127.0.0.1:18000)"]
        ASR["whisper-cs-asr v6\nv6 Pro / v5 Fast · CAM++ · Step A"]
        WF["WhisperFlow\nSystem-wide dictation"]
    end

    A <-->|"MCP JSON-RPC"| MCP
    MCP <--> CORE
    APP <--> CORE
    APP <-->|"Shared single GPU instance"| ASR
    WF <-->|"Shared single GPU instance"| ASR
    WF -.->|"GET /v1/glossary"| APP
```

### The 5 MCP v3 Tools

| Tool | Purpose |
| :--- | :--- |
| **`kora_context`** | One-shot session boot: loads your pinned profile, topic-relevant active memories, space catalog, and pending review count (never leaks unapproved inbox text). |
| **`kora_find`** | Single-embed bilingual (CJK + English) hybrid search or browse across notes, active memories, and optional 1-hop graph neighbors. |
| **`kora_read`** | Read full Markdown body, metadata, wikilinks, and backlinks for a single note, up to 5 notes in batch, or by title. |
| **`kora_write`** | Create, replace, or append to a Markdown note with immediate FTS5 & graph indexing. |
| **`kora_remember`** | Propose a durable preference, principle, or conclusion into the review queue; backend automatically calibrates importance and detects semantic conflicts. |

---

### Verified Real-Dataset Performance (v3.0.0 Release Binary)

Benchmarked on real compiled release binaries with `bge-small-zh-v1.5-onnx` (C++ ONNX Runtime) importing a **1.01 MB bilingual dataset (40 files / 1,000 chunks)**:

| Metric | Result |
| :--- | :--- |
| Bulk folder import (40 files, 1.01 MB, FTS5 + graph) | **0.65 s** |
| Concurrent `GET /health` during import & live ONNX indexing | **20.5 ms p50 · 58.7 ms p99 · 0 errors** |
| C++ ONNX Runtime batch embedding (256 tokens) | **18.7 ms** |
| Desktop cold window launch | **< 200 ms** |

---

### Build from Source (Developers)

Prerequisites: **Rust 1.87+**, **Node.js 22+**, and the **Tauri 2** desktop toolchain.

```powershell
# 1. Test & lint core crates
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# 2. Build release CLI binaries
cargo build --release -p kora-mcp -p kora-server

# 3. Verify & build desktop app
cd apps/kora-desktop
npm ci && npm run typecheck && npm test && npm run build
npx @tauri-apps/cli@2 build
```

Verify the MCP binary:

```powershell
kora-mcp --version      # kora-mcp 3.0.0
kora-mcp --self-check   # { "ok": true, "version": "3.0.0", ... }
```

---

<a id="简体中文"></a>

## 简体中文

### Kora 是什么？

每个 AI 助手都在建自己的封闭记忆墙，换一个工具就得重新教它你是谁、你习惯怎么写代码、你读过哪些论文。**Kora 属于你个人，而不是某一个编辑器或代码仓库。**

- **仓库级规则**（Lint、构建命令、单项目规范）留在项目的 `AGENTS.md` 或编辑器规则中；
- **个人级上下文**——你平时读的论文与技术文档、网页剪藏、口述灵感，以及与 AI 协作沉淀下来的长期偏好、原则与跨项目经验——统一保存在本机 **Kora** 中，任何兼容 MCP 的 AI 助手接入即可读取与提议记忆，由你在桌面端一键审核。
- **零云端 LLM API Key**：所有检索、语义向量（C++ ONNX Runtime）与图谱都在本地离线运行，外部 AI 助手充当可随时替换的推理大脑。

---

### 新用户 3 步零门槛上手（无需编译）

Windows 安装包（`Kora_3.0.0_x64-setup.exe`）**已经完整内嵌**了桌面主程序（含内置本地服务端）、`kora-mcp.exe` 和 `onnxruntime.dll`，新用户不需要单独部署任何服务：

1. **下载安装**：从 [GitHub Releases](https://github.com/Alan79529/kora/releases) 下载并运行 `Kora_3.0.0_x64-setup.exe`。
2. **导入资料**：打开 **Kora**，拖入 Markdown / Obsidian 文件夹或 PDF，也可以剪藏网页或随手记录。
3. **一键连接 AI 助手**：打开左下角 **使用引导** 或 **设置 → AI 助手连接**，点击你使用的助手旁的 **连接**。Kora 会非破坏性地写入 MCP 配置，并自动同步最新版 `SKILL.md` 技能文件；重载一次助手即可开始使用。

> **也可以一句话让 AI 助手自己装**：把下面这句粘贴给 Cursor / Claude Code / Windsurf / Antigravity：
> ```text
> 按照 https://github.com/Alan79529/kora/blob/main/AGENT_SETUP.md 安装并接入 Kora，作为我的跨 Agent 知识库与记忆系统。
> ```

---

### v3.0.0 核心升级亮点

- **Apple 风格静谧桌面端**：无边框沉浸式标题栏、清爽浅色/石墨深色外观、4+2 极简导航（`笔记 · 记忆 · 图谱 · 语音` + `使用引导 · 设置`），彻底清除界面上的代码变量与多余干扰，所有引导说明收纳进可随时重开的「使用引导」。
- **统一记忆治理**：AI 助手提出的记忆建议会浮现在「记忆」顶部等待你确认，展示来源笔记真实标题与新旧冲突对比；清空后自动隐身，未经你批准绝不会进入活跃上下文。
- **极简 5 工具 MCP v3**：将旧版 9 个繁琐工具重构为 `kora_context`、`kora_find`、`kora_read`、`kora_write`、`kora_remember` 5 个直觉工具，把冲突检测、多路融合与图谱扩展全部藏在后端。
- **离线知识增强**：Markdown 标题层级感知分块、单次嵌入统一检索笔记与记忆、双向引用（Backlinks）、离线非破坏性 `[[双链]]` 建议，以及笔记内一键「摘录为记忆」。
- **与 WhisperFlow / `whisper-cs-asr` v6 零显存翻倍协同**：默认对齐本机 `127.0.0.1:18000` 自动共享单 GPU 实例，支持 `v5 极速 ↔ v6 高精度` 原位热切、CAM++ 声纹过滤、上下文热词双通道注入，以及语音改错自动回流优化。

---

### 默认存储路径

| 项目 | Windows | macOS / Linux |
| :--- | :--- | :--- |
| **知识库目录 `$KORA_HOME`** | 优先读取环境变量 `KORA_HOME`；否则有 `D:\` 时默认 `D:\kora_data`；否则 `%LOCALAPPDATA%\Kora` | `KORA_HOME` 或 `~/.local/share/kora` |
| **MCP 服务端** | 内嵌于桌面端安装目录 `resources\kora-mcp.exe`（或通过 `scripts/install.ps1` 安装到 `%LOCALAPPDATA%\Kora`） | `~/.local/bin/kora-mcp` |

---

### 许可协议

MIT License · 详见 [LICENSE](LICENSE)。
