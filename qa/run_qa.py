#!/usr/bin/env python3
"""Kora-QA orchestrator: run registered L1-L4 suites and emit a versioned report."""

from __future__ import annotations

import argparse
import importlib
import json
import subprocess
import sys
import traceback
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

QA_ROOT = Path(__file__).resolve().parent
REPO_ROOT = QA_ROOT.parent
if str(QA_ROOT) not in sys.path:
    sys.path.insert(0, str(QA_ROOT))

from suites.common import CheckResult  # noqa: E402

TIER_MODULES = {
    "L1": "suites.l1_core_perf",
    "L2": "suites.l2_slm_and_voice",
    "L3": "suites.l3_agent_compat",
    "L4": "suites.l4_frontend_e2e",
}

LATENCY_HINTS = ("latency", "elapsed", "p99", "p50", "_ms", "duration")
ACCURACY_HINTS = ("f1", "accuracy", "precision", "recall", "mrr", "ndcg", "ece")
LOWER_BETTER_HINTS = ("ece", "fpr", "errors", "elapsed", "latency", "p99", "p50", "_ms")


def utc_run_id() -> str:
    return datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def git_sha() -> str:
    try:
        completed = subprocess.run(
            ["git", "rev-parse", "HEAD"],
            cwd=str(REPO_ROOT),
            check=False,
            capture_output=True,
            text=True,
            encoding="utf-8",
        )
    except OSError:
        return "unknown"
    sha = (completed.stdout or "").strip()
    return sha or "unknown"


def load_registry() -> dict[str, Any]:
    path = QA_ROOT / "registry.json"
    with path.open(encoding="utf-8") as handle:
        payload = json.load(handle)
    if payload.get("schema_version") != "1.0":
        raise ValueError(f"unsupported registry schema_version: {payload.get('schema_version')!r}")
    return payload


def parse_tiers(raw: str) -> list[str]:
    tiers = []
    for item in raw.split(","):
        tier = item.strip().upper()
        if not tier:
            continue
        if tier not in {"L1", "L2", "L3", "L4", "L5"}:
            raise ValueError(f"unknown tier {tier!r}")
        if tier not in tiers:
            tiers.append(tier)
    if not tiers:
        raise ValueError("no tiers requested")
    return tiers


def parse_check_ids(raw: str, valid_ids: set[str], flag_name: str) -> list[str]:
    ids: list[str] = []
    seen: set[str] = set()
    for item in raw.split(","):
        check_id = item.strip()
        if not check_id:
            continue
        if check_id not in valid_ids:
            raise ValueError(f"unknown check id {check_id!r} for {flag_name}")
        if check_id not in seen:
            seen.add(check_id)
            ids.append(check_id)
    if not ids:
        raise ValueError(f"no check ids provided for {flag_name}")
    return ids


def registry_checks_for_tier(registry: dict[str, Any], tier: str) -> list[dict[str, Any]]:
    return [check for check in registry.get("checks", []) if check.get("tier") == tier]


def missing_module_results(registry: dict[str, Any], tier: str, module_name: str) -> list[CheckResult]:
    results = []
    for check in registry_checks_for_tier(registry, tier):
        results.append(
            CheckResult(
                id=str(check["id"]),
                tier=tier,
                status="FAIL",
                duration_ms=0.0,
                metrics={},
                message=f"requested tier {tier} is missing module {module_name}",
                details=[f"expected import {module_name}"],
            )
        )
    if not results:
        results.append(
            CheckResult(
                id=f"{tier}.suite_missing",
                tier=tier,
                status="FAIL",
                duration_ms=0.0,
                message=f"requested tier {tier} is missing module {module_name}",
            )
        )
    return results


