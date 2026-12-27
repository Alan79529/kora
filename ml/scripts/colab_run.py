"""Local orchestrator wrapping `google-colab-cli` with GPU allowlisting and forced VM stop."""

from __future__ import annotations

import argparse
import inspect
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import time
import uuid
from collections.abc import Sequence
from datetime import datetime
from pathlib import Path

ALLOWED_GPUS = frozenset({"T4", "L4", "A100"})
ALLOWED_AUTH = frozenset({"adc", "oauth2"})

_EXCLUDED_DIR_NAMES = frozenset(
    {
        ".venv",
        ".git",
        "__pycache__",
        ".pytest_cache",
        ".ruff_cache",
        "artifacts",
        "checkpoints",
        "models",
        "outputs",
    }
)
_EXCLUDED_DATA_SUBDIRS = frozenset({"raw", "processed"})
_EXCLUDED_SUFFIXES = frozenset(
    {".pyc", ".wav", ".mp3", ".flac", ".pt", ".pth", ".safetensors", ".bin"}
)


def generate_session_name(now: datetime | None = None) -> str:
    """Return `kora-gate-<YYYYMMDD-HHMMSS>`."""
    stamp = (now or datetime.now()).strftime("%Y%m%d-%H%M%S")
    return f"kora-gate-{stamp}"


def default_project_root() -> Path:
    return Path(__file__).resolve().parent.parent


def validate_gpu(gpu: str) -> None:
    """Reject unknown GPU names before any VM is allocated."""
    if gpu not in ALLOWED_GPUS:
        allowed = ", ".join(sorted(ALLOWED_GPUS))
        raise ValueError(f"Invalid --gpu {gpu!r}. Allowed values: {allowed}")


def default_colab_auth() -> str:
    """Return `COLAB_AUTH` when set, otherwise Application Default Credentials."""
    raw = os.environ.get("COLAB_AUTH", "adc")
    if raw is None or not str(raw).strip():
        return "adc"
    return str(raw).strip()


def validate_auth(auth: str) -> None:
    """Reject unknown google-colab-cli auth strategies."""
    if auth not in ALLOWED_AUTH:
        allowed = ", ".join(sorted(ALLOWED_AUTH))
        raise ValueError(f"Invalid --auth {auth!r}. Allowed values: {allowed}")


def colab_argv(auth: str, *parts: str) -> list[str]:
    """Build `colab --auth <strategy> <subcommand> ...`; never add `--public-api`."""
    validate_auth(auth)
    argv = ["colab", "--auth", auth]
    argv.extend(str(part) for part in parts)
    return argv


def _colab_subcommand(cmd: Sequence[str]) -> str | None:
    """Return the colab subcommand after global flags such as `--auth`."""
    if not cmd or str(cmd[0]) != "colab":
        return None
    i = 1
    while i < len(cmd):
        token = str(cmd[i])
        if token == "--auth":
            i += 2
            continue
        if token.startswith("--auth="):
            i += 1
            continue
        if token.startswith("-"):
            i += 1
            continue
        return token
    return None


def _colab_label(cmd: Sequence[str]) -> str:
    sub = _colab_subcommand(cmd)
    if sub is not None:
        return f"colab {sub}"
    return " ".join(str(part) for part in cmd[:2])


def _colab_subprocess_env() -> dict[str, str]:
    """Inherit the parent env, force UTF-8 I/O, and never enable the Public API fallback."""
    env = os.environ.copy()
    env.pop("COLAB_CLI_PUBLIC_API", None)
    env["PYTHONUTF8"] = "1"
    env["PYTHONIOENCODING"] = "utf-8"
    return env


def _configure_stdio_utf8() -> None:
    """Best-effort UTF-8 stdio so Windows pipes never crash printing captured UTF-8 logs."""
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            try:
                reconfigure(encoding="utf-8", errors="replace")
            except (OSError, ValueError):
                pass


