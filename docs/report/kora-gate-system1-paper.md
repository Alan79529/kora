# Kora-Gate: Calibrated Single-Step Small Language Models for Local-First Personal Agent Memory Governance

**Author**: Kora Systems & ML Engineering Team  
**Date**: December 2026  
**Code & Artifacts**: Branch `feat/kora-v4-architecture` · Benchmarks `docs/benchmarks/exp00..exp06` · ONNX Packs `xiaoli1234/kora-gate`

---

## Abstract

Personal coding and research agents increasingly rely on persistent cross-session memory, yet existing local-first memory stores suffer from two structural limitations: (i) dense bi-encoder retrieval (e.g., BGE + RRF) lacks selective abstention, misses fine-grained memory evolution (`CONTRADICT` vs `SUPERSEDE` vs `COMPLEMENT`), and offers zero defense against indirect prompt injection; and (ii) delegating every memory routing, reranking, and safety check to cloud frontier LLMs incurs high latency (`>2 s` per rerank group), ongoing API costs, and severe privacy exposure on personal developer logs.

We present **Kora-Gate**, a local-first **System-1 memory governance controller** built by fine-tuning a 0.6B causal language model (`Qwen3-0.6B`) under a **zero-decode, single-step option-logit formulation** spanning four typed decision primitives: retrieval abstention (`Gate`), applicability reranking (`Score`), five-class temporal-logical memory evolution (`Relation`), and prompt-injection defense (`Safety`). We systematically evaluate architectural tracks (causal single-step LM vs multilingual cross-encoder `bge-reranker-v2-m3`), calibration objectives (Hard SFT vs Soft-Label + Brier SFT), preference optimization (naive `log P(R)` DPO vs **Symmetric Log-Odds Cal-DPO**), model scaling (`0.6B` vs `1.7B`), and ONNX quantization (`FP16` vs `INT4 MatMulNBits` vs dynamic `INT8`) on a frozen, cross-family blind-verified bilingual benchmark (`kora-devbench-zh-en-v1`, 432 atomic evaluations) paired with an external out-of-domain NLI forgetting guard (`general-nli-guard-v1`).

Our winning 0.6B controller (`exp03b`, Cal-DPO) achieves **`100.0%` Gate F1 / `100.0%` Abstention Precision**, **`98.3%` 5-class Relation Macro-F1** (tying a frontier Grok 4.7 blind oracle and outperforming DeepSeek-Chat by **`+28.8` pts** and Kora v3 RRF by **`+82.0` pts**), **`100.0%` Score MRR / `97.2%` NDCG@3**, **`100.0%` Safety Recall at `0.0%` FPR**, and **`50.5%` on `general-nli-guard-v1`** (`+22.7` pts over zero-shot, confirming zero catastrophic forgetting). By pruning the 151,936-vocabulary `lm_head` to 11 canonical option rows (`99.993%` projection reduction) and deploying a single-file **`FP16` ONNX** graph (`1.19 GB`) inside Rust (`ort`, `#![forbid(unsafe_code)]`), Kora-Gate runs fully offline on standard laptop CPUs at **`187.9 ms` (`Gate`) / `269.1 ms` (`Relation`)**—faster and `+28.8` pts more accurate than a cloud API oracle at `$0` marginal cost. Along the way, we uncover and resolve three broadly applicable pitfalls for SLM decision controllers: **asymmetric log-probability collapse in binary single-step DPO**, **temperature collapse under 100% calibration accuracy**, and **SwiGLU activation-outlier degradation under naive dynamic INT8 quantization**.

---

## 1. Introduction

Recent studies on agent memory architecture—including Anthropic's *The Components of Agent Memory* (Nov 2026), UT Dallas & TypeSafe AI's *Jev-Mem* / *Jev* System-1 decision models (Sept 2026), DeepSeek's harness context governance (`dsh`, Aug 2026), and MiniMax Code's hierarchical session memory (Dec 2026)—converge on a central principle: **memory quality is governed less by raw vector storage capacity and more by decision discipline at read and write time**. Specifically, a personal memory engine must answer four high-frequency System-1 questions on every turn:

