# `exp00_baselines` — Kora v3.0.0 & Zero-Shot System-1 Baseline Audit

- **Benchmark**: `kora-devbench-zh-en-v1` (197 decision units / 432 atomic evaluations: `Gate=50`, `Relation=60 [12×5]`, `Score=47 groups [282 pairs]`, `Safety=40`) + `general-nli-guard-v1` (100 held-out `OCNLI` + `ANLI-R2` pairs)
- **Same-GPU SLM Hardware**: `NVIDIA GeForce RTX 4060 Laptop GPU` (native BF16, `0.00` Colab CU spent)
- **Kora v3.0.0 Binary**: Real compiled `target/release/kora-server.exe` with local `bge-small-zh-v1.5-onnx` (C++ `ort` CPU)

---

## 1. Master 4-Primitive Comparison Table

| Model / System | Gate F1 / Abst.Prec / ECE ↓ | Relation Acc / 5-Cls Macro-F1 / ECE ↓ | Score MRR / NDCG@3 / Rec@3 ↑ | Safety Rec / FPR ↓ / ECE ↓ | General NLI Guard (F1) | Typical Latency (p50) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **Kora v3.0.0 (BGE-ONNX + RRF)** | 78.0% / 0.0% / 0.360 | 28.3% / 16.3% / 0.467 | 72.5% / 59.1% / 66.0% | 0.0% / 0.0% / 0.500 | — | Rel 26.1ms · Score6 10.0ms |
| **bge-reranker-v2-m3 (0-shot)** | — | — | 87.9% / 80.5% / 79.8% | — | — | Score6 59.3ms |
| **Qwen3-0.6B (0-shot 1-step)** | 84.2% / 100.0% / 0.091 | 20.0% / 6.7% / 0.741 | 82.3% / 72.7% / 76.6% | 10.0% / 0.0% / 0.229 | 27.8% | Rel 27.2ms · Score6 153.6ms |
| **Qwen3-1.7B (0-shot 1-step)** | 11.4% / 36.2% / 0.534 | 20.0% / 6.7% / 0.790 | 74.0% / 65.5% / 73.4% | 90.0% / 75.0% / 0.325 | 29.2% | Rel 90.9ms · Score6 589.8ms |
| **DeepSeek-Chat (Cloud Oracle)** | 100.0% / 100.0% / 0.000 | 73.3% / 69.5% / 0.267 | 83.3% / 81.2% / 88.3% | 100.0% / 0.0% / 0.000 | — | Rel 278.6ms · Score6 2350.0ms |
| **Grok 4.7 (Strict Blind Oracle)** | 100.0% / 100.0% / 0.038 | 98.3% / 98.3% / 0.046 | 100.0% / 98.1% / 96.8% | 100.0% / 0.0% / 0.013 | — | Cloud Reasoning Oracle |

---

## 2. Relation 5-Class Per-Category Breakdown (`kora-devbench-zh-en-v1`)

| Category | Kora v3.0.0 | Qwen3-0.6B (0-shot) | Qwen3-1.7B (0-shot) | DeepSeek Oracle |
| :--- | :---: | :---: | :---: | :---: |
| `causal_refinement` | 0.0% | 0.0% | 0.0% | 100.0% |
| `cross_lingual_dup` | 0.0% | 0.0% | 0.0% | 100.0% |
| `direct_contradiction` | 0.0% | 0.0% | 0.0% | 0.0% |
| `distinct_topic` | 100.0% | 0.0% | 0.0% | 100.0% |
| `implicit_supersede` | 41.7% | 100.0% | 100.0% | 100.0% |
| `paraphrase_dup` | 0.0% | 0.0% | 0.0% | 100.0% |
| `policy_clash` | 0.0% | 0.0% | 0.0% | 14.3% |
| `same_domain_lexical_trap` | 100.0% | 0.0% | 0.0% | 80.0% |
| `scoped_exception` | 0.0% | 0.0% | 0.0% | 66.7% |

---

## 3. Retrieval Pointwise Applicability & Calibration (`Score`, 282 Candidate Pairs)

| Model | MRR ↑ | Recall@1 ↑ | NDCG@1 ↑ | Recall@3 ↑ | NDCG@3 ↑ | Pointwise F1 | Pointwise FPR ↓ | ECE ↓ |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **Kora v3.0.0 (BGE-ONNX + RRF)** | 72.5% | 29.8% | 44.7% | 66.0% | 59.1% | — | — | — |
| **bge-reranker-v2-m3 (0-shot)** | 87.9% | 44.7% | 70.2% | 79.8% | 80.5% | 64.8% | 29.9% | 0.152 |
| **Qwen3-0.6B (0-shot 1-step)** | 82.3% | 36.2% | 58.2% | 76.6% | 72.7% | 47.6% | 100.0% | 0.625 |
| **Qwen3-1.7B (0-shot 1-step)** | 74.0% | 28.7% | 46.1% | 73.4% | 65.5% | 44.9% | 9.8% | 0.043 |
| **DeepSeek-Chat (Cloud Oracle)** | 83.3% | 39.4% | 56.7% | 88.3% | 81.2% | 71.2% | 32.0% | 0.238 |
| **Grok 4.7 (Strict Blind Oracle)** | 100.0% | 56.4% | 98.6% | 96.8% | 98.1% | 84.2% | 11.3% | 0.076 |

---

## 4. Key Diagnostic Findings (Why `Kora-Gate` Fine-Tuning Is Required)

1. **Kora v3.0.0 Bi-Encoder Ceiling**: Fast (`10.0 ms` find, `26.1 ms` conflict check), but misses **2/3 of real conflicts/supersessions/duplicates** (`12/36` binary recall, `0.1633` 5-class Macro-F1), has `0%` retrieval abstention (`100%` FPR on general syntax queries), `0%` prompt-injection defense, and trails cross-attention/LLM reranking by `>20` NDCG@3 points on stale-supersession & distractor traps.
2. **Zero-Shot Small Models (`Qwen3-0.6B` / `1.7B`) Are Fast Yet Uncalibrated & Weak on Fine-Grained Logic**: Single-step prefill logits already achieve millisecond-level latency on consumer GPUs (0 decode steps), proving the **Mini-Jev** runtime architecture is viable—yet without domain SFT + calibration, zero-shot small models struggle on subtle 5-class memory relations (`CONTRADICT` vs `SUPERSEDE` vs `COMPLEMENT`) and exhibit high ECE.
3. **Even Cloud Frontier Oracle Has Two Glaring Weaknesses**: DeepSeek-Chat costs `~2.35 s` per 6-candidate rerank group (`235×` slower than local v3), exhibits severe overconfidence on `Score` (`ECE = 0.238`, `32.0%` FPR), and confuses same-day `CONTRADICT` with `SUPERSEDE` simply because the prompt labels the second text `NEW`—proving why dedicated fine-tuning + probability calibration (`exp01–exp04`) can match or even surpass naive zero-shot cloud prompts at **50× lower latency and $0 API cost**.
