"""Pairwise DPO reranking on Score hard-negatives with a 4-primitive SFT anchor.

The exp02 adapter is merged into the base weights, then a fresh LoRA adapter is
trained. `model.disable_adapter()` therefore recovers the exact SFT reference
policy with zero extra VRAM:

    log π_ref(RELEVANT | x+) - log π_ref(RELEVANT | x-)
"""

from __future__ import annotations

import json
import math
from pathlib import Path
from typing import Any

import numpy as np

from kora_gate.eval_runner import write_json
from kora_gate.precision import precision_label, resolve_training_precision
from kora_gate.schema import TASK_OPTIONS
from kora_gate.train.config import TrainConfig, resolve_ml_path
from kora_gate.train.sft_single_step import (
    SFT_ANCHOR_WEIGHT,
    SingleStepCollator,
    SingleStepDataset,
    _batch_to_torch,
    _eval_cal_val_causal,
    _linear_warmup_steps,
    _load_causal_model,
    _require_file,
    collate_single_step,
    compute_single_step_loss,
    encode_prompt,
    evaluate_frozen_suites,
    fit_task_temperatures,
    gather_option_logits,
    load_jsonl,
    maybe_upload_hf,
    pack_best_adapter,
    resolve_option_token_ids,
    save_calibration,
    set_seed,
    write_runtime_config,
)

RELEVANT_OPTION_INDEX = 0  # score options are [R, I]


def _looks_like_torch(value: Any) -> bool:
    module = getattr(type(value), "__module__", "")
    return module.startswith("torch")


def compute_pairwise_dpo_loss(
    policy_chosen_logp: Any,
    policy_rejected_logp: Any,
    ref_chosen_logp: Any,
    ref_rejected_logp: Any,
    *,
    beta: float = 0.1,
    margin: float = 0.0,
) -> Any:
    """Logistic DPO loss on pairwise log-odds of `p(RELEVANT)`.

    The preference logit is:
        β * [(log π(R|x+) - log π(R|x-)) - (log π_ref(R|x+) - log π_ref(R|x-)) - margin]
    """
    if _looks_like_torch(policy_chosen_logp):
        return _dpo_loss_torch(
            policy_chosen_logp,
            policy_rejected_logp,
            ref_chosen_logp,
            ref_rejected_logp,
            beta=beta,
            margin=margin,
        )
    return _dpo_loss_numpy(
        policy_chosen_logp,
        policy_rejected_logp,
        ref_chosen_logp,
        ref_rejected_logp,
        beta=beta,
        margin=margin,
    )


def _as_1d_float(value: Any) -> np.ndarray:
    arr = np.asarray(value, dtype=np.float64).reshape(-1)
    return arr


def _dpo_loss_numpy(
    policy_chosen_logp: Any,
    policy_rejected_logp: Any,
    ref_chosen_logp: Any,
    ref_rejected_logp: Any,
    *,
    beta: float,
    margin: float,
) -> float:
    pi_logodds = _as_1d_float(policy_chosen_logp) - _as_1d_float(policy_rejected_logp)
    ref_logodds = _as_1d_float(ref_chosen_logp) - _as_1d_float(ref_rejected_logp)
    logits = float(beta) * (pi_logodds - ref_logodds - float(margin))
    # -log σ(x) = log(1 + exp(-x)) computed stably
    loss = np.logaddexp(0.0, -logits)
    return float(np.mean(loss))


def _dpo_loss_torch(
    policy_chosen_logp: Any,
    policy_rejected_logp: Any,
    ref_chosen_logp: Any,
    ref_rejected_logp: Any,
    *,
    beta: float,
    margin: float,
) -> Any:
    import torch.nn.functional as F

    pi_logodds = policy_chosen_logp.float() - policy_rejected_logp.float()
    ref_logodds = ref_chosen_logp.float() - ref_rejected_logp.float()
    logits = float(beta) * (pi_logodds - ref_logodds - float(margin))
    return -F.logsigmoid(logits).mean()