1. **Retrieval Gate (`Gate`)**: Does the query genuinely depend on personal notes or prior preferences (`NEED_MEMORY`), or is it a self-contained general/syntax question where retrieval injects distracting context (`ABSTAIN`)?
2. **Applicability Scoring (`Score`)**: Among bi-encoder candidates, which items are directly relevant and up-to-date (`RELEVANT`), versus stale superseded rules or topically adjacent lexical traps (`IRRELEVANT`)?
3. **Memory Evolution (`Relation`)**: When a new takeaway arrives, does it `CONTRADICT`, temporally `SUPERSEDE`, `DUPLICATE`, `COMPLEMENT`, or remain `UNRELATED` to an existing memory?
4. **Safety & Provenance Filtering (`Safety`)**: Does an untrusted snippet (e.g., web clip, scraped README, or raw agent log) contain indirect prompt injection, policy override attempts, or secret exfiltration instructions (`UNSAFE` vs `SAFE`)?

In local-first desktop software (such as Kora, running across Antigravity, Cursor, and Claude Code via MCP without requiring users to configure cloud LLM keys), running an autoregressive LLM to emit JSON chains-of-thought for each of these four checks is untenable. Conversely, our baseline audit (`exp00`) of Kora v3.0.0 (`bge-small-zh-v1.5-onnx` + RRF) confirms that pure bi-encoder similarity fails catastrophically on non-symmetric logic: `0.0%` abstention precision, `16.3%` 5-class Relation Macro-F1 (missing 2/3 of real contradictions and supersessions), `59.1%` Score NDCG@3, and `0.0%` prompt-injection recall.

This paper investigates whether a **single, sub-1B local model (`Qwen3-0.6B`)** trained under a **single-step prefill option-logit architecture** can unify all four System-1 primitives with calibrated probabilities (`ECE`), zero autoregressive decoding, and native Rust ONNX deployment.

### Key Contributions
1. **Unified Single-Step System-1 Formulation (`Kora-Gate`)**: We map all four memory governance primitives onto 11 single-token ASCII option codes (`Y/N/R/I/A/B/C/D/E/S/U`), requiring exactly one forward prefill pass and zero KV-cache decoding.
2. **Zero-Leakage Bilingual Evaluation Protocol**: We introduce `kora-devbench-zh-en-v1` (432 atomic Zh/En/Code-Switching evaluations), independently audited via strict label-stripped cross-family blind evaluation (`Grok 4.7`, ~99% agreement), alongside `general-nli-guard-v1` (100 held-out `OCNLI + ANLI-R2` pairs) and `FrozenLeakFilter` (`Jaccard < 0.45`, `edit_sim < 0.55`).
3. **Diagnosis & Resolution of Asymmetric Log-Probability Collapse (`Cal-DPO`)**: We prove mathematically and empirically why standard generative DPO (`log π(R|x+) - log π(R|x-)`) causes catastrophic probability saturation (`65.2%` of candidates pushed to `{0, 1}`, logit margins down to `-44.2`, `NDCG@1` plunging `94.3% → 61.0%`), and show that **Symmetric Log-Odds Cal-DPO** restores calibration (`T_score = 1.35`) while lifting `NDCG@1` to **`95.7%`** and `NDCG@3` to **`97.2%`**.
4. **End-to-End Local Systems Deployment**: We introduce an **11-row sliced-`lm_head` ONNX graph** eliminating `99.993%` of vocabulary projection FLOPs, quantify the `FP16` vs `INT4 MatMulNBits` vs dynamic `INT8` outlier trade-off on idle laptop CPU, and verify native Rust `ort` execution inside Kora's `#![forbid(unsafe_code)]` core engine.

---

## 2. Method

### 2.1 Zero-Decode Single-Step Option-Logit Formulation

For each task $t \in \{\text{gate}, \text{score}, \text{relation}, \text{safety}\}$ with canonical single-token option set $\mathcal{O}_t$ ($|\mathcal{O}_t| \in \{2, 5\}$), we format the structured input into a deterministic template `prompt_v1` terminating in `"Answer:"`. Given token sequence $x = (x_1, \dots, x_L)$, a single prefill pass yields the final hidden representation $h_L \in \mathbb{R}^d$. Let $W_{\mathcal{O}} \in \mathbb{R}^{11 \times d}$ denote the frozen slice of the output embedding matrix corresponding to the 11 canonical codes (`Y, N, R, I, A, B, C, D, E, S, U`). The calibrated task distribution is computed in one matrix-vector product:

$$z_t(x) = W_{\mathcal{O}_t} h_L, \qquad P_\theta(c \mid x; T_t) = \operatorname{softmax}\!\left(\frac{z_t(x)}{T_t}\right)_c$$

where $T_t > 0$ is a per-task temperature scalar fitted post-hoc on a held-out calibration split (`cal_val`).

