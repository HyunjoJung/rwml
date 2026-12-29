import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { resolve, join } from "node:path";
import { pathToFileURL } from "node:url";

const [packagePath, fixturePath] = process.argv.slice(2);
assert.ok(packagePath && fixturePath, "Usage: node tests/wasm_package_node.mjs package-directory fixture-directory");
const directory = resolve(packagePath);
const require = createRequire(pathToFileURL(join(directory, "package.json")));
const rwml = require(directory);
assert.equal(rwml.maxInputBytes(), 32 * 1024 * 1024);
assert.equal(rwml.maxExportOutputBytes(), 16 * 1024 * 1024);
assert.equal(rwml.maxEditOperationsJsonBytes(), 1024 * 1024);
assert.equal(rwml.maxEditOperations(), 1000);
for (const name of ["korean-cp949.doc", "korean.docx", "korean-cp949.rtf"]) {
  const bytes = new Uint8Array(await readFile(join(fixturePath, name)));
  for (const [api, suffix] of [["extractText", "txt"], ["toMarkdown", "md"], ["toHtml", "html"], ["reportJson", "report.json"]]) {
    const actual = rwml[api](bytes);
    const expected = await readFile(join(fixturePath, `${name}.${suffix}`), "utf8");
    assert.equal(actual, expected, `${name}: ${api} matches native Rust`);
  }
  assert.equal(rwml.extractText(bytes), "한글 문서 테스트");

  // toDocx conversion and reopen check for all three formats (.doc, .docx, .rtf)
  const converted = rwml.toDocx(bytes);
  assert.ok(converted instanceof Uint8Array && converted.length > 0, `${name}: toDocx returned non-empty Uint8Array`);
  assert.deepEqual(Array.from(converted.subarray(0, 4)), [0x50, 0x4b, 0x03, 0x04], `${name}: toDocx output is a ZIP/.docx`);
  const convertedReport = JSON.parse(rwml.reportJson(converted));
  assert.equal(convertedReport.format, "docx", `${name}: converted document reopens as docx`);
  assert.equal(convertedReport.edit.package_preserving, true, `${name}: converted docx is package-preserving editable`);
  assert.equal(rwml.extractText(converted), "한글 문서 테스트", `${name}: converted docx preserves Korean text`);
}

// Package-preserving editDocx on editable .docx -> save -> reopen verification
const good = new Uint8Array(await readFile(join(fixturePath, "korean.docx")));
const inspected = JSON.parse(rwml.inspectEditableParagraphs(good));
assert.equal(inspected.package_preserving, true);
assert.equal(inspected.paragraphs.length, 1);
assert.equal(inspected.paragraphs[0].text, "한글 문서 테스트");
const edited = rwml.editDocx(
  good,
  JSON.stringify([
    { op: "set_paragraph_text", index: 0, text: "한글 편집 완료 테스트" },
    { op: "set_core_property", property: "title", value: "편집된 제목" },
    { op: "set_core_property", property: "creator", value: "테스터" },
  ]),
);
assert.ok(edited.bytes instanceof Uint8Array && edited.bytes.length > 0);
assert.ok(edited.editedParts.includes("word/document.xml"), `editedParts missing word/document.xml: ${edited.editedParts}`);
assert.ok(edited.editedParts.includes("docProps/core.xml"), `editedParts missing docProps/core.xml: ${edited.editedParts}`);
assert.equal(edited.appliedOperations, 3);
const editedReport = JSON.parse(edited.reportJson);
assert.ok(editedReport.edited_parts.includes("word/document.xml"));
assert.ok(editedReport.edited_parts.includes("docProps/core.xml"));
assert.equal(editedReport.core_properties.title, "편집된 제목");
assert.equal(editedReport.core_properties.creator, "테스터");
assert.equal(rwml.extractText(edited.bytes), "한글 편집 완료 테스트");
const reopenedReport = JSON.parse(rwml.reportJson(edited.bytes));
assert.equal(reopenedReport.core_properties.title, "편집된 제목");
assert.equal(reopenedReport.core_properties.creator, "테스터");

