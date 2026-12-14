# Kora v2 Scale Performance Optimization & Resilience Audit (`1k / 5k / 10k` Bilingual Notes)

- **Date**: `2026-12-14`
- **Build Profile**: `cargo run --release -p kora-core --example perf_bench -- --scales 1000,5000,10000 --memories 2000 --iters 40`
- **Dataset Fingerprint**: `1k = e58d62d94ee40b9d`, `5k = b1ab3ef84fd2f9c8`, `10k = bf084c2b678768dd` (bit-for-bit identical bilingual CJK+EN notes + 2,000 mixed `active/pinned/inbox/superseded` memories across 5 spaces, `1,405` entities, `224,650` edges at 10k)
- **Safety Invariants**: `#![forbid(unsafe_code)]`, zero external LLM API keys, SQLite WAL multi-process concurrency, zero Inbox/Superseded briefing leakage.

---

## 1. Before vs After Release Benchmark Results (`p50 ms` / `p95 ms`)

### 1.1 Scale `1,000` Bilingual Notes + `2,000` Memories (Typical Personal Vault)

| Operation | Baseline p50 / p95 (ms) | **Optimized p50 / p95 (ms)** | Speedup (p50) |
| :--- | :---: | :---: | :---: |
| Fill throughput | `40 notes/s` | **`160 notes/s`** | **`4.0×`** |
| `create_note` (incremental index) | `29.56 / 58.21` | **`4.01 / 23.17`** | **`7.4×`** |
| `update_note` (re-index) | `14.40 / 35.31` | **`4.69 / 24.69`** | **`3.1×`** |
| `search hybrid` | `11.83 / 13.65` | **`2.38 / 3.08`** | **`5.0×`** |
| `search bm25` | `3.41 / 5.56` | **`0.83 / 1.30`** | **`4.1×`** |
| `search vector` | `8.38 / 9.42` | **`1.91 / 2.36`** | **`4.4×`** |
| `graph_snapshot` (`uav-mec-rl`) | `148.51 / 156.31` | **`15.83 / 19.76`** | **`9.4×`** |
| `graph_neighbors` (1-hop) | `114.81 / 123.11` | **`3.05 / 3.93`** | **`37.6×`** |
| `graph_neighbors` (2-hop) | `117.77 / 129.72` | **`3.10 / 3.79`** | **`38.0×`** |
| `compile_briefing(500)` | `3.72 / 4.09` | **`1.71 / 1.93`** | **`2.2×`** |
| `export_glossary(180)` | `43.63 / 46.40` | **`15.46 / 17.26`** | **`2.8×`** |
| `recall_memory` | `4.96 / 5.44` | **`2.56 / 3.07`** | **`1.9×`** |

### 1.2 Scale `5,000` Bilingual Notes + `2,000` Memories

| Operation | Baseline p50 / p95 (ms) | **Optimized p50 / p95 (ms)** | Speedup (p50) |
| :--- | :---: | :---: | :---: |
| Fill throughput | `21 notes/s` | **`95 notes/s`** | **`4.5×`** |
| `create_note` | `53.23 / 75.78` | **`8.88 / 30.14`** | **`6.0×`** |
| `update_note` | `53.30 / 85.41` | **`8.18 / 32.30`** | **`6.5×`** |
| `search hybrid` | `66.19 / 78.79` | **`43.53 / 52.03`** | **`1.5×`** |
| `search bm25` | `19.25 / 31.82` | **`3.35 / 5.78`** | **`5.7×`** |
| `graph_snapshot` (`uav-mec-rl`) | `878.31 / 910.37` | **`133.67 / 177.49`** | **`6.6×`** |
| `graph_neighbors` (1-hop) | `469.67 / 551.95` | **`21.35 / 23.71`** | **`22.0×`** |
| `graph_neighbors` (2-hop) | `437.26 / 512.81` | **`21.34 / 23.78`** | **`20.5×`** |
| `export_glossary(180)` | `89.43 / 104.79` | **`46.67 / 50.95`** | **`1.9×`** |

### 1.3 Scale `10,000` Bilingual Notes + `2,000` Memories (`224,650` Edges, `216 MiB` SQLite)

