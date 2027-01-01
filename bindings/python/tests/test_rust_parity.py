"""Native Rust parity tests for rwml_py across corpus/public and synthetic fixtures."""

from __future__ import annotations

import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
import zipfile

import rwml_py


REPO_ROOT = Path(__file__).resolve().parents[3]
HAVING_IMAGES_DOCX = (
    REPO_ROOT / "corpus" / "public" / "vendored" / "python-docx" / "having-images.docx"
)


def _zip_part_hashes(raw: bytes) -> dict[str, str]:
    with zipfile.ZipFile(io.BytesIO(raw), "r") as zf:
        return {
            info.filename: hashlib.sha256(zf.read(info.filename)).hexdigest()
            for info in zf.infolist()
            if not info.is_dir()
        }


class TestRustParity(unittest.TestCase):
    _temp_dir: tempfile.TemporaryDirectory[str] | None = None
    fixture_dir: Path

    @classmethod
    def setUpClass(cls) -> None:
        env_dir = os.environ.get("RWML_PYTHON_PARITY_DIR")
        if env_dir and Path(env_dir).is_dir():
            cls.fixture_dir = Path(env_dir)
            return

        cls._temp_dir = tempfile.TemporaryDirectory(prefix="rwml-py-parity-")
        cls.fixture_dir = Path(cls._temp_dir.name) / "fixtures"
        subprocess.run(
            [
                "cargo",
                "run",
                "--manifest-path",
                str(REPO_ROOT / "bindings" / "python" / "Cargo.toml"),
                "--example",
                "parity-fixtures",
                "--locked",
                "--",
                str(cls.fixture_dir),
            ],
            cwd=REPO_ROOT,
            check=True,
        )

    @classmethod
    def tearDownClass(cls) -> None:
        if cls._temp_dir is not None:
            cls._temp_dir.cleanup()

    def test_all_corpus_and_synthetic_outputs_match_native_rust(self) -> None:
        manifest = json.loads(
            (self.fixture_dir / "manifest.json").read_text(encoding="utf-8")
        )
        fixtures: list[str] = manifest["fixtures"]
        self.assertGreater(len(fixtures), 10)

        for name in fixtures:
            with self.subTest(fixture=name):
                raw = (self.fixture_dir / name).read_bytes()
                doc = rwml_py.open(raw)

                expected_txt = (self.fixture_dir / f"{name}.txt").read_text(
                    encoding="utf-8"
                )
                expected_main = (self.fixture_dir / f"{name}.main.txt").read_text(
                    encoding="utf-8"
                )
                expected_ann = (self.fixture_dir / f"{name}.ann.txt").read_text(
                    encoding="utf-8"
                )
                expected_md = (self.fixture_dir / f"{name}.md").read_text(
                    encoding="utf-8"
                )
                expected_html = (self.fixture_dir / f"{name}.html").read_text(
                    encoding="utf-8"
                )
                expected_report = (
                    self.fixture_dir / f"{name}.report.json"
                ).read_text(encoding="utf-8")
                expected_docx = (
                    self.fixture_dir / f"{name}.to_docx.bin"
                ).read_bytes()

                self.assertEqual(doc.text(), expected_txt)
                self.assertEqual(doc.main_text(), expected_main)
                self.assertEqual(doc.annotation_text(), expected_ann)
                self.assertEqual(doc.to_markdown(), expected_md)
                self.assertEqual(doc.to_html(), expected_html)
                self.assertEqual(doc.report_json(), expected_report)
                self.assertEqual(doc.to_docx(), expected_docx)

    def test_package_preserving_edit_part_hashes_match_native_rust(self) -> None:
        rust_edited_path = self.fixture_dir / "having-images-edited-rust.docx"
        untouched_meta_path = self.fixture_dir / "having-images-untouched.json"
        self.assertTrue(rust_edited_path.is_file())
        self.assertTrue(untouched_meta_path.is_file())

        orig_bytes = HAVING_IMAGES_DOCX.read_bytes()
        orig_hashes = _zip_part_hashes(orig_bytes)
        rust_hashes = _zip_part_hashes(rust_edited_path.read_bytes())
        untouched_parts: list[str] = json.loads(
            untouched_meta_path.read_text(encoding="utf-8")
        )["untouched_parts"]
        self.assertGreater(len(untouched_parts), 5)

        py_doc = rwml_py.open(orig_bytes)
        py_doc.set_core_property("title", "Parity Edited Title")
        py_hashes = _zip_part_hashes(py_doc.save())

        for part in untouched_parts:
            self.assertEqual(
                py_hashes.get(part),
                orig_hashes[part],
                f"untouched part {part} diverged from original",
            )
            self.assertEqual(
                py_hashes.get(part),
                rust_hashes[part],
                f"untouched part {part} diverged from native Rust edit",
            )


if __name__ == "__main__":
    unittest.main()
