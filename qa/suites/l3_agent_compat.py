"""L3 Kora-QA: strict MCP schema, protocol negotiation, config tests, CLI smoke."""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import tempfile
import time
import traceback
from pathlib import Path
from typing import Any, Callable

try:
    from .common import (
        REPO_ROOT,
        CheckResult,
        clean_env,
        find_binary,
        run_mcp_session,
    )
except ImportError:  # pragma: no cover - script-style import fallback
    from common import (  # type: ignore
        REPO_ROOT,
        CheckResult,
        clean_env,
        find_binary,
        run_mcp_session,
    )

TIER = "L3"
EXPECTED_TOOLS = (
    "kora_context",
    "kora_find",
    "kora_read",
    "kora_write",
    "kora_remember",
    "kora_dream",
)
PROTOCOL_CASES = (
    ("2024-11-05", "2024-11-05"),
    ("2025-03-26", "2025-03-26"),
    ("2025-06-18", "2025-06-18"),
    ("2099-01-01", "2024-11-05"),
)
CLI_NAMES = ("claude", "agent", "codex", "cursor", "opencode")


def run(context: dict) -> list[CheckResult]:
    """Execute requested L3 checks (or all checks when selected_checks is None)."""
    selected = (context or {}).get("selected_checks")
    registry = (
        ("L3.mcp_strict_schema", _check_mcp_strict_schema),
        ("L3.mcp_protocol_negotiation", _check_mcp_protocol_negotiation),
        ("L3.client_config_roundtrip", _check_client_config_roundtrip),
        ("L3.live_cli_smoke", _check_live_cli_smoke),
    )
    return [
        _timed(check_id, fn)
        for check_id, fn in registry
        if selected is None or check_id in selected
    ]


def _timed(check_id: str, fn: Callable[[], CheckResult]) -> CheckResult:
    started = time.perf_counter()
    try:
        result = fn()
    except Exception as exc:  # noqa: BLE001 - QA harness must never crash the runner
        result = CheckResult(
            id=check_id,
            tier=TIER,
            status="FAIL",
            duration_ms=0.0,
            metrics={},
            message=f"{check_id} raised {type(exc).__name__}: {exc}",
            details=[traceback.format_exc()],
        )
    result.duration_ms = round((time.perf_counter() - started) * 1000.0, 2)
    return result


def _result(
    check_id: str,
    status: str,
    message: str,
    metrics: dict[str, Any] | None = None,
    details: list[str] | None = None,
) -> CheckResult:
    return CheckResult(
        id=check_id,
        tier=TIER,
        status=status,
        duration_ms=0.0,
        metrics=metrics or {},
        message=message,
        details=details or [],
    )