| Operation | Baseline p50 / p95 (ms) | **Optimized p50 / p95 (ms)** | Speedup (p50) |
| :--- | :---: | :---: | :---: |
| Total 1k+5k+10k Benchmark Wall Time | `16m 13s` | **`3m 12s`** | **`5.1×`** |
| Fill throughput (10k) | `13 notes/s` | **`72 notes/s`** | **`5.5×`** |
| `create_note` | `164.19 / 237.79` | **`19.46 / 68.58`** | **`8.4×`** |
| `update_note` | `158.65 / 215.06` | **`19.60 / 64.92`** | **`8.1×`** |
| `search hybrid` (all spaces) | `401.28 / 567.16` | **`97.20 / 180.91`** | **`4.1×`** |
| `search bm25` | `113.47 / 215.64` | **`6.23 / 9.31`** | **`18.2×`** |
| `search vector` | `236.23 / 330.42` | **`81.92 / 87.22`** | **`2.9×`** |
| **`graph_snapshot` (`uav-mec-rl`)** | **`6,888.44 / 7,184.90`** | **`238.91 / 274.32`** | **`28.8×`** |
| `graph_snapshot` (all spaces) | `1,953.44 / 6,376.28` | **`256.68 / 265.36`** | **`7.6×`** |
| **`graph_neighbors` (1-hop)** | **`939.12 / 2,440.07`** | **`59.74 / 64.99`** | **`15.7×`** |
| **`graph_neighbors` (2-hop)** | **`926.30 / 1,123.28`** | **`64.65 / 92.97`** | **`14.3×`** |
| `compile_briefing(500)` | `3.95 / 4.91` | **`2.08 / 2.37`** | **`1.9×`** |
| `export_glossary(180)` | `167.27 / 261.90` | **`91.05 / 117.79`** | **`1.8×`** |
| `recall_memory` | `7.30 / 11.05` | **`2.54 / 3.38`** | **`2.9×`** |

---

## 2. Five Root-Cause Optimizations Applied

1. **Composite SQLite Indexes & Cache Pragmas (`crates/kora-core/src/db.rs`)**: Added `idx_entity_mentions_target`, `idx_edges_doc_id`, `idx_edges_dst_id`, `idx_entities_mention_count`, `idx_entities_kind`, plus `PRAGMA cache_size=-32000; PRAGMA temp_store=MEMORY;`.
2. **Incremental Affected-Entity Recount (`crates/kora-core/src/graph.rs`)**: Replaced full-table `UPDATE entities SET mention_count = (SELECT COUNT(*) ...)` on every note write with targeted recount/orphan cleanup strictly over the `<= 32` affected entity IDs.
3. **SQL Pushdown for `graph_snapshot` & `graph_neighbors` (`crates/kora-core/src/graph.rs`)**: Eliminated `read_store()` full-graph RAM load (which previously loaded all `224,650` edges and `160k+` mentions and ran `O(E × M)` scans). Now selects only top-`max_nodes` entities or 1–2 hop BFS neighbors via indexed SQL and hydrates mentions/edges solely for the returned node set.
4. **Zero-Allocation Vector Dot Product (`crates/kora-core/src/search.rs`)**: Computes cosine similarity directly over SQLite BLOB `chunks_exact(4)` slices (`f32::from_le_bytes`) with a bounded top-`k` heap—zero per-chunk `Vec<f32>` heap allocations.
5. **Indexed `UNION` Space Glossary & Lightweight Memory Scan (`crates/kora-core/src/glossary.rs`)**: Replaced `LEFT JOIN` across all `entity_mentions` with indexed `UNION` over space-filtered `documents`/`memories`, and reads only `(text, space, pinned)` directly without hydrating JSON/vector columns.

---

## 3. Adversarial Fuzz, Multi-Process WAL & ASR Outage Verification

- **`crates/kora-core/tests/resilience_fuzz.rs`**: Verified malformed YAML frontmatter, unclosed `[[wikilinks`, 200-char CJK+emoji+FTS5-operator queries, empty titles, path traversal rejection, corrupt PDF bytes, 200 KB Markdown notes, and strict **500-memory Inbox/Superseded Zero-Leakage** across briefing, recall, and glossary.
- **`crates/kora-mcp/tests/concurrent_agents.rs`**: Verified **4 concurrent `kora-mcp` subprocesses + 1 live `kora-server` Axum HTTP server** concurrently saving notes, searching, proposing memories, and approving Inbox entries against the exact same SQLite WAL directory with **zero `SQLITE_BUSY` failures**.
- **`crates/kora-server/tests/http_api.rs`**: Verified clean HTTP `502` JSON error degradation when local `whisper-cs-asr` is unreachable, drops connection mid-request, or returns `500`/malformed JSON.