def run_tier(tier: str, context: dict[str, Any], registry: dict[str, Any]) -> list[CheckResult]:
    if tier == "L5":
        return [
            CheckResult(
                id="L5.apple_hig_visual_audit",
                tier="L5",
                status="SKIP_ENV",
                duration_ms=0.0,
                metrics={},
                message="L5 is executed by an agent via skills/kora-qa/SKILL.md",
                details=["open qa/artifacts/<run-id>/screenshots and score the 10-point rubric"],
            )
        ]
    module_name = TIER_MODULES[tier]
    try:
        module = importlib.import_module(module_name)
    except ModuleNotFoundError as err:
        missing = getattr(err, "name", "") or ""
        if missing == module_name or missing.endswith(module_name.split(".")[-1]):
            return missing_module_results(registry, tier, module_name)
        raise
    run_fn = getattr(module, "run", None)
    if not callable(run_fn):
        return missing_module_results(registry, tier, module_name)
    produced = run_fn(context)
    results: list[CheckResult] = []
    for item in produced:
        if isinstance(item, CheckResult):
            results.append(item)
        elif isinstance(item, dict):
            results.append(
                CheckResult(
                    id=str(item.get("id", f"{tier}.unknown")),
                    tier=str(item.get("tier", tier)),
                    status=str(item.get("status", "FAIL")),
                    duration_ms=float(item.get("duration_ms", 0.0)),
                    metrics=dict(item.get("metrics") or {}),
                    message=str(item.get("message", "")),
                    details=list(item.get("details") or []),
                )
            )
        else:
            results.append(
                CheckResult(
                    id=f"{tier}.invalid_result",
                    tier=tier,
                    status="FAIL",
                    duration_ms=0.0,
                    message=f"suite returned unsupported result type {type(item)!r}",
                )
            )
    return results


def _metric_kind(name: str) -> str | None:
    lowered = name.lower()
    if any(hint in lowered for hint in ACCURACY_HINTS):
        return "accuracy"
    if any(hint in lowered for hint in LATENCY_HINTS):
        return "latency"
    return None


def _is_lower_better(name: str) -> bool:
    lowered = name.lower()
    return any(hint in lowered for hint in LOWER_BETTER_HINTS)


def compare_reports(
    previous: dict[str, Any],
    current_checks: list[dict[str, Any]],
    mandatory_ids: set[str] | None = None,
) -> list[dict[str, Any]]:
    prev_by_id = {item.get("id"): item for item in previous.get("checks", []) if isinstance(item, dict)}
    regressions: list[dict[str, Any]] = []
    for check in current_checks:
        check_id = check.get("id")
        prev = prev_by_id.get(check_id)
        if not prev:
            continue
        if prev.get("status") == "PASS" and check.get("status") == "FAIL":
            regressions.append(
                {
                    "id": check_id,
                    "kind": "status",
                    "message": "PASS -> FAIL",
                    "previous": "PASS",
                    "current": "FAIL",
                }
            )
        elif (
            mandatory_ids
            and check_id in mandatory_ids
            and prev.get("status") == "PASS"
            and check.get("status") == "SKIP_ENV"
        ):
            regressions.append(
                {
                    "id": check_id,
                    "kind": "status",
                    "message": "PASS -> SKIP_ENV (mandatory check skipped)",
                    "previous": "PASS",
                    "current": "SKIP_ENV",
                }
            )
        prev_metrics = prev.get("metrics") or {}
        curr_metrics = check.get("metrics") or {}
        if not isinstance(prev_metrics, dict) or not isinstance(curr_metrics, dict):
            continue
        for key, curr_value in curr_metrics.items():
            if key not in prev_metrics:
                continue
            prev_value = prev_metrics[key]
            if not isinstance(prev_value, (int, float)) or not isinstance(curr_value, (int, float)):
                continue
            kind = _metric_kind(str(key))
            if kind == "latency" and float(prev_value) >= 20.0:
                if float(curr_value) > float(prev_value) * 1.25:
                    regressions.append(
                        {
                            "id": check_id,
                            "kind": "latency",
                            "metric": key,
                            "message": f"{key} rose > +25%",
                            "previous": prev_value,
                            "current": curr_value,
                        }
                    )
            elif kind == "accuracy":
                if _is_lower_better(str(key)):
                    if float(curr_value) - float(prev_value) > 0.01:
                        regressions.append(
                            {
                                "id": check_id,
                                "kind": "accuracy",
                                "metric": key,
                                "message": f"{key} worsened by > 0.01",
                                "previous": prev_value,
                                "current": curr_value,
                            }
                        )
                elif float(prev_value) - float(curr_value) > 0.01:
                    regressions.append(
                        {
                            "id": check_id,
                            "kind": "accuracy",
                            "metric": key,
                            "message": f"{key} dropped by > 0.01",
                            "previous": prev_value,
                            "current": curr_value,
                        }
                    )
    return regressions


