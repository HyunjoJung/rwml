# `rwml` Web Viewer

Live demo: **<https://hyunjojung.github.io/rwml/>**

A 100% local, zero-upload browser viewer for Microsoft Word (`.doc`, `.docx`, and upcoming `.rtf`) documents powered by `rwml-wasm` WebAssembly.

## Features

- **100% local processing:** Files never leave your browser. Parsing and export run inside a dedicated Web Worker (`src/worker.mjs`) using `rwml-wasm`.
- **Word paper preview:** Sandboxed `<iframe sandbox="">` rendering of `toHtml(bytes)` (scripts completely disabled, inline `data:` images preserved) with `75%`, `100%`, `125%`, and `Fit` zoom controls.
- **Four inspection tabs:**
  1. **Preview (HTML)** — styled paper canvas + HTML copy/download
  2. **Markdown** — `toMarkdown(bytes)` + copy and `.md` download
  3. **Plain text** — `extractText(bytes)` + copy and `.txt` download
  4. **Diagnostics (`schema_version: 1`)** — format badge, stats, metadata (`core_properties`), highlighted `ContentWarning` / `DocumentWarning` cards, feature inventory, and raw JSON export
- **Document Overview sidebar:** Extracted heading outline and key metadata alongside bundled MIT-licensed public corpus sample documents.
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

5. Run Playwright Chromium E2E smoke tests (verifies `/rwml/` subpath, `/` root, WASM SHA-256 identity, 4 tabs, sample switching, local upload, error recovery, zero console/page/CSP errors, and zero external requests):

   ```sh
   npm --prefix viewer run test:browser
   ```
