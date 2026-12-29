import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { access, mkdir, readFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { startViewerServer } from "../scripts/serve.mjs";

const viewerRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoRoot = resolve(viewerRoot, "..");
const distDir = join(viewerRoot, "dist");
const screenshotDir = process.env.RWML_SCREENSHOT_DIR
  ? resolve(process.env.RWML_SCREENSHOT_DIR)
  : null;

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

async function getPreviewInnerFrame(page) {
  let found = null;
  await waitUntil(async () => {
    for (const frame of page.frames()) {
      if (frame === page.mainFrame()) continue;
      try {
        const hasPage = await frame.evaluate(() => {
          const el = document.querySelector(".doc-page");
          return Boolean(el && (el.textContent || "").trim().length > 0);
        });
        if (hasPage) {
          found = frame;
          return true;
        }
      } catch {
        // Frame may still be navigating.
      }
    }
    return false;
  }, "sandboxed preview iframe document rendered");
  return found;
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

  if (screenshotDir) {
    await mkdir(screenshotDir, { recursive: true });
  }

  let browser;
  try {
    browser = await chromium.launch(launchOptions);

    const consoleErrors = [];
    const pageErrors = [];
    const cspViolations = [];
    const externalRequests = [];
    let servedWasmHash = null;

    function attachGuards(page) {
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
    }

    // =========================================================================
    // Part A: Desktop 1280x800 E2E
    // =========================================================================
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();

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
    attachGuards(page);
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

    // Verify rhwp-style desktop shell: horizontal + vertical rulers, prominent canvas, zero overflow
    const desktopScrollW = await page.evaluate(() => document.documentElement.scrollWidth);
    assert.ok(desktopScrollW <= 1280, `Desktop scrollWidth ${desktopScrollW} exceeds 1280`);

    const frameBox = await page.locator("#preview-frame").boundingBox();
    assert.ok(
      frameBox && frameBox.height >= 550 && frameBox.width >= 900,
      `Expected prominent document canvas in 1280x800 viewport, got ${JSON.stringify(frameBox)}`,
    );
    assert.equal(await page.isVisible("#doc-ruler"), true, "Horizontal ruler should be visible on desktop");
    assert.equal(await page.isVisible("#doc-ruler-vertical"), true, "Vertical ruler should be visible on desktop");
    assert.equal(await page.isVisible("#drop-overlay"), false, "Drop overlay must be hidden at rest");

    // Verify ribbon collapse toggle (^ / v)
    assert.equal(await page.isVisible("#ribbon-bar"), true, "Ribbon should start expanded");
    await page.click("#ribbon-collapse-btn");
    assert.equal(await page.isVisible("#ribbon-bar"), false, "Ribbon collapse button should hide toolbar");
    assert.equal(await page.getAttribute("#ribbon-collapse-btn", "aria-expanded"), "false");
    await page.click("#ribbon-collapse-btn");
    assert.equal(await page.isVisible("#ribbon-bar"), true, "Ribbon collapse button should restore toolbar");
    assert.equal(await page.getAttribute("#ribbon-collapse-btn", "aria-expanded"), "true");

    // Verify MIT & Notices links live in File tab, not statusbar
    const statusLegalCount = await page.locator(".statusbar a").count();
    assert.equal(statusLegalCount, 0, "Status bar must remain clean without MIT/Notices links");
    await page.click("#ribbon-tab-file");
    assert.equal(await page.isVisible('#ribbon-panel-file a[href="./LICENSE.txt"]'), true);
    assert.equal(await page.isVisible('#ribbon-panel-file a[href="./THIRD_PARTY_NOTICES.txt"]'), true);
    await page.click("#ribbon-tab-home");

    // Check sandboxed preview iframe and inline data: image
    const previewSandbox = await page.getAttribute("#preview-frame", "sandbox");
    const previewSrcdoc = (await page.getAttribute("#preview-frame", "srcdoc")) || "";
    assert.equal(previewSandbox, "");
    assert.ok(previewSrcdoc.includes("data:image/png;base64,"), "Preview should include inline PNG data URI");
    assert.ok(previewSrcdoc.includes('class="zoom-100"'), "Default desktop zoom should be 100%");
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
    assert.equal(await page.isVisible("#doc-ruler"), false, "Ruler toggle should hide horizontal ruler");
    assert.equal(await page.isVisible("#doc-ruler-vertical"), false, "Ruler toggle should hide vertical ruler");
    await page.click("#view-ruler-btn");
    assert.equal(await page.isVisible("#doc-ruler"), true, "Ruler toggle should restore horizontal ruler");
    assert.equal(await page.isVisible("#doc-ruler-vertical"), true, "Ruler toggle should restore vertical ruler");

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
    assert.equal(await page.textContent("#ribbon-tab-home"), "홈");
    assert.equal(await page.textContent("#nav-title"), "탐색");
    await page.click("#lang-en-btn");
    assert.equal(await page.textContent("#ribbon-tab-home"), "Home");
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

    // 2b. Switch to synthetic Korean .rtf sample, convert to editable .docx, edit, verify, undo & reset
    await page.click("#ribbon-tab-home");
    await page.click("#samples-menu-btn");
    await page.click('#samples-dropdown-list [data-sample-id="korean-sample-rtf"]');
    await waitUntil(
      async () =>
        (await page.textContent("#doc-name")) === "korean_sample.rtf" &&
        (await page.textContent("#format-badge")) === "RTF",
      "synthetic Korean .rtf sample loaded",
    );
    await page.click("#tab-text");
    const rtfText = await page.textContent("#text-output");
    assert.ok(rtfText.includes("한글 RTF 샘플"), "Korean RTF sample text should be decoded");
    await page.click("#tab-preview");

    // Verify File tab exposes Save .docx
    await page.click("#ribbon-tab-file");
    assert.equal(await page.isEnabled("#file-convert-docx-btn"), true, "File tab Save .docx should be enabled");
    await page.click("#ribbon-tab-home");

    // Open Edit panel -> read-only RTF -> one-click convert to editable .docx
    await page.click("#ribbon-edit-btn");
    await waitUntil(
      async () => await page.isVisible("#edit-readonly-box"),
      "read-only guidance shown in Edit panel for RTF",
    );
    const readonlyReasons = await page.textContent("#edit-readonly-reasons");
    assert.ok(readonlyReasons.includes("rtf"), `Expected rtf read-only reason, got ${readonlyReasons}`);

    await page.click("#convert-to-editable-btn");
    await waitUntil(
      async () =>
        (await page.textContent("#doc-name")) === "korean_sample.docx" &&
        (await page.textContent("#format-badge")) === "DOCX" &&
        (await page.isVisible("#edit-form-box")),
      "RTF converted to editable .docx inside viewer",
    );

    // Apply paragraph edit + Find/Replace + Title/Author property edits
    await page.fill("#edit-paragraph-text", "rwml 한글 편집 완료 제목");
    await page.fill("#edit-find-input", "합성 한글 RTF 샘플");
    await page.fill("#edit-replace-input", "브라우저 편집 DOCX 문서");
    await page.fill("#edit-prop-title", "브라우저 편집 완료");
    await page.fill("#edit-prop-creator", "rwml-viewer");
    await page.click("#edit-apply-btn");

    await waitUntil(
      async () => {
        const feedback = (await page.textContent("#edit-feedback")) || "";
        return feedback.includes("word/document.xml") && feedback.includes("docProps/core.xml");
      },
      "editDocx applied and reported edited parts",
    );
    assert.equal(await page.isVisible("#edit-modified-badge"), true, "Modified badge should be visible");

    const desktopEditScrollW = await page.evaluate(() => document.documentElement.scrollWidth);
    assert.ok(desktopEditScrollW <= 1280, `Desktop edit mode scrollWidth ${desktopEditScrollW} exceeds 1280`);

    if (screenshotDir) {
      await page.screenshot({ path: join(screenshotDir, "viewer-edit-desktop.png") });
    }

    // Confirm edited text is reflected in Plain Text & Markdown views and Diagnostics edited_parts
    await page.click("#tab-text");
    const editedPlain = await page.textContent("#text-output");
    assert.ok(editedPlain.includes("rwml 한글 편집 완료 제목"), "Edited paragraph text should appear in Plain Text");
    assert.ok(editedPlain.includes("브라우저 편집 DOCX 문서"), "Find & Replace text should appear in Plain Text");

    await page.click("#tab-diagnostics");
    assert.equal(await page.isVisible("#diag-edited-parts"), true, "Diagnostics should show edited parts bar");
    const editedPartsText = await page.textContent("#diag-edited-parts");
    assert.ok(editedPartsText.includes("word/document.xml"), `Missing word/document.xml in ${editedPartsText}`);
    assert.ok(editedPartsText.includes("docProps/core.xml"), `Missing docProps/core.xml in ${editedPartsText}`);
    const editedDiagReport = JSON.parse(await page.textContent("#json-output"));
    assert.equal(editedDiagReport.core_properties.title, "브라우저 편집 완료");
    assert.equal(editedDiagReport.core_properties.creator, "rwml-viewer");
    assert.ok(editedDiagReport.edited_parts.includes("word/document.xml"));

    // Undo restores pre-edit text
    await page.click("#edit-undo-btn");
    await waitUntil(
      async () => ((await page.textContent("#text-output")) || "").includes("합성 한글 RTF 샘플"),
      "Undo restored previous document state",
    );

    // Close Edit panel and switch back to Print Layout
    await page.click("#edit-close-btn");
    assert.equal(await page.isVisible("#edit-panel"), false, "Edit panel should close");
    await page.click("#tab-preview");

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
    await context.close();

    // =========================================================================
    // Part B: Mobile 390x844 E2E (Zero horizontal overflow, visible canvas, rhwp UX)
    // =========================================================================
    const mobileContext = await browser.newContext({ viewport: { width: 390, height: 844 } });
    const mobilePage = await mobileContext.newPage();
    await mobilePage.addInitScript(() => {
      window.__cspViolations = [];
      document.addEventListener("securitypolicyviolation", (event) => {
        window.__cspViolations.push({
          violatedDirective: event.violatedDirective,
          blockedURI: event.blockedURI,
          sourceFile: event.sourceFile,
        });
      });
    });
    attachGuards(mobilePage);

    await mobilePage.goto(subpathServer.url, { waitUntil: "networkidle" });
    await waitUntil(
      async () => (await mobilePage.textContent("#doc-name")) === "kitchen_sink.docx",
      "mobile default sample kitchen_sink.docx loaded",
    );

    // 1. Zero horizontal overflow on 390px viewport
    const mobileOverflow = await mobilePage.evaluate(() => ({
      docScrollWidth: document.documentElement.scrollWidth,
      bodyScrollWidth: document.body.scrollWidth,
      ribbonScrollWidth: document.getElementById("ribbon-bar").scrollWidth,
      ribbonClientWidth: document.getElementById("ribbon-bar").clientWidth,
    }));
    assert.ok(
      mobileOverflow.docScrollWidth <= 390,
      `Mobile document scrollWidth must be <= 390, got ${JSON.stringify(mobileOverflow)}`,
    );
    assert.ok(
      mobileOverflow.ribbonScrollWidth <= mobileOverflow.ribbonClientWidth,
      `Mobile ribbon must not overflow horizontally: ${JSON.stringify(mobileOverflow)}`,
    );

    // 2. Default mobile zoom is Fit, rulers hidden by default to maximize reading area
    const mobileSrcdoc = (await mobilePage.getAttribute("#preview-frame", "srcdoc")) || "";
    assert.ok(mobileSrcdoc.includes('class="zoom-fit"'), "Mobile default zoom must be fit");
    assert.equal(await mobilePage.isVisible("#doc-ruler"), false, "Horizontal ruler should be hidden by default on mobile");
    assert.equal(await mobilePage.isVisible("#doc-ruler-vertical"), false, "Vertical ruler should be hidden by default on mobile");

    // 3. Preview iframe is visibly rendered inside the 390x844 viewport with real document content
    const mobileFrameBox = await mobilePage.locator("#preview-frame").boundingBox();
    assert.ok(
      mobileFrameBox &&
        mobileFrameBox.width >= 320 &&
        mobileFrameBox.x >= 0 &&
        mobileFrameBox.x + mobileFrameBox.width <= 390 &&
        mobileFrameBox.y < 320 &&
        mobileFrameBox.height >= 250,
      `Mobile preview iframe must be visibly rendered in 390x844 viewport, got ${JSON.stringify(mobileFrameBox)}`,
    );

    const mobileInnerFrame = await getPreviewInnerFrame(mobilePage);
    const mobileInnerMetrics = await mobileInnerFrame.evaluate(() => {
      const sheet = document.querySelector(".doc-page");
      const rect = sheet ? sheet.getBoundingClientRect() : null;
      return {
        text: document.body.innerText || "",
        sheetRect: rect ? rect.toJSON() : null,
        sheetBg: sheet ? getComputedStyle(sheet).backgroundColor : null,
      };
    });
    assert.ok(
      mobileInnerMetrics.text.includes("INSERTED"),
      `Mobile preview iframe must render real document text (INSERTED), got ${JSON.stringify(mobileInnerMetrics)}`,
    );
    assert.ok(
      mobileInnerMetrics.sheetRect &&
        mobileInnerMetrics.sheetRect.width >= 320 &&
        mobileInnerMetrics.sheetRect.x >= 0 &&
        mobileInnerMetrics.sheetRect.x + mobileInnerMetrics.sheetRect.width <= 390 &&
        mobileInnerMetrics.sheetRect.height >= 250,
      `Mobile document paper sheet must fit inside 390px viewport, got ${JSON.stringify(mobileInnerMetrics.sheetRect)}`,
    );
    assert.equal(
      mobileInnerMetrics.sheetBg,
      "rgb(255, 255, 255)",
      "Mobile document paper sheet must render white background",
    );

    // 4. Every visible statusbar element fits inside <= 390px (no clipping)
    const statusbarBounds = await mobilePage.evaluate(() => {
      const bar = document.querySelector(".statusbar");
      const items = Array.from(bar.querySelectorAll("*")).filter((el) => {
        const style = getComputedStyle(el);
        const rect = el.getBoundingClientRect();
        return style.display !== "none" && style.visibility !== "hidden" && rect.width > 0 && rect.height > 0;
      });
      return {
        barRight: bar.getBoundingClientRect().right,
        maxChildRight: Math.max(...items.map((el) => el.getBoundingClientRect().right)),
        overflowing: items
          .filter((el) => el.getBoundingClientRect().right > 390.5)
          .map((el) => ({ id: el.id, className: el.className, right: el.getBoundingClientRect().right })),
      };
    });
    assert.ok(
      statusbarBounds.barRight <= 390.5 && statusbarBounds.maxChildRight <= 390.5,
      `Mobile statusbar elements must all fit within 390px: ${JSON.stringify(statusbarBounds)}`,
    );

    // 5. Ribbon collapse (^) works on mobile and expands preview height
    const frameHeightExpanded = mobileFrameBox.height;
    await mobilePage.click("#ribbon-collapse-btn");
    assert.equal(await mobilePage.isVisible("#ribbon-bar"), false, "Mobile ribbon should collapse via ^");
    const frameBoxCollapsed = await mobilePage.locator("#preview-frame").boundingBox();
    assert.ok(
      frameBoxCollapsed && frameBoxCollapsed.height > frameHeightExpanded + 30,
      `Collapsing mobile ribbon should grow document canvas height (${frameHeightExpanded} -> ${frameBoxCollapsed?.height})`,
    );
    await mobilePage.click("#ribbon-collapse-btn");
    assert.equal(await mobilePage.isVisible("#ribbon-bar"), true, "Mobile ribbon should expand back");

    // 6. » overflow menu opens cleanly within 390px
    await mobilePage.click("#ribbon-overflow-btn");
    assert.equal(await mobilePage.isVisible("#ribbon-overflow-menu"), true, "Overflow menu should open");
    const overflowMenuBox = await mobilePage.locator("#ribbon-overflow-menu").boundingBox();
    assert.ok(
      overflowMenuBox && overflowMenuBox.x >= 0 && overflowMenuBox.x + overflowMenuBox.width <= 390.5,
      `Overflow menu must fit inside 390px viewport, got ${JSON.stringify(overflowMenuBox)}`,
    );
    await mobilePage.keyboard.press("Escape");
    assert.equal(await mobilePage.isVisible("#ribbon-overflow-menu"), false, "Escape should close overflow menu");

    // 7. Mobile RTF sample -> Edit panel -> Convert to editable .docx -> Apply edit -> zero overflow
    await mobilePage.click("#samples-menu-btn");
    await mobilePage.click('#samples-dropdown-list [data-sample-id="korean-sample-rtf"]');
    await waitUntil(
      async () => (await mobilePage.textContent("#doc-name")) === "korean_sample.rtf",
      "mobile Korean RTF sample loaded",
    );
    await mobilePage.click("#ribbon-edit-btn");
    await waitUntil(
      async () => await mobilePage.isVisible("#edit-readonly-box"),
      "mobile Edit panel opened for RTF",
    );
    const mobileEditDrawerBox = await mobilePage.locator("#edit-panel").boundingBox();
    assert.ok(
      mobileEditDrawerBox && mobileEditDrawerBox.x >= 0 && mobileEditDrawerBox.x + mobileEditDrawerBox.width <= 390.5,
      `Mobile edit panel must fit within 390px, got ${JSON.stringify(mobileEditDrawerBox)}`,
    );
    await mobilePage.click("#convert-to-editable-btn");
    await waitUntil(
      async () =>
        (await mobilePage.textContent("#doc-name")) === "korean_sample.docx" &&
        (await mobilePage.isVisible("#edit-form-box")),
      "mobile RTF converted to editable .docx",
    );
    await mobilePage.fill("#edit-paragraph-text", "모바일 편집 완료 테스트");
    await mobilePage.click("#edit-apply-btn");
    await waitUntil(
      async () => ((await mobilePage.textContent("#edit-feedback")) || "").includes("word/document.xml"),
      "mobile edit applied",
    );
    const mobileAfterEditScrollW = await mobilePage.evaluate(() => document.documentElement.scrollWidth);
    assert.ok(
      mobileAfterEditScrollW <= 390,
      `Mobile scrollWidth in edit mode must be <= 390, got ${mobileAfterEditScrollW}`,
    );
    if (screenshotDir) {
      await mobilePage.screenshot({ path: join(screenshotDir, "viewer-edit-mobile.png") });
    }
    await mobilePage.click("#edit-close-btn");
    assert.equal(await mobilePage.isVisible("#edit-panel"), false, "Mobile edit panel should close cleanly");

    const mobileEditedFrame = await getPreviewInnerFrame(mobilePage);
    await waitUntil(
      async () => {
        const text = await mobileEditedFrame.evaluate(() => document.body.innerText || "");
        return text.includes("모바일 편집 완료 테스트");
      },
      "mobile preview iframe updated with edited Korean text",
    );

    cspViolations.push(...(await mobilePage.evaluate(() => window.__cspViolations || [])));
    await mobileContext.close();

    assert.deepEqual(consoleErrors, [], `Unexpected console errors: ${JSON.stringify(consoleErrors)}`);
    assert.deepEqual(pageErrors, [], `Unexpected page errors: ${JSON.stringify(pageErrors)}`);
    assert.deepEqual(cspViolations, [], `Unexpected CSP violations: ${JSON.stringify(cspViolations)}`);
    assert.deepEqual(externalRequests, [], `Unexpected external requests: ${JSON.stringify(externalRequests)}`);

    console.log(
      JSON.stringify({
        browser: browser.version(),
        subpathTested: "/rwml/",
        rootTested: "/",
        mobileTested: "390x844",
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
