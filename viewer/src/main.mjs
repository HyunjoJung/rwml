import {
  buildPreviewSrcdoc,
  extractHeadings,
  formatBytes,
  formatError,
  formatNumber,
  normalizeZoom,
  sanitizeDownloadName,
  summarizeReport,
  validateFileInput,
} from "./format.mjs";
import { getStrings, normalizeLang } from "./i18n.mjs";

const elements = {
  brandSubtitle: document.getElementById("brand-subtitle"),
  privacyPillText: document.getElementById("privacy-pill-text"),
  langButtons: Array.from(document.querySelectorAll("[data-lang]")),
  openLocalTitle: document.getElementById("open-local-title"),
  dropTitle: document.getElementById("drop-title"),
  dropSubtitle: document.getElementById("drop-subtitle"),
  dropzone: document.getElementById("dropzone"),
  chooseFileBtn: document.getElementById("choose-file-btn"),
  fileInput: document.getElementById("file-input"),
  limitHint: document.getElementById("limit-hint"),
  samplesTitle: document.getElementById("samples-title"),
  samplesSubtitle: document.getElementById("samples-subtitle"),
  sampleList: document.getElementById("sample-list"),
  overviewTitle: document.getElementById("overview-title"),
  outlineHeading: document.getElementById("outline-heading"),
  metadataHeading: document.getElementById("metadata-heading"),
  sidebarOutline: document.getElementById("sidebar-outline"),
  sidebarMetadata: document.getElementById("sidebar-metadata"),
  privacyTitle: document.getElementById("privacy-title"),
  privacyCopy: document.getElementById("privacy-copy"),
  docName: document.getElementById("doc-name"),
  docMeta: document.getElementById("doc-meta"),
  formatBadge: document.getElementById("format-badge"),
  warningPill: document.getElementById("warning-pill"),
  statLabelParagraphs: document.getElementById("stat-label-paragraphs"),
  statLabelTables: document.getElementById("stat-label-tables"),
  statLabelChars: document.getElementById("stat-label-chars"),
  statLabelImages: document.getElementById("stat-label-images"),
  quickParagraphs: document.getElementById("quick-paragraphs"),
  quickTables: document.getElementById("quick-tables"),
  quickChars: document.getElementById("quick-chars"),
  quickFigures: document.getElementById("quick-figures"),
  errorBanner: document.getElementById("error-banner"),
  errorTitle: document.getElementById("error-title"),
  errorCode: document.getElementById("error-code"),
  errorMessage: document.getElementById("error-message"),
  errorDetail: document.getElementById("error-detail"),
  contentLossBanner: document.getElementById("content-loss-banner"),
  incompleteTitle: document.getElementById("incomplete-title"),
  contentLossMessage: document.getElementById("content-loss-message"),
  jumpDiagnosticsBtn: document.getElementById("jump-diagnostics-btn"),
  tabButtons: Array.from(document.querySelectorAll('[role="tab"]')),
  tabPreview: document.getElementById("tab-preview"),
  tabMarkdown: document.getElementById("tab-markdown"),
  tabText: document.getElementById("tab-text"),
  tabDiagnosticsLabel: document.getElementById("tab-diagnostics-label"),
  tabWarningCount: document.getElementById("tab-warning-count"),
  panels: {
    preview: document.getElementById("panel-preview"),
    markdown: document.getElementById("panel-markdown"),
    text: document.getElementById("panel-text"),
    diagnostics: document.getElementById("panel-diagnostics"),
  },
  previewToolbarNote: document.getElementById("preview-toolbar-note"),
  zoomLabel: document.getElementById("zoom-label"),
  zoomButtons: Array.from(document.querySelectorAll(".zoom-btn")),
  zoomFitBtn: document.getElementById("zoom-fit-btn"),
  previewFrame: document.getElementById("preview-frame"),
  previewNotice: document.getElementById("preview-notice"),
  markdownToolbarNote: document.getElementById("markdown-toolbar-note"),
  markdownNotice: document.getElementById("markdown-notice"),
  markdownOutput: document.getElementById("markdown-output"),
  textToolbarNote: document.getElementById("text-toolbar-note"),
  textNotice: document.getElementById("text-notice"),
  textOutput: document.getElementById("text-output"),
  jsonOutput: document.getElementById("json-output"),
  diagSchemaNote: document.getElementById("diag-schema-note"),
  diagSummaryTitle: document.getElementById("diag-summary-title"),
  diagWarningsTitle: document.getElementById("diag-warnings-title"),
  diagMetadataTitle: document.getElementById("diag-metadata-title"),
  diagFeaturesTitle: document.getElementById("diag-features-title"),
  diagRawJsonSummary: document.getElementById("diag-raw-json-summary"),
  diagBadges: document.getElementById("diag-badges"),
  diagStats: document.getElementById("diag-stats"),
  diagWarnings: document.getElementById("diag-warnings"),
  diagMetadata: document.getElementById("diag-metadata"),
  diagFeatures: document.getElementById("diag-features"),
  copyHtmlBtn: document.getElementById("copy-html-btn"),
  downloadHtmlBtn: document.getElementById("download-html-btn"),
  copyMdBtn: document.getElementById("copy-md-btn"),
  downloadMdBtn: document.getElementById("download-md-btn"),
  copyTextBtn: document.getElementById("copy-text-btn"),
  downloadTextBtn: document.getElementById("download-text-btn"),
  copyJsonBtn: document.getElementById("copy-json-btn"),
  downloadJsonBtn: document.getElementById("download-json-btn"),
};