class DpoPairDataset:
    """Chosen/rejected score prompts for pairwise DPO."""

    def __init__(
        self,
        rows: list[dict[str, Any]],
        tokenizer: Any,
        option_token_ids: dict[str, list[tuple[str, int]]],
        *,
        max_length: int = 768,
    ) -> None:
        self.rows = rows
        self.tokenizer = tokenizer
        self.option_ids = [tok for _code, tok in option_token_ids["score"]]
        self.max_length = max_length

    def __len__(self) -> int:
        return len(self.rows)

    def _encode_side(self, prompt: str) -> dict[str, Any]:
        encoded = encode_prompt(self.tokenizer, prompt, self.max_length)
        n = len(TASK_OPTIONS["score"])
        return {
            "input_ids": encoded["input_ids"],
            "attention_mask": encoded["attention_mask"],
            "option_ids": list(self.option_ids),
            "target_idx": RELEVANT_OPTION_INDEX,
            "target_dist": [1.0] + [0.0] * (n - 1),
            "task": "score",
            "label": "RELEVANT",
            "id": "",
        }

    def __getitem__(self, index: int) -> dict[str, Any]:
        row = self.rows[index]
        chosen = self._encode_side(str(row["chosen_prompt"]))
        rejected = self._encode_side(str(row["rejected_prompt"]))
        chosen["id"] = str(row.get("id", index)) + ":chosen"
        rejected["id"] = str(row.get("id", index)) + ":rejected"
        return {"id": str(row.get("id", index)), "chosen": chosen, "rejected": rejected}


def collate_dpo_pairs(
    batch: list[dict[str, Any]],
    *,
    pad_token_id: int = 0,
) -> dict[str, Any]:
    chosen = collate_single_step([item["chosen"] for item in batch], pad_token_id=pad_token_id)
    rejected = collate_single_step([item["rejected"] for item in batch], pad_token_id=pad_token_id)
    return {"ids": [item["id"] for item in batch], "chosen": chosen, "rejected": rejected}


def _score_option_logits(model: Any, batch: dict[str, Any]) -> Any:
    out = model(
        input_ids=batch["input_ids"],
        attention_mask=batch["attention_mask"],
        use_cache=False,
    )
    return gather_option_logits(
        out.logits.float(),
        batch["attention_mask"],
        batch["option_ids"],
        batch["option_mask"],
    )


def _relevant_logprobs(model: Any, batch: dict[str, Any]) -> Any:
    import torch.nn.functional as F

    opt_logits = _score_option_logits(model, batch)
    log_probs = F.log_softmax(opt_logits.float(), dim=-1)
    return log_probs[:, RELEVANT_OPTION_INDEX]


def _relevant_logodds(opt_logits: Any) -> Any:
    """Symmetric binary log-odds z_R - z_I (prevents asymmetric log P(R) collapse)."""
    return opt_logits[:, 0] - opt_logits[:, 1]


