"""Hardware-native mixed-precision selection (avoids Turing T4 emulated BF16 trap)."""

from __future__ import annotations

from collections.abc import Mapping
from typing import Any


def cuda_supports_native_bf16(torch_mod: Any) -> bool:
    """True only when active CUDA device has hardware BF16 Tensor Cores (SM >= 8.0)."""
    if not torch_mod.cuda.is_available():
        return False
    getter = getattr(torch_mod.cuda, "get_device_capability", None)
    if callable(getter):
        try:
            cap = getter()
            if isinstance(cap, tuple) and len(cap) >= 2 and int(cap[0]) < 8:
                return False
        except (RuntimeError, AssertionError, TypeError, ValueError):
            pass
    checker = torch_mod.cuda.is_bf16_supported
    try:
        return bool(checker(including_emulation=False))
    except TypeError:
        return bool(checker())


def resolve_training_precision(torch_mod: Any, *, prefer_bf16: bool = True) -> dict[str, bool]:
    """Return bf16/fp16 flags: native BF16 on Ampere/Ada/Hopper, FP16 on Turing T4."""
    if not torch_mod.cuda.is_available() or not prefer_bf16:
        return {"bf16": False, "fp16": False}
    if cuda_supports_native_bf16(torch_mod):
        return {"bf16": True, "fp16": False}
    return {"bf16": False, "fp16": True}


def precision_label(precision: Mapping[str, bool]) -> str:
    if precision.get("bf16"):
        return "bf16"
    if precision.get("fp16"):
        return "fp16"
    return "fp32"
