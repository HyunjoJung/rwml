import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { access, readFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { startViewerServer } from "../scripts/serve.mjs";

const viewerRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoRoot = resolve(viewerRoot, "..");
const distDir = join(viewerRoot, "dist");

function sha256(buffer) {
  return createHash("sha256").update(buffer).digest("hex");
}

async function fileExists(path) {
  try {
    await access(path);
    return true;
  } catch {
    return false;
  }
}

async function waitUntil(check, description, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await check()) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error(`Timed out waiting for: ${description}`);
}

async function run() {
  const distWasmPath = join(distDir, "runtime", "rwml-wasm", "rwml_wasm_bg.wasm");
  const distWasmBytes = await readFile(distWasmPath);
  const distWasmHash = sha256(distWasmBytes);

  const builtWasmPath = resolve(
    process.env.RWML_WASM_WEB_DIR
      ? join(process.env.RWML_WASM_WEB_DIR, "rwml_wasm_bg.wasm")
      : join(repoRoot, "target", "wasm-package", "web", "rwml_wasm_bg.wasm"),
  );
  if (await fileExists(builtWasmPath)) {
    const builtWasmHash = sha256(await readFile(builtWasmPath));
    assert.equal(
      distWasmHash,
      builtWasmHash,
      "viewer/dist WASM binary hash does not match freshly built rwml-wasm",
    );
  }

  const subpathServer = await startViewerServer({ distDir, basePath: "/rwml/" });
  const rootServer = await startViewerServer({ distDir, basePath: "/" });

  const launchOptions = { headless: true };
  if (process.env.RWML_CHROMIUM_EXECUTABLE) {
    launchOptions.executablePath = process.env.RWML_CHROMIUM_EXECUTABLE;
  }

  let browser;
  try {
    browser = await chromium.launch(launchOptions);
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();

    const consoleErrors = [];
    const pageErrors = [];
    const cspViolations = [];
    const externalRequests = [];
    let servedWasmHash = null;

    await page.addInitScript(() => {
      window.__cspViolations = [];
      document.addEventListener("securitypolicyviolation", (event) => {
        window.__cspViolations.push({
          violatedDirective: event.violatedDirective,
          blockedURI: event.blockedURI,
          sourceFile: event.sourceFile,
        });
      });
    });

    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (error) => {
      pageErrors.push(error.message);
    });
    page.on("request", (request) => {
      const url = request.url();
      if (
        !url.startsWith(subpathServer.origin) &&
        !url.startsWith(rootServer.origin) &&
        !url.startsWith("data:") &&
        !url.startsWith("blob:") &&
        url !== "about:srcdoc"
      ) {
        externalRequests.push(url);
      }
    });
    page.on("response", async (response) => {
      if (response.url().endsWith("/runtime/rwml-wasm/rwml_wasm_bg.wasm")) {
        assert.equal(response.status(), 200);
        const body = await response.body();
        servedWasmHash = sha256(body);
      }
    });

    // 1. Load under GitHub Pages subpath (/rwml/)
    await page.goto(subpathServer.url, { waitUntil: "networkidle" });
    await waitUntil(
      async () =>
        (await page.textContent("#doc-name")) === "kitchen_sink.docx" &&
        (await page.textContent("#format-badge")) === "DOCX",
      "default sample kitchen_sink.docx loaded under /rwml/",
    );

    assert.equal(
      servedWasmHash,
      distWasmHash,
      "HTTP-served WASM hash under /rwml/ must match viewer/dist WASM hash",
    );

    // Verify full-viewport desktop office shell: document canvas is immediately prominent
    const frameBox = await page.locator("#preview-frame").boundingBox();
    assert.ok(frameBox && frameBox.height >= 550 && frameBox.width >= 900,
      `Expected prominent document canvas in 1280x800 viewport, got ${JSON.stringify(frameBox)}`);
    assert.equal(await page.isVisible("#doc-ruler"), true, "Word ruler should be visible by default");
    assert.equal(await page.isVisible("#drop-overlay"), false, "Drop overlay must be hidden at rest");

    // Check sandboxed preview iframe and inline data: image
    const previewSandbox = await page.getAttribute("#preview-frame", "sandbox");
    const previewSrcdoc = (await page.getAttribute("#preview-frame", "srcdoc")) || "";
    assert.equal(previewSandbox, "");
    assert.ok(previewSrcdoc.includes("data:image/png;base64,"), "Preview should include inline PNG data URI");
    assert.ok(previewSrcdoc.includes('class="zoom-100"'), "Default zoom should be 100%");
    assert.equal(previewSrcdoc.includes('style="'), false, "Preview srcdoc must not contain inline style attributes");

    // Verify View ribbon zoom presets (125%, Fit), status bar zoom buttons, and ruler toggle
    await page.click("#ribbon-tab-view");
    await page.click('.zoom-btn[data-zoom="125"]');
    const srcdoc125 = await page.getAttribute("#preview-frame", "srcdoc");
    assert.ok(srcdoc125.includes('class="zoom-125"'));
    assert.equal(await page.textContent("#zoom-value-btn"), "125%");

    await page.click("#zoom-fit-btn");
    const srcdocFit = await page.getAttribute("#preview-frame", "srcdoc");
    assert.ok(srcdocFit.includes('class="zoom-fit"'));

    await page.click("#zoom-value-btn");
    assert.equal(await page.textContent("#zoom-value-btn"), "100%");

    await page.click("#zoom-in-btn");
    assert.equal(await page.textContent("#zoom-value-btn"), "110%");
    await page.click("#zoom-out-btn");
    assert.equal(await page.textContent("#zoom-value-btn"), "100%");

    await page.click("#view-ruler-btn");
    assert.equal(await page.isVisible("#doc-ruler"), false, "Ruler toggle should hide ruler");
    await page.click("#view-ruler-btn");
    assert.equal(await page.isVisible("#doc-ruler"), true, "Ruler toggle should restore ruler");

    // Return to Home ribbon and verify all 4 document views
    await page.click("#ribbon-tab-home");

    await page.click("#tab-markdown");
    const mdText = await page.textContent("#markdown-output");
    assert.ok(mdText.includes("INSERTED"), "Markdown output should contain sample text");

    await page.click("#tab-text");
    const plainText = await page.textContent("#text-output");
    assert.ok(plainText.includes("INSERTED"), "Plain text output should contain sample text");

    await page.click("#tab-diagnostics");
    const diagJsonText = await page.textContent("#json-output");
    const diagReport = JSON.parse(diagJsonText);
    assert.equal(diagReport.schema_version, 1);
    assert.equal(diagReport.format, "docx");

    // Verify KO/EN UI language toggle
    await page.click("#lang-ko-btn");
    assert.equal(await page.textContent("#privacy-pill-text"), "이 기기에서 처리");
    assert.equal(await page.textContent("#nav-title"), "탐색");
    await page.click("#lang-en-btn");
    assert.equal(await page.textContent("#privacy-pill-text"), "On this device");
    assert.equal(await page.textContent("#nav-title"), "Navigation");

    // 2. Switch to legacy .doc sample via Home Ribbon Samples dropdown
    await page.click("#samples-menu-btn");
    await page.click('#samples-dropdown-list [data-sample-id="nested-tables-doc"]');
    await waitUntil(
      async () =>
        (await page.textContent("#doc-name")) === "nested_tables.doc" &&
        (await page.textContent("#format-badge")) === "DOC",
      "legacy .doc sample loaded",
    );
    const docDiagText = await page.textContent("#diag-warnings");
    assert.ok(docDiagText.includes("PackageReadOnly"), "Legacy .doc should report PackageReadOnly warning");

    // 3. Switch to warnings showcase sample via Navigation Pane Samples sub-tab
    await page.click("#nav-tab-samples");
    await page.click('#sample-list [data-sample-id="unsupported-objects"]');
    await waitUntil(
      async () => (await page.textContent("#doc-name")) === "unsupported_objects.docx",
      "unsupported_objects.docx sample loaded",
    );
    const warnText = await page.textContent("#diag-warnings");
    assert.ok(warnText.includes("FloatingShapePlaceholderOnly"));
    assert.ok(warnText.includes("ChartsPreservedButNotModeled"));

    // 4. Local file upload: valid .docx
    const uploadFixture = join(repoRoot, "corpus", "public", "synthetic", "hyperlinks.docx");
    await page.setInputFiles("#file-input", uploadFixture);
    await waitUntil(
      async () =>
        (await page.textContent("#doc-name")) === "hyperlinks.docx" &&
        (await page.textContent("#format-badge")) === "DOCX",
      "local hyperlinks.docx uploaded and parsed",
    );

    // 5. Local file upload: invalid .doc bytes -> structured RwmlError banner + clean recovery
    await page.setInputFiles("#file-input", {
      name: "broken.doc",
      mimeType: "application/msword",
      buffer: Buffer.from("not an ole2 document"),
    });
    await waitUntil(
      async () => await page.isVisible("#error-banner"),
      "error banner shown for invalid .doc upload",
    );
    const errorCode = await page.textContent("#error-code");
    assert.ok(errorCode.includes("not_ole2"), `Expected not_ole2 error code, got ${errorCode}`);

    // Recover by clicking first sample again
    await page.click('#sample-list [data-sample-id="kitchen-sink"]');
    await waitUntil(
      async () =>
        (await page.textContent("#doc-name")) === "kitchen_sink.docx" &&
        !(await page.isVisible("#error-banner")),
      "recovered after invalid upload",
    );

    cspViolations.push(...(await page.evaluate(() => window.__cspViolations || [])));

    // 6. Verify root path (/) also loads cleanly
    await page.goto(rootServer.url, { waitUntil: "networkidle" });
    await waitUntil(
      async () =>
        (await page.textContent("#doc-name")) === "kitchen_sink.docx" &&
        (await page.textContent("#format-badge")) === "DOCX",
      "default sample loaded under root /",
    );
    cspViolations.push(...(await page.evaluate(() => window.__cspViolations || [])));

    assert.deepEqual(consoleErrors, [], `Unexpected console errors: ${JSON.stringify(consoleErrors)}`);
    assert.deepEqual(pageErrors, [], `Unexpected page errors: ${JSON.stringify(pageErrors)}`);
    assert.deepEqual(cspViolations, [], `Unexpected CSP violations: ${JSON.stringify(cspViolations)}`);
    assert.deepEqual(externalRequests, [], `Unexpected external requests: ${JSON.stringify(externalRequests)}`);

    console.log(
      JSON.stringify({
        browser: browser.version(),
        subpathTested: "/rwml/",
        rootTested: "/",
        wasmSha256: servedWasmHash,
        consoleErrors: 0,
        pageErrors: 0,
        cspViolations: 0,
        externalRequests: 0,
      }),
    );
  } finally {
    await browser?.close();
    await subpathServer.close();
    await rootServer.close();
  }
}

await run();
