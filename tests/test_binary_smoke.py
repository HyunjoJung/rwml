import importlib.util
import pathlib
import sys
import tempfile
import unittest
import zipfile


SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "scripts" / "binary_smoke.py"
SPEC = importlib.util.spec_from_file_location("binary_smoke", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
binary_smoke = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = binary_smoke
SPEC.loader.exec_module(binary_smoke)


class BinarySmokeTests(unittest.TestCase):
    def test_make_fixture_creates_valid_minimal_docx(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fixture = pathlib.Path(tmp) / "input.docx"
            data = binary_smoke.make_fixture(fixture)
            self.assertGreater(len(data), 0)
            with zipfile.ZipFile(fixture) as archive:
                self.assertEqual(
                    set(archive.namelist()),
                    {"[Content_Types].xml", "_rels/.rels", "word/document.xml"},
                )
                doc_xml = archive.read("word/document.xml").decode("utf-8")
                self.assertIn("Hello native smoke", doc_xml)

    def test_smoke_rejects_existing_runtime_or_missing_binary(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            runtime = root / "runtime"
            runtime.mkdir()
            with self.assertRaisesRegex(ValueError, "fresh"):
                binary_smoke.smoke(root / "unpacked", {"platform": "linux-x64"}, runtime)
            with self.assertRaisesRegex(ValueError, "missing"):
                binary_smoke.smoke(
                    root / "unpacked", {"platform": "linux-x64"}, root / "fresh"
                )


if __name__ == "__main__":
    unittest.main()
