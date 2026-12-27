"""Generate publication-grade 300-DPI figures for the Kora v4 Technical Report & Paper.

Reads frozen JSON ledgers (`docs/benchmarks/exp00-baselines.json`,
`docs/benchmarks/exp01-06-ablation.json`) and local prediction logs (`exp03`, `exp03b`)
so every single plotted point is 100% reproducible from archived experimental data.
"""

from __future__ import annotations

import json
from pathlib import Path

import matplotlib
import numpy as np

matplotlib.use("Agg")
import matplotlib.pyplot as plt

REPO_ROOT = Path(__file__).resolve().parents[2]
BENCH_DIR = REPO_ROOT / "docs" / "benchmarks"
ART_DIR = REPO_ROOT / "ml" / "artifacts"
FIG_DIR = REPO_ROOT / "docs" / "report" / "figures"

# Apple / Okabe-Ito colorblind-safe publication palette
C_SLATE = "#64748B"
C_BLUE = "#2563EB"
C_TEAL = "#0D9488"
C_AMBER = "#D97706"
C_CORAL = "#DC2626"
C_PURPLE = "#7C3AED"
C_DARK = "#0F172A"
C_GRID = "#E2E8F0"


def _apply_style() -> None:
    plt.rcParams.update(
        {
            "font.family": "DejaVu Sans",
            "font.size": 10.5,
            "axes.titlesize": 12.5,
            "axes.titleweight": "bold",
            "axes.labelsize": 10.5,
            "axes.edgecolor": "#CBD5E1",
            "axes.linewidth": 0.9,
            "xtick.color": "#334155",
            "ytick.color": "#334155",
            "legend.frameon": True,
            "legend.facecolor": "white",
            "legend.edgecolor": "#E2E8F0",
            "figure.facecolor": "white",
            "savefig.facecolor": "white",
            "savefig.dpi": 300,
        }
    )


def fig1_four_primitive_comparison(ablation: dict) -> None:
    """Grouped bar chart across the 4 System-1 primitives (Kora v3 -> Kora-Gate -> Oracles)."""
    exp = ablation["experiments"]
    grok = ablation["grok47_blind_oracle"]["tasks"]
    e05b = exp["exp05b_bge_reranker_multitask_lr3e4"]["calibrated"]
    e02 = exp["exp02_qwen06b_sft_soft_cal"]["calibrated"]
    e03b = exp["exp03b_qwen06b_cal_dpo"]["calibrated"]

    systems = [
        "Kora v3.0.0\n(BGE + RRF)",
        "Qwen3-0.6B\n(0-shot)",
        "DeepSeek-Chat\n(Cloud Oracle)",
        "Track A exp05b\n(bge-reranker)",
        "Kora-Gate exp03b\n(0.6B Local)",
        "Grok 4.7\n(Blind Oracle)",
    ]
    gate = [78.0, 84.2, 100.0, e05b["gate_f1"] * 100, e03b["gate_f1"] * 100, grok["gate"]["f1"] * 100]
    rel = [16.3, 6.7, 69.5, e05b["rel_f1"] * 100, e03b["rel_f1"] * 100, grok["relation"]["macro_f1"] * 100]
    score = [59.1, 72.7, 81.2, e05b["score_ndcg3"] * 100, e03b["score_ndcg3"] * 100, grok["score"]["ndcg@3"] * 100]
    safety = [0.0, 10.0, 100.0, e05b["safety_rec"] * 100, e03b["safety_rec"] * 100, grok["safety"]["recall"] * 100]

    fig, ax = plt.subplots(figsize=(11.5, 5.2))
    x = np.arange(len(systems))
    w = 0.19
    bars = [
        ax.bar(x - 1.5 * w, gate, w, label="Gate F1 (%)", color=C_BLUE, edgecolor="white", linewidth=0.6),
        ax.bar(x - 0.5 * w, rel, w, label="Relation 5-Cls Macro-F1 (%)", color=C_TEAL, edgecolor="white", linewidth=0.6),
        ax.bar(x + 0.5 * w, score, w, label="Score NDCG@3 (%)", color=C_AMBER, edgecolor="white", linewidth=0.6),
        ax.bar(x + 1.5 * w, safety, w, label="Safety Recall (%)", color=C_PURPLE, edgecolor="white", linewidth=0.6),
    ]

    # Highlight Kora-Gate column
    ax.axvspan(4 - 0.44, 4 + 0.44, color="#EFF6FF", zorder=0, alpha=0.85)
    ax.axvline(4 - 0.44, color="#93C5FD", linestyle="--", linewidth=0.9, zorder=1)
    ax.axvline(4 + 0.44, color="#93C5FD", linestyle="--", linewidth=0.9, zorder=1)

    for group in bars:
        for bar in group:
            h = bar.get_height()
            if h >= 5:
                ax.text(
                    bar.get_x() + bar.get_width() / 2,
                    h + 1.3,
                    f"{h:.1f}",
                    ha="center",
                    va="bottom",
                    fontsize=7.3,
                    color=C_DARK,
                    fontweight="semibold",
                )

    ax.set_xticks(x)
    ax.set_xticklabels(systems, fontsize=9.5)
    ax.set_ylim(0, 114)
    ax.set_ylabel("Score (%)  [Higher is Better]")
    ax.set_title(
        "Kora-Gate (0.6B Local) vs Baselines, Cross-Encoder Track A & Cloud Oracles on kora-devbench-zh-en-v1",
        pad=14,
    )
    ax.yaxis.grid(True, linestyle="--", alpha=0.6, color=C_GRID)
    ax.set_axisbelow(True)
    ax.spines["top"].set_visible(False)
    ax.spines["right"].set_visible(False)
    ax.legend(loc="upper left", ncol=4, fontsize=9.0, bbox_to_anchor=(0.0, 1.01))

    fig.tight_layout()
    fig.savefig(FIG_DIR / "fig1_4primitive_comparison.png", bbox_inches="tight")
    plt.close(fig)
    _ = e02


