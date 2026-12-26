import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock


SCRIPT = (
    pathlib.Path(__file__).resolve().parents[1] / "scripts" / "measure-performance.py"
)
SPEC = importlib.util.spec_from_file_location("measure_performance", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
measure_perf = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = measure_perf
SPEC.loader.exec_module(measure_perf)


class MeasurePerformanceTests(unittest.TestCase):
    def test_conservative_peak_rss_combines_sources(self) -> None:
        self.assertEqual(
            measure_perf.conservative_peak_rss_kib(100, 120),
            (120, "sampled+child-rusage"),
        )
        self.assertEqual(
            measure_perf.conservative_peak_rss_kib(200, None),
            (200, "sampled"),
        )
        self.assertEqual(
            measure_perf.conservative_peak_rss_kib(None, 150),
            (150, "child-rusage-fallback"),
        )
        self.assertEqual(
            measure_perf.conservative_peak_rss_kib(None, None),
            (None, None),
        )

    def test_measure_collects_wall_time_and_peak_rss(self) -> None:
        sample = measure_perf.measure(
            [sys.executable, "-c", "print('hello-perf')"], timeout=10.0
        )
        self.assertFalse(sample["timed_out"])
        self.assertGreater(sample["seconds"], 0.0)
        self.assertGreater(sample["stdout_bytes"], 0)
        self.assertIsNotNone(sample["peak_rss_bytes"])
        self.assertGreater(sample["peak_rss_bytes"], 0)

    def test_measure_times_out_and_terminates_process(self) -> None:
        sample = measure_perf.measure(
            [sys.executable, "-c", "import time; time.sleep(30)"], timeout=0.25
        )
        self.assertTrue(sample["timed_out"])

    def test_main_enforces_time_and_rss_budgets(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            fixture = root / "sample.docx"
            fixture.write_bytes(b"fake-docx-bytes")
            out_ok = root / "ok.json"
            out_fail = root / "fail.json"

            fake_sample = {
                "seconds": 0.15,
                "peak_rss_bytes": 32 * 1024 * 1024,
                "rss_source": "sampled",
                "stdout_bytes": 128,
                "output_bytes": 128,
                "timed_out": False,
            }
            with mock.patch.object(
                measure_perf, "operation_samples", return_value=[fake_sample, fake_sample]
            ):
                code_ok = measure_perf.main(
                    [
                        "--operation",
                        "diagnose",
                        "--case",
                        f"sample={fixture}",
                        "--repeat",
                        "2",
                        "--max-seconds",
                        "1.0",
                        "--max-rss-mib",
                        "64",
                        "--output",
                        str(out_ok),
                    ]
                )
                code_fail = measure_perf.main(
                    [
                        "--operation",
                        "diagnose",
                        "--case",
                        f"sample={fixture}",
                        "--repeat",
                        "2",
                        "--max-seconds",
                        "1.0",
                        "--max-rss-mib",
                        "16",
                        "--output",
                        str(out_fail),
                    ]
                )

            self.assertEqual(code_ok, 0)
            ok_payload = json.loads(out_ok.read_text(encoding="utf-8"))
            self.assertEqual(ok_payload["schema"], "rwml.performance-evidence.v1")
            self.assertTrue(ok_payload["passed"])

            self.assertEqual(code_fail, 1)
            fail_payload = json.loads(out_fail.read_text(encoding="utf-8"))
            self.assertFalse(fail_payload["passed"])


if __name__ == "__main__":
    unittest.main()
