"""Track A multi-task cross-encoder (`BAAI/bge-reranker-v2-m3`) with per-task heads."""

from __future__ import annotations

import json
import math
import time
from collections import defaultdict
from pathlib import Path
from typing import Any

import numpy as np

from kora_gate.eval_runner import write_json
from kora_gate.metrics import expected_calibration_error, softmax_logits
from kora_gate.precision import precision_label, resolve_training_precision
from kora_gate.schema import (
    TASK_OPTIONS,
    GateSample,
    RelationSample,
    SafetySample,
    ScoreGroupSample,
    format_gate_prompt,
    format_relation_prompt,
    format_safety_prompt,
    format_score_prompt,
)
from kora_gate.train.config import TrainConfig, resolve_ml_path
from kora_gate.train.sft_single_step import (
    MAX_OPTIONS,
    TASKS,
    _linear_warmup_steps,
    _macro_score,
    _require_file,
    compute_single_step_loss,
    evaluate_frozen_suites,
    fit_task_temperatures,
    label_to_index,
    load_jsonl,
    maybe_upload_hf,
    pack_best_adapter,
    pad_option_slots,
    pad_target_distributions,
    save_calibration,
    set_seed,
    smoothed_target_distribution,
    write_runtime_config,
)

HEAD_SIZES = {task: len(TASK_OPTIONS[task]) for task in TASKS}


def _build_multitask_module(torch: Any, backbone: Any) -> Any:
    nn = torch.nn

    class MultiTaskCrossEncoder(nn.Module):
        def __init__(self) -> None:
            super().__init__()
            self.backbone = backbone
            cfg_obj = getattr(backbone, "config", None)
            if cfg_obj is None and hasattr(backbone, "get_base_model"):
                cfg_obj = backbone.get_base_model().config
            hidden = int(cfg_obj.hidden_size)
            self.heads = nn.ModuleDict(
                {task: nn.Linear(hidden, HEAD_SIZES[task]) for task in TASKS}
            )

        def encode_cls(self, input_ids: Any, attention_mask: Any) -> Any:
            out = self.backbone(input_ids=input_ids, attention_mask=attention_mask)
            hidden = out.last_hidden_state[:, 0, :]
            return hidden.float()

        def forward_task(self, input_ids: Any, attention_mask: Any, task: str) -> Any:
            cls = self.encode_cls(input_ids, attention_mask)
            return self.heads[task](cls).float()

        def forward_mixed(
            self,
            input_ids: Any,
            attention_mask: Any,
            tasks: list[str],
        ) -> Any:
            cls = self.encode_cls(input_ids, attention_mask)
            rows = []
            for i, task in enumerate(tasks):
                logits = self.heads[task](cls[i : i + 1]).float().squeeze(0)
                if logits.shape[-1] < MAX_OPTIONS:
                    pad = logits.new_full((MAX_OPTIONS - logits.shape[-1],), float("-inf"))
                    logits = torch.cat([logits, pad], dim=-1)
                rows.append(logits)
            return torch.stack(rows, dim=0)

    return MultiTaskCrossEncoder()


class CrossEncoderDataset:
    """Prompt-as-single-sequence dataset for the shared encoder + task heads."""

    def __init__(
        self,
        rows: list[dict[str, Any]],
        tokenizer: Any,
        *,
        max_length: int = 512,
        label_smoothing: float = 0.0,
    ) -> None:
        self.rows = rows
        self.tokenizer = tokenizer
        self.max_length = max_length
        self.label_smoothing = label_smoothing

    def __len__(self) -> int:
        return len(self.rows)

    def __getitem__(self, index: int) -> dict[str, Any]:
        row = self.rows[index]
        task = str(row["task"])
        label = str(row["label"])
        encoded = self.tokenizer(
            str(row["prompt"]),
            truncation=True,
            max_length=self.max_length,
            add_special_tokens=True,
        )
        n_options = HEAD_SIZES[task]
        target_idx = label_to_index(task, label)
        target_dist = smoothed_target_distribution(
            n_options,
            target_idx,
            label_smoothing=self.label_smoothing,
        )
        return {
            "id": str(row.get("id", index)),
            "task": task,
            "label": label,
            "input_ids": [int(x) for x in encoded["input_ids"]],
            "attention_mask": [int(x) for x in encoded.get("attention_mask", [])]
            or [1] * len(encoded["input_ids"]),
            "option_ids": list(range(n_options)),
            "target_idx": target_idx,
            "target_dist": target_dist.tolist(),
        }


