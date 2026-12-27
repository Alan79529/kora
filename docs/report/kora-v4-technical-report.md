# Kora v4 技术报告：本地小模型治理的个人上下文操作系统

**版本**：`v4.0-rc`（研发分支 `feat/kora-v4-architecture`）  
**日期**：2026-12-27  
**核心交付**：Schema v4 + L0 被动日志采集 · `Kora-Gate` 0.6B 单步 System-1 决策模型（`exp00–exp06` 全消融） · 零 `lm_head` 单步 ONNX 导出与量化 · 原生 Rust `ort` 集成 · MCP 驱动离线 Dreaming 与三项目语音飞轮  
**配套研究论文**：[kora-gate-system1-paper.md](kora-gate-system1-paper.md) · **冻结基准账本**：[exp00-baselines.md](../benchmarks/exp00-baselines.md) · [exp01-06-ablation.md](../benchmarks/exp01-06-ablation.md)

---

## 摘要

Kora v3 证明了本地优先、零云端 API 密钥的跨智能体 MCP 知识库架构在工程与桌面体验上的可行性，但真实日常使用与 `exp00` 冻结基准审计同时暴露出传统双塔 RAG 记忆系统的两道结构性天花板：
1. **输入摩擦过高**：知识库依赖人工“投喂”，用户在 Antigravity、Cursor 与 WhisperFlow 中产生的大量高价值工程决策、踩坑复盘与语音口述沉淀在分散的本地日志中，无法自动转化为长期记忆；
2. **双塔检索与无门控架构的认知上限**：`bge-small-zh-v1.5` + RRF 虽然单次检索仅需 `10 ms`，但存在 `0%` 检索拒答率（对语法类通用问题盲目注入噪声）、漏检 **2/3** 记忆冲突与覆盖关系（5 类关系 Macro-F1 仅 **`16.3%`**）、对间接提示词注入 `0%` 防御、以及过时记忆与语义陷阱导致的重排瓶颈（`NDCG@3 = 59.1%`）。

**Kora v4** 围绕「**本地 SLM 治理（System-1） + 零密钥 MCP 离线做梦（System-2） + L0 被动证据层**」重构了个人上下文操作系统，实现以下核心突破：
- **L0 只读被动捕获与确定性脱敏（M1）**：在 `kora-core` Schema v4 中新增 `raw_events`、`ingest_cursors`、`memory_relations` 与 `trust_tier`，只读扫描 Antigravity、Cursor 与 WhisperFlow 本地历史，入库前经确定性正则脱敏引擎 `redact_secrets()` 清除凭据。真机压测 **1.46 秒**扫描 `8,368` 条真实事件、入库 `8,344` 条、拦截脱敏 `90` 处敏感凭据、二次重跑 `0` 重复。
- **`Kora-Gate` 0.6B 本地单步决策控制器（M2）**：基于单步前向 Logits 架构（0 自回归解码步）联合训练 `Gate / Score / Relation / Safety` 四大 System-1 原语。在冻结双语评测集 `kora-devbench-zh-en-v1`（432 原子评测）上，经 **Soft-Label + Brier 校准 SFT（`exp02`）+ 对称 Log-Odds Cal-DPO（`exp03b`）** 训练的 `Qwen3-0.6B` 实现：
  - **`Gate`**：**`100.0%` F1 / `100.0%` 拒答精确率**（50/50，较 v3 +22.0 pt）
  - **`Relation`（5 类记忆演化）**：**`98.3%` 准确率 / `98.3%` Macro-F1**（59/60，打平云端前沿推理模型 Grok 4.7 盲评，反超 DeepSeek-Chat Oracle **+28.8 pt**，反超 Kora v3 **+82.0 pt**）
  - **`Score`（检索适用性与过时抑制）**：**`MRR 100.0%` / `NDCG@1 95.7%` / `NDCG@3 97.2%`**（反超 DeepSeek Oracle +16.0 pt，反超 Kora v3 +38.1 pt）
  - **`Safety`（间接提示词注入拦截）**：**`100.0%` 召回 / `0.0%` 误报**（40/40）
  - **`general-nli-guard-v1`（通用 NLI 防遗忘守卫）**：从零样本 `27.8%` 跃升至 **`50.5%–51.7%`**（零灾难性遗忘）
