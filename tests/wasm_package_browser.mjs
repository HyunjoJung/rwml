// Exercise the installed package's web entry in a real Chromium page.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile, readdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { extname, isAbsolute, relative, resolve } from "node:path";

const [packageArg, fixturesArg, toolsArg] = process.argv.slice(2);
if (!packageArg || !fixturesArg || !toolsArg) {
  throw new Error("usage: node tests/wasm_package_browser.mjs <package> <fixtures> <devtools>");
}
const packageRoot = resolve(packageArg), fixtureRoot = resolve(fixturesArg);
const requireTools = createRequire(resolve(toolsArg, "package.json"));
const { chromium } = requireTools("playwright");
const hostile = createRequire(import.meta.url)("./wasm_deep_nesting.cjs");
const fixtures = (await readdir(fixtureRoot)).filter((name) => /\.(doc|docx|rtf)$/.test(name)).sort();
assert.ok(fixtures.some((name) => name.endsWith(".doc")));
assert.ok(fixtures.some((name) => name.endsWith(".docx")));
assert.ok(fixtures.some((name) => name.endsWith(".rtf")));
const server = createServer(async (request, response) => {
  try {
    const pathname = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
    if (pathname === "/") {
      response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
      response.end("<!doctype html><meta charset=utf-8><title>rwml-wasm package test</title>");
      return;
    }
    if (pathname.startsWith("/hostile/")) {
      const [, , group, index] = pathname.split("/");
      response.writeHead(200, { "Content-Type": "application/octet-stream" });
      response.end(hostile[group][Number(index)][1]);
      return;
    }
    const root = pathname.startsWith("/package/") ? packageRoot
      : pathname.startsWith("/fixtures/") ? fixtureRoot : null;
    if (!root) { response.writeHead(404).end(); return; }
    const prefix = root === packageRoot ? "/package/" : "/fixtures/";
    const path = resolve(root, pathname.slice(prefix.length));
    const nested = relative(root, path);
    if (nested.startsWith("..") || isAbsolute(nested)) { response.writeHead(403).end(); return; }
    const mime = { ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" }[extname(path)] || "application/octet-stream";
    const payload = await readFile(path);
    response.writeHead(200, { "Content-Type": mime, "Cache-Control": "no-store" });
    response.end(payload);
  } catch { response.writeHead(404).end(); }
});
await new Promise((accept, reject) => { server.once("error", reject); server.listen(0, "127.0.0.1", accept); });
let browser;
try {
  browser = await chromium.launch({ headless: true });
  const page = await browser.newPage();
  const pageErrors = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const result = await page.evaluate(async ({ files, rejected, accepted, partial }) => {
    const wasm = await import("/package/web/rwml_wasm.js");
    await wasm.default();
    const limit = wasm.maxInputBytes();
    if (limit !== 32 * 1024 * 1024) throw new Error("Unexpected synchronous input limit");
    const exportLimit = wasm.maxExportOutputBytes();
    if (exportLimit !== 16 * 1024 * 1024) throw new Error("Unexpected synchronous export output limit");
    if (wasm.maxEditOperationsJsonBytes() !== 1024 * 1024) throw new Error("Unexpected edit JSON limit");
    if (wasm.maxEditOperations() !== 1000) throw new Error("Unexpected edit operation count limit");
    const cases = [];
    for (const name of files) {
      const bytes = new Uint8Array(await (await fetch(`/fixtures/${encodeURIComponent(name)}`)).arrayBuffer());
      for (const [fn, suffix] of [["extractText", ".txt"], ["toMarkdown", ".md"], ["toHtml", ".html"], ["reportJson", ".report.json"]]) {
        const response = await fetch(`/fixtures/${encodeURIComponent(name + suffix)}`);
        if (!response.ok) throw new Error(`Missing expected ${name + suffix}`);
        if (wasm[fn](bytes) !== await response.text()) throw new Error(`${name}: ${fn} differs from native output`);
      }
      // Verify toDocx conversion and reopen in browser
      const converted = wasm.toDocx(bytes);
      if (!(converted instanceof Uint8Array) || converted.length < 4 || converted[0] !== 0x50 || converted[1] !== 0x4b) {
        throw new Error(`${name}: toDocx returned invalid ZIP/DOCX bytes`);
      }
      const convertedReport = JSON.parse(wasm.reportJson(converted));
      if (convertedReport.format !== "docx" || !convertedReport.edit.package_preserving) {
        throw new Error(`${name}: converted DOCX is not editable`);
      }
      if (wasm.extractText(converted) !== "한글 문서 테스트") {
        throw new Error(`${name}: converted DOCX text mismatch`);
      }
      const format = JSON.parse(wasm.reportJson(bytes)).format;
      if (format === "docx") {
        const edited = wasm.editDocx(bytes, JSON.stringify([
          { op: "set_paragraph_text", index: 0, text: "브라우저 편집 성공" },
          { op: "set_core_property", property: "title", value: "브라우저 제목" },
        ]));
        if (!(edited.bytes instanceof Uint8Array) || !edited.editedParts.includes("word/document.xml") || !edited.editedParts.includes("docProps/core.xml")) {
          throw new Error(`${name}: editDocx missing editedParts`);
        }
        const editedReport = JSON.parse(edited.reportJson);
        if (!editedReport.edited_parts.includes("word/document.xml") || editedReport.core_properties.title !== "브라우저 제목") {
          throw new Error(`${name}: editDocx reportJson mismatch`);
        }
        if (wasm.extractText(edited.bytes) !== "브라우저 편집 성공") {
          throw new Error(`${name}: reopened edited DOCX text mismatch`);
        }
        for (const [badOps, expectedKind] of [
          [null, "input_type"],
          [123, "input_type"],
          ["a".repeat(wasm.maxEditOperationsJsonBytes() + 1), "input_too_large"],
          ["한".repeat(400_000), "input_too_large"],
          ["{bad}", "invalid_edit_operations"],
        ]) {
          let err;
          try { wasm.editDocx(bytes, badOps); } catch (caught) { err = caught; }
          if (err?.name !== "RwmlError" || err.kind !== expectedKind || err.location !== "input") {
            throw new Error(`${name}: editDocx badOps expected ${expectedKind}, got ${err}`);
          }
        }
      } else {
        let editError;
        try { wasm.editDocx(bytes, "[]"); } catch (caught) { editError = caught; }
        if (editError?.name !== "RwmlError" || editError.kind !== "read_only_document" || editError.location !== "document") {
          throw new Error(`${name}: expected read_only_document error, got ${editError}`);
        }
      }
      cases.push({ name, format });
    }
    const failures = [];
    for (const fn of ["extractText", "toMarkdown", "toHtml", "reportJson", "toDocx", "inspectEditableParagraphs"]) {
      for (const [input, expectedKind, expectedLocation] of [
        [new Uint8Array([1, 2, 3]), "not_ole2", "container"],
        [new Uint8Array(limit + 1), "input_too_large", "input"],
        ...[null, "text", [1, 2, 3], new ArrayBuffer(3)].map((value) => [value, "input_type", "input"]),
      ]) {
        try { wasm[fn](input); throw new Error(`${fn} accepted invalid input`); }
        catch (error) {
          if (!(error instanceof Error) || error.name !== "RwmlError" || error.kind !== expectedKind
              || error.location !== expectedLocation || error.cause !== null) {
            throw new Error(`${fn}: unexpected structured error ${error}`);
          }
          failures.push({ function: fn, kind: error.kind });
        }
      }
    }
    const first = new Uint8Array(await (await fetch(`/fixtures/${encodeURIComponent(files[0])}`)).arrayBuffer());
    if (!wasm.extractText(first).length) throw new Error("Module did not recover after rejected input");
    const deepRtf = new TextEncoder().encode(`{\\rtf1${"{".repeat(512)}x${"}".repeat(513)}`);
    for (const fn of ["extractText", "toMarkdown", "toHtml", "reportJson", "toDocx", "inspectEditableParagraphs"]) {
      let error;
      try { wasm[fn](deepRtf); } catch (caught) { error = caught; }
      if (error?.name !== "RwmlError" || error.kind !== "rtf" || error.location !== "document") {
        throw new Error(`hostile rtf: ${fn}: unexpected result ${error}`);
      }
      if (!wasm.extractText(first).length) throw new Error("Module did not recover after rejected RTF");
    }
    // A trap here would break every later call: re-running init() cannot recover the module.
    const load = async (path) => new Uint8Array(await (await fetch(path)).arrayBuffer());
    const expected = wasm.extractText(first);
    for (const [index, [label, cause]] of rejected.entries()) {
      const bytes = await load(`/hostile/rejected/${index}`);
      for (const fn of ["extractText", "toMarkdown", "toHtml", "reportJson"]) {
        let error;
        try { wasm[fn](bytes); } catch (caught) { error = caught; }
        if (error?.name !== "RwmlError" || error.kind !== "docx" || error.cause !== cause) {
          throw new Error(`${label}: ${fn}: unexpected result ${error}`);
        }
        if (wasm.extractText(first) !== expected) throw new Error(`${label}: module did not recover`);
      }
    }
    for (const [index, label] of accepted.entries()) {
      if (wasm.extractText(await load(`/hostile/accepted/${index}`)) !== "deep") throw new Error(`${label}: text lost`);
    }
    for (const [index, [label, missing]] of partial.entries()) {
      const bytes = await load(`/hostile/partial/${index}`);
      if (wasm.extractText(bytes).trim() !== "after") throw new Error(`${label}: text lost`);
      const { warnings } = JSON.parse(wasm.reportJson(bytes));
      if (!warnings.some((warning) => Object.keys(missing).every((key) => warning[key] === missing[key]))) {
        throw new Error(`${label}: silent loss`);
      }
      if (wasm.extractText(first) !== expected) throw new Error(`${label}: module did not recover`);
    }
    return { cases, failures, maxInputBytes: limit, maxExportOutputBytes: exportLimit, hostileDocuments: rejected.length + accepted.length + partial.length };
  }, { files: fixtures, rejected: hostile.rejected.map(([label, , cause]) => [label, cause]),
    accepted: hostile.accepted.map(([label]) => label), partial: hostile.partial.map(([label, , missing]) => [label, missing]) });
  assert.deepEqual(pageErrors, []);
  assert.equal(result.cases.length, fixtures.length);
  assert.equal(result.failures.length, 36);
  console.log(JSON.stringify({ browser: browser.version(), ...result }));
} finally {
  await browser?.close();
  await new Promise((accept) => server.close(accept));
}
