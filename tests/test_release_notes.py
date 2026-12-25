import contextlib
import importlib.util
import io
import pathlib
import tempfile
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "release_notes.py"


def load_script():
    spec = importlib.util.spec_from_file_location("release_notes", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CHANGELOG = """# Changelog

## [Unreleased]

## [1.2.0] - 2026-01-31

### Fixed

- First line
  second line.
  - Nested item
    wrapped.
- Code:

  ```sh
  one
  two
  ```

Paragraph
wrapped.

## [1.1.0] - 2026-01-01

- Older.

## [1.0.1] - Unreleased

- Undated.

## [1.0.0] - 2025-12-31

### Added

[1.2.0]: https://example.com/1.2.0
"""


class ReleaseNotesTests(unittest.TestCase):
    def setUp(self):
        self.module = load_script()

    def run_script(self, version, changelog=CHANGELOG):
        with tempfile.TemporaryDirectory() as tmp:
            source = pathlib.Path(tmp) / "CHANGELOG.md"
            output = pathlib.Path(tmp) / "notes.md"
            source.write_text(changelog, encoding="utf-8")
            errors = io.StringIO()
            with contextlib.redirect_stderr(errors):
                status = self.module.main(
                    ["--version", version, "--changelog", str(source), "--output", str(output)]
                )
            notes = output.read_text(encoding="utf-8") if output.exists() else None
        return status, notes, errors.getvalue()

    def test_section_is_extracted_with_wrapped_lines_joined(self):
        status, notes, _ = self.run_script("1.2.0")

        self.assertEqual(status, 0)
        self.assertEqual(
            notes,
            "### Fixed\n\n- First line second line.\n  - Nested item wrapped.\n- Code:\n\n"
            "  ```sh\n  one\n  two\n  ```\n\nParagraph wrapped.\n",
        )

    def test_missing_duplicate_undated_or_empty_sections_fail(self):
        for version, changelog, message in [
            ("9.9.9", CHANGELOG, "found 0"),
            ("1.2", CHANGELOG, "found 0"),
            ("1.1.0", CHANGELOG + "\n## [1.1.0] - 2026-01-01\n", "found 2"),
            ("1.0.1", CHANGELOG, "needs a release date"),
            ("1.1.0", CHANGELOG.replace("2026-01-01", "2026-13-01"), "needs a release date"),
            ("1.0.0", CHANGELOG, "is empty"),
        ]:
            with self.subTest(version=version, message=message):
                status, notes, errors = self.run_script(version, changelog)
                self.assertEqual(status, 1)
                self.assertIsNone(notes)
                self.assertIn(message, errors)

    def test_published_release_section_is_complete(self):
        changelog = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        status, notes, _ = self.run_script("0.1.6", changelog)

        self.assertEqual(status, 0)
        self.assertTrue(notes.startswith("### Added\n\n- `rwml-wasm` packages Word read"))
        self.assertTrue(notes.endswith("retain the original part payloads.\n"))
        self.assertNotIn("## [", notes)


if __name__ == "__main__":
    unittest.main()