def parse_download_spec(spec: str) -> tuple[str, str]:
    """Split `REMOTE_PATH:LOCAL_PATH`, keeping Windows drive letters intact.

    Remote paths are POSIX (`/content/...`). The separator is the first colon after that
    remote path, so destinations like `D:\\foo\\b.md` stay whole.
    """
    if not spec.startswith("/"):
        raise ValueError(
            f"Invalid --download spec {spec!r}: remote path must be an absolute POSIX path"
        )
    sep = spec.find(":")
    if sep <= 0 or sep == len(spec) - 1:
        raise ValueError(f"Invalid --download spec {spec!r}; expected REMOTE_PATH:LOCAL_PATH")
    remote = spec[:sep]
    local = spec[sep + 1 :]
    if not remote or not local:
        raise ValueError(f"Invalid --download spec {spec!r}; expected REMOTE_PATH:LOCAL_PATH")
    return remote, local


def parse_upload_spec(spec: str) -> tuple[Path, str]:
    """Split `LOCAL_PATH:REMOTE_PATH`, keeping Windows drive letters intact.

    Remote paths are POSIX (`/content/...`). The separator is the last colon whose
    right-hand side starts with `/`, so sources like `D:\\foo\\bar.tar.gz` stay whole.
    """
    sep = -1
    start = 0
    while True:
        colon = spec.find(":", start)
        if colon < 0:
            break
        if spec[colon + 1 :].startswith("/"):
            sep = colon
        start = colon + 1

    if sep < 0:
        if ":" not in spec:
            raise ValueError(
                f"Invalid --upload spec {spec!r}; expected LOCAL_PATH:REMOTE_PATH"
            )
        raise ValueError(
            f"Invalid --upload spec {spec!r}: remote path must be an absolute POSIX path"
        )
    local = spec[:sep]
    remote = spec[sep + 1 :]
    if not local or not remote.startswith("/"):
        raise ValueError(
            f"Invalid --upload spec {spec!r}; expected LOCAL_PATH:REMOTE_PATH"
        )
    return Path(local), remote


def parse_env_spec(spec: str) -> tuple[str, str]:
    """Split a `KEY=VALUE` pair forwarded to `colab exec --env`."""
    if "=" not in spec:
        raise ValueError(f"Invalid --env spec {spec!r}; expected KEY=VALUE")
    key, _, value = spec.partition("=")
    if not key:
        raise ValueError(f"Invalid --env spec {spec!r}; expected KEY=VALUE")
    return key, value


def _is_env_file(name: str) -> bool:
    if name == ".env.example":
        return False
    return name == ".env" or name.startswith(".env.")


def _should_exclude(path: Path, project_root: Path) -> bool:
    rel = path.relative_to(project_root)
    if any(part in _EXCLUDED_DIR_NAMES for part in rel.parts):
        return True
    if len(rel.parts) >= 2 and rel.parts[0] == "data" and rel.parts[1] in _EXCLUDED_DATA_SUBDIRS:
        return True
    if _is_env_file(path.name):
        return True
    return path.suffix.lower() in _EXCLUDED_SUFFIXES


def build_repo_tarball(project_root: Path, output_tar: Path) -> Path:
    """Pack only source, scripts, configs, and manifests; never weights, audio, or secrets."""
    root = project_root.resolve()
    output_tar.parent.mkdir(parents=True, exist_ok=True)

    files: list[Path] = []
    for root_file in ("pyproject.toml", "README.md"):
        candidate = root / root_file
        if candidate.is_file():
            files.append(candidate)

    for dirname in ("src", "scripts", "configs", "benchmarks"):
        directory = root / dirname
        if not directory.is_dir():
            continue
        for path in directory.rglob("*"):
            if path.is_file() and not _should_exclude(path, root):
                files.append(path)

    manifests = root / "data" / "manifests"
    if manifests.is_dir():
        for path in manifests.rglob("*"):
            if path.is_file() and not _should_exclude(path, root):
                files.append(path)

    with tarfile.open(output_tar, "w:gz") as tar:
        for path in files:
            tar.add(path, arcname=path.relative_to(root).as_posix())
    return output_tar


