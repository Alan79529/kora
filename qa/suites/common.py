"""Shared stdlib helpers for Kora-QA suites."""

from __future__ import annotations

import json
import os
import socket
import subprocess
import time
import urllib.error
import urllib.request
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]

_PROXY_KEYS = (
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
)

_HTTP_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))


@dataclass
class CheckResult:
    id: str
    tier: str
    status: str
    duration_ms: float
    metrics: dict[str, Any] = field(default_factory=dict)
    message: str = ""
    details: list[str] = field(default_factory=list)

    def to_dict(self) -> dict[str, Any]:
        payload = asdict(self)
        payload["duration_ms"] = round(float(self.duration_ms), 3)
        return payload


def clean_env(extra: dict | None = None) -> dict[str, str]:
    env = {str(key): str(value) for key, value in os.environ.items()}
    for key in _PROXY_KEYS:
        env.pop(key, None)
        env[key] = ""
    env["NO_PROXY"] = "127.0.0.1,localhost,::1"
    env["no_proxy"] = "127.0.0.1,localhost,::1"
    if extra:
        for key, value in extra.items():
            if value is None:
                env.pop(str(key), None)
            else:
                env[str(key)] = str(value)
    return env


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen(1)
        return int(sock.getsockname()[1])


def find_binary(name: str) -> Path:
    stem = name[:-4] if name.lower().endswith(".exe") else name
    env_overrides = {
        "kora-mcp": "KORA_MCP_BIN",
        "kora-server": "KORA_SERVER_BIN",
    }
    env_key = env_overrides.get(stem)
    if env_key:
        raw_override = os.environ.get(env_key, "").strip()
        if raw_override:
            override = Path(raw_override)
            if override.is_file():
                return override
            raise FileNotFoundError(f"binary override {env_key}={raw_override!r} not found")
    candidates = (
        REPO_ROOT / "target" / "release" / f"{stem}.exe",
        REPO_ROOT / "target" / "release" / stem,
        REPO_ROOT / "target" / "debug" / f"{stem}.exe",
        REPO_ROOT / "target" / "debug" / stem,
    )
    for path in candidates:
        if path.is_file():
            return path
    searched = ", ".join(str(path) for path in candidates)
    raise FileNotFoundError(f"binary {stem!r} not found; searched: {searched}")


def http_json(
    method: str,
    url: str,
    payload: dict | None = None,
    timeout: float = 15.0,
) -> tuple[int, dict | list | str]:
    data = None
    headers = {"Accept": "application/json"}
    if payload is not None:
        data = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"
    request = urllib.request.Request(url, data=data, headers=headers, method=method.upper())
    try:
        with _HTTP_OPENER.open(request, timeout=timeout) as response:
            raw = response.read()
            status = int(response.status)
    except urllib.error.HTTPError as err:
        raw = err.read()
        status = int(err.code)
    except Exception as err:  # noqa: BLE001 — surface transport failures to the suite
        return 0, str(err)
    text = raw.decode("utf-8", errors="replace") if raw else ""
    if not text:
        return status, ""
    try:
        parsed = json.loads(text)
    except json.JSONDecodeError:
        return status, text
    if isinstance(parsed, (dict, list, str)):
        return status, parsed
    return status, text


class KoraServerProc:
    """Launch an isolated kora-server and tear it down cleanly."""

    def __init__(
        self,
        kora_home: Path,
        port: int | None = None,
        asr_url: str | None = None,
        extra_env: dict | None = None,
        health_timeout_s: float = 15.0,
    ) -> None:
        self.kora_home = Path(kora_home)
        self.port = int(port) if port is not None else find_free_port()
        self.asr_url = asr_url
        self.extra_env = extra_env
        self.health_timeout_s = health_timeout_s
        self.proc: subprocess.Popen[str] | None = None
        self.base_url = f"http://127.0.0.1:{self.port}"

    def __enter__(self) -> KoraServerProc:
        binary = find_binary("kora-server")
        env_extra: dict[str, str] = {
            "KORA_HOME": str(self.kora_home),
            "KORA_HOST": "127.0.0.1",
            "KORA_PORT": str(self.port),
        }
        if self.asr_url:
            env_extra["KORA_ASR_URL"] = self.asr_url
            env_extra["ASR_SERVER_URL"] = self.asr_url
        if self.extra_env:
            env_extra.update({str(k): str(v) for k, v in self.extra_env.items()})
        self.kora_home.mkdir(parents=True, exist_ok=True)
        self.proc = subprocess.Popen(
            [str(binary)],
            cwd=str(REPO_ROOT),
            env=clean_env(env_extra),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        deadline = time.monotonic() + self.health_timeout_s
        last_error = "health poll did not start"
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                stderr = ""
                if self.proc.stderr is not None:
                    stderr = self.proc.stderr.read()
                raise RuntimeError(
                    f"kora-server exited before becoming healthy (code={self.proc.returncode}): {stderr}"
                )
            status, body = http_json("GET", f"{self.base_url}/health", timeout=1.0)
            if status == 200:
                return self
            last_error = f"status={status} body={body!r}"
            time.sleep(0.05)
        self._terminate()
        raise TimeoutError(
            f"kora-server /health did not return 200 within {self.health_timeout_s:.0f}s ({last_error})"
        )

    def __exit__(self, exc_type, exc, tb) -> None:
        self._terminate()

    def _terminate(self) -> None:
        proc = self.proc
        if proc is None:
            return
        if proc.poll() is None:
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
        self.proc = None


def run_mcp_session(
    mcp_bin: Path,
    kora_home: Path,
    requests: list[dict],
    extra_env: dict | None = None,
) -> tuple[list[dict], list[str]]:
    env_extra = {"KORA_HOME": str(kora_home)}
    if extra_env:
        env_extra.update({str(k): str(v) for k, v in extra_env.items()})
    proc = subprocess.Popen(
        [str(mcp_bin), "--kora-home", str(kora_home)],
        cwd=str(REPO_ROOT),
        env=clean_env(env_extra),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
    )
    responses: list[dict] = []
    non_json: list[str] = []
    try:
        assert proc.stdin is not None
        assert proc.stdout is not None
        for request in requests:
            proc.stdin.write(json.dumps(request, ensure_ascii=False) + "\n")
            proc.stdin.flush()
            expects_response = "id" in request and not str(request.get("method", "")).startswith(
                "notifications/"
            )
            if not expects_response:
                continue
            line = proc.stdout.readline()
            if line == "":
                stderr = proc.stderr.read() if proc.stderr is not None else ""
                raise RuntimeError(f"kora-mcp closed stdout before responding; stderr={stderr}")
            stripped = line.strip()
            if not stripped:
                continue
            try:
                parsed = json.loads(stripped)
            except json.JSONDecodeError:
                non_json.append(stripped)
                continue
            if isinstance(parsed, dict):
                responses.append(parsed)
            else:
                non_json.append(stripped)
        proc.stdin.close()
        proc.stdin = None
        leftover, stderr = proc.communicate(timeout=30)
        if leftover:
            for raw_line in leftover.splitlines():
                stripped = raw_line.strip()
                if not stripped:
                    continue
                try:
                    parsed = json.loads(stripped)
                except json.JSONDecodeError:
                    non_json.append(stripped)
                    continue
                if isinstance(parsed, dict):
                    responses.append(parsed)
                else:
                    non_json.append(stripped)
        if proc.returncode not in (0, None) and not responses:
            raise RuntimeError(f"kora-mcp exited {proc.returncode}; stderr={stderr}")
    except Exception:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
        raise
    return responses, non_json
