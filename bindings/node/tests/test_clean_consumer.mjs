#!/usr/bin/env node
// Clean external npm consumer smoke test for rwml-native:
// Installs packed .tgz tarballs into a fresh temp directory OUTSIDE the repository
// and verifies (a) CommonJS, (b) ESM + class identity, and (c) strict TypeScript.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "..", "..", "..");
const COMMENTS_DOCX = path.join(REPO_ROOT, "corpus", "public", "synthetic", "comments.docx");
const NESTED_TABLES_DOC = path.join(
  REPO_ROOT,
  "corpus",
  "public",
  "benchmark",
  "sample",
  "nested_tables.doc"
);

function parseArgs(argv) {
  const opts = {
    tarballDir: null,
    toolsDir: null,
    expectRender: null,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--tools") {
      opts.toolsDir = path.resolve(argv[++i]);
    } else if (arg === "--expect-render") {
      const val = argv[++i];
      if (val !== "true" && val !== "false") {
        throw new Error(`--expect-render must be true or false (got ${val})`);
      }
      opts.expectRender = val === "true";
    } else if (!opts.tarballDir) {
      opts.tarballDir = path.resolve(arg);
    } else {
      throw new Error(`Unexpected argument: ${arg}`);
    }
  }
  if (!opts.tarballDir) {
    throw new Error(
      "Usage: node test_clean_consumer.mjs <tarball-dir> [--tools <npm-tools-dir>] [--expect-render true|false]"
    );
  }
  return opts;
}

function runNpm(args, cwd, extraEnv = {}) {
  if (process.platform === "win32") {
    const npmCli = path.join(
      path.dirname(process.execPath),
      "node_modules",
      "npm",
      "bin",
      "npm-cli.js"
    );
    if (fs.existsSync(npmCli)) {
      execFileSync(process.execPath, [npmCli, ...args], {
        cwd,
        stdio: "inherit",
        env: { ...process.env, ...extraEnv },
      });
      return;
    }
  }
  execFileSync("npm", args, {
    cwd,
    stdio: "inherit",
    env: { ...process.env, ...extraEnv },
  });
}