def _pid_alive(pid: int) -> bool:
    """Return whether `pid` is still running. Safe on Windows (does not signal the process)."""
    if pid <= 0:
        return False
    if os.name == "nt":
        import ctypes

        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.OpenProcess.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_uint32]
        kernel32.OpenProcess.restype = ctypes.c_void_p
        kernel32.CloseHandle.argtypes = [ctypes.c_void_p]
        kernel32.CloseHandle.restype = ctypes.c_int
        kernel32.GetExitCodeProcess.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulong)]
        kernel32.GetExitCodeProcess.restype = ctypes.c_int
        handle = kernel32.OpenProcess(0x1000, False, pid)
        if not handle:
            return False
        exit_code = ctypes.c_ulong()
        ok = kernel32.GetExitCodeProcess(handle, ctypes.byref(exit_code))
        kernel32.CloseHandle(handle)
        if not ok:
            return False
        return exit_code.value == 259  # STILL_ACTIVE
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    return True


def _job_status(root: Path, offset: int) -> dict[str, object]:
    """Read a detached job's log delta, liveness, and optional exit code."""
    log_path = root / "job.log"
    exit_path = root / "job.exitcode"
    pid_path = root / "job.pid"

    start = max(offset, 0)
    new_offset = start
    chunk = ""
    if log_path.is_file():
        data = log_path.read_bytes()
        start = min(start, len(data))
        new_offset = len(data)
        chunk = data[start:new_offset].decode("utf-8", errors="replace")

    exit_code: int | None = None
    if exit_path.is_file():
        raw = exit_path.read_text(encoding="utf-8").strip()
        if not raw:
            exit_code = 1
        else:
            try:
                exit_code = int(raw)
            except ValueError:
                exit_code = 1

    alive = False
    pid_known = False
    if pid_path.is_file():
        pid_known = True
        raw_pid = pid_path.read_text(encoding="utf-8").strip()
        try:
            pid = int(raw_pid)
        except ValueError:
            pid = -1
        alive = _pid_alive(pid)

    if exit_code is not None or (pid_known and not alive):
        done = True
    else:
        done = False

    return {
        "offset": new_offset,
        "chunk": chunk,
        "done": done,
        "exit_code": exit_code,
        "alive": alive,
    }


def _build_poller_source(offset: int, root: str | Path = "/content") -> str:
    """Self-contained remote poller. Prints one JSON status line."""
    pid_src = inspect.getsource(_pid_alive)
    status_src = inspect.getsource(_job_status)
    root_literal = repr(str(root))
    return (
        "import json\n"
        "import os\n"
        "from pathlib import Path\n"
        "\n"
        f"OFFSET = {int(offset)}\n"
        f"ROOT = Path({root_literal})\n"
        "\n"
        f"{pid_src}\n"
        f"{status_src}\n"
        "print(json.dumps(_job_status(ROOT, OFFSET)))\n"
    )


