# `rwml` Web Viewer

Live demo: **<https://hyunjojung.github.io/rwml/>**

A 100% local, zero-upload desktop-style browser viewer for Microsoft Word (`.doc`, `.docx`, and upcoming `.rtf`) documents powered by `rwml-wasm` WebAssembly.

## Features

- **100% local processing:** Files never leave your browser. Parsing and export run inside a dedicated Web Worker (`src/worker.mjs`) using `rwml-wasm`.
- **Word desktop office shell:** Classic Word Blue titlebar with Quick Access Toolbar, tabbed office ribbon (`File`, `Home`, `View`, `Diagnostics`), collapsible `Navigation` pane (`Headings | Samples`), horizontal Print Layout ruler, full-window drag & drop overlay, and slim status bar with zoom slider (`60%`–`150%` + `Fit`).
- **Print Layout A4 canvas:** Sandboxed `<iframe sandbox="">` rendering of `toHtml(bytes)` (scripts completely disabled, inline `data:` images preserved) with Word-style typography and zero inline styles.
- **Four inspection views:**
  1. **Print Layout (HTML)** — styled A4 paper canvas + HTML copy/download
  2. **Markdown** — `toMarkdown(bytes)` + copy and `.md` download
  3. **Plain Text** — `extractText(bytes)` + copy and `.txt` download
  4. **Diagnostics (`schema_version: 1`)** — format badge, stats, metadata (`core_properties`), highlighted `ContentWarning` / `DocumentWarning` cards, feature inventory, and raw JSON export
- **KO / EN UI toggle:** Lightweight Korean/English interface switcher with zero external dependencies.
- **Strict Content Security Policy:** Zero external scripts, zero CDN assets, zero webfonts, zero `'unsafe-inline'`, `object-src 'none'`, and `'wasm-unsafe-eval'` only.

## Local Development & Verification

1. Build the `rwml-wasm` browser package from the repository root:

   ```sh
   node scripts/build_wasm_package.mjs
   ```

2. Install viewer test dependencies and build `viewer/dist/`:

   ```sh
   npm --prefix viewer ci --ignore-scripts
   npm --prefix viewer run build
   ```

3. Run unit tests:

   ```sh
   npm --prefix viewer test
   ```

4. Preview locally (supports optional `RWML_BASE_PATH=/rwml/`):

   ```sh
   npm --prefix viewer run preview
   ```

5. Run Playwright Chromium E2E smoke tests (verifies `/rwml/` subpath, `/` root, WASM SHA-256 identity, 4 views, ribbon & zoom controls, sample switching, local upload, error recovery, zero console/page/CSP errors, and zero external requests):

   ```sh
   npm --prefix viewer run test:browser
   ```
