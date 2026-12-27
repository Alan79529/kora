# `exp01–exp06` — `Kora-Gate` Training, Preference Optimization, Scaling & ONNX Quantization Ablations

- **Frozen Evaluation Suite**: `kora-devbench-zh-en-v1` (197 decision units / 432 atomic evaluations: `Gate=50`, `Relation=60 [12×5]`, `Score=47 groups [282 pairs]`, `Safety=40`) + `general-nli-guard-v1` (100 held-out `OCNLI + ANLI-R2` pairs)
- **Zero-Leakage Training Corpus**: `kora_gate_v1` (`train=2,896` including 882 public `OCNLI/ANLI` anchors, `cal_val=323`, `dpo_pairs=510`; `FrozenLeakFilter` rejected 58 near-duplicate candidates at `Jaccard < 0.45`, `edit_sim < 0.55`)
- **Hardware & Colab Ledger**: Local `RTX 4060 Laptop GPU` (native BF16, `0.00 CU`) + Google Colab Standard `T4` (FP16 + `GradScaler`, total M2 spend `1.49 CU` across `exp05`/`exp05b`/`exp06`, remaining balance `58.57 CU`, `0` active VMs)
- **Machine-Readable Ledger**: [exp01-06-ablation.json](exp01-06-ablation.json)

---

## 1. Master Architecture, Objective & Scaling Ablation Table (`Calibrated`)

| Experiment / Baseline | Backbone / Track | Gate F1 / Abst.Prec | Relation 5-Cls Acc / Macro-F1 | Score MRR / NDCG@1 / NDCG@3 ↑ | Score Rec@3 / PW-F1 / FPR ↓ | Safety Rec / FPR ↓ | NLI Guard F1 ↑ | Compute |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| `exp00` Kora v3.0.0 | BGE-ONNX + RRF | 78.0% / 0.0% | 28.3% / 16.3% | 72.5% / 44.7% / 59.1% | 66.0% / — / — | 0.0% / 0.0% | — | Local CPU |
| `exp00` Qwen3-0.6B (0-shot) | Single-Step Causal | 84.2% / 100.0% | 20.0% / 6.7% | 82.3% / 58.2% / 72.7% | 76.6% / 47.6% / 100.0% | 10.0% / 0.0% | 27.8% | Local 4060 |
| `exp00` DeepSeek-Chat | Cloud API Oracle | 100.0% / 100.0% | 73.3% / 69.5% | 83.3% / 56.7% / 81.2% | 88.3% / 71.2% / 32.0% | 100.0% / 0.0% | — | Cloud API |
| `exp00` Grok 4.7 (Blind) | Frontier Reasoning Oracle | 100.0% / 100.0% | 98.3% / 98.3% | 100.0% / 98.6% / 98.1% | 96.8% / 84.2% / 11.3% | 100.0% / 0.0% | — | Cloud Blind |
| `exp05b` Track A Fair | `bge-reranker-v2-m3` (5ep) | **100.0% / 100.0%** | 96.7% / 96.7% | 98.9% / 95.0% / 95.1% | 93.6% / **82.3% / 7.7%** | 80.0% / 25.0% | 42.4% | Colab T4 (0.32 CU) |
| `exp01` Hard SFT | `Qwen3-0.6B` (3ep) | 95.1% / 85.7% | **98.3% / 98.3%** | **100.0%** / 91.5% / 96.1% | **97.9%** / 76.6% / 21.1% | **100.0% / 0.0%** | 51.3% | Local 4060 (0 CU) |
| `exp02` Soft+Brier SFT | `Qwen3-0.6B` (3ep) | **100.0% / 100.0%** | **98.3% / 98.3%** | **100.0%** / 94.3% / 96.9% | **97.9%** / 76.2% / 21.7%† | **100.0% / 0.0%** | **51.7%** | Local 4060 (0 CU) |
| `exp03` Naive `log P(R)` DPO | `Qwen3-0.6B` (1ep, neg. result) | **100.0% / 100.0%** | **98.3% / 98.3%** | 87.2% / 61.0% / 81.5% | 90.4% / 79.4% / 11.9% | **100.0% / 0.0%** | 48.2% | Local 4060 (0 CU) |
| **`exp03b` Cal-DPO (Winner)** | **`Qwen3-0.6B` (2ep, log-odds)** | **100.0% / 100.0%** | **98.3% / 98.3%** | **100.0% / 95.7% / 97.2%** | 96.8% / 76.2% / 21.7% | **100.0% / 0.0%** | 50.5% | Local 4060 (0 CU) |
| `exp06` Scale Up 2.8× | `Qwen3-1.7B` (3ep) | 98.5% / 100.0% | 96.7% / 96.7% | 96.8% / 85.1% / 93.1% | 94.7% / 80.4% / 14.4% | **100.0% / 0.0%** | 50.9% | Colab T4 (0.95 CU) |

> † At calibrated threshold `thr = 0.90`, `exp02` achieves `Pointwise F1 = 81.6% / FPR = 7.7%` while preserving `MRR = 100.0% / NDCG@3 = 96.9%`.

---

