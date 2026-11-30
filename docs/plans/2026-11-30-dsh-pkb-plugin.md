# DSH PKB Plugin Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 落地一个可安装的 DeepSeek Harness 插件：Rust sidecar 管知识文件索引和 SQLite 记忆，TS host/client 负责工具、digest 注入和面板。

**Architecture:** 引擎是 Rust crate，通过 JSON-RPC stdio 对外。知识原文只在文件系统；记忆只在 SQLite。DSH host 解析项目 `.git` 根、拉起 sidecar、预步骤注入 `memory_digest`、注册 `pkb_*` 工具。Client 只做面板，不跑 agent loop。v1 不做 PDF 表查询、向量、OCR、自动写记忆。

**Tech Stack:** Rust (tokio, rusqlite, tantivy, serde_json), TypeScript (DSH Cordis plugin), SQLite, JSON-RPC over stdio.

**Spec:** `docs/plans/2026-11-30-dsh-pkb-plugin-design.md`

**Execution (new session):**
- Skill: `executing-plans`（按任务 TDD，不要跳验证）
- 工作树：`.worktrees/v1`，分支 `feat/v1-dsh-pkb`（不要在 main 上实现）
- **不要 fork** `deepseek-ai/deepseek-harness`。本仓库是独立 out-of-tree 插件，用 `dsh plugin --profile web add <path-or-github>` 安装。
- 规范：Rust 用 `thiserror`/`anyhow`，生产路径禁止 `unwrap`；插件包声明 `dsh.bundle` + `exports["./client"]`。
- 完成后：`cargo test`、`cargo fmt`、`cargo clippy`，再推到 GitHub（账号 `Alan79529`，仓库名建议 `dsh-pkb`）。用户要求直接发布，不要只停在本地分支。

---

### Task 1: 仓库骨架与引擎 crate

**Files:**
- Create: `Cargo.toml`
- Create: `crates/pkb-engine/Cargo.toml`
- Create: `crates/pkb-engine/src/lib.rs`
- Create: `crates/pkb-engine/src/paths.rs`
- Create: `crates/pkb-engine/tests/paths.rs`
- Create: `.gitignore`
- Create: `README.md`

**Step 1: 写失败测试**

`crates/pkb-engine/tests/paths.rs`：给定临时目录作为 `$DSH_HOME` 和 project root，`Paths::global` 解析到 `<home>/pkb`，`Paths::project` 解析到 `<root>/.pkb`，并创建 `originals/`、`notes/`、`index/`。

**Step 2: 跑测试确认失败**

Run: `cargo test -p pkb-engine --test paths`

Expected: FAIL（crate/函数不存在）

**Step 3: 最小实现**

- workspace `Cargo.toml` members: `crates/pkb-engine`
- `Paths { root: PathBuf }` + `ensure_layout()` 创建子目录
- `.gitignore`：`/target`、`**/.pkb/index/`、`.env`

**Step 4: 测试通过**

Run: `cargo test -p pkb-engine --test paths`

Expected: PASS

**Step 5: Commit**

```bash
git add Cargo.toml crates/pkb-engine .gitignore README.md
git commit -m "chore: add pkb-engine crate and vault path layout"
```

---

### Task 2: 记忆表（SQLite 真相）

**Files:**
- Create: `crates/pkb-engine/src/db.rs`
- Create: `crates/pkb-engine/src/memory.rs`
- Create: `crates/pkb-engine/tests/memory.rs`
- Modify: `crates/pkb-engine/src/lib.rs`
- Modify: `crates/pkb-engine/Cargo.toml`（`rusqlite` with `bundled`）

**Step 1: 写失败测试**

`remember` 插入一条 `scope=global` 记忆；`list_memory` 能读回；`memory_digest(budget_chars)` 把 pinned 放前面，总长不超过 budget；`set_pin` 后 digest 优先包含该条。

**Step 2: 跑测试确认失败**

Run: `cargo test -p pkb-engine --test memory`

Expected: FAIL

**Step 3: 最小实现**

`index/catalog.sqlite` 建表：

```sql
CREATE TABLE memories (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL,          -- global | project
  pinned INTEGER NOT NULL DEFAULT 0,
  text TEXT NOT NULL,
  source TEXT NOT NULL DEFAULT 'chat',
  status TEXT NOT NULL DEFAULT 'active',
  created_at INTEGER NOT NULL
);
```

digest：`WHERE status='active' ORDER BY pinned DESC, created_at DESC`，截断并标注截断。

**Step 4: 测试通过**

Run: `cargo test -p pkb-engine --test memory`

Expected: PASS

**Step 5: Commit**

```bash
git add crates/pkb-engine
git commit -m "feat: sqlite-backed memory store and budgeted digest"
```

---

### Task 3: 知识目录 + Markdown 摄入 + Tantivy 检索

**Files:**
- Create: `crates/pkb-engine/src/knowledge.rs`
- Create: `crates/pkb-engine/src/index.rs`
- Create: `crates/pkb-engine/tests/knowledge.rs`
- Modify: `crates/pkb-engine/Cargo.toml`（`tantivy`, `sha2`）

**Step 1: 写失败测试**

把两篇 `.md` `ingest` 进临时库；`list_documents` 返回 2；`search("预算")` 命中含该词的文件并带回路径；改文件后再 ingest，search 反映新内容（hash 变化）。

**Step 2: 跑测试确认失败**

Run: `cargo test -p pkb-engine --test knowledge`

Expected: FAIL

**Step 3: 最小实现**

- 原件/笔记复制到 `notes/` 或 `originals/`
- `files(id, path, hash, kind, updated_at)`
- Tantivy 按文件建索引，id=hash
- v1 只索引 utf-8 文本；非 `.md/.txt` 只登记 `status=pending_parse`（不在本任务做解析）

