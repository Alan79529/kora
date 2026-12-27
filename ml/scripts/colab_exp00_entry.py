"""Colab VM entrypoint for exp00 zero-shot SLM baselines (unpacked from /content/repo.tar.gz)."""

from __future__ import annotations

import os
import subprocess
import sys
import tarfile
from pathlib import Path

WORK = Path("/content/kora_ml")
TAR = Path("/content/repo.tar.gz")
OUT_DIR = Path("/content/out")


def _run(cmd: list[str], **kwargs: object) -> None:
    print(f"[colab_exp00] $ {' '.join(cmd)}", flush=True)
    subprocess.run(cmd, check=True, **kwargs)  # type: ignore[arg-type]


def main() -> None:
    WORK.mkdir(parents=True, exist_ok=True)
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    with tarfile.open(TAR, "r:gz") as tf:
        tf.extractall(WORK, filter="data")

    # Install lightweight missing packages onto Colab's preinstalled PyTorch CUDA runtime.
    _run(
        [
            sys.executable,
            "-m",
            "pip",
            "install",
            "-q",
            "transformers>=4.51.0",
            "peft>=0.14.0",
            "accelerate>=1.3.0",
            "datasets>=3.2.0",
            "pydantic>=2.10.0",
            "httpx>=0.28.0",
            "scipy>=1.14.0",
            "pyyaml>=6.0.2",
        ]
    )

    env = dict(os.environ)
    env["PYTHONPATH"] = str(WORK / "src")
    env["HF_HUB_DISABLE_PROGRESS_BARS"] = "1"
    _run(
        [
            sys.executable,
            str(WORK / "scripts" / "run_exp00_colab_remote.py"),
            "--bench-dir",
            str(WORK / "benchmarks" / "kora_devbench_v1"),
            "--guard-path",
            str(OUT_DIR / "general_nli_guard_v1.jsonl"),
            "--output",
            str(OUT_DIR / "exp00_colab_results.json"),
        ],
        env=env,
    )


if __name__ == "__main__":
    main()
