import {
  buildPreviewSrcdoc,
  extractHeadings,
  formatBytes,
  formatError,
  formatNumber,
  normalizeZoom,
  sanitizeDownloadName,
  stepZoom,
  summarizeReport,
  validateFileInput,
} from "./format.mjs";
import { getStrings, normalizeLang } from "./i18n.mjs";

const MOBILE_BREAKPOINT = 768;

const elements = {
  fileInput: document.getElementById("file-input"),
  brandLink: document.getElementById("brand-link"),
  docIndicator: document.getElementById("doc-indicator"),
  sidebarCloseBtn: document.getElementById("sidebar-close-btn"),
  sidebarBackdrop: document.getElementById("sidebar-backdrop"),
  outlineSidebar: document.getElementById("outline-sidebar"),
  docName: document.getElementById("doc-name"),
  formatBadge: document.getElementById("format-badge"),
  privacyPillText: document.getElementById("privacy-pill-text"),
  langButtons: Array.from(document.querySelectorAll("[data-lang]")),

  ribbonBar: document.getElementById("ribbon-bar"),
  ribbonCollapseBtn: document.getElementById("ribbon-collapse-btn"),
  ribbonTabs: Array.from(document.querySelectorAll("[data-ribbon]")),
  ribbonTabFile: document.getElementById("ribbon-tab-file"),
  ribbonTabHome: document.getElementById("ribbon-tab-home"),
  ribbonTabView: document.getElementById("ribbon-tab-view"),
  ribbonTabDiagnosticsLabel: document.getElementById("ribbon-tab-diagnostics-label"),
  ribbonWarningCount: document.getElementById("ribbon-warning-count"),
  ribbonPanels: {
    file: document.getElementById("ribbon-panel-file"),
    home: document.getElementById("ribbon-panel-home"),
    view: document.getElementById("ribbon-panel-view"),
    diagnostics: document.getElementById("ribbon-panel-diagnostics"),
  },

  ribbonOpenBtn: document.getElementById("ribbon-open-btn"),
  fileOpenBtn: document.getElementById("file-open-btn"),
  samplesMenuBtn: document.getElementById("samples-menu-btn"),
  samplesDropdown: document.getElementById("samples-dropdown"),
  samplesMenuHeading: document.getElementById("samples-menu-heading"),
  samplesDropdownList: document.getElementById("samples-dropdown-list"),
  fileSampleButtons: document.getElementById("file-sample-buttons"),
  limitHint: document.getElementById("limit-hint"),
  localWorkerNote: document.getElementById("local-worker-note"),

  viewButtons: Array.from(document.querySelectorAll("[data-view]")),
  tabWarningCount: document.getElementById("tab-warning-count"),
  ribbonOutlineBtn: document.getElementById("ribbon-outline-btn"),
  ribbonPropertiesBtn: document.getElementById("ribbon-properties-btn"),
  viewOutlineBtn: document.getElementById("view-outline-btn"),
  viewRulerBtn: document.getElementById("view-ruler-btn"),
  ribbonCopyBtn: document.getElementById("ribbon-copy-btn"),
  downloadMenuBtn: document.getElementById("download-menu-btn"),
  downloadDropdown: document.getElementById("download-dropdown"),
  downloadHtmlBtn: document.getElementById("download-html-btn"),
  downloadMdBtn: document.getElementById("download-md-btn"),
  downloadTextBtn: document.getElementById("download-text-btn"),
  downloadJsonBtn: document.getElementById("download-json-btn"),

  ribbonOverflowBtn: document.getElementById("ribbon-overflow-btn"),
  ribbonOverflowMenu: document.getElementById("ribbon-overflow-menu"),
  overflowMenuHeading: document.getElementById("overflow-menu-heading"),
  overflowOutlineBtn: document.getElementById("overflow-outline-btn"),
  overflowPropertiesBtn: document.getElementById("overflow-properties-btn"),
  overflowCopyBtn: document.getElementById("overflow-copy-btn"),
  overflowDlHtmlBtn: document.getElementById("overflow-dl-html-btn"),
  overflowDlMdBtn: document.getElementById("overflow-dl-md-btn"),
  overflowDlTextBtn: document.getElementById("overflow-dl-text-btn"),
  overflowDlJsonBtn: document.getElementById("overflow-dl-json-btn"),

  diagJumpButtons: Array.from(document.querySelectorAll("[data-diag-target]")),
  diagRibbonCopyBtn: document.getElementById("diag-ribbon-copy-btn"),
  diagRibbonDownloadBtn: document.getElementById("diag-ribbon-download-btn"),

  lblRibbonOpen: document.getElementById("lbl-ribbon-open"),
  lblFileOpen: document.getElementById("lbl-file-open"),
  lblRibbonSamples: document.getElementById("lbl-ribbon-samples"),
  lblViewDocument: document.getElementById("lbl-view-document"),
  lblViewMarkdown: document.getElementById("lbl-view-markdown"),
  lblViewText: document.getElementById("lbl-view-text"),
  lblViewDiagnostics: document.getElementById("lbl-view-diagnostics"),
  lblRibbonOutline: document.getElementById("lbl-ribbon-outline"),
  lblRibbonProperties: document.getElementById("lbl-ribbon-properties"),
  lblRibbonCopy: document.getElementById("lbl-ribbon-copy"),
  lblRibbonDownload: document.getElementById("lbl-ribbon-download"),
  lblFileLicense: document.getElementById("lbl-file-license"),
  lblFileNotices: document.getElementById("lbl-file-notices"),
  lblDlHtml: document.getElementById("lbl-dl-html"),
  lblDlMd: document.getElementById("lbl-dl-md"),
  lblDlText: document.getElementById("lbl-dl-text"),
  lblDlJson: document.getElementById("lbl-dl-json"),
  lblOverflowOutline: document.getElementById("lbl-overflow-outline"),
  lblOverflowProperties: document.getElementById("lbl-overflow-properties"),
  lblOverflowCopy: document.getElementById("lbl-overflow-copy"),
  lblOverflowDlHtml: document.getElementById("lbl-overflow-dl-html"),
  lblOverflowDlMd: document.getElementById("lbl-overflow-dl-md"),
  lblOverflowDlText: document.getElementById("lbl-overflow-dl-text"),
  lblOverflowDlJson: document.getElementById("lbl-overflow-dl-json"),
  lblOverflowLicense: document.getElementById("lbl-overflow-license"),
  lblOverflowNotices: document.getElementById("lbl-overflow-notices"),
  lblZoomCompact: document.getElementById("lbl-zoom-compact"),
  lblZoomActual: document.getElementById("lbl-zoom-actual"),
  lblZoomLarge: document.getElementById("lbl-zoom-large"),
  lblZoomFit: document.getElementById("lbl-zoom-fit"),
  lblViewOutline: document.getElementById("lbl-view-outline"),
  lblViewRuler: document.getElementById("lbl-view-ruler"),
  lblDiagSummary: document.getElementById("lbl-diag-summary"),
  lblDiagWarnings: document.getElementById("lbl-diag-warnings"),
  lblDiagMetadata: document.getElementById("lbl-diag-metadata"),
  lblDiagFeatures: document.getElementById("lbl-diag-features"),
  lblDiagRaw: document.getElementById("lbl-diag-raw"),
  lblDiagCopyJson: document.getElementById("lbl-diag-copy-json"),
  lblDiagDlJson: document.getElementById("lbl-diag-dl-json"),

  navTitle: document.getElementById("nav-title"),
  navSubtabs: Array.from(document.querySelectorAll("[data-nav-tab]")),
  navTabHeadings: document.getElementById("nav-tab-headings"),
  navTabSamples: document.getElementById("nav-tab-samples"),
  navPanels: {
    headings: document.getElementById("nav-panel-headings"),
    samples: document.getElementById("nav-panel-samples"),
  },
  outlineHeading: document.getElementById("outline-heading"),
  summaryHeading: document.getElementById("summary-heading"),
  samplesQuickHeading: document.getElementById("samples-quick-heading"),
  sidebarOutline: document.getElementById("sidebar-outline"),
  sidebarSummary: document.getElementById("sidebar-summary"),
  sidebarMetadata: document.getElementById("sidebar-metadata"),
  sampleList: document.getElementById("sample-list"),

  errorBanner: document.getElementById("error-banner"),
  errorTitle: document.getElementById("error-title"),
  errorCode: document.getElementById("error-code"),
  errorMessage: document.getElementById("error-message"),
  errorDetail: document.getElementById("error-detail"),
  errorDismissBtn: document.getElementById("error-dismiss-btn"),
  contentLossBanner: document.getElementById("content-loss-banner"),
  incompleteTitle: document.getElementById("incomplete-title"),
  contentLossMessage: document.getElementById("content-loss-message"),
  jumpDiagnosticsBtn: document.getElementById("jump-diagnostics-btn"),

  panels: {
    preview: document.getElementById("panel-preview"),
    markdown: document.getElementById("panel-markdown"),
    text: document.getElementById("panel-text"),
    diagnostics: document.getElementById("panel-diagnostics"),
  },
  docRuler: document.getElementById("doc-ruler"),
  docRulerVertical: document.getElementById("doc-ruler-vertical"),
  docRulerTrack: document.getElementById("doc-ruler-track"),
  previewFrame: document.getElementById("preview-frame"),
  previewNotice: document.getElementById("preview-notice"),
  markdownToolbarNote: document.getElementById("markdown-toolbar-note"),
  markdownNotice: document.getElementById("markdown-notice"),
  markdownOutput: document.getElementById("markdown-output"),
  copyMdBtn: document.getElementById("copy-md-btn"),
  panelDlMdBtn: document.getElementById("panel-dl-md-btn"),
  textToolbarNote: document.getElementById("text-toolbar-note"),
  textNotice: document.getElementById("text-notice"),
  textOutput: document.getElementById("text-output"),
  copyTextBtn: document.getElementById("copy-text-btn"),
  panelDlTextBtn: document.getElementById("panel-dl-text-btn"),
  diagSchemaNote: document.getElementById("diag-schema-note"),
  copyJsonBtn: document.getElementById("copy-json-btn"),
  panelDlJsonBtn: document.getElementById("panel-dl-json-btn"),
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
  rawJsonDetails: document.getElementById("raw-json-details"),
  jsonOutput: document.getElementById("json-output"),

  dropOverlay: document.getElementById("drop-overlay"),
  dropOverlayTitle: document.getElementById("drop-overlay-title"),
  dropOverlaySubtitle: document.getElementById("drop-overlay-subtitle"),

  statusSummary: document.getElementById("status-summary"),
  statusSummaryCompact: document.getElementById("status-summary-compact"),
  statusWarningBtn: document.getElementById("status-warning-btn"),
  statusWarningFull: document.getElementById("status-warning-full"),
  statusWarningShort: document.getElementById("status-warning-short"),
  statusViewPreview: document.getElementById("status-view-preview"),
  statusViewMarkdown: document.getElementById("status-view-markdown"),
  statusViewText: document.getElementById("status-view-text"),
  statusViewDiagnostics: document.getElementById("status-view-diagnostics"),
  zoomButtons: Array.from(document.querySelectorAll(".zoom-btn")),
  zoomOutBtn: document.getElementById("zoom-out-btn"),
  zoomSlider: document.getElementById("zoom-slider"),
  zoomInBtn: document.getElementById("zoom-in-btn"),
  zoomValueBtn: document.getElementById("zoom-value-btn"),
  zoomFitStatusBtn: document.getElementById("zoom-fit-status-btn"),
};