const previewCssUrl = new URL("./src/preview.css", window.location.href).href;

let worker = null;
let requestCounter = 0;
let activeLoadToken = 0;
let activeSampleId = null;
let currentLang = "en";
let currentZoom = "100";
let loadedSamples = [];
let limits = { maxInputBytes: 32 * 1024 * 1024, maxExportOutputBytes: 16 * 1024 * 1024 };
let currentDoc = null;
const pending = new Map();

function t() {
  return getStrings(currentLang);
}

function updateLimitHint() {
  elements.limitHint.textContent = t().limitHint(
    formatBytes(limits.maxInputBytes),
    formatBytes(limits.maxExportOutputBytes),
  );
}

function ensureWorker() {
  if (worker) return worker;
  worker = new Worker(new URL("./worker.mjs", import.meta.url), { type: "module" });
  worker.addEventListener("message", (event) => {
    const payload = event.data || {};
    const entry = pending.get(payload.id);
    if (!entry) return;
    pending.delete(payload.id);
    if (payload.limits) {
      limits = payload.limits;
      updateLimitHint();
    }
    if (payload.ok) {
      entry.resolve(payload);
    } else {
      entry.reject(payload.error || new Error("Worker request failed"));
    }
  });
  worker.addEventListener("error", (event) => {
    const err = new Error(event.message || "Web Worker error");
    for (const entry of pending.values()) {
      entry.reject(err);
    }
    pending.clear();
  });
  return worker;
}

function callWorker(type, payload = {}, transfer = []) {
  const id = ++requestCounter;
  const instance = ensureWorker();
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    instance.postMessage({ id, type, ...payload }, transfer);
  });
}

function setActiveTab(name) {
  for (const button of elements.tabButtons) {
    const selected = button.dataset.tab === name;
    button.setAttribute("aria-selected", String(selected));
  }
  for (const [panelName, panel] of Object.entries(elements.panels)) {
    panel.hidden = panelName !== name;
  }
}

function updatePreviewIframe() {
  if (!currentDoc) return;
  const html = currentDoc.htmlError ? "" : currentDoc.html;
  elements.previewFrame.srcdoc = buildPreviewSrcdoc(
    html,
    previewCssUrl,
    currentZoom,
    t().emptyPreview,
  );
}

function setZoom(zoom) {
  currentZoom = normalizeZoom(zoom);
  for (const button of elements.zoomButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.zoom === currentZoom));
  }
  updatePreviewIframe();
}

