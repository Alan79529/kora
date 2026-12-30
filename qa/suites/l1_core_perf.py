"""L1 core engine, concurrency, L0 privacy, and Dreaming checks."""

from __future__ import annotations

import hashlib
import json
import sqlite3
import statistics
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

from suites.common import (
    CheckResult,
    KoraServerProc,
    find_binary,
    find_free_port,
    http_json,
    run_mcp_session,
)

OPENAI_SECRET = "sk-proj-fake1234567890abcdef123456"
GITHUB_SECRET = "ghp_1234567890abcdefghijklmnopqrstuvwx"
SECRETS = (OPENAI_SECRET, GITHUB_SECRET)

IMPORT_ROUTES = ("/v1/import/folder", "/v1/notes/import-folder")


def run(context: dict) -> list[CheckResult]:
    selected = (context or {}).get("selected_checks")
    results: list[CheckResult] = []
    if selected is None or (
        "L1.import_throughput" in selected or "L1.concurrent_health" in selected
    ):
        results.extend(_run_import_and_health())
    if selected is None or "L1.wal_multi_agent" in selected:
        results.append(_run_wal_multi_agent())
    if selected is None or "L1.l0_redaction_and_dedup" in selected:
        results.append(_run_l0_redaction_and_dedup())
    if selected is None or "L1.dream_noise_and_quality" in selected:
        results.append(_run_dream_noise_and_quality())
    return results


def _fail(check_id: str, started: float, message: str, details: list[str] | None = None, metrics: dict | None = None) -> CheckResult:
    return CheckResult(
        id=check_id,
        tier="L1",
        status="FAIL",
        duration_ms=(time.perf_counter() - started) * 1000.0,
        metrics=metrics or {},
        message=message,
        details=details or [],
    )


def _skip(check_id: str, started: float, message: str) -> CheckResult:
    return CheckResult(
        id=check_id,
        tier="L1",
        status="SKIP_ENV",
        duration_ms=(time.perf_counter() - started) * 1000.0,
        metrics={},
        message=message,
        details=[],
    )


def _binaries_or_skip(check_ids: list[str], started: float) -> tuple[Path, Path] | list[CheckResult]:
    try:
        return find_binary("kora-server"), find_binary("kora-mcp")
    except FileNotFoundError as err:
        return [_skip(check_id, started, str(err)) for check_id in check_ids]


def _p99(samples: list[float]) -> float:
    if not samples:
        return 0.0
    if len(samples) == 1:
        return samples[0]
    return float(statistics.quantiles(samples, n=100, method="inclusive")[98])


def _contains_busy(text: str) -> bool:
    lowered = text.lower()
    return "sqlite_busy" in lowered or "database is locked" in lowered or "database locked" in lowered


def _tool_payload(response: dict) -> Any:
    if "error" in response:
        return response
    result = response.get("result", response)
    if isinstance(result, dict) and result.get("isError"):
        return result
    content = result.get("content") if isinstance(result, dict) else None
    if isinstance(content, list) and content:
        text = content[0].get("text") if isinstance(content[0], dict) else None
        if isinstance(text, str):
            try:
                return json.loads(text)
            except json.JSONDecodeError:
                return text
    return result


def _mcp_initialize_requests() -> list[dict]:
    return [
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "kora-qa-l1", "version": "1.0"},
            },
        },
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
    ]