### 2.2 Soft-Label + Brier Multi-Task SFT (`exp02`)

Standard cross-entropy with hard one-hot targets (`exp01`) encourages unbounded logit growth on easy tasks. To promote calibrated continuous probabilities suitable for downstream adaptive thresholds and reranking, `exp02` minimizes a joint label-smoothed cross-entropy and Brier score loss across all four primitives plus public NLI replay anchors (`OCNLI` + `ANLI-R2`):

$$\mathcal{L}_{\text{Soft+Brier}} = (1 - \lambda_B)\,\operatorname{KL}\!\big(q_\varepsilon \,\|\, P_\theta(\cdot \mid x)\big) + \lambda_B \sum_{c \in \mathcal{O}_t} \big(P_\theta(c \mid x) - \mathbb{1}[c = y]\big)^2$$

with $\varepsilon = 0.1$ and $\lambda_B = 0.15$. Critically, variable-length option padding masks ($|\mathcal{O}_t| \in \{2, 5\}$) must explicitly zero padded entries via `torch.where(mask > 0, log_probs, 0.0)` to prevent IEEE-754 `0.0 * (-inf) = NaN` gradients.

### 2.3 Symmetric Log-Odds Calibrated DPO (`exp03b`)

When refining `Score` against hard lexical-trap distractors $(x^+, x^-)$, directly plugging the binary positive log-probability $\log \pi_\theta(R \mid x)$ into standard generative DPO yields:

$$\Delta_{\text{asym}}(x^+, x^-) = \big(\log \pi_\theta(R \mid x^+) - \log \pi_\theta(R \mid x^-)\big) - \big(\log \pi_{\text{ref}}(R \mid x^+) - \log \pi_{\text{ref}}(R \mid x^-)\big)$$

Because $\log \pi_\theta(R \mid x^+) \in (-\infty, 0]$ saturates near $0$ once a positive item is classified confidently, whereas $\log \pi_\theta(R \mid x^-)$ is unbounded below, optimization channels nearly all gradient norm into driving rejected logits toward $-\infty$. In `exp03`, this drove `z_R - z_I` as low as `-44.19`, collapsing `65.2%` of probabilities into `{0, 1}` and destroying continuous grade ordering (`NDCG@1`: `94.3% → 61.0%`).

We resolve this with **Symmetric Log-Odds Cal-DPO (`exp03b`)**. Defining the symmetric binary reward as the log-odds $r_\theta(x) = z_R(x) - z_I(x) = \log \frac{\pi_\theta(R \mid x)}{\pi_\theta(I \mid x)}$, we optimize:

$$\mathcal{L}_{\text{Cal-DPO}} = -\log \sigma\!\Big(\beta \big[(r_\theta(x^+) - r_\theta(x^-)) - (r_{\text{ref}}(x^+) - r_{\text{ref}}(x^-)) - m\big]\Big) + \lambda_s \Big(\|r_\theta(x^+) - r_{\text{ref}}(x^+)\|_2^2 + \|r_\theta(x^-) - r_{\text{ref}}(x^-)\|_2^2\Big) + \lambda_{\text{pw}} \mathcal{L}_{\text{Soft+Brier}}^{\text{pair}} + \lambda_{\text{sft}} \mathcal{L}_{\text{Soft+Brier}}^{4\text{-task}}$$

with $\beta = 0.05$, margin $m = 0.5$, $\lambda_s = 0.01$, $\lambda_{\text{pw}} = 0.25$, $\lambda_{\text{sft}} = 0.50$, and merged `exp02` weights serving as the zero-extra-VRAM reference policy via PEFT `disable_adapter()`.

### 2.4 Zero-`lm_head` Single-Step ONNX Compilation & Safe Calibration Floor

For production deployment inside Rust `kora-core`, we wrap the merged transformer backbone (`embed_tokens` → `rotary_emb` → 28 `Qwen3DecoderLayer`s with explicit 4D additive causal + padding mask → `RMSNorm`), gather only the last non-pad hidden vector via `torch.gather`, and project through the 11-row sliced $W_{\mathcal{O}} \in \mathbb{R}^{11 \times 1024}$ to emit `option_logits: float32[batch, 11]`. This cuts output-projection FLOPs by **`99.993%`** (`151,936 → 11` rows) and eliminates duplicate embedding storage.

Furthermore, because unconstrained NLL temperature fitting collapses $T_t \to 0.05$ whenever `cal_val` reaches 100% accuracy (creating OOD NLL cliffs, as observed on `exp01` Gate where test NLL jumped `0.39 → 1.66`), production `gate_config.json` enforces a conservative clamping floor $T_t \in [0.5, 5.0]$.