function applyLanguage(lang) {
  currentLang = normalizeLang(lang);
  document.documentElement.lang = currentLang;
  const s = t();

  for (const button of elements.langButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.lang === currentLang));
  }

  elements.brandSubtitle.textContent = s.brandSubtitle;
  elements.privacyPillText.textContent = s.privacyPill;
  elements.openLocalTitle.textContent = s.openLocalTitle;
  elements.dropTitle.textContent = s.dropTitle;
  elements.dropSubtitle.textContent = s.dropSubtitle;
  elements.chooseFileBtn.textContent = s.chooseFile;
  elements.samplesTitle.textContent = s.samplesTitle;
  elements.samplesSubtitle.textContent = s.samplesSubtitle;
  elements.overviewTitle.textContent = s.overviewTitle;
  elements.outlineHeading.textContent = s.outlineHeading;
  elements.metadataHeading.textContent = s.metadataHeading;
  elements.privacyTitle.textContent = s.privacyTitle;
  elements.privacyCopy.textContent = s.privacyCopy;

  elements.statLabelParagraphs.textContent = s.statParagraphs;
  elements.statLabelTables.textContent = s.statTables;
  elements.statLabelChars.textContent = s.statChars;
  elements.statLabelImages.textContent = s.statImages;
  elements.incompleteTitle.textContent = s.incompleteTitle;
  elements.jumpDiagnosticsBtn.textContent = s.viewDiagnostics;

  elements.tabPreview.textContent = s.tabPreview;
  elements.tabMarkdown.textContent = s.tabMarkdown;
  elements.tabText.textContent = s.tabText;
  elements.tabDiagnosticsLabel.textContent = s.tabDiagnostics;

  elements.previewToolbarNote.textContent = s.previewNote;
  elements.zoomLabel.textContent = s.zoomLabel;
  elements.zoomFitBtn.textContent = s.zoomFit;
  elements.copyHtmlBtn.textContent = s.copyHtml;
  elements.downloadHtmlBtn.textContent = s.downloadHtml;
  elements.markdownToolbarNote.textContent = s.markdownNote;
  elements.copyMdBtn.textContent = s.copyMd;
  elements.downloadMdBtn.textContent = s.downloadMd;
  elements.textToolbarNote.textContent = s.textNote;
  elements.copyTextBtn.textContent = s.copyText;
  elements.downloadTextBtn.textContent = s.downloadText;
  elements.copyJsonBtn.textContent = s.copyJson;
  elements.downloadJsonBtn.textContent = s.downloadJson;

  elements.diagSummaryTitle.textContent = s.diagSummaryTitle;
  elements.diagWarningsTitle.textContent = s.diagWarningsTitle;
  elements.diagMetadataTitle.textContent = s.diagMetadataTitle;
  elements.diagFeaturesTitle.textContent = s.diagFeaturesTitle;
  elements.diagRawJsonSummary.textContent = s.diagRawJsonSummary;

  updateLimitHint();
  if (loadedSamples.length > 0) {
    renderSampleList(loadedSamples);
    updateActiveSampleUI();
  }
  if (currentDoc) {
    renderLoadedDocument(currentDoc);
  }
}

function hideError() {
  elements.errorBanner.hidden = true;
}

function showError(error) {
  const formatted = formatError(error, limits.maxInputBytes);
  elements.errorTitle.textContent = formatted.title;
  if (formatted.code) {
    elements.errorCode.textContent = formatted.code;
    elements.errorCode.hidden = false;
  } else {
    elements.errorCode.hidden = true;
  }
  elements.errorMessage.textContent = formatted.message;
  if (formatted.detail) {
    elements.errorDetail.textContent = formatted.detail;
    elements.errorDetail.hidden = false;
  } else {
    elements.errorDetail.hidden = true;
  }
  elements.errorBanner.hidden = false;
}

function setExportButtonsEnabled(enabled) {
  const htmlOk = enabled && Boolean(currentDoc?.html && !currentDoc?.htmlError);
  const mdOk = enabled && Boolean(currentDoc?.markdown && !currentDoc?.markdownError);
  const textOk = enabled && Boolean(currentDoc?.text && !currentDoc?.textError);
  const jsonOk = enabled && Boolean(currentDoc?.prettyJson);

  elements.copyHtmlBtn.disabled = !htmlOk;
  elements.downloadHtmlBtn.disabled = !htmlOk;
  elements.copyMdBtn.disabled = !mdOk;
  elements.downloadMdBtn.disabled = !mdOk;
  elements.copyTextBtn.disabled = !textOk;
  elements.downloadTextBtn.disabled = !textOk;
  elements.copyJsonBtn.disabled = !jsonOk;
  elements.downloadJsonBtn.disabled = !jsonOk;
}

