import assert from "node:assert/strict";
import test from "node:test";

import {
  buildEditOperations,
  buildPreviewSrcdoc,
  classifyWarning,
  extractHeadings,
  formatBytes,
  formatDocumentType,
  formatError,
  normalizeZoom,
  sanitizeDownloadName,
  stepZoom,
  summarizeReport,
  validateFileInput,
} from "../src/format.mjs";
import { getStrings, normalizeLang } from "../src/i18n.mjs";

test("formatBytes formats B, KiB, and MiB", () => {
  assert.equal(formatBytes(0), "0 B");
  assert.equal(formatBytes(512), "512 B");
  assert.equal(formatBytes(2048), "2.0 KiB");
  assert.equal(formatBytes(32 * 1024 * 1024), "32.00 MiB");
  assert.equal(formatBytes(-5), "0 B");
});

test("validateFileInput enforces supported extensions, non-empty, and size limit", () => {
  const limit = 32 * 1024 * 1024;
  assert.equal(validateFileInput({ name: "report.docx", size: 1024 }, limit).ok, true);
  assert.equal(validateFileInput({ name: "legacy.DOC", size: 1024 }, limit).ok, true);
  assert.equal(validateFileInput({ name: "draft.rtf", size: 1024 }, limit).ok, true);

  const badExt = validateFileInput({ name: "sheet.xlsx", size: 1024 }, limit);
  assert.equal(badExt.ok, false);
  assert.equal(badExt.error.kind, "unsupported_extension");

  const empty = validateFileInput({ name: "empty.docx", size: 0 }, limit);
  assert.equal(empty.ok, false);
  assert.equal(empty.error.kind, "empty_file");

  const huge = validateFileInput({ name: "huge.docx", size: limit + 1 }, limit);
  assert.equal(huge.ok, false);
  assert.equal(huge.error.name, "RwmlError");
  assert.equal(huge.error.kind, "input_too_large");
});

test("classifyWarning separates ContentWarning, symbol warnings, read-only, and feature notes", () => {
  const truncated = classifyWarning({
    kind: "TruncatedPart",
    part: "word/document.xml",
    byte_offset: 128,
  });
  assert.equal(truncated.category, "ContentWarning");
  assert.equal(truncated.severity, "content-loss");
  assert.equal(truncated.incomplete, true);
  assert.match(truncated.detail, /word\/document\.xml/);

  const symbol = classifyWarning({ kind: "UnmappedSymbolCharacters", count: 3 });
  assert.equal(symbol.category, "ContentWarning");
  assert.equal(symbol.severity, "symbol");
  assert.equal(symbol.incomplete, false);

  const readonly = classifyWarning({ kind: "PackageReadOnly", reasons: ["legacy_doc"] });
  assert.equal(readonly.category, "DocumentWarning");
  assert.equal(readonly.severity, "readonly");

  const feature = classifyWarning({
    kind: "UnsupportedFieldEvaluation",
    count: 2,
    field_kinds: [{ kind: "PAGE", count: 1 }],
  });
  assert.equal(feature.category, "DocumentWarning");
  assert.equal(feature.severity, "feature");
  assert.match(feature.detail, /PAGE\(1\)/);

  const unknown = classifyWarning({ kind: "FutureAdditiveWarning", count: 1 });
  assert.equal(unknown.kind, "FutureAdditiveWarning");
  assert.equal(unknown.severity, "feature");
});

test("formatError formats structured RwmlErrorObject cleanly", () => {
  const err = formatError(
    {
      name: "RwmlError",
      kind: "docx",
      location: "document",
      cause: "XML nesting depth exceeded",
      message: "malformed docx",
    },
    32 * 1024 * 1024,
  );
  assert.equal(err.title, "rwml-wasm rejected document");
  assert.equal(err.code, "RwmlError · docx · @document");
  assert.equal(err.message, "malformed docx");
  assert.match(err.detail, /XML nesting depth exceeded/);
});

test("summarizeReport normalizes stats, metadata, and warnings", () => {
  const summary = summarizeReport({
    schema_version: 1,
    format: "docx",
    stats: { paragraphs: 4, tables: 1, figures: 2, text_chars: 120 },
    core_properties: { title: "Quarterly Memo", creator: "Tester", subject: null },
    custom_properties: { department: "Engineering" },
    edit: { package_preserving: true, read_only_reasons: [] },
    features: { fields: 3, hyperlinks: 1, metafiles: [] },
    warnings: [
      { kind: "ChartsPreservedButNotModeled", count: 1 },
      { kind: "OmittedPictures", count: 2 },
    ],
  });
  assert.equal(summary.schemaVersion, 1);
  assert.equal(summary.format, "DOCX");
  assert.equal(summary.stats.paragraphs, 4);
  assert.equal(summary.stats.fields, 3);
  assert.equal(summary.coreProperties.length, 2);
  assert.equal(summary.customProperties.length, 1);
  assert.equal(summary.warnings.length, 2);
  assert.equal(summary.incompleteWarnings.length, 1);
  assert.equal(formatDocumentType("rtf"), "RTF");
});

