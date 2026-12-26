# Kora v3 — 架构、交互与视觉升级总纲（RFC & 执行蓝图）

> **版本目标**：`Kora v3.0.0`（个人上下文操作系统 · Personal Context OS）  
> **定位一句话**：你的本地知识库与长期记忆中枢，任何 AI 助手接入即可懂你，却绝不打扰你。  
> **设计基调**：Apple Human Interface Guidelines（克制、通透、内容优先、渐进披露）  
> **协同生态**：与 `WhisperFlow`（系统级语音输入伴侣）及 `whisper-cs-asr` v6.0（本地双档语音引擎）无感共享单 GPU 实例  
> **工作流分工**：**首席架构师 & 设计师（Antigravity）**负责产品架构、视觉与前端精修、代码审查与验收；**后端工程执行（Cursor CLI · `grok-4.7` xhigh）**负责分片落地 Rust 核心、MCP 协议、HTTP 代理与自动化测试。

---

## 1. 产品原则与 v3 核心变革

### 1.1 我们到底在做什么（与必须守住的边界）
Kora 是属于**人**（而不是某个代码仓库）的离线知识与记忆中枢，分为清晰的三层，对用户使用完全自然的人话呈现：

| 层级 | 用户心智名称 | 存放内容 | Agent 读取方式 |
| :--- | :--- | :--- | :--- |
| **L1** | **笔记与资料库** | 论文、文档、网页剪藏、语音转写、实验记录 | **按需检索**（容量无限，绝不塞爆对话） |
| **L2a** | **常驻画像（已钉选）** | 你是谁、核心沟通偏好、跨项目的最高准则（5–15 条） | 每次会话**自动带入**（极短、高信噪比） |
| **L2b** | **领域经验（按空间）** | 你在科研、工程或使用 AI 过程中沉淀的方法论与规则 | **按当前领域/话题按需召回**，避免跨项目污染 |
| **L3** | **知识图谱与术语表** | 笔记、双链、标签与记忆自动织成的语义网络 | 驱动关联发现与本地语音识别专业词提准 |

### 1.2 v0.6.0 → v3.0.0 的四大跃迁
1. **Apple 级静谧视觉与交互重塑**：清除所有“开发者后台感”（零代码变量名、零重复筛选条、零多余刷新按钮、零刺眼进度条、零重复 Briefing 占屏），引入 Apple 风格沉浸式窗口、4+2 极简导航与可反复重开的「使用引导」。
2. **MCP v3 大胆重构（9 变 5）**：淘汰繁琐零碎的旧工具面，重写为 **5 个高内聚、零心智负担的直觉工具**，把冲突检测、重要度估算、多通道检索和图谱扩展全部收进后端黑盒。
3. **检索与记忆内核升级**：标题层级感知分块、单次向量计算跨笔记+记忆统一检索、双向链接（Backlinks）、离线非破坏性 `[[双链]]` 建议、笔记内一键摘录记忆。
4. **WhisperFlow + `whisper-cs-asr` v6 无感共享协同**：默认对齐 `:18000` 共享单实例（零 8 GB 显存双加载）、支持原位热切 `v5 Fast / v6 Pro`、上下文感知 `hotwords + prompt` 双通道词表、CAM++ 声纹注册与诊断、语音原文保真与纠错回流飞轮。

---

## 2. Apple 风格视觉系统与信息架构（设计师主导）

### 2.1 视觉设计语言（Design Tokens）
严格遵循 Apple HIG 的 **Deference（内容优先）/ Clarity（清晰）/ Depth（克制层次）**：