function renderNotice(node, error) {
  if (!error) {
    node.hidden = true;
    node.textContent = "";
    return;
  }
  const formatted = formatError(error, limits.maxInputBytes);
  node.textContent = formatted.code
    ? `${formatted.code}: ${formatted.message}`
    : formatted.message;
  node.hidden = false;
}

function createBadge(text, variant = "neutral") {
  const span = document.createElement("span");
  span.className = `badge badge-${variant}`;
  span.textContent = text;
  return span;
}

function renderSidebarOverview(summary, htmlFragment) {
  const s = t();
  const headings = extractHeadings(htmlFragment);
  if (headings.length === 0) {
    const li = document.createElement("li");
    li.className = "empty-note";
    li.textContent = s.noOutline;
    elements.sidebarOutline.replaceChildren(li);
  } else {
    elements.sidebarOutline.replaceChildren(
      ...headings.slice(0, 14).map((item) => {
        const li = document.createElement("li");
        li.className = `outline-item outline-level-${item.level}`;
        li.textContent = item.text;
        li.title = item.text;
        return li;
      }),
    );
  }

  const keyMeta = summary.coreProperties.filter((entry) =>
    ["title", "creator", "subject", "last_modified_by", "modified", "created"].includes(entry.key),
  );
  if (keyMeta.length === 0) {
    const empty = document.createElement("p");
    empty.className = "empty-note";
    empty.textContent = s.noKeyMetadata;
    elements.sidebarMetadata.replaceChildren(empty);
  } else {
    elements.sidebarMetadata.replaceChildren(
      ...keyMeta.map((entry) => {
        const row = document.createElement("div");
        row.className = "sidebar-meta-row";
        const dt = document.createElement("dt");
        dt.textContent = entry.key;
        const dd = document.createElement("dd");
        dd.textContent = entry.value;
        row.append(dt, dd);
        return row;
      }),
    );
  }
}

function renderDiagnostics(summary, prettyJson) {
  const s = t();
  elements.diagSchemaNote.textContent = s.diagSchemaNote(summary.schemaVersion ?? "unknown");

  elements.diagBadges.replaceChildren(
    createBadge(summary.format, "format"),
    createBadge(`schema v${summary.schemaVersion ?? "?"}`, "neutral"),
    createBadge(
      summary.packagePreserving ? s.editableRust : s.readOnlyPkg,
      summary.packagePreserving ? "ok" : "neutral",
    ),
    createBadge(
      summary.warnings.length === 0
        ? s.noWarningsBadge
        : s.warningCount(summary.warnings.length),
      summary.incompleteWarnings.length > 0
        ? "error"
        : summary.warnings.length > 0
          ? "warn"
          : "ok",
    ),
  );

  const statItems = [
    [s.statParagraphs, summary.stats.paragraphs],
    [s.statTables, summary.stats.tables],
    [s.statChars, summary.stats.textChars],
    [s.statImages, summary.stats.figures],
    ["Fields", summary.stats.fields],
    ["Hyperlinks", summary.stats.hyperlinks],
    ["Comments", summary.stats.comments],
    ["Footnotes", summary.stats.footnotes],
    ["Endnotes", summary.stats.endnotes],
  ];
  elements.diagStats.replaceChildren(
    ...statItems.map(([label, value]) => {
      const card = document.createElement("div");
      card.className = "stat-card";
      const lbl = document.createElement("span");
      lbl.className = "stat-card-label";
      lbl.textContent = label;
      const val = document.createElement("strong");
      val.className = "stat-card-value";
      val.textContent = formatNumber(value);
      card.append(lbl, val);
      return card;
    }),
  );

  if (summary.warnings.length === 0) {
    const p = document.createElement("p");
    p.className = "empty-note";
    p.textContent = s.noWarnings;
    elements.diagWarnings.replaceChildren(p);
  } else {
    elements.diagWarnings.replaceChildren(
      ...summary.warnings.map((warning) => {
        const card = document.createElement("div");
        card.className = `warning-card severity-${warning.severity}`;
        const head = document.createElement("div");
        head.className = "warning-card-head";
        const badgeVariant = warning.severity === "content-loss"
          ? "error"
          : warning.severity === "readonly"
            ? "neutral"
            : "warn";
        head.append(
          createBadge(warning.badge, badgeVariant),
          createBadge(warning.category, "neutral"),
        );
        const kindCode = document.createElement("code");
        kindCode.textContent = warning.kind;
        head.append(kindCode);

        const detail = document.createElement("p");
        detail.className = "warning-card-detail";
        detail.textContent = warning.detail;
        card.append(head, detail);
        return card;
      }),
    );
  }

  const allMeta = [
    ...summary.coreProperties,
    ...summary.customProperties.map((item) => ({
      key: `custom:${item.key}`,
      value: item.value,
    })),
  ];
  if (allMeta.length === 0) {
    const p = document.createElement("p");
    p.className = "empty-note";
    p.textContent = s.noMetadata;
    elements.diagMetadata.replaceChildren(p);
  } else {
    const table = document.createElement("table");
    table.className = "meta-table";
    const tbody = document.createElement("tbody");
    for (const row of allMeta) {
      const tr = document.createElement("tr");
      const th = document.createElement("th");
      th.textContent = row.key;
      const td = document.createElement("td");
      td.textContent = row.value;
      tr.append(th, td);
      tbody.append(tr);
    }
    table.append(tbody);
    elements.diagMetadata.replaceChildren(table);
  }

  if (summary.features.length === 0) {
    const p = document.createElement("p");
    p.className = "empty-note";
    p.textContent = s.noFeatures;
    elements.diagFeatures.replaceChildren(p);
  } else {
    elements.diagFeatures.replaceChildren(
      ...summary.features.map((item) => {
        const chip = document.createElement("span");
        chip.className = "feature-chip";
        chip.textContent = item.label;
        return chip;
      }),
    );
  }

  elements.jsonOutput.textContent = prettyJson;
}

