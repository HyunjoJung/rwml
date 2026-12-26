from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "check_public_api.py"
BASELINE = ROOT / "tests" / "oracles" / "public-api-main.json"


def _load():
    spec = importlib.util.spec_from_file_location("check_public_api", SCRIPT)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


INDEX = """<h2 id="modules">Modules</h2><dl class="item-table">
<dt><a class="mod" href="wasm/index.html" title="mod rwml::wasm">wasm</a></dt></dl>
<h2 id="structs">Structs</h2><ul class="item-table"><li>
<div class="item-name"><a class="struct" href="struct.Document.html" title="struct rwml::Document">Document</a></div>
<div class="desc">Documentation may link to <a class="struct" href="private.html" title="struct private::Nope">Nope</a>.</div></li></ul>
<h2 id="functions">Functions</h2><dl class="item-table">
<dt><a class="fn" href="fn.extract_text.html" title="fn rwml::extract_text">extract_text</a></dt></dl>"""

DOCUMENT = """<pre class="rust item-decl"><code>pub struct Document { /* private fields */ }</code></pre>
<div id="implementations-list"><details class="toggle method-toggle" open><summary><section id="method.open" class="method"><h4 class="code-header">pub fn open(bytes: &amp;[u8]) -&gt; Result&lt;Self&gt;</h4></section></summary><div class="docblock"><h5>Errors</h5><h5>Panics</h5><h5>Examples</h5></div></details></div>
<h2 id="trait-implementations"></h2><div id="trait-implementations-list">
<h3 class="code-header">impl Debug for Document</h3></div><h2 id="synthetic-implementations"></h2>"""


class PublicApiTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.module = _load()

    def test_collects_public_modules_declarations_and_impls_deterministically(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            root = Path(raw)
            (root / "wasm").mkdir()
            (root / "index.html").write_text(INDEX, encoding="utf-8")
            (root / "struct.Document.html").write_text(DOCUMENT, encoding="utf-8")
            (root / "fn.extract_text.html").write_text(
                '<pre class="rust item-decl"><code>pub fn extract_text(bytes: &amp;[u8]) -&gt; Result&lt;String&gt;</code></pre>',
                encoding="utf-8",
            )
            (root / "wasm" / "index.html").write_text(
                '<h2 id="functions">Functions</h2><dl class="item-table"><dt>'
                '<a class="fn" href="fn.extract_text.html" title="fn rwml::wasm::extract_text">extract_text</a>'
                "</dt></dl>",
                encoding="utf-8",
            )
            (root / "wasm" / "fn.extract_text.html").write_text(
                '<pre class="rust item-decl"><code>pub fn extract_text(bytes: &amp;[u8]) -&gt; Result&lt;String&gt;</code></pre>',
                encoding="utf-8",
            )

            first = self.module.collect_public_api(root)
            second = self.module.collect_public_api(root)
            self.assertEqual(first, second)
            self.assertEqual(first["summary"]["items"], 4)
            self.assertNotIn("private::Nope", json.dumps(first))
            document = next(
                item for item in first["items"] if item["path"] == "rwml::Document"
            )
            self.assertEqual(
                document["inherent_items"],
                ["pub fn open(bytes: &[u8]) -> Result<Self>"],
            )
            self.assertEqual(
                document["trait_implementations"], ["impl Debug for Document"]
            )

    def test_compare_reports_added_removed_and_changed_items(self) -> None:
        item = {
            "path": "rwml::extract_text",
            "kind": "fn",
            "declaration": "pub fn extract_text(bytes: &[u8]) -> Result<String>",
            "inherent_items": [],
            "trait_implementations": [],
        }
        removed = dict(item, path="rwml::old_fn")
        generator = {
            "script": "scripts/check_public_api.py",
            "rust_toolchain": self.module.DEFAULT_TOOLCHAIN,
            "surface": "all-features rustdoc public module indexes",
        }
        expected = {
            "schema": self.module.SCHEMA,
            "crate": "rwml",
            "generator": generator,
            "items": [item, removed],
        }
        changed = dict(item, declaration="pub fn extract_text(bytes: &[u8]) -> String")
        added = dict(item, path="rwml::new_fn")
        actual = {
            "schema": self.module.SCHEMA,
            "crate": "rwml",
            "generator": generator,
            "items": [changed, added],
        }
        errors = self.module.compare_documents(expected, actual)
        self.assertIn("changed rwml::extract_text declaration", errors)
        self.assertIn("added public fn: rwml::new_fn", errors)
        self.assertIn("removed public fn: rwml::old_fn", errors)

    def test_doc_contracts_flag_missing_headings(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            root = Path(raw)
            (root / "struct.Document.html").write_text(DOCUMENT, encoding="utf-8")
            errors = self.module.check_doc_contracts(root)
            # Document::open has Errors/Panics/Examples in DOCUMENT fixture
            self.assertFalse(
                any(error.startswith("rwml::Document::open:") for error in errors)
            )
            # Missing pages/fragments are reported
            self.assertTrue(
                any("rwml::extract_text: missing rustdoc page" in error for error in errors)
            )

    def test_normalization_removes_rustdoc_toggle_counts(self) -> None:
        self.assertEqual(
            self.module.normalize_signature(
                "pub trait Read { Show 12 methods fn read(); }"
            ),
            "pub trait Read { fn read(); }",
        )

    def test_checked_in_baseline_covers_pr292_surface(self) -> None:
        self.assertTrue(BASELINE.is_file(), f"missing {BASELINE}")
        data = json.loads(BASELINE.read_text(encoding="utf-8"))
        self.assertEqual(data["schema"], self.module.SCHEMA)
        self.assertEqual(data["crate"], "rwml")
        by_path = {item["path"]: item for item in data["items"]}
        for required in (
            "rwml::Document",
            "rwml::DocumentLimits",
            "rwml::OpenOptions",
            "rwml::RenderLimits",
            "rwml::RenderOptions",
            "rwml::Error",
            "rwml::DOCUMENT_REPORT_SCHEMA_VERSION",
            "rwml::RENDER_REPORT_SCHEMA_VERSION",
        ):
            self.assertIn(required, by_path)
        error_methods = by_path["rwml::Error"]["inherent_items"]
        self.assertTrue(
            any("is_limit_exceeded" in method for method in error_methods),
            error_methods,
        )


if __name__ == "__main__":
    unittest.main()
