"""Colab VM entrypoint for Kora-Gate training (`exp01` / `exp02` / `exp03` / `exp05`).

Unpacks `/content/repo.tar.gz` and the uploaded dataset tarball `/content/data.tar.gz`,
installs training packages onto Colab's CUDA PyTorch runtime, runs the YAML selected by
`TRAIN_CONFIG`, then copies `summary.json`, `calibration.json`, and `best_adapter.tar.gz`
into `/content/out/` for download.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

WORK = Path("/content/kora_ml")
REPO_TAR = Path("/content/repo.tar.gz")
DATA_TAR = Path("/content/data.tar.gz")
OUT_DIR = Path("/content/out")


def _run(cmd: list[str], **kwargs: object) -> None:
    print(f"[colab_train] $ {' '.join(cmd)}", flush=True)
    subprocess.run(cmd, check=True, **kwargs)  # type: ignore[arg-type]


def _extract_tar(tar_path: Path, dest: Path) -> None:
    dest.mkdir(parents=True, exist_ok=True)
    with tarfile.open(tar_path, "r:gz") as tf:
        try:
            tf.extractall(dest, filter="data")
        except TypeError:
            tf.extractall(dest)


def _resolve_config(work: Path) -> Path:
    raw = os.environ.get("TRAIN_CONFIG", "configs/exp01_qwen06b_sft_hard.yaml").strip()
    candidate = Path(raw)
    if candidate.is_file():
        return candidate
    nested = work / raw
    if nested.is_file():
        return nested
    named = work / "configs" / Path(raw).name
    if named.is_file():
        return named
    raise FileNotFoundError(f"TRAIN_CONFIG not found: {raw}")


def _copy_outputs(output_dir: Path, out_dir: Path) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    for name in ("summary.json", "calibration.json", "predictions.json", "runtime_config.yaml"):
        src = output_dir / name
        if src.is_file():
            shutil.copy2(src, out_dir / name)
    adapter_tar = output_dir / "best_adapter.tar.gz"
    if adapter_tar.is_file():
        shutil.copy2(adapter_tar, out_dir / "best_adapter.tar.gz")
    elif (output_dir / "best_adapter").is_dir():
        shutil.make_archive(str(out_dir / "best_adapter"), "gztar", output_dir, "best_adapter")


def main() -> None:
    if REPO_TAR.is_file():
        _extract_tar(REPO_TAR, WORK)
    elif not (WORK / "src").is_dir():
        raise FileNotFoundError(f"missing repo tarball {REPO_TAR} and unpacked tree {WORK}")

    if DATA_TAR.is_file():
        _extract_tar(DATA_TAR, WORK)
        # Also accept tarballs whose members are rooted at `kora_gate_v1/`.
        loose = WORK / "kora_gate_v1"
        dest = WORK / "data" / "processed" / "kora_gate_v1"
        if loose.is_dir() and not dest.is_dir():
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.move(str(loose), str(dest))

    OUT_DIR.mkdir(parents=True, exist_ok=True)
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
            "huggingface_hub>=0.27.0",
        ]
    )

    cfg_path = _resolve_config(WORK)
    env = dict(os.environ)
    env["PYTHONPATH"] = str(WORK / "src")
    env["HF_HUB_DISABLE_PROGRESS_BARS"] = "1"
    env.setdefault("HF_HOME", "/content/hf_cache")
    env.setdefault("TOKENIZERS_PARALLELISM", "false")

    runner = r"""
import json
import sys
from pathlib import Path

from kora_gate.train import load_train_config, run_training
from kora_gate.train.config import resolve_ml_path

cfg = load_train_config(Path(sys.argv[1]))
summary = run_training(cfg)
out = resolve_ml_path(cfg.output_dir)
print(json.dumps({"output_dir": str(out), "exp_name": cfg.exp_name}, ensure_ascii=False), flush=True)
print(json.dumps(summary.get("calibration", {}), ensure_ascii=False), flush=True)
"""
    _run(
        [sys.executable, "-c", runner, str(cfg_path)],
        env=env,
        cwd=str(WORK),
    )

    sys.path.insert(0, str(WORK / "src"))
    from kora_gate.train.config import load_train_config, resolve_ml_path

    cfg = load_train_config(cfg_path)
    # resolve_ml_path uses the installed/source tree; on Colab WORK is the ml root
    # only when this process imported from WORK/src after unpack. Fall back to WORK.
    output_dir = resolve_ml_path(cfg.output_dir)
    if not output_dir.is_dir():
        output_dir = (WORK / cfg.output_dir).resolve()
    _copy_outputs(output_dir, OUT_DIR)
    print(f"[colab_train] copied artifacts from {output_dir} to {OUT_DIR}", flush=True)


if __name__ == "__main__":
    main()