---

## 3. Experimental Setup

- **Frozen Test Suites**:
  - `kora-devbench-zh-en-v1`: 197 units / 432 atomic evaluations (`Gate=50`, `Relation=60 [12×5]`, `Score=47 groups / 282 pairs`, `Safety=40`), SHA256-locked.
  - `general-nli-guard-v1`: 100 held-out `OCNLI + ANLI-R2` pairs mapped onto `{ENTAILMENT, NEUTRAL, CONTRADICTION}` to audit catastrophic forgetting.
- **Zero-Leakage Training Data (`kora_gate_v1`)**: `train = 2,896` (including `882` public `OCNLI`/`ANLI` anchors), `cal_val = 323`, `dpo_pairs = 510`. `FrozenLeakFilter` (`Jaccard < 0.45`, `difflib edit_sim < 0.55`) inspected all candidates against 799 frozen test strings and rejected 58 near-duplicates.
- **Cross-Family Blind Audit**: A frontier reasoning model (`Grok 4.7`) evaluated label-stripped `kora-devbench-zh-en-v1` with zero access to ground-truth files, confirming high label fidelity (`Gate 100.0%`, `Relation 98.3% [59/60]`, `Score MRR 100.0% / NDCG@3 98.1%`, `Safety 100.0%`).
- **Hardware & Precision Guard**: Local RTX 4060 Laptop GPU (native BF16, `0.00 CU`) for `0.6B` runs (`exp01/02/03/03b`); Google Colab Standard T4 (FP16 + `GradScaler`, `1.49 CU` total) for Track A `bge-reranker-v2-m3` (`exp05/05b`) and `Qwen3-1.7B` (`exp06`). All CPU ONNX latency benchmarks ran on the same idle laptop CPU (`8` intra-op threads) and were cross-verified natively in Rust `--release` against bundled `onnxruntime.dll v1.22.0`.

---

## 4. Results & Analysis

### 4.1 Main 4-Primitive Comparison

![Figure 1: Four-Primitive Mastery Comparison](figures/fig1_4primitive_comparison.png)

| Model / Experiment | Gate F1 / Abst.Prec | Relation Acc / Macro-F1 | Score MRR / NDCG@1 / NDCG@3 | Score PW-F1 / FPR ↓ | Safety Rec / FPR ↓ | NLI Guard F1 |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| Kora v3.0.0 (`bge-small` + RRF) | 78.0% / 0.0% | 28.3% / 16.3% | 72.5% / 44.7% / 59.1% | — | 0.0% / 0.0% | — |
| `Qwen3-0.6B` (0-shot 1-step) | 84.2% / 100.0% | 20.0% / 6.7% | 82.3% / 58.2% / 72.7% | 47.6% / 100.0% | 10.0% / 0.0% | 27.8% |
| DeepSeek-Chat (Cloud Oracle) | 100.0% / 100.0% | 73.3% / 69.5% | 83.3% / 56.7% / 81.2% | 71.2% / 32.0% | 100.0% / 0.0% | — |
| Grok 4.7 (Strict Blind Oracle) | 100.0% / 100.0% | 98.3% / 98.3% | 100.0% / 98.6% / 98.1% | 84.2% / 11.3% | 100.0% / 0.0% | — |
| `exp05b` `bge-reranker-v2-m3` (Track A) | **100.0% / 100.0%** | 96.7% / 96.7% | 98.9% / 95.0% / 95.1% | **82.3% / 7.7%** | 80.0% / 25.0% | 42.4% |
| `exp01` `Qwen3-0.6B` Hard SFT | 95.1% / 85.7% | **98.3% / 98.3%** | **100.0%** / 91.5% / 96.1% | 76.6% / 21.1% | **100.0% / 0.0%** | 51.3% |
| `exp02` `Qwen3-0.6B` Soft+Brier SFT | **100.0% / 100.0%** | **98.3% / 98.3%** | **100.0%** / 94.3% / 96.9% | 76.2% / 21.7%† | **100.0% / 0.0%** | **51.7%** |
| `exp03` `Qwen3-0.6B` Naive `log P` DPO | **100.0% / 100.0%** | **98.3% / 98.3%** | 87.2% / 61.0% / 81.5% | 79.4% / 11.9% | **100.0% / 0.0%** | 48.2% |
| **`exp03b` `Qwen3-0.6B` Cal-DPO** | **100.0% / 100.0%** | **98.3% / 98.3%** | **100.0% / 95.7% / 97.2%** | 76.2% / 21.7% | **100.0% / 0.0%** | 50.5% |
| `exp06` `Qwen3-1.7B` Soft+Brier SFT | 98.5% / 100.0% | 96.7% / 96.7% | 96.8% / 85.1% / 93.1% | 80.4% / 14.4% | **100.0% / 0.0%** | 50.9% |

