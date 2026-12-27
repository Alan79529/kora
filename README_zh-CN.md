<div align="center">

<img src="docs/assets/kora-hero.jpg" alt="Kora — 你的本地知识库，所有 AI 助手的长期记忆。" width="100%" />

# Kora

**会在后台为你「做梦」整理记忆的本地个人上下文操作系统。**

*将散落在各个 AI 助手里的会话记录、精读论文、技术笔记与语音灵感，沉淀为由你把关的跨 Agent 长期记忆中枢 — 内置 0.6B 本地 `Kora-Gate` System-1 决策模型、L0 只读被动会话采集与 6 工具 MCP 协议。100% 本地离线，零云端 LLM API Key。*

[![Release](https://img.shields.io/github/v/release/Alan79529/kora?style=flat-square&color=007aff&label=release)](https://github.com/Alan79529/kora/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-34c759?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.87%2B-1d1d1f?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Tauri 2](https://img.shields.io/badge/Tauri%202-React%2019-0a84ff?style=flat-square&logo=tauri&logoColor=white)](apps/kora-desktop)
[![MCP](https://img.shields.io/badge/MCP-6%20%E4%B8%AA%E7%B2%BE%E7%AE%80%E5%B7%A5%E5%85%B7-7c3aed?style=flat-square)](crates/kora-mcp)
[![Kora-Gate](https://img.shields.io/badge/Kora--Gate%200.6B-98.3%25%20%E5%85%B3%E7%B3%BB%20F1%20%C2%B7%20%240%20CPU-0d9488?style=flat-square)](https://huggingface.co/xiaoli1234/kora-gate)
[![Privacy](https://img.shields.io/badge/%E4%BA%91%E7%AB%AF%20LLM%20Key-%E9%9B%B6%E9%9C%80%E6%B1%82-10b981?style=flat-square)](#系统架构)

[English](README.md) · **简体中文** · [Kora-Gate 开源权重 (HF)](https://huggingface.co/xiaoli1234/kora-gate) · [v4 技术报告](docs/report/kora-v4-technical-report.md) · [英文研究论文](docs/report/kora-gate-system1-paper.md) · [Agent 自动接入](AGENT_SETUP.md)

</div>

---

## 为什么做 Kora v4？

如今每个 AI 编程助手都在筑自己的封闭记忆墙。你从 Cursor 切到 Antigravity、Claude Code、Windsurf 或 Codex，平时总结的架构原则、读过的论文笔记和协作习惯就要从头再教一遍。

**Kora 属于你个人，而不是某一个编辑器或代码仓库：**

- **L0 被动会话采集 + 离线做梦（`kora_dream`）**：以只读方式增量扫描本机 Cursor、Antigravity 与 WhisperFlow 历史（入库前确定性隐藏密钥，拉取时自动剔除 XML 封装壳、大段代码转储与无意义短应答）。任意接入的 AI 助手都能帮你把零散对话提炼成长期偏好、原则与结论，进入人工审核收件箱——**你用得越久，所有 AI 助手就越懂你**。
- **0.6B 本地 `Kora-Gate` System-1 守护引擎**：零自回归解码单步 ONNX 模型（无损 `FP16` 单文件仅 `1.19 GB`，原生跑在 `#![forbid(unsafe_code)]` Rust `ort` 引擎内），一次前向统一完成 **检索门控拒答**、**校准重排**、**5 类记忆演化关系（冲突 / 取代 / 重复 / 补充 / 无关）**与 **提示词注入拦截**，在纯 CPU 上零 API 费用达到前沿云端推理模型水准。
- **Apple 风格知识库 + 图谱 + 共享离线语音**：安静优雅的桌面文档知识库，支持 Markdown、PDF 与网页剪藏、中英双语 FTS5 + BGE-ONNX 混合检索、跨空间知识图谱，以及与 WhisperFlow 共享单 GPU 实例的零显存翻倍语音输入。

---

## Kora v4 界面一览

<p align="center">
  <img src="docs/assets/preview-memory-dark.png" alt="Kora v4 长期记忆、L0 离线做梦与 Kora-Gate 关系治理" width="100%" />
</p>
<p align="center">
  <sub><b>长期记忆与离线做梦控制台</b> — 顶部实时展示本地 L0 会话归档状态，一键「同步会话 / 让 AI 整理」；待确认卡片右上角自动呈现 <code>Kora-Gate</code> 语义关系徽章（<code>存在冲突</code>、<code>补充说明</code>、<code>建议替换</code>）并附带来源笔记跳转，未经你批准绝不泄露给任何 AI 助手。</sub>
</p>

<table>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-briefing-dark.png" alt="Kora v4 AI 视角个人摘要预览" width="100%" />
      <p align="center"><sub><b>纯净「AI 视角」个人摘要预览</b> — 用直观的 Apple 卡片随时查看 AI 助手在会话开场读到的核心画像与经验，界面零 Markdown / 代码符号噪音。</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-notes-light.png" alt="Kora v4 分栏 Markdown 知识库（浅色模式）" width="100%" />
      <p align="center"><sub><b>Apple 浅色 · 分栏 Markdown 知识库</b> — 实时 <code>[[双链]]</code> 渲染、离线关联建议、反向引用、PDF / 网页剪藏与一键「摘录为记忆」。</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/assets/preview-graph-dark.png" alt="Kora v4 交互式知识图谱" width="100%" />
      <p align="center"><sub><b>交互式跨空间知识图谱</b> — 自动发现笔记、标签、双链与领域术语之间的隐性关联。</sub></p>
    </td>
    <td width="50%">
      <img src="docs/assets/preview-voice-dark.png" alt="Kora v4 共享本地语音工作室" width="100%" />
      <p align="center"><sub><b>共享本地语音工作室</b> — 与 WhisperFlow 共享 <code>:18000</code> 单 GPU 实例零显存翻倍，支持 CAM++ 声纹过滤与知识库热词实时注入。</sub></p>
    </td>
  </tr>
</table>

---

## 系统架构

<p align="center">
  <img src="docs/assets/kora-v4-architecture.png" alt="Kora v4 系统架构图 — 四层本地 SLM 上下文引擎、6 工具 MCP 中枢、Kora-Gate 0.6B ONNX 与共享本地语音" width="100%" />
</p>

Kora 把外部 AI 助手视为**可随时替换的推理大脑**，而在本机 `$KORA_HOME` 中用 `#![forbid(unsafe_code)]` Rust + SQLite WAL Schema v4 + C++ ONNX Runtime 牢牢守住四层个人上下文资产：

1. **L0 · 被动会话采集与脱敏层**：只读增量扫描 Cursor、Antigravity、WhisperFlow 本地日志；入库前确定性隐藏 API Key / Token，做梦拉取时自动过滤代码段、终端日志、XML 封装与寒暄应答。
2. **L1 · 知识库层（Vault）**：统一管理 Markdown、PDF 与网页剪藏，支持标题层级面包屑分块（`H1 > H2 > H3`）、中英混合 FTS5 + 512 维 `bge-small-zh-v1.5` RRF 语义检索、反向引用与离线 `[[双链]]` 建议。
3. **L2 · 人类把关的演化记忆与 4 视角关系层**：管理 `profile` / `preference` / `principle` / `conclusion` / `fact` 五类记忆，严格隔离 `待审 → 活跃 → 已取代`，支持 KV-Cache 前缀稳定摘要、`memory_relations` 关系图与低质量提案硬拦截。
4. **L3 · 领域图谱与双通道热词层**：跨空间实体共现图谱，同时按当前上下文动态打包 `prompt + hotwords` 反哺本地语音识别引擎。

---

## `Kora-Gate` 0.6B 本地 System-1 模型实测

为了不在每次检索和记忆写入时调用昂贵的云端大模型，Kora v4 自研了基于 **对称 Log-Odds Cal-DPO** 训练的 0.6B 单步决策模型 **`Kora-Gate`**（模型权重已开源至 [`xiaoli1234/kora-gate`](https://huggingface.co/xiaoli1234/kora-gate)）。完整实验与消融记录见 [v4 技术报告](docs/report/kora-v4-technical-report.md)、[英文研究论文](docs/report/kora-gate-system1-paper.md) 与 [冻结实验台账](docs/benchmarks/exp01-06-ablation.md)。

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

## 横向对比

| 核心能力 | **Kora v4** | 编辑器自带记忆 | Obsidian / 本地 MD | 云端记忆服务 |
| :--- | :---: | :---: | :---: | :---: |
| 跨所有 MCP AI 助手无缝共享 | **原生支持** | 锁死单一厂商 | 需折腾插件 | 依赖云端 API |
| L0 被动会话采集 + 离线做梦提炼 | **原生支持** | 黑盒 / 部分支持 | 无 | 仅云端 |
| 本地 0.6B System-1 守门 + 提示词注入防护 | **原生支持（`$0` CPU）** | 依赖厂商云端 | 无 | 依赖云端 API |
| 100% 本地离线，零云端 LLM API Key | **原生支持** | 否 | 是 | 否 |
| 人类审核收件箱 + 5 类语义关系徽章 | **原生支持** | 罕见 | 无 | 罕见 |
| 中英双语混合检索（FTS5 + C++ ONNX） | **原生支持** | 云端托管 | 依赖插件 | 仅云端 |
| 共享离线语音转写 + 知识库领域热词注入 | **原生支持** | 否 | 否 | 否 |

---

## 30 秒零门槛上手（无需编译）

Windows 安装包（`Kora_4.0.0_x64-setup.exe`）**已完整内嵌**桌面主程序（内置本地服务端）、`kora-mcp.exe` 与 C++ ONNX Runtime 运行库，开箱即用：

1. **下载安装**：前往 [GitHub Releases](https://github.com/Alan79529/kora/releases/latest) 下载并运行 `Kora_4.0.0_x64-setup.exe`。
2. **导入与采集**：打开 **Kora**，拖入 Markdown / Obsidian 文件夹或 PDF，也可以在「记忆」页点击 **同步会话** 自动归档并脱敏本机 AI 对话记录。
3. **一键连接 AI 助手**：点击左下角 **使用引导** 或进入 **设置 → AI 助手连接**，点击助手旁的 **连接**。Kora 会非破坏性地写入 MCP 配置并自动同步最新版 `SKILL.md`；重载一次助手即可开始协作。
4. *（可选 · 推荐）***启用本地 `Kora-Gate` 0.6B 守门模型**：从 [Hugging Face (`xiaoli1234/kora-gate`)](https://huggingface.co/xiaoli1234/kora-gate) 下载无损 `kora_gate_v1_onnx_fp16`（`1.19 GB`）放入 `$KORA_HOME\models\gate\` 即可自动生效；未放置时自动平滑降级到 v3 RRF 检索。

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

Kora v4 把繁琐的门控路由、重排、安全拦截、冲突检测、噪声清洗与图谱扩展全部收敛在 Rust 后端，只向 AI 助手暴露 **6 个高杠杆直觉工具**（配合 3 个 MCP Resource、2 个 Prompt 与自动同步的 [`SKILL.md`](skills/kora/SKILL.md)）：

| 工具名 | 职责说明 |
| :--- | :--- |
| **`kora_context`** | 会话启动一键加载：注入 KV-Cache 前缀稳定的钉选画像、与当前主题相关的活跃记忆、空间目录与待审计数（绝不泄露未批准内容）。 |
| **`kora_find`** | 中英混合检索与浏览，结合本地 `Kora-Gate` 对闲聊/无关查询智能拒答，并校准重排笔记、活跃记忆及 1-hop 图谱邻居。 |
| **`kora_read`** | 读取单篇、最多 5 篇批量或按标题定位的完整 Markdown 正文、元数据与双向链接。 |
| **`kora_write`** | 新建、替换或追加 Markdown 笔记，立即完成 FTS5 全文与图谱索引。 |
| **`kora_remember`** | 将值得跨项目保留的偏好、原则或结论提议到审核队列；`Kora-Gate` 自动拦截提示词注入并标注 5 类语义演化关系。 |
| **`kora_dream`** | 零密钥离线做梦（`pull` / `commit`）：优先拉取清洗降噪后的用户会话记录，将高纯度长期记忆提案与关系边写入人工待审收件箱。 |

---

## 共享本地语音生态（可选）

Kora 与 [**WhisperFlow**](https://github.com/Alan79529/whisper-flow) 和 [**`whisper-cs-asr`**](https://github.com/Alan79529/whisper-cs-asr) 深度协同，在 8 GB 消费级显卡上实现**零显存翻倍**的专业级离线语音体验：

- **共享单 GPU 实例（`127.0.0.1:18000`）**：检测到本机已运行 WhisperFlow 语音引擎时自动复用，彻底避免双模型爆显存。
- **原位热切双旗舰模型**：无需重启即可在 **v6 Large-v3 Pro**（约 `2.0 GB` 显存，高精度中英混说）与 **v5 Turbo Fast**（约 `1.4 GB` 显存，极速响应）间一键切换。
- **CAM++ 声纹过滤 + 上下文热词 + 纠错数据飞轮**：按录入声纹过滤环境人声，同时把知识库专业术语实时注入解码器（实测术语召回率 **95.3%**），并支持通过 `GET /v1/dream/whisper-pairs` 导出脱敏后的 ASR 纠错偏好对。

---

## 真实环境性能实测（`v4.0.0` 编译成品）

在真实 Windows 工作站与 Release 编译产物（`#![forbid(unsafe_code)]` Rust + SQLite WAL v4 + C++ ONNX Runtime）上实测：

| 指标 | v4.0.0 实测表现 |
| :--- | :--- |
| L0 本地会话增量扫描（8,368 条真实记录、脱敏 90 处凭据、0 重复） | **1.46 s** |
| 整目录批量导入（40 个 Markdown 文件 / 1.01 MB，FTS5 + 图谱即时落盘） | **0.65 s** |
| 批量导入与后台 ONNX 索引期间并发 `GET /health` 响应 | **p50 20.5 ms · p99 58.7 ms · 0 超时** |
| `Kora-Gate` 0.6B FP16 单步 ONNX 推理（纯 AVX2 CPU 空闲基准） | **187.9 ms（Gate）· 269.1 ms（Relation）** |
| C++ ONNX Runtime 批量向量推理（`bge-small-zh-v1.5`，256 tokens，CPU） | **18.7 ms** |
| 桌面端冷启动窗口弹出 | **< 200 ms** |

---

<details>
<summary><b>开发者从源码构建 &amp; 默认存储路径</b></summary>

### 环境要求
**Rust 1.87+**、**Node.js 22+** 以及 **Tauri 2** 桌面构建工具链。*（`ml/` 下的 Python `uv` 环境仅用于离线训练与评测，桌面端与 Rust 运行时完全不依赖 Python。）*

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
kora-mcp --version      # kora-mcp 4.0.0
kora-mcp --self-check   # { "ok": true, "version": "4.0.0", "gate_model": "...", ... }
```

### 默认存储路径

| 项目 | Windows | macOS / Linux |
| :--- | :--- | :--- |
| **知识库目录 `$KORA_HOME`** | 优先读取 `KORA_HOME`；否则存在 `D:\` 时默认 `D:\kora_data`；否则 `%LOCALAPPDATA%\Kora` | `KORA_HOME` 或 `~/.local/share/kora` |
| **`Kora-Gate` ONNX 模型目录** | `$KORA_HOME\models\gate\`（含 `model.onnx`、`tokenizer.json`、`gate_config.json`） | `$KORA_HOME/models/gate/` |
| **MCP 服务端** | 内嵌于 `<安装目录>\resources\kora-mcp.exe`（或 `%LOCALAPPDATA%\Kora\kora-mcp.exe`） | `~/.local/bin/kora-mcp` |

</details>

---

## 许可协议

MIT License · 详见 [LICENSE](LICENSE)。

<div align="center">
  <sub>基于 Rust、SQLite WAL、C++ ONNX Runtime 与 Tauri 2 构建。如果 Kora 帮到了你的 AI 工作流，欢迎点一颗 ⭐ 支持！</sub>
</div>
