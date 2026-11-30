# DSH 知识库 + 记忆插件 设计

日期：2026-11-30  
状态：已对齐，v1 可开工；规模化与表查询后置

## 一句话

做 DeepSeek Harness 的插件，不自研 agent runtime。同一引擎提供两个仓：**知识库**（文件为真相，问到再检索）和 **记忆**（SQLite 为真相，动手前注入 digest）。聊天和面板都能读写两边。厚脚手架靠评测再加，不预先堆分类器。

## 产品边界

- 主交付：DSH 插件（host 工具 + client 面板 + Rust sidecar）
- 不重做 loop / 审批 / 沙箱
- 独立 Tauri 客户端不是主交付
- 语音训练、大规模解析作业、OCR、财务表查询：后续优化或 `research/`

## 已冻结的原则

1. 不用 `AGENTS.md` 当记忆本体。全局先读用 Pin + `systemPrompt.section`；其余检索。`AGENTS.md` 最多一段托管指针。
2. 聊天不自动全量落长期记忆。默认 `remember` + DSH approval；评测证明模型会调工具之前，不加自动察觉。
3. 整库不「每步必读」。必读只有 Pin 和有预算的记忆 digest。
4. 知识跟文件走，记忆跟 SQLite 走。不要 Docker / Postgres / Qdrant 镜像。
5. 对外是 DSH 插件，对内引擎不是 Cordis。新宿主只写适配器。
6. 人的知识库 ≠ agent 会话草稿。会话痕迹默认不进仓，晋升才持久化。

## 两个仓

| 仓 | 真相 | 体量 | 进上下文 |
|---|---|---|---|
| 知识库 | 原件文件（笔记 Markdown；上传的 PDF/xlsx 保留原件） | 会很大 | 工具：`search` / `read` / `list` |
| 记忆 | SQLite 记录（偏好、跨项目短约束、少数 Pin） | 应保持小 | Host 预步骤注入 `pkb:memory` digest |

项目事实写成该项目知识库里的笔记，不另发明第三类。  
偏好是记忆的一种，默认全局；项目知识跟会话 cwd 向上的 `.git` 根走。

可见范围：`全局库 ∪ 当前项目库`。资料冲突时项目覆盖全局。偏好仍注入，因为它约束行为。

## 存储布局

不引入数据库服务。引擎打开本地文件。

全局：`$DSH_HOME/pkb/`  
项目：`<projectRoot>/.pkb/`（`index/` gitignore；原件与笔记可进 git）

```text
originals/           # 上传原件，按 content hash 去重（v1 可先收 md/txt）
notes/               # 人写的 Markdown
inbox/               # 未确认候选（v1 可只用 approval，inbox 后置）
index/
  catalog.sqlite     # 知识目录 + 切片元数据 + sqlite-vec + 记忆表
  tantivy/           # 知识 BM25
```

`catalog.sqlite` 逻辑分表，仍是一个文件：

- `files` / `chunks`：知识目录（hash、路径、kind、span）
- `vectors`：sqlite-vec，可重建
- `memories`：记忆真相（id, scope, pinned, text, source, created_at, status）

知识正文不进 SQL。记忆正文在 `memories` 表；面板可导出 Markdown，不当运行时真相。

## DSH 接缝

Host（TS）：

- 从 session cwd 解析项目根（与 `dsh-agent-instructions` 相同：向上找 `.git`）
- 拉起/连接 sidecar
- 预步骤：调用 `memory_digest`，注册 `pkb:memory`（每步替换，有 token 预算）
- 注册短纪律 `pkb:policy`：改文件前看记忆；要资料走 `pkb_search`，不要先联网；用到记忆时对用户说一句
- 按会话挂载工具；`pkb_remember` 走 DSH `approval/request`
- 无 `pkb_pin` 给模型。Pin 只在面板（或后置）

Client（TS）：面板负责上传/列表/问答（经典 RAG，生成带同一 digest）、记忆列表与 Pin。不内置完整 agent loop。

Agent 工具（v1）：

- `pkb_search` / `pkb_read` / `pkb_list`
- `pkb_remember`（批准后写记忆表；默认 scope=global 若内容是偏好，否则 project——v1 可先显式参数，模型选择，评测再调默认）

## 引擎协议（JSON-RPC）

一种协议，stdio 必做（sidecar），本机 HTTP 可选。

v1 方法：

| 方法 | 调用方 | 作用 |
|---|---|---|
| `status` | host/面板 | 引擎、库路径、索引是否就绪 |
| `ingest` | 面板 | 把文件拷入 originals/notes 并入队索引 |
| `list_documents` | 面板/工具 | 列知识文件与解析状态 |
| `search` | 面板/工具 | 知识库 BM25（v1）；向量后置也可同一接口 |
| `read` | 面板/工具 | 按路径或 chunk span 读原文 |
| `remember` | host（批准后） | 写入 `memories` |
| `list_memory` | 面板/工具 | 列记忆 |
| `memory_digest` | host 预步骤 | 编译有预算的注入文本 |
| `set_pin` | 面板 | 将一条记忆 pinned=true/false |

后置（不做进 v1）：`query_table`、PDF/xlsx 解析流水线、OCR、自动纠正察觉、任务切片检索、混合向量 RRF。

## 生成时如何结合两仓

1. Host 注入 digest（记忆）
2. 需要语料时 search/read（知识）
3. 面板问答：同一 search + 同一 digest 前缀
4. 禁止把记忆条目和 PDF 切片做一次混合 top-k

## 评测（产品范围，实现可第二期）

- 知识 IR：Recall@k / MRR（先 md 语料）
- Agent：库内题走 `pkb_*` 而非先联网
- 记忆协议：项目 A `remember` 后，项目 B 新会话第一步 digest 含该条；回复可见引用（纪律，评测检查）
- 失败才加厚：模型不调 `remember` → 再考虑纠正模式 inbox

## 技术选型

| 层 | 选择 |
|---|---|
| 引擎 | Rust crate + sidecar 二进制 |
| 插件 | DSH Cordis，host/client TypeScript |
| 知识真相 | 文件系统 |
| 记忆真相 | SQLite |
| 词法 | Tantivy |
| 向量 | sqlite-vec，同一 catalog 文件；v1 可先不上向量 |
| LLM / embedding | 宿主 `ctx.llm`；不内置聊天模型 |
| GUI | 仅 DSH 面板 |

v1 向量可缺省：只有 Tantivy 时记忆 digest 与知识关键词检索仍成立，符合「先薄后测」。

## 仓库形态

```text
crates/pkb-engine/     存储、索引、digest
crates/pkb-rpc/        JSON-RPC stdio
crates/pkb-sidecar/    可执行入口
plugins/dsh-pkb-host/
plugins/dsh-pkb-client/
research/eval/         后置
research/asr/          后置
docs/plans/
```

## 明确后置

- 100+ 文件作业队列、失败重试 UX 打磨
- Excel/PDF 表抽取与 `query_table`
- 扫描件 OCR、云解析
- Qdrant / Postgres / Docker
- 自研 Harness、独立桌面壳
- 实体图谱、生成 wiki
- 自动无声写记忆、用 AGENTS.md 当库
