"""Programmatic zero-leakage filter inherited from whisper-cs-asr Rule 8.6.

Any candidate training text whose char 2-gram Jaccard >= 0.45 OR SequenceMatcher
edit similarity >= 0.55 against any frozen benchmark item is rejected.
"""

from __future__ import annotations

import re
from collections.abc import Iterable
from difflib import SequenceMatcher

_WS_RE = re.compile(r"\s+")


def normalize_for_leak_check(text: str) -> str:
    """Lowercase and collapse whitespace for deterministic bilingual comparison."""
    return _WS_RE.sub(" ", text.strip().lower())


def char_bigrams(text: str) -> set[str]:
    norm = normalize_for_leak_check(text).replace(" ", "")
    if len(norm) < 2:
        return {norm} if norm else set()
    return {norm[i : i + 2] for i in range(len(norm) - 1)}


def bigram_jaccard(a: str, b: str) -> float:
    sa = char_bigrams(a)
    sb = char_bigrams(b)
    if not sa or not sb:
        return 0.0
    inter = len(sa & sb)
    union = len(sa | sb)
    return inter / union if union > 0 else 0.0


def edit_similarity(a: str, b: str) -> float:
    na = normalize_for_leak_check(a)
    nb = normalize_for_leak_check(b)
    if not na or not nb:
        return 0.0
    return SequenceMatcher(None, na, nb).ratio()


class FrozenLeakFilter:
    """Checks candidate training examples against a frozen corpus of test strings."""

    def __init__(
        self,
        frozen_texts: Iterable[str],
        *,
        max_jaccard: float = 0.45,
        max_edit_sim: float = 0.55,
    ) -> None:
        self.max_jaccard = max_jaccard
        self.max_edit_sim = max_edit_sim
        self._items: list[tuple[str, set[str]]] = []
        for raw in frozen_texts:
            norm = normalize_for_leak_check(raw)
            if norm:
                self._items.append((norm, char_bigrams(norm)))

    def check(self, candidate: str) -> tuple[bool, float, float]:
        """Return (is_leaked, worst_jaccard, worst_edit_sim)."""
        norm = normalize_for_leak_check(candidate)
        if not norm:
            return False, 0.0, 0.0
        cand_bg = char_bigrams(norm)
        worst_j = 0.0
        worst_e = 0.0
        for ref_norm, ref_bg in self._items:
            union = len(cand_bg | ref_bg)
            j = (len(cand_bg & ref_bg) / union) if union > 0 else 0.0
            worst_j = max(worst_j, j)
            if j >= self.max_jaccard:
                return True, worst_j, worst_e
            # Only pay SequenceMatcher cost when length ratio makes >= max_edit_sim possible.
            len_ratio = min(len(norm), len(ref_norm)) / max(len(norm), len(ref_norm))
            if len_ratio >= self.max_edit_sim * 0.75:
                sm = SequenceMatcher(None, norm, ref_norm)
                if sm.quick_ratio() >= self.max_edit_sim:
                    e = sm.ratio()
                    worst_e = max(worst_e, e)
                    if e >= self.max_edit_sim:
                        return True, worst_j, worst_e
        return False, worst_j, worst_e