function runCommand(cmd, args, cwd, extraEnv = {}) {
  execFileSync(cmd, args, {
    cwd,
    stdio: "inherit",
    env: { ...process.env, ...extraEnv },
  });
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const tarballs = fs
    .readdirSync(opts.tarballDir)
    .filter((f) => f.endsWith(".tgz"))
    .sort()
    .map((f) => path.join(opts.tarballDir, f));

  const mainTarball = tarballs.find((p) => /^rwml-native-\d+\.\d+\.\d+\.tgz$/.test(path.basename(p)));
  const platformTarballs = tarballs.filter((p) => p !== mainTarball);

  assert.ok(mainTarball, `Main rwml-native-<ver>.tgz not found in ${opts.tarballDir}`);
  assert.ok(
    platformTarballs.length >= 1,
    `Platform rwml-native-<triple>-<ver>.tgz not found in ${opts.tarballDir}`
  );

  // Create a completely clean consumer directory OUTSIDE the repository.
  const consumerDir = fs.mkdtempSync(path.join(os.tmpdir(), "rwml-native-clean-consumer-"));
  assert.ok(
    !path.resolve(consumerDir).startsWith(path.resolve(REPO_ROOT)),
    "consumer directory must live outside the repository"
  );

  try {
    fs.writeFileSync(
      path.join(consumerDir, "package.json"),
      JSON.stringify({ name: "rwml-clean-consumer-smoke", private: true }, null, 2) + "\n",
      "utf8"
    );

    // Install platform tarball + main tarball offline with --omit=optional so npm
    // does not reach out to the public registry for non-host optional platform packages.
    runNpm(
      [
        "install",
        "--offline",
        "--omit=optional",
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
        "--package-lock=false",
        ...platformTarballs,
        mainTarball,
      ],
      consumerDir
    );

    const expectRenderStr = opts.expectRender === null ? "any" : String(opts.expectRender);

    // (a) CommonJS consumer smoke
    const cjsScript = path.join(consumerDir, "smoke.cjs");
    fs.writeFileSync(
      cjsScript,
      `
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const rwml = require("rwml-native");

assert.equal(rwml.version(), "0.3.0");
const expectRender = process.env.RWML_EXPECT_RENDER;
if (expectRender === "true") assert.equal(rwml.hasRenderSupport(), true);
if (expectRender === "false") assert.equal(rwml.hasRenderSupport(), false);

const docxBytes = fs.readFileSync(process.env.RWML_DOCX);
const doc = rwml.open(docxBytes);
assert.equal(doc.format, "docx");
assert.equal(doc.text(), rwml.extractText(docxBytes));
assert.ok(doc.toMarkdown().length > 0);
assert.ok(doc.toHtml().length > 0);
assert.ok(JSON.parse(doc.reportJson()).format === "docx");
assert.ok(JSON.parse(doc.modelJson()).format === "docx");

doc.setCoreProperty("title", "Clean CJS Smoke");
const saved = doc.save();
assert.equal(JSON.parse(rwml.open(saved).reportJson()).core_properties.title, "Clean CJS Smoke");

const legacy = rwml.openPath(process.env.RWML_DOC);
assert.equal(legacy.format, "doc");
let roErr = null;
try { legacy.save(); } catch (e) { roErr = e; }
assert.ok(roErr instanceof rwml.RwmlError && roErr instanceof Error);
assert.equal(roErr.kind, "read_only_document");

if (rwml.hasRenderSupport()) {
  const pdf = rwml.toPdf(docxBytes);
  assert.equal(pdf.subarray(0, 5).toString("ascii"), "%PDF-");
} else {
  let featErr = null;
  try { rwml.toPdf(docxBytes); } catch (e) { featErr = e; }
  assert.ok(featErr instanceof rwml.RwmlError);
  assert.equal(featErr.kind, "unsupported_feature");
}
console.log("CJS clean consumer smoke: ok");
`,
      "utf8"
    );

    // (b) ESM consumer smoke + CJS/ESM shared RwmlError/Document identity check
    const esmScript = path.join(consumerDir, "smoke.mjs");
    fs.writeFileSync(
      esmScript,
      `
import assert from "node:assert/strict";
import fs from "node:fs";
import { createRequire } from "node:module";
import rwmlDefault, {
  Document,
  RwmlError,
  open,
  openPath,
  extractText,
  toPdf,
  hasRenderSupport,
  version,
} from "rwml-native";

const require = createRequire(import.meta.url);
const cjs = require("rwml-native");

assert.strictEqual(RwmlError, cjs.RwmlError, "ESM and CJS must share identical RwmlError");
assert.strictEqual(Document, cjs.Document, "ESM and CJS must share identical Document");
assert.strictEqual(rwmlDefault.RwmlError, RwmlError);
assert.equal(version(), "0.3.0");

const raw = fs.readFileSync(process.env.RWML_DOCX);
const u8 = new Uint8Array(raw);
const doc = open(u8, { maxInputBytes: 32 * 1024 * 1024 });
assert.ok(doc instanceof Document);
assert.equal(doc.text(), extractText(u8));

const legacy = openPath(process.env.RWML_DOC);
assert.equal(legacy.format, "doc");
let caught = null;
try { legacy.replaceBodyText("a", "b"); } catch (e) { caught = e; }
assert.ok(caught instanceof RwmlError && caught instanceof cjs.RwmlError && caught instanceof Error);
assert.equal(caught.kind, "read_only_document");

if (hasRenderSupport()) {
  assert.equal(toPdf(raw).subarray(0, 5).toString("ascii"), "%PDF-");
} else {
  let featErr = null;
  try { toPdf(raw); } catch (e) { featErr = e; }
  assert.ok(featErr instanceof RwmlError);
  assert.equal(featErr.kind, "unsupported_feature");
}
console.log("ESM clean consumer smoke: ok");
`,
      "utf8"
    );

    const env = {
      RWML_DOCX: COMMENTS_DOCX,
      RWML_DOC: NESTED_TABLES_DOC,
      RWML_EXPECT_RENDER: expectRenderStr,
    };

    runCommand(process.execPath, [cjsScript], consumerDir, env);
    runCommand(process.execPath, [esmScript], consumerDir, env);

    // (c) strict TypeScript consumer smoke (ESM .mts + CJS .cts under NodeNext, plus Bundler)
    if (opts.toolsDir) {
      const tscPath = path.join(opts.toolsDir, "node_modules", "typescript", "bin", "tsc");
      const typeRoots = [path.join(opts.toolsDir, "node_modules", "@types")];
      assert.ok(fs.existsSync(tscPath), `tsc not found at ${tscPath}`);
      const tsSource = `
import {
  Document,
  RwmlError,
  open,
  openPath,
  extractText,
  toPdf,
  hasRenderSupport,
  version,
  type DocumentFormat,
  type EditableParagraph,
  type OpenOptions,
  type RwmlErrorKind,
} from "rwml-native";

const opts: OpenOptions = {
  maxInputBytes: 1024 * 1024,
  maxDecompressedBytes: 2 * 1024 * 1024,
  maxTextBytes: 512 * 1024,
  maxPages: 10,
};

function verify(buf: Buffer, u8: Uint8Array, filePath: string): void {
  const v: string = version();
  const render: boolean = hasRenderSupport();
  const txt: string = extractText(buf, opts);
  const txt2: string = extractText(u8);
  const pdfTop: Buffer = toPdf(buf, opts);
  const doc: Document = open(buf, opts);
  const doc2: Document = openPath(filePath, opts);
  const fmt: DocumentFormat = doc.format;
  const t: string = doc.text();
  const mt: string = doc.mainText();
  const at: string = doc.annotationText();
  const md: string = doc.toMarkdown();
  const html: string = doc.toHtml();
  const docx: Buffer = doc.toDocx();
  const pdf: Buffer = doc.toPdf();
  const report: string = doc.reportJson();
  const model: string = doc.modelJson();
  const cap: string = doc.editCapabilityJson();
  const paras: EditableParagraph[] = doc.inspectEditableParagraphs();
  const n1: number = doc.replaceBodyText("a", "b");
  const n2: number = doc.replaceBodySubstring("a", "b");
  doc.setBodyParagraphText(0, "hello");
  doc.setTableCellText(0, 0, 0, "cell");
  doc.setCoreProperty("title", "Title");
  const parts: string[] = doc.applyEditOperations("[]");
  const saved: Buffer = doc.save();
  doc.savePath(filePath);

  try {
    void [v, render, txt, txt2, pdfTop, doc2, fmt, t, mt, at, md, html, docx, pdf, report, model, cap, paras, n1, n2, parts, saved];
  } catch (err: unknown) {
    if (err instanceof RwmlError) {
      const kind: RwmlErrorKind = err.kind;
      const details: Record<string, unknown> | undefined = err.details;
      void [kind, details, err.message];
    }
  }
}

void verify;
`;
      fs.writeFileSync(path.join(consumerDir, "check-esm.mts"), tsSource, "utf8");
      fs.writeFileSync(path.join(consumerDir, "check-cjs.cts"), tsSource, "utf8");
      fs.writeFileSync(
        path.join(consumerDir, "tsconfig.nodenext.json"),
        JSON.stringify(
          {
            compilerOptions: {
              target: "ES2022",
              module: "NodeNext",
              moduleResolution: "NodeNext",
              strict: true,
              noEmit: true,
              skipLibCheck: false,
              typeRoots,
            },
            include: ["check-esm.mts", "check-cjs.cts"],
          },
          null,
          2
        ) + "\n",
        "utf8"
      );
      fs.writeFileSync(
        path.join(consumerDir, "tsconfig.bundler.json"),
        JSON.stringify(
          {
            compilerOptions: {
              target: "ES2022",
              module: "ESNext",
              moduleResolution: "Bundler",
              strict: true,
              noEmit: true,
              skipLibCheck: false,
              typeRoots,
            },
            include: ["check-esm.mts"],
          },
          null,
          2
        ) + "\n",
        "utf8"
      );

      runCommand(
        process.execPath,
        [tscPath, "--project", path.join(consumerDir, "tsconfig.nodenext.json")],
        consumerDir
      );
      runCommand(
        process.execPath,
        [tscPath, "--project", path.join(consumerDir, "tsconfig.bundler.json")],
        consumerDir
      );
      console.log("Strict TypeScript (NodeNext ESM+CJS & Bundler) clean consumer smoke: ok");
    } else {
      console.log("Note: --tools not supplied; skipping TypeScript compilation check");
    }
  } finally {
    fs.rmSync(consumerDir, { recursive: true, force: true });
  }
}

main();
