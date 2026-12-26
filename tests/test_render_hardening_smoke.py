import importlib.util
import pathlib
import sys
import tempfile
import unittest
import zipfile


SCRIPT = (
    pathlib.Path(__file__).resolve().parents[1]
    / "scripts"
    / "render_hardening_smoke.py"
)
SPEC = importlib.util.spec_from_file_location("render_hardening_smoke", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
render_smoke = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = render_smoke
SPEC.loader.exec_module(render_smoke)


class RenderHardeningSmokeTests(unittest.TestCase):
    def test_parse_pdfinfo_pages_extracts_positive_page_count(self) -> None:
        sample = "Title:          Test\nPages:          3\nEncrypted:      no\n"
        self.assertEqual(render_smoke.parse_pdfinfo_pages(sample), 3)
        with self.assertRaises(RuntimeError):
            render_smoke.parse_pdfinfo_pages("Pages: 0\n")

    def test_make_multilingual_docx_contains_latin_korean_and_rtl(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = render_smoke.make_multilingual_docx(pathlib.Path(tmp) / "multi.docx")
            with zipfile.ZipFile(out) as archive:
                xml = archive.read("word/document.xml").decode("utf-8")
            self.assertIn("Latin render smoke 2026", xml)
            self.assertIn("\ud55c\uae00", xml)
            self.assertIn("\u0645\u0631\u062d\u0628\u0627", xml)


if __name__ == "__main__":
    unittest.main()
