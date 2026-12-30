---
name: kora-qa
description: Execute Kora's 5-Tier Automated Evaluation Standard (Kora-QA L1-L5) end-to-end — backend performance & L0/Dreaming checks, local Kora-Gate SLM & WhisperFlow shared voice checks, cross-agent MCP protocol & client config compatibility, Playwright 4-quadrant E2E + DOM geometry/copy invariants, and multimodal Apple HIG visual audit — then emit a versioned QA report with regression diffs.
---

# Kora-QA — Autonomous 5-Tier Product Evaluation Skill

Use this skill whenever asked to test, audit, dogfood, or release-gate Kora (after any feature change, UI refactor, MCP update, or local model update).

Read `docs/benchmarks/kora-qa-standard.md` and `qa/registry.json` to inspect the active thresholds and registered checks.

---

## Step 1 — Run Deterministic Automated Tiers (L1–L4)

From the repository root, execute the unified orchestrator (using cleared proxy env vars on Windows so local loopback `127.0.0.1` calls are never hijacked):

```powershell
$env:HTTP_PROXY = ""; $env:HTTPS_PROXY = ""; $env:ALL_PROXY = ""
python qa/run_qa.py --tiers L1,L2,L3,L4
```

Optional flags:
- `--tiers L1,L3,L4` — run a targeted subset when iterating quickly.
- `--compare docs/benchmarks/qa-runs/<previous>.json` — compute regression deltas (latency spikes `> +25%`, accuracy drops `> -1.0 pt`, `PASS -> FAIL` checks, and `PASS -> SKIP_ENV` downgrades on `mandatory: true` checks).
- `--run-id v4.2.0-rc4` — stamp a deterministic artifact folder under `qa/artifacts/<run-id>/`.

The runner spawns isolated temporary vaults (never mutating the user's real `$KORA_HOME`), writes `qa/artifacts/<run-id>/qa-report.json`, and captures fixed-viewport Playwright screenshots across all 4 quadrants (`zh-CN`/`en` × `light`/`dark`) under `qa/artifacts/<run-id>/screenshots/`.

**Stop & Fix Rule**: If any mandatory check in L1–L4 reports `FAIL`, inspect the exact failure details in `qa-report.json` before proceeding to L5. Also review any `SKIP_ENV` on `mandatory: true` checks (e.g., pass `--require-checks L2.gate_rust_python_parity` on release-gate workstations with Python `onnxruntime` installed so missing runtimes cannot skip silently).

---

## Step 2 — Perform Multimodal Apple HIG Visual Audit (L5)

Open **every** PNG image in `qa/artifacts/<run-id>/screenshots/` using your visual file reader (`read_file`) and inspect pixel-by-pixel against the **10-Point Apple HIG Rubric** from `docs/benchmarks/kora-qa-standard.md`:

1. Visual calm & whitespace breathing room
2. Typography hierarchy, line height & zero awkward orphan wraps
3. Light & Dark surface contrast and legibility
4. Alignment & grid precision (headers, pills, cards, action bars)
5. Zero clipped, overlapping, or vertically crushed controls/text
6. Zero raw code / Markdown syntax (`##`, `kora_*`, raw enum names) leaked into user-facing UI
7. Localization polish (natural Chinese & English, zero mixed-language leaks)
8. Iconography consistency & crisp sizing
9. Modal/overlay elevation, backdrop blur & focus hierarchy
10. Overall commercial product trustworthiness

Record:
- A 1–5 score for each of the 10 items + overall arithmetic average computed deterministically as `round(sum(scores) / 10, 2)` (no manual truncation).
- Explicit P0 / P1 / P2 visual findings with exact screenshot filename & pixel region.
- Pass gate: **average `>= 4.3 / 5.0`**, **every item `>= 4 / 5`**, and **`0` P0 visual defects**.

---

## Step 3 — Emit Archived QA Report

Write a structured Markdown report (combining the `qa-report.json` metrics from L1–L4 + your L5 visual rubric table & verdict) to:
`docs/benchmarks/qa-runs/<run-id>.md` (plus copy the compact JSON summary to `docs/benchmarks/qa-runs/<run-id>.json` when archiving a release baseline).

Never commit raw PNG screenshots from `qa/artifacts/` into git (they are gitignored).

---

## Step 4 — Continuous Evolution Contract (Adding New Checks)

Whenever a new feature, view, MCP tool, or model capability is added to Kora:
1. Add a new check ID & threshold entry to `qa/registry.json`.
2. Add the deterministic test in `qa/suites/` (L1/L2/L3) or `qa/e2e/tests/` (L4 Playwright).
3. Update `docs/benchmarks/kora-qa-standard.md` so the written contract and executable harness never drift apart.
