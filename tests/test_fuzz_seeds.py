#!/usr/bin/env python3
"""Tests for deterministic fuzz seed materialization and replay."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "fuzz_seeds.py"
MANIFEST = ROOT / "fuzz" / "seeds" / "manifest.json"


def _load():
    spec = importlib.util.spec_from_file_location("fuzz_seeds", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class FuzzSeedTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.seeds = _load()

    def test_manifest_covers_all_six_targets_and_formats(self) -> None:
        _, records = self.seeds.load_manifest(MANIFEST, ROOT)
        by_target = {
            record["target"]: {seed["name"] for seed in record["seeds"]}
            for record in records
        }

        self.assertEqual(
            set(by_target), {"parse", "author", "edit", "field", "render", "rtf"}
        )
        self.assertTrue(
            {
                "floating_text_bearing.doc",
                "nested_tables.doc",
                "kitchen_sink.docx",
                "korean-cp949.rtf",
                "rich-features.rtf",
                "truncated-zip.bin",
            }
            <= by_target["parse"]
        )
        self.assertIn("bounded-authoring.bin", by_target["author"])
        self.assertTrue({"comments.docx", "revisions.docx"} <= by_target["edit"])
        self.assertTrue(
            {"field-expression.bin", "fields.docx"} <= by_target["field"]
        )
        self.assertTrue(
            {
                "kitchen_sink.docx",
                "rtl-table.docx",
                "two-columns.docx",
                "korean-cp949.rtf",
                "rich-features.rtf",
            }
            <= by_target["render"]
        )
        self.assertTrue(
            {"korean-cp949.rtf", "rich-features.rtf", "hostile-edges.rtf"}
            <= by_target["rtf"]
        )

    def test_materialization_report_and_files_are_deterministic(self) -> None:
        with tempfile.TemporaryDirectory() as first_tmp, tempfile.TemporaryDirectory() as second_tmp:
            first = Path(first_tmp)
            second = Path(second_tmp)
            first_report = first / "manifest.json"
            second_report = second / "manifest.json"

            self.seeds.materialize(MANIFEST, ROOT, first / "corpus", first_report)
            self.seeds.materialize(MANIFEST, ROOT, second / "corpus", second_report)

            self.assertEqual(first_report.read_bytes(), second_report.read_bytes())
            first_files = {
                path.relative_to(first / "corpus"): path.read_bytes()
                for path in (first / "corpus").glob("*/*")
            }
            second_files = {
                path.relative_to(second / "corpus"): path.read_bytes()
                for path in (second / "corpus").glob("*/*")
            }
            self.assertEqual(first_files, second_files)

    def test_manifest_rejects_empty_target_and_tampered_bytes(self) -> None:
        payload = json.loads(MANIFEST.read_text(encoding="utf-8"))
        next(target for target in payload["targets"] if target["target"] == "author")[
            "seeds"
        ] = []
        with tempfile.TemporaryDirectory() as tmp:
            manifest = Path(tmp) / "manifest.json"
            manifest.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "at least one seed"):
                self.seeds.load_manifest(manifest, ROOT)

        payload = json.loads(MANIFEST.read_text(encoding="utf-8"))
        next(seed for seed in payload["seeds"] if seed["id"] == "bounded-authoring")[
            "hex"
        ] = "ff"
        with tempfile.TemporaryDirectory() as tmp:
            manifest = Path(tmp) / "manifest.json"
            manifest.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "digest differs"):
                self.seeds.load_manifest(manifest, ROOT)

    def test_replay_runs_every_materialized_seed_once(self) -> None:
        calls: list[list[str]] = []

        def runner(command, **_kwargs):
            calls.append(command)
            return subprocess.CompletedProcess(command, 0, stdout="seed replay passed\n")

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            corpus = root / "corpus"
            self.seeds.materialize(MANIFEST, ROOT, corpus, root / "manifest.json")
            with contextlib.redirect_stdout(io.StringIO()):
                payload = self.seeds.replay(
                    MANIFEST,
                    ROOT,
                    corpus,
                    root / "replay.json",
                    "nightly-2026-12-15",
                    "0.13.2",
                    runner,
                )
            persisted = json.loads((root / "replay.json").read_text(encoding="utf-8"))

        self.assertTrue(payload["passed"])
        self.assertEqual(payload, persisted)
        expected_count = sum(len(record["seeds"]) for record in payload["targets"])
        self.assertEqual(len(calls), expected_count)
        self.assertTrue(all("-runs=1" in command for command in calls))
        self.assertTrue(all(command[1] == "+nightly-2026-12-15" for command in calls))

    def test_replay_failure_is_recorded(self) -> None:
        def runner(command, **_kwargs):
            return subprocess.CompletedProcess(command, 1, stdout="failed\n")

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            corpus = root / "corpus"
            self.seeds.materialize(MANIFEST, ROOT, corpus, root / "manifest.json")
            with contextlib.redirect_stdout(io.StringIO()):
                payload = self.seeds.replay(
                    MANIFEST,
                    ROOT,
                    corpus,
                    root / "replay.json",
                    "nightly-2026-12-15",
                    "0.13.2",
                    runner,
                )
        self.assertFalse(payload["passed"])


if __name__ == "__main__":
    unittest.main()