def _build_launcher_source(
    env_vars: Sequence[tuple[str, str]],
    root: str | Path = "/content",
) -> str:
    """Remote launcher: clear stale job files, detach the entrypoint, write its pid."""
    root_literal = repr(str(root))
    env_map = {key: value for key, value in env_vars}
    env_map.setdefault("PYTHONUNBUFFERED", "1")
    env_literal = repr(env_map)
    token = uuid.uuid4().hex
    wrapper = (
        "import os\n"
        "import subprocess\n"
        "import sys\n"
        "from pathlib import Path\n"
        "\n"
        f"ROOT = Path({root_literal})\n"
        f"ENV = {env_literal}\n"
        "os.environ.update(ENV)\n"
        "code = 1\n"
        "try:\n"
        "    completed = subprocess.run(\n"
        '        [sys.executable, str(ROOT / "remote_entry.py")],\n'
        "        check=False,\n"
        "        env=os.environ.copy(),\n"
        "    )\n"
        "    code = int(completed.returncode)\n"
        "finally:\n"
        '    (ROOT / "job.exitcode").write_text(str(code), encoding="utf-8")\n'
    )
    return (
        "import os\n"
        "import subprocess\n"
        "import sys\n"
        "from pathlib import Path\n"
        "\n"
        f"ROOT = Path({root_literal})\n"
        f"ENV = {env_literal}\n"
        f"NONCE = {token!r}\n"
        'nonce_path = ROOT / "job.nonce"\n'
        "nonce_matches = (\n"
        '    nonce_path.is_file() and nonce_path.read_text(encoding="utf-8").strip() == NONCE\n'
        ")\n"
        'already_started = (ROOT / "job.pid").is_file() or (ROOT / "job.exitcode").is_file()\n'
        "if nonce_matches and already_started:\n"
        "    sys.exit(0)\n"
        "if not nonce_matches:\n"
        '    nonce_path.write_text(NONCE + "\\n", encoding="utf-8")\n'
        '    for name in ("job.log", "job.exitcode", "job.pid"):\n'
        "        (ROOT / name).unlink(missing_ok=True)\n"
        'wrapper_path = ROOT / "job_wrapper.py"\n'
        f"wrapper_path.write_text({wrapper!r}, encoding='utf-8')\n"
        "env = os.environ.copy()\n"
        "env.update(ENV)\n"
        'log_path = ROOT / "job.log"\n'
        'log_handle = open(log_path, "wb")\n'
        "pop_kwargs = {\n"
        '    "stdout": log_handle,\n'
        '    "stderr": subprocess.STDOUT,\n'
        '    "env": env,\n'
        "}\n"
        'if os.name == "nt":\n'
        '    pop_kwargs["creationflags"] = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0)\n'
        "else:\n"
        '    pop_kwargs["start_new_session"] = True\n'
        "try:\n"
        "    proc = subprocess.Popen([sys.executable, str(wrapper_path)], **pop_kwargs)\n"
        "finally:\n"
        "    log_handle.close()\n"
        '(ROOT / "job.pid").write_text(str(proc.pid), encoding="utf-8")\n'
    )


def _failure_text(
    proc: subprocess.CompletedProcess[str] | None,
    exc: BaseException | None,
) -> str:
    parts: list[str] = []
    if proc is not None:
        parts.append(proc.stdout or "")
        parts.append(proc.stderr or "")
    if isinstance(exc, subprocess.CalledProcessError):
        output = exc.stdout if exc.stdout is not None else exc.output
        parts.append("" if output is None else str(output))
        parts.append("" if exc.stderr is None else str(exc.stderr))
    if exc is not None:
        parts.append(str(exc))
    return "\n".join(parts)


def _should_retry(cmd: Sequence[str], text: str) -> bool:
    """Retry idempotent colab calls. `colab new` retries only transient proxy failures."""
    if _colab_subcommand(cmd) == "new":
        if "HTTP 503" in text:
            return False
        if "already exists" in text.lower():
            return False
        return any(marker in text for marker in ("ProxyError", "SSLEOFError", "Connection"))
    return True


def _safe_write_stream(text: str, stream: object, *, ensure_newline: bool = True) -> None:
    end = "" if (not ensure_newline or text.endswith("\n")) else "\n"
    try:
        print(text, end=end, file=stream, flush=True)  # type: ignore[arg-type]
    except UnicodeEncodeError:
        enc = getattr(stream, "encoding", None) or "utf-8"
        sanitized = text.encode(enc, errors="replace").decode(enc, errors="replace")
        print(sanitized, end=end, file=stream, flush=True)  # type: ignore[arg-type]


def _echo_captured(proc: subprocess.CompletedProcess[str]) -> None:
    if proc.stdout:
        _safe_write_stream(proc.stdout, sys.stdout)
    if proc.stderr:
        _safe_write_stream(proc.stderr, sys.stderr)