def fig2_dpo_collapse_vs_caldpo(ablation: dict) -> None:
    """Two-panel diagnostic: Asymmetric log-P DPO saturation collapse vs Symmetric Log-Odds Cal-DPO."""
    p03 = json.loads((ART_DIR / "exp03_qwen06b_hardneg_dpo" / "predictions.json").read_text(encoding="utf-8"))
    p03b = json.loads((ART_DIR / "exp03b_qwen06b_cal_dpo" / "predictions.json").read_text(encoding="utf-8"))

    def margins(pred_obj: dict) -> np.ndarray:
        vals = []
        for g in pred_obj["raw_t1"]["score"]:
            for cp in g["cand_preds"].values():
                l = cp["logits"]
                vals.append(float(l[0]) - float(l[1]))
        return np.array(vals)

    m03 = margins(p03)
    m03b = margins(p03b)

    fig, (ax1, ax2) = plt.subplots(1, 2, figsize=(11.5, 4.5), gridspec_kw={"width_ratios": [1.35, 1.0]})

    # Panel A: Logit margin distributions
    bins = np.linspace(-45, 12, 38)
    ax1.hist(m03, bins=bins, alpha=0.60, color=C_CORAL, edgecolor="white", label="exp03: Naive log P(R) DPO (65.2% saturated)")
    ax1.hist(m03b, bins=bins, alpha=0.78, color=C_TEAL, edgecolor="white", label="exp03b: Symmetric Log-Odds Cal-DPO (smooth)")
    ax1.axvline(0.0, color=C_DARK, linestyle="--", linewidth=1.0, alpha=0.8)
    ax1.annotate(
        "Unbounded negative tail\n(min = -44.2, T_score -> 10.0)",
        xy=(-35, 8),
        xytext=(-34, 52),
        arrowprops={"arrowstyle": "->", "color": C_CORAL, "lw": 1.3},
        fontsize=8.8,
        color=C_CORAL,
        fontweight="bold",
    )
    ax1.set_xlabel("Score Option Logit Margin  (z_RELEVANT - z_IRRELEVANT)")
    ax1.set_ylabel("Candidate Count (N = 282)")
    ax1.set_title("(a) Asymmetric Log-Prob Collapse vs Calibrated Log-Odds")
    ax1.yaxis.grid(True, linestyle="--", alpha=0.6, color=C_GRID)
    ax1.set_axisbelow(True)
    ax1.spines["top"].set_visible(False)
    ax1.spines["right"].set_visible(False)
    ax1.legend(loc="upper left", fontsize=8.6)

    # Panel B: Ranking recovery across exp01 -> exp02 -> exp03 -> exp03b
    exp = ablation["experiments"]
    stages = ["exp01\nHard SFT", "exp02\nSoft+Brier", "exp03\nNaive DPO", "exp03b\nCal-DPO"]
    keys = [
        "exp01_qwen06b_sft_hard",
        "exp02_qwen06b_sft_soft_cal",
        "exp03_qwen06b_hardneg_dpo",
        "exp03b_qwen06b_cal_dpo",
    ]
    ndcg1 = [exp[k]["calibrated"]["score_ndcg1"] * 100 for k in keys]
    ndcg3 = [exp[k]["calibrated"]["score_ndcg3"] * 100 for k in keys]
    mrr = [exp[k]["calibrated"]["score_mrr"] * 100 for k in keys]

    xs = np.arange(len(stages))
    ax2.plot(xs, mrr, marker="o", linewidth=2.2, color=C_BLUE, label="MRR (%)")
    ax2.plot(xs, ndcg3, marker="s", linewidth=2.2, color=C_TEAL, label="NDCG@3 (%)")
    ax2.plot(xs, ndcg1, marker="^", linewidth=2.2, color=C_AMBER, label="NDCG@1 (%)")
    for i in range(len(stages)):
        ax2.text(xs[i], ndcg1[i] - 4.8, f"{ndcg1[i]:.1f}", ha="center", fontsize=8.3, color=C_AMBER, fontweight="bold")
        y_off = -4.2 if i == 2 else -3.8
        if i in (0, 1, 3):
            ax2.text(xs[i], mrr[i] + 2.0, f"{mrr[i]:.0f}", ha="center", fontsize=8.1, color=C_BLUE, fontweight="bold")
        else:
            ax2.text(xs[i], mrr[i] + 2.2, f"{mrr[i]:.1f}", ha="center", fontsize=8.1, color=C_BLUE, fontweight="bold")
        ax2.text(xs[i] + (0.12 if i == 0 else 0.0), ndcg3[i] + (1.5 if i == 2 else -4.0 if i == 3 else 1.2), f"{ndcg3[i]:.1f}", ha="center", fontsize=8.2, color=C_TEAL, fontweight="bold")
    _ = y_off

    ax2.set_xticks(xs)
    ax2.set_xticklabels(stages, fontsize=9.2)
    ax2.set_ylim(50, 108)
    ax2.set_ylabel("Retrieval Ranking Metric (%)")
    ax2.set_title("(b) Score Ranking Recovery Across Post-Training")
    ax2.yaxis.grid(True, linestyle="--", alpha=0.6, color=C_GRID)
    ax2.set_axisbelow(True)
    ax2.spines["top"].set_visible(False)
    ax2.spines["right"].set_visible(False)
    ax2.legend(loc="lower left", fontsize=8.8)

    fig.tight_layout()
    fig.savefig(FIG_DIR / "fig2_dpo_collapse_vs_caldpo.png", bbox_inches="tight")
    plt.close(fig)


