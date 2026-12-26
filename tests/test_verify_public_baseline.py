#!/usr/bin/env python3
"""Tests for external public-corpus baseline verification and doc marker sync."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import sys
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "verify_public_baseline.py"
BASELINE = ROOT / "tests" / "oracles" / "public-corpus-baseline.json"
EXPECTATIONS = ROOT / "tests" / "oracles" / "public-corpus-expectations.json"
CI_WORKFLOW = ROOT / ".github" / "workflows" / "ci.yml"


def _load():
    spec = importlib.util.spec_from_file_location("verify_public_baseline", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def _synthetic_report(baseline: dict, expectations: dict) -> tuple[dict, dict]:
    corpus = baseline["corpus"]
    rejects = expectations["rejects"]
    files: list[dict] = []
    manifest_files: list[dict] = []

    reject_counts: dict[str, int] = {".doc": 0, ".docx": 0}
    for row in rejects:
        ext = Path(row["path"]).suffix.lower()
        reject_counts[ext] = reject_counts.get(ext, 0) + 1
        rel_path = f"{row['source']}/{row['path']}"
        files.append(
            {
                "path": rel_path,
                "ext": ext,
                "status": "failed",
                "format": None,
                "error_kind": row["kind"],
                "error": row["reason"],
                "warnings": 0,
                "content_warnings": 0,
            }
        )
        manifest_files.append(
            {
                "source": row["source"],
                "path": row["path"],
                "status": "cached",
            }
        )

    for ext, stats in sorted(corpus["by_ext"].items()):
        for idx in range(int(stats["opened"])):
            source = "apache-poi" if ext == ".doc" else "python-docx"
            path = f"synthetic/open_{idx}{ext}"
            rel_path = f"{source}/{path}"
            files.append(
                {
                    "path": rel_path,
                    "ext": ext,
                    "status": "opened",
                    "format": ext.lstrip("."),
                    "error_kind": None,
                    "error": None,
                    "warnings": 0,
                    "content_warnings": 0,
                }
            )
            manifest_files.append(
                {
                    "source": source,
                    "path": path,
                    "status": "cached",
                }
            )

    report = {
        "schema": "rwml.corpus-report.v1",
        "total": corpus["total"],
        "opened": corpus["opened"],
        "failed": corpus["failed"],
        "by_ext": corpus["by_ext"],
        "by_error_kind": {},
        "warnings_summary": {
            "files_with_warnings": 0,
            "total_warnings": 0,
            "files_with_content_warnings": 0,
            "total_content_warnings": 0,
        },
        "files": files,
    }
    manifest = {
        "schema": "rwml.public-corpus-manifest.v1",
        "files": manifest_files,
    }
    return report, manifest


class PublicBaselineTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.module = _load()

    def test_ci_workflow_verifies_corpus_report_and_all_doc_markers(self) -> None:
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("public-parity:", workflow)
        self.assertIn("scripts/fetch-public-corpus.py", workflow)
        self.assertIn("corpus-report local/public-corpus", workflow)
        self.assertIn("scripts/verify_public_baseline.py", workflow)
        self.assertIn("--readme README.md", workflow)
        self.assertIn("--readme-ko README.ko.md", workflow)
        self.assertIn("--validation-doc docs/validation.md", workflow)

    def test_public_documents_and_expectations_match_checked_in_baseline(self) -> None:
        baseline = self.module.load_baseline(BASELINE)
        expectations = self.module.load_expectations(EXPECTATIONS)

        self.assertEqual(
            self.module.verify_expectations_against_baseline(expectations, baseline),
            [],
        )
        self.assertEqual(
            self.module.verify_readme(
                (ROOT / "README.md").read_text(encoding="utf-8"), baseline
            ),
            [],
        )
        self.assertEqual(
            self.module.verify_readme_ko(
                (ROOT / "README.ko.md").read_text(encoding="utf-8"), baseline
            ),
            [],
        )
        self.assertEqual(
            self.module.verify_validation_document(
                (ROOT / "docs" / "validation.md").read_text(encoding="utf-8"),
                baseline,
            ),
            [],
        )

    def test_verifies_matching_corpus_report_and_manifest(self) -> None:
        baseline = self.module.load_baseline(BASELINE)
        expectations = self.module.load_expectations(EXPECTATIONS)
        report, manifest = _synthetic_report(baseline, expectations)

        self.assertEqual(
            self.module.verify_corpus_report(
                report, expectations, baseline["corpus"], manifest
            ),
            [],
        )

    def test_detects_unexpected_failure_and_unexpected_accept(self) -> None:
        baseline = self.module.load_baseline(BASELINE)
        expectations = self.module.load_expectations(EXPECTATIONS)
        report, manifest = _synthetic_report(baseline, expectations)

        # Flip one opened file to failed -> unexpected failure
        opened_row = next(row for row in report["files"] if row["status"] == "opened")
        opened_row["status"] = "failed"
        opened_row["error_kind"] = "invalid_docx"
        opened_row["error"] = "simulated regression"
        report["opened"] -= 1
        report["failed"] += 1

        errors = self.module.verify_corpus_report(
            report, expectations, baseline["corpus"], manifest
        )
        self.assertTrue(
            any("unexpected_failures: expected 0, found 1" in e for e in errors),
            errors,
        )

        # Flip one expected reject to opened -> unexpected accept
        report2, manifest2 = _synthetic_report(baseline, expectations)
        if any(row["status"] == "failed" for row in report2["files"]):
            failed_row = next(
                row for row in report2["files"] if row["status"] == "failed"
            )
            failed_row["status"] = "opened"
            failed_row["error_kind"] = None
            failed_row["error"] = None
            report2["opened"] += 1
            report2["failed"] -= 1

            errors2 = self.module.verify_corpus_report(
                report2, expectations, baseline["corpus"], manifest2
            )
            self.assertTrue(
                any("unexpected_accepts: expected 0, found 1" in e for e in errors2),
                errors2,
            )

    def test_detects_stale_readme_and_validation_doc_blocks(self) -> None:
        baseline = self.module.load_baseline(BASELINE)
        total = baseline["corpus"]["total"]

        stale_en = self.module.readme_en_block(baseline).replace(
            f"{total} pinned", f"{total - 1} pinned"
        )
        self.assertEqual(
            self.module.verify_readme(stale_en, baseline),
            ["English README public-corpus block differs from baseline"],
        )

        stale_ko = self.module.readme_ko_block(baseline).replace(
            f"{total}개", f"{total - 1}개", 1
        )
        self.assertEqual(
            self.module.verify_readme_ko(stale_ko, baseline),
            ["Korean README public-corpus block differs from baseline"],
        )

        stale_val = self.module.validation_block(baseline).replace(
            f"downloads {total}", f"downloads {total - 1}"
        )
        self.assertEqual(
            self.module.verify_validation_document(stale_val, baseline),
            ["validation document public-corpus block differs from baseline"],
        )

    def test_rejects_missing_and_duplicate_markers(self) -> None:
        baseline = self.module.load_baseline(BASELINE)

        self.assertEqual(
            self.module.verify_validation_document("no markers", baseline),
            [
                "validation document public-corpus markers must appear exactly "
                "once (start=0, end=0)"
            ],
        )

        block = self.module.readme_en_block(baseline)
        self.assertEqual(
            self.module.verify_readme(f"{block}\n{block}", baseline),
            [
                "English README public-corpus markers must appear exactly once "
                "(start=2, end=2)"
            ],
        )

    def test_baseline_json_is_valid_and_zero_unexpected_failures(self) -> None:
        data = json.loads(BASELINE.read_text(encoding="utf-8"))
        self.assertEqual(data["schema"], self.module.BASELINE_SCHEMA)
        self.assertEqual(data["corpus"]["unexpected_failures"], 0)
        self.assertEqual(data["corpus"]["unexpected_accepts"], 0)
        self.assertGreaterEqual(data["corpus"]["total"], 200)


if __name__ == "__main__":
    unittest.main()