const previewCssUrl = new URL("./src/preview.css", window.location.href).href;

let worker = null;
let requestCounter = 0;
let activeLoadToken = 0;
let activeSampleId = null;
let currentLang = "en";
let currentRibbon = "home";
let currentView = "preview";
let currentNavTab = "headings";
let currentZoom = window.innerWidth <= MOBILE_BREAKPOINT ? "fit" : "100";
let ribbonCollapsed = false;
let sidebarOpen = window.innerWidth >= 1024;
let rulerVisible = window.innerWidth > MOBILE_BREAKPOINT;
let dragDepth = 0;
let loadedSamples = [];
let limits = { maxInputBytes: 32 * 1024 * 1024, maxExportOutputBytes: 16 * 1024 * 1024 };
let currentDoc = null;
const pending = new Map();

function t() {
  return getStrings(currentLang);
}

function isMobileViewport() {
  return window.innerWidth <= MOBILE_BREAKPOINT;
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

function closeDropdowns() {
  elements.samplesDropdown.hidden = true;
  elements.samplesMenuBtn.setAttribute("aria-expanded", "false");
  elements.downloadDropdown.hidden = true;
  elements.downloadMenuBtn.setAttribute("aria-expanded", "false");
  elements.ribbonOverflowMenu.hidden = true;
  elements.ribbonOverflowBtn.setAttribute("aria-expanded", "false");
}

function toggleDropdown(menu, button) {
  const willOpen = menu.hidden;
  closeDropdowns();
  if (willOpen) {
    menu.hidden = false;
    button.setAttribute("aria-expanded", "true");
  }
}

function setRibbonCollapsed(collapsed) {
  ribbonCollapsed = Boolean(collapsed);
  elements.ribbonBar.hidden = ribbonCollapsed;
  elements.ribbonCollapseBtn.setAttribute("aria-expanded", String(!ribbonCollapsed));
  const title = ribbonCollapsed ? t().ribbonExpandTitle : t().ribbonCollapseTitle;
  elements.ribbonCollapseBtn.title = title;
  elements.ribbonCollapseBtn.setAttribute("aria-label", title);
  if (ribbonCollapsed) {
    closeDropdowns();
  }
}

function setSidebarOpen(open) {
  sidebarOpen = Boolean(open);
  elements.outlineSidebar.classList.toggle("is-collapsed", !sidebarOpen);
  elements.sidebarBackdrop.hidden = !(sidebarOpen && window.innerWidth < 1024);
  elements.ribbonOutlineBtn.setAttribute("aria-pressed", String(sidebarOpen));
  elements.viewOutlineBtn.setAttribute("aria-pressed", String(sidebarOpen));
}

function setNavTab(tab) {
  currentNavTab = tab === "samples" ? "samples" : "headings";
  for (const btn of elements.navSubtabs) {
    btn.setAttribute("aria-selected", String(btn.dataset.navTab === currentNavTab));
  }
  for (const [name, panel] of Object.entries(elements.navPanels)) {
    panel.hidden = name !== currentNavTab;
  }
}

function setRulerVisible(visible) {
  rulerVisible = Boolean(visible);
  elements.docRuler.hidden = !rulerVisible;
  elements.docRulerVertical.hidden = !rulerVisible;
  elements.viewRulerBtn.setAttribute("aria-pressed", String(rulerVisible));
}

function setActiveRibbon(name) {
  if (!elements.ribbonPanels[name]) return;
  currentRibbon = name;
  closeDropdowns();
  if (ribbonCollapsed) {
    setRibbonCollapsed(false);
  }
  for (const tab of elements.ribbonTabs) {
    tab.setAttribute("aria-selected", String(tab.dataset.ribbon === name));
  }
  for (const [panelName, panel] of Object.entries(elements.ribbonPanels)) {
    panel.hidden = panelName !== name;
  }
  if (name === "diagnostics") {
    setActiveView("diagnostics", { syncRibbon: false });
  }
}

function setActiveView(name, { syncRibbon = false } = {}) {
  if (!elements.panels[name]) return;
  currentView = name;
  closeDropdowns();
  for (const button of elements.viewButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.view === name));
  }
  for (const [panelName, panel] of Object.entries(elements.panels)) {
    panel.hidden = panelName !== name;
  }
  if (syncRibbon && name === "diagnostics") {
    setActiveRibbon("diagnostics");
  }
  updateActiveExportButtons();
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
  if (currentZoom === "fit") {
    elements.zoomValueBtn.textContent = t().zoomFit;
    elements.zoomSlider.value = "100";
  } else {
    elements.zoomValueBtn.textContent = `${currentZoom}%`;
    elements.zoomSlider.value = currentZoom;
  }
  elements.docRulerTrack.className = `doc-ruler-track zoom-${currentZoom}`;
  updatePreviewIframe();
}