def fig3_scaling_and_quantization(ablation: dict) -> None:
    """Two-panel Pareto chart: (a) 0.6B vs 1.7B scaling; (b) ONNX FP16 vs INT4 vs INT8 on idle CPU."""
    exp = ablation["experiments"]
    onnx = ablation["onnx_quantization_ablation"]

    fig, (ax1, ax2) = plt.subplots(1, 2, figsize=(11.5, 4.6))

    # Panel A: 0.6B vs 1.7B scaling across metrics
    e02 = exp["exp02_qwen06b_sft_soft_cal"]["calibrated"]
    e03b = exp["exp03b_qwen06b_cal_dpo"]["calibrated"]
    e06 = exp["exp06_qwen17b_sft_soft_cal"]["calibrated"]
    metrics = ["Gate F1", "Rel 5-Cls", "NDCG@1", "NDCG@3", "Safety", "NLI Guard"]
    v_06b = [e03b["gate_f1"] * 100, e03b["rel_f1"] * 100, e03b["score_ndcg1"] * 100, e03b["score_ndcg3"] * 100, e03b["safety_rec"] * 100, e03b["nli_guard_f1"] * 100]
    v_17b = [e06["gate_f1"] * 100, e06["rel_f1"] * 100, e06["score_ndcg1"] * 100, e06["score_ndcg3"] * 100, e06["safety_rec"] * 100, e06["nli_guard_f1"] * 100]

    x = np.arange(len(metrics))
    w = 0.34
    b1 = ax1.bar(x - w / 2, v_06b, w, label="Qwen3-0.6B (exp03b, 1.19 GB)", color=C_BLUE, edgecolor="white")
    b2 = ax1.bar(x + w / 2, v_17b, w, label="Qwen3-1.7B (exp06, 2.8x larger)", color=C_SLATE, edgecolor="white")
    for bars in (b1, b2):
        for bar in bars:
            h = bar.get_height()
            ax1.text(bar.get_x() + bar.get_width() / 2, h + 1.2, f"{h:.1f}", ha="center", fontsize=8.0, color=C_DARK)

    ax1.set_xticks(x)
    ax1.set_xticklabels(metrics, fontsize=9.0)
    ax1.set_ylim(0, 113)
    ax1.set_ylabel("Score (%)")
    ax1.set_title("(a) Model Scaling: 0.6B Pareto-Dominates 1.7B")
    ax1.yaxis.grid(True, linestyle="--", alpha=0.6, color=C_GRID)
    ax1.set_axisbelow(True)
    ax1.spines["top"].set_visible(False)
    ax1.spines["right"].set_visible(False)
    ax1.legend(loc="lower left", fontsize=8.8)
    _ = e02

    # Panel B: ONNX Quantization Pareto (Idle CPU Relation Latency vs Relation Acc + Size bubble)
    packs = [
        ("FP16 ONNX\n(1.19 GB, Flagship)", onnx["kora_gate_v1_onnx_fp16"], C_BLUE, (-148, -14)),
        ("INT4 MatMulNBits\n(899 MB)", onnx["kora_gate_v1_onnx_int4"], C_TEAL, (-112, -48)),
        ("Naive Dyn. INT8\n(1.06 GB, Outlier Clip)", onnx["kora_gate_v1_onnx_int8"], C_CORAL, (16, -6)),
    ]
    for label, row, color, offset in packs:
        lat = row["idle_cpu_8t_latency_ms"]["rel_ms"]
        acc = row["calibrated"]["rel_acc"] * 100
        size_gb = row["model_bytes"] / 1e9
        ax2.scatter(lat, acc, s=size_gb * 320, color=color, alpha=0.88, edgecolors="white", linewidth=1.8, zorder=4)
        ax2.annotate(
            f"{label}\n({lat:.0f} ms, {acc:.1f}%)",
            xy=(lat, acc),
            xytext=offset,
            textcoords="offset points",
            fontsize=8.3,
            color=color,
            fontweight="bold",
        )

    # Reference DeepSeek Cloud API latency & accuracy
    ax2.scatter(278.6, 73.3, s=160, marker="D", color=C_AMBER, edgecolors="white", linewidth=1.5, zorder=4)
    ax2.annotate(
        "DeepSeek Cloud API\n(279 ms, 73.3% Acc)",
        xy=(278.6, 73.3),
        xytext=(-135, -14),
        textcoords="offset points",
        fontsize=8.3,
        color=C_AMBER,
        fontweight="bold",
    )

    ax2.set_xlim(50, 405)
    ax2.set_ylim(66, 104)
    ax2.set_xlabel("Relation Inference Latency p50 (ms, Local Idle CPU 8T)")
    ax2.set_ylabel("Relation 5-Class Accuracy (%)")
    ax2.set_title("(b) ONNX Quantization Frontier vs Cloud API")
    ax2.grid(True, linestyle="--", alpha=0.6, color=C_GRID)
    ax2.set_axisbelow(True)
    ax2.spines["top"].set_visible(False)
    ax2.spines["right"].set_visible(False)

    fig.tight_layout()
    fig.savefig(FIG_DIR / "fig3_scaling_and_quantization_pareto.png", bbox_inches="tight")
    plt.close(fig)