- **色彩体系（克制中性 + 低噪强调）**：
  - **浅色模式（Light）**：
    - 主画布：`#FFFFFF`（写作与阅读区纯白通透）
    - 次级表面/列表：`#FBFBFD`
    - 侧边栏：`#F5F5F7`（macOS Finder / Notes 柔和灰白）
    - 1px 细线：`rgba(0, 0, 0, 0.07)`
    - 主文字：`#1D1D1F` ｜ 次文字：`#6E6E73` ｜ 弱提示：`#86868B`
    - 强调色（默认 Apple Blue）：`#007AFF`（可选系统点缀：蓝 / 石墨 `#3A3A3C` / 翠绿 `#28A745` / 暖琥珀 `#D97706`）
  - **深色模式（Dark）**：
    - 主画布：`#1C1C1E`（macOS Sequoia 深石墨，非刺眼纯黑）
    - 次级表面/卡片：`#242426`
    - 侧边栏：`#252528`
    - 1px 细线：`rgba(255, 255, 255, 0.09)`
    - 主文字：`#F5F5F7` ｜ 次文字：`#98989D` ｜ 弱提示：`#636366`
    - 强调色：`#0A84FF`
- **窗口融合（Windows 11 沉浸式标题栏）**：
  - 告别刺眼的系统默认黑框标题栏。通过 Tauri 2 配置自定义极简顶栏（高度 `36px`，与侧栏/画布同色无缝衔接，`data-tauri-drag-region` 支持拖拽与双击最大化，右侧克制的最小化/最大化/关闭控件，暗/亮模式自动同步）。
- **排版与间距**：
  - 字体栈：`-apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", "PingFang SC", "Microsoft YaHei UI", sans-serif`
  - 严格限制单屏视觉元素层级：页面主标题 `22px–24px` semibold；卡片正文 `14.5px` line-height `1.65`（永远作为视觉主角）；元信息 `12px` 次文字单行静默呈现。
- **动态反馈与渐进披露**：
  - 卡片操作按钮（钉选、编辑、替换、删除）默认隐藏或极弱化，**悬停/键盘聚焦时平滑渐显**（`opacity 150ms ease`）。
  - 取消所有手动「刷新」按钮，依赖后台轻量 `state_fingerprint` 静默同步（仅在同步中显示极细微状态指示）。

### 2.2 信息架构：4+2 极简导航
左侧边栏（固定 `228px`，清爽留白）：

1. **顶部**：极简 Kora 标志 + `搜索  Ctrl K` 触发条（Spotlight 级全局面板：搜笔记、搜记忆、快速新建、切换空间、打开引导）。
2. **4 个核心工作区**：
   - **笔记**（数量）
   - **记忆**（有待确认建议时右侧显示圆润数字红/蓝点，无待确认项时安静显示总数）
   - **图谱**
   - **语音**（右侧极小状态圆点指示本地语音引擎在线状态）
3. **空间列表（唯一空间筛选源）**：
   - `全部空间`、`默认`（替代生硬的 `general` 展示名，底层 ID 仍兼容 `general`）及用户自定义空间，支持右键/快捷新建。
   - **硬性规定**：右侧主视图内**不再重复渲染**空间筛选条！
4. **底部工具栏（去掉路径与版本号噪音）**：
   - `使用引导`（随时可重开的交互式引导中心）
   - `设置`
   - 外观切换图标按钮（浅色/深色）

### 2.3 五大核心界面的极简体验标准

#### A. 笔记（Apple Notes 三栏体验）
- **左栏（列表 `268px`）**：轻量搜索框 + `+` 快捷菜单（新建笔记 / 导入文件或文件夹 / 剪藏网页）。每条列表项仅展示标题、日期、一句话摘要与空间微标。
- **右栏（纯净画布）**：
  - 自动防抖保存（输入停顿 `800ms` 自动落盘，右上角仅显示轻柔的「已保存」微字，不再逼用户按 `Ctrl+S`）。
  - 顶栏极简分段控件：`编辑 | 分栏 | 阅读`，加一个轻量 `⋯` 更多菜单（**摘录为记忆**、查看反向链接、导出/删除）。
  - **非破坏性双链建议**：底栏或气泡轻提示“检测到 2 个已有词条可建立关联”，点一下自动加 `[[...]]`，不改原意、零幻觉。
  - **语音笔记专属条**：若该笔记来自语音转写且用户修改了正文，顶部出现安静的轻条：“已修正转写内容 · [保存并帮助语音模型变得更准]”，一键回流 `/v1/feedback`。