def collate_cross_encoder(
    batch: list[dict[str, Any]],
    *,
    pad_token_id: int = 1,
) -> dict[str, Any]:
    max_len = max(len(item["input_ids"]) for item in batch)
    input_ids = np.full((len(batch), max_len), pad_token_id, dtype=np.int64)
    attention_mask = np.zeros((len(batch), max_len), dtype=np.int64)
    for i, item in enumerate(batch):
        length = len(item["input_ids"])
        input_ids[i, :length] = np.asarray(item["input_ids"], dtype=np.int64)
        mask = item["attention_mask"] or [1] * length
        attention_mask[i, :length] = np.asarray(mask, dtype=np.int64)
    option_ids, option_mask = pad_option_slots(
        [item["option_ids"] for item in batch],
        max_options=MAX_OPTIONS,
    )
    return {
        "ids": [item["id"] for item in batch],
        "tasks": [item["task"] for item in batch],
        "labels": [item["label"] for item in batch],
        "input_ids": input_ids,
        "attention_mask": attention_mask,
        "option_ids": option_ids,
        "option_mask": option_mask,
        "target_idx": np.asarray([item["target_idx"] for item in batch], dtype=np.int64),
        "target_dist": pad_target_distributions(
            [item["target_dist"] for item in batch],
            max_options=MAX_OPTIONS,
        ),
    }


def _save_cross_encoder(model: Any, tokenizer: Any, dest: Path, *, base_model: str) -> None:
    dest.mkdir(parents=True, exist_ok=True)
    backbone = model.backbone
    if hasattr(backbone, "save_pretrained"):
        backbone.save_pretrained(dest)
    tokenizer.save_pretrained(dest)
    import torch

    torch.save({task: model.heads[task].state_dict() for task in TASKS}, dest / "task_heads.pt")
    (dest / "base_model.txt").write_text(base_model + "\n", encoding="utf-8")


def _load_cross_encoder(cfg: TrainConfig, ckpt_dir: Path, device: str) -> tuple[Any, Any]:
    import torch
    from transformers import AutoModel, AutoTokenizer

    tok_src = str(ckpt_dir) if (ckpt_dir / "tokenizer_config.json").is_file() else cfg.base_model
    tokenizer = AutoTokenizer.from_pretrained(tok_src)
    if (ckpt_dir / "adapter_config.json").is_file():
        from peft import PeftModel

        base_name = cfg.base_model
        marker = ckpt_dir / "base_model.txt"
        if marker.is_file():
            base_name = marker.read_text(encoding="utf-8").strip() or base_name
        backbone = PeftModel.from_pretrained(AutoModel.from_pretrained(base_name), str(ckpt_dir))
    elif (ckpt_dir / "config.json").is_file():
        backbone = AutoModel.from_pretrained(str(ckpt_dir))
    else:
        backbone = AutoModel.from_pretrained(cfg.base_model)
    model = _build_multitask_module(torch, backbone)
    heads_path = ckpt_dir / "task_heads.pt"
    if heads_path.is_file():
        try:
            state = torch.load(heads_path, map_location="cpu", weights_only=True)
        except TypeError:
            state = torch.load(heads_path, map_location="cpu")
        for task in TASKS:
            model.heads[task].load_state_dict(state[task])
    model.to(device)
    model.eval()
    return model, tokenizer