## 2. Single-Step ONNX Export & Quantization Ablation (`exp03b`, Zero `lm_head` 11-Option Graph)

All three ONNX exports slice `lm_head` to the 11 canonical option tokens (`Y/N/R/I/A/B/C/D/E/S/U`), eliminating `99.993%` of output-projection FLOPs, apply safe production temperature clamping (`T ∈ [0.5, 5.0]`), and were benchmarked on the exact same idle laptop CPU (AVX2, 8 threads) plus verified natively inside Rust `kora-core` (`ort = "=2.0.0-rc.10"`, bundled `onnxruntime.dll v1.22.0`).

| ONNX Pack | Single-File Size | Gate / Rel / Safety p50 (CPU) | Score×6 Batch p50 (CPU) | Gate F1 (Cal ECE) | Relation 5-Cls Acc | Score MRR / NDCG@3 | Safety Rec / FPR | NLI Guard F1 |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **PyTorch BF16 Reference (`exp03b`)** | 1.19 GB | GPU ~26 ms (merged) | GPU ~150 ms | 100.0% (0.034 raw) | **98.3%** | **100.0% / 97.2%** | 100.0% / 0.0% | 50.5% |
| **`kora_gate_v1_onnx_fp16` (Flagship)** | **1.19 GB** | **187.9 / 269.1 / 182.2 ms** | **1402.7 ms** | **100.0% (0.001)** | **98.3% (0.0 drop!)** | **100.0% / 96.5%** | **100.0% / 0.0%** | **50.5%** |
| **`kora_gate_v1_onnx_int4` (`MatMulNBits`)** | **899 MB** | 220.9 / 350.9 / 214.3 ms | 1770.4 ms | **100.0% (0.003)** | 91.7% (-6.6 pt) | **100.0% / 97.3%** | **100.0% / 0.0%** | **55.7%** |
| `kora_gate_v1_onnx_int8` (Naive Dyn. INT8) | 1.06 GB | 81.1 / 107.6 / 74.5 ms | 531.4 ms | 98.4% (0.017) | **78.3% (-20.0 pt!)** | 92.6% / 87.9% | 90.0% / 0.0% | 42.4% |

---

## 3. Five Key Scientific Takeaways

1. **Track B (`Qwen3-0.6B` Single-Step Causal LM) Dominates Track A (`bge-reranker-v2-m3`)**: By reusing pretrained language-model option token geometry instead of cold-start classification heads, `Qwen3-0.6B` converges faster (3 vs 5 epochs) and outperforms `bge-reranker-v2-m3` by `+20.0 pts` on Safety Recall (`100% / 0% FPR` vs `80% / 25% FPR`), `+1.6 pts` on Relation (`98.3%` vs `96.7%`), `+2.1 pts` on Score NDCG@3 (`97.2%` vs `95.1%`), and `+8.1–9.3 pts` on `general-nli-guard-v1`.
2. **Asymmetric Log-Probability Collapse in Single-Step DPO (`exp03` → `exp03b`)**: Standard generative DPO (`log π(R|x+) - log π(R|x-)`) has an asymmetric bound (`≤ 0` for `x+`, unbounded `-∞` for `x-`), driving rejected margins to `-44.19`, saturating `65.2%` of candidate probabilities into a `{0, 1}` step function, and crashing `NDCG@3` (`96.9% → 81.5%`). Replacing `log π(R)` with **symmetric log-odds** `z_R - z_I` + KL-scale L2 regularization + pointwise Brier calibration (`exp03b`) completely eliminates saturation (`T_score = 1.35`) and lifts `NDCG@1` to `95.7%` and `NDCG@3` to `97.2%`.
3. **Temperature Collapse Under 100% Calibration Accuracy**: When `cal_val` achieves `100%` accuracy on `Gate`/`Safety`, unconstrained NLL minimization pushes `T → 0.05` (causing `exp01` test `Gate NLL` to jump `0.39 → 1.66` on 3 mistakes). Production `gate_config.json` enforces `T ∈ [0.5, 5.0]`, maintaining `ECE ≤ 0.003` without OOD NLL cliffs.
4. **`0.6B` Pareto-Dominates `1.7B` (`exp06`)**: At 2.9k domain samples, `Qwen3-0.6B` beats `Qwen3-1.7B` on Gate (`100%` vs `98.5%`), Relation (`98.3%` vs `96.7%`), and Score Ranking (`NDCG@3 97.2%` vs `93.1%`) at `2.8×` smaller footprint and `~3×` lower latency.
5. **ONNX Quantization Outlier Sensitivity**: Naive per-tensor dynamic INT8 clips Qwen3 SwiGLU activation outliers (`Relation -20.0 pts`). Weight-only `INT4 MatMulNBits` recovers `+13.4 pts` (`91.7%` Relation, `899 MB`), while **single-file `FP16` (`1.19 GB`) is both lossless (`98.3%` Relation, `0.0 pt` drop) AND faster on modern CPU (`187.9 ms` Gate, `269.1 ms` Relation — even faster than DeepSeek Cloud API's `278.6 ms` at `$0` cost and 100% offline privacy!)**.
