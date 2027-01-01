// Functional, preservation, boundary, memory/DoS, and error tests for rwml-native.

import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

import * as esmRwml from "../index.mjs";
import { readZipEntries, writeZipEntries, zipPartHashes } from "./_zip.mjs";

const require = createRequire(import.meta.url);
const cjsRwml = require("../index.js");

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "..", "..", "..");
const PUBLIC_CORPUS = path.join(REPO_ROOT, "corpus", "public");
const HAVING_IMAGES_DOCX = path.join(
  PUBLIC_CORPUS,
  "vendored",
  "python-docx",
  "having-images.docx"
);
const COMMENTS_DOCX = path.join(PUBLIC_CORPUS, "synthetic", "comments.docx");
const FIELDS_DOCX = path.join(PUBLIC_CORPUS, "synthetic", "fields.docx");
const KITCHEN_SINK_DOCX = path.join(
  PUBLIC_CORPUS,
  "synthetic",
  "kitchen_sink.docx"
);
const NESTED_TABLES_DOC = path.join(
  PUBLIC_CORPUS,
  "benchmark",
  "sample",
  "nested_tables.doc"
);

const KOREAN_RTF = Buffer.from(
  "{\\rtf1\\ansi\\ansicpg949\\deff0" +
    "{\\fonttbl{\\f0\\fcharset129 Batang;}}" +
    "\\pard\\f0 \\'c7\\'d1\\'b1\\'db \\'b9\\'ae\\'bc\\'ad \\'c5\\'d7\\'bd\\'ba\\'c6\\'ae\\par}",
  "ascii"
);

function fixtureDir() {
  const env = process.env.RWML_NODE_PARITY_DIR;
  if (env && fs.existsSync(env) && fs.statSync(env).isDirectory()) {
    return env;
  }
  return null;
}

function assertRwmlError(fn, expectedKind) {
  let caught;
  try {
    fn();
  } catch (err) {
    caught = err;
  }
  assert.ok(caught, `expected RwmlError(${expectedKind}) to be thrown`);
  assert.ok(caught instanceof Error, "expected err instanceof Error");
  assert.ok(caught instanceof esmRwml.RwmlError, "expected err instanceof esm RwmlError");
  assert.ok(caught instanceof cjsRwml.RwmlError, "expected err instanceof cjs RwmlError");
  assert.equal(caught.name, "RwmlError");
  assert.equal(caught.kind, expectedKind);
  assert.equal(typeof caught.message, "string");
  assert.ok(caught.message.length > 0);
  return caught;
}

test("version, exports, and CJS/ESM class identity", () => {
  assert.equal(esmRwml.version(), "0.3.0");
  assert.equal(cjsRwml.version(), "0.3.0");
  assert.equal(typeof esmRwml.hasRenderSupport(), "boolean");
  assert.equal(esmRwml.hasRenderSupport(), cjsRwml.hasRenderSupport());

  // Guarantee identical class identity between ESM and CJS (no dual-package hazard).
  assert.strictEqual(esmRwml.RwmlError, cjsRwml.RwmlError);
  assert.strictEqual(esmRwml.Document, cjsRwml.Document);

  assert.throws(() => new esmRwml.Document(), TypeError);
});

test("open docx from Buffer, Uint8Array, offset subarray(), and openPath", () => {
  const raw = fs.readFileSync(COMMENTS_DOCX);
  const expectedText = esmRwml.extractText(raw);
  assert.ok(expectedText.trim().length > 0);

  // Buffer, Uint8Array, and non-zero byteOffset subarrays
  const paddedBuf = Buffer.concat([Buffer.from([0xaa, 0xbb, 0xcc]), raw, Buffer.from([0xdd, 0xee])]);
  const bufSlice = paddedBuf.subarray(3, 3 + raw.length);
  const u8Full = new Uint8Array(raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.byteLength));
  const paddedU8 = new Uint8Array(raw.length + 7);
  paddedU8.set(raw, 4);
  const u8Slice = paddedU8.subarray(4, 4 + raw.length);

  for (const input of [raw, bufSlice, u8Full, u8Slice]) {
    assert.equal(esmRwml.extractText(input), expectedText);
    const doc = esmRwml.open(input);
    assert.ok(doc instanceof esmRwml.Document);
    assert.ok(doc instanceof cjsRwml.Document);
    assert.equal(doc.format, "docx");
    assert.equal(doc.text(), expectedText);
    assert.ok(doc.mainText().length > 0);
    assert.ok(doc.annotationText().length > 0);
    assert.ok(doc.toMarkdown().length > 0);
    assert.ok(doc.toHtml().length > 0);
    const docxOut = doc.toDocx();
    assert.ok(Buffer.isBuffer(docxOut));
    assert.deepEqual(docxOut.subarray(0, 4), Buffer.from([0x50, 0x4b, 0x03, 0x04]));

    const report = JSON.parse(doc.reportJson());
    assert.equal(report.schema_version, 1);
    assert.equal(report.format, "docx");

    const model = JSON.parse(doc.modelJson());
    assert.equal(model.schema_version, 1);
    assert.equal(model.format, "docx");
    assert.ok(Array.isArray(model.blocks));
    assert.ok(Array.isArray(model.fields));
    assert.ok(Array.isArray(model.notes));
    assert.ok(Array.isArray(model.comments));
    assert.ok(model.core_properties && typeof model.core_properties === "object");
  }

  const fromPath = esmRwml.openPath(COMMENTS_DOCX);
  assert.equal(fromPath.text(), expectedText);
  assert.ok(fromPath.annotationText().length > 0);
});

