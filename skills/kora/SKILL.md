---
name: kora
description: Local-first personal context OS via kora-mcp (v4). Load approved context, search with local Kora-Gate routing, read/write vault notes, propose Inbox memories, and run zero-key offline Dreaming consolidation.
---

# Kora — cross-agent personal context (v4)

Kora belongs to the **person**, not to a git repo. You (the agent) reason. Kora is the local vault, calibrated System-1 gate (`Kora-Gate`), and human-curated memory. It never calls a cloud LLM.

| Keep in the editor (`AGENTS.md`, project rules) | Keep in Kora |
| :--- | :--- |
| Lint, formatter, build commands, this-repo architecture | Durable preferences, principles, domain notes, cross-project conclusions |

If `kora-mcp` is not connected, follow [`AGENT_SETUP.md`](../../AGENT_SETUP.md) instead of asking the human to paste JSON by hand.

## 1. Start of session / domain switch

Call `kora_context(space?, topic?, budget_tokens?)` (default budget 600).

- `profile_markdown` is the human-approved, prefix-stable core profile.
- `relevant_memories` are active cards related to `topic`.
- `pending_inbox_count` is a **count**, not unapproved text.
- Inbox and superseded memories never belong in context. Do not try to bypass that.

Skip Kora only for purely in-repo mechanical tasks that need no personal or domain context.

## 2. Find and read

When you need facts from the vault:

1. `kora_find(query?, scope?, space?, related_to?, limit?)` — bilingual CJK + English search with local `Kora-Gate` abstention & reranking when enabled. Omit `query` to browse recent notes and active memories. `scope` is `all` | `notes` | `memories`. `related_to` expands 1-hop graph neighbors.
2. `kora_read(id?, ids?, title?)` — full Markdown, metadata, wikilinks, and backlinks. Batch at most 5 ids.

Do not dump the whole vault into context. Pull on demand.

## 3. Write notes

Call `kora_write(body, title?, id?, mode?, space?, tags?, source?)`.

- Create: omit `id`, provide `title` and `body`. Default `space` is `general`.
- Replace: pass `id` and `body`. Omit `title`, `space`, or `tags` to keep existing values.
- Append: `mode: "append"` with `id` and `body`.
- Use `[[wikilinks]]` and `#tags`. Notes are indexed and graph-linked immediately.

## 4. Propose durable memory (Inbox — never silent writes)

Call `kora_remember(content, category?, space?, replaces?, sources?, agent?)` only for **durable, cross-project** preferences, principles, habits, or conclusions.

Proposals stage into the **Memory Inbox** for human review in Kora. When `Kora-Gate` is active locally, unsafe prompt injections are automatically blocked and overlapping memories receive 5-class relation analysis (`CONTRADICT`, `SUPERSEDE`, `DUPLICATE`, `COMPLEMENT`, `UNRELATED`).

**Never** store in Kora:

- repo-local lint rules, formatter settings, or build commands
- one-off task status, secrets, or credentials
- editor-native rules that belong in `AGENTS.md` / project rules

## 5. Offline Dreaming (`kora_dream`)

When the user asks to organize or distill recent local sessions (Antigravity, Cursor, WhisperFlow):

1. Call `kora_dream(action="pull", source?, space?, max_events?, budget_tokens?)` to fetch redacted, session-grouped L0 records plus a preview of active memories.
2. Distill only lasting, high-signal preferences, principles, or cross-project conclusions (skip ephemeral debugging chatter).
3. Call `kora_dream(action="commit", event_ids=[...], proposals=[...], agent?)`. All proposals stage strictly in **Memory Inbox** (never auto-approved), with automatic secret redaction, `Kora-Gate` safety filtering, and `memory_relations` edge recording.

## Anti-patterns

- Do not treat Kora as a substitute for git, issue trackers, or project rules.
- Do not re-propose the same memory every session; load context and find first.
- Do not put absolute developer checkout paths or secrets into notes or memories.