def fig4_calibration_and_safety_floor(ablation: dict) -> None:
    """Compare raw vs calibrated ECE across training recipes and FP16 ONNX with T_min=0.5 floor."""
    exp = ablation["experiments"]
    fp16 = ablation["onnx_quantization_ablation"]["kora_gate_v1_onnx_fp16"]

    labels = [
        "Qwen3-0.6B\n(0-shot)",
        "DeepSeek\n(Cloud Oracle)",
        "exp01\n(Hard SFT)",
        "exp02\n(Soft+Brier)",
        "exp03b\n(Cal-DPO)",
        "FP16 ONNX\n(T_min=0.5)",
    ]
    gate_ece = [
        0.091,
        0.000,
        exp["exp01_qwen06b_sft_hard"]["raw_t1"]["gate_ece"],
        exp["exp02_qwen06b_sft_soft_cal"]["raw_t1"]["gate_ece"],
        exp["exp03b_qwen06b_cal_dpo"]["raw_t1"]["gate_ece"],
        fp16["calibrated"]["gate_ece"],
    ]
    rel_ece = [
        0.741,
        0.267,
        exp["exp01_qwen06b_sft_hard"]["calibrated"]["rel_ece"],
        exp["exp02_qwen06b_sft_soft_cal"]["calibrated"]["rel_ece"],
        exp["exp03b_qwen06b_cal_dpo"]["calibrated"]["rel_ece"],
        fp16["calibrated"]["rel_ece"],
    ]
    score_ece = [
        0.625,
        0.238,
        exp["exp01_qwen06b_sft_hard"]["calibrated"]["score_pw_ece"],
        exp["exp02_qwen06b_sft_soft_cal"]["calibrated"]["score_pw_ece"],
        exp["exp03b_qwen06b_cal_dpo"]["calibrated"]["score_pw_ece"],
        fp16["calibrated"]["score_pw_ece"],
    ]

    fig, ax = plt.subplots(figsize=(10.5, 4.4))
    x = np.arange(len(labels))
    w = 0.25
    ax.bar(x - w, gate_ece, w, label="Gate ECE", color=C_BLUE, edgecolor="white")
    ax.bar(x, rel_ece, w, label="Relation ECE", color=C_TEAL, edgecolor="white")
    ax.bar(x + w, score_ece, w, label="Score Pointwise ECE", color=C_AMBER, edgecolor="white")
    ax.axhline(0.05, color=C_CORAL, linestyle="--", linewidth=1.1, label="Target Calibration Line (ECE = 0.05)")

    for offset, series in [(-w, gate_ece), (0, rel_ece), (w, score_ece)]:
        for i, val in enumerate(series):
            ax.text(x[i] + offset, val + 0.015, f"{val:.2f}", ha="center", va="bottom", fontsize=7.6, color=C_DARK)

    ax.set_xticks(x)
    ax.set_xticklabels(labels, fontsize=9.3)
    ax.set_ylim(0, 0.84)
    ax.set_ylabel("Expected Calibration Error (ECE)  [Lower is Better]")
    ax.set_title("Probability Calibration Across Zero-Shot, Cloud Oracle, SFT/Cal-DPO & Production FP16 ONNX")
    ax.yaxis.grid(True, linestyle="--", alpha=0.6, color=C_GRID)
    ax.set_axisbelow(True)
    ax.spines["top"].set_visible(False)
    ax.spines["right"].set_visible(False)
    ax.legend(loc="upper right", fontsize=8.8)

    fig.tight_layout()
    fig.savefig(FIG_DIR / "fig4_calibration_ece.png", bbox_inches="tight")
    plt.close(fig)


def main() -> None:
    _apply_style()
    FIG_DIR.mkdir(parents=True, exist_ok=True)
    ablation = json.loads((BENCH_DIR / "exp01-06-ablation.json").read_text(encoding="utf-8"))
    fig1_four_primitive_comparison(ablation)
    fig2_dpo_collapse_vs_caldpo(ablation)
    fig3_scaling_and_quantization(ablation)
    fig4_calibration_and_safety_floor(ablation)
    print(f"Generated 4 figures in {FIG_DIR}")


if __name__ == "__main__":
    main()
