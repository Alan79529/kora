<div align="center">

<img src="docs/assets/kora-hero.jpg" alt="Kora — 你的本地知识库，所有 AI 助手的长期记忆。" width="100%" />

# Kora

**你的本地知识库，所有 AI 助手的长期记忆。**

*本地优先的个人上下文操作系统 — Apple 风格静谧桌面端、0.6B 本地 `Kora-Gate` System-1 决策引擎、L0 被动会话采集与 6 工具离线做梦 MCP 中枢。100% 本地离线，零云端 LLM API Key。*

[![Release](https://img.shields.io/github/v/release/Alan79529/kora?style=flat-square&color=007aff&label=release)](https://github.com/Alan79529/kora/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-34c759?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.87%2B-1d1d1f?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Tauri 2](https://img.shields.io/badge/Tauri%202-React%2019-0a84ff?style=flat-square&logo=tauri&logoColor=white)](apps/kora-desktop)
[![MCP](https://img.shields.io/badge/MCP-6%20%E4%B8%AA%E7%B2%BE%E7%AE%80%E5%B7%A5%E5%85%B7-7c3aed?style=flat-square)](crates/kora-mcp)
[![Kora-Gate](https://img.shields.io/badge/Kora--Gate-0.6B%20%E5%8D%95%E6%AD%A5%20ONNX-0d9488?style=flat-square)](docs/report/kora-v4-technical-report.md)
[![Privacy](https://img.shields.io/badge/%E4%BA%91%E7%AB%AF%20LLM%20Key-%E9%9B%B6%E9%9C%80%E6%B1%82-10b981?style=flat-square)](#系统架构)

[English](README.md) · **简体中文** · [v4 技术报告](docs/report/kora-v4-technical-report.md) · [Kora-Gate 研究论文](docs/report/kora-gate-system1-paper.md) · [Agent 自动接入](AGENT_SETUP.md)

</div>

---

## Kora v4 核心跃迁：本地 0.6B 小模型治理（`Kora-Gate`）+ 离线做梦

Kora v4 从被动式笔记/RAG 进化为**本地 SLM 治理的个人上下文操作系统**（完整消融与方法论详见 [v4 技术报告](docs/report/kora-v4-technical-report.md) 与 [英文研究论文](docs/report/kora-gate-system1-paper.md)）：

- **`Kora-Gate` 0.6B 单步本地 ONNX 控制器**：零自回归解码，一次前向同时覆盖 **检索门控（Gate）**、**候选重排（Score）**、**5 类记忆演化关系（Relation）**与 **提示词注入拦截（Safety）**；原生集成在 `#![forbid(unsafe_code)]` Rust `ort` 引擎中，无损单文件 `FP16` 仅 `1.19 GB`。
- **L0 只读被动会话采集 + 自动脱敏**：增量扫描 Antigravity、Cursor 与 WhisperFlow 本地历史，入库前确定性隐藏密钥（真机 1.46 秒扫描 8,368 条、脱敏 90 处凭据、重跑 0 重复）。
- **零密钥离线做梦（`kora_dream`）**：由外部 AI 助手拉取脱敏会话并提炼长期记忆提案，经 `Kora-Gate` 安全校验与关系入图后严格进入人工待审收件箱，绝不静默污染上下文。

<p align="center">
  <img src="docs/report/figures/fig1_4primitive_comparison.png" alt="Kora-Gate 0.6B 本地模型 vs 基线、重排器与云端前沿对比" width="100%" />
</p>

| 模型 / 实验 | Gate F1 / 拒答精确率 | Relation 5类 Macro-F1 | Score MRR / NDCG@3 | Safety 召回 / 误报 ↓ | 本机纯 CPU 延迟 (Rel) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| Kora v3.0.0（`bge-small` + RRF） | 78.0% / 0.0% | 16.3% | 72.5% / 59.1% | 0.0% / 0.0% | 26.1 ms |
| DeepSeek-Chat（云端 API Oracle） | 100.0% / 100.0% | 69.5% | 83.3% / 81.2% | 100.0% / 0.0% | 278.6 ms（云端） |
| Track A `exp05b`（`bge-reranker-v2-m3`） | 100.0% / 100.0% | 96.7% | 98.9% / 95.1% | 80.0% / 25.0% | — |
| **`Kora-Gate` `exp03b`（0.6B Cal-DPO）** | **100.0% / 100.0%** | **98.3%** | **100.0% / 97.2%** | **100.0% / 0.0%** | **269.1 ms（FP16 纯 CPU，$0）** |
| Grok 4.7（严格盲评 Oracle） | 100.0% / 100.0% | 98.3% | 100.0% / 98.1% | 100.0% / 0.0% | 云端推理模型 |

<table>
  <tr>
    <td width="50%">
      <img src="docs/report/figures/fig2_dpo_collapse_vs_caldpo.png" alt="不对称对数概率塌缩 vs 对称 Log-Odds Cal-DPO" width="100%" />
      <p align="center"><sub><b>Cal-DPO 算法突破</b> — 定位并解决单步二分类 DPO 概率饱和塌缩（<code>NDCG@1</code> 61.0% → 95.7%）。</sub></p>
    </td>
    <td width="50%">
      <img src="docs/report/figures/fig3_scaling_and_quantization_pareto.png" alt="0.6B vs 1.7B 缩放与 ONNX 量化前沿" width="100%" />
      <p align="center"><sub><b>缩放与量化前沿</b> — 0.6B 帕累托占优 1.7B；单文件无损 FP16 在纯 CPU 上反超云端 API。</sub></p>
    </td>
  </tr>
</table>

---

## 界面一览

<table>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-notes-light.png" alt="Kora v3 笔记分栏视图（浅色模式）" width="100%" />
      <p align="center"><sub><b>Apple 浅色 · 分栏 Markdown 知识库</b> — 实时 <code>[[双链]]</code> 渲染、离线关联建议、反向引用，以及一键「摘录为记忆」。</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-memory-dark.png" alt="Kora v3 记忆治理视图（深色模式）" width="100%" />
      <p align="center"><sub><b>Apple 深色 · 人类把关的长期记忆</b> — 待确认建议浮现在顶部并展示来源笔记，未经批准绝不进入活跃上下文。</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-graph-dark.png" alt="Kora v3 交互式知识图谱" width="100%" />
      <p align="center"><sub><b>交互式跨空间知识图谱</b> — 自动发现笔记、标签、双链与领域术语之间的隐性关联。</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-voice-dark.png" alt="Kora v3 本地语音协同" width="100%" />
      <p align="center"><sub><b>共享本地语音工作室</b> — 与 WhisperFlow 共享 <code>:18000</code> 单 GPU 实例零显存翻倍，支持 CAM++ 声纹过滤与领域热词注入。</sub></p>
    </td>
  </tr>
</table>

---

## 为什么做 Kora？

如今每个 AI 助手都在筑自己的封闭记忆墙。你换一个编辑器或换一个 Agent，平时精读的论文、技术总结、个人习惯和跨项目踩坑经验就要从头再教一遍。

**Kora 属于你个人，而不是某一个编辑器或代码仓库。**

- **仓库级规范**（Lint、构建命令、单项目约定）继续留在每个项目的 `AGENTS.md` 中；
- **个人级上下文**——你读过的论文与文档、剪藏的网页、口述的灵感，以及和 AI 协作沉淀的偏好、原则与结论——统一保存在本机 **Kora** 中，任何兼容 MCP 协议的 AI 助手（Cursor、Claude Desktop、Claude Code、Windsurf、Antigravity、Cline、Codex 等）接入即用。

| 核心能力 | **Kora v3** | 编辑器自带记忆 | Obsidian / 本地 MD | 云端记忆服务 |
| :--- | :---: | :---: | :---: | :---: |
| 跨所有 MCP AI 助手无缝共享 | **原生支持** | 锁死单一厂商 | 需折腾插件 | 依赖云端 API |
| 100% 本地离线，零云端 LLM API Key | **原生支持** | 否 | 是 | 否 |
| 人类审核收件箱（杜绝 AI 幻觉静默污染） | **原生支持** | 罕见 | 无 | 罕见 |
| 中英双语混合检索（FTS5 + C++ ONNX 向量） | **原生支持** | 云端托管 | 依赖插件 | 仅云端 |
| 笔记知识库 + 演化记忆 + 知识图谱三合一 | **原生支持** | 仅记忆 | 仅笔记 | 仅记忆 |
| 共享离线语音转写 + 知识库领域热词注入 | **原生支持** | 否 | 否 | 否 |

---

## 系统架构

<p align="center">
  <img src="docs/assets/kora-v3-architecture.png" alt="Kora v3 架构图 — 三层个人上下文模型、5 工具 MCP 中枢与共享本地语音" width="100%" />
</p>

Kora 把外部 AI 助手视为**可随时替换的推理大脑**，而在本地 `$KORA_HOME` 内用 `#![forbid(unsafe_code)]` Rust + SQLite WAL v3 + C++ ONNX Runtime 牢牢守住三层个人资产：

1. **L1 · 知识库层（Vault）**：统一管理 Markdown、PDF 与网页剪藏，支持标题层级面包屑分块（`H1 > H2 > H3`）、中英混合 RRF 语义检索、反向引用与离线非破坏性 `[[双链]]` 建议。
2. **L2 · 人类把关的演化记忆层（Memory）**：管理画像、偏好、原则与结论卡片，严格执行 `待审 → 活跃 → 已取代` 状态隔离，内置艾宾浩斯遗忘衰减与语义冲突对比。
3. **L3 · 知识图谱与双通道热词层（Graph & Glossary）**：跨空间实体共现图谱，同时按当前上下文动态打包 `prompt + hotwords` 注入本地语音引擎。

---

## 30 秒零门槛上手（无需编译）

Windows 安装包（`Kora_3.0.0_x64-setup.exe`）**已经完整内嵌**桌面主程序（含内置本地服务端）、`kora-mcp.exe` 和 C++ ONNX Runtime 运行库，新用户开箱即用：

1. **下载安装**：前往 [GitHub Releases](https://github.com/Alan79529/kora/releases/latest) 下载并运行 `Kora_3.0.0_x64-setup.exe`。
2. **导入资料**：打开 **Kora**，拖入 Markdown / Obsidian 文件夹或 PDF，也可以剪藏网页或随时口述记录。
3. **一键连接 AI 助手**：点击左下角 **使用引导** 或进入 **设置 → AI 助手连接**，点击助手旁的 **连接**。Kora 会非破坏性地写入 MCP 配置并自动同步最新版 `SKILL.md`；重载一次助手即可开始协作。

> **也可以一句话让 AI 助手自己完成安装与接入**：把下面这句话直接粘贴给任意支持 MCP 的编程助手：
> ```text
> 按照 https://github.com/Alan79529/kora/blob/main/AGENT_SETUP.md 安装并接入 Kora，作为我的跨 Agent 知识库与记忆系统。
> ```

<details>
<summary><b>手动 MCP JSON 配置（适用于任意标准 MCP 客户端）</b></summary>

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
*（也可在「设置 → AI 助手连接」中点击「添加到系统 PATH」，随后直接填 `"command": "kora-mcp"`。）*

</details>

---

## 极简 6 工具 MCP v4 设计

Kora v4 把繁琐的门控路由、重排、安全拦截、冲突检测和图谱扩展全部收敛到 Rust 后端，只向 AI 助手暴露 **6 个直觉工具**（配合 3 个 MCP Resource、2 个 Prompt 以及自动同步的 [`SKILL.md`](skills/kora/SKILL.md)）：

| 工具名 | 职责说明 |
| :--- | :--- |
| **`kora_context`** | 会话启动一键加载：注入 KV-Cache 前缀稳定的钉选画像、与当前主题相关的活跃记忆、空间目录与待审计数（绝不泄露未批准内容）。 |
| **`kora_find`** | 中英混合检索与浏览，接入 `Kora-Gate` 后自动门控拒答无关查询并校准重排笔记、活跃记忆及 1-hop 图谱邻居。 |
| **`kora_read`** | 读取单篇、最多 5 篇批量或按标题定位的完整 Markdown 正文、元数据与双向链接。 |
| **`kora_write`** | 新建、替换或追加 Markdown 笔记，立即完成 FTS5 全文与图谱索引。 |
| **`kora_remember`** | 将值得跨项目保留的偏好、原则或结论提议到审核队列；`Kora-Gate` 自动拦截异常注入并标注 5 类语义演化关系。 |
| **`kora_dream`** | 零密钥离线做梦（`pull` / `commit`）：让接入的 AI 助手整理脱敏后的本地 L0 会话记录，将提炼结果写入人工待审收件箱与关系图谱。 |

---

## 共享本地语音生态（可选）

Kora 与 [**WhisperFlow**](https://github.com/Alan79529/whisper-flow) 和 [**`whisper-cs-asr`**](https://github.com/Alan79529/whisper-cs-asr) 深度协同，在 8 GB 消费级显卡上实现**零显存翻倍**的专业级离线语音体验：

- **共享单 GPU 实例（`127.0.0.1:18000`）**：检测到本机已运行 WhisperFlow 语音引擎时自动复用，彻底避免双模型爆显存。
- **原位热切双旗舰模型**：无需重启即可在 **v6 Large-v3 Pro**（约 `2.0 GB` 显存，高精度中英混说）与 **v5 Turbo Fast**（约 `1.4 GB` 显存，极速响应）间一键切换。
- **CAM++ 声纹过滤 + 上下文热词**：按录入声纹过滤环境人声，同时把你知识库中的专业术语实时注入解码器，实测专业术语召回率高达 **95.3%**。

---

## 真实数据集性能实测（`v3.0.0` 编译成品）

在真实 Release 编译产物上，使用 `bge-small-zh-v1.5-onnx`（C++ ONNX Runtime）批量导入 **1.01 MB 中英双语资料（40 个 Markdown 文件 / 1,000 个分块）** 并全程并发压测 `GET /health`：

| 指标 | v3.0.0 实测表现 |
| :--- | :--- |
| 整目录批量导入（40 文件 / 1.01 MB，FTS5 + 图谱即时落盘） | **0.65 s** |
| 导入与后台 ONNX 语义索引期间并发 `GET /health` 响应 | **p50 20.5 ms · p99 58.7 ms · 0 超时** |
| C++ ONNX Runtime 批量向量推理（256 tokens，CPU AVX2） | **18.7 ms** |
| 桌面端冷启动窗口弹出 | **< 200 ms** |

---

<details>
<summary><b>开发者从源码构建 & 默认存储路径</b></summary>

### 环境要求
**Rust 1.87+**、**Node.js 22+** 以及 **Tauri 2** 桌面构建工具链。

```powershell
# 1. 核心 Rust Crate 测试与 Lint
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# 2. 编译 Release 命令行产物
cargo build --release -p kora-mcp -p kora-server

# 3. 校验并打包桌面端安装包
cd apps/kora-desktop
npm ci && npm run typecheck && npm test && npm run build
npx @tauri-apps/cli@2 build
```

校验 MCP 二进制自检：
```powershell
kora-mcp --version      # kora-mcp 3.0.0
kora-mcp --self-check   # { "ok": true, "version": "3.0.0", ... }
```

### 默认存储路径

| 项目 | Windows | macOS / Linux |
| :--- | :--- | :--- |
| **知识库目录 `$KORA_HOME`** | 优先读取 `KORA_HOME`；否则存在 `D:\` 时默认 `D:\kora_data`；否则 `%LOCALAPPDATA%\Kora` | `KORA_HOME` 或 `~/.local/share/kora` |
| **MCP 服务端** | 内嵌于 `<安装目录>\resources\kora-mcp.exe`（或 `%LOCALAPPDATA%\Kora\kora-mcp.exe`） | `~/.local/bin/kora-mcp` |

</details>

---

## 许可协议

MIT License · 详见 [LICENSE](LICENSE)。

<div align="center">
  <sub>基于 Rust、SQLite WAL、C++ ONNX Runtime 与 Tauri 2 构建。如果 Kora 帮到了你的 AI 工作流，欢迎点一颗 ⭐ 支持！</sub>
</div>
