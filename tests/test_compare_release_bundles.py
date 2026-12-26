import hashlib
import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest


SCRIPT = (
    pathlib.Path(__file__).resolve().parents[1]
    / "scripts"
    / "compare_release_bundles.py"
)
SPEC = importlib.util.spec_from_file_location("compare_release_bundles", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
compare = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = compare
SPEC.loader.exec_module(compare)


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _perf_payload(seconds: float, rss_bytes: int) -> bytes:
    payload = {
        "schema": "rwml.performance-evidence.v1",
        "command": "diagnose",
        "budgets": {"max_seconds": 2.0, "max_rss_mib": 128.0},
        "passed": True,
        "cases": [
            {
                "label": "comments",
                "path": "corpus/public/synthetic/comments.docx",
                "input_bytes": 1024,
                "output_bytes": 512,
                "output_size_consistent": True,
                "repeats": 1,
                "median_seconds": seconds,
                "max_seconds": seconds,
                "max_peak_rss_bytes": rss_bytes,
                "rss_sampling_complete": True,
                "samples": [
                    {
                        "seconds": seconds,
                        "peak_rss_bytes": rss_bytes,
                        "rss_source": "sampled",
                        "stdout_bytes": 512,
                        "output_bytes": 512,
                        "timed_out": False,
                    }
                ],
            }
        ],
    }
    return (json.dumps(payload, indent=2, sort_keys=True) + "\n").encode("utf-8")


def _write_bundle(
    root: pathlib.Path,
    *,
    crate_bytes: bytes = b"crate-bytes",
    sbom_bytes: bytes = b'{"bomFormat":"CycloneDX","specVersion":"1.5"}\n',
    perf_seconds: float = 0.2,
    perf_rss: int = 32 * 1024 * 1024,
    git_rev: str = "a" * 40,
) -> None:
    root.mkdir(parents=True, exist_ok=True)
    files = {
        "rwml-0.1.8.crate": crate_bytes,
        "rwml-sbom.cdx.json": sbom_bytes,
        "release-performance-diagnose.json": _perf_payload(perf_seconds, perf_rss),
        "public-hygiene.json": (
            json.dumps(
                {
                    "schema": "rwml.public-hygiene-audit.v1",
                    "passed": True,
                    "findings": [],
                },
                indent=2,
                sort_keys=True,
            )
            + "\n"
        ).encode("utf-8"),
    }
    for name, data in files.items():
        (root / name).write_bytes(data)
    manifest = {
        "schema": "rwml.release-manifest.v1",
        "version": "0.1.8",
        "git_rev": git_rev,
        "artifacts": [
            {
                "name": name,
                "path": f"target/{name}",
                "bytes": len(data),
                "sha256": _sha256(data),
            }
            for name, data in sorted(files.items())
            if name != "public-hygiene.json"
        ],
        "hygiene": {
            "path": "target/public-hygiene.json",
            "gate": {"passed": True, "findings": 0},
        },
    }
    (root / "rwml-release-manifest.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )


class CompareReleaseBundlesTests(unittest.TestCase):
    def test_identical_bundles_pass(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            first = pathlib.Path(tmp) / "first"
            second = pathlib.Path(tmp) / "second"
            _write_bundle(first)
            _write_bundle(second)
            result = compare.compare_bundles(first, second)

        self.assertTrue(result["passed"], result)
        self.assertEqual(result["errors"], [])
        self.assertEqual(result["expected_differences"], [])

    def test_bounded_performance_drift_passes_and_explains_manifest_diff(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            first = pathlib.Path(tmp) / "first"
            second = pathlib.Path(tmp) / "second"
            _write_bundle(first, perf_seconds=1.0, perf_rss=100 * 1024 * 1024)
            _write_bundle(second, perf_seconds=1.1, perf_rss=105 * 1024 * 1024)
            result = compare.compare_bundles(first, second)

        self.assertTrue(result["passed"], result)
        diff_names = {entry["name"] for entry in result["expected_differences"]}
        self.assertEqual(
            diff_names,
            {"release-performance-diagnose.json", "rwml-release-manifest.json"},
        )

    def test_excessive_rss_regression_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            first = pathlib.Path(tmp) / "first"
            second = pathlib.Path(tmp) / "second"
            _write_bundle(first, perf_seconds=1.0, perf_rss=100 * 1024 * 1024)
            _write_bundle(second, perf_seconds=1.0, perf_rss=150 * 1024 * 1024)
            result = compare.compare_bundles(first, second)

        self.assertFalse(result["passed"])
        self.assertTrue(any("peak RSS" in err for err in result["errors"]))

    def test_deterministic_crate_difference_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            first = pathlib.Path(tmp) / "first"
            second = pathlib.Path(tmp) / "second"
            _write_bundle(first, crate_bytes=b"crate-v1")
            _write_bundle(second, crate_bytes=b"crate-v2")
            result = compare.compare_bundles(first, second)

        self.assertFalse(result["passed"])
        self.assertTrue(
            any("rwml-0.1.8.crate" in err for err in result["errors"]),
            result["errors"],
        )

    def test_mismatched_git_rev_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            first = pathlib.Path(tmp) / "first"
            second = pathlib.Path(tmp) / "second"
            _write_bundle(first, git_rev="a" * 40)
            _write_bundle(second, git_rev="b" * 40)
            result = compare.compare_bundles(first, second)

        self.assertFalse(result["passed"])
        self.assertTrue(any("git_rev" in err for err in result["errors"]))


if __name__ == "__main__":
    unittest.main()