// Fail-closed structured error when editing read-only .doc or .rtf
const goodDoc = new Uint8Array(await readFile(join(fixturePath, "korean-cp949.doc")));
const goodRtf = new Uint8Array(await readFile(join(fixturePath, "korean-cp949.rtf")));
for (const [label, bytes, expectedReason] of [
  ["doc", goodDoc, "legacy_doc"],
  ["rtf", goodRtf, "rtf"],
]) {
  const info = JSON.parse(rwml.inspectEditableParagraphs(bytes));
  assert.equal(info.package_preserving, false, `${label}: read-only`);
  assert.ok(info.read_only_reasons.includes(expectedReason), `${label}: reason ${expectedReason}`);
  assert.throws(
    () => rwml.editDocx(bytes, "[]"),
    (error) => error instanceof Error && error.name === "RwmlError" && error.kind === "read_only_document" && error.location === "document",
    `${label}: editDocx rejects read-only input with structured read_only_document error`,
  );
}
assert.throws(
  () => rwml.editDocx(good, "{not-an-array}"),
  (error) => error instanceof Error && error.name === "RwmlError" && error.kind === "invalid_edit_operations" && error.location === "input",
  "editDocx rejects malformed operations JSON",
);
assert.throws(
  () => rwml.editDocx(good, null),
  (error) => error instanceof Error && error.name === "RwmlError" && error.kind === "input_type" && error.location === "input",
  "editDocx rejects non-string operations JSON",
);
assert.throws(
  () => rwml.editDocx(good, "a".repeat(rwml.maxEditOperationsJsonBytes() + 1)),
  (error) => error instanceof Error && error.name === "RwmlError" && error.kind === "input_too_large" && error.location === "input",
  "editDocx rejects oversized UTF-16 operations JSON before WASM copy",
);
assert.throws(
  () => rwml.editDocx(good, "한".repeat(400_000)),
  (error) => error instanceof Error && error.name === "RwmlError" && error.kind === "input_too_large" && error.location === "input",
  "editDocx rejects oversized UTF-8 multi-byte operations JSON",
);

const deepRtf = new TextEncoder().encode(`{\\rtf1${"{".repeat(512)}x${"}".repeat(513)}`);
for (const operation of [rwml.extractText, rwml.toMarkdown, rwml.toHtml, rwml.reportJson, rwml.toDocx, rwml.inspectEditableParagraphs]) {
  assert.throws(
    () => operation(deepRtf),
    (error) => error instanceof Error && error.name === "RwmlError" && error.kind === "rtf" && error.location === "document",
    "RTF nesting overflow produces structured rtf error",
  );
  assert.equal(rwml.extractText(goodRtf), "한글 문서 테스트", "RTF error leaves WASM module reusable");
}
for (const operation of [rwml.extractText, rwml.toMarkdown, rwml.toHtml, rwml.reportJson, rwml.toDocx, rwml.inspectEditableParagraphs]) {
  for (const invalid of [null, "text", [1, 2, 3], new ArrayBuffer(3)]) {
    assert.throws(() => operation(invalid), (error) => error.kind === "input_type");
  }
  for (const [bytes, kind] of [[Uint8Array.of(1, 2, 3), "not_ole2"],
    [new Uint8Array(rwml.maxInputBytes()), "not_ole2"],
    [new Uint8Array(rwml.maxInputBytes() + 1), "input_too_large"]]) {
    assert.throws(() => operation(bytes), (error) => error instanceof Error && error.name === "RwmlError"
      && error.kind === kind && typeof error.location === "string" && error.cause === null);
  }
}
const hostile = createRequire(import.meta.url)("./wasm_deep_nesting.cjs");
for (const operation of [rwml.extractText, rwml.toMarkdown, rwml.toHtml, rwml.reportJson]) {
  for (const [label, bytes, cause] of hostile.rejected) {
    assert.throws(() => operation(bytes), (error) => error.name === "RwmlError" && error.kind === "docx"
      && error.location === "document" && error.cause === cause, label);
    assert.equal(rwml.extractText(good), "한글 문서 테스트", `${label}: later documents still read`);
  }
}
for (const [label, bytes] of hostile.accepted) assert.equal(rwml.extractText(bytes), "deep", label);
for (const [label, bytes, expected] of hostile.partial) {
  assert.equal(rwml.extractText(bytes).trim(), "after", label);
  const { warnings } = JSON.parse(rwml.reportJson(bytes));
  assert.deepEqual(warnings.find(({ kind }) => kind === expected.kind), expected, label);
  assert.equal(rwml.extractText(good), "한글 문서 테스트", `${label}: later documents still read`);
}
const esm = await import(pathToFileURL(join(directory, "node/rwml_wasm.js")));
assert.equal(esm.extractText, rwml.extractText);
assert.equal(esm.maxExportOutputBytes, rwml.maxExportOutputBytes);
assert.equal(esm.toDocx, rwml.toDocx);
assert.equal(esm.inspectEditableParagraphs, rwml.inspectEditableParagraphs);
assert.equal(esm.editDocx, rwml.editDocx);
console.log("wasm_package_node: DOC cp949 + DOCX + RTF; read + toDocx + package-preserving editDocx; CJS/ESM; structured errors passed");