**Step 4: 测试通过**

Run: `cargo test -p pkb-engine --test knowledge`

Expected: PASS

**Step 5: Commit**

```bash
git add crates/pkb-engine
git commit -m "feat: ingest markdown and tantivy search over knowledge files"
```

---

### Task 4: JSON-RPC stdio sidecar

**Files:**
- Create: `crates/pkb-rpc/Cargo.toml`
- Create: `crates/pkb-rpc/src/lib.rs`
- Create: `crates/pkb-sidecar/Cargo.toml`
- Create: `crates/pkb-sidecar/src/main.rs`
- Create: `crates/pkb-rpc/tests/rpc.rs`
- Modify: `Cargo.toml` members

**Step 1: 写失败测试**

对 sidecar 写一行 JSON-RPC `{"jsonrpc":"2.0","id":1,"method":"status","params":{}}`，读回 `result.ok=true`；再 `remember` + `memory_digest` 走同一连接。

**Step 2: 跑测试确认失败**

Run: `cargo test -p pkb-rpc --test rpc`

Expected: FAIL

**Step 3: 最小实现**

方法：`status` `ingest` `list_documents` `search` `read` `remember` `list_memory` `memory_digest` `set_pin`  
未知方法返回 JSON-RPC error。一行一条，stdout 响应。

**Step 4: 测试通过**

Run: `cargo test -p pkb-rpc --test rpc`

Expected: PASS

**Step 5: Commit**

```bash
git add crates/pkb-rpc crates/pkb-sidecar Cargo.toml
git commit -m "feat: json-rpc stdio sidecar for engine methods"
```

---

### Task 5: DSH host 插件（工具 + digest 注入）

**Files:**
- Create: `plugins/dsh-pkb-host/package.json`
- Create: `plugins/dsh-pkb-host/src/index.ts`
- Create: `plugins/dsh-pkb-host/src/sidecar.ts`
- Create: `plugins/dsh-pkb-host/src/project-root.ts`
- Create: `plugins/dsh-pkb-host/src/tools.ts`
- Create: `plugins/dsh-pkb-host/src/prompt.ts`
- Create: `plugins/dsh-pkb-host/tests/project-root.test.ts`

**Step 1: 写失败测试**

`findProjectRoot(cwd)`：cwd 下无 `.git` 时用 cwd；祖先有 `.git` 时返回该目录。与 DSH agent-instructions 默认 marker 一致。

**Step 2: 跑测试确认失败**

Run: 在 `plugins/dsh-pkb-host` 用项目选定的测试运行器（若尚未有，本任务加 `vitest`）

Expected: FAIL

**Step 3: 最小实现**

- `apply(ctx)`：`inject: ['tools', 'systemPrompt']`
- 启动 sidecar（`pkb-sidecar` 二进制路径可配置）
- `ctx.systemPrompt.section({ name: 'pkb:memory', order: 120, text: () => cachedDigest })`
- `ctx.systemPrompt.section({ name: 'pkb:policy', order: 121, text: POLICY })`
- 注册 `pkb_search` `pkb_read` `pkb_list` `pkb_remember`
- `pkb_remember` 先 `approval` 再 RPC `remember`
- 卸载时 dispose sidecar

**Step 4: 测试通过**

Expected: PASS（至少 project-root；host 与 sidecar 的集成测试若环境无 DSH 可标为 ignore，用 rpc 层覆盖）

**Step 5: Commit**

```bash
git add plugins/dsh-pkb-host
git commit -m "feat: dsh host plugin mounts pkb tools and memory digest"
```

---

### Task 6: DSH client 面板（列表 / 摄入 / 记忆）

**Files:**
- Create: `plugins/dsh-pkb-client/package.json`
- Create: `plugins/dsh-pkb-client/src/index.ts`
- Create: `plugins/dsh-pkb-client/src/panel.tsx`（按 DSH client 槽位实际 API 调整）

**Step 1: 面板能渲染空状态**

无文档、无记忆时显示空态和上传入口。

**Step 2: 接到 host 数据桥**

列出 `list_documents` / `list_memory`；上传调用 `ingest`；Pin 调用 `set_pin`。不在 client 里实现检索算法。

**Step 3: 面板问答（可选薄封装）**

对用户问题调 `search`，把命中和 digest 交给宿主已有模型接口生成；没有该接口则只展示命中片段，不自造 loop。

**Step 4: Commit**

```bash
git add plugins/dsh-pkb-client
git commit -m "feat: dsh client panel for ingest, knowledge list, and memory"
```

---

### Task 7: README、安装说明、插件清单

**Files:**
- Modify: `README.md`
- Create: `plugins/dsh-pkb-host/cordis.patch.yml`（或 DSH 当前要求的 bundle 声明）
- Create: `docs/plans/2026-11-30-dsh-pkb-plugin-design.md`（已存在则只链过去）

**Step 1:** 写清：需要已安装的 DSH、如何 `dsh plugin add`、sidecar 放哪、数据落在 `$DSH_HOME/pkb` 与 `<repo>/.pkb`。

**Step 2:** 写明 v1 不做：PDF 表查询、向量、OCR、自动记忆、Qdrant。

**Step 3: Commit**

```bash
git add README.md plugins
git commit -m "docs: installation and v1 non-goals for dsh pkb plugin"
```

---

## 刻意不在本计划内

- `query_table`、Excel/PDF 解析、OCR
- sqlite-vec 混合检索
- 自动纠正察觉 / inbox 流水线
- `research/eval` 完整套件（可另开计划；引擎测试已覆盖 digest 与 search）
- 独立桌面客户端
