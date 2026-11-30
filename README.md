# dsh-pkb

Out-of-tree [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) plugin: a personal knowledge vault (files on disk) plus pinned memory (SQLite), served by a Rust JSON-RPC sidecar.

This repository is **not** a fork of `deepseek-ai/deepseek-harness`. It is an independent bundle you install with `dsh plugin --profile web add`.

Design: [docs/plans/2026-11-30-dsh-pkb-plugin-design.md](docs/plans/2026-11-30-dsh-pkb-plugin-design.md).

## What it does

- **Knowledge**: ingest Markdown/text into `notes/` or `originals/`, list files, BM25 search with Tantivy, read hits.
- **Memory**: `remember` (DSH approval required), list, pin from the panel, inject a budgeted digest as `pkb:memory`.
- **Host tools**: `pkb_search`, `pkb_read`, `pkb_list`, `pkb_remember`.
- **Client panel**: sidebar entry `PKB` — empty state, upload, document list, memory pin, search hits (no private agent loop).

## Requirements

- Installed DeepSeek Harness CLI (`dsh`) and a Web profile.
- Rust toolchain (to build `pkb-sidecar`).
- Git, for `dsh plugin add github:Alan79529/dsh-pkb`.

## Install

Build the sidecar first (from this repo):

```sh
cargo build -p pkb-sidecar --release
```

Put the binary on `PATH`, or set `PKB_SIDECAR` to the absolute path of `target/release/pkb-sidecar` (`pkb-sidecar.exe` on Windows). The host plugin also walks parents looking for `target/debug` or `target/release`.

Install the bundle into a DSH Web profile (do not copy `packages/*` out of the Harness monorepo):

```sh
# local checkout
dsh plugin --profile web add ./

# or from GitHub
dsh plugin --profile web add github:Alan79529/dsh-pkb
```

Restart the profile after `plugin add`:

```sh
dsh --profile web --dump-config
dsh --profile web
```

`--dump-config` should list a `dsh-pkb` bundle layer. The package declares `dsh.bundle.patch` and `exports["./client"]` so it is a profile layer plus a Web client module, not a plain dependency.

The panel talks to the host over `/dsh-pkb/*` (not `/plugins/dsh-pkb`, which would shadow DSH's client-module routes). The sidecar vault is resolved from the DSH host process cwd at plugin load (nearest `.git`, else cwd).

Disable / uninstall:

```sh
dsh plugin --profile web remove dsh-pkb
```

Then restart the profile.

## Data layout

| Vault | Path | Role |
| --- | --- | --- |
| Global | `$DSH_HOME/pkb/` | Preferences and global notes |
| Project | `<repo>/.pkb/` | Project facts; project root is the nearest ancestor with `.git`, else cwd |

Inside each vault:

```text
originals/       uploaded originals (content-hash dedup)
notes/           markdown notes
inbox/           reserved (v1 unused)
index/
  catalog.sqlite knowledge catalog + memories table
  tantivy/       BM25 index (gitignored)
```

Knowledge text stays in files. Memory text lives in SQLite. `index/` is gitignored; notes and originals may be committed.

## Sidecar protocol

`pkb-sidecar` speaks line-delimited JSON-RPC 2.0 on stdio.

Environment:

- `PKB_VAULT` — explicit vault root
- else `PKB_PROJECT_ROOT` — uses `<root>/.pkb`
- else `DSH_HOME` — uses `$DSH_HOME/pkb`
- else `cwd/.pkb`

Methods: `status`, `ingest`, `list_documents`, `search`, `read`, `remember`, `list_memory`, `memory_digest`, `set_pin`.

## Develop

Work on `feat/*` branches, not `main`.

```sh
cargo test
cargo fmt --all
cargo clippy --all-targets -- -D warnings
npm test --prefix plugins/dsh-pkb-host
node --test plugins/dsh-pkb-client/tests/panel-state.test.ts
```

Rebuild committed host JS after TypeScript edits:

```sh
npx tsc -p plugins/dsh-pkb-host/tsconfig.build.json
```

Copy `plugins/dsh-pkb-client/lib/client.js` to `lib/client.js` if the client factory changes.

## v1 non-goals

Not in this release:

- PDF/Excel table query (`query_table`)
- Vector search, sqlite-vec, Qdrant
- OCR / scanned-document pipeline
- Automatic memory capture (no silent writes; `pkb_remember` needs approval)
- Independent desktop client or a fork of DeepSeek Harness
