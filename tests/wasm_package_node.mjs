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
for (const name of ["korean-cp949.doc", "korean.docx", "korean-cp949.rtf"]) {
  const bytes = new Uint8Array(await readFile(join(fixturePath, name)));
  for (const [api, suffix] of [["extractText", "txt"], ["toMarkdown", "md"], ["toHtml", "html"], ["reportJson", "report.json"]]) {
    const actual = rwml[api](bytes);
    const expected = await readFile(join(fixturePath, `${name}.${suffix}`), "utf8");
    assert.equal(actual, expected, `${name}: ${api} matches native Rust`);
  }
  assert.equal(rwml.extractText(bytes), "한글 문서 테스트");
}
const deepRtf = new TextEncoder().encode(`{\\rtf1${"{".repeat(512)}x${"}".repeat(513)}`);
const goodRtf = new Uint8Array(await readFile(join(fixturePath, "korean-cp949.rtf")));
for (const operation of [rwml.extractText, rwml.toMarkdown, rwml.toHtml, rwml.reportJson]) {
  assert.throws(
    () => operation(deepRtf),
    (error) => error instanceof Error && error.name === "RwmlError" && error.kind === "rtf" && error.location === "document",
    "RTF nesting overflow produces structured rtf error",
  );
  assert.equal(rwml.extractText(goodRtf), "한글 문서 테스트", "RTF error leaves WASM module reusable");
}
for (const operation of [rwml.extractText, rwml.toMarkdown, rwml.toHtml, rwml.reportJson]) {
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
const good = new Uint8Array(await readFile(join(fixturePath, "korean.docx")));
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
console.log("wasm_package_node: DOC cp949 + DOCX; four native-matched APIs; CJS/ESM; structured errors and exact/over input limit passed");
