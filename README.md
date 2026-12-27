<div align="center">

<img src="docs/assets/kora-hero.jpg" alt="Kora — Your local vault. Every AI agent's memory." width="100%" />

# Kora

**Your local vault. Every AI agent's memory.**

*A Local-First Personal Context OS — Apple-inspired desktop knowledge vault, local 0.6B `Kora-Gate` System-1 memory controller, passive L0 session capture, and a 6-tool MCP hub with offline Dreaming. 100% local, zero cloud LLM API keys.*

[![Release](https://img.shields.io/github/v/release/Alan79529/kora?style=flat-square&color=007aff&label=release)](https://github.com/Alan79529/kora/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-34c759?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.87%2B-1d1d1f?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Tauri 2](https://img.shields.io/badge/Tauri%202-React%2019-0a84ff?style=flat-square&logo=tauri&logoColor=white)](apps/kora-desktop)
[![MCP](https://img.shields.io/badge/MCP-6%20Precision%20Tools-7c3aed?style=flat-square)](crates/kora-mcp)
[![Kora-Gate](https://img.shields.io/badge/Kora--Gate-0.6B%20Single--Step%20ONNX-0d9488?style=flat-square)](docs/report/kora-gate-system1-paper.md)
[![Privacy](https://img.shields.io/badge/Cloud%20LLM%20Keys-Zero%20Required-10b981?style=flat-square)](#architecture)

**English** · [简体中文](README_zh-CN.md) · [Kora-Gate Research Paper](docs/report/kora-gate-system1-paper.md) · [v4 Technical Report](docs/report/kora-v4-technical-report.md) · [Agent Self-Install](AGENT_SETUP.md)

</div>

---

## What's New in Kora v4 — Local SLM Governance (`Kora-Gate`) & Offline Dreaming

Kora v4 upgrades Kora from a passive note/RAG store into a **Local-SLM-Governed Personal Context Engine** (see the full [Research Paper](docs/report/kora-gate-system1-paper.md) and [Technical Report](docs/report/kora-v4-technical-report.md)):

- **`Kora-Gate` (0.6B Single-Step Local ONNX Controller)**: Zero-decode option-logit model unifying **Retrieval Gate**, **Applicability Score**, **5-Class Memory Relation (`CONTRADICT / SUPERSEDE / DUPLICATE / COMPLEMENT / UNRELATED`)**, and **Prompt-Injection Safety** inside Rust `ort` (`#![forbid(unsafe_code)]`, lossless `1.19 GB` FP16 single file).
- **Passive Read-Only L0 Capture + Secret Redaction**: Incrementally ingests Antigravity, Cursor, and WhisperFlow logs (`8,368` real events scanned in `1.46 s`, `90` secrets redacted before SQLite, `0` duplicates on rerun).
- **Zero-Key Offline Dreaming (`kora_dream`)**: Connected agents pull redacted L0 sessions and commit distilled proposals into the human-governed **Memory Inbox** with automatic safety screening and 4-view `memory_relations` edges.

<p align="center">
  <img src="docs/report/figures/fig1_4primitive_comparison.png" alt="Kora-Gate 0.6B Local vs Baselines, Cross-Encoder & Cloud Oracles" width="100%" />
</p>

| System / Experiment | Gate F1 / Abst.Prec | Relation 5-Cls Macro-F1 | Score MRR / NDCG@3 | Safety Rec / FPR ↓ | Idle CPU p50 (Rel) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| Kora v3.0.0 (`bge-small` + RRF) | 78.0% / 0.0% | 16.3% | 72.5% / 59.1% | 0.0% / 0.0% | 26.1 ms |
| DeepSeek-Chat (Cloud API Oracle) | 100.0% / 100.0% | 69.5% | 83.3% / 81.2% | 100.0% / 0.0% | 278.6 ms (Cloud) |
| Track A `exp05b` (`bge-reranker-v2-m3`) | 100.0% / 100.0% | 96.7% | 98.9% / 95.1% | 80.0% / 25.0% | — |
| **`Kora-Gate` `exp03b` (0.6B Cal-DPO)** | **100.0% / 100.0%** | **98.3%** | **100.0% / 97.2%** | **100.0% / 0.0%** | **269.1 ms (FP16 CPU, $0)** |
| Grok 4.7 (Strict Blind Oracle) | 100.0% / 100.0% | 98.3% | 100.0% / 98.1% | 100.0% / 0.0% | Cloud Reasoning |

<table>
  <tr>
    <td width="50%">
      <img src="docs/report/figures/fig2_dpo_collapse_vs_caldpo.png" alt="Asymmetric Log-Prob Collapse vs Symmetric Log-Odds Cal-DPO" width="100%" />
      <p align="center"><sub><b>Cal-DPO Breakthrough</b> — Diagnosing & resolving asymmetric binary log-prob collapse (<code>NDCG@1</code> 61.0% → 95.7%).</sub></p>
    </td>
    <td width="50%">
      <img src="docs/report/figures/fig3_scaling_and_quantization_pareto.png" alt="0.6B vs 1.7B Scaling & ONNX Quantization Frontier" width="100%" />
      <p align="center"><sub><b>Scaling & Quantization Frontier</b> — 0.6B Pareto-dominates 1.7B; single-file FP16 ONNX is lossless & faster than Cloud API on CPU.</sub></p>
    </td>
  </tr>
</table>

---

## See Kora in Action

<table>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-notes-light.png" alt="Kora v3 Notes — Apple Light Mode" width="100%" />
      <p align="center"><sub><b>Apple Light · Split Markdown Vault</b> — Live <code>[[wikilinks]]</code>, offline link suggestions, backlinks, and one-click Save as Memory.</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-memory-dark.png" alt="Kora v3 Memory — Apple Dark Mode" width="100%" />
      <p align="center"><sub><b>Apple Dark · Human-Governed Memory</b> — Inline pending review with real source note links. Unapproved proposals never leak to agents.</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-graph-dark.png" alt="Kora v3 Knowledge Graph" width="100%" />
      <p align="center"><sub><b>Interactive Knowledge Graph</b> — Automatic co-occurrence discovery across Notes, Tags, Wikilinks, and Domain Terms.</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-voice-dark.png" alt="Kora v3 Local Voice Studio" width="100%" />
      <p align="center"><sub><b>Shared Local Voice Studio</b> — Coexists with WhisperFlow on <code>:18000</code> with zero duplicate VRAM, CAM++ speaker filter, and live domain hotwords.</sub></p>
    </td>
  </tr>
</table>

---

## Why Kora?

Every AI assistant is building its own walled-garden memory. Switch from one editor or agent to another, and your papers, preferences, and hard-won engineering principles vanish behind a vendor silo.

**Kora belongs to the person, not to a single editor or git repository.**

- **Keep repo-local rules** (linters, build commands, CI checks) inside each repository's `AGENTS.md`.
- **Keep who YOU are** — papers, technical notes, clipped docs, cross-project habits, and evolving conclusions — in **Kora**, stored locally on your disk and shared cleanly across any standard MCP client (Cursor, Claude Desktop, Claude Code, Windsurf, Antigravity, Cline, Codex, and more).

| Capability | **Kora v3** | Editor Built-in Memory | Obsidian / Local MD | Cloud AI Memory |
| :--- | :---: | :---: | :---: | :---: |
| Portable across every MCP AI agent | **Yes** | Siloed to 1 vendor | Manual plugins | API / SaaS |
| 100% local & zero cloud LLM API keys | **Yes** | No | Yes | No |
| Human approval queue (zero silent hallucinations) | **Yes** | Rare | N/A | Rare |
| Native CJK + English hybrid search (FTS5 + C++ ONNX) | **Yes** | Vendor-side | Plugin-dependent | Cloud only |
| Unified Notes + Evolving Memory + Knowledge Graph | **Yes** | Memory only | Notes only | Memory only |
| Shared offline voice dictation + vault domain hotwords | **Yes** | No | No | No |

---

## Architecture

<p align="center">
  <img src="docs/assets/kora-v3-architecture.png" alt="Kora v3 Architecture — Three-Layer Personal Context Model, 5-Tool MCP Hub, and Shared Local Voice" width="100%" />
</p>

Kora treats external AI agents as an **interchangeable reasoning brain**, while owning three durable local layers inside `$KORA_HOME` (`#![forbid(unsafe_code)]` Rust + SQLite WAL v3 + C++ ONNX Runtime):

1. **L1 · Knowledge Vault** — Markdown, PDF, and web-clipped notes indexed with hierarchical heading breadcrumbs (`H1 > H2 > H3`), bilingual FTS5 + 512-d `bge-small-zh-v1.5` RRF search, backlinks, and offline `[[wikilink]]` suggestions.
2. **L2 · Human-Governed Evolving Memory** — Structured `profile`, `preference`, `principle`, and `conclusion` cards with strict `inbox → active → superseded` isolation, Ebbinghaus retention decay, and calibrated semantic conflict detection.
3. **L3 · Domain Graph & Dual-Channel Glossary** — Co-occurrence entity graph across spaces plus context-aware `prompt + hotwords` packing for local speech recognition.

---

## Start in 30 Seconds (Zero Compile)

Everything you need is **already bundled inside the desktop installer** (`kora-desktop.exe` with embedded local server, `kora-mcp.exe`, and C++ ONNX Runtime DLLs):

1. **Install**: Download and run `Kora_3.0.0_x64-setup.exe` from [GitHub Releases](https://github.com/Alan79529/kora/releases/latest).
2. **Import**: Open **Kora** → drag in Markdown/Obsidian folders or PDFs, clip web pages, or capture voice notes.
3. **One-Click Connect**: Open **Guide** or **Settings → AI Assistants** and click **Connect** next to any detected assistant. Kora non-destructively writes its MCP config **and** installs the latest `SKILL.md` automatically. Reload your assistant once — done.

> **Prefer Agent Self-Install?** Paste this single sentence into any MCP-capable coding agent:
> ```text
> Install and connect Kora as my cross-agent knowledge base and memory system following https://github.com/Alan79529/kora/blob/main/AGENT_SETUP.md
> ```

<details>
<summary><b>Manual MCP JSON Configuration (Any Standard MCP Client)</b></summary>

```json
{
  "mcpServers": {
    "kora": {
      "command": "C:\\Program Files\\Kora\\resources\\kora-mcp.exe",
      "args": []
    }
  }
}
```
*(Or point `command` to `kora-mcp` if added to `PATH` via Settings → AI Assistants → Add to PATH.)*

</details>

---

## 6 Precision MCP v4 Tools

Instead of exposing a sprawling list of low-level database calls, Kora v4 distills every cross-agent workflow into **6 high-leverage actions** (plus 3 MCP Resources, 2 Prompts, and an auto-synced [`SKILL.md`](skills/kora/SKILL.md)):

| Tool | What It Does |
| :--- | :--- |
| **`kora_context`** | One-shot session boot: loads your prefix-stable pinned profile, topic-relevant active memories, space catalog, and pending review count. Unapproved inbox drafts never leak. |
| **`kora_find`** | Bilingual (CJK + English) hybrid search with optional local `Kora-Gate` abstention & calibrated reranking across notes, active memories, and 1-hop graph neighbors. |
| **`kora_read`** | Read full Markdown body, metadata, wikilinks, and backlinks for a single note, up to 5 notes in batch, or by title. |
| **`kora_write`** | Create, replace, or append to a Markdown note with immediate FTS5 & graph indexing. |
| **`kora_remember`** | Propose a durable preference, principle, or conclusion into the review queue; `Kora-Gate` blocks prompt injections and annotates 5-class semantic relations automatically. |
| **`kora_dream`** | Zero-key offline Dreaming (`pull` / `commit`): lets any connected agent consolidate redacted local L0 sessions into human-reviewed Inbox proposals and `memory_relations`. |

---

## Shared Local Voice Ecosystem *(Optional)*

Running Kora alongside [**WhisperFlow**](https://github.com/Alan79529/whisper-flow) and [**`whisper-cs-asr`**](https://github.com/Alan79529/whisper-cs-asr) unlocks a completely offline, domain-aware voice pipeline with **zero duplicate GPU VRAM**:

- **Single Shared GPU Instance (`127.0.0.1:18000`)**: Kora automatically detects and shares an already-running WhisperFlow ASR server instead of loading a second Whisper model into VRAM.
- **In-Place Tier Switching**: Toggle between **v6 Large-v3 Pro** (`~2.0 GB` VRAM, highest bilingual precision) and **v5 Turbo Fast** (`~1.4 GB` VRAM, low latency) without restarting.
- **CAM++ Speaker Gate & Context Hotwords**: Filter out background voices by enrolled speaker profile while injecting live vault terms (`prompt + hotwords`) for up to **95.3% technical term recall**.

---

## Verified Real-Dataset Performance (`v3.0.0`)

Measured on compiled release binaries (`bge-small-zh-v1.5-onnx` via C++ ONNX Runtime) importing a **1.01 MB bilingual dataset (40 Markdown files / 1,000 chunks)** while concurrently hammering `GET /health`:

| Metric | v3.0.0 Measured Result |
| :--- | :--- |
| Bulk folder import (40 files, 1.01 MB, FTS5 + graph commit) | **0.65 s** |
| Concurrent `GET /health` during import & live ONNX embedding | **20.5 ms p50 · 58.7 ms p99 · 0 errors** |
| C++ ONNX Runtime batch embedding (256 tokens, AVX2 CPU) | **18.7 ms** |
| Desktop cold window launch | **< 200 ms** |

---

<details>
<summary><b>Build from Source & Default Storage Paths (Developers)</b></summary>

### Prerequisites
**Rust 1.87+**, **Node.js 22+**, and the **Tauri 2** desktop toolchain.

```powershell
# 1. Test & lint core Rust crates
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

### Default Storage Paths

| Path | Windows | macOS / Linux |
| :--- | :--- | :--- |
| **Vault (`$KORA_HOME`)** | `KORA_HOME` env → `D:\kora_data` (if `D:\` exists) → `%LOCALAPPDATA%\Kora` | `KORA_HOME` or `~/.local/share/kora` |
| **MCP Binary** | Bundled at `<InstallDir>\resources\kora-mcp.exe` (or `%LOCALAPPDATA%\Kora\kora-mcp.exe`) | `~/.local/bin/kora-mcp` |

</details>

---

## License

MIT License — see [LICENSE](LICENSE) for details.

<div align="center">
  <sub>Built with Rust, SQLite WAL, C++ ONNX Runtime, and Tauri 2. If Kora helps your AI workflow, consider giving it a ⭐.</sub>
</div>