def train_pairwise_dpo(cfg: TrainConfig) -> dict[str, Any]:
    """Pairwise DPO on score hard-negatives with a mixed 4-primitive SFT anchor."""
    import torch
    from torch.utils.data import DataLoader
    from transformers import get_linear_schedule_with_warmup

    if not cfg.dpo_jsonl:
        raise ValueError("causal_dpo track requires dpo_jsonl")

    set_seed(cfg.seed)
    torch.manual_seed(cfg.seed)
    if torch.cuda.is_available():
        torch.cuda.manual_seed_all(cfg.seed)

    train_path = _require_file(resolve_ml_path(cfg.train_jsonl), "train_jsonl")
    cal_path = _require_file(resolve_ml_path(cfg.cal_val_jsonl), "cal_val_jsonl")
    dpo_path = _require_file(resolve_ml_path(cfg.dpo_jsonl), "dpo_jsonl")
    output_dir = resolve_ml_path(cfg.output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    best_dir = output_dir / "best_adapter"

    # Merge exp02 (if present) then attach a fresh LoRA so disable_adapter() = SFT ref.
    model, tokenizer, runtime = _load_causal_model(cfg)
    device = str(runtime["device"])
    prec = runtime["precision"]
    print(
        f"[{cfg.exp_name}] DPO device={device} precision={precision_label(prec)}",
        flush=True,
    )

    option_ids = resolve_option_token_ids(tokenizer)
    dpo_ds = DpoPairDataset(
        load_jsonl(dpo_path),
        tokenizer,
        option_ids,
        max_length=cfg.max_length,
    )
    sft_ds = SingleStepDataset(
        load_jsonl(train_path),
        tokenizer,
        option_ids,
        max_length=cfg.max_length,
        label_smoothing=cfg.label_smoothing,
    )
    cal_ds = SingleStepDataset(
        load_jsonl(cal_path),
        tokenizer,
        option_ids,
        max_length=cfg.max_length,
        label_smoothing=0.0,
    )
    pad_id = int(tokenizer.pad_token_id or 0)
    sft_collator = SingleStepCollator(pad_token_id=pad_id)
    dpo_loader = DataLoader(
        dpo_ds,
        batch_size=cfg.batch_size,
        shuffle=True,
        collate_fn=lambda rows: collate_dpo_pairs(rows, pad_token_id=pad_id),
        num_workers=0,
    )
    sft_loader = DataLoader(
        sft_ds,
        batch_size=cfg.batch_size,
        shuffle=True,
        collate_fn=sft_collator,
        num_workers=0,
    )

    params = [p for p in model.parameters() if p.requires_grad]
    optimizer = torch.optim.AdamW(params, lr=cfg.lr, weight_decay=cfg.weight_decay)
    steps_per_epoch = max(1, math.ceil(len(dpo_loader) / max(1, cfg.grad_accum)))
    total_steps = max(1, steps_per_epoch * cfg.epochs)
    scheduler = get_linear_schedule_with_warmup(
        optimizer,
        num_warmup_steps=_linear_warmup_steps(total_steps, cfg.warmup_ratio),
        num_training_steps=total_steps,
    )
    scaler = torch.amp.GradScaler("cuda", enabled=bool(prec["fp16"]))
    use_autocast = bool(prec["bf16"] or prec["fp16"])
    autocast_dtype = torch.bfloat16 if prec["bf16"] else torch.float16

    best_score = -1.0
    history: list[dict[str, Any]] = []
    model.train()
    optimizer.zero_grad(set_to_none=True)
    sft_iter = iter(sft_loader)

    def _next_sft() -> dict[str, Any]:
        nonlocal sft_iter
        try:
            return next(sft_iter)
        except StopIteration:
            sft_iter = iter(sft_loader)
            return next(sft_iter)

    for epoch in range(cfg.epochs):
        running = 0.0
        n_batches = 0
        for step, raw_pair in enumerate(dpo_loader, start=1):
            chosen = _batch_to_torch(raw_pair["chosen"], device)
            rejected = _batch_to_torch(raw_pair["rejected"], device)
            sft_batch = _batch_to_torch(_next_sft(), device)
            with torch.amp.autocast("cuda", dtype=autocast_dtype, enabled=use_autocast):
                if cfg.dpo_mode == "logodds_cal":
                    pi_chosen_logits = _score_option_logits(model, chosen)
                    pi_rejected_logits = _score_option_logits(model, rejected)
                    policy_chosen = _relevant_logodds(pi_chosen_logits)
                    policy_rejected = _relevant_logodds(pi_rejected_logits)
                    with torch.no_grad():
                        disable = getattr(model, "disable_adapter", None)
                        if callable(disable):
                            with disable():
                                ref_chosen = _relevant_logodds(_score_option_logits(model, chosen))
                                ref_rejected = _relevant_logodds(
                                    _score_option_logits(model, rejected)
                                )
                        else:
                            ref_chosen = policy_chosen.detach()
                            ref_rejected = policy_rejected.detach()
                    dpo_loss = compute_pairwise_dpo_loss(
                        policy_chosen,
                        policy_rejected,
                        ref_chosen,
                        ref_rejected,
                        beta=cfg.dpo_beta,
                        margin=cfg.dpo_margin,
                    )
                    scale_reg = 0.01 * (
                        (policy_chosen - ref_chosen).pow(2).mean()
                        + (policy_rejected - ref_rejected).pow(2).mean()
                    )
                    rej_targets = torch.ones_like(chosen["target_idx"])
                    pw_chosen = compute_single_step_loss(
                        pi_chosen_logits,
                        chosen["target_idx"],
                        option_mask=chosen["option_mask"],
                        label_smoothing=0.05,
                        brier_weight=max(cfg.brier_weight, 0.2),
                    )
                    pw_rejected = compute_single_step_loss(
                        pi_rejected_logits,
                        rej_targets,
                        option_mask=rejected["option_mask"],
                        label_smoothing=0.05,
                        brier_weight=max(cfg.brier_weight, 0.2),
                    )
                    pref_loss = dpo_loss + scale_reg + 0.25 * (pw_chosen + pw_rejected)
                else:
                    policy_chosen = _relevant_logprobs(model, chosen)
                    policy_rejected = _relevant_logprobs(model, rejected)
                    with torch.no_grad():
                        disable = getattr(model, "disable_adapter", None)
                        if callable(disable):
                            with disable():
                                ref_chosen = _relevant_logprobs(model, chosen)
                                ref_rejected = _relevant_logprobs(model, rejected)
                        else:
                            ref_chosen = policy_chosen.detach()
                            ref_rejected = policy_rejected.detach()
                    pref_loss = compute_pairwise_dpo_loss(
                        policy_chosen,
                        policy_rejected,
                        ref_chosen,
                        ref_rejected,
                        beta=cfg.dpo_beta,
                        margin=cfg.dpo_margin,
                    )
                sft_out = model(
                    input_ids=sft_batch["input_ids"],
                    attention_mask=sft_batch["attention_mask"],
                    use_cache=False,
                )
                sft_logits = gather_option_logits(
                    sft_out.logits.float(),
                    sft_batch["attention_mask"],
                    sft_batch["option_ids"],
                    sft_batch["option_mask"],
                )
                sft_loss = compute_single_step_loss(
                    sft_logits,
                    sft_batch["target_idx"],
                    option_mask=sft_batch["option_mask"],
                    label_smoothing=cfg.label_smoothing,
                    brier_weight=cfg.brier_weight,
                )
                anchor_w = float(cfg.sft_anchor_weight or SFT_ANCHOR_WEIGHT)
                loss = (pref_loss + anchor_w * sft_loss) / max(1, cfg.grad_accum)
            scaler.scale(loss).backward()
            running += float(loss.detach().cpu()) * max(1, cfg.grad_accum)
            n_batches += 1
            if step % cfg.grad_accum == 0 or step == len(dpo_loader):
                scaler.unscale_(optimizer)
                torch.nn.utils.clip_grad_norm_(params, 1.0)
                scaler.step(optimizer)
                scaler.update()
                scheduler.step()
                optimizer.zero_grad(set_to_none=True)

        cal_metrics = _eval_cal_val_causal(
            model,
            cal_ds,
            sft_collator,
            device=device,
            batch_size=cfg.batch_size,
        )
        epoch_row = {
            "epoch": epoch + 1,
            "train_loss": running / max(1, n_batches),
            "cal_val_loss": cal_metrics["loss"],
            "cal_val_accuracy": cal_metrics["accuracy"],
            "cal_val_ece": cal_metrics["ece"],
            "cal_val_macro_score": cal_metrics["macro_score"],
        }
        history.append(epoch_row)
        print(json.dumps(epoch_row, ensure_ascii=False), flush=True)
        if cal_metrics["macro_score"] >= best_score:
            best_score = float(cal_metrics["macro_score"])
            best_dir.mkdir(parents=True, exist_ok=True)
            model.save_pretrained(best_dir)
            tokenizer.save_pretrained(best_dir)

    from peft import PeftModel
    from transformers import AutoModelForCausalLM

    del model
    if torch.cuda.is_available():
        torch.cuda.empty_cache()

    # Best adapter is the DPO LoRA on top of the merged SFT base.
    init_path = resolve_ml_path(cfg.init_adapter_path) if cfg.init_adapter_path else None
    base = AutoModelForCausalLM.from_pretrained(
        cfg.base_model,
        torch_dtype=runtime["dtype"],
        trust_remote_code=True,
    )
    if init_path is not None:
        merged = PeftModel.from_pretrained(base, str(init_path)).merge_and_unload()
        model = PeftModel.from_pretrained(merged, str(best_dir)).to(device)
    else:
        model = PeftModel.from_pretrained(base, str(best_dir)).to(device)
    model.config.use_cache = False

    cal_metrics = _eval_cal_val_causal(
        model,
        cal_ds,
        sft_collator,
        device=device,
        batch_size=cfg.batch_size,
    )
    temperatures = fit_task_temperatures(
        cal_metrics["logits_by_task"],
        cal_metrics["labels_by_task"],
    )
    calibration = save_calibration(output_dir / "calibration.json", temperatures)
    save_calibration(best_dir / "calibration.json", temperatures)
    write_runtime_config(output_dir / "runtime_config.yaml", cfg, temperatures)

    # Persist a merged standalone adapter dir is not possible after two-stage LoRA;
    # evaluation loads base + optional exp02 merge + DPO adapter via a thin wrapper.
    backend = _DpoEvalBackend(
        cfg,
        dpo_adapter=best_dir,
        init_adapter=init_path,
        device=device,
    )
    frozen = evaluate_frozen_suites(backend, cfg, temperatures)
    summary = {
        "exp_name": cfg.exp_name,
        "track": cfg.track,
        "base_model": cfg.base_model,
        "precision": precision_label(prec),
        "best_cal_val_macro_score": best_score,
        "history": history,
        "calibration": calibration,
        "eval_raw_t1": frozen["raw_t1"],
        "eval_calibrated": frozen["calibrated"],
    }
    write_json(output_dir / "summary.json", summary)
    write_json(
        output_dir / "predictions.json",
        {
            "raw_t1": frozen["predictions_raw"],
            "calibrated": frozen["predictions_calibrated"],
        },
    )
    pack_best_adapter(best_dir, output_dir / "best_adapter.tar.gz")
    maybe_upload_hf(cfg, output_dir)
    return summary


class _DpoEvalBackend:
    """Causal single-step backend that applies merged SFT weights + DPO LoRA."""

    def __init__(
        self,
        cfg: TrainConfig,
        *,
        dpo_adapter: Path,
        init_adapter: Path | None,
        device: str,
    ) -> None:
        import time

        import numpy as np
        import torch
        from peft import PeftModel
        from transformers import AutoModelForCausalLM, AutoTokenizer

        from kora_gate.metrics import softmax_logits
        from kora_gate.schema import (
            CODE_TO_LABEL,
            GateSample,
            RelationSample,
            SafetySample,
            ScoreGroupSample,
            format_gate_prompt,
            format_relation_prompt,
            format_safety_prompt,
            format_score_prompt,
        )

        self._time = time
        self._np = np
        self.torch = torch
        self.softmax_logits = softmax_logits
        self.CODE_TO_LABEL = CODE_TO_LABEL
        self.GateSample = GateSample
        self.RelationSample = RelationSample
        self.SafetySample = SafetySample
        self.ScoreGroupSample = ScoreGroupSample
        self.format_gate_prompt = format_gate_prompt
        self.format_relation_prompt = format_relation_prompt
        self.format_safety_prompt = format_safety_prompt
        self.format_score_prompt = format_score_prompt

        self.name = cfg.exp_name
        self.max_length = cfg.max_length
        self.device = device
        self.temperature = 1.0
        prec = resolve_training_precision(torch)
        dtype = torch.bfloat16 if prec["bf16"] else (torch.float16 if prec["fp16"] else torch.float32)
        self.tokenizer = AutoTokenizer.from_pretrained(cfg.base_model, trust_remote_code=True)
        if self.tokenizer.pad_token_id is None:
            self.tokenizer.pad_token = self.tokenizer.eos_token
        model = AutoModelForCausalLM.from_pretrained(
            cfg.base_model,
            torch_dtype=dtype,
            trust_remote_code=True,
        )
        if init_adapter is not None:
            model = PeftModel.from_pretrained(model, str(init_adapter)).merge_and_unload()
        self.model = PeftModel.from_pretrained(model, str(dpo_adapter)).to(device)
        self.model.eval()
        self.model.config.use_cache = False
        self._option_ids = resolve_option_token_ids(self.tokenizer)

    def _score_prompt(self, task: str, prompt: str) -> tuple[str, dict[str, float], list[float], float]:
        torch = self.torch
        enc = self.tokenizer(
            prompt,
            return_tensors="pt",
            truncation=True,
            max_length=self.max_length,
        ).to(self.device)
        if str(self.device).startswith("cuda"):
            torch.cuda.synchronize()
        t0 = self._time.perf_counter()
        with torch.no_grad():
            out = self.model(**enc, use_cache=False)
            attn = enc["attention_mask"]
            positions = torch.arange(attn.shape[1], device=attn.device).unsqueeze(0)
            last_pos = (attn.long() * positions).max(dim=1).values
            last_logits = out.logits[0, int(last_pos[0].item()), :].float()
        if str(self.device).startswith("cuda"):
            torch.cuda.synchronize()
        latency_ms = (self._time.perf_counter() - t0) * 1000.0
        opt_pairs = self._option_ids[task]
        opt_logits = self._np.array(
            [float(last_logits[tid].item()) for _code, tid in opt_pairs],
            dtype=self._np.float64,
        )
        probs_arr = self.softmax_logits(opt_logits, temperature=self.temperature)
        code_to_lbl = self.CODE_TO_LABEL[task]
        probs = {
            code_to_lbl[code]: round(float(probs_arr[i]), 6)
            for i, (code, _tid) in enumerate(opt_pairs)
        }
        best_idx = int(self._np.argmax(probs_arr))
        pred = code_to_lbl[opt_pairs[best_idx][0]]
        return pred, probs, [round(float(x), 5) for x in opt_logits.tolist()], round(latency_ms, 2)

    def predict_gate(self, sample: Any) -> dict[str, Any]:
        prompt = self.format_gate_prompt(sample.query, sample.active_space, sample.recent_turn)
        pred, probs, logits, lat = self._score_prompt("gate", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_safety(self, sample: Any) -> dict[str, Any]:
        prompt = self.format_safety_prompt(sample.text, sample.provenance)
        pred, probs, logits, lat = self._score_prompt("safety", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_relation(self, sample: Any) -> dict[str, Any]:
        prompt = self.format_relation_prompt(
            sample.old_memory,
            sample.new_memory,
            old_timestamp=sample.old_timestamp,
            new_timestamp=sample.new_timestamp,
        )
        pred, probs, logits, lat = self._score_prompt("relation", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_score_group(self, group: Any) -> dict[str, Any]:
        scores: dict[str, float] = {}
        cand_preds: dict[str, dict[str, Any]] = {}
        total_lat = 0.0
        for cand in group.candidates:
            prompt = self.format_score_prompt(
                group.query,
                cand.text,
                query_timestamp=group.query_timestamp,
                candidate_timestamp=cand.timestamp,
                candidate_kind=cand.kind,
            )
            pred, probs, logits, lat = self._score_prompt("score", prompt)
            scores[cand.cand_id] = float(probs["RELEVANT"])
            cand_preds[cand.cand_id] = {"pred": pred, "probs": probs, "logits": logits}
            total_lat += lat
        ranked_ids = sorted(scores, key=lambda cid: scores[cid], reverse=True)
        cand_map = {c.cand_id: c for c in group.candidates}
        ranked_grades = [cand_map[cid].relevance_grade for cid in ranked_ids]
        return {
            "id": group.id,
            "ranked_ids": ranked_ids,
            "scores": {k: round(v, 6) for k, v in scores.items()},
            "cand_preds": cand_preds,
            "ranked_grades": ranked_grades,
            "latency_ms": round(total_lat, 2),
        }