function renderLoadedDocument(docState) {
  const s = t();
  const summary = docState.summary;
  const sourceLabel = docState.sampleTitle
    ? s.sampleSource(docState.sampleTitle)
    : s.localFileSource;

  elements.docName.textContent = docState.name;
  elements.docMeta.textContent = s.parsedMeta(
    sourceLabel,
    formatBytes(docState.byteLength),
    docState.elapsedMs,
  );
  elements.formatBadge.textContent = summary.format;
  elements.formatBadge.className = "badge badge-format";
  elements.formatBadge.hidden = false;

  elements.quickParagraphs.textContent = formatNumber(summary.stats.paragraphs);
  elements.quickTables.textContent = formatNumber(summary.stats.tables);
  elements.quickChars.textContent = formatNumber(summary.stats.textChars);
  elements.quickFigures.textContent = formatNumber(summary.stats.figures);

  if (summary.warnings.length > 0) {
    elements.warningPill.textContent = s.warningCount(summary.warnings.length);
    elements.warningPill.className = summary.incompleteWarnings.length > 0
      ? "badge badge-error badge-button"
      : "badge badge-warn badge-button";
    elements.warningPill.hidden = false;
    elements.tabWarningCount.textContent = String(summary.warnings.length);
    elements.tabWarningCount.hidden = false;
  } else {
    elements.warningPill.hidden = true;
    elements.tabWarningCount.hidden = true;
  }

  if (summary.incompleteWarnings.length > 0) {
    const kinds = summary.incompleteWarnings.map((w) => w.kind).join(", ");
    elements.contentLossMessage.textContent = s.incompleteMessage(
      summary.incompleteWarnings.length,
      kinds,
    );
    elements.contentLossBanner.hidden = false;
  } else {
    elements.contentLossBanner.hidden = true;
  }

  renderNotice(elements.previewNotice, docState.htmlError);
  updatePreviewIframe();

  renderNotice(elements.markdownNotice, docState.markdownError);
  elements.markdownOutput.textContent = docState.markdownError ? "" : docState.markdown;

  renderNotice(elements.textNotice, docState.textError);
  elements.textOutput.textContent = docState.textError ? "" : docState.text;

  renderSidebarOverview(summary, docState.htmlError ? "" : docState.html);
  renderDiagnostics(summary, docState.prettyJson);
  setExportButtonsEnabled(true);
}