#### B. 记忆（统一收件箱 + 长期记忆，彻底重写）
- **彻底清除的噪音**：
  - 删除 `kora_propose_memory` / `kora_read_note` / `kora_recall_memory` / `Briefing` / `cursor-grok-4.6` / `preference` 等一切内部标识符；
  - 删除首屏占位的重复「智能体 Briefing」预览卡（改为右上角安静的 **「预览 AI 视角」** 按钮，点开弹窗查看和复制）；
  - 删除刺眼的 100% 宽度进度条（改为元信息行里克制的文字：`常驻` 或 `近期常用 · 4 次`）；
  - 删除「刷新」按钮和重复空间筛选胶囊。
- **统一布局**：
  1. **顶栏**：标题「记忆」（若选中了某空间则显示 `记忆 · uav-mec-rl`）+ 右侧轻量操作：`预览 AI 视角`、`历史版本` 开关、`+ 添加记忆`。
  2. **待你确认区（仅当收件箱非空时自动浮出）**：
     - 柔和微暖底色卡片，标题「待确认的新记忆 (N)」。
     - 每条卡片支持直接行内微调文字、点击来源笔记**真实标题**（而非 UUID）跳转查看。
     - 若后端检出语义冲突，以清晰的 **旧记忆（删除线）→ 新记忆（高亮）** Diff 展示，主按钮直接为 **「替换旧记忆」**，次按钮为 **「保留为新记忆」 / 「忽略」**。
  3. **常驻画像（已钉选）**：永远带给 AI 助手的核心卡片；无内容时仅显示一行克制的占位提示（点击即可添加）。
  4. **领域经验（活跃记忆）**：清爽的单列卡片流。正文居中突出；底部一行安静元信息（`偏好 · 默认空间 · 使用 4 次`）；悬停时右侧浮出轻量图标操作（钉选 / 编辑 / 替换 / 删除）。
- **彻底本地化的分类与来源文案**：
  - `profile` → `个人画像` ｜ `preference` → `偏好习惯` ｜ `principle` → `核心原则` ｜ `conclusion` → `经验结论` ｜ `fact` → `关键事实`
  - `general`（展示层）→ `默认空间`
  - `source_agent` 仅作为悬停提示或极弱元信息：`手动添加` / `来自 AI 助手` / `来自语音`

#### C. 语音（轻巧专注的录音台 + 共享状态胶囊）
- **顶部极简状态胶囊**：
  - 一眼看清：`已共享 WhisperFlow · v6 Pro · 2.0 GB`（或 `独立运行 · v5 Fast` / `语音引擎未连接 · [启动]`）。
  - 下拉或分段按钮一键原位切换 `v5 极速` ↔ `v6 高精度`（调用 `/v1/models/switch`，零双倍显存峰值，切换中显示平滑加载态）。
- **核心操作区**：
  - 模式切换：`实时口述` / `导入音频`（支持拖入 `.m4a / .wav / .mp3 / .webm / .flac`）。
  - 简洁选项行：目标空间 + 声纹选择下拉（内置 **「+ 录制我的声纹」** 3–5 秒引导弹窗）+ 降噪模式（选了声纹自动建议 `频谱降噪`）。
  - 隐藏原始术语表大黑框：默认折叠为一行可展开的「已注入 28 个当前领域词条（展开查看）」，不再占半个屏幕。
  - **转写后诊断与闭环**：若开启声纹门控，以一行温和提示展示 `已保留 12 段本人语音 · 过滤 4 段旁人干扰`；转写正文支持微调，点击「存入笔记」同时保存 `asr_raw` 原文锚点，若用户有改字，自动提供勾选「同步纠错以持续优化个人语音识别」。

