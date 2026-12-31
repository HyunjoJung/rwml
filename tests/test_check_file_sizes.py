#!/usr/bin/env python3
"""Unit tests for scripts/check_file_sizes.py."""

from __future__ import annotations

import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "check_file_sizes.py"


def _load():
    spec = importlib.util.spec_from_file_location("check_file_sizes", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class CheckFileSizesTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.guard = _load()

    def test_repository_production_files_pass_cap(self) -> None:
        offenders, largest = self.guard.find_offenders(ROOT / "src", root=ROOT)
        self.assertEqual(offenders, [])
        self.assertIsNotNone(largest)
        assert largest is not None
        self.assertLessEqual(largest[1], self.guard.MAX_LINES)

    def test_is_test_file_matches_only_test_modules(self) -> None:
        self.assertTrue(self.guard.is_test_file(Path("src/tests.rs")))
        self.assertTrue(self.guard.is_test_file(Path("src/docx/body/tests.rs")))
        self.assertTrue(self.guard.is_test_file(Path("src/docx/repeat_tests.rs")))
        self.assertFalse(self.guard.is_test_file(Path("src/lib.rs")))
        self.assertFalse(self.guard.is_test_file(Path("src/docx/body.rs")))
        self.assertFalse(self.guard.is_test_file(Path("src/test_helpers.rs")))

    def test_flags_production_file_over_cap_and_exempts_tests(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "src"
            (src / "sub").mkdir(parents=True)
            (src / "small.rs").write_text("fn a() {}\n" * 5, encoding="utf-8")
            (src / "big.rs").write_text("fn b() {}\n" * 11, encoding="utf-8")
            (src / "tests.rs").write_text("fn t() {}\n" * 50, encoding="utf-8")
            (src / "sub" / "extra_tests.rs").write_text(
                "fn t2() {}\n" * 50, encoding="utf-8"
            )

            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc = self.guard.main(["--root", str(root), "--max-lines", "10"])

            self.assertEqual(rc, 1)
            output = stdout.getvalue()
            self.assertIn("src/big.rs: 11 lines (cap 10)", output)
            self.assertNotIn("tests.rs", output)
            self.assertNotIn("extra_tests.rs", output)
            self.assertNotIn("small.rs", output)

    def test_exact_cap_is_allowed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "src"
            src.mkdir()
            (src / "at_cap.rs").write_text("fn ok() {}\n" * 10, encoding="utf-8")

            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc = self.guard.main(["--root", str(root), "--max-lines", "10"])

            self.assertEqual(rc, 0)
            self.assertIn("file sizes ok", stdout.getvalue())
            self.assertIn("src/at_cap.rs at 10 lines", stdout.getvalue())


if __name__ == "__main__":
    unittest.main()
