"""L4 Kora-QA: Playwright frontend E2E journeys and DOM geometry/copy invariants."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import tempfile
import time
import traceback
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

try:
    from .common import (
        REPO_ROOT,
        CheckResult,
        KoraServerProc,
        clean_env,
        find_binary,
        find_free_port,
        http_json,
    )
except ImportError:  # pragma: no cover - script-style import fallback
    from common import (  # type: ignore
        REPO_ROOT,
        CheckResult,
        KoraServerProc,
        clean_env,
        find_binary,
        find_free_port,
        http_json,
    )

TIER = "L4"
CHECK_IDS = (
    "L4.e2e_journeys",
    "L4.zero_console_errors",
    "L4.zero_horizontal_overflow",
    "L4.button_aspect_guard",
    "L4.badge_alignment_guard",
    "L4.zero_code_leak_guard",
)
L0_SOURCES = (
    "antigravity",
    "cursor",
    "whisperflow",
    "codex",
    "claude_code",
    "workbuddy",
)
_HTTP_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def run(context: dict) -> list[CheckResult]:
    started = time.perf_counter()
    try:
        return _run_suite(context or {}, started)
    except Exception as exc:  # noqa: BLE001 - QA harness must never crash the runner
        duration_ms = (time.perf_counter() - started) * 1000.0
        details = traceback.format_exc().splitlines()[-16:]
        return [
            _result(
                check_id,
                "FAIL",
                duration_ms,
                f"L4 suite crashed: {type(exc).__name__}: {exc}",
                details=details,
            )
            for check_id in CHECK_IDS
        ]


def _result(
    check_id: str,
    status: str,
    duration_ms: float,
    message: str,
    metrics: dict[str, Any] | None = None,
    details: list[str] | None = None,
) -> CheckResult:
    return CheckResult(
        id=check_id,
        tier=TIER,
        status=status,
        duration_ms=duration_ms,
        metrics=metrics or {},
        message=message,
        details=details or [],
    )


def _run_suite(context: dict, started: float) -> list[CheckResult]:
    try:
        find_binary("kora-server")
    except FileNotFoundError as err:
        duration_ms = (time.perf_counter() - started) * 1000.0
        return [
            _result(check_id, "SKIP_ENV", duration_ms, str(err))
            for check_id in CHECK_IDS
        ]

    artifact_dir = Path(str(context.get("artifact_dir") or tempfile.mkdtemp(prefix="kora-qa-l4-art-")))
    screenshot_dir = Path(str(context.get("screenshot_dir") or (artifact_dir / "screenshots")))
    artifact_dir.mkdir(parents=True, exist_ok=True)
    screenshot_dir.mkdir(parents=True, exist_ok=True)
    report_path = artifact_dir / "l4_report.json"
    if report_path.exists():
        report_path.unlink()

    vite_proc: subprocess.Popen[str] | None = None
    details: list[str] = []
    report: dict[str, Any] = {}
    playwright_exit = 1
    playwright_output = ""

    with tempfile.TemporaryDirectory(prefix="kora-qa-l4-") as tmp:
        root = Path(tmp)
        vault = root / "vault"
        fake_home = root / "home"
        vault.mkdir()
        fake_home.mkdir()
        extra_env = {
            "USERPROFILE": str(fake_home),
            "HOME": str(fake_home),
            "LOCALAPPDATA": str(fake_home),
            "HF_HOME": str(fake_home / "hf"),
        }
        try:
            with KoraServerProc(vault, port=find_free_port(), extra_env=extra_env) as server:
                _seed_vault(server.base_url, vault)
                web_port = find_free_port()
                vite_proc = _start_vite(web_port, server.base_url)
                web_url = f"http://127.0.0.1:{web_port}"
                _wait_http_ok(web_url, timeout_s=45.0)
                playwright_exit, playwright_output = _run_playwright(
                    web_url=web_url,
                    screenshot_dir=screenshot_dir,
                    report_path=report_path,
                )
                if report_path.is_file():
                    report = json.loads(report_path.read_text(encoding="utf-8"))
                else:
                    details.append("l4_report.json was not written")
                if playwright_exit != 0:
                    details.append(f"playwright exited {playwright_exit}")
                    details.extend(_tail_lines(playwright_output, 24))
        finally:
            _terminate_proc(vite_proc)

    duration_ms = (time.perf_counter() - started) * 1000.0
    return _map_report(report, duration_ms, playwright_exit, details)


def _seed_vault(base_url: str, vault: Path) -> None:
    notes = (
        (
            "QA Hub",
            "Hub note linking [[QA Linked Note]] and [[QA Graph Node]] for split preview.",
        ),
        (
            "QA Linked Note",
            "Linked note that points back to [[QA Hub]] so backlinks render.",
        ),
        (
            "QA Graph Node",
            "Graph seed note connected to [[QA Hub]] and [[QA Notes Index]].",
        ),
        (
            "QA Notes Index",
            "Index note covering [[QA Hub]], [[QA Linked Note]], and [[QA Voice Primer]].",
        ),
        (
            "QA Voice Primer",
            "Voice primer note referencing [[QA Notes Index]] and local glossary terms.",
        ),
        (
            "QA Settings Primer",
            "Settings primer note linking [[QA Hub]] for the isolated demo vault.",
        ),
    )
    for title, body in notes:
        _expect_created(
            "POST",
            f"{base_url}/v1/notes",
            {"title": title, "body": body, "space": "general", "tags": ["qa"], "source": "human"},
        )

    pinned = (
        ("profile", "Local-first personal context researcher working on bilingual retrieval."),
        ("preference", "Prefer concise bilingual notes with tables for design comparisons."),
        ("principle", "Keep inbox memories out of compiled briefings until a human approves them."),
    )
    pinned_ids: list[str] = []
    for kind, text in pinned:
        created = _expect_created(
            "POST",
            f"{base_url}/v1/memories",
            {
                "text": text,
                "kind": kind,
                "space": "general",
                "source_agent": "human",
                "pinned": True,
            },
        )
        memory_id = str(created["id"])
        pinned_ids.append(memory_id)
        _expect_ok("POST", f"{base_url}/v1/memories/{memory_id}/pin", {"pinned": True})

    active = (
        ("conclusion", "SQLite WAL keeps concurrent readers responsive during local ingest."),
        ("fact", "The desktop window binds loopback before the vault engine finishes loading."),
        ("conclusion", "Hybrid FTS and local embeddings fuse ranks without a cloud model."),
    )
    active_ids: list[str] = []
    for kind, text in active:
        created = _expect_created(
            "POST",
            f"{base_url}/v1/memories",
            {
                "text": text,
                "kind": kind,
                "space": "general",
                "source_agent": "human",
                "pinned": False,
            },
        )
        active_ids.append(str(created["id"]))

    proposal_a = _expect_created(
        "POST",
        f"{base_url}/v1/memories/propose",
        {
            "text": "A remote hosted database should replace the local personal vault.",
            "kind": "preference",
            "space": "general",
            "source_agent": "kora-qa",
        },
    )
    proposal_b = _expect_created(
        "POST",
        f"{base_url}/v1/memories/propose",
        {
            "text": "Briefing order may follow recency instead of kind and identifier.",
            "kind": "principle",
            "space": "general",
            "source_agent": "kora-qa",
        },
    )

    db_path = vault / "index" / "kora.sqlite"
    _insert_relations(
        db_path,
        [
            (str(proposal_a["id"]), pinned_ids[1], "CONTRADICT"),
            (str(proposal_b["id"]), pinned_ids[2], "SUPERSEDE"),
            (str(proposal_b["id"]), active_ids[1], "COMPLEMENT"),
        ],
    )
    _insert_raw_events(db_path)
    _expect_ok("POST", f"{base_url}/v1/graph/rebuild", {})


def _insert_relations(db_path: Path, edges: list[tuple[str, str, str]]) -> None:
    conn = sqlite3.connect(str(db_path), timeout=5.0)
    try:
        conn.execute("PRAGMA busy_timeout=5000")
        conn.execute("PRAGMA foreign_keys=ON")
        now = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        for src_id, dst_id, relation in edges:
            conn.execute(
                """
                INSERT OR IGNORE INTO memory_relations
                    (src_id, dst_id, view, relation, confidence, created_at)
                VALUES (?, ?, 'semantic', ?, 0.93, ?)
                """,
                (src_id, dst_id, relation, now),
            )
        conn.commit()
    finally:
        conn.close()


def _insert_raw_events(db_path: Path) -> None:
    conn = sqlite3.connect(str(db_path), timeout=5.0)
    try:
        conn.execute("PRAGMA busy_timeout=5000")
        now = "2026-12-27T04:00:00.000Z"
        for index, source in enumerate(L0_SOURCES):
            content = f"Synthetic {source} session prefers local vault notes and bilingual search."
            conn.execute(
                """
                INSERT OR IGNORE INTO raw_events (
                    id, source, session_id, seq, role, space, content, content_hash,
                    metadata_json, event_time, ingested_at, consolidated
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
                """,
                (
                    f"evt_l4_{source}",
                    source,
                    f"sess-l4-{source}",
                    index,
                    "user",
                    "general",
                    content,
                    hashlib.sha256(content.encode("utf-8")).hexdigest(),
                    "{}",
                    now,
                    now,
                ),
            )
        conn.commit()
    finally:
        conn.close()


def _start_vite(web_port: int, api_url: str) -> subprocess.Popen[str]:
    desktop = REPO_ROOT / "apps" / "kora-desktop"
    npx = _npx()
    env = clean_env(
        {
            "VITE_KORA_API_URL": api_url,
            "BROWSER": "none",
        }
    )
    kwargs: dict[str, Any] = {
        "cwd": str(desktop),
        "env": env,
        "stdout": subprocess.PIPE,
        "stderr": subprocess.PIPE,
        "text": True,
        "encoding": "utf-8",
        "errors": "replace",
    }
    if os.name == "nt":
        kwargs["creationflags"] = subprocess.CREATE_NEW_PROCESS_GROUP
    return subprocess.Popen(
        [npx, "vite", "--host", "127.0.0.1", "--port", str(web_port), "--strictPort"],
        **kwargs,
    )


def _run_playwright(web_url: str, screenshot_dir: Path, report_path: Path) -> tuple[int, str]:
    e2e_dir = REPO_ROOT / "qa" / "e2e"
    env = clean_env(
        {
            "KORA_QA_WEB_URL": web_url,
            "KORA_QA_SCREENSHOT_DIR": str(screenshot_dir),
            "KORA_QA_REPORT_PATH": str(report_path),
            "PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD": "1",
        }
    )
    completed = subprocess.run(
        [_npx(), "playwright", "test"],
        cwd=str(e2e_dir),
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=360,
        check=False,
    )
    output = (completed.stdout or "") + "\n" + (completed.stderr or "")
    return int(completed.returncode), output


def _wait_http_ok(url: str, timeout_s: float) -> None:
    deadline = time.monotonic() + timeout_s
    last_error = "no response"
    while time.monotonic() < deadline:
        try:
            request = urllib.request.Request(url, method="GET")
            with _HTTP_OPENER.open(request, timeout=1.5) as response:
                if int(response.status) == 200:
                    return
                last_error = f"status={response.status}"
        except (urllib.error.URLError, TimeoutError, OSError) as err:
            last_error = str(err)
        time.sleep(0.15)
    raise TimeoutError(f"{url} did not return 200 within {timeout_s:.0f}s ({last_error})")


def _map_report(
    report: dict[str, Any],
    duration_ms: float,
    playwright_exit: int,
    details: list[str],
) -> list[CheckResult]:
    journeys_ok = bool(report.get("journeys_ok")) and playwright_exit == 0
    console_errors = _as_list(report.get("console_errors"))
    overflow = _as_list(report.get("overflow_violations"))
    aspect = _as_list(report.get("aspect_violations"))
    badges = _as_list(report.get("badge_violations"))
    leaks = _as_list(report.get("code_leak_violations"))
    screenshots = _as_list(report.get("screenshots"))
    shared = {
        "playwright_exit": playwright_exit,
        "screenshots": len(screenshots),
        "journeys_ok": journeys_ok,
    }
    mapping = (
        (
            "L4.e2e_journeys",
            journeys_ok,
            {**shared, "journey_failures": 0 if journeys_ok else 1},
            "Playwright journeys completed across 4 quadrants"
            if journeys_ok
            else "Playwright journeys failed",
            details + ([] if journeys_ok else ["journeys_ok is false"]),
        ),
        (
            "L4.zero_console_errors",
            not console_errors,
            {**shared, "console_errors": len(console_errors)},
            "Zero console, page, and 5xx errors"
            if not console_errors
            else "Console, page, or 5xx errors observed",
            console_errors[:40],
        ),
        (
            "L4.zero_horizontal_overflow",
            not overflow,
            {**shared, "overflow_violations": len(overflow)},
            "No horizontal overflow on visited screens"
            if not overflow
            else "Horizontal overflow observed",
            overflow[:40],
        ),
        (
            "L4.button_aspect_guard",
            not aspect,
            {**shared, "aspect_violations": len(aspect)},
            "Visible text buttons and pills stayed compact"
            if not aspect
            else "Button or pill aspect violations observed",
            aspect[:40],
        ),
        (
            "L4.badge_alignment_guard",
            not badges,
            {**shared, "badge_violations": len(badges)},
            "Pending relation pills stayed aligned"
            if not badges
            else "Relation pill alignment violations observed",
            badges[:40],
        ),
        (
            "L4.zero_code_leak_guard",
            not leaks,
            {**shared, "code_leak_violations": len(leaks)},
            "User-facing UI stayed free of raw tool names and enum codes"
            if not leaks
            else "Raw code or enum copy leaked into the UI",
            leaks[:40],
        ),
    )
    results: list[CheckResult] = []
    for check_id, ok, metrics, message, check_details in mapping:
        results.append(
            _result(
                check_id,
                "PASS" if ok else "FAIL",
                duration_ms,
                message,
                metrics=metrics,
                details=list(check_details),
            )
        )
    return results


def _expect_created(method: str, url: str, payload: dict[str, Any]) -> dict[str, Any]:
    status, body = http_json(method, url, payload, timeout=20.0)
    if status not in (200, 201) or not isinstance(body, dict):
        raise RuntimeError(f"{method} {url} failed status={status} body={body!r}")
    return body


def _expect_ok(method: str, url: str, payload: dict[str, Any] | None = None) -> dict | list | str:
    status, body = http_json(method, url, payload, timeout=20.0)
    if status != 200:
        raise RuntimeError(f"{method} {url} failed status={status} body={body!r}")
    return body


def _npx() -> str:
    for name in ("npx.cmd", "npx"):
        found = shutil.which(name)
        if found:
            return found
    return "npx.cmd" if os.name == "nt" else "npx"


def _terminate_proc(proc: subprocess.Popen[str] | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        if os.name == "nt":
            subprocess.run(
                ["taskkill", "/PID", str(proc.pid), "/T", "/F"],
                env=clean_env(),
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                check=False,
            )
        else:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
    for stream in (proc.stdout, proc.stderr):
        if stream is not None:
            try:
                stream.close()
            except OSError:
                pass


def _as_list(value: Any) -> list[str]:
    if isinstance(value, list):
        return [str(item) for item in value]
    return []


def _tail_lines(text: str, count: int) -> list[str]:
    lines = [line for line in text.splitlines() if line.strip()]
    return lines[-count:]
