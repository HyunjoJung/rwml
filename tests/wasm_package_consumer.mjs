// Verify npm export conditions and generated declarations in a clean consumer.
import assert from "node:assert/strict";
import { mkdtemp, readFile, readdir, rm, symlink, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import { relative, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";

const [consumerArg, toolsArg, inventoryArg] = process.argv.slice(2);
if (!consumerArg || !toolsArg || !inventoryArg) throw new Error("usage: node tests/wasm_package_consumer.mjs <consumer> <devtools> <build-inventory>");
const consumer = resolve(consumerArg), tools = createRequire(resolve(toolsArg, "package.json"));
const packageRoot = resolve(consumer, "node_modules/rwml-wasm");
const inventory = JSON.parse(await readFile(resolve(inventoryArg), "utf8"));
const installed = [];
async function inspect(directory) {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const path = resolve(directory, entry.name);
    if (entry.isDirectory()) await inspect(path);
    else {
      assert.ok(entry.isFile(), "Package must contain only regular files and directories");
      const bytes = await readFile(path);
      installed.push({ path: relative(packageRoot, path).replaceAll("\\", "/"), bytes: bytes.length,
        sha256: createHash("sha256").update(bytes).digest("hex") });
    }
  }
}
await inspect(packageRoot);
const byPath = (a, b) => a.path.localeCompare(b.path);
assert.deepEqual(installed.sort(byPath), [...inventory.files].sort(byPath), "Packed installation differs from build inventory");
const requireConsumer = createRequire(resolve(consumer, "package.json"));
const wasm = requireConsumer("rwml-wasm");
assert.equal(wasm.maxInputBytes(), 32 * 1024 * 1024);
assert.equal(wasm.maxExportOutputBytes(), 16 * 1024 * 1024);
assert.equal(wasm.maxEditOperationsJsonBytes(), 1024 * 1024);
assert.equal(wasm.maxEditOperations(), 1000);
for (const name of [
  "extractText",
  "toMarkdown",
  "toHtml",
  "reportJson",
  "toDocx",
  "inspectEditableParagraphs",
  "editDocx",
  "maxInputBytes",
  "maxExportOutputBytes",
  "maxEditOperationsJsonBytes",
  "maxEditOperations",
]) assert.equal(typeof wasm[name], "function");
// This licensed real-producer fixture has three PNG parts occurring five times.
const imageFixture = new URL("../corpus/public/vendored/python-docx/having-images.docx", import.meta.url);
const markdown = wasm.toMarkdown(new Uint8Array(await readFile(imageFixture)));
const imageTargets = [...markdown.matchAll(/data:image\/png;base64,([A-Za-z0-9+/]+={0,2})/g)];
assert.equal(imageTargets.length, 5, "Installed WASM must retain all five embedded images");
assert.doesNotMatch(markdown, /!\[[^\]]*\]\(\s*\)/, "Image destinations must not be empty");
for (const [, encoded] of imageTargets) {
  const image = Buffer.from(encoded, "base64");
  assert.equal(image.toString("base64"), encoded, "Image target must contain canonical base64");
  assert.deepEqual(image.subarray(0, 8), Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), "PNG signature");
}
assert.ok(requireConsumer.resolve("rwml-wasm").replaceAll("\\", "/").endsWith("/node/rwml_wasm.js"));
assert.ok(requireConsumer.resolve("rwml-wasm/web").replaceAll("\\", "/").endsWith("/web/rwml_wasm.js"));
assert.ok(requireConsumer.resolve("rwml-wasm/web/rwml_wasm_bg.wasm").endsWith("rwml_wasm_bg.wasm"));
const scratchRoot = resolve(tmpdir());
const scratch = await mkdtemp(resolve(scratchRoot, "rwml-typecheck-"));
try {
  // Resolve the installed package by name without writing to its consumer tree.
  await symlink(resolve(consumer, "node_modules"), resolve(scratch, "node_modules"), process.platform === "win32" ? "junction" : "dir");
  const nodeSource = `import { extractText, toMarkdown, toHtml, reportJson, toDocx, inspectEditableParagraphs, editDocx, maxInputBytes, maxExportOutputBytes, maxEditOperationsJsonBytes, maxEditOperations, type RwmlErrorObject, type RwmlEditResult } from "rwml-wasm";
const data = new Uint8Array();
const results: string[] = [extractText(data), toMarkdown(data), toHtml(data), reportJson(data), inspectEditableParagraphs(data)];
const converted: Uint8Array = toDocx(data);
const edited: RwmlEditResult = editDocx(data, "[]");
const limit: number = maxInputBytes();
const exportLimit: number = maxExportOutputBytes();
const editJsonLimit: number = maxEditOperationsJsonBytes();
const editOpsLimit: number = maxEditOperations();
declare const failure: RwmlErrorObject;
const kind: string = failure.kind;
void [results, converted, edited.bytes, edited.editedParts, edited.reportJson, edited.appliedOperations, limit, exportLimit, editJsonLimit, editOpsLimit, kind];\n`;
  const browserSource = `import init, { extractText, toDocx, editDocx, maxExportOutputBytes, type RwmlErrorObject, type RwmlEditResult } from "rwml-wasm";
import initWeb, { toMarkdown, toHtml, reportJson, inspectEditableParagraphs, maxInputBytes, maxEditOperationsJsonBytes, maxEditOperations } from "rwml-wasm/web";
await init(); await initWeb();
const values: string[] = [extractText(new Uint8Array()), toMarkdown(new Uint8Array()), toHtml(new Uint8Array()), reportJson(new Uint8Array()), inspectEditableParagraphs(new Uint8Array())];
const converted: Uint8Array = toDocx(new Uint8Array());
const edited: RwmlEditResult = editDocx(new Uint8Array(), "[]");
const limit: number = maxInputBytes();
const exportLimit: number = maxExportOutputBytes();
const editJsonLimit: number = maxEditOperationsJsonBytes();
const editOpsLimit: number = maxEditOperations();
declare const failure: RwmlErrorObject;
void [values, converted, edited.bytes, limit, exportLimit, editJsonLimit, editOpsLimit, failure.location];\n`;
  for (const [name, source, options] of [
    ["node", nodeSource, { module: "NodeNext", moduleResolution: "NodeNext" }],
    ["browser", browserSource, { module: "ESNext", moduleResolution: "Bundler", customConditions: ["browser"] }],
  ]) {
    await writeFile(resolve(scratch, `${name}.mts`), source);
    const config = resolve(scratch, `${name}.json`);
    await writeFile(config, JSON.stringify({ compilerOptions: { ...options, target: "ES2022", lib: ["ES2022", "DOM"], strict: true, noEmit: true }, files: [`${name}.mts`] }));
    const checked = spawnSync(process.execPath, [tools.resolve("typescript/bin/tsc"), "--project", config], { cwd: consumer, encoding: "utf8", timeout: 60_000 });
    assert.equal(checked.status, 0, checked.stdout + checked.stderr + String(checked.error || ""));
  }
  const webEntry = resolve(scratch, "web-entry.mjs");
  await writeFile(webEntry, 'import init, { maxInputBytes, maxExportOutputBytes } from "rwml-wasm"; if (typeof init !== "function" || typeof maxInputBytes !== "function" || typeof maxExportOutputBytes !== "function") throw new Error("browser export condition not selected");\n');
  const checked = spawnSync(process.execPath, ["--conditions=browser", webEntry], { cwd: consumer, encoding: "utf8", timeout: 30_000 });
  assert.equal(checked.status, 0, checked.stdout + checked.stderr + String(checked.error || ""));
  const nodeEntry = resolve(scratch, "node-entry.mjs");
  await writeFile(nodeEntry, 'import { extractText, toMarkdown, toHtml, reportJson, toDocx, inspectEditableParagraphs, editDocx, maxInputBytes, maxExportOutputBytes, maxEditOperationsJsonBytes, maxEditOperations } from "rwml-wasm"; import { createRequire } from "node:module"; const common = createRequire(import.meta.url)("rwml-wasm"); for (const [name, value] of Object.entries({extractText, toMarkdown, toHtml, reportJson, toDocx, inspectEditableParagraphs, editDocx, maxInputBytes, maxExportOutputBytes, maxEditOperationsJsonBytes, maxEditOperations})) { if (common[name] !== value) throw new Error("ESM and CJS exports differ: " + name); }\n');
  const nodeChecked = spawnSync(process.execPath, [nodeEntry], { cwd: consumer, encoding: "utf8", timeout: 30_000 });
  assert.equal(nodeChecked.status, 0, nodeChecked.stdout + nodeChecked.stderr + String(nodeChecked.error || ""));
  const metadata = JSON.parse(await readFile(resolve(consumer, "node_modules/rwml-wasm/package.json"), "utf8"));
  assert.equal(metadata.name, "rwml-wasm");
  assert.deepEqual(metadata.dependencies || {}, {});
  assert.equal(metadata.name, inventory.package);
  assert.equal(metadata.version, inventory.version);
  console.log(JSON.stringify({ package: metadata.name, version: metadata.version, node: process.version, exactInstalledFiles: installed.length, embeddedPngOccurrences: imageTargets.length, nodeExports: true, browserExports: true, typescript: "NodeNext and browser Bundler declarations checked" }));
} finally {
  assert.equal(resolve(scratch, ".."), scratchRoot);
  await rm(scratch, { recursive: true, force: true });
}