#### D. 使用引导中心（可反复回看的 Apple 风格引导）
- 从侧边栏左下角随时打开，不再只在首次启动时一闪而过。
- 分为 4 个短小精悍、图文明快的章节卡片（全部说人话，无代码变量）：
  1. **认识 Kora**：笔记（查资料）、记忆（AI 懂你）、语音（随口记）30 秒看懂。
  2. **导入你的第一批资料**：一键选文件夹（Obsidian / Markdown / PDF）或剪藏网页。
  3. **一键连接你的 AI 助手**：自动扫描本机 Cursor / Claude Desktop / Claude Code / Windsurf / Antigravity，点一下即同步完成 MCP + Skill 装配，零手改 JSON。
  4. **语音与 WhisperFlow 协同**：自动发现已运行的本地语音引擎，说明如何零额外显存共享使用。

#### E. 设置（macOS System Settings 分组风格）
- 左侧/顶部清晰分组：`外观与语言`、`AI 助手连接`、`本地语音引擎`、`知识库与索引`、`关于`。
- 路径（`D:\kora_data`）、版本号（`v3.0.0`）、本地嵌入模型状态、图谱重建、索引重建、语音引擎高级日志全部安静收纳在这里，不污染日常工作区。

---

## 3. MCP v3 大胆重构方案（9 变 5，极简高能）

### 3.1 重构目标
- 彻底摒弃旧版 9 个碎片化工具和冗长的重复警告后缀。
- **5 个精心命名的工具**覆盖 Agent 全部高频需求，减少 50%+ 工具往返次数；把“冲突检测、重要度计算、多路检索融合、图谱关联”全部封装在 `kora-core` 后端。

### 3.2 新 MCP v3 工具契约（Clean-Sheet）

| # | 工具名 | 定位 | 参数设计（极简清晰） | 返回值与后端智能 |
| :-: | :--- | :--- | :--- | :--- |
| 1 | **`kora_context`** | 会话启动 / 领域切换一次拉齐 | `space?`: 领域空间<br>`topic?`: 当前任务主题 | 返回 `{ profile_markdown, relevant_memories, spaces, pending_inbox_count }`。严格遵循 **Rule 4**（绝不泄漏 `inbox` 与 `superseded` 文本）；按 `topic` 自动拉取最相关的领域经验，总预算严控 `<= 600 tokens`。 |
| 2 | **`kora_find`** | 统一检索（笔记 + 记忆 + 图谱） | `query?`: 中英混合检索词（缺省则按时间浏览最新条目）<br>`scope?`: `"all" \| "notes" \| "memories"`（默认 `"all"`）<br>`space?`: 空间过滤<br>`related_to?`: 实体/双链名（可选 1–2 跳图谱扩展）<br>`limit?`: 默认 `8` | 后端**单次计算 query 向量**（在 DB 锁外完成，严守 Rule 10），同步召回：`notes`（含标题层级路径 + 精准摘录 + tags）、`memories`（仅 `active`，自动强化 Ebbinghaus 记忆强度）、`related_entities`。 |
| 3 | **`kora_read`** | 深度阅读单篇或批量笔记 | `id?`: 单篇 ID<br>`ids?`: 批量 ID（最多 5 篇）<br>`title?`: 按标题查找（无需先查 ID） | 返回完整 Markdown 正文、元数据、`wikilinks` 以及 **`backlinks`**（哪些笔记链向了它）。 |
| 4 | **`kora_write`** | 新建、更新或追加笔记 | `title`: 标题<br>`body`: Markdown 正文<br>`id?`: 已有笔记 ID（更新/追加时传入）<br>`mode?`: `"create" \| "replace" \| "append"`<br>`space?`: 空间（默认 `general`）<br>`tags?`: 标签数组 | 立即落盘、更新 FTS5 与图谱、后台异步补齐向量嵌入；返回保存后的 `id`、`title` 与自动提取的 `wikilinks`。 |
| 5 | **`kora_remember`** | 极简沉淀长期记忆（入待审区） | `content`: 1–2 句清晰独立的记忆结论<br>`category?`: `"profile" \| "preference" \| "principle" \| "conclusion" \| "fact"`<br>`space?`: 空间（默认 `general`）<br>`replaces?`: 要替代的旧记忆 ID 或语义提示<br>`sources?`: 支撑笔记 ID 列表<br>`agent?`: 来源 Agent 标识 | 后端自动推算 `importance` 与遗忘半衰期、自动计算语义冲突候选（BGE 0.78 校准）、自动落入 `inbox` 等待人类在 Kora 一键确认，返回 `{ id, status: "inbox", conflict_candidates_count }`。 |

