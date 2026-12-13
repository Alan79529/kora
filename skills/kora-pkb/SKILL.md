---
name: kora-pkb
description: Use the local kora-mcp server for personal cross-agent context, the domain vault, and Inbox memories. Keep repo-local coding style and build commands in IDE rules.
---

# Kora personal context (`kora-pkb`)

Kora is the person's local vault and memory, not a per-repository rules store. External agents (Cursor, Claude Code, Antigravity) are the reasoning brain. Kora itself never calls a cloud LLM.

## Register `kora-mcp`

Build the stdio server with `cargo build -p kora-mcp --release`. The binary is `kora-mcp` (`kora-mcp.exe` on Windows). It speaks MCP `2024-11-05` as newline-delimited JSON-RPC 2.0 on stdin/stdout. Logs stay on stderr.

`--kora-home <path>` selects the vault and overrides the `KORA_HOME` environment variable. When both are omitted, Kora uses `D:\kora_data` on Windows if `D:\` exists.

Cursor (`.cursor/mcp.json`), Claude Code (project `.mcp.json` or the user `mcpServers` config), and Antigravity (its MCP server settings) all take the same command entry:

```json
{
  "mcpServers": {
    "kora": {
      "command": "kora-mcp",
      "args": ["--kora-home", "D:\\kora_data"]
    }
  }
}
```

Use an absolute path to the binary when it is not on `PATH`. Omitting `args` is valid when `KORA_HOME` is already set in the MCP server environment.

## Two-layer memory

| Layer | Where it lives | What belongs there |
| :--- | :--- | :--- |
| IDE rules | Cursor rules, `AGENTS.md`, Claude Code project memory | How to code **in this repo**: style, build commands, local architecture |
| Kora MCP | `$KORA_HOME` vault, graph, and memories | Who the person is **across agents**: preferences, principles, domain notes, distilled conclusions |

Do not copy repo conventions into Kora. Do not treat Kora as a substitute for the editor's native rules.

Agent writes go to the **Memory Inbox** (`status = inbox`). They stay out of `kora_briefing`, the `kora://profile/briefing` body, and default `kora_recall_memory` until a person approves them in Kora. Superseded memories stay out of those surfaces too.

## Resources

| URI | MIME type | Contents |
| :--- | :--- | :--- |
| `kora://profile/briefing` | `text/markdown` | `compile_briefing(500)` markdown of pinned and active memories. A trailing `<!-- inbox_pending: N -->` comment reports how many proposals are waiting. The comment is a count, not the unapproved text. |
| `kora://spaces` | `application/json` | `list_spaces()` — domain names and note counts |
| `kora://glossary` | `application/json` | `export_domain_glossary(None, 180)` — ranked `terms` plus a Whisper `prompt` |

## Tools

Every tool refuses the IDE-rules job. Repo-local style and build commands stay in the editor.

1. **`kora_briefing`** (`budget_tokens?`, `space?`) — JSON briefing under 500 tokens by default: `markdown`, `token_estimate`, `pinned_count`, `active_included`, `inbox_pending`. Inbox and superseded text are omitted.
2. **`kora_search`** (`query`, `space?`, `mode?` = `hybrid` \| `bm25` \| `vector`, `limit?`) — bilingual CJK + English hybrid RRF search over vault notes.
3. **`kora_read_note`** (`doc_id`) — full Markdown body, metadata, and wikilinks.
4. **`kora_list_notes`** (`space?`, `limit?`, `offset?`) — titles, spaces, tags, timestamps.
5. **`kora_save_note`** (`title`, `body`, `space?`, `tags?`, `source?`) — write an L1 vault note. It is indexed and graph-linked immediately.
6. **`kora_recall_memory`** (`query`, `space?`, `include_superseded?`, `limit?`) — active memories with Ebbinghaus reinforcement. Inbox rows are not returned.
7. **`kora_propose_memory`** (`text`, `kind?`, `space?`, `importance?`, `source_agent?`, `source_doc_ids?`, `supersedes_hint?`) — stage a durable personal preference, methodology note, or cross-project conclusion into the Inbox. Do **not** store repo-local coding style or build commands here (keep those in IDE rules). Only propose durable personal preferences, methodology, or cross-project conclusions; proposals stage into Inbox for user approval.
8. **`kora_graph_neighbors`** (`entity`, `hops?` = 1 or 2, `limit?`) — connected entities, docs, and memories.
9. **`kora_get_glossary`** (`space?`, `budget_tokens?` = 180) — prioritized domain terms and the Whisper prompt string.

## Prompts

Kora Desktop does not embed an LLM. These prompts tell the connected agent how to reason:

1. **`distill-space`** (required `space`) — `kora_list_notes` / `kora_read_note` the space, synthesize 3–5 durable principles, check `kora_recall_memory` for conflicts, and `kora_propose_memory` with `source_doc_ids` and `supersedes_hint`.
2. **`audit-memory-conflicts`** (optional `space`) — find contradictory or outdated active memories and propose superseding Inbox replacements.
3. **`session-briefing`** (optional `space`) — call `kora_briefing` and, when a space is in play, `kora_recall_memory`, before starting work.

## Glossary and `whisper-cs-asr`

`kora_get_glossary` and `kora://glossary` return the same shape the voice stack uses:

```json
{ "terms": [{ "term": "MAPPO", "score": 1.0, "source_kind": "term" }], "prompt": "MAPPO, GRPO", "token_estimate": 4 }
```

`prompt` is a token-budgeted, comma-separated initial prompt (default 180 tokens) built from pinned memories, recent notes, and high-degree graph entities, including mixed Chinese and English technical terms.

The local HTTP bridge (`kora-server`, `127.0.0.1:7788`) serves that glossary at `GET /v1/glossary`. `whisper-cs-asr/scripts/ptt_client.py --pkb-url http://127.0.0.1:7788` fetches it and passes `prompt` into the local ASR model. Kora Desktop voice capture does the same. No OpenAI, Anthropic, or Gemini key is required. Agents that need the term list before a voice-related task should call `kora_get_glossary` rather than inventing a prompt.