function updateActiveSampleUI() {
  for (const button of elements.sampleList.querySelectorAll(".sample-item")) {
    button.classList.toggle("is-active", button.dataset.sampleId === activeSampleId);
  }
}

async function openBytes(name, sampleTitle, arrayBuffer, sampleId = null) {
  const token = ++activeLoadToken;
  activeSampleId = sampleId;
  updateActiveSampleUI();
  hideError();
  elements.docName.textContent = name;
  elements.docMeta.textContent = t().parsingMeta(formatBytes(arrayBuffer.byteLength));

  try {
    const response = await callWorker("parse", { buffer: arrayBuffer }, [arrayBuffer]);
    if (token !== activeLoadToken) return;
    const parsed = response.result;
    currentDoc = {
      name,
      sampleTitle,
      byteLength: parsed.byteLength,
      elapsedMs: parsed.elapsedMs,
      html: parsed.html,
      htmlError: parsed.htmlError,
      markdown: parsed.markdown,
      markdownError: parsed.markdownError,
      text: parsed.text,
      textError: parsed.textError,
      prettyJson: JSON.stringify(parsed.report, null, 2),
      summary: summarizeReport(parsed.report),
    };
    renderLoadedDocument(currentDoc);
  } catch (error) {
    if (token !== activeLoadToken) return;
    const sourceLabel = sampleTitle ? t().sampleSource(sampleTitle) : t().localFileSource;
    elements.docMeta.textContent = t().parseFailedMeta(sourceLabel);
    showError(error);
  }
}

async function openLocalFile(file) {
  const check = validateFileInput(file, limits.maxInputBytes);
  if (!check.ok) {
    showError(check.error);
    return;
  }
  const buffer = await file.arrayBuffer();
  await openBytes(file.name, null, buffer, null);
}

async function openSample(sample) {
  try {
    hideError();
    const response = await fetch(`./samples/${encodeURIComponent(sample.file)}`, {
      cache: "no-cache",
    });
    if (!response.ok) {
      throw new Error(`Failed to fetch sample "${sample.file}" (HTTP ${response.status}).`);
    }
    const buffer = await response.arrayBuffer();
    const title = currentLang === "ko" && sample.titleKo ? sample.titleKo : sample.title;
    await openBytes(sample.file, title, buffer, sample.id);
  } catch (error) {
    showError(error);
  }
}

function renderSampleList(samples) {
  elements.sampleList.replaceChildren(
    ...samples.map((sample) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "sample-item";
      btn.dataset.sampleId = sample.id;

      const top = document.createElement("div");
      top.className = "sample-item-top";
      const title = document.createElement("span");
      title.className = "sample-item-title";
      title.textContent = currentLang === "ko" && sample.titleKo ? sample.titleKo : sample.title;
      const badge = createBadge(sample.format, "format");
      top.append(title, badge);

      const desc = document.createElement("span");
      desc.className = "sample-item-desc";
      desc.textContent =
        currentLang === "ko" && sample.descriptionKo
          ? sample.descriptionKo
          : sample.description;

      btn.append(top, desc);
      btn.addEventListener("click", () => {
        void openSample(sample);
      });
      return btn;
    }),
  );
}

async function copyWithFeedback(button, text) {
  const original = button.textContent;
  try {
    await navigator.clipboard.writeText(text);
    button.textContent = t().copied;
  } catch {
    button.textContent = t().copyUnavailable;
  }
  window.setTimeout(() => {
    button.textContent = original;
  }, 1500);
}