function applyLanguage(lang) {
  currentLang = normalizeLang(lang);
  document.documentElement.lang = currentLang;
  const s = t();

  for (const button of elements.langButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.lang === currentLang));
  }

  elements.privacyPillText.textContent = s.privacyShort;
  elements.docIndicator.title = s.privacyTooltip;
  elements.brandLink.title = s.privacyTooltip;

  const collapseTitle = ribbonCollapsed ? s.ribbonExpandTitle : s.ribbonCollapseTitle;
  elements.ribbonCollapseBtn.title = collapseTitle;
  elements.ribbonCollapseBtn.setAttribute("aria-label", collapseTitle);
  elements.ribbonOverflowBtn.title = s.moreToolsTitle;
  elements.ribbonOverflowBtn.setAttribute("aria-label", s.moreToolsTitle);
  elements.overflowMenuHeading.textContent = s.moreToolsHeading;

  elements.ribbonTabFile.textContent = s.ribbonTabFile;
  elements.ribbonTabHome.textContent = s.ribbonTabHome;
  elements.ribbonTabView.textContent = s.ribbonTabView;
  elements.ribbonTabDiagnosticsLabel.textContent = s.ribbonTabDiagnostics;

  elements.lblRibbonOpen.textContent = s.btnOpen;
  elements.lblFileOpen.textContent = s.btnOpen;
  elements.lblRibbonSamples.textContent = s.btnSamples;
  elements.lblViewDocument.textContent = s.btnDocument;
  elements.lblViewMarkdown.textContent = s.btnMarkdown;
  elements.lblViewText.textContent = s.btnPlainText;
  elements.lblViewDiagnostics.textContent = s.btnDiagnostics;
  elements.lblRibbonOutline.textContent = s.btnOutline;
  elements.lblRibbonProperties.textContent = s.btnProperties;
  elements.lblRibbonCopy.textContent = s.btnCopy;
  elements.lblRibbonDownload.textContent = s.btnDownload;
  elements.lblFileLicense.textContent = s.btnLicense;
  elements.lblFileNotices.textContent = s.btnNotices;
  elements.lblDlHtml.textContent = s.downloadHtmlItem;
  elements.lblDlMd.textContent = s.downloadMdItem;
  elements.lblDlText.textContent = s.downloadTextItem;
  elements.lblDlJson.textContent = s.downloadJsonItem;
  elements.lblOverflowOutline.textContent = s.btnOutline;
  elements.lblOverflowProperties.textContent = s.btnProperties;
  elements.lblOverflowCopy.textContent = s.btnCopy;
  elements.lblOverflowDlHtml.textContent = s.downloadHtmlItem;
  elements.lblOverflowDlMd.textContent = s.downloadMdItem;
  elements.lblOverflowDlText.textContent = s.downloadTextItem;
  elements.lblOverflowDlJson.textContent = s.downloadJsonItem;
  elements.lblOverflowLicense.textContent = s.btnLicense;
  elements.lblOverflowNotices.textContent = s.btnNotices;
  elements.samplesMenuHeading.textContent = s.samplesMenuHeading;

  elements.lblZoomCompact.textContent = s.zoomCompact;
  elements.lblZoomActual.textContent = s.zoomActual;
  elements.lblZoomLarge.textContent = s.zoomLarge;
  elements.lblZoomFit.textContent = s.zoomFit;
  elements.zoomFitStatusBtn.textContent = s.zoomFit;
  if (currentZoom === "fit") {
    elements.zoomValueBtn.textContent = s.zoomFit;
  }
  elements.lblViewOutline.textContent = s.btnOutline;
  elements.lblViewRuler.textContent = s.btnRuler;
  elements.localWorkerNote.textContent = s.localWorkerNote;

  elements.lblDiagSummary.textContent = s.diagJumpSummary;
  elements.lblDiagWarnings.textContent = s.diagJumpWarnings;
  elements.lblDiagMetadata.textContent = s.diagJumpMetadata;
  elements.lblDiagFeatures.textContent = s.diagJumpFeatures;
  elements.lblDiagRaw.textContent = s.diagJumpRaw;
  elements.lblDiagCopyJson.textContent = s.copyJson;
  elements.lblDiagDlJson.textContent = s.downloadJson;

  elements.navTitle.textContent = s.navTitle;
  elements.navTabHeadings.textContent = s.navTabHeadings;
  elements.navTabSamples.textContent = s.navTabSamples;
  elements.outlineHeading.textContent = s.outlineHeading;
  elements.summaryHeading.textContent = s.summaryHeading;
  elements.samplesQuickHeading.textContent = s.samplesQuickHeading;

  elements.incompleteTitle.textContent = s.incompleteTitle;
  elements.jumpDiagnosticsBtn.textContent = s.viewDiagnostics;

  elements.markdownToolbarNote.textContent = s.markdownNote;
  elements.copyMdBtn.textContent = s.copyMd;
  elements.panelDlMdBtn.textContent = s.downloadMd;
  elements.textToolbarNote.textContent = s.textNote;
  elements.copyTextBtn.textContent = s.copyText;
  elements.panelDlTextBtn.textContent = s.downloadText;
  elements.copyJsonBtn.textContent = s.copyJson;
  elements.panelDlJsonBtn.textContent = s.downloadJson;

  elements.diagSummaryTitle.textContent = s.diagSummaryTitle;
  elements.diagWarningsTitle.textContent = s.diagWarningsTitle;
  elements.diagMetadataTitle.textContent = s.diagMetadataTitle;
  elements.diagFeaturesTitle.textContent = s.diagFeaturesTitle;
  elements.diagRawJsonSummary.textContent = s.diagRawJsonSummary;

  elements.dropOverlayTitle.textContent = s.dropOverlayTitle;
  elements.dropOverlaySubtitle.textContent = s.dropOverlaySubtitle;

  elements.statusViewPreview.title = s.btnDocument;
  elements.statusViewPreview.setAttribute("aria-label", s.btnDocument);
  elements.statusViewMarkdown.title = s.btnMarkdown;
  elements.statusViewMarkdown.setAttribute("aria-label", s.btnMarkdown);
  elements.statusViewText.title = s.btnPlainText;
  elements.statusViewText.setAttribute("aria-label", s.btnPlainText);
  elements.statusViewDiagnostics.title = s.btnDiagnostics;
  elements.statusViewDiagnostics.setAttribute("aria-label", s.btnDiagnostics);

  updateLimitHint();
  if (loadedSamples.length > 0) {
    renderSampleLists(loadedSamples);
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

function activeViewPayload() {
  if (!currentDoc) return null;
  if (currentView === "markdown") {
    return currentDoc.markdown && !currentDoc.markdownError
      ? {
          content: currentDoc.markdown,
          ext: ".md",
          mime: "text/markdown;charset=utf-8",
        }
      : null;
  }
  if (currentView === "text") {
    return currentDoc.text && !currentDoc.textError
      ? {
          content: currentDoc.text,
          ext: ".txt",
          mime: "text/plain;charset=utf-8",
        }
      : null;
  }
  if (currentView === "diagnostics") {
    return currentDoc.prettyJson
      ? {
          content: currentDoc.prettyJson,
          ext: ".report.json",
          mime: "application/json;charset=utf-8",
        }
      : null;
  }
  return currentDoc.html && !currentDoc.htmlError
    ? {
        content: currentDoc.html,
        ext: ".html",
        mime: "text/html;charset=utf-8",
      }
    : null;
}

function updateActiveExportButtons() {
  const htmlOk = Boolean(currentDoc?.html && !currentDoc?.htmlError);
  const mdOk = Boolean(currentDoc?.markdown && !currentDoc?.markdownError);
  const textOk = Boolean(currentDoc?.text && !currentDoc?.textError);
  const jsonOk = Boolean(currentDoc?.prettyJson);
  const anyOk = htmlOk || mdOk || textOk || jsonOk;
  const activeOk = Boolean(activeViewPayload());

  elements.ribbonCopyBtn.disabled = !activeOk;
  elements.overflowCopyBtn.disabled = !activeOk;
  elements.downloadMenuBtn.disabled = !anyOk;
  elements.downloadHtmlBtn.disabled = !htmlOk;
  elements.downloadMdBtn.disabled = !mdOk;
  elements.downloadTextBtn.disabled = !textOk;
  elements.downloadJsonBtn.disabled = !jsonOk;
  elements.overflowDlHtmlBtn.disabled = !htmlOk;
  elements.overflowDlMdBtn.disabled = !mdOk;
  elements.overflowDlTextBtn.disabled = !textOk;
  elements.overflowDlJsonBtn.disabled = !jsonOk;

  elements.copyMdBtn.disabled = !mdOk;
  elements.panelDlMdBtn.disabled = !mdOk;
  elements.copyTextBtn.disabled = !textOk;
  elements.panelDlTextBtn.disabled = !textOk;
  elements.copyJsonBtn.disabled = !jsonOk;
  elements.panelDlJsonBtn.disabled = !jsonOk;
  elements.diagRibbonCopyBtn.disabled = !jsonOk;
  elements.diagRibbonDownloadBtn.disabled = !jsonOk;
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

function createKvRow(label, value) {
  const row = document.createElement("div");
  row.className = "sidebar-meta-row";
  const dt = document.createElement("dt");
  dt.textContent = label;
  const dd = document.createElement("dd");
  dd.textContent = value;
  row.append(dt, dd);
  return row;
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
      ...headings.slice(0, 20).map((item) => {
        const li = document.createElement("li");
        li.className = `outline-item outline-level-${item.level}`;
        li.textContent = item.text;
        li.title = item.text;
        return li;
      }),
    );
  }

  elements.sidebarSummary.replaceChildren(
    createKvRow(s.statFormat, summary.format),
    createKvRow(s.statParagraphs, formatNumber(summary.stats.paragraphs)),
    createKvRow(s.statTables, formatNumber(summary.stats.tables)),
    createKvRow(s.statChars, formatNumber(summary.stats.textChars)),
    createKvRow(s.statImages, formatNumber(summary.stats.figures)),
    createKvRow(s.statWarnings, formatNumber(summary.warnings.length)),
  );

  const keyMeta = summary.coreProperties.filter((entry) =>
    ["title", "creator", "subject", "last_modified_by", "modified", "created"].includes(entry.key),
  );
  if (keyMeta.length === 0) {
    elements.sidebarMetadata.hidden = true;
    elements.sidebarMetadata.replaceChildren();
  } else {
    elements.sidebarMetadata.hidden = false;
    elements.sidebarMetadata.replaceChildren(
      ...keyMeta.map((entry) => createKvRow(entry.key, entry.value)),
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

  elements.docName.textContent = docState.name;
  elements.docName.title = docState.name;
  elements.formatBadge.textContent = summary.format;
  elements.formatBadge.hidden = false;

  elements.statusSummary.textContent = s.statusSummary(
    summary.format,
    formatNumber(summary.stats.paragraphs),
    formatNumber(summary.stats.tables),
    formatNumber(summary.stats.textChars),
  );
  elements.statusSummaryCompact.textContent = s.statusSummaryCompact(
    summary.format,
    formatNumber(summary.stats.paragraphs),
    formatNumber(summary.stats.tables),
  );

  const hasWarnings = summary.warnings.length > 0;
  const isDanger = summary.incompleteWarnings.length > 0;
  if (hasWarnings) {
    const fullLabel = s.warningCount(summary.warnings.length);
    const shortLabel = s.warningCountCompact(summary.warnings.length);
    elements.statusWarningFull.textContent = fullLabel;
    elements.statusWarningShort.textContent = shortLabel;
    elements.statusWarningBtn.title = fullLabel;
    elements.statusWarningBtn.classList.toggle("is-danger", isDanger);
    elements.statusWarningBtn.hidden = false;

    elements.tabWarningCount.textContent = String(summary.warnings.length);
    elements.tabWarningCount.hidden = false;
    elements.ribbonWarningCount.textContent = String(summary.warnings.length);
    elements.ribbonWarningCount.hidden = false;
  } else {
    elements.statusWarningBtn.hidden = true;
    elements.tabWarningCount.hidden = true;
    elements.ribbonWarningCount.hidden = true;
  }

  if (isDanger) {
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
  updateActiveExportButtons();
}

function updateActiveSampleUI() {
  for (const el of document.querySelectorAll("[data-sample-id]")) {
    el.classList.toggle("is-active", el.dataset.sampleId === activeSampleId);
  }
}

async function openBytes(name, sampleTitle, arrayBuffer, sampleId = null) {
  const token = ++activeLoadToken;
  activeSampleId = sampleId;
  updateActiveSampleUI();
  hideError();
  elements.docName.textContent = name;
  elements.statusSummary.textContent = t().statusParsing(formatBytes(arrayBuffer.byteLength));
  elements.statusSummaryCompact.textContent = "…";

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
    elements.statusSummary.textContent = t().statusFailed;
    elements.statusSummaryCompact.textContent = t().statusFailed;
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
  closeDropdowns();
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

function sampleLabel(sample) {
  return currentLang === "ko" && sample.titleKo ? sample.titleKo : sample.title;
}

function sampleDesc(sample) {
  return currentLang === "ko" && sample.descriptionKo
    ? sample.descriptionKo
    : sample.description;
}

function renderSampleLists(samples) {
  elements.sampleList.replaceChildren(
    ...samples.map((sample) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "sample-item";
      btn.dataset.sampleId = sample.id;

      const top = document.createElement("div");
      top.className = "sample-item-top";
      const label = document.createElement("span");
      label.className = "sample-item-label";
      label.textContent = sampleLabel(sample);
      const tag = document.createElement("span");
      tag.className = "format-mini-tag";
      tag.textContent = sample.format;
      top.append(label, tag);

      const desc = document.createElement("span");
      desc.className = "sample-item-desc";
      desc.textContent = sampleDesc(sample);

      btn.append(top, desc);
      btn.addEventListener("click", () => {
        void openSample(sample);
        if (window.innerWidth < 1024) setSidebarOpen(false);
      });
      return btn;
    }),
  );

  elements.samplesDropdownList.replaceChildren(
    ...samples.map((sample) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.role = "menuitem";
      btn.className = "dropdown-item";
      btn.dataset.sampleId = sample.id;

      const top = document.createElement("div");
      top.className = "dropdown-sample-top";
      const title = document.createElement("span");
      title.className = "dropdown-sample-title";
      title.textContent = sampleLabel(sample);
      const tag = document.createElement("span");
      tag.className = "format-mini-tag";
      tag.textContent = sample.format;
      top.append(title, tag);

      const desc = document.createElement("span");
      desc.className = "dropdown-sample-desc";
      desc.textContent = sampleDesc(sample);

      btn.append(top, desc);
      btn.addEventListener("click", () => {
        void openSample(sample);
      });
      return btn;
    }),
  );

  elements.fileSampleButtons.replaceChildren(
    ...samples.map((sample) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "ribbon-sample-pill";
      btn.dataset.sampleId = sample.id;

      const tag = document.createElement("span");
      tag.className = "format-mini-tag";
      tag.textContent = sample.format;
      const text = document.createElement("span");
      text.textContent = sample.file;
      btn.append(tag, text);
      btn.title = `${sampleLabel(sample)} — ${sampleDesc(sample)}`;
      btn.addEventListener("click", () => {
        void openSample(sample);
      });
      return btn;
    }),
  );
}

async function copyWithFeedback(labelNode, text) {
  const original = labelNode.textContent;
  try {
    await navigator.clipboard.writeText(text);
    labelNode.textContent = t().copied;
  } catch {
    labelNode.textContent = t().copyUnavailable;
  }
  window.setTimeout(() => {
    labelNode.textContent = original;
  }, 1400);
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

function triggerDownloadHtml() {
  if (currentDoc?.html && !currentDoc.htmlError) {
    downloadText(
      sanitizeDownloadName(currentDoc.name, ".html"),
      currentDoc.html,
      "text/html;charset=utf-8",
    );
  }
}

function triggerDownloadMd() {
  if (currentDoc?.markdown && !currentDoc.markdownError) {
    downloadText(
      sanitizeDownloadName(currentDoc.name, ".md"),
      currentDoc.markdown,
      "text/markdown;charset=utf-8",
    );
  }
}

function triggerDownloadText() {
  if (currentDoc?.text && !currentDoc.textError) {
    downloadText(
      sanitizeDownloadName(currentDoc.name, ".txt"),
      currentDoc.text,
      "text/plain;charset=utf-8",
    );
  }
}

function triggerDownloadJson() {
  if (currentDoc?.prettyJson) {
    downloadText(
      sanitizeDownloadName(currentDoc.name, ".report.json"),
      currentDoc.prettyJson,
      "application/json;charset=utf-8",
    );
  }
}

function jumpToDiagnostics(sectionId = null) {
  setActiveView("diagnostics");
  if (sectionId) {
    const target = document.getElementById(sectionId);
    if (sectionId === "diag-section-raw") {
      elements.rawJsonDetails.open = true;
    }
    target?.scrollIntoView({ behavior: "smooth", block: "start" });
  }
}

function hasFileDrag(event) {
  const types = event.dataTransfer?.types;
  if (!types) return false;
  return Array.from(types).includes("Files");
}

function bindEvents() {
  for (const button of elements.langButtons) {
    button.addEventListener("click", () => applyLanguage(button.dataset.lang));
  }

  elements.ribbonCollapseBtn.addEventListener("click", () => {
    setRibbonCollapsed(!ribbonCollapsed);
  });

  for (const tab of elements.ribbonTabs) {
    tab.addEventListener("click", () => setActiveRibbon(tab.dataset.ribbon));
    tab.addEventListener("keydown", (event) => {
      const idx = elements.ribbonTabs.indexOf(tab);
      if (event.key === "ArrowRight") {
        event.preventDefault();
        const next = elements.ribbonTabs[(idx + 1) % elements.ribbonTabs.length];
        next.focus();
        setActiveRibbon(next.dataset.ribbon);
      } else if (event.key === "ArrowLeft") {
        event.preventDefault();
        const prev = elements.ribbonTabs[
          (idx - 1 + elements.ribbonTabs.length) % elements.ribbonTabs.length
        ];
        prev.focus();
        setActiveRibbon(prev.dataset.ribbon);
      }
    });
  }

  for (const tab of elements.navSubtabs) {
    tab.addEventListener("click", () => setNavTab(tab.dataset.navTab));
  }

  for (const button of elements.viewButtons) {
    button.addEventListener("click", () => setActiveView(button.dataset.view));
  }

  const toggleSidebar = () => {
    closeDropdowns();
    setSidebarOpen(!sidebarOpen);
  };
  elements.ribbonOutlineBtn.addEventListener("click", toggleSidebar);
  elements.viewOutlineBtn.addEventListener("click", toggleSidebar);
  elements.overflowOutlineBtn.addEventListener("click", toggleSidebar);
  elements.sidebarCloseBtn.addEventListener("click", () => setSidebarOpen(false));
  elements.sidebarBackdrop.addEventListener("click", () => setSidebarOpen(false));

  elements.viewRulerBtn.addEventListener("click", () => setRulerVisible(!rulerVisible));

  elements.ribbonPropertiesBtn.addEventListener("click", () => jumpToDiagnostics("diag-section-metadata"));
  elements.overflowPropertiesBtn.addEventListener("click", () => {
    closeDropdowns();
    jumpToDiagnostics("diag-section-metadata");
  });
  elements.statusWarningBtn.addEventListener("click", () => jumpToDiagnostics("diag-section-warnings"));
  elements.jumpDiagnosticsBtn.addEventListener("click", () => jumpToDiagnostics("diag-section-warnings"));

  for (const btn of elements.diagJumpButtons) {
    btn.addEventListener("click", () => jumpToDiagnostics(btn.dataset.diagTarget));
  }

  elements.samplesMenuBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    toggleDropdown(elements.samplesDropdown, elements.samplesMenuBtn);
  });
  elements.downloadMenuBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    toggleDropdown(elements.downloadDropdown, elements.downloadMenuBtn);
  });
  elements.ribbonOverflowBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    toggleDropdown(elements.ribbonOverflowMenu, elements.ribbonOverflowBtn);
  });
  document.addEventListener("click", (event) => {
    if (!event.target.closest(".ribbon-dropdown-wrap")) {
      closeDropdowns();
    }
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      closeDropdowns();
    }
  });

  const openFilePicker = () => {
    closeDropdowns();
    elements.fileInput.click();
  };
  elements.ribbonOpenBtn.addEventListener("click", openFilePicker);
  elements.fileOpenBtn.addEventListener("click", openFilePicker);
  elements.fileInput.addEventListener("change", () => {
    const file = elements.fileInput.files?.[0];
    if (file) {
      void openLocalFile(file);
    }
    elements.fileInput.value = "";
  });

  elements.errorDismissBtn.addEventListener("click", hideError);

  for (const button of elements.zoomButtons) {
    button.addEventListener("click", () => setZoom(button.dataset.zoom));
  }
  elements.zoomSlider.addEventListener("input", () => setZoom(elements.zoomSlider.value));
  elements.zoomOutBtn.addEventListener("click", () => setZoom(stepZoom(currentZoom, -10)));
  elements.zoomInBtn.addEventListener("click", () => setZoom(stepZoom(currentZoom, 10)));
  elements.zoomValueBtn.addEventListener("click", () => {
    if (isMobileViewport() && currentZoom === "100") {
      setZoom("fit");
    } else {
      setZoom("100");
    }
  });

  const copyActiveView = (labelEl) => {
    const payload = activeViewPayload();
    if (payload) void copyWithFeedback(labelEl, payload.content);
  };
  elements.ribbonCopyBtn.addEventListener("click", () => copyActiveView(elements.lblRibbonCopy));
  elements.overflowCopyBtn.addEventListener("click", () => {
    closeDropdowns();
    copyActiveView(elements.lblOverflowCopy);
  });

  elements.downloadHtmlBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadHtml();
  });
  elements.downloadMdBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadMd();
  });
  elements.downloadTextBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadText();
  });
  elements.downloadJsonBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadJson();
  });

  elements.overflowDlHtmlBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadHtml();
  });
  elements.overflowDlMdBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadMd();
  });
  elements.overflowDlTextBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadText();
  });
  elements.overflowDlJsonBtn.addEventListener("click", () => {
    closeDropdowns();
    triggerDownloadJson();
  });

  elements.copyMdBtn.addEventListener("click", () => {
    if (currentDoc?.markdown) void copyWithFeedback(elements.copyMdBtn, currentDoc.markdown);
  });
  elements.panelDlMdBtn.addEventListener("click", triggerDownloadMd);

  elements.copyTextBtn.addEventListener("click", () => {
    if (currentDoc?.text) void copyWithFeedback(elements.copyTextBtn, currentDoc.text);
  });
  elements.panelDlTextBtn.addEventListener("click", triggerDownloadText);

  elements.copyJsonBtn.addEventListener("click", () => {
    if (currentDoc?.prettyJson) void copyWithFeedback(elements.copyJsonBtn, currentDoc.prettyJson);
  });
  elements.panelDlJsonBtn.addEventListener("click", triggerDownloadJson);
  elements.diagRibbonCopyBtn.addEventListener("click", () => {
    if (currentDoc?.prettyJson) {
      void copyWithFeedback(elements.lblDiagCopyJson, currentDoc.prettyJson);
    }
  });
  elements.diagRibbonDownloadBtn.addEventListener("click", triggerDownloadJson);

  window.addEventListener("dragenter", (event) => {
    if (!hasFileDrag(event)) return;
    event.preventDefault();
    dragDepth += 1;
    elements.dropOverlay.hidden = false;
  });
  window.addEventListener("dragover", (event) => {
    if (!hasFileDrag(event)) return;
    event.preventDefault();
  });
  window.addEventListener("dragleave", (event) => {
    if (!hasFileDrag(event)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) {
      elements.dropOverlay.hidden = true;
    }
  });
  window.addEventListener("drop", (event) => {
    event.preventDefault();
    dragDepth = 0;
    elements.dropOverlay.hidden = true;
    const file = event.dataTransfer?.files?.[0];
    if (file) {
      void openLocalFile(file);
    }
  });

  window.addEventListener("resize", () => {
    elements.sidebarBackdrop.hidden = !(sidebarOpen && window.innerWidth < 1024);
  });
}

async function bootstrap() {
  bindEvents();
  setRibbonCollapsed(false);
  setSidebarOpen(window.innerWidth >= 1024);
  setNavTab("headings");
  setRulerVisible(!isMobileViewport());
  setActiveRibbon("home");
  setActiveView("preview");
  setZoom(isMobileViewport() ? "fit" : "100");
  applyLanguage("en");

  try {
    await callWorker("init");
    const response = await fetch("./samples/manifest.json", { cache: "no-cache" });
    if (!response.ok) {
      throw new Error(`Could not load sample manifest (HTTP ${response.status}).`);
    }
    const manifest = await response.json();
    loadedSamples = Array.isArray(manifest.samples) ? manifest.samples : [];
    renderSampleLists(loadedSamples);
    if (loadedSamples.length > 0) {
      await openSample(loadedSamples[0]);
    } else {
      elements.docName.textContent = t().choosePrompt;
      elements.statusSummary.textContent = t().choosePromptMeta;
    }
  } catch (error) {
    elements.docName.textContent = t().initFailed;
    elements.statusSummary.textContent = t().initFailedMeta;
    showError(error);
  }
}

void bootstrap();