def summarize(
    checks: list[dict[str, Any]],
    registry: dict[str, Any],
    required_ids: list[str] | None = None,
) -> dict[str, Any]:
    mandatory_ids = {
        str(item["id"]) for item in registry.get("checks", []) if item.get("mandatory") is True
    }
    counts = {"PASS": 0, "FAIL": 0, "SKIP_ENV": 0}
    mandatory_failed = 0
    statuses_by_id: dict[str, list[str]] = {}
    for check in checks:
        check_id = str(check.get("id", ""))
        status = str(check.get("status", "FAIL"))
        counts[status] = counts.get(status, 0) + 1
        statuses_by_id.setdefault(check_id, []).append(status)
        if check_id in mandatory_ids and status == "FAIL":
            mandatory_failed += 1
    required_failures: list[str] = []
    for req_id in required_ids or []:
        statuses = statuses_by_id.get(req_id)
        if not statuses:
            required_failures.append(f"{req_id}: missing")
        elif any(status != "PASS" for status in statuses):
            bad = ", ".join(status for status in statuses if status != "PASS")
            required_failures.append(f"{req_id}: {bad}")
    return {
        "total": len(checks),
        "passed": counts.get("PASS", 0),
        "failed": counts.get("FAIL", 0),
        "skipped": counts.get("SKIP_ENV", 0),
        "mandatory_failed": mandatory_failed,
        "required_failed": len(required_failures),
        "required_failures": required_failures,
    }


def render_table(checks: list[dict[str, Any]]) -> str:
    headers = ("STATUS", "TIER", "ID", "MS", "MESSAGE")
    rows = [
        (
            str(check.get("status", "")),
            str(check.get("tier", "")),
            str(check.get("id", "")),
            f"{float(check.get('duration_ms', 0.0)):.1f}",
            str(check.get("message", "")).replace("\n", " "),
        )
        for check in checks
    ]
    widths = [len(header) for header in headers]
    for row in rows:
        for index, cell in enumerate(row):
            widths[index] = max(widths[index], len(cell))
    def fmt(row: tuple[str, ...]) -> str:
        return "  ".join(cell.ljust(widths[index]) for index, cell in enumerate(row))
    lines = [fmt(headers), "  ".join("-" * width for width in widths)]
    lines.extend(fmt(row) for row in rows)
    return "\n".join(lines)


