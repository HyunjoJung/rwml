"""Functional, preservation, boundary, and error tests for rwml_py."""

from __future__ import annotations

import concurrent.futures
import hashlib
import io
import json
import os
from pathlib import Path
import random
import tempfile
import unittest
import zipfile

import rwml_py


REPO_ROOT = Path(__file__).resolve().parents[3]
PUBLIC_CORPUS = REPO_ROOT / "corpus" / "public"
HAVING_IMAGES_DOCX = PUBLIC_CORPUS / "vendored" / "python-docx" / "having-images.docx"
COMMENTS_DOCX = PUBLIC_CORPUS / "synthetic" / "comments.docx"
FIELDS_DOCX = PUBLIC_CORPUS / "synthetic" / "fields.docx"
NESTED_TABLES_DOC = PUBLIC_CORPUS / "benchmark" / "sample" / "nested_tables.doc"

KOREAN_RTF = (
    r"{\rtf1\ansi\ansicpg949\deff0"
    r"{\fonttbl{\f0\fcharset129 Batang;}}"
    r"\pard\f0 \'c7\'d1\'b1\'db \'b9\'ae\'bc\'ad \'c5\'d7\'bd\'ba\'c6\'ae\par}"
).encode("ascii")


def _zip_part_hashes(raw: bytes) -> dict[str, str]:
    with zipfile.ZipFile(io.BytesIO(raw), "r") as zf:
        return {
            info.filename: hashlib.sha256(zf.read(info.filename)).hexdigest()
            for info in zf.infolist()
            if not info.is_dir()
        }


def _fixture_dir() -> Path | None:
    env = os.environ.get("RWML_PYTHON_PARITY_DIR")
    if env:
        path = Path(env)
        if path.is_dir():
            return path
    return None


