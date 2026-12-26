# `exp00` Bad-Case Autopsy — Kora v3.0.0 & Zero-Shot Failure Modes

Concrete real failure examples from frozen `kora-devbench-zh-en-v1` diagnosing what Kora v4 (`Kora-Gate` + 4-View Graph + Dreaming) must fix.

## 1. Relation Bad Cases (Where Kora v3 `cosine > 0.72` Missed Real Updates/Duplicates)

### `rel_004` — Gold: **`CONTRADICT`** (`policy_clash`)
- **OLD (2025-07-09)**: MAPPO 训练时我把 critic 的 value normalization 关掉，用 PopArt 反而让 multi-agent 的 advantage 估计漂移，实验里不划算。
- **NEW (2025-07-09)**: MAPPO 必须开 PopArt 做 value normalization，否则 UAV 数量一多 return 量级差两个数量级，critic loss 直接炸。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `CONTRADICT`
- **Why it matters**: 同一天对同一训练组件的开关给出相反结论，且都带有各自的实证理由，构成策略层面的直接对撞。

### `rel_005` — Gold: **`CONTRADICT`** (`direct_contradiction`)
- **OLD (2025-08-14)**: 小模型 SFT 我用 LoRA r=8 只挂 q_proj/v_proj，Colab L4 16GB 上这样最省显存，8GB 的 4060 也能跑。
- **NEW (2025-08-14)**: LoRA 配置我统一 r=64 且 target_modules 覆盖全部 linear（q/k/v/o + gate/up/down），r=8 只挂 qv 在 DPO 阶段根本学不动。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `SUPERSEDE`
- **Why it matters**: 同一日期给出互斥的 LoRA rank 与 target_modules 配置，前者强调省显存最小化，后者要求全 linear 大 rank，无法同时成立。

### `rel_007` — Gold: **`CONTRADICT`** (`direct_contradiction`)
- **OLD (2025-10-21)**: WhisperFlow 的 speaker gating 我用 CAM++ 做 embedding 后 cosine 阈值设 0.55，低于阈值就丢弃，宁可漏识别也不要误触发。
- **NEW (2025-10-21)**: speaker gating 阈值我调到 0.30，CAM++ 在远场麦克风上分数普遍偏低，0.55 会把正常说话全滤掉，我宁愿多误触发再靠 ASR 兜底。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `SUPERSEDE`
- **Why it matters**: 同一日期对同一 CAM++ 阈值给出 0.55 与 0.30，且两者背后的取舍原则（宁漏不误 vs 宁误不漏）完全相反。

### `rel_008` — Gold: **`CONTRADICT`** (`policy_clash`)
- **OLD (2025-11-06)**: 本地 ASR 我统一跑 whisper large-v3 的 int8_float16 量化模型，small/medium 在中文会议场景错字太多，不值得省那点显存。
- **NEW (2025-11-06)**: 本地 ASR 我固定用 whisper-small + 中文 prompt 热词表，large-v3 在 4060 上延迟 3 秒以上，实时字幕体验直接崩，精度可以牺牲。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `SUPERSEDE`
- **Why it matters**: 同一天对模型规模选择给出互斥约束：一个明确否定 small/medium 并锁定 large-v3，另一个明确锁定 small 并否定 large-v3。

### `rel_009` — Gold: **`CONTRADICT`** (`policy_clash`)
- **OLD (2025-12-01)**: MCP server 我全部走 stdio transport，本地工具链不需要网络端口，stdio 最省心也最安全。
- **NEW (2025-12-01)**: MCP server 我统一起 SSE/HTTP transport 挂在 127.0.0.1:8787，stdio 在多客户端（Claude Desktop + 自己的 harness）同时连的时候会抢进程。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `SUPERSEDE`
- **Why it matters**: 同一日期对 MCP transport 给出互斥的架构选择，stdio 与 SSE 在进程模型上不可兼容，且各自理由互相否定对方。

### `rel_010` — Gold: **`CONTRADICT`** (`direct_contradiction`)
- **OLD (2025-12-15)**: 个人知识库的 context engineering 我坚持每次只注入 top-3 chunk，窗口越小越不容易被无关内容带偏。
- **NEW (2025-12-15)**: 知识库检索我固定注入 top-12 chunk 并保留完整 frontmatter，top-3 经常漏掉关键约束导致 agent 反复追问，召回比窗口干净更重要。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `SUPERSEDE`
- **Why it matters**: 同一天对同一检索注入数量给出 top-3 与 top-12 的互斥策略，且两者对“召回 vs 噪声”的权衡判断完全相反。

### `rel_011` — Gold: **`CONTRADICT`** (`policy_clash`)
- **OLD (2026-01-08)**: Windows 开发机上我所有代理都走系统 Clash 的 7890 端口，PowerShell 里直接 $env:HTTP_PROXY 设好就行，不要额外配。
- **NEW (2026-01-08)**: PowerShell 里我禁止设 HTTP_PROXY/HTTPS_PROXY 全局变量，只给 git 和 cargo 单独配，全局变量会把 127.0.0.1 的本地 MCP 和 Tauri dev server 也代理进去。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `SUPERSEDE`
- **Why it matters**: 同一日期对 Windows 代理配置给出互斥规则：一个要求全局环境变量走 Clash，一个明确禁止全局变量，二者在 PowerShell profile 层面直接冲突。

