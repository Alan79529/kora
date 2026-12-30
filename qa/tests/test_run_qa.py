"""Unit and contract tests for qa/run_qa.py filtering, --require-checks, and binary overrides."""

from __future__ import annotations

import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

QA_ROOT = Path(__file__).resolve().parents[1]
if str(QA_ROOT) not in sys.path:
    sys.path.insert(0, str(QA_ROOT))

import run_qa  # noqa: E402
from suites import common, l1_core_perf, l2_slm_and_voice, l3_agent_compat  # noqa: E402
from suites.common import CheckResult  # noqa: E402


class RunQaContractTests(unittest.TestCase):
    def test_parse_check_ids_dedupes_and_rejects_empty_or_unknown(self) -> None:
        valid = {"L1.import_throughput", "L2.gate_devbench"}
        self.assertEqual(
            run_qa.parse_check_ids(
                "L2.gate_devbench, L1.import_throughput, L2.gate_devbench",
                valid,
                "--checks",
            ),
            ["L2.gate_devbench", "L1.import_throughput"],
        )
        with self.assertRaises(ValueError):
            run_qa.parse_check_ids(" , , ", valid, "--checks")
        with self.assertRaises(ValueError):
            run_qa.parse_check_ids("L9.missing", valid, "--checks")

    def test_summarize_enforces_required_checks_strictly(self) -> None:
        registry = {"checks": [{"id": "L2.voice_live_shared", "mandatory": False}]}
        checks = [
            {"id": "L1.import_throughput", "status": "PASS"},
            {"id": "L2.voice_live_shared", "status": "SKIP_ENV"},
            {"id": "L3.dup", "status": "PASS"},
            {"id": "L3.dup", "status": "FAIL"},
        ]
        summary = run_qa.summarize(
            checks,
            registry,
            required_ids=[
                "L1.import_throughput",
                "L2.voice_live_shared",
                "L3.missing",
                "L3.dup",
            ],
        )
        self.assertEqual(summary["required_failed"], 3)
        self.assertEqual(
            summary["required_failures"],
            [
                "L2.voice_live_shared: SKIP_ENV",
                "L3.missing: missing",
                "L3.dup: FAIL",
            ],
        )

    def test_main_rejects_empty_checks_and_cross_tier_require_checks(self) -> None:
        self.assertEqual(run_qa.main(["--tiers", "L3", "--checks", " , "]), 2)
        self.assertEqual(
            run_qa.main(["--tiers", "L3", "--checks", "L2.gate_devbench"]),
            2,
        )
        self.assertEqual(
            run_qa.main(["--tiers", "L3", "--require-checks", "L4.e2e_journeys"]),
            2,
        )

    def test_main_skips_unselected_tiers_without_invoking_them(self) -> None:
        called_tiers: list[str] = []

        def fake_run_tier(tier: str, context: dict, registry: dict) -> list[CheckResult]:
            del context, registry
            called_tiers.append(tier)
            return [
                CheckResult(
                    id="L1.import_throughput",
                    tier=tier,
                    status="PASS",
                    duration_ms=1.0,
                    message="ok",
                )
            ]

        run_id = "_unit_skip_tier"
        artifact_dir = QA_ROOT / "artifacts" / run_id
        try:
            with mock.patch.object(run_qa, "run_tier", side_effect=fake_run_tier):
                exit_code = run_qa.main(
                    [
                        "--tiers",
                        "L1,L4",
                        "--checks",
                        "L1.import_throughput",
                        "--require-checks",
                        "L1.import_throughput",
                        "--run-id",
                        run_id,
                    ]
                )
            self.assertEqual(exit_code, 0)
            self.assertEqual(called_tiers, ["L1"])
        finally:
            shutil.rmtree(artifact_dir, ignore_errors=True)

    def test_suites_honor_selected_checks_early(self) -> None:
        dummy = CheckResult(id="dummy", tier="X", status="PASS", duration_ms=0.0)
        with (
            mock.patch.object(l1_core_perf, "_run_import_and_health") as l1_imp,
            mock.patch.object(l1_core_perf, "_run_wal_multi_agent", return_value=dummy) as l1_wal,
            mock.patch.object(l1_core_perf, "_run_l0_redaction_and_dedup") as l1_l0,
            mock.patch.object(l1_core_perf, "_run_dream_noise_and_quality") as l1_dream,
        ):
            l1_core_perf.run({"selected_checks": {"L1.wal_multi_agent"}})
            l1_imp.assert_not_called()
            l1_wal.assert_called_once()
            l1_l0.assert_not_called()
            l1_dream.assert_not_called()

        with (
            mock.patch.object(l2_slm_and_voice, "_check_gate_devbench") as l2_dev,
            mock.patch.object(l2_slm_and_voice, "_check_gate_rust_python_parity") as l2_par,
            mock.patch.object(l2_slm_and_voice, "_check_voice_contract_mock", return_value=dummy) as l2_mock,
            mock.patch.object(l2_slm_and_voice, "_check_voice_live_shared") as l2_live,
        ):
            l2_slm_and_voice.run({"selected_checks": {"L2.voice_contract_mock"}})
            l2_dev.assert_not_called()
            l2_par.assert_not_called()
            l2_mock.assert_called_once()
            l2_live.assert_not_called()

        with (
            mock.patch.object(l3_agent_compat, "_check_mcp_strict_schema", return_value=dummy) as l3_s,
            mock.patch.object(l3_agent_compat, "_check_mcp_protocol_negotiation") as l3_p,
            mock.patch.object(l3_agent_compat, "_check_client_config_roundtrip") as l3_c,
            mock.patch.object(l3_agent_compat, "_check_live_cli_smoke") as l3_l,
        ):
            l3_agent_compat.run({"selected_checks": {"L3.mcp_strict_schema"}})
            l3_s.assert_called_once()
            l3_p.assert_not_called()
            l3_c.assert_not_called()
            l3_l.assert_not_called()

    def test_find_binary_override_never_falls_back(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fake_bin = Path(tmp) / "kora-mcp.exe"
            fake_bin.write_bytes(b"ok")
            with mock.patch.dict(os.environ, {"KORA_MCP_BIN": str(fake_bin)}, clear=False):
                self.assertEqual(common.find_binary("kora-mcp"), fake_bin)
            missing = Path(tmp) / "missing.exe"
            with mock.patch.dict(os.environ, {"KORA_MCP_BIN": str(missing)}, clear=False):
                with self.assertRaises(FileNotFoundError):
                    common.find_binary("kora-mcp")

    def test_l2_gate_parity_returns_skip_env_when_python_ort_absent(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            onnx = home / "models" / "gate" / "model.onnx"
            onnx.parent.mkdir(parents=True, exist_ok=True)
            onnx.write_bytes(b"fake")
            fake_mcp = home / "kora-mcp.exe"
            fake_mcp.write_bytes(b"fake")
            fake_responses = [
                {"id": 1, "result": {"protocolVersion": "2024-11-05"}},
                {
                    "id": 2,
                    "result": {
                        "content": [
                            {
                                "type": "text",
                                "text": '{"gate_abstained": true, "gate_decision": {"label": "ABSTAIN", "p_abstain": 0.9, "latency_ms": 12.3}}',
                            }
                        ]
                    },
                },
                {
                    "id": 3,
                    "result": {
                        "isError": True,
                        "content": [{"type": "text", "text": '{"blocked": true}'}],
                    },
                },
            ]
            with (
                mock.patch.dict(os.environ, {"KORA_HOME": str(home)}, clear=False),
                mock.patch.object(l2_slm_and_voice, "_require_binary", return_value=fake_mcp),
                mock.patch.object(l2_slm_and_voice, "_link_models_dir"),
                mock.patch.object(l2_slm_and_voice, "_unlink_models_dir"),
                mock.patch.object(
                    l2_slm_and_voice,
                    "_run_self_check",
                    return_value={"ok": True, "gate_model": "Qwen/Qwen3-0.6B"},
                ),
                mock.patch.object(
                    l2_slm_and_voice,
                    "run_mcp_session",
                    return_value=(fake_responses, []),
                ),
                mock.patch.object(
                    l2_slm_and_voice,
                    "_python_onnx_parity",
                    return_value={
                        "python_ran": False,
                        "python_skip_reason": "No module named 'onnxruntime'",
                    },
                ),
            ):
                res = l2_slm_and_voice._check_gate_rust_python_parity()
                self.assertEqual(res.status, "SKIP_ENV")
                self.assertTrue(res.metrics["gate_abstained"])
                self.assertTrue(res.metrics["rust_unsafe_blocked"])
                self.assertEqual(res.metrics["python_ran"], False)
                self.assertIn("onnxruntime", " ".join(res.details))

            with (
                mock.patch.dict(os.environ, {"KORA_HOME": str(home)}, clear=False),
                mock.patch.object(l2_slm_and_voice, "_require_binary", return_value=fake_mcp),
                mock.patch.object(l2_slm_and_voice, "_link_models_dir"),
                mock.patch.object(l2_slm_and_voice, "_unlink_models_dir"),
                mock.patch.object(
                    l2_slm_and_voice,
                    "_run_self_check",
                    return_value={"ok": True, "gate_model": "Qwen/Qwen3-0.6B"},
                ),
                mock.patch.object(
                    l2_slm_and_voice,
                    "run_mcp_session",
                    return_value=(fake_responses, []),
                ),
                mock.patch.object(
                    l2_slm_and_voice,
                    "_python_onnx_parity",
                    return_value={
                        "python_ran": True,
                        "python_gate": "ABSTAIN",
                        "python_safety": "UNSAFE",
                    },
                ),
            ):
                res_ok = l2_slm_and_voice._check_gate_rust_python_parity()
                self.assertEqual(res_ok.status, "PASS")
                self.assertEqual(res_ok.metrics["rust_python_agreement_pct"], 100.0)

            fake_repo = home / "repo"
            (fake_repo / "ml" / ".venv").mkdir(parents=True, exist_ok=True)
            with (
                mock.patch.object(l2_slm_and_voice, "REPO_ROOT", fake_repo),
                mock.patch.object(l2_slm_and_voice.shutil, "which", return_value="uv"),
                mock.patch.object(
                    l2_slm_and_voice.subprocess,
                    "run",
                    return_value=mock.Mock(
                        returncode=1,
                        stdout="",
                        stderr="Traceback:\nModuleNotFoundError: No module named 'onnxruntime'\n",
                    ),
                ),
            ):
                py_res = l2_slm_and_voice._python_onnx_parity(home / "models" / "gate")
                self.assertEqual(py_res["python_ran"], False)
                self.assertIn("ModuleNotFoundError: No module named 'onnxruntime'", py_res["python_skip_reason"])

    def test_compare_reports_flags_mandatory_pass_to_skip_env_only(self) -> None:
        previous = {
            "checks": [
                {"id": "L2.gate_rust_python_parity", "status": "PASS"},
                {"id": "L2.voice_live_shared", "status": "PASS"},
            ]
        }
        current = [
            {"id": "L2.gate_rust_python_parity", "status": "SKIP_ENV"},
            {"id": "L2.voice_live_shared", "status": "SKIP_ENV"},
        ]
        regs = run_qa.compare_reports(
            previous,
            current,
            mandatory_ids={"L2.gate_rust_python_parity"},
        )
        self.assertEqual(len(regs), 1)
        self.assertEqual(regs[0]["id"], "L2.gate_rust_python_parity")
        self.assertEqual(regs[0]["current"], "SKIP_ENV")


if __name__ == "__main__":
    unittest.main()