def write_summary_md(path: Path, report: dict[str, Any]) -> None:
    summary = report["summary"]
    lines = [
        f"# Kora-QA {report['run_id']}",
        "",
        f"- schema_version: `{report['schema_version']}`",
        f"- git_sha: `{report['git_sha']}`",
        f"- timestamp: `{report['timestamp']}`",
        f"- passed: {summary['passed']}",
        f"- failed: {summary['failed']}",
        f"- skipped: {summary['skipped']}",
        f"- mandatory_failed: {summary['mandatory_failed']}",
        f"- required_failed: {summary['required_failed']}",
        "",
        "| Status | Tier | Check | ms | Message |",
        "| :--- | :--- | :--- | ---: | :--- |",
    ]
    for check in report["checks"]:
        message = str(check.get("message", "")).replace("|", "\\|")
        lines.append(
            f"| {check.get('status')} | {check.get('tier')} | `{check.get('id')}` | "
            f"{float(check.get('duration_ms', 0.0)):.1f} | {message} |"
        )
    if summary.get("required_failures"):
        lines.extend(["", "## Required Check Failures", ""])
        for failure in summary["required_failures"]:
            lines.append(f"- `{failure}`")
    if report.get("regressions"):
        lines.extend(["", "## Regressions", ""])
        for item in report["regressions"]:
            lines.append(f"- `{item.get('id')}`: {item.get('message')}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Run Kora-QA deterministic tiers")
    parser.add_argument("--tiers", default="L1,L2,L3,L4", help="Comma-separated tiers, e.g. L1,L2,L3,L4")
    parser.add_argument(
        "--checks",
        default="",
        help="Optional comma-separated check IDs to run and include",
    )
    parser.add_argument(
        "--require-checks",
        default="",
        help="Optional comma-separated check IDs that must PASS (FAIL, SKIP_ENV, or missing fails)",
    )
    parser.add_argument("--run-id", default="", help="Artifact folder name (default: UTC timestamp)")
    parser.add_argument("--compare", default="", help="Previous qa-report.json for regression checks")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    registry = load_registry()
    tiers = parse_tiers(args.tiers)
    registry_by_id = {
        str(item["id"]): str(item.get("tier", ""))
        for item in registry.get("checks", [])
        if isinstance(item, dict) and item.get("id")
    }
    valid_ids = set(registry_by_id)
    try:
        selected_list = parse_check_ids(args.checks, valid_ids, "--checks") if args.checks else []
        required_ids = (
            parse_check_ids(args.require_checks, valid_ids, "--require-checks")
            if args.require_checks
            else []
        )
        tier_set = set(tiers)
        wrong_tier = [cid for cid in selected_list if registry_by_id[cid] not in tier_set]
        if wrong_tier:
            raise ValueError(
                f"--checks entries belong to tiers not in --tiers ({','.join(tiers)}): "
                + ", ".join(wrong_tier)
            )
        wrong_req_tier = [cid for cid in required_ids if registry_by_id[cid] not in tier_set]
        if wrong_req_tier:
            raise ValueError(
                f"--require-checks entries belong to tiers not in --tiers ({','.join(tiers)}): "
                + ", ".join(wrong_req_tier)
            )
    except ValueError as err:
        print(f"error: {err}", file=sys.stderr)
        return 2

    selected_checks: set[str] | None = set(selected_list) if selected_list else None
    run_id = args.run_id.strip() or utc_run_id()
    artifact_dir = QA_ROOT / "artifacts" / run_id
    screenshot_dir = artifact_dir / "screenshots"
    artifact_dir.mkdir(parents=True, exist_ok=True)
    screenshot_dir.mkdir(parents=True, exist_ok=True)

    context = {
        "run_id": run_id,
        "artifact_dir": str(artifact_dir),
        "screenshot_dir": str(screenshot_dir),
        "registry": registry,
        "repo_root": str(REPO_ROOT),
        "tiers": tiers,
        "selected_checks": selected_checks,
    }

    checks: list[CheckResult] = []
    for tier in tiers:
        if selected_checks is not None and not any(
            registry_by_id[cid] == tier for cid in selected_checks
        ):
            continue
        try:
            tier_results = run_tier(tier, context, registry)
            if selected_checks is not None:
                tier_results = [
                    item
                    for item in tier_results
                    if item.id in selected_checks or item.id.endswith(".suite_crash")
                ]
            checks.extend(tier_results)
        except Exception as err:  # noqa: BLE001
            checks.append(
                CheckResult(
                    id=f"{tier}.suite_crash",
                    tier=tier,
                    status="FAIL",
                    duration_ms=0.0,
                    message=f"{tier} suite crashed: {err}",
                    details=traceback.format_exc().splitlines()[-12:],
                )
            )

    check_dicts = [item.to_dict() for item in checks]
    mandatory_ids = {
        str(item["id"]) for item in registry.get("checks", []) if item.get("mandatory") is True
    }
    regressions: list[dict[str, Any]] = []
    if args.compare:
        compare_path = Path(args.compare)
        with compare_path.open(encoding="utf-8") as handle:
            previous = json.load(handle)
        regressions = compare_reports(previous, check_dicts, mandatory_ids=mandatory_ids)

    screenshots = sorted(str(path.relative_to(artifact_dir)).replace("\\", "/") for path in screenshot_dir.rglob("*") if path.is_file())
    summary = summarize(check_dicts, registry, required_ids=required_ids)
    report = {
        "schema_version": "1.0",
        "run_id": run_id,
        "git_sha": git_sha(),
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "summary": summary,
        "checks": check_dicts,
        "regressions": regressions,
        "screenshots": screenshots,
    }
    report_path = artifact_dir / "qa-report.json"
    summary_path = artifact_dir / "qa-summary.md"
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    write_summary_md(summary_path, report)

    print(render_table(check_dicts))
    print()
    print(
        f"Kora-QA {run_id}: {summary['passed']} passed, {summary['failed']} failed, "
        f"{summary['skipped']} skipped, {summary['mandatory_failed']} mandatory failed, "
        f"{summary['required_failed']} required failed"
    )
    if summary["required_failures"]:
        print(f"Required failures: {', '.join(summary['required_failures'])}")
    if regressions:
        print(f"Regressions: {len(regressions)}")
        for item in regressions:
            print(f"  - {item.get('id')}: {item.get('message')}")
    print(f"Report: {report_path}")

    if summary["mandatory_failed"] or summary["required_failed"] or regressions:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