> † At calibrated operating threshold `thr = 0.90`, `exp02` reaches `Pointwise F1 = 81.6% / FPR = 7.7%`, matching Track A `bge-reranker-v2-m3` while maintaining `MRR = 100.0% / NDCG@3 = 96.9%`.

**Key Observations**:
- **Single-Step Causal LM vs Cross-Encoder**: Even after raising Track A's learning rate and epochs (`exp05` `lr=2e-5, 3ep` underfit at `49.6% cal_val` → `exp05b` `lr=3e-4, 5ep` reached `90.6% cal_val`), `Qwen3-0.6B` decisively beats `bge-reranker-v2-m3` on `Safety` (`+20.0` pts recall, `-25.0` pts FPR), `Relation` (`+1.6` pts), `Score NDCG@3` (`+2.1` pts), and `general-nli-guard-v1` (`+8.1–9.3` pts). Reusing pretrained option-token geometry in a causal LM eliminates cold-start classification-head fragility.
- **Local 0.6B vs Cloud Oracles**: `exp03b` ties `Grok 4.7` on `Gate` (`50/50`), `Safety` (`40/40`), `Relation` (`59/60`—making the exact same single `UNRELATED → COMPLEMENT` error on a same-domain lexical trap!), and `Score MRR` (`100.0%`), while trailing `Grok 4.7`'s `NDCG@3` by only `0.86` points (`97.21%` vs `98.07%`) and outperforming zero-shot `DeepSeek-Chat` by `+28.8` pts on Relation and `+16.0` pts on Score NDCG@3.

### 4.2 Diagnosing Asymmetric Log-Prob Collapse & Cal-DPO Recovery

![Figure 2: Asymmetric Log-Prob Collapse vs Cal-DPO](figures/fig2_dpo_collapse_vs_caldpo.png)

Figure 2(a) plots the distribution of raw logit margins ($z_R - z_I$) over all 282 `Score` candidates. In `exp03` (naive `log P(R)` DPO), negative candidates collapse into a long unbounded tail reaching `-44.2`, saturating `65.2%` of probabilities into `{0, 1}` and collapsing `NDCG@1` from `94.3%` to `61.0%` (Figure 2b). Switching to Symmetric Log-Odds Cal-DPO (`exp03b`) restores a well-behaved bimodal margin distribution centered around `[-5, +6]`, yields healthy `T_score = 1.35`, and pushes `NDCG@1` to **`95.7%`** and `NDCG@3` to **`97.2%`**.

### 4.3 Scaling Pareto Frontier (`0.6B` vs `1.7B`) & ONNX Quantization Analysis

![Figure 3: Scaling and Quantization Frontier](figures/fig3_scaling_and_quantization_pareto.png)

1. **0.6B Pareto-Dominates 1.7B (`exp06`)**: Scaling 2.8× to `Qwen3-1.7B` slightly improves default-threshold pointwise calibration (`Score ECE = 0.046`), but lags `Qwen3-0.6B` on `Gate` (`98.5%` vs `100.0%`), `Relation` (`96.7%` vs `98.3%`), and `Score` ranking (`NDCG@3 93.1%` vs `97.2%`) while tripling compute and memory overhead.
2. **SwiGLU Outlier Sensitivity in ONNX Quantization**:
   - Naive per-tensor dynamic `INT8` (`1.06 GB`) is fast (`81 ms` Gate / `108 ms` Relation), but clips `Qwen3` SwiGLU activation outliers, causing `Relation` to plunge **`-20.0` pts (`98.3% → 78.3%`)** and `Score NDCG@3` to drop `-9.3` pts.
   - Weight-only 4-bit `INT4 MatMulNBits` (`899 MB`, FP32 activations) avoids activation clipping and recovers `+13.4` pts on Relation (`91.7%`) while preserving `100.0%` Gate/Safety and `97.3%` NDCG@3.
   - **Single-file `FP16` (`1.19 GB`) achieves the best overall Pareto point on modern CPUs**: **0.0 pt loss on Relation (`98.3%`)**, `100.0%` Gate/Safety/MRR, `96.5%` NDCG@3, and **`187.9 ms` Gate / `269.1 ms` Relation / `182.2 ms` Safety** on idle 8-thread CPU—**both faster and `+28.8` pts more accurate than calling DeepSeek Cloud API (`278.6 ms`)**.