def _check_mcp_strict_schema() -> CheckResult:
    check_id = "L3.mcp_strict_schema"
    mcp_bin = _require_binary("kora-mcp")
    with tempfile.TemporaryDirectory(prefix="kora-qa-l3-schema-") as tmp:
        vault = Path(tmp)
        responses, non_json = run_mcp_session(
            mcp_bin,
            vault,
            [
                _mcp_initialize(1),
                {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
            ],
        )
    if non_json:
        return _result(
            check_id,
            "FAIL",
            "kora-mcp emitted non-JSON stdout during tools/list",
            {},
            non_json,
        )
    tools_resp = _response_by_id(responses, 2)
    tools = ((tools_resp.get("result") or {}).get("tools")) if isinstance(tools_resp, dict) else None
    if not isinstance(tools, list):
        return _result(check_id, "FAIL", "tools/list did not return a tools array", {}, [str(tools_resp)])

    names = [tool.get("name") for tool in tools if isinstance(tool, dict)]
    missing = [name for name in EXPECTED_TOOLS if name not in names]
    if missing:
        return _result(
            check_id,
            "FAIL",
            f"tools/list missing {missing}",
            {"tool_count": len(tools), "tools": names},
        )

    failures: list[str] = []
    for tool in tools:
        if not isinstance(tool, dict):
            failures.append(f"non-object tool entry: {tool!r}")
            continue
        name = str(tool.get("name") or "<unnamed>")
        description = tool.get("description")
        if not isinstance(description, str) or not description.strip():
            failures.append(f"{name}: empty description")
        schema = tool.get("inputSchema")
        if not isinstance(schema, dict):
            failures.append(f"{name}: missing inputSchema object")
            continue
        failures.extend(_validate_schema(schema, name))

    metrics = {"tool_count": len(tools), "tools": names, "schema_errors": len(failures)}
    if failures:
        return _result(check_id, "FAIL", failures[0], metrics, failures)
    return _result(check_id, "PASS", "all 6 MCP tools satisfy strict JSON Schema rules", metrics)


def _check_mcp_protocol_negotiation() -> CheckResult:
    check_id = "L3.mcp_protocol_negotiation"
    mcp_bin = _require_binary("kora-mcp")
    metrics: dict[str, Any] = {}
    details: list[str] = []
    with tempfile.TemporaryDirectory(prefix="kora-qa-l3-proto-") as tmp:
        vault = Path(tmp)
        for requested, expected in PROTOCOL_CASES:
            responses, non_json = run_mcp_session(
                mcp_bin,
                vault,
                [_mcp_initialize(1, requested)],
            )
            if non_json:
                return _result(
                    check_id,
                    "FAIL",
                    f"non-JSON stdout while negotiating {requested}",
                    metrics,
                    non_json,
                )
            init = _response_by_id(responses, 1)
            echoed = ((init.get("result") or {}).get("protocolVersion")) if isinstance(init, dict) else None
            metrics[f"negotiated_{requested}"] = echoed
            if echoed != expected:
                return _result(
                    check_id,
                    "FAIL",
                    f"initialize {requested} echoed {echoed!r}, expected {expected!r}",
                    metrics,
                    [json.dumps(init, ensure_ascii=False)],
                )

        started = time.perf_counter()
        completed = subprocess.run(
            [str(mcp_bin), "--kora-home", str(vault), "--self-check"],
            env=clean_env({"KORA_HOME": str(vault)}),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=30,
            check=False,
        )
        elapsed_ms = round((time.perf_counter() - started) * 1000.0, 2)
        metrics["self_check_exit"] = completed.returncode
        metrics["elapsed_ms"] = elapsed_ms
        if completed.returncode != 0:
            return _result(
                check_id,
                "FAIL",
                f"kora-mcp --self-check exited {completed.returncode}",
                metrics,
                [(completed.stderr or completed.stdout)[-2000:]],
            )
        try:
            report = json.loads(completed.stdout)
        except json.JSONDecodeError:
            return _result(
                check_id,
                "FAIL",
                "kora-mcp --self-check did not print JSON",
                metrics,
                [completed.stdout[-2000:]],
            )
        metrics["self_check_ok"] = bool(report.get("ok"))
        if report.get("ok") is not True:
            return _result(check_id, "FAIL", "kora-mcp --self-check ok != True", metrics, [str(report)])
        if elapsed_ms >= 500:
            return _result(
                check_id,
                "FAIL",
                f"--self-check elapsed_ms {elapsed_ms} >= 500",
                metrics,
            )
        details.append(f"self-check elapsed_ms={elapsed_ms}")

    return _result(
        check_id,
        "PASS",
        "protocol versions negotiated, stdout stayed JSON-RPC, self-check passed",
        metrics,
        details,
    )


def _check_client_config_roundtrip() -> CheckResult:
    check_id = "L3.client_config_roundtrip"
    commands = [
        ("clients_unit", ["cargo", "test", "-p", "kora-core", "--lib", "clients::tests"]),
        ("clients_replay", ["cargo", "test", "-p", "kora-core", "--test", "client_config_replay"]),
        (
            "fixtures_guard",
            [
                "cargo",
                "test",
                "-p",
                "kora-core",
                "--test",
                "l0_replay_fixtures",
                "fixtures_guard",
            ],
        ),
    ]
    total_passed = 0
    metrics: dict[str, Any] = {}
    for label, cmd in commands:
        completed = subprocess.run(
            cmd,
            cwd=str(REPO_ROOT),
            env=clean_env(),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=900,
            check=False,
        )
        output = (completed.stdout or "") + "\n" + (completed.stderr or "")
        passed = _count_cargo_passed(output)
        metrics[f"{label}_exit"] = completed.returncode
        metrics[f"{label}_passed"] = passed
        total_passed += passed
        if completed.returncode != 0:
            metrics["exit_code"] = completed.returncode
            metrics["passed_tests"] = total_passed
            tail = output.strip().splitlines()[-30:]
            return _result(
                check_id,
                "FAIL",
                f"{' '.join(cmd)} exited {completed.returncode}",
                metrics,
                tail,
            )
        if passed == 0:
            metrics["exit_code"] = 1
            metrics["passed_tests"] = total_passed
            tail = output.strip().splitlines()[-30:]
            return _result(
                check_id,
                "FAIL",
                f"{' '.join(cmd)} matched 0 tests",
                metrics,
                tail,
            )
    metrics["exit_code"] = 0
    metrics["passed_tests"] = total_passed
    return _result(
        check_id,
        "PASS",
        f"shared client registry, 4-dialect replay fixtures, and anti-leak guard passed ({total_passed})",
        metrics,
    )


def _check_live_cli_smoke() -> CheckResult:
    check_id = "L3.live_cli_smoke"
    mcp_bin = _require_binary("kora-mcp")
    completed = subprocess.run(
        [str(mcp_bin), "--version"],
        env=clean_env(),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=15,
        check=False,
    )
    stdout = (completed.stdout or "").strip()
    detected = [name for name in CLI_NAMES if shutil.which(name)]
    metrics = {
        "version_exit": completed.returncode,
        "version_stdout": stdout,
        "detected_clis": detected,
        "detected_count": len(detected),
    }
    if completed.returncode != 0:
        return _result(
            check_id,
            "FAIL",
            f"kora-mcp --version exited {completed.returncode}",
            metrics,
            [(completed.stderr or stdout)[-1000:]],
        )
    if not stdout.startswith("kora-mcp 4."):
        return _result(
            check_id,
            "FAIL",
            f"kora-mcp --version stdout {stdout!r} does not start with 'kora-mcp 4.'",
            metrics,
        )
    return _result(
        check_id,
        "PASS",
        "kora-mcp --version is 4.x; local agent CLIs recorded",
        metrics,
    )


def _validate_schema(schema: dict[str, Any], path: str) -> list[str]:
    failures: list[str] = []
    if "oneOf" in schema or "anyOf" in schema:
        failures.append(f"{path}: schema contains oneOf/anyOf")
    ty = schema.get("type")
    if not isinstance(ty, str) or not ty:
        failures.append(f"{path}: missing string type")
        return failures
    if ty == "object":
        if schema.get("additionalProperties") is not False:
            failures.append(f"{path}: additionalProperties is not false")
        properties = schema.get("properties")
        if properties is None:
            properties = {}
        if not isinstance(properties, dict):
            failures.append(f"{path}: properties is not an object")
            properties = {}
        required = schema.get("required") or []
        if not isinstance(required, list):
            failures.append(f"{path}: required is not an array")
            required = []
        for key in required:
            if key not in properties:
                failures.append(f"{path}: required key {key!r} missing from properties")
        for key, child in properties.items():
            if not isinstance(child, dict):
                failures.append(f"{path}.{key}: property schema is not an object")
                continue
            failures.extend(_validate_schema(child, f"{path}.{key}"))
    elif ty == "array":
        items = schema.get("items")
        if not isinstance(items, dict):
            failures.append(f"{path}: array missing items object")
        else:
            item_type = items.get("type")
            if not isinstance(item_type, str) or not item_type:
                failures.append(f"{path}: array items missing concrete type")
            failures.extend(_validate_schema(items, f"{path}[]"))
    return failures


def _mcp_initialize(req_id: int, version: str = "2024-11-05") -> dict[str, Any]:
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "initialize",
        "params": {
            "protocolVersion": version,
            "capabilities": {},
            "clientInfo": {"name": "kora-qa", "version": "1.0"},
        },
    }


def _response_by_id(responses: list[dict], req_id: int) -> dict[str, Any]:
    for item in responses:
        if item.get("id") == req_id:
            return item
    raise KeyError(f"missing JSON-RPC response id={req_id}")


def _require_binary(name: str) -> Path:
    path = find_binary(name)
    if path is None or not Path(path).is_file():
        raise FileNotFoundError(f"compiled binary not found: {name}")
    return Path(path)


def _count_cargo_passed(output: str) -> int:
    matches = re.findall(r"(\d+)\s+passed", output)
    return sum(int(m) for m in matches)