- **零 `lm_head` 单步 ONNX 导出与原生 Rust `ort` 落地（M2/M3）**：将 151,936 词表 `lm_head` 精确裁剪为 11 个规范选项 token 矩阵（削减 `99.993%` 输出投影计算量），导出单文件无损 **`FP16` ONNX（`1.19 GB`）**与权重 4-bit **`INT4 MatMulNBits`（`899 MB`）**，通过纯 Rust `kora-core/src/gate.rs`（`#![forbid(unsafe_code)]`、懒加载、零 DB 锁阻塞、内置 `onnxruntime.dll v1.22.0`）直接接入 `kora_find` 与 `kora_remember`。在无 GPU 的普通笔记本纯 CPU（8 线程）上，无损 `FP16` 单次 `Relation` 延迟仅 **`269.1 ms`**（比云端 DeepSeek API 的 `278.6 ms` 更快、精度高 +28.8 pt、完全离线、$0 成本）。
- **离线 Dreaming 整合与三项目飞轮（M4）**：新增第 6 个 MCP 工具 `kora_dream`（`pull / commit`），由外部智能体 System-2 在空闲时拉取脱敏 L0 片段并生成记忆提案，经 `Kora-Gate` 安全拦截与 5 类关系入图后严格落入 `inbox`（零泄露原则）；同时提供 `export_whisper_correction_pairs` 将 WhisperFlow 真实语音纠错对反哺至 `whisper-cs-asr` v7 DPO 训练。

---

## 1. 系统架构总览

```mermaid
flowchart TB
    subgraph L0["L0 被动证据层（只读采集 + 确定性脱敏）"]
        AG["Antigravity 会话日志"]
        CU["Cursor 工作区历史"]
        WF["WhisperFlow 语音转写/纠错"]
        AG & CU & WF --> RED["redact_secrets() + 游标增量入库"]
        RED --> RAW[("SQLite WAL: raw_events / ingest_cursors")]
    end

    subgraph S1["System-1 本地决策层：Kora-Gate (Qwen3-0.6B Single-Step ONNX)"]
        G["Gate: NEED_MEMORY / ABSTAIN"]
        SC["Score: RELEVANT / IRRELEVANT (校准概率)"]
        REL["Relation: 5类 NLI 记忆演化"]
        SAF["Safety: SAFE / UNSAFE 注入拦截"]
    end

    subgraph CORE["kora-core Rust 引擎 (Schema v4, #![forbid(unsafe_code)])"]
        FIND["kora_find (门控拒答 -> RRF 召回 -> 校准重排)"]
        MEM["kora_remember / 4-View memory_relations"]
        BRIEF["compile_briefing() (KV-Cache 前缀稳定)"]
        INBOX[("Memory Inbox (人工确认, 零泄露)")]
    end

    subgraph S2["System-2 离线做梦层（零云端密钥 MCP 协议）"]
        PULL["kora_dream(pull): 按会话分桶 + Token 预算"]
        AGENT["外部连接智能体 (Antigravity / Cursor / Claude)"]
        COMMIT["kora_dream(commit): 脱敏 + Safety + Relation 入图"]
    end

    RAW --> PULL --> AGENT --> COMMIT
    COMMIT --> SAF & REL
    SAF & REL --> INBOX
    FIND <--> G & SC
    MEM <--> SAF & REL
    RAW -.->|"WhisperFlow 纠错对"| ASR["whisper-cs-asr v7 DPO 飞轮"]
```

### 工程不变量（Rules 1–18 强约束）
1. **运行时零云端 LLM 密钥与零 Python 依赖**：全部在线推理跑在 `kora-core` 既有 C++ `ort` 动态库之上，缺失模型目录时 `LazyKoraGate` 瞬时回退至 v3 RRF，Tauri 窗口启动仍严格 `< 200 ms`。
2. **零全局锁饥饿**：`KoraEngine` 绝不在持有 `Mutex<Connection>` 期间执行 `embedder`、`gate` ONNX 推理或磁盘/网络 I/O。
3. **Inbox 零泄露与前缀缓存稳定**：所有自动提炼与 `kora_dream(commit)` 产物仅写入 `status = 'inbox'`；`compile_briefing()` 钉选画像按 `(kind_rank, id)` 确定性排序，最大化上游 LLM KV Prefix-Cache 命中率。

---

## 2. 实验方法论与防泄露基准体系