class TestRwmlPythonBindings(unittest.TestCase):
    def test_version_and_module_exports(self) -> None:
        self.assertEqual(rwml_py.version(), "0.3.0")
        self.assertEqual(rwml_py.__version__, "0.3.0")
        self.assertIsInstance(rwml_py.has_render_support(), bool)

    def test_open_docx_buffers_and_path(self) -> None:
        raw = COMMENTS_DOCX.read_bytes()
        expected_text = rwml_py.extract_text(raw)
        self.assertTrue(expected_text.strip())

        for buf in (raw, bytearray(raw), memoryview(raw)):
            doc = rwml_py.open(buf)
            self.assertEqual(doc.format, "docx")
            self.assertEqual(doc.text(), expected_text)
            self.assertTrue(doc.main_text())
            self.assertTrue(doc.to_markdown())
            self.assertTrue(doc.to_html())
            self.assertTrue(doc.to_docx().startswith(b"PK\x03\x04"))

            report = json.loads(doc.report_json())
            self.assertEqual(report["schema_version"], 1)
            self.assertEqual(report["format"], "docx")

            model = json.loads(doc.model_json())
            self.assertEqual(model["schema_version"], 1)
            self.assertEqual(model["format"], "docx")
            self.assertIn("blocks", model)
            self.assertIn("fields", model)
            self.assertIn("notes", model)
            self.assertIn("comments", model)
            self.assertIn("core_properties", model)

        doc_from_str = rwml_py.open_path(str(COMMENTS_DOCX))
        doc_from_path = rwml_py.open_path(COMMENTS_DOCX)
        self.assertEqual(doc_from_str.text(), expected_text)
        self.assertEqual(doc_from_path.text(), expected_text)
        self.assertTrue(doc_from_path.annotation_text())

    def test_open_fields_and_images_model_json(self) -> None:
        fields_doc = rwml_py.open_path(FIELDS_DOCX)
        fields_model = json.loads(fields_doc.model_json())
        self.assertGreater(len(fields_model["fields"]), 0)

        img_doc = rwml_py.open_path(HAVING_IMAGES_DOCX)
        img_model = json.loads(img_doc.model_json())
        self.assertGreater(len(img_model["images"]), 0)
        for img in img_model["images"]:
            self.assertGreater(img["byte_length"], 0)
            self.assertIn("mime", img)

    def test_open_legacy_doc_and_rtf_and_disguised_rtf(self) -> None:
        doc_legacy = rwml_py.open_path(NESTED_TABLES_DOC)
        self.assertEqual(doc_legacy.format, "doc")
        self.assertTrue(doc_legacy.text().strip())
        self.assertTrue(doc_legacy.to_docx().startswith(b"PK\x03\x04"))

        doc_rtf = rwml_py.open(KOREAN_RTF)
        self.assertEqual(doc_rtf.format, "rtf")
        self.assertEqual(doc_rtf.text(), "한글 문서 테스트")
        self.assertEqual(rwml_py.extract_text(KOREAN_RTF), "한글 문서 테스트")
        self.assertTrue(doc_rtf.to_docx().startswith(b"PK\x03\x04"))

        with tempfile.TemporaryDirectory() as tmp:
            disguised = Path(tmp) / "disguised.doc"
            disguised.write_bytes(KOREAN_RTF)
            doc_disguised = rwml_py.open_path(disguised)
            self.assertEqual(doc_disguised.format, "rtf")
            self.assertEqual(doc_disguised.text(), "한글 문서 테스트")

    def test_korean_cp949_doc_if_fixture_present(self) -> None:
        fixtures = _fixture_dir()
        if fixtures is None:
            self.skipTest("RWML_PYTHON_PARITY_DIR not set")
        cp949_path = fixtures / "korean-cp949.doc"
        if not cp949_path.is_file():
            self.skipTest("korean-cp949.doc fixture not present")
        doc = rwml_py.open_path(cp949_path)
        self.assertEqual(doc.format, "doc")
        self.assertEqual(doc.text(), "한글 문서 테스트")
        self.assertEqual(json.loads(doc.model_json())["meta"]["codepage"], 949)

    def test_package_preserving_docx_edits_keep_untouched_parts_byte_identical(
        self,
    ) -> None:
        # 1. Media-rich fixture: core property edit preserves every media and body part verbatim.
        orig_bytes = HAVING_IMAGES_DOCX.read_bytes()
        orig_hashes = _zip_part_hashes(orig_bytes)

        doc = rwml_py.open(orig_bytes)
        cap = json.loads(doc.edit_capability_json())
        self.assertTrue(cap["package_preserving"])
        self.assertEqual(cap["read_only_reasons"], [])

        doc.set_core_property("title", "Preserved Media Title")
        saved_bytes = doc.save()
        saved_hashes = _zip_part_hashes(saved_bytes)

        media_parts = [p for p in orig_hashes if p.startswith("word/media/")]
        self.assertGreater(len(media_parts), 0)
        for part in media_parts:
            self.assertEqual(
                saved_hashes.get(part),
                orig_hashes[part],
                f"media part {part} changed unexpectedly",
            )
        for part in (
            "word/document.xml",
            "word/styles.xml",
            "word/theme/theme1.xml",
            "word/settings.xml",
        ):
            if part in orig_hashes:
                self.assertEqual(saved_hashes.get(part), orig_hashes[part])

        reopened = rwml_py.open(saved_bytes)
        self.assertEqual(
            json.loads(reopened.report_json())["core_properties"]["title"],
            "Preserved Media Title",
        )

        # 2. Text-bearing fixture: inspect editable paragraphs, rewrite body text,
        # and verify every untouched XML part (styles, numbering, etc.) stays byte-identical.
        editable_docx = PUBLIC_CORPUS / "synthetic" / "kitchen_sink.docx"
        editable_bytes = editable_docx.read_bytes()
        editable_orig_hashes = _zip_part_hashes(editable_bytes)
        editable_doc = rwml_py.open(editable_bytes)
        paragraphs = editable_doc.inspect_editable_paragraphs()
        self.assertIsInstance(paragraphs, list)
        self.assertGreater(len(paragraphs), 0)
        first = paragraphs[0]
        self.assertIn("index", first)
        self.assertIn("text", first)

        editable_doc.set_body_paragraph_text(int(first["index"]), "Updated first paragraph")
        editable_saved = editable_doc.save()
        editable_saved_hashes = _zip_part_hashes(editable_saved)
        for part, digest in editable_orig_hashes.items():
            if part in ("word/document.xml", "[Content_Types].xml"):
                continue
            self.assertEqual(
                editable_saved_hashes.get(part),
                digest,
                f"untouched part {part} changed unexpectedly",
            )

        reopened_editable = rwml_py.open(editable_saved)
        self.assertIn("Updated first paragraph", reopened_editable.text())

        # Verify save_path writes byte-identical output to save().
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "saved.docx"
            editable_doc.save_path(out_path)
            self.assertEqual(out_path.read_bytes(), editable_saved)

    def test_replace_table_and_atomic_edit_operations(self) -> None:
        fixtures = _fixture_dir()
        if fixtures is not None and (fixtures / "korean.docx").is_file():
            raw = (fixtures / "korean.docx").read_bytes()
        else:
            # Convert RTF to fresh editable docx with simple text, or use kitchen_sink.
            raw = (PUBLIC_CORPUS / "synthetic" / "kitchen_sink.docx").read_bytes()

        doc = rwml_py.open(raw)
        before_text = doc.text()

        # Verify atomic rollback on failing batch.
        bad_ops = json.dumps(
            [
                {"op": "set_core_property", "property": "title", "value": "Should Roll Back"},
                {"op": "set_paragraph_text", "index": 999999, "text": "Out of range"},
            ]
        )
        with self.assertRaises(rwml_py.RwmlError) as ctx:
            doc.apply_edit_operations(bad_ops)
        self.assertEqual(ctx.exception.kind, "edit_rejected")
        self.assertEqual(doc.text(), before_text)
        self.assertNotEqual(
            json.loads(doc.report_json())["core_properties"]["title"],
            "Should Roll Back",
        )

        # Verify valid edit operations batch commits cleanly.
        good_ops = json.dumps(
            [
                {"op": "set_core_property", "property": "title", "value": "Committed Batch"},
            ]
        )
        edited_parts = doc.apply_edit_operations(good_ops)
        self.assertIsInstance(edited_parts, list)
        self.assertTrue(any("core.xml" in p for p in edited_parts))
        self.assertEqual(
            json.loads(doc.report_json())["core_properties"]["title"],
            "Committed Batch",
        )

        # Verify replace_body_text / replace_body_substring / set_table_cell_text on korean.docx if present.
        if fixtures is not None and (fixtures / "korean.docx").is_file():
            kdoc = rwml_py.open((fixtures / "korean.docx").read_bytes())
            self.assertEqual(kdoc.replace_body_substring("Draft", "Final"), 1)
            self.assertIn("Editable line: Final", kdoc.text())
            self.assertEqual(kdoc.replace_body_text("한글 문서 테스트", "수정된 한글"), 1)
            self.assertIn("수정된 한글", kdoc.text())
            kdoc.set_table_cell_text(0, 1, 1, "Approved")
            self.assertIn("Approved", kdoc.text())

    def test_read_only_doc_and_rtf_fail_closed(self) -> None:
        doc_legacy = rwml_py.open_path(NESTED_TABLES_DOC)
        doc_rtf = rwml_py.open(KOREAN_RTF)

        for ro_doc, expected_reason in ((doc_legacy, "legacy_doc"), (doc_rtf, "rtf")):
            cap = json.loads(ro_doc.edit_capability_json())
            self.assertFalse(cap["package_preserving"])
            self.assertIn(expected_reason, cap["read_only_reasons"])
            self.assertEqual(ro_doc.inspect_editable_paragraphs(), [])

            with tempfile.TemporaryDirectory() as tmp:
                out_path = Path(tmp) / "should_not_exist.docx"
                calls = [
                    lambda d=ro_doc: d.replace_body_text("a", "b"),
                    lambda d=ro_doc: d.replace_body_substring("a", "b"),
                    lambda d=ro_doc: d.set_body_paragraph_text(0, "x"),
                    lambda d=ro_doc: d.set_table_cell_text(0, 0, 0, "x"),
                    lambda d=ro_doc: d.set_core_property("title", "x"),
                    lambda d=ro_doc: d.apply_edit_operations(
                        json.dumps([{"op": "set_core_property", "property": "title", "value": "x"}])
                    ),
                    lambda d=ro_doc: d.save(),
                    lambda d=ro_doc, p=out_path: d.save_path(p),
                ]
                for call in calls:
                    with self.assertRaises(rwml_py.RwmlError) as ctx:
                        call()
                    self.assertEqual(ctx.exception.kind, "read_only_document")
                    self.assertTrue(ctx.exception.message)
                self.assertFalse(out_path.exists())

    def test_malformed_encrypted_limits_and_io_errors(self) -> None:
        # Malformed bytes
        for bad in (b"", b"not a word document", b"PK\x03\x04corruptzip"):
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                rwml_py.open(bad)
            self.assertEqual(ctx.exception.kind, "malformed_document")
            self.assertIsInstance(ctx.exception.message, str)

        # Wrong input type
        with self.assertRaises(TypeError):
            rwml_py.open("not bytes")  # type: ignore[arg-type]

        # Missing file I/O error
        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.open_path("nonexistent-rwml-test-file-999999.docx")
        self.assertEqual(ctx.exception.kind, "io_error")

        # Input size limit (bytes, bytearray, memoryview, open_path)
        raw = COMMENTS_DOCX.read_bytes()
        for buf in (raw, bytearray(raw), memoryview(raw)):
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                rwml_py.open(buf, max_input_bytes=16)
            self.assertEqual(ctx.exception.kind, "limit_exceeded")

        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.open_path(COMMENTS_DOCX, max_input_bytes=16)
        self.assertEqual(ctx.exception.kind, "limit_exceeded")

        # Decompressed and text limits
        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.open(raw, max_decompressed_bytes=32)
        self.assertEqual(ctx.exception.kind, "limit_exceeded")

        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.open(raw, max_text_bytes=4)
        self.assertEqual(ctx.exception.kind, "limit_exceeded")

        # Encrypted .doc (if parity fixtures generated)
        fixtures = _fixture_dir()
        if fixtures is not None and (fixtures / "encrypted.doc").is_file():
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                rwml_py.open_path(fixtures / "encrypted.doc")
            self.assertEqual(ctx.exception.kind, "encrypted_document")
            self.assertIsNotNone(ctx.exception.details)

        # No indexable text in extract_text
        empty_rtf = rb"{\rtf1\ansi \par}"
        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.extract_text(empty_rtf)
        self.assertEqual(ctx.exception.kind, "no_text")

    def test_render_support_behavior(self) -> None:
        raw = COMMENTS_DOCX.read_bytes()
        doc = rwml_py.open(raw)
        if rwml_py.has_render_support():
            pdf_top = rwml_py.to_pdf(raw)
            pdf_doc = doc.to_pdf()
            self.assertTrue(pdf_top.startswith(b"%PDF-"))
            self.assertTrue(pdf_doc.startswith(b"%PDF-"))
            self.assertEqual(pdf_top, pdf_doc)

            # Korean RTF PDF rendering check
            pdf_kr = rwml_py.to_pdf(KOREAN_RTF)
            self.assertTrue(pdf_kr.startswith(b"%PDF-"))

            # max_pages limit check
            limited_doc = rwml_py.open(raw, max_pages=0)
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                limited_doc.to_pdf()
            self.assertEqual(ctx.exception.kind, "limit_exceeded")
        else:
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                rwml_py.to_pdf(raw)
            self.assertEqual(ctx.exception.kind, "unsupported_feature")
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                doc.to_pdf()
            self.assertEqual(ctx.exception.kind, "unsupported_feature")

    def test_concurrent_thread_safety(self) -> None:
        raw = COMMENTS_DOCX.read_bytes()
        shared_doc = rwml_py.open(raw)
        expected = shared_doc.text()

        def worker(_idx: int) -> tuple[str, str]:
            local_doc = rwml_py.open(raw)
            return shared_doc.text(), local_doc.to_markdown()

        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            results = list(pool.map(worker, range(12)))
        for txt, md in results:
            self.assertEqual(txt, expected)
            self.assertTrue(md)

    def test_top_level_limit_kwargs_and_memoryview_variants(self) -> None:
        raw = COMMENTS_DOCX.read_bytes()
        expected = rwml_py.extract_text(raw)

        # Full contiguous memoryview over bytes & bytearray (single-copy fast path)
        self.assertEqual(rwml_py.extract_text(memoryview(raw)), expected)
        self.assertEqual(rwml_py.extract_text(memoryview(bytearray(raw))), expected)

        # Sliced contiguous memoryview (fallback path)
        padded = b"XX" + raw + b"YY"
        sliced_mv = memoryview(padded)[2:-2]
        self.assertEqual(rwml_py.extract_text(sliced_mv), expected)

        # Limit kwargs on extract_text
        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.extract_text(raw, max_input_bytes=16)
        self.assertEqual(ctx.exception.kind, "limit_exceeded")

        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.extract_text(raw, max_decompressed_bytes=32)
        self.assertEqual(ctx.exception.kind, "limit_exceeded")

        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.extract_text(raw, max_text_bytes=4)
        self.assertEqual(ctx.exception.kind, "limit_exceeded")

        # Limit kwargs on top-level to_pdf
        with self.assertRaises(rwml_py.RwmlError) as ctx:
            rwml_py.to_pdf(raw, max_input_bytes=16)
        self.assertEqual(ctx.exception.kind, "limit_exceeded")

        if rwml_py.has_render_support():
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                rwml_py.to_pdf(raw, max_pages=0)
            self.assertEqual(ctx.exception.kind, "limit_exceeded")
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                rwml_py.to_pdf(raw, max_decompressed_bytes=32)
            self.assertEqual(ctx.exception.kind, "limit_exceeded")
            with self.assertRaises(rwml_py.RwmlError) as ctx:
                rwml_py.to_pdf(raw, max_text_bytes=4)
            self.assertEqual(ctx.exception.kind, "limit_exceeded")

    def test_large_17mib_docx_native_edits_succeed_and_wasm_ops_fail_closed(
        self,
    ) -> None:
        # Build a valid >17 MiB .docx by adding an unreferenced 17.2 MiB stored media part
        # to kitchen_sink.docx.
        base_docx = (PUBLIC_CORPUS / "synthetic" / "kitchen_sink.docx").read_bytes()
        # Deterministic incompressible payload (like embedded JPEG/PNG media) > 17 MiB.
        payload = random.Random(333).randbytes(17 * 1024 * 1024 + 65536)
        payload_sha = hashlib.sha256(payload).hexdigest()

        buf = io.BytesIO()
        with zipfile.ZipFile(io.BytesIO(base_docx), "r") as zin, zipfile.ZipFile(
            buf, "w", compression=zipfile.ZIP_DEFLATED
        ) as zout:
            for item in zin.infolist():
                zout.writestr(item, zin.read(item.filename))
            zout.writestr(
                zipfile.ZipInfo("word/media/large_payload.bin"),
                payload,
                compress_type=zipfile.ZIP_STORED,
            )
        big_bytes = buf.getvalue()
        self.assertGreater(len(big_bytes), 17 * 1024 * 1024)

        doc = rwml_py.open(big_bytes)
        self.assertEqual(doc.format, "docx")

        # Native EditSession methods & native apply_edit_operations batches must succeed
        # on >16 MiB packages with untouched media preserved verbatim.
        doc.set_core_property("title", "BigDoc Native Title")
        edited_parts = doc.apply_edit_operations(
            json.dumps(
                [
                    {
                        "op": "set_core_property",
                        "property": "subject",
                        "value": "BigDoc Subject",
                    }
                ]
            )
        )
        self.assertTrue(any("core.xml" in p for p in edited_parts))
        saved = doc.save()
        self.assertGreater(len(saved), 17 * 1024 * 1024)

        saved_hashes = _zip_part_hashes(saved)
        self.assertEqual(saved_hashes.get("word/media/large_payload.bin"), payload_sha)

        reopened = rwml_py.open(saved)
        props = json.loads(reopened.report_json())["core_properties"]
        self.assertEqual(props["title"], "BigDoc Native Title")
        self.assertEqual(props["subject"], "BigDoc Subject")

        # rwml 0.3.0 wasm-delegated ops fail closed with limit_exceeded without mutating state.
        with self.assertRaises(rwml_py.RwmlError) as ctx:
            reopened.set_body_paragraph_text(0, "Should reject >16MiB")
        self.assertEqual(ctx.exception.kind, "limit_exceeded")
        self.assertEqual(
            json.loads(reopened.report_json())["core_properties"]["title"],
            "BigDoc Native Title",
        )

    def test_model_json_streaming_handles_many_runs(self) -> None:
        # Build a valid .docx with 10,000 runs and verify streaming model_json parses cleanly.
        base_docx = (PUBLIC_CORPUS / "synthetic" / "kitchen_sink.docx").read_bytes()
        runs_xml = "".join("<w:r><w:t>a</w:t></w:r>" for _ in range(10_000))
        doc_xml = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
            f"<w:body><w:p>{runs_xml}</w:p></w:body></w:document>"
        ).encode("utf-8")

        buf = io.BytesIO()
        with zipfile.ZipFile(io.BytesIO(base_docx), "r") as zin, zipfile.ZipFile(
            buf, "w", compression=zipfile.ZIP_DEFLATED
        ) as zout:
            for item in zin.infolist():
                if item.filename == "word/document.xml":
                    zout.writestr(item.filename, doc_xml)
                else:
                    zout.writestr(item, zin.read(item.filename))

        doc = rwml_py.open(buf.getvalue())
        parsed = json.loads(doc.model_json())
        self.assertEqual(parsed["schema_version"], 1)
        self.assertEqual(len(parsed["blocks"][0]["runs"]), 10_000)
        self.assertEqual(len(parsed["blocks"][0]["text"]), 10_000)


if __name__ == "__main__":
    unittest.main()
