---
name: kora
description: Local-first personal context OS via kora-mcp. Load the human-approved briefing, search the bilingual vault, propose Inbox memories, and save notes. Never store repo-local lint rules or build commands in Kora.
---

# Kora — cross-agent personal context

Kora belongs to the **person**, not to a git repo. You (the agent) are the reasoning brain. Kora is the local vault and memory. It never calls a cloud LLM.

| Keep in the editor (`AGENTS.md`, project rules) | Keep in Kora |
| :--- | :--- |
| Lint, formatter, build commands, this-repo architecture | Durable preferences, principles, domain notes, cross-project conclusions |

If `kora-mcp` is not connected, follow [`AGENT_SETUP.md`](../../AGENT_SETUP.md) instead of asking the human to paste JSON by hand.

## 1. Start of session / cross-project work

Call `kora_briefing()` (optional `budget_tokens`, default 500; optional `space`).

- Treat the returned `markdown` as the human-approved profile.
- `inbox_pending` is a **count**, not unapproved text. Do not read Inbox items as active memory.
- Inbox and superseded memories never belong in briefing. Do not try to bypass that.

Skip Kora only for purely in-repo mechanical tasks that need no personal/domain context.

## 2. Domain lookup

When you need facts from the vault (not just this repository):

1. `kora_search(query, space?, mode?)` — hybrid bilingual CJK + English RRF (`mode`: `hybrid` | `bm25` | `vector`). Prefer `hybrid`.
2. `kora_read_note(doc_id)` on the hits that matter.
3. `kora_graph_neighbors(entity, hops?)` for `[[wikilink]]` targets, acronyms, and related notes/memories (`hops` 1 or 2).

Helpers: `kora_list_notes(space?, limit?, offset?)`, `kora_recall_memory(query, space?)` (active memories only), `kora_get_glossary(space?)` before local voice/ASR work.

Do not dump the whole vault into context. Pull on demand.

## 3. Propose durable memory (Inbox — never silent writes)

Call `kora_propose_memory(text, kind?, space?, importance?, source_agent?, source_doc_ids?, supersedes_hint?)` only for **durable, cross-project** preferences, principles, methodology, or conclusions.

Proposals stage into the **Memory Inbox** for human review in Kora (`Approve` / `Edit` / `Supersede` / `Reject`). They do **not** enter `kora_briefing` or default `kora_recall_memory` until approved.

**Never** store in Kora:

- repo-local lint rules, formatter settings, or build commands
- one-off task status, secrets, or credentials
- editor-native rules that belong in `AGENTS.md` / project rules

Set `source_agent` to this product's name only as provenance (example values: `cursor`, `claude-code`, `windsurf`, `antigravity`). Prefer `source_doc_ids` from notes you actually read. Use `supersedes_hint` when replacing a stale active memory.

## 4. Save structured notes

Call `kora_save_note(title, body, space?, tags?, source?)` for lasting domain write-ups.

- Use clean `[[wikilinks]]` to related notes/entities.
- Use `#tags` plus a domain `space` (example: `general`, a research area name). Default space is `general`.
- Body is Markdown. It is indexed and graph-linked immediately.

## Anti-patterns

- Do not treat Kora as a substitute for git, issue trackers, or project rules.
- Do not re-propose the same memory every session; briefing/recall first.
- Do not put absolute developer checkout paths into notes or memories.