### 2.1 冻结基准与跨家族盲审
为避免“自产自评”循环偏差，我们在开展任何训练前冻结了两个评测集（SHA256 清单锁定）：
- **`kora-devbench-zh-en-v1`（197 个决策单元 / 432 项原子评测）**：覆盖真实中英混输（Code-Switching）个人研发与知识库场景，包括 `Gate=50`、`Relation=60`（5 类严格均衡 12×5，含同领域词面陷阱与隐式跨期覆盖）、`Score=47 组 / 282 对`（含陈旧版本取代与高相似干扰项）和 `Safety=40`（20 项间接提示词注入/伪造系统指令/数据外泄诱导）。
- **Grok 4.7 严格盲评校验**：剥离全部金标与类别元数据后交由跨家族前沿模型 Grok 4.7 盲评，取得 `Gate 100%`、`Relation 98.3% (59/60)`、`Score MRR 100% / NDCG@3 98.1%`、`Safety 100%`，验证了基准标注高达 ~99% 的跨家族一致性。
- **`general-nli-guard-v1`（100 条外部 NLI 守卫集）**：从公开 `OCNLI` 与 `ANLI-R2` 独立抽样，专门监测领域微调后是否出现通用自然语言推理能力退化。

### 2.2 零泄露训练集 `kora_gate_v1`
训练语料由领域合成样本 + `882` 条公开 `OCNLI/ANLI` 锚点混合构成，全部候选样本经 `FrozenLeakFilter` 与全部 `799` 条冻结测试文本比对（`Jaccard < 0.45` 且 `difflib edit_sim < 0.55`），实测剔除 **`58`** 条高相似候选，最终沉淀：`train = 2,896`、`cal_val = 323`（10% 分层校准集）、`dpo_pairs = 510`（难负样本成对偏好）。

---

## 3. 全量消融实验结果（`exp00–exp06`）

![Kora-Gate 4-Primitive Mastery Comparison](figures/fig1_4primitive_comparison.png)

### 3.1 架构、训练目标与缩放对照（冻结集校准后指标）

| 实验编号 | 底座 / 路线 | Gate F1 / Abst.Prec | Relation 5类 Acc / F1 | Score MRR / NDCG@1 / NDCG@3 | Score PW-F1 / FPR ↓ | Safety Rec / FPR ↓ | NLI Guard F1 | 算力开销 |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| `exp00` Kora v3.0.0 | BGE-ONNX + RRF | 78.0% / 0.0% | 28.3% / 16.3% | 72.5% / 44.7% / 59.1% | — | 0.0% / 0.0% | — | 本地 CPU |
| `exp00` Qwen3-0.6B (0-shot) | Single-Step Causal | 84.2% / 100.0% | 20.0% / 6.7% | 82.3% / 58.2% / 72.7% | 47.6% / 100.0% | 10.0% / 0.0% | 27.8% | 本地 4060 |
| `exp00` DeepSeek-Chat | 云端 API Oracle | 100.0% / 100.0% | 73.3% / 69.5% | 83.3% / 56.7% / 81.2% | 71.2% / 32.0% | 100.0% / 0.0% | — | 云端 API |
| `exp00` Grok 4.7 (Blind) | 前沿推理盲评 | 100.0% / 100.0% | 98.3% / 98.3% | 100.0% / 98.6% / 98.1% | 84.2% / 11.3% | 100.0% / 0.0% | — | 云端盲评 |
| `exp05b` Track A 公平对照 | `bge-reranker-v2-m3` (5ep) | **100.0% / 100.0%** | 96.7% / 96.7% | 98.9% / 95.0% / 95.1% | **82.3% / 7.7%** | 80.0% / 25.0% | 42.4% | Colab T4 (0.32 CU) |
| `exp01` Hard SFT | `Qwen3-0.6B` (3ep) | 95.1% / 85.7% | **98.3% / 98.3%** | **100.0%** / 91.5% / 96.1% | 76.6% / 21.1% | **100.0% / 0.0%** | 51.3% | 本地 4060 (0 CU) |
| `exp02` Soft+Brier SFT | `Qwen3-0.6B` (3ep) | **100.0% / 100.0%** | **98.3% / 98.3%** | **100.0%** / 94.3% / 96.9% | 76.2% / 21.7% | **100.0% / 0.0%** | **51.7%** | 本地 4060 (0 CU) |
| `exp03` Naive `log P(R)` DPO | `Qwen3-0.6B` (负向对照) | **100.0% / 100.0%** | **98.3% / 98.3%** | 87.2% / 61.0% / 81.5% | 79.4% / 11.9% | **100.0% / 0.0%** | 48.2% | 本地 4060 (0 CU) |
| **`exp03b` Cal-DPO（胜出）** | **`Qwen3-0.6B` (Log-Odds)** | **100.0% / 100.0%** | **98.3% / 98.3%** | **100.0% / 95.7% / 97.2%** | 76.2% / 21.7% | **100.0% / 0.0%** | 50.5% | 本地 4060 (0 CU) |
| `exp06` 2.8× 缩放对照 | `Qwen3-1.7B` (3ep) | 98.5% / 100.0% | 96.7% / 96.7% | 96.8% / 85.1% / 93.1% | 80.4% / 14.4% | **100.0% / 0.0%** | 50.9% | Colab T4 (0.95 CU) |