function downloadText(filename, content, mimeType) {
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  document.body.append(link);
  link.click();
  link.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function bindEvents() {
  for (const button of elements.langButtons) {
    button.addEventListener("click", () => applyLanguage(button.dataset.lang));
  }

  for (const button of elements.zoomButtons) {
    button.addEventListener("click", () => setZoom(button.dataset.zoom));
  }

  for (const button of elements.tabButtons) {
    button.addEventListener("click", () => setActiveTab(button.dataset.tab));
    button.addEventListener("keydown", (event) => {
      const index = elements.tabButtons.indexOf(button);
      if (event.key === "ArrowRight") {
        event.preventDefault();
        const next = elements.tabButtons[(index + 1) % elements.tabButtons.length];
        next.focus();
        setActiveTab(next.dataset.tab);
      } else if (event.key === "ArrowLeft") {
        event.preventDefault();
        const prev = elements.tabButtons[
          (index - 1 + elements.tabButtons.length) % elements.tabButtons.length
        ];
        prev.focus();
        setActiveTab(prev.dataset.tab);
      }
    });
  }

  elements.jumpDiagnosticsBtn.addEventListener("click", () => setActiveTab("diagnostics"));
  elements.warningPill.addEventListener("click", () => setActiveTab("diagnostics"));

  elements.chooseFileBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    elements.fileInput.click();
  });
  elements.dropzone.addEventListener("click", () => elements.fileInput.click());
  elements.dropzone.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      elements.fileInput.click();
    }
  });
  elements.fileInput.addEventListener("change", () => {
    const file = elements.fileInput.files?.[0];
    if (file) {
      void openLocalFile(file);
    }
    elements.fileInput.value = "";
  });

  elements.dropzone.addEventListener("dragover", (event) => {
    event.preventDefault();
    elements.dropzone.classList.add("is-dragover");
  });
  elements.dropzone.addEventListener("dragleave", () => {
    elements.dropzone.classList.remove("is-dragover");
  });
  elements.dropzone.addEventListener("drop", (event) => {
    event.preventDefault();
    elements.dropzone.classList.remove("is-dragover");
    const file = event.dataTransfer?.files?.[0];
    if (file) {
      void openLocalFile(file);
    }
  });

  elements.copyHtmlBtn.addEventListener("click", () => {
    if (currentDoc?.html) void copyWithFeedback(elements.copyHtmlBtn, currentDoc.html);
  });
  elements.downloadHtmlBtn.addEventListener("click", () => {
    if (currentDoc?.html) {
      downloadText(
        sanitizeDownloadName(currentDoc.name, ".html"),
        currentDoc.html,
        "text/html;charset=utf-8",
      );
    }
  });

  elements.copyMdBtn.addEventListener("click", () => {
    if (currentDoc?.markdown) void copyWithFeedback(elements.copyMdBtn, currentDoc.markdown);
  });
  elements.downloadMdBtn.addEventListener("click", () => {
    if (currentDoc?.markdown) {
      downloadText(
        sanitizeDownloadName(currentDoc.name, ".md"),
        currentDoc.markdown,
        "text/markdown;charset=utf-8",
      );
    }
  });

  elements.copyTextBtn.addEventListener("click", () => {
    if (currentDoc?.text) void copyWithFeedback(elements.copyTextBtn, currentDoc.text);
  });
  elements.downloadTextBtn.addEventListener("click", () => {
    if (currentDoc?.text) {
      downloadText(
        sanitizeDownloadName(currentDoc.name, ".txt"),
        currentDoc.text,
        "text/plain;charset=utf-8",
      );
    }
  });

  elements.copyJsonBtn.addEventListener("click", () => {
    if (currentDoc?.prettyJson) void copyWithFeedback(elements.copyJsonBtn, currentDoc.prettyJson);
  });
  elements.downloadJsonBtn.addEventListener("click", () => {
    if (currentDoc?.prettyJson) {
      downloadText(
        sanitizeDownloadName(currentDoc.name, ".report.json"),
        currentDoc.prettyJson,
        "application/json;charset=utf-8",
      );
    }
  });
}

async function bootstrap() {
  bindEvents();
  applyLanguage("en");
  try {
    await callWorker("init");
    const response = await fetch("./samples/manifest.json", { cache: "no-cache" });
    if (!response.ok) {
      throw new Error(`Could not load sample manifest (HTTP ${response.status}).`);
    }
    const manifest = await response.json();
    loadedSamples = Array.isArray(manifest.samples) ? manifest.samples : [];
    renderSampleList(loadedSamples);
    if (loadedSamples.length > 0) {
      await openSample(loadedSamples[0]);
    } else {
      elements.docName.textContent = t().choosePrompt;
      elements.docMeta.textContent = t().choosePromptMeta;
    }
  } catch (error) {
    elements.docName.textContent = t().initFailed;
    elements.docMeta.textContent = t().initFailedMeta;
    showError(error);
  }
}

void bootstrap();