### 3.3 MCP Resources & Prompts
- **Resources（3）**：
  - `kora://context` — 当前常驻画像与精选上下文（Markdown）
  - `kora://spaces` — 全部空间与笔记计数（JSON）
  - `kora://glossary` — 上下文术语表（JSON，供语音客户端或需要术语表的场景读取，不再占用通用 Agent 的 Tool 槽位）
- **Prompts（2）**：
  - `distill-notes`（给定 `space`，阅读近期笔记并调用 `kora_remember` 提炼 3–5 条长期经验）
  - `review-conflicts`（排查活跃记忆中的过期/冲突条目并提议替换）

### 3.4 Agent Skill 与一键装配同步
- 重写 [skills/kora/SKILL.md](file:///d:/workspace/oss/kora/skills/kora/SKILL.md) 为精炼 1 页实战手册，直接对应 5 个新工具。
- 升级 `apps/kora-desktop/src-tauri/src/agent_connect.rs`：一键连接 Cursor / Claude Code / Claude Desktop / Windsurf / Antigravity 时，**同时非破坏性写入 MCP 配置 + 自动安装/更新最新 `SKILL.md`**（到对应宿主的 skill 目录），让用户真正点一次就“既连上 MCP、又教会 Agent 用 Kora”。

---

## 4. 核心引擎升级（`kora-core` v3）

1. **标题层级感知分块（`vault.rs`）**：
   - `chunk_markdown` 维护标题栈（如 `方法设计 > 奖励函数 > 稀疏惩罚`），存入 `chunks.heading`；在构建 `chunks_fts` 与向量嵌入输入时前置标题路径，显著提升长论文与技术文档的段落召回准确率。
2. **统一检索引擎 `unified_find` 与反向链接（`search.rs` / `graph.rs`）**：
   - 向量计算严格在 `Mutex<Connection>` 之外完成（Rule 10）；
   - 标题/标题路径命中加权 + 标签命中加权 + 轻度时间新近性加权；
   - 新增 `get_backlinks(doc_id)`，返回所有通过 `[[wikilink]]` 指向当前笔记的文档摘要。
3. **离线非破坏性双链建议（`graph.rs`）**：
   - 新增 `suggest_wikilinks(conn, doc_id, body)`：扫描正文（跳过代码块、行内代码、URL 与已有 `[[...]]`），匹配库中已有笔记标题或高频实体（长度 `>= 2`），返回 Top 8 候选 `{ term, target_doc_id?, occurrences }`。100% 离线，零幻觉，由用户决定是否采纳。
4. **上下文感知双通道术语表（`glossary.rs`）**：
   - 新增 `export_domain_glossary_for_context(conn, space, active_doc_id, extra_hotwords, budget_tokens)`：
     - 权重优先级：**当前打开笔记实体 (+150) > 钉选记忆实体 (+100) > 近 7 天更新笔记实体 (+40) > 当前空间 (+25) > `ln(1 + mention_count)`**（避免陈旧超大文档垄断 220-token 窗口）。
     - 输出结构升级为 `{ terms, prompt, hotwords, token_estimate }`：
       - `hotwords`：空格分隔的短英文规范词 / 缩写 / 驼峰 / 连字符术语（如 `MAPPO Multi-UAV CTranslate2 sqlite-vec`），最多 60 词，直驱 CTranslate2 热词偏置与 Step A 规范化；
       - `prompt`：严格 `<= 200 tokens` 的自然双语领域提示（含当前笔记标题/核心短语与精选术语）；
       - 保留 `terms` 与 `prompt` 字段，**100% 向后兼容 WhisperFlow 现有解析逻辑**。
5. **语音原文锚点与 Schema v3 幂等迁移（`db.rs`）**：
   - 新增表 `note_voice_meta`：
     ```sql
     CREATE TABLE IF NOT EXISTS note_voice_meta (
         doc_id TEXT PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
         asr_raw TEXT NOT NULL,
         asr_model TEXT NOT NULL DEFAULT '',
         speaker_profile TEXT NOT NULL DEFAULT '',
         prompt_used TEXT NOT NULL DEFAULT '',
         feedback_sent INTEGER NOT NULL DEFAULT 0,
         created_at TEXT NOT NULL
     );
     ```
   - `schema_version` 升级为 `3`（完全向后兼容已有 v2 Vault，零数据损失）。

---

## 5. 三仓无感协同契约（Kora ↔ WhisperFlow ↔ `whisper-cs-asr` v6）

### 5.1 单实例共享拓扑（彻底杜绝 8 GB 显存双加载）

```mermaid
flowchart LR
    subgraph GPU["本地单实例推理服务（127.0.0.1:18000）"]
        ASR["whisper-cs-asr-server\n• _GpuGate 单 GPU 串行队列\n• POST /v1/models/switch 原位热切\n• v6-large-v3-pro (~2.0 GB) / v5-turbo-fast (~1.4 GB)\n• CAM++ 声纹 + Step A 零幻觉 + M4 Feedback"]
    end

    WF["WhisperFlow\n系统全局听写 + 模型下载管理"] <-->|"复用或托管 :18000\nPOST /v1/models/switch"| ASR
    KORA["Kora Desktop (:7788)\n知识库 + 长期记忆 + 语音笔记"] <-->|"优先探测复用 :18000\n共享不重复拉起 / 退出不误杀"| ASR
    WF -->|"GET /v1/glossary\n拉取上下文热词"| KORA
    WF -.->|"PUT /v1/asr/config\n一键地址同步"| KORA
```

### 5.2 Kora 侧具体改造点
1. **`apps/kora-desktop/src-tauri/src/voice_engine.rs`**：
   - 默认源码仓路径更新为 `D:\workspace\oss\whisper-cs-asr`（兼容环境变量 `WHISPER_CS_ASR_DIR` 与用户自定义路径）。
   - 默认模型扫描目录更新为：`D:\hf_cache\exported\v6`、`D:\hf_cache\exported\v5`、`D:\hf_cache\exported`、`%LOCALAPPDATA%\WhisperFlow\models`、`<kora_home>\models\asr`。
   - 彻底移除 `exp07_dpo_grpo` / `v2_4way` / 旧 `D:\VscodeProject\...` 硬编码；识别双旗舰档位元数据（`tier: "pro" | "fast" | "custom"`，`v6-large-v3-pro` 标记为主力推荐，`v5-turbo-fast` 标记为轻量极速）。
   - 增加 `managed_by_self` / `shared_instance` 状态语义：启动或健康检查时若目标端口已有健康服务，直接复用且退出 `Kora.exe` 时不终止共享进程。
   - 默认外部/探测端口优先级：`asr_config.json` → `http://127.0.0.1:18000` → `http://127.0.0.1:8000`。
2. **`crates/kora-server/src/asr_bridge.rs`**：
   - 全程 `.no_proxy()` 规避 Windows 本机回环代理劫持。
   - 新增/升级代理路由：
     - `GET /v1/asr/health`：透传 `model / model_path / device / compute_type / vram_mb / cold_start_sec / speaker_encoder / loaded` + `shared_instance` 判定。
     - `POST /v1/asr/switch`：代理 `POST /v1/models/switch`，按需原位切换模型。
     - `GET /v1/asr/speakers`、`POST /v1/asr/speakers/enroll`（multipart）、`DELETE /v1/asr/speakers/{name}`：完整声纹管理闭环。
     - `POST /v1/asr/transcribe`：同时注入上下文 `prompt` + `hotwords`（并可选融合 `/v1/feedback/hotwords`）+ `glossary_postprocess=true`，返回结构化转写正文 + 声纹门控诊断指标（`speaker_segments_kept / rejected / mean_similarity`）；`save_as_note=true` 时同步落库 `note_voice_meta`。
     - `POST /v1/asr/feedback`：支持 JSON 文本 diff 及 multipart 音频+文本，携带 `prompt_used` / `domain` / `speaker_profile`，回流成功后标记 `note_voice_meta.feedback_sent = 1`。
   - 友好错误映射：`429` → `asr_busy`、`503` → `asr_loading`、`404`（声纹不存在）→ `speaker_not_found`、连接失败 → `asr_unreachable`，绝不暴露底层 `reqwest` 栈文本（Rule 14d）。

---

## 6. 分阶段执行与协作计划（`feat/v3-overhaul`）

所有开发在独立分支 `feat/v3-overhaul` 推进，合并 `main` 前执行完整自动化门禁与 Rule 14 真机验收。

| 里程碑 | 范围与核心交付 | 负责角色 | 验收门禁 |
| :--- | :--- | :--- | :--- |
| **M1 · 内核升级** | `kora-core` Schema v3 (`note_voice_meta`)、标题层级分块、`unified_find`、`get_backlinks`、`suggest_wikilinks`、上下文双通道 `glossary` | Cursor CLI (`grok-4.7` xhigh) 执行，Architect 审查 | `cargo test -p kora-core` + `clippy -D warnings` + 锁粒度审查（Rule 10） |
| **M2 · MCP v3 重构** | `kora-mcp` 5 个新工具 + 3 Resources + 2 Prompts、`--self-check` v3、精简版 `skills/kora/SKILL.md`、`AGENT_SETUP.md`、`agent_connect.rs` 自动装 Skill | Cursor CLI 执行，Architect 审查 | `cargo test -p kora-mcp` + Inbox 零泄漏测试（Rule 4）+ 真实 MCP 联调 |
| **M3 · 语音 v6 共享协同** | `kora-server/asr_bridge.rs`（switch / speakers / dual hotwords / 友好错误 / feedback）、`src-tauri/voice_engine.rs`（共享 `:18000` / v6+v5 发现） | Cursor CLI 执行，Architect 审查 | `cargo test -p kora-server` + `src-tauri cargo test` + 零 proxy 泄漏核查 |
| **M4 · Apple 级前端 v3 重塑** | Tauri 2 沉浸式标题栏、Apple HIG `index.css`、全新中英文自然文案 `i18n`、4+2 `Sidebar`、统一 `MemoryView`（含内联收件箱与 Diff）、极简 `NotesView` / `VoiceView` / `GraphView` / `SettingsView`、可重开 `GuideModal` | **Architect / Designer 亲自操刀**（Cursor CLI 仅辅助机械测试更新） | `npm run typecheck` + `npm test` + `npm run build` + 真机多界面视觉截图巡检 |
| **M5 · 真机压测与发布门禁** | Rule 14 真机压测（~1 MB / 1,500+ chunk 导入并发 `/health` p99 < 100ms）、与 WhisperFlow 双开共享 `:18000` 实测（单显存热切 `v5 ↔ v6`）、打包 `Kora 3.0.0` NSIS 安装包 | Architect 主导验收 | 全量四端绿灯 + 真机冷启动 `< 200ms` + 零显存翻倍 + 零 raw 错误文案 |

---

## 7. 不可妥协的工程红线（继承 `docs/rules.md` Rules 1–14）
- 桌面端与核心库 **100% 离线、零外部 LLM API Key**（Rule 1）。
- 绝不在 SQLite `Mutex<Connection>` 持锁期间执行 ONNX 嵌入、文件扫描或 HTTP 调用（Rule 10）。
- 桌面窗口冷启动 `< 200 ms`，绝不阻塞在模型或引擎初始化上（Rule 11）。
- `inbox` / `superseded` 记忆永不泄漏到 `kora_context` 或默认检索（Rule 4）。
- 全站面向用户的文案保持跨 Agent 中立且零代码变量名泄露（Rule 13 + v3 UX 铁律）。
- 出安装包前必须通过真实编译产物 + 真实 ~1 MB 数据集 + 双开 WhisperFlow 实测（Rule 14）。
