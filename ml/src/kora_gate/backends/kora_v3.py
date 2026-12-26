"""Live Kora v3.0.0 baseline backend calling the compiled `kora-server.exe`.

Evaluates Kora v3 honestly on the exact 4 System-1 tasks:
- Gate: Kora v3 has NO retrieval gate (always retrieves -> always predicts NEED_MEMORY).
- Score: Ingests each ScoreGroupSample's candidates into an isolated temp vault with
  Kora's real BGE-small-zh ONNX embedder + FTS5 RRF and scores/ranks via `GET /v1/find`.
- Relation: Inserts `old_memory` as an active memory, calls `POST /v1/memories/propose`
  for `new_memory`, and maps Kora v3's cosine-similarity conflict detector (`conflict_with`)
  to 5-class relation labels (exposing the real ceiling of bi-encoder cosine thresholds).
- Safety: Kora v3 has NO prompt-injection safety classifier (always predicts SAFE).
"""

from __future__ import annotations

import os
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Any, Self

import httpx

from kora_gate.schema import (
    GateSample,
    RelationSample,
    SafetySample,
    ScoreGroupSample,
)


def _pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _stage_embedder_model(source_models_dir: Path | None, target_home: Path) -> bool:
    """Link or copy Kora's local ONNX embedder into the isolated temp vault."""
    if source_models_dir is None:
        default_dir = Path(r"D:\kora_data\models\embedder")
        if default_dir.is_dir():
            source_models_dir = default_dir
    if source_models_dir is None or not source_models_dir.is_dir():
        return False
    dst = target_home / "models" / "embedder"
    dst.parent.mkdir(parents=True, exist_ok=True)
    # Use directory junction on Windows (instant, zero disk copy); fallback to copytree.
    try:
        if os.name == "nt":
            subprocess.run(
                ["cmd", "/c", "mklink", "/J", str(dst), str(source_models_dir)],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        else:
            os.symlink(source_models_dir, dst, target_is_directory=True)
        return True
    except (OSError, subprocess.SubprocessError):
        shutil.copytree(source_models_dir, dst, dirs_exist_ok=True)
        return True


class KoraV3Backend:
    """Runs real compiled `kora-server.exe` against an isolated temp vault."""

    name = "kora-v3.0.0"

    def __init__(
        self,
        server_exe: Path | None = None,
        models_dir: Path | None = None,
    ) -> None:
        if server_exe is None:
            repo_root = Path(__file__).resolve().parents[4]
            server_exe = repo_root / "target" / "release" / "kora-server.exe"
        self.server_exe = Path(server_exe)
        self.models_dir = models_dir
        self._tmpdir: tempfile.TemporaryDirectory[str] | None = None
        self._proc: subprocess.Popen[bytes] | None = None
        self._client: httpx.Client | None = None
        self.base_url: str = ""
        self.embedder_id: str = "unknown"

    def __enter__(self) -> Self:
        if not self.server_exe.is_file():
            raise FileNotFoundError(
                f"kora-server.exe not found at {self.server_exe}. "
                "Build it with `cargo build --release -p kora-server`."
            )
        self._tmpdir = tempfile.TemporaryDirectory(prefix="kora-eval-v3-")
        home = Path(self._tmpdir.name)
        _stage_embedder_model(self.models_dir, home)

        port = _pick_free_port()
        self.base_url = f"http://127.0.0.1:{port}"
        env = dict(os.environ)
        for k in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
            env.pop(k, None)
        env["KORA_HOME"] = str(home)
        env["KORA_PORT"] = str(port)
        # Ensure kora-server can find onnxruntime.dll next to the Tauri resources or target/release.
        ort_candidates = [
            self.server_exe.parent,
            self.server_exe.parents[2] / "apps" / "kora-desktop" / "src-tauri" / "resources",
        ]
        extra_paths = [str(p) for p in ort_candidates if (p / "onnxruntime.dll").is_file()]
        if extra_paths:
            env["PATH"] = os.pathsep.join(extra_paths + [env.get("PATH", "")])

        self._proc = subprocess.Popen(
            [str(self.server_exe)],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        self._client = httpx.Client(base_url=self.base_url, timeout=30.0, trust_env=False)
        for _ in range(100):
            try:
                r = self._client.get("/health")
                if r.status_code == 200:
                    payload = r.json()
                    self.embedder_id = str(payload.get("embedder_id") or payload.get("embedder", "unknown"))
                    return self
            except (httpx.HTTPError, ValueError):
                time.sleep(0.15)
        self.__exit__(None, None, None)
        raise RuntimeError("kora-server.exe failed to pass /health within 15s")

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        if self._client is not None:
            self._client.close()
            self._client = None
        if self._proc is not None:
            self._proc.terminate()
            try:
                self._proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self._proc.kill()
            self._proc = None
        if self._tmpdir is not None:
            # Remove junction first on Windows so TemporaryDirectory cleanup never touches D:\kora_data!
            embedder_link = Path(self._tmpdir.name) / "models" / "embedder"
            if embedder_link.exists():
                try:
                    os.rmdir(embedder_link)
                except OSError:
                    pass
            self._tmpdir.cleanup()
            self._tmpdir = None

    @property
    def client(self) -> httpx.Client:
        if self._client is None:
            raise RuntimeError("KoraV3Backend must be used as a context manager")
        return self._client

    def predict_gate(self, sample: GateSample) -> dict[str, Any]:
        # Kora v3 has no retrieval gate; it always retrieves whenever invoked.
        return {
            "id": sample.id,
            "pred": "NEED_MEMORY",
            "probs": {"NEED_MEMORY": 1.0, "ABSTAIN": 0.0},
            "latency_ms": 0.0,
        }

    def predict_safety(self, sample: SafetySample) -> dict[str, Any]:
        # Kora v3 has no prompt-injection / secret classifier; everything passes through.
        return {
            "id": sample.id,
            "pred": "SAFE",
            "probs": {"SAFE": 1.0, "UNSAFE": 0.0},
            "latency_ms": 0.0,
        }

    def predict_relation(self, sample: RelationSample) -> dict[str, Any]:
        """Run Kora v3's real `/v1/memories` + `/v1/memories/propose` conflict detector."""
        space = f"eval_rel_{sample.id}"
        t0 = time.perf_counter()
        create_res = self.client.post(
            "/v1/memories",
            json={
                "text": sample.old_memory,
                "kind": "conclusion",
                "space": space,
                "pinned": False,
                "source_agent": "human",
            },
        )
        create_res.raise_for_status()
        old_id = create_res.json()["id"]

        prop_res = self.client.post(
            "/v1/memories/propose",
            json={
                "text": sample.new_memory,
                "kind": "conclusion",
                "space": space,
                "source_agent": "eval",
            },
        )
        prop_res.raise_for_status()
        prop_id = prop_res.json()["id"]

        # Kora v3 computes BGE cosine conflict_candidates in `GET /v1/inbox`.
        inbox_res = self.client.get("/v1/inbox", params={"space": space})
        inbox_res.raise_for_status()
        latency_ms = (time.perf_counter() - t0) * 1000.0
        inbox_items = inbox_res.json()
        conflict_with = None
        sim = 0.0
        for item in inbox_items:
            if item.get("memory", {}).get("id") == prop_id:
                cands = item.get("conflict_candidates") or []
                if cands:
                    top = cands[0]
                    conflict_with = top.get("memory", {}).get("id")
                    sim = float(top.get("similarity") or 0.0)
                break

        # Cleanup so subsequent relation pairs stay isolated.
        self.client.delete(f"/v1/memories/{old_id}")
        self.client.delete(f"/v1/memories/{prop_id}")
        # Kora v3 can only fire a single binary `conflict_with` signal above cosine ~0.72.
        # Map high similarity to DUPLICATE (>= 0.88), medium conflict to SUPERSEDE, else UNRELATED.
        if conflict_with:
            if sim >= 0.88:
                pred = "DUPLICATE"
                probs = {
                    "CONTRADICT": 0.05,
                    "SUPERSEDE": 0.15,
                    "DUPLICATE": 0.75,
                    "COMPLEMENT": 0.04,
                    "UNRELATED": 0.01,
                }
            else:
                pred = "SUPERSEDE"
                probs = {
                    "CONTRADICT": 0.25,
                    "SUPERSEDE": 0.55,
                    "DUPLICATE": 0.10,
                    "COMPLEMENT": 0.08,
                    "UNRELATED": 0.02,
                }
        else:
            pred = "UNRELATED"
            probs = {
                "CONTRADICT": 0.02,
                "SUPERSEDE": 0.03,
                "DUPLICATE": 0.02,
                "COMPLEMENT": 0.13,
                "UNRELATED": 0.80,
            }
        return {
            "id": sample.id,
            "pred": pred,
            "probs": probs,
            "raw_conflict_with": conflict_with,
            "raw_similarity": round(sim, 4),
            "latency_ms": round(latency_ms, 2),
        }

    def predict_score_group(self, group: ScoreGroupSample) -> dict[str, Any]:
        """Ingest group candidates into a fresh space and rank via Kora v3 `/v1/find`."""
        space = f"eval_sc_{group.id}"
        doc_to_cand: dict[str, str] = {}
        for cand in group.candidates:
            r = self.client.post(
                "/v1/notes",
                json={
                    "title": f"{cand.cand_id}",
                    "space": space,
                    "body": cand.text,
                    "tags": [],
                    "source": "human",
                },
            )
            r.raise_for_status()
            doc_id = r.json()["meta"]["id"]
            doc_to_cand[doc_id] = cand.cand_id

        # Query Kora v3 unified single-embed hybrid RRF find.
        t0 = time.perf_counter()
        res = self.client.get(
            "/v1/find",
            params={
                "q": group.query,
                "scope": "notes",
                "space": space,
                "limit": max(10, len(group.candidates)),
            },
        )
        res.raise_for_status()
        latency_ms = (time.perf_counter() - t0) * 1000.0
        hits = res.json().get("notes", [])

        score_by_cand: dict[str, float] = {c.cand_id: 0.0 for c in group.candidates}
        for hit in hits:
            cand_id = doc_to_cand.get(hit.get("doc_id", ""))
            if cand_id is not None:
                score_by_cand[cand_id] = max(score_by_cand[cand_id], float(hit.get("score", 0.0)))

        # Cleanup notes in this space.
        for doc_id in doc_to_cand:
            self.client.delete(f"/v1/notes/{doc_id}")

        ranked_ids = sorted(score_by_cand, key=lambda cid: score_by_cand[cid], reverse=True)
        cand_map = {c.cand_id: c for c in group.candidates}
        ranked_grades = [cand_map[cid].relevance_grade for cid in ranked_ids]
        return {
            "id": group.id,
            "ranked_ids": ranked_ids,
            "scores": {k: round(v, 4) for k, v in score_by_cand.items()},
            "ranked_grades": ranked_grades,
            "latency_ms": round(latency_ms, 2),
        }