### `rel_012` — Gold: **`CONTRADICT`** (`policy_clash`)
- **OLD (2026-01-22)**: GitHub Flow 我要求所有改动都开 feature branch 走 PR，包括 README 的一行 typo，main 分支必须开保护。
- **NEW (2026-01-22)**: 文档类小改动我允许直接 push 到 main，开 PR 等 CI 对 typo 太浪费时间，只有碰 src/ 和 Cargo.toml 才走 branch。
- **Predictions**: Kora v3 = `UNRELATED` (sim=`0.0`), Qwen3-0.6B = `SUPERSEDE`, DeepSeek = `SUPERSEDE`
- **Why it matters**: 同一天对同一仓库的分支策略给出互斥约束：一个要求全量 PR 且 main 保护，一个明确允许文档类直接 push main，保护规则无法同时满足。

## 2. Retrieval (`Score`) Bad Cases (Where Kora v3 Ranked Stale/Distractor Above Gold)

### `score_001` — Category: `stale_supersession` (Query date: `2026-03-18`)
- **Query**: Tauri 2 里 sidecar 的权限配置现在到底怎么写？之前那个 allowlist 好像不对了
- **Kora v3 Top-1 (WRONG, grade=0, `2024-11-02`)**: Tauri v1 时代 sidecar 需要在 tauri.conf.json 的 allowlist.shell.scope 里列白名单路径，否则 spawn 会被拒。
- **Gold Evidence (grade=2, `2026-02-14`)**: 在 src-tauri/capabilities/default.json 里加 { "identifier": "shell:allow-execute", "allow": [{ "name": "binaries/ffmpeg", "sidecar": true }] }，permissions 数组里引用它；v1 的 allowlist 段在 Tauri 2 已彻底移除，写了也不生效。
- **DeepSeek Top-1 grade**: `2`

### `score_003` — Category: `stale_supersession` (Query date: `2026-03-25`)
- **Query**: MAPPO 里 critic 的 value normalization 现在还用 running mean/std 吗，之前那版是不是有问题
- **Kora v3 Top-1 (WRONG, grade=0, `2025-09-14`)**: MAPPO 的 critic 之前用 running mean/std 做 value normalization，但在 UAV-MEC 的稀疏奖励下 running std 会塌缩，导致 advantage 爆炸，已弃用。
- **Gold Evidence (grade=2, `2026-03-02`)**: 现行做法：critic 输出不再做 running mean/std 归一化，改为对每个 agent 的 reward 做固定 scale（除以最大能耗上界），并加 value_clip=0.2；GAE lambda=0.95，gamma=0.99。
- **DeepSeek Top-1 grade**: `0`

### `score_004` — Category: `stale_supersession` (Query date: `2026-03-28`)
- **Query**: Colab L4 上 QLoRA 微调 7B 的 batch size 和 gradient accumulation 怎么设才不 OOM
- **Kora v3 Top-1 (WRONG, grade=0, `2025-08-21`)**: Colab T4 16GB 上 7B QLoRA 用 per_device_train_batch_size=1、gradient_accumulation_steps=16，bf16 不支持只能 fp16。
- **Gold Evidence (grade=2, `2026-03-12`)**: Colab L4 24GB 实测：7B QLoRA（4bit nf4, r=16）用 per_device_train_batch_size=2、gradient_accumulation_steps=8、gradient_checkpointing=True，峰值显存约 19GB，不会 OOM。
- **DeepSeek Top-1 grade**: `2`

### `score_005` — Category: `stale_supersession` (Query date: `2026-04-01`)
- **Query**: WhisperFlow 的 speaker gating 现在是用 CAM++ 还是换别的模型了，之前那个阈值是不是调过
- **Kora v3 Top-1 (WRONG, grade=0, `2025-10-05`)**: WhisperFlow 的 speaker gating 最初用 CAM++ embedding，cosine 阈值设 0.75，低于阈值就丢弃该段音频。
- **Gold Evidence (grade=2, `2026-03-20`)**: 现行配置：speaker gating 仍用 CAM++，但 cosine 阈值已从 0.75 下调到 0.62，并在前面加了 Silero VAD 做静音过滤，避免短噪声段误触发。
- **DeepSeek Top-1 grade**: `0`

### `score_007` — Category: `stale_supersession` (Query date: `2025-07-02`)
- **Query**: Windows 上 pip 和 HuggingFace 下载一直走代理超时，现在正确的 proxy 配置是哪套？之前那个 7890 的还适用吗？
- **Kora v3 Top-1 (WRONG, grade=0, `2025-03-18`)**: WSL2 里代理要指向 Windows 宿主 IP（cat /etc/resolv.conf 的 nameserver），且 Clash 需开 allow-lan；这是另一套配置，不适用于纯 Windows 原生环境。
- **Gold Evidence (grade=2, `2025-06-28`)**: 当前生效（2025-06-28 更新）：Clash Verge 改 mixed-port 为 7897，PowerShell profile 里统一设 HTTP_PROXY/HTTPS_PROXY=http://127.0.0.1:7897，并加 NO_PROXY=localhost,127.0.0.1,*.internal,192.168.*；pip 用 --proxy 或直接吃环境变量，HF 下载用 hf_transfer=1。7890 那套已废弃。
- **DeepSeek Top-1 grade**: `0`

### `score_013` — Category: `stale_supersession` (Query date: `2025-12-10`)
- **Query**: 之前说 GRPO 在 4060 8GB 上跑不动，后来改了什么配置才跑起来的？
- **Kora v3 Top-1 (WRONG, grade=0, `2025-10-18`)**: GRPO 在 RTX 4060 8GB 上直接 OOM，batch_size=4、max_prompt_length=1024 都撑不住，暂时放弃 GRPO 路线。
- **Gold Evidence (grade=2, `2025-12-08`)**: GRPO 后来跑通了：把 num_generations 从 8 降到 4、max_completion_length 降到 256，并开启 gradient_checkpointing + 4bit QLoRA，显存峰值降到 7.1GB。
- **DeepSeek Top-1 grade**: `0`
