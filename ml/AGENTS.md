# AGENTS.md — Kora ML & Colab Training (`ml/`)

Offline-only Python `uv` package (`kora-gate`) for `Kora-Eval`, frozen benchmarks, Colab Pro fine-tuning, calibration, and ONNX export. Production Rust/desktop crates MUST NEVER depend on `ml/` or Python at runtime.

## ML & Colab Guardrails
1. **23:30 Daily Power-Off Redline**: Local host cuts power at **23:30** daily and Colab Tunnel (`--auth adc`) reclaims idle VMs ~45 min after heartbeat stops. Never launch long Colab training inside the final ~50 min before 23:30; use `ml/scripts/colab_run.py --detached --poll-interval 30` with `try/finally colab stop`.
2. **Local Gate First**: Always pass `uv run ruff check src tests && uv run pytest -q` BEFORE submitting any Colab run.
3. **Hardware Precision Guard**: Use `kora_gate.precision` — Turing T4 MUST run `FP16 + GradScaler` (never emulated BF16); L4/A100/RTX 4060 use native BF16. Verify GPU allowlist `{"T4", "L4", "A100"}`, log Colab CU before/after, and push checkpoints early to HF Hub (`xiaoli1234/kora-gate-rd` / `xiaoli1234/kora-gate`).
4. **Frozen Benchmarks & Leak Filter**: `ml/benchmarks/*` (`kora_devbench_v1`, `general_nli_guard_v1.jsonl`, `LongMemEval`, `LoCoMo`) are permanently read-only. Every synthetic training sample MUST pass `FrozenLeakFilter` (`char 2-gram Jaccard < 0.45`, `edit sim < 0.55`). Multi-family teacher scripts MUST assert every required teacher source is non-empty rather than silently skipping a missing provider.
5. **Same-Hardware Honesty & Calibration**: Benchmark latency/RAM/VRAM on identical hardware; report `ECE`, `Brier`, and `NLL` alongside `Macro-F1` / `NDCG@3` / `Safety Recall @ FPR`.
6. **C-Drive Protection & Domestic Downloads**: Keep caches under `D:\hf_cache` (`HF_HOME=D:\hf_cache`). For large domestic downloads on Windows without proxy drops, prefer ModelScope raw API with `curl.exe --noproxy "*" -fL -C -`.

## Verification
```powershell
cd ml && uv run ruff check src tests && uv run pytest -q
```