test("extractHeadings extracts clean headings without HTML tags", () => {
  const headings = extractHeadings(
    '<h1>Quarterly <strong>Report</strong></h1><p>Body</p><h2 style="text-align:center">A &amp; B</h2>',
  );
  assert.deepEqual(headings, [
    { level: 1, text: "Quarterly Report" },
    { level: 2, text: "A & B" },
  ]);
});

test("buildPreviewSrcdoc rewrites rwml alignment inline styles and applies stepped zoom classes", () => {
  const doc = buildPreviewSrcdoc(
    '<h1 style="text-align:center">Title</h1><p style="text-align:right">Date</p>',
    "http://127.0.0.1:4173/rwml/src/preview.css",
    "125",
  );
  assert.ok(doc.includes('<body class="zoom-125">'));
  assert.ok(doc.includes('<h1 class="align-center">Title</h1>'));
  assert.ok(doc.includes('<p class="align-right">Date</p>'));
  assert.equal(doc.includes('style="'), false);
  assert.equal(normalizeZoom("fit"), "fit");
  assert.equal(normalizeZoom("60"), "60");
  assert.equal(normalizeZoom("148"), "150");
  assert.equal(normalizeZoom("999"), "100");
  assert.equal(stepZoom("100", 10), "110");
  assert.equal(stepZoom("60", -10), "60");
  assert.equal(stepZoom("150", 10), "150");
  assert.equal(stepZoom("fit", -10), "90");
});

test("sanitizeDownloadName strips path and original extension", () => {
  assert.equal(sanitizeDownloadName("dir/quarterly report.docx", ".md"), "quarterly-report.md");
  assert.equal(sanitizeDownloadName("legacy.doc", "txt"), "legacy.txt");
});

test("i18n supports EN and KO office shell strings", () => {
  assert.equal(normalizeLang("ko"), "ko");
  assert.equal(normalizeLang("fr"), "en");
  assert.equal(getStrings("en").privacyShort, "On this device");
  assert.equal(getStrings("ko").privacyShort, "이 기기에서 처리");
  assert.match(getStrings("en").privacyTooltip, /WebAssembly/);
  assert.match(getStrings("ko").privacyTooltip, /WebAssembly/);
  assert.equal(getStrings("en").btnEdit, "Edit");
  assert.equal(getStrings("ko").btnEdit, "편집");
});

test("buildEditOperations creates deterministic minimal edit batches", () => {
  assert.deepEqual(
    buildEditOperations({
      paragraphIndex: 0,
      originalParagraphText: "Same",
      nextParagraphText: "Same",
      findText: "",
      replaceText: "",
      corePropertiesDraft: { title: "T", creator: "A", subject: "" },
      originalCoreProperties: { title: "T", creator: "A", subject: null },
    }),
    [],
  );

  assert.deepEqual(
    buildEditOperations({
      paragraphIndex: 1,
      originalParagraphText: "Old line",
      nextParagraphText: "New line",
      findText: "foo",
      replaceText: "bar",
      exactRunMatch: false,
      corePropertiesDraft: { title: "Updated", creator: "Alice", subject: "Memo" },
      originalCoreProperties: { title: "Draft", creator: "Alice", subject: null },
    }),
    [
      { op: "set_paragraph_text", index: 1, text: "New line" },
      { op: "replace_body_substring", old: "foo", new: "bar" },
      { op: "set_core_property", property: "title", value: "Updated" },
      { op: "set_core_property", property: "subject", value: "Memo" },
    ],
  );

  assert.deepEqual(
    buildEditOperations({
      findText: "EXACT",
      replaceText: "REPLACED",
      exactRunMatch: true,
    }),
    [{ op: "replace_body_text", old: "EXACT", new: "REPLACED" }],
  );
});

test("summarizeReport includes edited_parts when present", () => {
  const summary = summarizeReport({
    schema_version: 1,
    format: "docx",
    stats: { paragraphs: 1, tables: 0, figures: 0, text_chars: 10 },
    edit: { package_preserving: true, read_only_reasons: [] },
    edited_parts: ["word/document.xml", "docProps/core.xml"],
    warnings: [],
  });
  assert.deepEqual(summary.editedParts, ["word/document.xml", "docProps/core.xml"]);
});