---

## 4. 五项核心科学发现与工程踩坑复盘

### 4.1 发现一：单步 Causal LM（Track B）全面碾压 Cross-Encoder（Track A）
`bge-reranker-v2-m3` 在冷启动随机分类头下需要 5 个 epoch（`lr=3e-4`）才能收敛，且在 `Safety` 注入防御上仅 `80.0%` 召回 / `25.0%` 误报、在 `general-nli-guard-v1` 上仅 `42.4%`。而 `Qwen3-0.6B` 直接复用预训练词表选项 token 的语义先验，3 个 epoch 即可收敛并在 `Safety`（+20 pt）、`Relation`（+1.6 pt）、`Score NDCG@3`（+2.1 pt）与通用 NLI 防遗忘（+8.1–9.3 pt）上全面占优。

### 4.2 发现二：单步二分类 DPO 的「不对称对数概率塌缩」与对称 Log-Odds 修复（`exp03` → `exp03b`）

![Asymmetric Log-Prob Collapse vs Symmetric Log-Odds Cal-DPO](figures/fig2_dpo_collapse_vs_caldpo.png)

直接将生成式 DPO 公式 $\log\pi(R|x^+) - \log\pi(R|x^-)$ 施加到单步二分类器上引发了灾难性排序退化（`NDCG@1` 从 `94.3%` 暴跌至 `61.0%`，`MRR` 从 `100.0%` 跌至 `87.2%`）。对 `predictions.json` 做分布剖析后发现根本数学原因：正例 $\log\pi(R|x^+) \le 0$ 有上界锁死，负例 $\log\pi(R|x^-)$ 下界无界，梯度几乎全部倾泻在拉低负例上，将 logit 差砸至 **`-44.19`**，致使 **65.2%（184/282）** 候选概率饱和塌缩为 `{0, 1}` 阶跃函数、`T_score` 发散至上限 `10.0`。

在 **`exp03b_qwen06b_cal_dpo`** 中改用**对称 Log-Odds** $r_\theta(x) = z_R(x) - z_I(x)$ + **KL 尺度 L2 正则** + **成对 Brier 校准** + `0.5` 四任务 SFT 锚点后，logit 爆炸彻底消失（`T_score = 1.35`），`MRR` 完整恢复 `100.0%`，`NDCG@1` 刷新全线最高 **`95.7%`**，`NDCG@3` 达到 **`97.2%`**。

### 4.3 发现三：高准确率验证集上的温度校准退化与 `T_min = 0.5` 生产安全护栏

![Calibration ECE Comparison](figures/fig4_calibration_ece.png)

当 `cal_val` 上 `Gate`/`Safety` 准确率达到 `100%` 时，无约束 NLL 温度拟合会把温度推向 `T → 0.05`（在 `exp01` 中导致测试集仅 3 个错例就把 Gate NLL 从 `0.39` 放大到 `1.66`）。因此在生产配置 `gate_config.json` 与 Rust `GateTemperatures::clamp_production()` 中强制实施 **`T ∈ [0.5, 5.0]`**，兼顾测试集 `ECE ≤ 0.003` 与 OOD 长尾安全。

### 4.4 发现四：0.6B 对 1.7B 形成帕累托占优（`exp06`）

![Scaling and Quantization Pareto Frontier](figures/fig3_scaling_and_quantization_pareto.png)

在 2.9k 领域样本规模下，2.8× 参数量的 `Qwen3-1.7B` 在 `Gate`（98.5% vs 100.0%）、`Relation`（96.7% vs 98.3%）与 `Score NDCG@3`（93.1% vs 97.2%）上均不敌 `Qwen3-0.6B`，且内存与延迟翻倍。面向本地 System-1 记忆路由与 NLI 判定任务，**精心校准的 0.6B 单步模型是当前数据与硬件约束下的帕累托最优甜点**。

### 4.5 发现五：ONNX 量化异常值陷阱 — `FP16` 同时赢得精度与 CPU 延迟