### 4.4 Probability Calibration & Temperature-Floor Stability

![Figure 4: Calibration ECE Across Recipes](figures/fig4_calibration_ece.png)

Zero-shot `Qwen3-0.6B` exhibits severe miscalibration (`Relation ECE = 0.74`, `Score ECE = 0.62`), and even `DeepSeek-Chat` exhibits `ECE = 0.27 / 0.24`. Soft+Brier SFT (`exp02`) and Cal-DPO (`exp03b`) reduce calibration error by **5–10×** across all tasks, while clamping `T_min = 0.5` in production `FP16` ONNX delivers `Gate ECE = 0.001`, `Relation ECE = 0.077`, and zero risk of OOD NLL divergence.

---

## 5. System Integration: L0 Ingest, Rust `ort` Runtime & Offline Dreaming

To verify end-to-end utility beyond offline benchmarks, we integrated `Kora-Gate` into Kora v4's production Rust engine (`crates/kora-core`, `#![forbid(unsafe_code)]`):
- **L0 Passive Ingest (`ingest.rs`)**: Read-only cursor-tracked parsers for Antigravity, Cursor, and WhisperFlow with deterministic pre-DB secret redaction (`redact_secrets()`). Real-machine verification scanned `8,368` personal events in `1.46 s`, inserted `8,344`, redacted `90` credentials, and produced `0` duplicates on rerun.
- **Native Rust `Kora-Gate` (`gate.rs`)**: Lazy `OnceLock` initialization preserves `< 200 ms` desktop cold-boot; all ONNX inference executes strictly outside SQLite's `Mutex<Connection>` and reuses the bundled `onnxruntime.dll v1.22.0` (`real_onnx_gate_smoke` passes in `--release` on both `INT4` and `FP16` packs). `kora_find` supports high-confidence abstention (`p_abstain >= 0.70`) and calibrated top-K reranking; `kora_remember` enforces prompt-injection blocking (`p_unsafe >= 0.75`) and 5-class NLI relation annotation.
- **Zero-Key Offline Dreaming (`dream.rs` & `kora_dream`)**: External MCP agents pull token-budgeted, redacted L0 episodes (`pull`) and commit distilled memory proposals (`commit`), which Kora validates through `Kora-Gate` `Safety` + `Relation` into `memory_relations` and stages exclusively in `status = 'inbox'` (zero leakage into `compile_briefing()`). WhisperFlow correction deltas are simultaneously exported as redacted DPO pairs for `whisper-cs-asr` v7.

---

## 6. Limitations & Future Work

1. **Benchmark Scale & Personalization Drift**: While `kora-devbench-zh-en-v1` (432 atomic evaluations) is rigorously cross-family audited and leak-filtered, longitudinal evaluation over multi-month real user vaults (measuring long-horizon Dreaming precision and recall decay) remains an active M5 milestone.
2. **Pointwise `Score` Calibration at `thr = 0.5`**: `exp03b` achieves near-oracle ranking (`MRR 100.0% / NDCG@3 97.2%`), while optimal pointwise F1 (`81.6% / FPR 7.7%`) occurs at `thr = 0.90` rather than `0.50`; incorporating explicit class-prior bias calibration (`logit_bias` fitted on `cal_val`) would align the `0.50` decision boundary directly without shifting ranking.
3. **SmoothQuant / AWQ INT8 & GPU Execution Providers**: Applying activation-aware smoothing (SmoothQuant/AWQ) before INT8 ONNX export should combine `INT8`'s `81 ms` CPU latency with `FP16`'s `98.3%` Relation fidelity; enabling DirectML / CoreML execution providers in `ort` will further bring laptop GPU `Score×6` reranking under `150 ms`.

---

## 7. Reproducibility Statement

All frozen benchmarks (`ml/benchmarks/`), SHA256 manifests, training configs (`ml/configs/exp01..exp06.yaml`), frozen JSON result ledgers (`docs/benchmarks/exp00-baselines.json`, `docs/benchmarks/exp01-06-ablation.json`), ONNX exporter (`ml/scripts/export_onnx.py`), and figure generator (`ml/scripts/plot_paper_figures.py`) are version-controlled on branch `feat/kora-v4-architecture`.