def _run_with_retry(
    cmd: Sequence[str],
    *,
    attempts: int = 3,
    backoff_sec: float = 3.0,
    check: bool = True,
    capture_output: bool = False,
    subproc_timeout: float | None = 120.0,
) -> subprocess.CompletedProcess[str]:
    """Run a short `colab` CLI call, retrying transient proxy/network failures."""
    command = [str(part) for part in cmd]
    if _colab_subcommand(command) == "new":
        effective_timeout = 240.0 if subproc_timeout is not None else None
    else:
        effective_timeout = subproc_timeout
    last_proc: subprocess.CompletedProcess[str] | None = None
    env = _colab_subprocess_env()
    for attempt in range(1, attempts + 1):
        try:
            proc = subprocess.run(
                command,
                check=False,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=effective_timeout,
                env=env,
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            if attempt >= attempts or not _should_retry(command, str(exc)):
                raise
            print(
                f"[colab_run] {_colab_label(command)} failed ({attempt}/{attempts}): {exc}; "
                f"retrying in {backoff_sec}s",
                flush=True,
            )
            time.sleep(backoff_sec)
            continue

        last_proc = proc
        if not capture_output:
            _echo_captured(proc)
        if proc.returncode == 0:
            return proc

        retry = attempt < attempts and _should_retry(command, _failure_text(proc, None))
        if not retry:
            break
        detail = (proc.stderr or proc.stdout or "").strip().splitlines()
        summary = detail[-1] if detail else f"exit={proc.returncode}"
        print(
            f"[colab_run] {_colab_label(command)} failed ({attempt}/{attempts}): {summary}; "
            f"retrying in {backoff_sec}s",
            flush=True,
        )
        time.sleep(backoff_sec)

    assert last_proc is not None
    if check and last_proc.returncode != 0:
        raise subprocess.CalledProcessError(
            last_proc.returncode,
            command,
            output=last_proc.stdout,
            stderr=last_proc.stderr,
        )
    return last_proc


def _write_temp_script(source: str, temps: list[Path], prefix: str) -> Path:
    fd, name = tempfile.mkstemp(prefix=prefix, suffix=".py")
    os.close(fd)
    path = Path(name)
    path.write_text(source, encoding="utf-8")
    temps.append(path)
    return path


def _parse_poll_payload(stdout: str) -> dict[str, object]:
    for line in reversed(stdout.splitlines()):
        candidate = line.strip()
        if not candidate.startswith("{"):
            continue
        data = json.loads(candidate)
        if isinstance(data, dict) and "done" in data and "offset" in data:
            return data
    raise ValueError("poller did not return a JSON status line")


def _upload_to_session(
    session_name: str,
    local: Path,
    remote: str,
    temps: list[Path],
    *,
    auth: str,
    chunk_bytes: int = 12 * 1024 * 1024,
) -> None:
    """Upload a local file to Colab, chunking files >12 MiB to avoid proxy write timeouts."""
    total_size = local.stat().st_size
    if total_size <= chunk_bytes:
        _run_with_retry(
            colab_argv(auth, "upload", "-s", session_name, str(local), remote),
            check=True,
        )
        return

    chunk_remotes: list[str] = []
    with local.open("rb") as src:
        idx = 0
        while True:
            buf = src.read(chunk_bytes)
            if not buf:
                break
            fd, part_str = tempfile.mkstemp(prefix=f"colab-chunk-{idx:04d}-", suffix=".part")
            os.close(fd)
            part_path = Path(part_str)
            temps.append(part_path)
            part_path.write_bytes(buf)
            part_remote = f"{remote}.part{idx:04d}"
            print(
                f"[colab_run] Uploading chunk {idx + 1} ({len(buf) / 1048576:.1f} MiB) -> {part_remote}",
                flush=True,
            )
            _run_with_retry(
                colab_argv(auth, "upload", "-s", session_name, str(part_path), part_remote),
                check=True,
            )
            part_path.unlink(missing_ok=True)
            chunk_remotes.append(part_remote)
            idx += 1

    reassemble_src = (
        "from pathlib import Path\n"
        f"dest = Path({remote!r})\n"
        "dest.parent.mkdir(parents=True, exist_ok=True)\n"
        f"parts = {[str(p) for p in chunk_remotes]!r}\n"
        "written = 0\n"
        "with dest.open('wb') as out:\n"
        "    for p_str in parts:\n"
        "        p = Path(p_str)\n"
        "        data = p.read_bytes()\n"
        "        out.write(data)\n"
        "        written += len(data)\n"
        "        p.unlink(missing_ok=True)\n"
        f"if written != {total_size}:\n"
        f"    raise RuntimeError(f'Reassembled size mismatch: {{written}} != {total_size}')\n"
        "print(f'[colab_run] Reassembled {dest} ({written} bytes)', flush=True)\n"
    )
    reassemble_script = _write_temp_script(reassemble_src, temps, prefix="colab-reassemble-")
    _run_with_retry(
        colab_argv(
            auth, "exec", "-s", session_name, "--timeout", "120", "-f", str(reassemble_script)
        ),
        check=True,
    )


def _colab_usage(auth: str) -> None:
    try:
        proc = subprocess.run(
            colab_argv(auth, "usage"),
            check=False,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            env=_colab_subprocess_env(),
        )
    except OSError as exc:
        print(f"[colab_run] colab usage failed (best effort): {exc}", flush=True)
        return
    output = f"{proc.stdout or ''}{proc.stderr or ''}"
    if output.strip():
        _safe_write_stream(output, sys.stdout)


def _stop_session(session_name: str, auth: str) -> None:
    try:
        proc = _run_with_retry(
            colab_argv(auth, "stop", "-s", session_name),
            check=False,
            capture_output=True,
        )
    except OSError as exc:
        print(f"[colab_run] colab stop -s {session_name} failed: {exc}", flush=True)
        return
    print(f"[colab_run] colab stop -s {session_name} (exit={proc.returncode})", flush=True)
    extra = f"{proc.stdout or ''}{proc.stderr or ''}".strip()
    if extra:
        print(extra, flush=True)


def _download_artifacts(
    session_name: str, downloads: Sequence[tuple[str, str]], auth: str
) -> None:
    for remote_path, local_path in downloads:
        local = Path(local_path)
        local.parent.mkdir(parents=True, exist_ok=True)
        try:
            _run_with_retry(
                colab_argv(auth, "download", "-s", session_name, remote_path, str(local)),
                check=True,
            )
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError) as exc:
            print(
                f"[colab_run] Optional download failed for {remote_path} -> {local}: {exc}",
                flush=True,
            )