test("modelJson includes fields and images metadata", () => {
  const fieldsDoc = esmRwml.openPath(FIELDS_DOCX);
  const fieldsModel = JSON.parse(fieldsDoc.modelJson());
  assert.ok(fieldsModel.fields.length > 0);

  const imgDoc = esmRwml.openPath(HAVING_IMAGES_DOCX);
  const imgModel = JSON.parse(imgDoc.modelJson());
  assert.ok(imgModel.images.length > 0);
  for (const img of imgModel.images) {
    assert.ok(img.byte_length > 0);
    assert.ok("mime" in img);
  }
});

test("legacy .doc, Korean RTF, .doc-disguised RTF, and Korean file paths", () => {
  const legacyDoc = esmRwml.openPath(NESTED_TABLES_DOC);
  assert.equal(legacyDoc.format, "doc");
  assert.ok(legacyDoc.text().trim().length > 0);
  assert.deepEqual(legacyDoc.toDocx().subarray(0, 4), Buffer.from([0x50, 0x4b, 0x03, 0x04]));

  const rtfDoc = esmRwml.open(KOREAN_RTF);
  assert.equal(rtfDoc.format, "rtf");
  assert.equal(rtfDoc.text(), "한글 문서 테스트");
  assert.equal(esmRwml.extractText(KOREAN_RTF), "한글 문서 테스트");
  assert.deepEqual(rtfDoc.toDocx().subarray(0, 4), Buffer.from([0x50, 0x4b, 0x03, 0x04]));

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rwml-node-kr-"));
  try {
    const disguised = path.join(tmpDir, "위장된_문서.doc");
    fs.writeFileSync(disguised, KOREAN_RTF);
    const opened = esmRwml.openPath(disguised);
    assert.equal(opened.format, "rtf");
    assert.equal(opened.text(), "한글 문서 테스트");

    const koreanDocxPath = path.join(tmpDir, "한글_저장_테스트.docx");
    const editable = esmRwml.openPath(KITCHEN_SINK_DOCX);
    editable.setCoreProperty("title", "한글 경로 제목");
    editable.savePath(koreanDocxPath);
    const reopened = esmRwml.openPath(koreanDocxPath);
    assert.equal(JSON.parse(reopened.reportJson()).core_properties.title, "한글 경로 제목");
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test("Korean CP949 .doc fixture when parity directory is available", (t) => {
  const dir = fixtureDir();
  if (!dir) {
    t.skip("RWML_NODE_PARITY_DIR not set");
    return;
  }
  const cp949Path = path.join(dir, "korean-cp949.doc");
  if (!fs.existsSync(cp949Path)) {
    t.skip("korean-cp949.doc not found");
    return;
  }
  const doc = esmRwml.openPath(cp949Path);
  assert.equal(doc.format, "doc");
  assert.equal(doc.text(), "한글 문서 테스트");
  assert.equal(JSON.parse(doc.modelJson()).meta.codepage, 949);
});

test("package-preserving .docx edits keep untouched parts byte-identical", () => {
  const origBytes = fs.readFileSync(HAVING_IMAGES_DOCX);
  const origHashes = zipPartHashes(origBytes);

  const doc = esmRwml.open(origBytes);
  const cap = JSON.parse(doc.editCapabilityJson());
  assert.equal(cap.package_preserving, true);
  assert.deepEqual(cap.read_only_reasons, []);

  doc.setCoreProperty("title", "Preserved Media Title");
  const saved = doc.save();
  assert.ok(Buffer.isBuffer(saved));
  const savedHashes = zipPartHashes(saved);

  const mediaParts = [...origHashes.keys()].filter((p) => p.startsWith("word/media/"));
  assert.ok(mediaParts.length > 0);
  for (const part of mediaParts) {
    assert.equal(savedHashes.get(part), origHashes.get(part), `media part changed: ${part}`);
  }
  for (const part of [
    "word/document.xml",
    "word/styles.xml",
    "word/theme/theme1.xml",
    "word/settings.xml",
  ]) {
    if (origHashes.has(part)) {
      assert.equal(savedHashes.get(part), origHashes.get(part));
    }
  }

  const reopened = esmRwml.open(saved);
  assert.equal(JSON.parse(reopened.reportJson()).core_properties.title, "Preserved Media Title");

  // Editable paragraphs + setBodyParagraphText + savePath byte equality
  const ksBytes = fs.readFileSync(KITCHEN_SINK_DOCX);
  const ksOrigHashes = zipPartHashes(ksBytes);
  const ksDoc = esmRwml.open(ksBytes);
  const paragraphs = ksDoc.inspectEditableParagraphs();
  assert.ok(Array.isArray(paragraphs) && paragraphs.length > 0);
  assert.equal(typeof paragraphs[0].index, "number");
  assert.equal(typeof paragraphs[0].text, "string");

  ksDoc.setBodyParagraphText(paragraphs[0].index, "Updated first paragraph");
  const ksSaved = ksDoc.save();
  const ksSavedHashes = zipPartHashes(ksSaved);
  for (const [part, digest] of ksOrigHashes.entries()) {
    if (part === "word/document.xml" || part === "[Content_Types].xml") {
      continue;
    }
    assert.equal(ksSavedHashes.get(part), digest, `untouched part changed: ${part}`);
  }
  assert.ok(esmRwml.open(ksSaved).text().includes("Updated first paragraph"));

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rwml-node-save-"));
  try {
    const outPath = path.join(tmpDir, "saved.docx");
    ksDoc.savePath(outPath);
    assert.deepEqual(fs.readFileSync(outPath), ksSaved);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test("applyEditOperations atomic rollback, native edits, and substring/table edits", () => {
  const dir = fixtureDir();
  const koreanDocxPath = dir ? path.join(dir, "korean.docx") : null;
  const raw =
    koreanDocxPath && fs.existsSync(koreanDocxPath)
      ? fs.readFileSync(koreanDocxPath)
      : fs.readFileSync(KITCHEN_SINK_DOCX);

  const doc = esmRwml.open(raw);
  const beforeText = doc.text();

  // Multi-op batch with failing second operation must roll back atomically (native & wasm paths).
  const badNativeOps = JSON.stringify([
    { op: "set_core_property", property: "title", value: "Should Roll Back Native" },
    { op: "remove_body_block", block_index: 999999 },
  ]);
  assertRwmlError(() => doc.applyEditOperations(badNativeOps), "edit_rejected");
  assert.equal(doc.text(), beforeText);
  assert.notEqual(
    JSON.parse(doc.reportJson()).core_properties.title,
    "Should Roll Back Native"
  );

  const badWasmOps = JSON.stringify([
    { op: "set_core_property", property: "title", value: "Should Roll Back Wasm" },
    { op: "set_paragraph_text", index: 999999, text: "Out of range" },
  ]);
  assertRwmlError(() => doc.applyEditOperations(badWasmOps), "edit_rejected");
  assert.equal(doc.text(), beforeText);
  assert.notEqual(
    JSON.parse(doc.reportJson()).core_properties.title,
    "Should Roll Back Wasm"
  );

  const goodOps = JSON.stringify([
    { op: "set_core_property", property: "title", value: "Committed Batch" },
  ]);
  const editedParts = doc.applyEditOperations(goodOps);
  assert.ok(Array.isArray(editedParts));
  assert.ok(editedParts.some((p) => p.includes("core.xml")));
  assert.equal(JSON.parse(doc.reportJson()).core_properties.title, "Committed Batch");

  if (koreanDocxPath && fs.existsSync(koreanDocxPath)) {
    const kdoc = esmRwml.open(fs.readFileSync(koreanDocxPath));
    assert.equal(kdoc.replaceBodySubstring("Draft", "Final"), 1);
    assert.ok(kdoc.text().includes("Editable line: Final"));
    assert.equal(kdoc.replaceBodyText("한글 문서 테스트", "수정된 한글"), 1);
    assert.ok(kdoc.text().includes("수정된 한글"));
    kdoc.setTableCellText(0, 1, 1, "Approved");
    assert.ok(kdoc.text().includes("Approved"));
  }
});

test("all 8 edit/save methods fail closed on read-only .doc and .rtf without clobbering existing files", () => {
  const legacyDoc = esmRwml.openPath(NESTED_TABLES_DOC);
  const rtfDoc = esmRwml.open(KOREAN_RTF);

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rwml-node-ro-"));
  try {
    const sentinel = Buffer.from("EXISTING-FILE-MUST-REMAIN-UNTOUCHED", "utf8");
    const existingPath = path.join(tmpDir, "existing.docx");
    const newPath = path.join(tmpDir, "must-not-be-created.docx");
    fs.writeFileSync(existingPath, sentinel);

    for (const [roDoc, expectedReason] of [
      [legacyDoc, "legacy_doc"],
      [rtfDoc, "rtf"],
    ]) {
      const cap = JSON.parse(roDoc.editCapabilityJson());
      assert.equal(cap.package_preserving, false);
      assert.ok(cap.read_only_reasons.includes(expectedReason));
      assert.deepEqual(roDoc.inspectEditableParagraphs(), []);

      const calls = [
        () => roDoc.replaceBodyText("a", "b"),
        () => roDoc.replaceBodySubstring("a", "b"),
        () => roDoc.replaceBodySubstring("", "x"),
        () => roDoc.setBodyParagraphText(0, "x"),
        () => roDoc.setTableCellText(0, 0, 0, "x"),
        () => roDoc.setCoreProperty("title", "x"),
        () => roDoc.setCoreProperty("nonexistent_prop", "x"),
        () =>
          roDoc.applyEditOperations(
            JSON.stringify([{ op: "set_core_property", property: "title", value: "x" }])
          ),
        () => roDoc.save(),
        () => roDoc.savePath(existingPath),
        () => roDoc.savePath(newPath),
      ];
      for (const call of calls) {
        assertRwmlError(call, "read_only_document");
      }
      assert.deepEqual(fs.readFileSync(existingPath), sentinel);
      assert.equal(fs.existsSync(newPath), false);
    }
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test("malformed, encrypted, limit, option boundary, and I/O errors", () => {
  for (const bad of [
    Buffer.alloc(0),
    Buffer.from("not a word document"),
    Buffer.from("PK\x03\x04corruptzip"),
  ]) {
    assertRwmlError(() => esmRwml.open(bad), "malformed_document");
  }

  // Wrong input types (including forged Symbol.toStringTag and non-Uint8Array TypedArrays)
  assert.throws(() => esmRwml.open("not bytes"), TypeError);
  assert.throws(() => esmRwml.open(null), TypeError);
  assert.throws(() => esmRwml.open({ [Symbol.toStringTag]: "Uint8Array" }), TypeError);
  assert.throws(() => esmRwml.open(new Uint8ClampedArray(8)), TypeError);
  assert.throws(() => esmRwml.open(new Int8Array(8)), TypeError);
  assert.throws(() => esmRwml.open(new ArrayBuffer(8)), TypeError);
  assert.throws(() => esmRwml.extractText(123), TypeError);
  assert.throws(() => esmRwml.extractText({ [Symbol.toStringTag]: "Uint8Array" }), TypeError);
  assert.throws(() => esmRwml.openPath(123), TypeError);

  const raw = fs.readFileSync(COMMENTS_DOCX);

  // Cross-realm Uint8Array (via node:vm) must be accepted cleanly
  const crossRealmU8 = vm.runInNewContext("new Uint8Array(src)", { src: raw });
  assert.equal(esmRwml.open(crossRealmU8).format, "docx");
  assert.equal(esmRwml.extractText(crossRealmU8), esmRwml.extractText(raw));

  // OpenOptions boundary validation (negative, NaN, Infinity, non-integer, unsafe integer)
  for (const badVal of [-1, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY, 1.5, 1e20]) {
    assert.throws(() => esmRwml.open(raw, { maxInputBytes: badVal }), RangeError);
    assert.throws(() => esmRwml.open(raw, { maxDecompressedBytes: badVal }), RangeError);
    assert.throws(() => esmRwml.open(raw, { maxTextBytes: badVal }), RangeError);
    assert.throws(() => esmRwml.open(raw, { maxPages: badVal }), RangeError);
  }
  assert.throws(() => esmRwml.open(raw, { maxInputBytes: "16" }), TypeError);
  assert.throws(() => esmRwml.open(raw, "bad"), TypeError);

  // Missing file I/O error
  const ioErr = assertRwmlError(
    () => esmRwml.openPath("nonexistent-rwml-node-test-999999.docx"),
    "io_error"
  );
  assert.ok(ioErr.details && ioErr.details.location === "io");

  // Input size limit on Buffer, Uint8Array, subarray, openPath (pre-read metadata check)
  const u8 = new Uint8Array(raw);
  for (const input of [raw, u8, u8.subarray(0)]) {
    assertRwmlError(() => esmRwml.open(input, { maxInputBytes: 16 }), "limit_exceeded");
    assertRwmlError(() => esmRwml.extractText(input, { maxInputBytes: 16 }), "limit_exceeded");
    assertRwmlError(() => esmRwml.toPdf(input, { maxInputBytes: 16 }), "limit_exceeded");
  }
  assertRwmlError(() => esmRwml.openPath(COMMENTS_DOCX, { maxInputBytes: 16 }), "limit_exceeded");

  // Oversize file pre-check via openPath: verify large file is rejected before full read
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "rwml-node-bigpath-"));
  try {
    const bigPath = path.join(tmpDir, "oversize.bin");
    const fd = fs.openSync(bigPath, "w");
    fs.ftruncateSync(fd, 8 * 1024 * 1024);
    fs.closeSync(fd);
    const err = assertRwmlError(
      () => esmRwml.openPath(bigPath, { maxInputBytes: 1024 }),
      "limit_exceeded"
    );
    assert.equal(err.details?.limit, 1024);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  // Decompressed and text limits
  assertRwmlError(() => esmRwml.open(raw, { maxDecompressedBytes: 32 }), "limit_exceeded");
  assertRwmlError(() => esmRwml.open(raw, { maxTextBytes: 4 }), "limit_exceeded");
  assertRwmlError(() => esmRwml.extractText(raw, { maxDecompressedBytes: 32 }), "limit_exceeded");
  assertRwmlError(() => esmRwml.extractText(raw, { maxTextBytes: 4 }), "limit_exceeded");

  // Encrypted .doc if parity fixture exists
  const dir = fixtureDir();
  if (dir && fs.existsSync(path.join(dir, "encrypted.doc"))) {
    const encErr = assertRwmlError(
      () => esmRwml.openPath(path.join(dir, "encrypted.doc")),
      "encrypted_document"
    );
    assert.ok(encErr.details);
  }

  // No indexable text in extractText
  const emptyRtf = Buffer.from("{\\rtf1\\ansi \\par}", "ascii");
  assertRwmlError(() => esmRwml.extractText(emptyRtf), "no_text");
});

test("render feature ON/OFF behavior", () => {
  const raw = fs.readFileSync(COMMENTS_DOCX);
  const doc = esmRwml.open(raw);

  if (esmRwml.hasRenderSupport()) {
    const pdfTop = esmRwml.toPdf(raw);
    const pdfDoc = doc.toPdf();
    assert.ok(Buffer.isBuffer(pdfTop));
    assert.ok(Buffer.isBuffer(pdfDoc));
    assert.equal(pdfTop.subarray(0, 5).toString("ascii"), "%PDF-");
    assert.equal(pdfDoc.subarray(0, 5).toString("ascii"), "%PDF-");
    assert.deepEqual(pdfTop, pdfDoc);

    const pdfKr = esmRwml.toPdf(KOREAN_RTF);
    assert.equal(pdfKr.subarray(0, 5).toString("ascii"), "%PDF-");

    const limitedDoc = esmRwml.open(raw, { maxPages: 0 });
    assertRwmlError(() => limitedDoc.toPdf(), "limit_exceeded");
    assertRwmlError(() => esmRwml.toPdf(raw, { maxPages: 0 }), "limit_exceeded");
    assertRwmlError(() => esmRwml.toPdf(raw, { maxDecompressedBytes: 32 }), "limit_exceeded");
    assertRwmlError(() => esmRwml.toPdf(raw, { maxTextBytes: 4 }), "limit_exceeded");
  } else {
    assertRwmlError(() => esmRwml.toPdf(raw), "unsupported_feature");
    assertRwmlError(() => doc.toPdf(), "unsupported_feature");
  }
});

test("large >17 MiB .docx native edits succeed with identical media while wasm ops fail closed", () => {
  const baseEntries = readZipEntries(fs.readFileSync(KITCHEN_SINK_DOCX));
  // Deterministic pseudo-random incompressible payload > 17 MiB
  const payloadLen = 17 * 1024 * 1024 + 65536;
  const payload = Buffer.allocUnsafe(payloadLen);
  let state = 333 >>> 0;
  for (let i = 0; i < payloadLen; i += 4) {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    payload.writeUInt32LE(state, i);
  }
  const payloadSha = crypto.createHash("sha256").update(payload).digest("hex");

  const items = [];
  for (const [name, data] of baseEntries.entries()) {
    items.push({ name, data });
  }
  items.push({ name: "word/media/large_payload.bin", data: payload, store: true });
  const bigBytes = writeZipEntries(items);
  assert.ok(bigBytes.length > 17 * 1024 * 1024);

  const doc = esmRwml.open(bigBytes);
  assert.equal(doc.format, "docx");

  // Native EditSession operations must succeed with zero 16 MiB cap.
  doc.setCoreProperty("title", "BigDoc Native Title");
  const editedParts = doc.applyEditOperations(
    JSON.stringify([
      { op: "set_core_property", property: "subject", value: "BigDoc Subject" },
    ])
  );
  assert.ok(editedParts.some((p) => p.includes("core.xml")));

  const saved = doc.save();
  assert.ok(saved.length > 17 * 1024 * 1024);
  const savedHashes = zipPartHashes(saved);
  assert.equal(savedHashes.get("word/media/large_payload.bin"), payloadSha);

  const reopened = esmRwml.open(saved);
  const props = JSON.parse(reopened.reportJson()).core_properties;
  assert.equal(props.title, "BigDoc Native Title");
  assert.equal(props.subject, "BigDoc Subject");

  // rwml 0.3.0 wasm-delegated op must fail closed without mutating state.
  assertRwmlError(() => reopened.setBodyParagraphText(0, "Reject >16 MiB"), "limit_exceeded");
  assert.equal(
    JSON.parse(reopened.reportJson()).core_properties.title,
    "BigDoc Native Title"
  );
});

test("streaming modelJson handles 10,000 runs and fails closed rapidly on 200,000 runs without DOM blowup", () => {
  const baseEntries = readZipEntries(fs.readFileSync(KITCHEN_SINK_DOCX));

  function buildManyRunsDocx(runCount) {
    const runsXml = "<w:r><w:t>a</w:t></w:r>".repeat(runCount);
    const docXml = Buffer.from(
      '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' +
        '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">' +
        `<w:body><w:p>${runsXml}</w:p></w:body></w:document>`,
      "utf8"
    );
    const items = [];
    for (const [name, data] of baseEntries.entries()) {
      items.push({ name, data: name === "word/document.xml" ? docXml : data });
    }
    return writeZipEntries(items);
  }

  // 10,000 runs fits within 16 MiB and parses cleanly.
  const doc10k = esmRwml.open(buildManyRunsDocx(10_000));
  const parsed10k = JSON.parse(doc10k.modelJson());
  assert.equal(parsed10k.schema_version, 1);
  assert.equal(parsed10k.blocks[0].runs.length, 10_000);
  assert.equal(parsed10k.blocks[0].text.length, 10_000);

  // 200,000 runs (~54 MiB JSON) fits under DEFAULT_MAX_EXPORT_BYTES (256 MiB);
  // streaming BoundedJsonWriter serializes directly without building an
  // intermediate Value DOM, keeping wall time and RSS tightly bounded.
  const doc200k = esmRwml.open(buildManyRunsDocx(200_000), {
    maxDecompressedBytes: 64 * 1024 * 1024,
  });
  const startMs = Date.now();
  const rssBefore = process.memoryUsage().rss;
  const json200k = doc200k.modelJson();
  const elapsedMs = Date.now() - startMs;
  const rssAfter = process.memoryUsage().rss;
  const rssGrowthMb = (rssAfter - rssBefore) / (1024 * 1024);
  assert.ok(json200k.startsWith('{"schema_version":1,'));
  assert.ok(json200k.endsWith("}"));
  assert.ok(json200k.length > 40 * 1024 * 1024 && json200k.length <= 256 * 1024 * 1024);
  assert.ok(elapsedMs < 15_000, `200k-run modelJson took too long: ${elapsedMs}ms`);
  assert.ok(
    rssGrowthMb < 384,
    `200k-run modelJson RSS grew excessively (DOM amplification?): ${rssGrowthMb.toFixed(1)} MiB`
  );
});
