"""Deterministic Antigravity lifecycle hook for Kora Git & Narrow-PR hygiene.

Enforces zero-token mechanical guardrails:
- SessionStart: lightweight branch/dirty pulse when sitting on main or dirty root.
- PreToolUse (run_command):
  1. Deny force-push to main/master; ask confirmation on direct push to main.
  2. Deny git commit when temporary _cursor_*.md files or forbidden binaries/secrets are staged.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

GIT_PUSH_RE = re.compile(
    r"(?:^|[;&|]\s*|\n\s*)git\s+(?:-[A-Za-z]\s+\S+\s+|--[a-z-]+(?:=\S+)?\s+)*push\b([^;&|\n]*)",
    re.IGNORECASE,
)
GIT_COMMIT_RE = re.compile(
    r"(?:^|[;&|]\s*|\n\s*)git\s+(?:-[A-Za-z]\s+\S+\s+|--[a-z-]+(?:=\S+)?\s+)*commit\b",
    re.IGNORECASE,
)
FORCE_FLAG_RE = re.compile(r"(?:^|\s)(?:-f|--force|--force-with-lease)(?:\s|$)")
FORBIDDEN_STAGE_RE = re.compile(
    r"(?:^|/)(?:_cursor_[^/]*\.md|\.env(?:\.[^/]+)?)$|\.(?:sqlite|sqlite-wal|sqlite-shm|onnx|pt|safetensors)$",
    re.IGNORECASE,
)


def _git(cwd: Path, *args: str) -> str:
    try:
        proc = subprocess.run(
            ["git", *args],
            cwd=str(cwd),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=2.5,
            check=False,
        )
        return (proc.stdout or "").strip() if proc.returncode == 0 else ""
    except (OSError, subprocess.SubprocessError):
        return ""


def _repo_root(cwd: Path) -> Path:
    top = _git(cwd, "rev-parse", "--show-toplevel")
    return Path(top) if top else cwd


def _handle_session_start(cwd: Path) -> dict:
    root = _repo_root(cwd)
    branch = _git(root, "branch", "--show-current")
    leftover = sorted(p.name for p in root.glob("_cursor_*.md") if p.is_file())
    notes: list[str] = []
    if branch in ("main", "master"):
        notes.append(
            f"Currently on `{branch}`. Follow `narrow-pr-flow`: cut a short-lived feat/fix branch from `{branch}` and merge via GitHub PR instead of committing directly."
        )
    if leftover:
        notes.append(f"Leftover temp spec files in repo root: {', '.join(leftover)} (delete before committing).")
    if not notes:
        return {}
    return {
        "injectSteps": [
            {
                "systemMessage": {
                    "systemMessage": "[Kora Workspace Pulse] " + " ".join(notes),
                }
            }
        ]
    }


def _targets_main(push_args: str, current_branch: str) -> bool:
    tokens = [t.strip("\"'") for t in push_args.split() if t.strip() and not t.startswith("-")]
    if not tokens:
        return current_branch in ("main", "master")
    # Drop remote name if present (e.g., origin, upstream)
    refspecs = tokens[1:] if len(tokens) >= 2 else []
    if not refspecs:
        # e.g. `git push origin` pushes current branch
        return current_branch in ("main", "master")
    for ref in refspecs:
        dest = ref.split(":")[-1]
        if dest in ("main", "master", "refs/heads/main", "refs/heads/master"):
            return True
    return False


def _handle_pre_tool_use(payload: dict, cwd: Path) -> dict:
    args = (payload.get("toolCall") or {}).get("args") or {}
    cmd = str(args.get("CommandLine") or "")
    if not cmd:
        return {}

    root = _repo_root(cwd)
    branch = _git(root, "branch", "--show-current")

    for match in GIT_PUSH_RE.finditer(cmd):
        push_args = match.group(1) or ""
        is_force = bool(FORCE_FLAG_RE.search(push_args))
        if _targets_main(push_args, branch):
            if is_force:
                return {
                    "decision": "deny",
                    "reason": "Blocked force-push to main/master. Use a feature branch + GitHub PR.",
                }
            return {
                "decision": "ask",
                "reason": "Direct push to main detected. Prefer a short-lived branch + GitHub PR (`narrow-pr-flow`); approve only for intentional releases.",
            }

    if GIT_COMMIT_RE.search(cmd):
        leftover = sorted(p.name for p in root.glob("_cursor_*.md") if p.is_file())
        if leftover:
            return {
                "decision": "deny",
                "reason": f"Remove temporary Cursor task file(s) before committing: {', '.join(leftover)}",
            }
        staged = [line.strip() for line in _git(root, "diff", "--cached", "--name-only").splitlines() if line.strip()]
        bad = [path for path in staged if FORBIDDEN_STAGE_RE.search(path)]
        if bad:
            return {
                "decision": "deny",
                "reason": f"Blocked committing forbidden artifact/secret file(s): {', '.join(bad[:6])}",
            }

    return {}


def main() -> None:
    try:
        raw = sys.stdin.read()
        payload = json.loads(raw) if raw.strip() else {}
    except (ValueError, OSError):
        print("{}")
        return

    event = str(payload.get("hookEventName") or "")
    cwd_raw = payload.get("cwd") or "."
    cwd = Path(str(cwd_raw))
    if not cwd.exists():
        cwd = Path.cwd()

    try:
        if event == "SessionStart":
            out = _handle_session_start(cwd)
        elif event == "PreToolUse":
            out = _handle_pre_tool_use(payload, cwd)
        else:
            out = {}
    except Exception:
        out = {}

    print(json.dumps(out, ensure_ascii=True))


if __name__ == "__main__":
    main()