def _run_direct_exec(
    *,
    session_name: str,
    script_path: Path,
    env_vars: Sequence[tuple[str, str]],
    timeout: float,
    auth: str,
) -> subprocess.CalledProcessError | None:
    exec_cmd = colab_argv(auth, "exec", "-s", session_name, "--timeout", str(timeout))
    for key, value in env_vars:
        exec_cmd.extend(["--env", f"{key}={value}"])
    exec_cmd.extend(["-f", str(script_path)])
    try:
        subprocess.run(exec_cmd, check=True, env=_colab_subprocess_env())
    except subprocess.CalledProcessError as exc:
        print(
            f"[colab_run] colab exec failed (exit={exc.returncode}); still downloading artifacts.",
            flush=True,
        )
        return exc
    return None


def _poll_remote_job(
    *,
    session_name: str,
    poll_interval: float,
    max_poll_failures: int,
    temps: list[Path],
    auth: str,
) -> BaseException | None:
    offset = 0
    consecutive_failures = 0
    while True:
        poller = _write_temp_script(
            _build_poller_source(offset, root="/content"),
            temps,
            prefix="colab-poller-",
        )
        poll_cmd = colab_argv(
            auth, "exec", "-s", session_name, "--timeout", "60", "-f", str(poller)
        )
        try:
            proc = _run_with_retry(poll_cmd, check=True, capture_output=True)
            payload = _parse_poll_payload(proc.stdout or "")
        except (
            subprocess.CalledProcessError,
            subprocess.TimeoutExpired,
            OSError,
            ValueError,
            json.JSONDecodeError,
        ) as exc:
            consecutive_failures += 1
            print(
                f"[colab_run] poll failed ({consecutive_failures}/{max_poll_failures}): {exc}",
                flush=True,
            )
            if consecutive_failures >= max_poll_failures:
                return RuntimeError(
                    f"Aborted after {consecutive_failures} consecutive poll failures: {exc}"
                )
            time.sleep(poll_interval)
            continue

        consecutive_failures = 0
        chunk = payload.get("chunk") or ""
        if chunk:
            _safe_write_stream(str(chunk), sys.stdout, ensure_newline=False)
        offset = int(payload.get("offset", offset))  # type: ignore[arg-type]
        if payload.get("done") is True:
            exit_code = payload.get("exit_code")
            if exit_code is None:
                return subprocess.CalledProcessError(1, ["/content/remote_entry.py"])
            code = int(exit_code)  # type: ignore[arg-type]
            if code != 0:
                return subprocess.CalledProcessError(code, ["/content/remote_entry.py"])
            return None
        time.sleep(poll_interval)


