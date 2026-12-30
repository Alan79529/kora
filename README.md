<div align="center">

<img src="docs/assets/kora-hero.jpg" alt="Kora — Your local vault. Every AI agent's memory." width="100%" />

# Kora

**The local-first Personal Context OS that dreams while you work.**

*Turn scattered AI sessions, papers, technical notes, and voice captures into a durable, human-governed memory hub — connecting 10 overseas &amp; domestic AI agents via 6 precision MCP tools, 6-source passive L0 capture, a local 0.6B `Kora-Gate` System-1 controller, and a continuously extensible 5-Tier `Kora-QA` suite. 100% local, zero cloud LLM API keys.*

[![Release](https://img.shields.io/github/v/release/Alan79529/kora?style=flat-square&color=007aff&label=release)](https://github.com/Alan79529/kora/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-34c759?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.87%2B-1d1d1f?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Tauri 2](https://img.shields.io/badge/Tauri%202-React%2019-0a84ff?style=flat-square&logo=tauri&logoColor=white)](apps/kora-desktop)
[![MCP](https://img.shields.io/badge/MCP-10%20Clients%20%C2%B7%206%20Tools-7c3aed?style=flat-square)](AGENT_SETUP.md)
[![Kora-Gate](https://img.shields.io/badge/Kora--Gate%200.6B-98.3%25%20Rel%20F1%20%C2%B7%20%240%20CPU-0d9488?style=flat-square)](https://huggingface.co/xiaoli1234/kora-gate)
[![Kora-QA](https://img.shields.io/badge/Kora--QA-5--Tier%20%C2%B7%204.85%2F5%20HIG-2563eb?style=flat-square)](docs/benchmarks/qa-runs/v4.2.0-rc4.md)
[![Privacy](https://img.shields.io/badge/Cloud%20LLM%20Keys-Zero%20Required-10b981?style=flat-square)](#architecture)

**English** · [简体中文](README_zh-CN.md) · [Kora-Gate Weights (HF)](https://huggingface.co/xiaoli1234/kora-gate) · [Research Paper](docs/report/kora-gate-system1-paper.md) · [v4 Technical Report](docs/report/kora-v4-technical-report.md) · [5-Tier Kora-QA](docs/benchmarks/kora-qa-standard.md) · [Agent Self-Install](AGENT_SETUP.md)

</div>

---

## Why Kora v4.2?

> **New in `v4.2.0`**: Local-first sanitized diagnostics (`kora-mcp doctor`, `GET /api/doctor`, and one-click copy in **Settings → Diagnostics**), shared 10-client MCP registry with 4-dialect replay fixtures, 6-source L0 replay fixtures + WhisperFlow `metadata_json` secret-redaction fix, modular `vault/` · `graph/` · `engine/` core split, and CI/Release gates (`kora-qa-l4`, weight-free `L2`, Windows PE/install/MCP/`ort` real-artifact smoke).

Every AI coding assistant is building its own walled-garden memory. Switch tools — from Cursor to Codex, Claude Code, WorkBuddy, OpenCode, or Antigravity — and your hard-won architectural rules, reading notes, and domain preferences vanish behind a vendor silo.

**Kora belongs to the person, not to a single editor or git repository:**

- **10 Overseas &amp; Domestic AI Agents + Auto Skill Sync**: One-click non-destructive connect &amp; drift-aware `SKILL.md` sync across **Cursor**, **Claude Code**, **Codex** (`config.toml`), **WorkBuddy** (`"type": "stdio"`), **OpenCode** (`opencode.json`), **Antigravity**, **Claude Desktop**, **Windsurf**, **Qoder**, and **Trae** — backed by strict JSON Schema &amp; multi-version MCP negotiation (`2024-11-05` / `2025-03-26` / `2025-06-18`).
- **6-Source Passive L0 Capture &amp; Offline Dreaming (`kora_dream`)**: Incrementally scans your local **Antigravity, Cursor, WhisperFlow, Codex, Claude Code, and WorkBuddy** logs (read-only, scrubbing API keys, XML envelopes, code dumps, and trivial acks before SQLite). Connected agents distill durable personal takeaways into your **Memory Inbox** so every assistant gets smarter over time.
- **Local 0.6B `Kora-Gate` System-1 Governance**: A zero-decode single-step ONNX controller (`1.19 GB` FP16, `#![forbid(unsafe_code)]` Rust `ort`) unifying **Retrieval Abstention**, **Calibrated Reranking**, **5-Class Memory Relations (`CONTRADICT / SUPERSEDE / DUPLICATE / COMPLEMENT / UNRELATED`)**, and **Prompt-Injection Defense** — matching frontier reasoning oracles at **$0 API cost** on CPU.
- **Continuously Extensible 5-Tier `Kora-QA` Harness**: Autonomous L1–L5 product evaluation covering engine performance, local `Kora-Gate` + WhisperFlow `:18000` shared voice contracts, 10-client MCP compatibility, 4-quadrant Playwright E2E + DOM geometry/copy invariants, and multimodal Apple HIG visual audits via [`skills/kora-qa/SKILL.md`](skills/kora-qa/SKILL.md).

---

## See Kora in Action

<p align="center">
  <img src="docs/assets/preview-memory-dark.png" alt="Kora Memory, L0 Dreaming Console & Kora-Gate Relation Badges" width="100%" />
</p>
<p align="center">
  <sub><b>Memory &amp; Offline Dreaming Console</b> — Local 6-source L0 capture counter with one-click Sync &amp; AI Organize, inline human review queue, clickable source note links, and right-aligned <code>Kora-Gate</code> semantic relation pills (<code>Conflicts with existing</code>, <code>Adds context</code>, <code>Updates earlier memory</code>). Unapproved drafts never leak to AI agents.</sub>
</p>

<table>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-briefing-dark.png" alt="Kora Zero-Markdown AI Briefing Preview" width="100%" />
      <p align="center"><sub><b>Clean AI Briefing Preview</b> — Inspect exactly what connected agents receive at session start in calm Apple HIG cards — zero raw Markdown or code syntax.</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-notes-light.png" alt="Kora Split Markdown Vault — Apple Light Mode" width="100%" />
      <p align="center"><sub><b>Apple Light · Split Markdown Vault</b> — Live <code>[[wikilinks]]</code>, offline link suggestions, backlinks, PDF &amp; web clipping, and one-click Save as Memory.</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-graph-dark.png" alt="Kora Interactive Knowledge Graph" width="100%" />
      <p align="center"><sub><b>Interactive Knowledge Graph</b> — Automatic cross-space co-occurrence discovery across Notes, Tags, Wikilinks, and Domain Terms.</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-voice-dark.png" alt="Kora Shared Local Voice Studio" width="100%" />
      <p align="center"><sub><b>Shared Local Voice Studio</b> — Coexists with WhisperFlow on <code>:18000</code> with zero duplicate VRAM, CAM++ speaker filter, and live vault domain hotwords.</sub></p>
    </td>
  </tr>
</table>

---

## Architecture

<p align="center">
  <img src="docs/assets/kora-v4-architecture.png" alt="Kora v4.2 Architecture — 10-Client MCP Hub, 6-Source L0 Dreaming, Four-Layer Local-SLM Context Engine, Kora-Gate 0.6B ONNX & Shared Local Voice" width="100%" />
</p>

Kora treats external AI agents as an **interchangeable reasoning brain**, while owning four durable local layers inside `$KORA_HOME` (`#![forbid(unsafe_code)]` Rust + SQLite WAL Schema v4 + C++ ONNX Runtime):

1. **L0 · 6-Source Passive Transcript Capture &amp; Secret Redactor** — Read-only incremental cursors for Antigravity, Cursor, WhisperFlow, Codex, Claude Code, and WorkBuddy. Strips API keys, XML host envelopes, code blocks, terminal dumps, and trivial acknowledgments before SQLite.
2. **L1 · Knowledge Vault** — Markdown, PDF, and web-clipped notes indexed with hierarchical heading breadcrumbs (`H1 > H2 > H3`), bilingual FTS5 + 512-d `bge-small-zh-v1.5` RRF hybrid search, backlinks, and offline `[[wikilink]]` suggestions.
3. **L2 · Human-Governed Memory + 4-View Relations** — Structured `profile`, `preference`, `principle`, `conclusion`, and `fact` cards with strict `inbox → active → superseded` isolation, `memory_relations` edges, prefix-stable KV-cache briefings, and a Dreaming quality guard.
4. **L3 · Domain Graph &amp; Dual-Channel Glossary** — Cross-space co-occurrence entity graph plus context-aware `prompt + hotwords` packing for local speech recognition.

---

## 10 Overseas &amp; Domestic AI Agents Supported Out of the Box

Kora Desktop (**Settings → AI Assistants**) detects installed hosts, writes format-exact configs with backups, tracks `SKILL.md` drift, and syncs every connected agent in one click:

| Client | Config Format &amp; Path | Auto Skill Sync | Passive L0 Capture |
| :--- | :--- | :---: | :---: |
| **Cursor** | JSON · `~/.cursor/mcp.json` | `~/.cursor/skills/kora/` | Yes |
| **Claude Code** | JSON · `~/.claude.json` | `~/.claude/skills/kora/` | Yes |
| **Codex** | **TOML** (`toml_edit`) · `~/.codex/config.toml` | `~/.codex/skills/` + `~/.agents/skills/` | Yes |
| **WorkBuddy** *(Tencent)* | JSON (`"type": "stdio"`) · `~/.workbuddy/mcp.json` | `~/.workbuddy/skills/kora/` | Yes |
| **OpenCode** | **Local Array JSON** · `~/.config/opencode/opencode.json` | `~/.config/opencode/skills/kora/` | — |
| **Antigravity** | JSON · `~/.gemini/antigravity/mcp_config.json` | `~/.gemini/antigravity/skills/kora/` | Yes |
| **Claude Desktop** | JSON · `%APPDATA%/Claude/claude_desktop_config.json` | — | — |
| **Windsurf** | JSON · `~/.codeium/windsurf/mcp_config.json` | `~/.codeium/windsurf/skills/kora/` | — |
| **Qoder** | JSON · `~/.qoder/mcp.json` | `~/.qoder/skills/kora/` | — |
| **Trae** | JSON · `%APPDATA%/Trae/User/mcp.json` | `~/.trae/skills/kora/` | — |

*(WhisperFlow local voice transcripts are also captured automatically as the 6th L0 source.)*

---

## `Kora-Gate` 0.6B — Local System-1 Benchmarks

Rather than calling cloud LLMs on every memory read/write, Kora ships **`Kora-Gate`**, a 0.6B single-step option-logit model trained with **Symmetric Log-Odds Cal-DPO** (`exp03b`, open-sourced at [`xiaoli1234/kora-gate`](https://huggingface.co/xiaoli1234/kora-gate)). See the full [Research Paper](docs/report/kora-gate-system1-paper.md), [Technical Report](docs/report/kora-v4-technical-report.md), and [Frozen Ablation Ledger](docs/benchmarks/exp01-06-ablation.md).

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
      <p align="center"><sub><b>Cal-DPO Breakthrough</b> — Diagnosing &amp; resolving asymmetric binary log-prob collapse (<code>NDCG@1</code> 61.0% → 95.7%).</sub></p>
    </td>
    <td width="50%">
      <img src="docs/report/figures/fig3_scaling_and_quantization_pareto.png" alt="0.6B vs 1.7B Scaling & ONNX Quantization Frontier" width="100%" />
      <p align="center"><sub><b>Scaling &amp; Quantization Frontier</b> — 0.6B Pareto-dominates 1.7B; single-file FP16 ONNX is lossless &amp; faster than Cloud API on CPU.</sub></p>
    </td>
  </tr>
</table>

---

## 5-Tier `Kora-QA` — Autonomous Product Evaluation Harness

Every release is gated by [`Kora-QA`](docs/benchmarks/kora-qa-standard.md), a versioned, continuously extensible 5-Tier automated evaluation standard registered in [`qa/registry.json`](qa/registry.json) and executable by any coding agent via [`skills/kora-qa/SKILL.md`](skills/kora-qa/SKILL.md):

| Tier | Scope | `v4.2.0` Baseline ([Full Report](docs/benchmarks/qa-runs/v4.2.0-rc4.md)) |
| :---: | :--- | :--- |
| **L1** | Core Engine &amp; Perf (1 MB import, `/health` p99, 4-agent WAL, 6-source L0 redaction, Dreaming guard) | **5 / 5 PASS** · 40 files in `0.60 s`, `/health` p99 **`24.4 ms`**, `0` leaks |
| **L2** | Local `Kora-Gate` SLM (`exp03b` + real Rust `ort` ONNX) + WhisperFlow `:18000` shared voice link | **PASS (local parity note)** (`exp03b` + `20/20` pytest, Rust gate `p_abstain=0.8605` &amp; injection blocked, mock hotwords `200`/`502`; local Python `onnxruntime` absent) |
| **L3** | Strict JSON Schema, multi-version MCP protocol negotiation &amp; 10-client config roundtrip | **4 / 4 PASS** · 6 tools `0` errors, 3 MCP versions negotiated, `15 / 15` client replay &amp; guard tests |
| **L4** | Playwright 4-quadrant E2E (`zh-CN`/`en` × `light`/`dark`, `1440×900` + `1024×700`) + 5 DOM invariants | **6 / 6 PASS** · `0` console errors, `0` overflow, `0` button crush, `0` badge splits, `0` code leaks |
| **L5** | Multimodal Agent Apple HIG Visual Audit (10-point rubric across fixed-viewport screenshots; `rc4` snapshot: 8, current harness: 9) | **PASS · `4.85 / 5.00`** · `0` P0 / `0` P1 defects |

```powershell
# Run L1-L4 end-to-end against an isolated temporary vault with regression diff
# (Note: comparing against v4.2.0-rc4.json flags mandatory PASS->SKIP_ENV if local Kora-Gate weights or Python onnxruntime are absent.)
$env:HTTP_PROXY=""; $env:HTTPS_PROXY=""; $env:ALL_PROXY=""
python qa/run_qa.py --tiers L1,L2,L3,L4 --compare docs/benchmarks/qa-runs/v4.2.0-rc4.json
```

---

## How Kora Compares

| Capability | **Kora v4.2** | Editor Built-in Memory | Obsidian / Local MD | Cloud AI Memory |
| :--- | :---: | :---: | :---: | :---: |
| Portable across 10 overseas &amp; domestic MCP agents | **Yes** | Siloed to 1 vendor | Manual plugins | API / SaaS |
| 6-source passive L0 capture &amp; offline Dreaming | **Yes** | Partial / opaque | No | Cloud only |
| Local 0.6B System-1 Gate &amp; prompt-injection shield | **Yes (`$0` CPU)** | Vendor cloud | No | Cloud API |
| 100% local &amp; zero cloud LLM API keys | **Yes** | No | Yes | No |
| Human approval Inbox + 5-class relation badges | **Yes** | Rare | N/A | Rare |
| Bilingual CJK + English hybrid search (FTS5 + ONNX) | **Yes** | Vendor-side | Plugin-dependent | Cloud only |
| Shared offline voice dictation + vault domain hotwords | **Yes** | No | No | No |
| Automated 5-Tier QA + Apple HIG visual regression gate | **Yes** | Closed | No | Closed |

---

## Start in 30 Seconds (Zero Compile)

Everything you need is **already bundled inside the desktop installer** (`kora-desktop.exe` with embedded local server, `kora-mcp.exe`, and C++ ONNX Runtime DLLs):

1. **Install**: Download and run `Kora_4.2.0_x64-setup.exe` from [GitHub Releases](https://github.com/Alan79529/kora/releases/latest).
2. **Import &amp; Capture**: Open **Kora** → drag in Markdown/Obsidian folders or PDFs, clip web pages, or click **Sync Sessions** in Memory to scan all 6 local AI/voice log sources with automatic secret redaction.
3. **One-Click Connect**: Open **Guide** or **Settings → AI Assistants** and click **Connect** next to any detected assistant (Cursor, Claude Code, Codex, WorkBuddy, OpenCode, Antigravity, etc.). Kora writes its exact config format **and** installs/syncs `SKILL.md` automatically. Reload once — done.
4. *(Optional · Recommended)* **Enable Local `Kora-Gate` 0.6B**: Download `kora_gate_v1_onnx_fp16` (`1.19 GB`, lossless) from [Hugging Face (`xiaoli1234/kora-gate`)](https://huggingface.co/xiaoli1234/kora-gate) into `$KORA_HOME/models/gate/`. Kora detects it automatically and falls back gracefully to v3 RRF when absent.

> **Prefer Agent Self-Install?** Paste this single sentence into any MCP-capable coding agent:
> ```text
> Install and connect Kora as my cross-agent knowledge base and memory system following https://github.com/Alan79529/kora/blob/main/AGENT_SETUP.md
> ```

<details>
<summary><b>Manual MCP Configurations (Standard JSON · Codex TOML · OpenCode JSON)</b></summary>

**Standard JSON** *(Cursor, Claude Code, WorkBuddy, Antigravity, Windsurf, Qoder, Trae)*:
```json
{
  "mcpServers": {
    "kora": {
      "type": "stdio",
      "command": "C:\\Program Files\\Kora\\resources\\kora-mcp.exe",
      "args": []
    }
  }
}
```

**Codex** (`~/.codex/config.toml`):
```toml
[mcp_servers.kora]
command = "kora-mcp"
args = []
```

**OpenCode** (`~/.config/opencode/opencode.json`):
```json
{
  "mcp": {
    "kora": {
      "type": "local",
      "command": ["kora-mcp"]
    }
  }
}
```

</details>

---

## 6 Precision MCP Tools

Instead of exposing a sprawling list of low-level database calls, Kora distills every cross-agent workflow into **6 high-leverage actions** (plus 3 MCP Resources, 2 Prompts, and an auto-synced [`SKILL.md`](skills/kora/SKILL.md)):

| Tool | What It Does |
| :--- | :--- |
| **`kora_context`** | One-shot session boot: loads your prefix-stable pinned profile, topic-relevant active memories, space catalog, and pending review count. Unapproved inbox drafts never leak. |
| **`kora_find`** | Bilingual (CJK + English) hybrid search with local `Kora-Gate` conversational abstention &amp; calibrated reranking across notes, active memories, and 1-hop graph neighbors. |
| **`kora_read`** | Read full Markdown body, metadata, wikilinks, and backlinks for a single note, up to 5 notes in batch, or by title. |
| **`kora_write`** | Create, replace, or append to a Markdown note with immediate FTS5 &amp; graph indexing. |
| **`kora_remember`** | Propose a durable preference, principle, or conclusion into the review queue; `Kora-Gate` blocks prompt injections and annotates 5-class semantic relations automatically. |
| **`kora_dream`** | Zero-key offline Dreaming (`pull` / `commit`): pulls human-prioritized, noise-filtered 6-source L0 sessions and commits strictly vetted long-term memory proposals &amp; `memory_relations` into the Inbox. |

---

## Shared Local Voice Ecosystem *(Optional)*

Running Kora alongside [**WhisperFlow**](https://github.com/Alan79529/whisper-flow) and [**`whisper-cs-asr`**](https://github.com/Alan79529/whisper-cs-asr) unlocks a completely offline, domain-aware voice pipeline with **zero duplicate GPU VRAM**:

- **Single Shared GPU Instance (`127.0.0.1:18000`)**: Automatically detects and shares an already-running WhisperFlow ASR server instead of loading a second Whisper model into VRAM.
- **In-Place Tier Switching**: Toggle between **v6 Large-v3 Pro** (`~2.0 GB` VRAM, highest bilingual precision) and **v5 Turbo Fast** (`~1.4 GB` VRAM, low latency) without restarting.
- **CAM++ Speaker Gate, Context Hotwords &amp; DPO Flywheel**: Filter out background voices by enrolled speaker profile while injecting live vault terms (`prompt + hotwords`, **95.3% technical term recall**), and export redacted `(raw_asr, corrected)` pairs via `GET /v1/dream/whisper-pairs`.

---

## Verified Real-Machine Performance (`v4.2.0` · `v4.1.0` Baseline)

Measured on compiled release binaries (`#![forbid(unsafe_code)]` Rust + SQLite WAL v4 + C++ ONNX Runtime) on a real Windows workstation (`v4.2.0-rc4` QA metrics where re-measured; `v4.1.0` otherwise):

| Metric | Measured Result |
| :--- | :--- |
| 6-source L0 transcript ingest (21,696 real events across all 6 hosts, 171 secrets redacted, 0 dupes · `v4.1.0`) | **10.96 s** |
| Bulk folder import (40 Markdown files, 1.00 MB, FTS5 + graph commit, idempotent re-import `0` · `v4.2.0-rc4`) | **0.60 s** |
| Concurrent `GET /health` during bulk import (`v4.2.0-rc4`) | **24.4 ms p99 · 0 errors** |
| 4 concurrent `kora-mcp` subprocesses + 20 HTTP WAL reads (`v4.2.0-rc4`) | **0 errors · 0 `SQLITE_BUSY`** |
| `Kora-Gate` 0.6B FP16 ONNX single-step inference (idle AVX2 CPU · `v4.1.0`) | **187.9 ms (Gate) · 269.1 ms (Relation)** |
| C++ ONNX Runtime batch embedding (`bge-small-zh-v1.5`, 256 tokens, CPU · `v4.1.0`) | **18.7 ms** |
| Desktop cold window launch (`v4.1.0`) | **< 200 ms** |

---

<details>
<summary><b>Build from Source &amp; Default Storage Paths (Developers)</b></summary>

### Prerequisites
**Rust 1.87+**, **Node.js 22+**, and the **Tauri 2** desktop toolchain. *(Python `uv` in `ml/` is strictly for offline training/evaluation; `qa/` runs the optional Kora-QA suite. Neither is required by the desktop or Rust runtime.)*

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

# 4. Run 5-Tier Kora-QA (L1-L4; follow skills/kora-qa/SKILL.md for L5 visual audit)
$env:HTTP_PROXY=""; $env:HTTPS_PROXY=""; $env:ALL_PROXY=""
python qa/run_qa.py --tiers L1,L2,L3,L4 --compare docs/benchmarks/qa-runs/v4.2.0-rc4.json
```

Verify the MCP binary:
```powershell
kora-mcp --version      # kora-mcp 4.2.0
kora-mcp --self-check   # { "ok": true, "version": "4.2.0", "gate_model": "...", ... }
kora-mcp doctor --json  # sanitized local diagnostics report (no secrets or home paths)
```

### Default Storage Paths

| Path | Windows | macOS / Linux |
| :--- | :--- | :--- |
| **Vault (`$KORA_HOME`)** | `KORA_HOME` env → `D:\kora_data` (if `D:\` exists) → `%LOCALAPPDATA%\Kora` | `KORA_HOME` or `~/.local/share/kora` |
| **Kora-Gate ONNX Pack** | `$KORA_HOME\models\gate\` (`model.onnx`, `tokenizer.json`, `gate_config.json`) | `$KORA_HOME/models/gate/` |
| **MCP Binary** | Bundled at `<InstallDir>\resources\kora-mcp.exe` (or `%LOCALAPPDATA%\Kora\kora-mcp.exe`) | `~/.local/bin/kora-mcp` |

</details>

---

## License

MIT License — see [LICENSE](LICENSE) for details.

<div align="center">
  <sub>Built with Rust, SQLite WAL, C++ ONNX Runtime, and Tauri 2. If Kora helps your AI workflow, consider giving it a ⭐.</sub>
</div>