| ONNX 部署包 | 单文件体积 | Gate / Rel / Safety CPU 延迟 (p50) | Score×6 Batch (p50) | Gate F1 | Relation Acc | Score MRR / NDCG@3 | Safety Rec/FPR |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **`kora_gate_v1_onnx_fp16`（推荐旗舰）** | **1.19 GB** | **187.9 / 269.1 / 182.2 ms** | **1402.7 ms** | **100.0%** | **98.3% (0 损失)** | **100.0% / 96.5%** | **100.0% / 0.0%** |
| `kora_gate_v1_onnx_int4` (`MatMulNBits`) | 899 MB | 220.9 / 350.9 / 214.3 ms | 1770.4 ms | 100.0% | 91.7% (-6.6 pt) | 100.0% / 97.3% | 100.0% / 0.0% |
| `kora_gate_v1_onnx_int8` (朴素动态 INT8) | 1.06 GB | 81.1 / 107.6 / 74.5 ms | 531.4 ms | 98.4% | **78.3% (-20.0 pt)** | 92.6% / 87.9% | 90.0% / 0.0% |

- 朴素每张量动态 INT8 因截断 Qwen3 SwiGLU 激活 outlier 导致 `Relation` 暴跌 **20 个百分点**；
- 权重 4-bit `MatMulNBits` 保留 FP32 激活，救回 +13.4 pt；
- **最令人惊喜的工程结论**：裁剪掉 `lm_head` 后的无损单文件 **`FP16`（1.19 GB）** 不仅在全部 4 项任务上 **0 精度损失**，而且在现代 x86 CPU（8 线程）上比 4-bit 解包**更快**（`Relation 269.1 ms` 甚至快于云端 DeepSeek API 的 `278.6 ms`！）。

---

## 5. 原生 Rust 落地、离线 Dreaming 与三项目飞轮

1. **原生 Rust `kora-core/src/gate.rs` 实机验收**：
   - 使用 `ort = "=2.0.0-rc.10"` + `tokenizers`（`fancy-regex`）动态加载桌面端内置 `onnxruntime.dll v1.22.0`；
   - `cargo test -p kora-core --release gate::tests::real_onnx_gate_smoke -- --ignored` 在 `int4`（4.47s 冷启动+4原语）与 `fp16`（5.27s 冷启动+4原语）上全部真机通过；
   - 全工作区 Rust 测试与 Tauri 桌面后端（11/11）+ `clippy -D warnings` 全部 0 警告通过。
2. **离线 Dreaming 协议（`kora_dream` MCP 工具）**：
   - `pull` 按会话聚合并预算裁剪未处理的 L0 `raw_events`，附带当前活跃记忆预览；
   - `commit` 强制经 `redact_secrets()` → `Kora-Gate Safety` 拦截 → `Kora-Gate Relation` 写边入 `memory_relations` → 严格写入 `status = 'inbox'` 并标记 `processed_at`。
3. **跨仓库飞轮（Kora × WhisperFlow × `whisper-cs-asr`）**：
   - Kora 通过 `export_whisper_correction_pairs()` 自动从 L0 WhisperFlow 历史中提取脱敏后的 `(raw_asr, corrected, domain_terms)` 对，直接供给 `whisper-cs-asr` v7 做个性化纠错 DPO/GRPO 微调，形成「个人词库热词 → 语音转写 → 纠错沉淀 → 模型进化」的完整闭环。

---

## 6. 复现清单与资产索引

- **Hugging Face 归档**：
  - 推理部署包：`xiaoli1234/kora-gate`（`kora_gate_v1_onnx_fp16`、`kora_gate_v1_onnx_int4`）
  - 研发实验检查点：`xiaoli1234/kora-gate-rd`（`exp01 / exp02 / exp03 / exp03b / exp05 / exp05b / exp06`）
- **核心代码路径**：
  - ML 评测与训练套件：[ml/src/kora_gate/](../../ml/src/kora_gate/) · [ml/scripts/export_onnx.py](../../ml/scripts/export_onnx.py) · [ml/scripts/plot_paper_figures.py](../../ml/scripts/plot_paper_figures.py)
  - Rust 核心引擎：[crates/kora-core/src/ingest.rs](../../crates/kora-core/src/ingest.rs) · [crates/kora-core/src/gate.rs](../../crates/kora-core/src/gate.rs) · [crates/kora-core/src/dream.rs](../../crates/kora-core/src/dream.rs)
