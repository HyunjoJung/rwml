// Native Rust parity tests for rwml-native across corpus/public and synthetic fixtures.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import * as rwml from "../index.mjs";
import { zipPartHashes } from "./_zip.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "..", "..", "..");
const HAVING_IMAGES_DOCX = path.join(
  REPO_ROOT,
  "corpus",
  "public",
  "vendored",
  "python-docx",
  "having-images.docx"
);

let fixtureDir = process.env.RWML_NODE_PARITY_DIR || "";
let ownedTempDir = null;

test.before(() => {
  if (fixtureDir && fs.existsSync(fixtureDir) && fs.statSync(fixtureDir).isDirectory()) {
    return;
  }
  ownedTempDir = fs.mkdtempSync(path.join(os.tmpdir(), "rwml-node-parity-"));
  fixtureDir = path.join(ownedTempDir, "fixtures");
  execFileSync(
    "cargo",
    [
      "run",
      "--manifest-path",
      path.join(REPO_ROOT, "bindings", "node", "Cargo.toml"),
      "--example",
      "parity-fixtures",
      "--locked",
      "--",
      fixtureDir,
    ],
    { cwd: REPO_ROOT, stdio: "inherit" }
  );
});

test.after(() => {
  if (ownedTempDir) {
    fs.rmSync(ownedTempDir, { recursive: true, force: true });
  }
});

test("all corpus/public and synthetic fixture outputs match native Rust 100%", () => {
  const manifest = JSON.parse(
    fs.readFileSync(path.join(fixtureDir, "manifest.json"), "utf8")
  );
  const fixtures = manifest.fixtures;
  assert.ok(Array.isArray(fixtures) && fixtures.length > 10);

  for (const name of fixtures) {
    const raw = fs.readFileSync(path.join(fixtureDir, name));
    const doc = rwml.open(raw);

    const expectedTxt = fs.readFileSync(path.join(fixtureDir, `${name}.txt`), "utf8");
    const expectedMain = fs.readFileSync(path.join(fixtureDir, `${name}.main.txt`), "utf8");
    const expectedAnn = fs.readFileSync(path.join(fixtureDir, `${name}.ann.txt`), "utf8");
    const expectedMd = fs.readFileSync(path.join(fixtureDir, `${name}.md`), "utf8");
    const expectedHtml = fs.readFileSync(path.join(fixtureDir, `${name}.html`), "utf8");
    const expectedReport = fs.readFileSync(path.join(fixtureDir, `${name}.report.json`), "utf8");
    const expectedDocx = fs.readFileSync(path.join(fixtureDir, `${name}.to_docx.bin`));

    assert.equal(doc.text(), expectedTxt, `text() mismatch for ${name}`);
    assert.equal(doc.mainText(), expectedMain, `mainText() mismatch for ${name}`);
    assert.equal(doc.annotationText(), expectedAnn, `annotationText() mismatch for ${name}`);
    assert.equal(doc.toMarkdown(), expectedMd, `toMarkdown() mismatch for ${name}`);
    assert.equal(doc.toHtml(), expectedHtml, `toHtml() mismatch for ${name}`);
    assert.equal(doc.reportJson(), expectedReport, `reportJson() mismatch for ${name}`);
    assert.deepEqual(doc.toDocx(), expectedDocx, `toDocx() mismatch for ${name}`);
  }
});

test("package-preserving edit part hashes match native Rust 100%", () => {
  const rustEditedPath = path.join(fixtureDir, "having-images-edited-rust.docx");
  const untouchedMetaPath = path.join(fixtureDir, "having-images-untouched.json");
  assert.ok(fs.existsSync(rustEditedPath));
  assert.ok(fs.existsSync(untouchedMetaPath));

  const origBytes = fs.readFileSync(HAVING_IMAGES_DOCX);
  const origHashes = zipPartHashes(origBytes);
  const rustHashes = zipPartHashes(fs.readFileSync(rustEditedPath));
  const { untouched_parts: untouchedParts } = JSON.parse(
    fs.readFileSync(untouchedMetaPath, "utf8")
  );
  assert.ok(Array.isArray(untouchedParts) && untouchedParts.length > 5);

  const nodeDoc = rwml.open(origBytes);
  nodeDoc.setCoreProperty("title", "Parity Edited Title");
  const nodeHashes = zipPartHashes(nodeDoc.save());

  for (const part of untouchedParts) {
    assert.equal(
      nodeHashes.get(part),
      origHashes.get(part),
      `untouched part ${part} diverged from original`
    );
    assert.equal(
      nodeHashes.get(part),
      rustHashes.get(part),
      `untouched part ${part} diverged from native Rust edit`
    );
  }
});