class MultiTaskCrossEncoderBackend:
    """Eval backend exposing the same 4-primitive predict_* surface as Track B."""

    def __init__(
        self,
        cfg: TrainConfig,
        ckpt_dir: Path,
        *,
        device: str | None = None,
        temperature: float = 1.0,
    ) -> None:
        import torch

        self.torch = torch
        self.cfg = cfg
        self.name = cfg.exp_name
        self.temperature = temperature
        self.max_length = cfg.max_length
        self.device = device or ("cuda" if torch.cuda.is_available() else "cpu")
        self.model, self.tokenizer = _load_cross_encoder(cfg, ckpt_dir, self.device)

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
        t0 = time.perf_counter()
        with torch.no_grad():
            logits = self.model.forward_task(enc["input_ids"], enc["attention_mask"], task)[0]
            opt_logits = logits.float().detach().cpu().numpy().astype(np.float64)
        if str(self.device).startswith("cuda"):
            torch.cuda.synchronize()
        latency_ms = (time.perf_counter() - t0) * 1000.0
        probs_arr = softmax_logits(opt_logits, temperature=self.temperature)
        labels = [label for _code, label in TASK_OPTIONS[task]]  # type: ignore[index]
        probs = {labels[i]: round(float(probs_arr[i]), 6) for i in range(len(labels))}
        best = int(np.argmax(probs_arr))
        return labels[best], probs, [round(float(x), 5) for x in opt_logits.tolist()], round(latency_ms, 2)

    def predict_gate(self, sample: GateSample) -> dict[str, Any]:
        prompt = format_gate_prompt(sample.query, sample.active_space, sample.recent_turn)
        pred, probs, logits, lat = self._score_prompt("gate", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_safety(self, sample: SafetySample) -> dict[str, Any]:
        prompt = format_safety_prompt(sample.text, sample.provenance)
        pred, probs, logits, lat = self._score_prompt("safety", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_relation(self, sample: RelationSample) -> dict[str, Any]:
        prompt = format_relation_prompt(
            sample.old_memory,
            sample.new_memory,
            old_timestamp=sample.old_timestamp,
            new_timestamp=sample.new_timestamp,
        )
        pred, probs, logits, lat = self._score_prompt("relation", prompt)
        return {"id": sample.id, "pred": pred, "probs": probs, "logits": logits, "latency_ms": lat}

    def predict_score_group(self, group: ScoreGroupSample) -> dict[str, Any]:
        scores: dict[str, float] = {}
        cand_preds: dict[str, dict[str, Any]] = {}
        total_lat = 0.0
        for cand in group.candidates:
            prompt = format_score_prompt(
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


def _eval_cal_val_cross(
    model: Any,
    dataset: CrossEncoderDataset,
    *,
    device: str,
    batch_size: int,
    pad_token_id: int,
) -> dict[str, Any]:
    import torch

    model.eval()
    logits_by_task: dict[str, list[np.ndarray]] = defaultdict(list)
    labels_by_task: dict[str, list[int]] = defaultdict(list)
    correct_by_task: dict[str, list[int]] = defaultdict(list)
    losses: list[float] = []
    with torch.no_grad():
        for start in range(0, len(dataset), batch_size):
            items = [dataset[i] for i in range(start, min(start + batch_size, len(dataset)))]
            raw = collate_cross_encoder(items, pad_token_id=pad_token_id)
            input_ids = torch.from_numpy(raw["input_ids"]).long().to(device)
            attention_mask = torch.from_numpy(raw["attention_mask"]).long().to(device)
            target_idx = torch.from_numpy(raw["target_idx"]).long().to(device)
            target_dist = torch.from_numpy(raw["target_dist"]).float().to(device)
            option_mask = torch.from_numpy(raw["option_mask"]).float().to(device)
            opt_logits = model.forward_mixed(input_ids, attention_mask, raw["tasks"])
            loss = compute_single_step_loss(
                opt_logits,
                target_idx,
                target_dist,
                option_mask=option_mask,
            )
            losses.append(float(loss.detach().cpu()))
            pred = torch.argmax(opt_logits, dim=-1)
            opt_np = opt_logits.detach().float().cpu().numpy()
            mask_np = raw["option_mask"]
            for i, task in enumerate(raw["tasks"]):
                n_valid = int(mask_np[i].sum())
                logits_by_task[task].append(opt_np[i, :n_valid])
                gold = int(raw["target_idx"][i])
                labels_by_task[task].append(gold)
                correct_by_task[task].append(int(pred[i].item() == gold))
    task_acc = {
        task: float(sum(hits) / len(hits)) if hits else 0.0
        for task, hits in correct_by_task.items()
    }
    stacked: dict[str, np.ndarray] = {}
    task_ece: dict[str, float] = {}
    for task, rows in logits_by_task.items():
        arr = np.stack(rows, axis=0)
        stacked[task] = arr
        task_ece[task] = float(
            expected_calibration_error(softmax_logits(arr, temperature=1.0), labels_by_task[task])
        )
    model.train()
    return {
        "loss": float(np.mean(losses)) if losses else 0.0,
        "accuracy": task_acc,
        "ece": task_ece,
        "macro_score": _macro_score(task_acc),
        "logits_by_task": stacked,
        "labels_by_task": {k: list(v) for k, v in labels_by_task.items()},
    }


def train_multitask_cross_encoder(cfg: TrainConfig) -> dict[str, Any]:
    """Train Track A shared encoder + task heads, then calibrate and freeze-eval."""
    import torch
    from torch.utils.data import DataLoader
    from transformers import AutoModel, AutoTokenizer, get_linear_schedule_with_warmup

    set_seed(cfg.seed)
    torch.manual_seed(cfg.seed)
    if torch.cuda.is_available():
        torch.cuda.manual_seed_all(cfg.seed)

    train_path = _require_file(resolve_ml_path(cfg.train_jsonl), "train_jsonl")
    cal_path = _require_file(resolve_ml_path(cfg.cal_val_jsonl), "cal_val_jsonl")
    output_dir = resolve_ml_path(cfg.output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    best_dir = output_dir / "best_adapter"

    prec = resolve_training_precision(torch)
    device = "cuda" if torch.cuda.is_available() else "cpu"
    print(
        f"[{cfg.exp_name}] cross-encoder device={device} precision={precision_label(prec)}",
        flush=True,
    )

    tokenizer = AutoTokenizer.from_pretrained(cfg.base_model)
    if tokenizer.pad_token_id is None:
        tokenizer.pad_token = tokenizer.eos_token or tokenizer.sep_token
    backbone = AutoModel.from_pretrained(cfg.base_model)
    if cfg.lora_r > 0:
        from peft import LoraConfig, get_peft_model
        from peft import TaskType as PeftTaskType

        lora = LoraConfig(
            task_type=PeftTaskType.FEATURE_EXTRACTION,
            r=cfg.lora_r,
            lora_alpha=cfg.lora_alpha,
            lora_dropout=cfg.lora_dropout,
            target_modules=list(cfg.lora_targets),
            bias="none",
        )
        backbone = get_peft_model(backbone, lora)
    model = _build_multitask_module(torch, backbone).to(device)
    if cfg.gradient_checkpointing and hasattr(model.backbone, "gradient_checkpointing_enable"):
        model.backbone.gradient_checkpointing_enable(
            gradient_checkpointing_kwargs={"use_reentrant": False}
        )

    train_ds = CrossEncoderDataset(
        load_jsonl(train_path),
        tokenizer,
        max_length=cfg.max_length,
        label_smoothing=cfg.label_smoothing,
    )
    cal_ds = CrossEncoderDataset(
        load_jsonl(cal_path),
        tokenizer,
        max_length=cfg.max_length,
        label_smoothing=0.0,
    )
    pad_id = int(tokenizer.pad_token_id or 1)
    loader = DataLoader(
        train_ds,
        batch_size=cfg.batch_size,
        shuffle=True,
        collate_fn=lambda rows: collate_cross_encoder(rows, pad_token_id=pad_id),
        num_workers=0,
    )

    params = [p for p in model.parameters() if p.requires_grad]
    optimizer = torch.optim.AdamW(params, lr=cfg.lr, weight_decay=cfg.weight_decay)
    steps_per_epoch = max(1, math.ceil(len(loader) / max(1, cfg.grad_accum)))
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

    for epoch in range(cfg.epochs):
        running = 0.0
        n_batches = 0
        for step, raw in enumerate(loader, start=1):
            input_ids = torch.from_numpy(raw["input_ids"]).long().to(device)
            attention_mask = torch.from_numpy(raw["attention_mask"]).long().to(device)
            target_idx = torch.from_numpy(raw["target_idx"]).long().to(device)
            target_dist = torch.from_numpy(raw["target_dist"]).float().to(device)
            option_mask = torch.from_numpy(raw["option_mask"]).float().to(device)
            with torch.amp.autocast("cuda", dtype=autocast_dtype, enabled=use_autocast):
                opt_logits = model.forward_mixed(input_ids, attention_mask, raw["tasks"]).float()
                loss = compute_single_step_loss(
                    opt_logits,
                    target_idx,
                    None
                    if cfg.label_smoothing <= 0.0 and cfg.brier_weight <= 0.0
                    else target_dist,
                    label_smoothing=cfg.label_smoothing,
                    brier_weight=cfg.brier_weight,
                    option_mask=option_mask,
                )
                loss = loss / max(1, cfg.grad_accum)
            scaler.scale(loss).backward()
            running += float(loss.detach().cpu()) * max(1, cfg.grad_accum)
            n_batches += 1
            if step % cfg.grad_accum == 0 or step == len(loader):
                scaler.unscale_(optimizer)
                torch.nn.utils.clip_grad_norm_(params, 1.0)
                scaler.step(optimizer)
                scaler.update()
                scheduler.step()
                optimizer.zero_grad(set_to_none=True)

        cal_metrics = _eval_cal_val_cross(
            model,
            cal_ds,
            device=device,
            batch_size=cfg.batch_size,
            pad_token_id=pad_id,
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
            _save_cross_encoder(model, tokenizer, best_dir, base_model=cfg.base_model)

    model, tokenizer = _load_cross_encoder(cfg, best_dir, device)
    cal_metrics = _eval_cal_val_cross(
        model,
        cal_ds,
        device=device,
        batch_size=cfg.batch_size,
        pad_token_id=pad_id,
    )
    temperatures = fit_task_temperatures(
        cal_metrics["logits_by_task"],
        cal_metrics["labels_by_task"],
    )
    calibration = save_calibration(output_dir / "calibration.json", temperatures)
    save_calibration(best_dir / "calibration.json", temperatures)
    write_runtime_config(output_dir / "runtime_config.yaml", cfg, temperatures)

    backend = MultiTaskCrossEncoderBackend(cfg, best_dir, device=device, temperature=1.0)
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