def _run_detached_job(
    *,
    session_name: str,
    script_path: Path,
    env_vars: Sequence[tuple[str, str]],
    poll_interval: float,
    max_poll_failures: int,
    temps: list[Path],
    auth: str,
) -> BaseException | None:
    try:
        _run_with_retry(
            colab_argv(
                auth, "upload", "-s", session_name, str(script_path), "/content/remote_entry.py"
            ),
            check=True,
        )
        launcher = _write_temp_script(
            _build_launcher_source(env_vars, root="/content"),
            temps,
            prefix="colab-launcher-",
        )
        launch_cmd = colab_argv(auth, "exec", "-s", session_name, "--timeout", "60")
        for key, value in env_vars:
            launch_cmd.extend(["--env", f"{key}={value}"])
        launch_cmd.extend(["-f", str(launcher)])
        _run_with_retry(launch_cmd, check=True)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError) as exc:
        print(f"[colab_run] detached launch failed: {exc}; still downloading artifacts.", flush=True)
        return exc
    return _poll_remote_job(
        session_name=session_name,
        poll_interval=poll_interval,
        max_poll_failures=max_poll_failures,
        temps=temps,
        auth=auth,
    )


def run_colab_job(
    *,
    gpu: str = "L4",
    session: str | None = None,
    remote_script: str | Path,
    downloads: Sequence[tuple[str, str]] = (),
    uploads: Sequence[tuple[Path, str]] = (),
    env_vars: Sequence[tuple[str, str]] = (),
    timeout: float = 0,
    keep: bool = False,
    project_root: Path | None = None,
    detached: bool = True,
    poll_interval: float = 20.0,
    max_poll_failures: int = 15,
    reuse_session: bool = False,
    auth: str = "adc",
    high_mem: bool = False,
) -> None:
    """Allocate a Colab VM, run `remote_script`, download artifacts, and always stop the VM.

    Detached mode (default) uploads the script, starts it in the background, and polls
    `/content/job.log` so a dropped local proxy WebSocket cannot kill a long job.
    Optional `uploads` are sent immediately after `/content/repo.tar.gz`. Each local file
    is checked before any VM is created.
    """
    validate_gpu(gpu)
    validate_auth(auth)
    script_path = Path(remote_script)
    if not script_path.is_file():
        raise FileNotFoundError(f"Remote script not found: {script_path}")

    pending_uploads: list[tuple[Path, str]] = []
    for local_path, remote_path in uploads:
        local = Path(local_path)
        remote = str(remote_path)
        if not remote.startswith("/"):
            raise ValueError(
                f"Upload remote path must be an absolute POSIX path, got {remote!r}"
            )
        if not local.is_file():
            raise FileNotFoundError(f"Upload file not found: {local}")
        pending_uploads.append((local, remote))

    root = Path(project_root) if project_root is not None else default_project_root()
    session_name = session or generate_session_name()

    fd, tar_str = tempfile.mkstemp(prefix="kora-gate-", suffix=".tar.gz")
    os.close(fd)
    tar_path = Path(tar_str)
    temps = [tar_path]
    try:
        build_repo_tarball(root, tar_path)
        _colab_usage(auth)
        try:
            if not reuse_session:
                new_argv = ["new", "-s", session_name, "--gpu", gpu]
                if high_mem:
                    new_argv.append("--high-mem")
                _run_with_retry(
                    colab_argv(auth, *new_argv),
                    check=True,
                )
            else:
                print(f"[colab_run] reusing existing session: {session_name}", flush=True)
            _run_with_retry(
                colab_argv(auth, "upload", "-s", session_name, str(tar_path), "/content/repo.tar.gz"),
                check=True,
            )
            for local, remote in pending_uploads:
                _upload_to_session(session_name, local, remote, temps, auth=auth)
            if detached:
                exec_error = _run_detached_job(
                    session_name=session_name,
                    script_path=script_path,
                    env_vars=env_vars,
                    poll_interval=poll_interval,
                    max_poll_failures=max_poll_failures,
                    temps=temps,
                    auth=auth,
                )
            else:
                exec_error = _run_direct_exec(
                    session_name=session_name,
                    script_path=script_path,
                    env_vars=env_vars,
                    timeout=timeout,
                    auth=auth,
                )
            _download_artifacts(session_name, downloads, auth)
            if exec_error is not None:
                raise exec_error
        finally:
            if not keep:
                _stop_session(session_name, auth)
            _colab_usage(auth)
    finally:
        for path in temps:
            path.unlink(missing_ok=True)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Submit a local script to Google Colab and always stop the VM."
    )
    parser.add_argument("--gpu", default="L4", help="GPU type: T4, L4, or A100 (default: L4).")
    parser.add_argument(
        "--auth",
        default=default_colab_auth(),
        choices=sorted(ALLOWED_AUTH),
        help="google-colab-cli auth strategy placed before the subcommand "
        "(default: COLAB_AUTH env or adc).",
    )
    parser.add_argument(
        "--session",
        "-s",
        default=None,
        help="Colab session name (default: kora-gate-<YYYYMMDD-HHMMSS>).",
    )
    parser.add_argument(
        "--remote-script",
        required=True,
        help="Local .py file executed on the VM via `colab exec -f`.",
    )
    parser.add_argument(
        "--download",
        action="append",
        default=None,
        help="REMOTE_PATH:LOCAL_PATH pair (repeatable).",
    )
    parser.add_argument(
        "--upload",
        action="append",
        default=None,
        help="LOCAL_PATH:REMOTE_PATH pair uploaded after repo.tar.gz (repeatable).",
    )
    parser.add_argument(
        "--env",
        action="append",
        default=None,
        help="KEY=VALUE forwarded to `colab exec --env` (repeatable).",
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=0,
        help="Passed to direct `colab exec --timeout` when --no-detached (default 0).",
    )
    parser.add_argument(
        "--detached",
        action=argparse.BooleanOptionalAction,
        default=True,
        help="Detach the remote script and poll job.log (default). Use --no-detached for one exec.",
    )
    parser.add_argument(
        "--poll-interval",
        type=float,
        default=20.0,
        help="Seconds between detached log polls (default: 20).",
    )
    parser.add_argument(
        "--max-poll-failures",
        type=int,
        default=15,
        help="Consecutive detached poll failures before abort (default: 15).",
    )
    parser.add_argument(
        "--keep",
        action="store_true",
        help="Do not stop the Colab VM after the job (debug only).",
    )
    parser.add_argument(
        "--reuse-session",
        action="store_true",
        help="Attach to an existing running --session instead of allocating a new VM.",
    )
    parser.add_argument(
        "--project-root",
        default=None,
        help="Repository root used to build the upload tarball (default: repo root).",
    )
    parser.add_argument(
        "--high-mem",
        action="store_true",
        help="Request a high-memory Colab VM via `colab new --high-mem` (default: off).",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> None:
    args = build_parser().parse_args(argv)
    try:
        downloads = [parse_download_spec(item) for item in (args.download or [])]
        uploads = [parse_upload_spec(item) for item in (args.upload or [])]
        env_vars = [parse_env_spec(item) for item in (args.env or [])]
        project_root = Path(args.project_root) if args.project_root else None
        run_colab_job(
            gpu=args.gpu,
            session=args.session,
            remote_script=args.remote_script,
            downloads=downloads,
            uploads=uploads,
            env_vars=env_vars,
            timeout=args.timeout,
            keep=args.keep,
            project_root=project_root,
            detached=args.detached,
            poll_interval=args.poll_interval,
            max_poll_failures=args.max_poll_failures,
            reuse_session=args.reuse_session,
            auth=args.auth,
            high_mem=args.high_mem,
        )
    except (ValueError, FileNotFoundError) as exc:
        print(exc, file=sys.stderr)
        raise SystemExit(1) from exc


if __name__ == "__main__":
    _configure_stdio_utf8()
    main()