def _write_bilingual_corpus(folder: Path, file_count: int = 40, total_bytes: int = 1_000_000) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    per_file = max(1024, total_bytes // file_count)
    filler_unit = (
        "Kora bilingual note: Multi-UAV 辅助的 MEC 场景 uses SQLite WAL, "
        "prefix-stable briefing, and local hybrid retrieval. "
    )
    for index in range(file_count):
        title = f"QA Import {index:02d} 双语笔记"
        header = f"# {title}\n\nSpace note {index} about MAPPO 与本地记忆。\n\n"
        body = header
        while len(body.encode("utf-8")) < per_file:
            body += filler_unit
        (folder / f"note-{index:02d}.md").write_text(body, encoding="utf-8")


def _post_import(base_url: str, folder: Path) -> tuple[int, dict | list | str, str]:
    payload = {"path": str(folder), "max_files": 500}
    last_status = 0
    last_body: dict | list | str = ""
    last_route = IMPORT_ROUTES[0]
    for route in IMPORT_ROUTES:
        status, body = http_json("POST", f"{base_url}{route}", payload, timeout=30.0)
        last_status, last_body, last_route = status, body, route
        if status != 404:
            return status, body, route
    return last_status, last_body, last_route


def _run_import_and_health() -> list[CheckResult]:
    started = time.perf_counter()
    binaries = _binaries_or_skip(["L1.import_throughput", "L1.concurrent_health"], started)
    if isinstance(binaries, list):
        return binaries

    details: list[str] = []
    try:
        with tempfile.TemporaryDirectory(prefix="kora-qa-l1-import-") as tmp:
            root = Path(tmp)
            vault = root / "vault"
            corpus = root / "corpus"
            vault.mkdir()
            _write_bilingual_corpus(corpus)
            corpus_bytes = sum(path.stat().st_size for path in corpus.glob("*.md"))
            health_latencies: list[float] = []
            health_errors = 0
            stop = threading.Event()

            with KoraServerProc(vault, port=find_free_port()) as server:
                def poll_health() -> None:
                    nonlocal health_errors
                    while not stop.is_set():
                        t0 = time.perf_counter()
                        status, body = http_json("GET", f"{server.base_url}/health", timeout=2.0)
                        elapsed_ms = (time.perf_counter() - t0) * 1000.0
                        health_latencies.append(elapsed_ms)
                        if status != 200:
                            health_errors += 1
                            details.append(f"health status={status} body={body!r}")
                        stop.wait(0.025)

                worker = threading.Thread(target=poll_health, name="kora-qa-health", daemon=True)
                worker.start()
                try:
                    t_import = time.perf_counter()
                    status, first, route = _post_import(server.base_url, corpus)
                    import_elapsed_s = time.perf_counter() - t_import
                    status2, second, _ = _post_import(server.base_url, corpus)
                finally:
                    stop.set()
                    worker.join(timeout=2.0)

            imported = first.get("imported") if isinstance(first, dict) else None
            failed = first.get("failed") if isinstance(first, dict) else None
            reimported = second.get("imported") if isinstance(second, dict) else None
            health_p99_ms = _p99(health_latencies)
            metrics_import = {
                "import_elapsed_s": round(import_elapsed_s, 4),
                "imported": imported,
                "failed": failed,
                "reimport_new_notes": reimported,
                "corpus_bytes": corpus_bytes,
                "file_count": 40,
                "route": route,
            }
            metrics_health = {
                "health_p99_ms": round(health_p99_ms, 3),
                "health_errors": health_errors,
                "health_samples": len(health_latencies),
            }
            duration_ms = (time.perf_counter() - started) * 1000.0

            import_ok = (
                status == 200
                and isinstance(first, dict)
                and imported == 40
                and failed == 0
                and import_elapsed_s < 1.5
                and status2 == 200
                and isinstance(second, dict)
                and reimported == 0
            )
            health_ok = health_errors == 0 and health_p99_ms < 100.0 and len(health_latencies) > 0
            import_details = list(details)
            if not import_ok:
                import_details.append(f"first={first!r} second={second!r} status={status}/{status2}")
            health_details = list(details)
            if not health_ok:
                health_details.append(
                    f"p99={health_p99_ms:.3f} errors={health_errors} samples={len(health_latencies)}"
                )
            return [
                CheckResult(
                    id="L1.import_throughput",
                    tier="L1",
                    status="PASS" if import_ok else "FAIL",
                    duration_ms=duration_ms,
                    metrics=metrics_import,
                    message=(
                        f"imported {imported} notes in {import_elapsed_s:.3f}s; reimport={reimported}"
                        if import_ok
                        else "bulk import missed throughput or idempotency thresholds"
                    ),
                    details=import_details,
                ),
                CheckResult(
                    id="L1.concurrent_health",
                    tier="L1",
                    status="PASS" if health_ok else "FAIL",
                    duration_ms=duration_ms,
                    metrics=metrics_health,
                    message=(
                        f"/health p99 {health_p99_ms:.2f} ms across {len(health_latencies)} samples"
                        if health_ok
                        else "concurrent /health missed p99 or error-rate thresholds"
                    ),
                    details=health_details,
                ),
            ]
    except Exception as err:  # noqa: BLE001
        return [
            _fail("L1.import_throughput", started, f"import/health suite crashed: {err}"),
            _fail("L1.concurrent_health", started, f"import/health suite crashed: {err}"),
        ]


def _run_wal_multi_agent() -> CheckResult:
    started = time.perf_counter()
    binaries = _binaries_or_skip(["L1.wal_multi_agent"], started)
    if isinstance(binaries, list):
        return binaries[0]
    _server_bin, mcp_bin = binaries
    errors: list[str] = []
    busy_hits = 0

    try:
        with tempfile.TemporaryDirectory(prefix="kora-qa-l1-wal-") as tmp:
            vault = Path(tmp) / "vault"
            vault.mkdir()
            with KoraServerProc(vault, port=find_free_port()) as server:
                def mcp_worker(index: int) -> None:
                    nonlocal busy_hits
                    requests = _mcp_initialize_requests()
                    requests.extend(
                        [
                            {
                                "jsonrpc": "2.0",
                                "id": 2,
                                "method": "tools/call",
                                "params": {
                                    "name": "kora_context",
                                    "arguments": {"budget_tokens": 600},
                                },
                            },
                            {
                                "jsonrpc": "2.0",
                                "id": 3,
                                "method": "tools/call",
                                "params": {
                                    "name": "kora_write",
                                    "arguments": {
                                        "title": f"WAL agent {index}",
                                        "body": f"Concurrent WAL write from agent {index} 并发写入。",
                                        "space": "general",
                                    },
                                },
                            },
                            {
                                "jsonrpc": "2.0",
                                "id": 4,
                                "method": "tools/call",
                                "params": {
                                    "name": "kora_find",
                                    "arguments": {"query": f"WAL agent {index}", "limit": 5},
                                },
                            },
                        ]
                    )
                    try:
                        responses, non_json = run_mcp_session(mcp_bin, vault, requests)
                    except Exception as err:  # noqa: BLE001
                        errors.append(f"mcp[{index}] crashed: {err}")
                        if _contains_busy(str(err)):
                            busy_hits += 1
                        return
                    if non_json:
                        errors.append(f"mcp[{index}] non-JSON stdout: {non_json}")
                    blob = json.dumps(responses, ensure_ascii=False)
                    if _contains_busy(blob):
                        busy_hits += 1
                        errors.append(f"mcp[{index}] SQLITE_BUSY in responses")
                    for response in responses:
                        if "error" in response:
                            errors.append(f"mcp[{index}] rpc error: {response['error']}")
                        payload = _tool_payload(response)
                        if isinstance(payload, dict) and payload.get("isError"):
                            errors.append(f"mcp[{index}] tool error: {payload}")

                threads = [
                    threading.Thread(target=mcp_worker, args=(index,), name=f"mcp-{index}")
                    for index in range(4)
                ]
                for thread in threads:
                    thread.start()
                for _ in range(20):
                    for path in ("/v1/notes", "/v1/memories"):
                        status, body = http_json("GET", f"{server.base_url}{path}", timeout=10.0)
                        text = body if isinstance(body, str) else json.dumps(body, ensure_ascii=False)
                        if status != 200:
                            errors.append(f"HTTP {path} status={status} body={text}")
                        if _contains_busy(text):
                            busy_hits += 1
                            errors.append(f"HTTP {path} SQLITE_BUSY")
                for thread in threads:
                    thread.join(timeout=30)
                    if thread.is_alive():
                        errors.append(f"{thread.name} did not finish")
    except Exception as err:  # noqa: BLE001
        return _fail("L1.wal_multi_agent", started, f"WAL suite crashed: {err}")

    ok = not errors and busy_hits == 0
    return CheckResult(
        id="L1.wal_multi_agent",
        tier="L1",
        status="PASS" if ok else "FAIL",
        duration_ms=(time.perf_counter() - started) * 1000.0,
        metrics={"errors": len(errors), "sqlite_busy": busy_hits, "mcp_agents": 4, "http_loops": 20},
        message="4 MCP agents and HTTP reads shared WAL cleanly" if ok else "WAL concurrency errors observed",
        details=errors[:40],
    )


def _write_text(path: Path, contents: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(contents, encoding="utf-8")


def _write_l0_fixtures(home: Path) -> None:
    _write_text(
        home / ".gemini" / "antigravity" / "brain" / "s1" / ".system_generated" / "logs" / "transcript.jsonl",
        (
            '{"step_index":0,"source":"USER","type":"USER_INPUT","created_at":"2026-12-27T00:00:00Z",'
            f'"content":"Keep vault notes local and never store {OPENAI_SECRET}"}}\n'
            '{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-27T00:00:01Z",'
            '"content":"Stored the preference after redaction."}\n'
        ),
    )
    # Collector walks agent-transcripts/<session>/*.jsonl, so use the realistic nested layout.
    _write_text(
        home / ".cursor" / "projects" / "p1" / "agent-transcripts" / "c1" / "c1.jsonl",
        (
            '{"role":"user","message":{"content":[{"type":"text","text":"Search MAPPO notes and ignore '
            + GITHUB_SECRET
            + '"}]}}\n'
            '{"role":"assistant","message":{"content":"Found the MAPPO note"}}\n'
        ),
    )
    history = json.dumps(
        [
            {
                "id": "utt-1",
                "created_at": "2026-12-27T00:01:00Z",
                "text": f"raw token {OPENAI_SECRET}",
                "edited_text": f"Edited MAPPO utterance {OPENAI_SECRET}",
                "duration_ms": 1200,
                "model": "v6",
            }
        ],
        ensure_ascii=False,
    )
    _write_text(home / ".whisperflow" / "history.json", history)
    _write_text(home / "WhisperFlow" / "history.json", history)
    _write_text(
        home / ".codex" / "sessions" / "2026" / "12" / "27" / "rollout-1.jsonl",
        (
            '{"type":"session_meta","timestamp":"2026-12-27T01:00:00Z","payload":{"id":"codex-sess-1"}}\n'
            '{"type":"event_msg","timestamp":"2026-12-27T01:00:01Z","payload":{"type":"user_message",'
            f'"message":"Always run clippy with {OPENAI_SECRET}"}}}}\n'
            '{"type":"event_msg","timestamp":"2026-12-27T01:00:03Z","payload":{"type":"agent_message",'
            '"message":"Understood, clippy warnings are denied."}}\n'
        ),
    )
    _write_text(
        home / ".claude" / "projects" / "p1" / "cl1.jsonl",
        (
            '{"type":"user","sessionId":"claude-1","timestamp":"2026-12-27T02:00:01Z",'
            f'"message":{{"role":"user","content":"Prefer SQLite WAL with {GITHUB_SECRET}"}}}}\n'
            '{"type":"assistant","sessionId":"claude-1","timestamp":"2026-12-27T02:00:02Z",'
            '"message":{"role":"assistant","content":[{"type":"text","text":"Enabled WAL mode."}]}}\n'
        ),
    )
    _write_text(
        home / ".workbuddy" / "projects" / "p1" / "wb1.jsonl",
        (
            '{"type":"message","role":"user","sessionId":"wb-1","timestamp":"2026-12-27T03:00:02Z",'
            f'"content":"Keep desktop boot under 200ms and drop {GITHUB_SECRET}."}}\n'
            '{"type":"message","role":"assistant","sessionId":"wb-1","timestamp":"2026-12-27T03:00:03Z",'
            '"content":[{"type":"output_text","text":"Binding loopback asynchronously."}]}\n'
        ),
    )


def _sqlite_contents(db_path: Path) -> list[str]:
    conn = sqlite3.connect(str(db_path), timeout=5.0)
    try:
        conn.execute("PRAGMA busy_timeout=5000")
        rows = conn.execute("SELECT content FROM raw_events").fetchall()
        return [str(row[0]) for row in rows]
    finally:
        conn.close()


def _run_l0_redaction_and_dedup() -> CheckResult:
    started = time.perf_counter()
    binaries = _binaries_or_skip(["L1.l0_redaction_and_dedup"], started)
    if isinstance(binaries, list):
        return binaries[0]
    details: list[str] = []
    try:
        with tempfile.TemporaryDirectory(prefix="kora-qa-l1-l0-") as tmp:
            root = Path(tmp)
            vault = root / "vault"
            fake_home = root / "home"
            vault.mkdir()
            fake_home.mkdir()
            _write_l0_fixtures(fake_home)
            extra_env = {
                "USERPROFILE": str(fake_home),
                "HOME": str(fake_home),
                "LOCALAPPDATA": str(fake_home),
                "HF_HOME": str(fake_home / "hf"),
            }
            with KoraServerProc(vault, port=find_free_port(), extra_env=extra_env) as server:
                status1, first = http_json("POST", f"{server.base_url}/v1/ingest/sync", {}, timeout=30.0)
                status2, second = http_json("POST", f"{server.base_url}/v1/ingest/sync", {}, timeout=30.0)
            db_path = vault / "index" / "kora.sqlite"
            contents = _sqlite_contents(db_path) if db_path.is_file() else []
    except Exception as err:  # noqa: BLE001
        return _fail("L1.l0_redaction_and_dedup", started, f"L0 suite crashed: {err}")

    inserted = first.get("inserted") if isinstance(first, dict) else None
    second_inserted = second.get("inserted") if isinstance(second, dict) else None
    joined = "\n".join(contents)
    raw_hits = [secret for secret in SECRETS if secret in joined]
    redacted_present = "[REDACTED]" in joined
    if status1 != 200:
        details.append(f"first sync status={status1} body={first!r}")
    if status2 != 200:
        details.append(f"second sync status={status2} body={second!r}")
    if raw_hits:
        details.append(f"raw secrets remained: {raw_hits}")
    if not redacted_present:
        details.append("no [REDACTED] marker found in raw_events")
    if not contents:
        details.append(f"sqlite missing or empty at {db_path}")

    ok = (
        status1 == 200
        and status2 == 200
        and isinstance(inserted, int)
        and inserted >= 6
        and second_inserted == 0
        and not raw_hits
        and redacted_present
        and len(contents) >= 6
    )
    return CheckResult(
        id="L1.l0_redaction_and_dedup",
        tier="L1",
        status="PASS" if ok else "FAIL",
        duration_ms=(time.perf_counter() - started) * 1000.0,
        metrics={
            "inserted": inserted,
            "second_inserted": second_inserted,
            "raw_event_rows": len(contents),
            "raw_secret_hits": len(raw_hits),
            "redacted_present": redacted_present,
        },
        message=(
            f"ingested {inserted} redacted L0 events; re-scan inserted {second_inserted}"
            if ok
            else "L0 redaction or dedup assertions failed"
        ),
        details=details,
    )


def _seed_raw_events(db_path: Path, events: list[dict[str, Any]]) -> None:
    conn = sqlite3.connect(str(db_path), timeout=5.0)
    try:
        conn.execute("PRAGMA busy_timeout=5000")
        conn.execute("PRAGMA journal_mode=WAL")
        for event in events:
            conn.execute(
                """
                INSERT OR IGNORE INTO raw_events (
                    id, source, session_id, seq, role, space, content, content_hash,
                    metadata_json, event_time, ingested_at, consolidated
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
                """,
                (
                    event["id"],
                    event["source"],
                    event["session_id"],
                    event["seq"],
                    event["role"],
                    event.get("space", "general"),
                    event["content"],
                    event["content_hash"],
                    "{}",
                    event["event_time"],
                    event["event_time"],
                ),
            )
        conn.commit()
    finally:
        conn.close()


def _dream_event(event_id: str, source: str, seq: int, role: str, content: str, when: str) -> dict[str, Any]:
    return {
        "id": event_id,
        "source": source,
        "session_id": "sess-dream",
        "seq": seq,
        "role": role,
        "content": content,
        "content_hash": hashlib.sha256(content.encode("utf-8")).hexdigest(),
        "event_time": when,
    }


def _run_dream_noise_and_quality() -> CheckResult:
    started = time.perf_counter()
    binaries = _binaries_or_skip(["L1.dream_noise_and_quality"], started)
    if isinstance(binaries, list):
        return binaries[0]
    _server_bin, mcp_bin = binaries
    details: list[str] = []
    try:
        with tempfile.TemporaryDirectory(prefix="kora-qa-l1-dream-") as tmp:
            vault = Path(tmp) / "vault"
            vault.mkdir()
            with KoraServerProc(vault, port=find_free_port()):
                pass
            db_path = vault / "index" / "kora.sqlite"
            code_dump = "Here is the file:\n```rust\n" + ("fn a() {}\n" * 80) + "```"
            _seed_raw_events(
                db_path,
                [
                    _dream_event(
                        "evt_noise_ack_env",
                        "antigravity",
                        0,
                        "user",
                        "<USER_REQUEST>可以，你可以改</USER_REQUEST><ADDITIONAL_METADATA>t</ADDITIONAL_METADATA>",
                        "2026-12-27T00:00:00.000Z",
                    ),
                    _dream_event(
                        "evt_noise_code",
                        "antigravity",
                        1,
                        "assistant",
                        code_dump,
                        "2026-12-27T00:00:01.000Z",
                    ),
                    _dream_event(
                        "evt_noise_trace",
                        "cursor",
                        2,
                        "user",
                        "Traceback (most recent call last):\n  File qa.py, line 1, in <module>",
                        "2026-12-27T00:00:02.000Z",
                    ),
                    _dream_event(
                        "evt_noise_diff",
                        "cursor",
                        3,
                        "user",
                        "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n",
                        "2026-12-27T00:00:03.000Z",
                    ),
                    _dream_event(
                        "evt_signal_pref",
                        "antigravity",
                        4,
                        "user",
                        "以后写论文段落都先发我审核再写下一段，不要写防御性套话。",
                        "2026-12-27T00:01:00.000Z",
                    ),
                ],
            )
            pull_requests = _mcp_initialize_requests()
            pull_requests.append(
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {"name": "kora_dream", "arguments": {"action": "pull"}},
                }
            )
            pull_responses, pull_non_json = run_mcp_session(mcp_bin, vault, pull_requests)
            if pull_non_json:
                details.append(f"pull non-JSON stdout: {pull_non_json}")
            pull_payload = _tool_payload(pull_responses[-1]) if pull_responses else {}
            if not isinstance(pull_payload, dict):
                return _fail(
                    "L1.dream_noise_and_quality",
                    started,
                    "kora_dream pull did not return JSON",
                    details + [repr(pull_payload)],
                )
            event_ids = list(pull_payload.get("event_ids") or [])
            skipped = list(pull_payload.get("skipped_noise_ids") or [])
            overlong = "这是一段没有提炼的长文章原文。" * 40
            commit_requests = _mcp_initialize_requests()
            commit_requests.append(
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "kora_dream",
                        "arguments": {
                            "action": "commit",
                            "event_ids": event_ids,
                            "proposals": [
                                {
                                    "text": "```rust\nfn main() { println!(\"junk\"); }\n```",
                                    "kind": "fact",
                                    "space": "general",
                                },
                                {
                                    "text": overlong,
                                    "kind": "conclusion",
                                    "space": "general",
                                },
                                {
                                    "text": "写论文每段先发给我审核通过后再写下一段，避免防御性套话。",
                                    "kind": "preference",
                                    "space": "general",
                                },
                            ],
                            "agent": "kora-qa",
                        },
                    },
                }
            )
            commit_responses, commit_non_json = run_mcp_session(mcp_bin, vault, commit_requests)
            if commit_non_json:
                details.append(f"commit non-JSON stdout: {commit_non_json}")
            commit_payload = _tool_payload(commit_responses[-1]) if commit_responses else {}
            follow_requests = _mcp_initialize_requests()
            follow_requests.append(
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {"name": "kora_dream", "arguments": {"action": "pull"}},
                }
            )
            follow_responses, follow_non_json = run_mcp_session(mcp_bin, vault, follow_requests)
            if follow_non_json:
                details.append(f"follow-up pull non-JSON stdout: {follow_non_json}")
            follow_payload = _tool_payload(follow_responses[-1]) if follow_responses else {}
    except Exception as err:  # noqa: BLE001
        return _fail("L1.dream_noise_and_quality", started, f"Dreaming suite crashed: {err}")

    if not isinstance(commit_payload, dict):
        return _fail(
            "L1.dream_noise_and_quality",
            started,
            "kora_dream commit did not return JSON",
            details + [repr(commit_payload)],
        )
    if not isinstance(follow_payload, dict):
        return _fail(
            "L1.dream_noise_and_quality",
            started,
            "follow-up kora_dream pull did not return JSON",
            details + [repr(follow_payload)],
        )

    skipped_count = len(skipped)
    rejected = commit_payload.get("rejected_low_quality") or []
    created = commit_payload.get("proposals_created") or []
    rejected_count = len(rejected) if isinstance(rejected, list) else rejected
    created_count = len(created) if isinstance(created, list) else created
    pending = follow_payload.get("pending_raw_count")
    ok = (
        skipped_count >= 4
        and rejected_count == 2
        and created_count == 1
        and pending == 0
        and not details
    )
    if skipped_count < 4:
        details.append(f"skipped_noise_ids={skipped}")
    if rejected_count != 2:
        details.append(f"rejected_low_quality={rejected!r}")
    if created_count != 1:
        details.append(f"proposals_created={created!r}")
    if pending != 0:
        details.append(f"pending_raw_count={pending!r}")
    return CheckResult(
        id="L1.dream_noise_and_quality",
        tier="L1",
        status="PASS" if ok else "FAIL",
        duration_ms=(time.perf_counter() - started) * 1000.0,
        metrics={
            "skipped_noise_ids": skipped_count,
            "rejected_low_quality": rejected_count,
            "proposals_created": created_count,
            "pending_raw_count": pending,
            "pulled_event_ids": len(event_ids),
        },
        message=(
            "Dreaming skipped noise, rejected junk proposals, and drained the backlog"
            if ok
            else "Dreaming noise/quality assertions failed"
        ),
        details=details,
    )
