export const SUPPORTED_EXTENSIONS = [".doc", ".docx", ".rtf"];
export const MIN_ZOOM = 60;
export const MAX_ZOOM = 150;
export const ZOOM_STEP = 5;
export const SUPPORTED_ZOOMS = [
  "60",
  "65",
  "70",
  "75",
  "80",
  "85",
  "90",
  "95",
  "100",
  "105",
  "110",
  "115",
  "120",
  "125",
  "130",
  "135",
  "140",
  "145",
  "150",
  "fit",
];

export const INCOMPLETE_CONTENT_WARNING_KINDS = new Set([
  "TruncatedPart",
  "MalformedPart",
  "UnreadablePart",
  "TooDeepPart",
  "OmittedRepeatedHeadersFooters",
  "OmittedPictures",
  "OmittedCharts",
  "DamagedStream",
]);

export const SYMBOL_CONTENT_WARNING_KINDS = new Set([
  "UnmappedSymbolCharacters",
]);

export const CONTENT_WARNING_KINDS = new Set([
  ...INCOMPLETE_CONTENT_WARNING_KINDS,
  ...SYMBOL_CONTENT_WARNING_KINDS,
]);

const ERROR_GUIDANCE = {
  input_too_large: "This file exceeds the rwml-wasm 32 MiB browser input limit.",
  input_type: "Input must be a binary Uint8Array.",
  not_ole2: "This file is not a supported Word document (.doc OLE2, .docx ZIP, or .rtf container).",
  cfb: "The legacy .doc OLE2 compound file could not be read.",
  missing_stream: "The legacy .doc container is missing a required Word stream.",
  fib: "The legacy .doc File Information Block is truncated or invalid.",
  piece_table: "The legacy .doc piece table is malformed or exceeds safety limits.",
  encrypted: "Encrypted or password-protected .doc files are not supported.",
  unsupported_version: "Pre-Word-97 (.doc Word 6/95) files are not supported.",
  no_text: "The document contains no alphanumeric plain text.",
  docx: "The .docx archive is malformed or exceeds rwml safety limits.",
  rtf: "The .rtf file is malformed or exceeds rwml safety limits.",
  read_only_document: "This document is read-only. Convert it to an editable .docx package first.",
  invalid_edit_operations: "The edit operation batch is invalid or exceeds the operation limit.",
  output_too_large: "The exported HTML, Markdown, or .docx exceeds the 16 MiB WASM output budget.",
  render: "Document export failed inside rwml.",
};

export function normalizeZoom(zoom) {
  const value = String(zoom ?? "100").trim().toLowerCase();
  if (value === "fit") return "fit";
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed < MIN_ZOOM || parsed > MAX_ZOOM) {
    return "100";
  }
  const snapped = Math.round(parsed / ZOOM_STEP) * ZOOM_STEP;
  const clamped = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, snapped));
  return String(clamped);
}

export function stepZoom(currentZoom, delta) {
  const base = currentZoom === "fit" ? 100 : Number(normalizeZoom(currentZoom));
  const next = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, base + delta));
  return normalizeZoom(next);
}

export function formatBytes(bytes) {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n < 0) return "0 B";
  if (n < 1024) return `${Math.round(n)} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB`;
  return `${(n / (1024 * 1024)).toFixed(2)} MiB`;
}

export function formatNumber(value) {
  const n = Number(value);
  if (!Number.isFinite(n)) return "0";
  return Math.round(n).toLocaleString("en-US");
}

export function formatDocumentType(format) {
  if (typeof format !== "string" || !format.trim()) return "UNKNOWN";
  return format.trim().toUpperCase();
}

export function validateFileInput(file, maxBytes) {
  if (!file || typeof file.name !== "string") {
    return {
      ok: false,
      error: {
        name: "ViewerValidationError",
        kind: "invalid_file",
        location: "input",
        cause: null,
        message: "No file selected.",
      },
    };
  }
  const lower = file.name.toLowerCase();
  const hasSupportedExt = SUPPORTED_EXTENSIONS.some((ext) => lower.endsWith(ext));
  if (!hasSupportedExt) {
    return {
      ok: false,
      error: {
        name: "ViewerValidationError",
        kind: "unsupported_extension",
        location: "input",
        cause: file.name,
        message: `Unsupported file extension for "${file.name}". Please choose a .doc, .docx, or .rtf file.`,
      },
    };
  }
  if (typeof file.size === "number" && file.size === 0) {
    return {
      ok: false,
      error: {
        name: "ViewerValidationError",
        kind: "empty_file",
        location: "input",
        cause: null,
        message: `"${file.name}" is empty (0 bytes).`,
      },
    };
  }
  if (typeof maxBytes === "number" && typeof file.size === "number" && file.size > maxBytes) {
    return {
      ok: false,
      error: {
        name: "RwmlError",
        kind: "input_too_large",
        location: "input",
        cause: null,
        message: `"${file.name}" is ${formatBytes(file.size)}, which exceeds the ${formatBytes(maxBytes)} rwml-wasm browser limit.`,
      },
    };
  }
  return { ok: true };
}

export function formatError(error, maxBytes) {
  if (!error || typeof error !== "object") {
    return {
      title: "Unable to open document",
      code: null,
      message: String(error || "Unknown error."),
      detail: null,
    };
  }
  const kind = typeof error.kind === "string" ? error.kind : null;
  const location = typeof error.location === "string" ? error.location : null;
  const cause = typeof error.cause === "string" && error.cause.length > 0 ? error.cause : null;
  const rawMessage = typeof error.message === "string" && error.message.length > 0
    ? error.message
    : "";

  let message = rawMessage;
  if (kind === "input_too_large" && typeof maxBytes === "number" && !rawMessage.includes("MiB")) {
    message = `Input exceeds the ${formatBytes(maxBytes)} rwml-wasm browser limit.`;
  } else if (kind && ERROR_GUIDANCE[kind] && !rawMessage) {
    message = ERROR_GUIDANCE[kind];
  } else if (!message) {
    message = "The document could not be parsed by rwml-wasm.";
  }

  const codeParts = [];
  if (error.name === "RwmlError") codeParts.push("RwmlError");
  if (kind) codeParts.push(kind);
  if (location) codeParts.push(`@${location}`);

  const detailParts = [];
  if (kind && ERROR_GUIDANCE[kind] && rawMessage && rawMessage !== ERROR_GUIDANCE[kind]) {
    detailParts.push(ERROR_GUIDANCE[kind]);
  }
  if (cause) {
    detailParts.push(`cause: ${cause}`);
  }

  return {
    title: error.name === "RwmlError" ? "rwml-wasm rejected document" : "Unable to open document",
    code: codeParts.length ? codeParts.join(" · ") : null,
    message,
    detail: detailParts.length ? detailParts.join(" — ") : null,
  };
}

function warningDetails(warning) {
  const entries = Object.entries(warning || {}).filter(([key]) => key !== "kind");
  if (!entries.length) return "";
  return entries
    .map(([key, value]) => {
      if (Array.isArray(value)) {
        const rendered = value
          .map((item) => {
            if (item && typeof item === "object") {
              if ("kind" in item && "count" in item) return `${item.kind}(${item.count})`;
              return JSON.stringify(item);
            }
            return String(item);
          })
          .join(", ");
        return `${key}: ${rendered}`;
      }
      return `${key}: ${String(value)}`;
    })
    .join(" · ");
}

export function classifyWarning(warning) {
  const kind = typeof warning?.kind === "string" ? warning.kind : "UnknownWarning";
  const detail = warningDetails(warning);
  if (INCOMPLETE_CONTENT_WARNING_KINDS.has(kind)) {
    return {
      kind,
      category: "ContentWarning",
      severity: "content-loss",
      incomplete: true,
      badge: "Content loss",
      detail: detail || "Document content may be incomplete.",
    };
  }
  if (SYMBOL_CONTENT_WARNING_KINDS.has(kind)) {
    return {
      kind,
      category: "ContentWarning",
      severity: "symbol",
      incomplete: false,
      badge: "Symbol mapping",
      detail: detail || "Some symbol font codepoints could not be remapped.",
    };
  }
  if (kind === "PackageReadOnly") {
    return {
      kind,
      category: "DocumentWarning",
      severity: "readonly",
      incomplete: false,
      badge: "Read-only package",
      detail: detail || "Document cannot be package-preserving edited.",
    };
  }
  return {
    kind,
    category: "DocumentWarning",
    severity: "feature",
    incomplete: false,
    badge: "Fidelity note",
    detail: detail || "Feature preserved or approximated.",
  };
}

export function summarizeFeatures(features) {
  if (!features || typeof features !== "object") return [];
  const items = [];
  for (const [key, value] of Object.entries(features)) {
    if (Array.isArray(value)) {
      if (!value.length) continue;
      const summary = value
        .map((entry) => {
          if (entry && typeof entry === "object") {
            if (typeof entry.path === "string") {
              return `${entry.format || "METAFILE"} ${entry.path} (${formatBytes(entry.bytes)})`;
            }
            const label = entry.kind ?? entry.reason;
            if (label !== undefined && entry.count !== undefined) {
              return `${label}=${entry.count}`;
            }
            return JSON.stringify(entry);
          }
          return String(entry);
        })
        .join(", ");
      items.push({ key, label: `${key}: ${summary}` });
    } else if (typeof value === "number" && value > 0) {
      items.push({ key, label: `${key}: ${formatNumber(value)}` });
    }
  }
  return items;
}

export function summarizeReport(report) {
  const safe = report && typeof report === "object" ? report : {};
  const stats = safe.stats && typeof safe.stats === "object" ? safe.stats : {};
  const features = safe.features && typeof safe.features === "object" ? safe.features : {};
  const warnings = Array.isArray(safe.warnings) ? safe.warnings.map(classifyWarning) : [];
  const contentWarnings = warnings.filter((w) => w.category === "ContentWarning");
  const incompleteWarnings = warnings.filter((w) => w.incomplete);

  const coreProperties = [];
  if (safe.core_properties && typeof safe.core_properties === "object") {
    for (const [key, value] of Object.entries(safe.core_properties)) {
      if (value !== null && value !== undefined && String(value).trim() !== "") {
        coreProperties.push({ key, value: String(value) });
      }
    }
  }

  const customProperties = [];
  if (safe.custom_properties && typeof safe.custom_properties === "object") {
    for (const [key, value] of Object.entries(safe.custom_properties)) {
      customProperties.push({ key, value: String(value) });
    }
  }

  return {
    schemaVersion: safe.schema_version ?? null,
    format: formatDocumentType(safe.format),
    stats: {
      paragraphs: Number(stats.paragraphs) || 0,
      tables: Number(stats.tables) || 0,
      figures: Number(stats.figures) || 0,
      textChars: Number(stats.text_chars) || 0,
      fields: Number(features.fields) || 0,
      hyperlinks: Number(features.hyperlinks) || 0,
      comments: Number(features.comments) || 0,
      footnotes: Number(features.footnotes) || 0,
      endnotes: Number(features.endnotes) || 0,
    },
    packagePreserving: Boolean(safe.edit?.package_preserving),
    readOnlyReasons: Array.isArray(safe.edit?.read_only_reasons)
      ? safe.edit.read_only_reasons
      : [],
    editedParts: Array.isArray(safe.edited_parts)
      ? safe.edited_parts.map((part) => String(part))
      : [],
    coreProperties,
    customProperties,
    features: summarizeFeatures(features),
    warnings,
    contentWarnings,
    incompleteWarnings,
  };
}

function decodeHtmlEntities(text) {
  return String(text)
    .replaceAll("&quot;", '"')
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&amp;", "&");
}

export function extractHeadings(htmlFragment) {
  if (typeof htmlFragment !== "string" || !htmlFragment) return [];
  const headings = [];
  const pattern = /<h([1-6])(?:\s[^>]*)?>([\s\S]*?)<\/h\1>/gi;
  let match;
  while ((match = pattern.exec(htmlFragment)) !== null) {
    const level = Number(match[1]);
    const text = decodeHtmlEntities(match[2].replace(/<[^>]+>/g, "")).replace(/\s+/g, " ").trim();
    if (text) {
      headings.push({ level, text });
    }
  }
  return headings;
}

function escapeAttr(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll('"', "&quot;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");
}

function escapeText(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");
}

export function buildPreviewSrcdoc(
  htmlFragment,
  previewCssUrl,
  zoom = "100",
  emptyText = "No renderable HTML blocks in this document.",
) {
  const safeFragment = typeof htmlFragment === "string" ? htmlFragment : "";
  const safeZoom = normalizeZoom(zoom);
  // Convert rwml's exact alignment inline styles to CSS classes so the sandboxed
  // preview requires zero 'unsafe-inline' style allowances under strict CSP.
  const normalized = safeFragment.replace(
    /<(p|h[1-6]) style="text-align:(center|right|justify)">/g,
    '<$1 class="align-$2">',
  );
  const body = normalized.trim().length > 0
    ? normalized
    : `<p class="empty-preview">${escapeText(emptyText)}</p>`;
  const stylesheet = previewCssUrl
    ? `<link rel="stylesheet" href="${escapeAttr(previewCssUrl)}">`
    : "";
  return [
    "<!doctype html>",
    '<html lang="en">',
    "<head>",
    '<meta charset="utf-8">',
    '<meta name="viewport" content="width=device-width, initial-scale=1">',
    '<meta name="referrer" content="no-referrer">',
    stylesheet,
    "</head>",
    `<body class="zoom-${safeZoom}">`,
    '<div class="canvas-desk">',
    `<article class="doc-page">${body}</article>`,
    "</div>",
    "</body>",
    "</html>",
  ].join("");
}

export function sanitizeDownloadName(sourceName, extension) {
  const base = String(sourceName || "document")
    .replace(/^.*[\\/]/, "")
    .replace(/\.(docx?|rtf)$/i, "")
    .replace(/[^a-zA-Z0-9._-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  const cleanExt = extension.startsWith(".") ? extension : `.${extension}`;
  return `${base || "document"}${cleanExt}`;
}

export function buildEditOperations({
  paragraphIndex = null,
  originalParagraphText = "",
  nextParagraphText = "",
  findText = "",
  replaceText = "",
  exactRunMatch = false,
  corePropertiesDraft = {},
  originalCoreProperties = {},
} = {}) {
  const operations = [];
  if (
    typeof paragraphIndex === "number" &&
    Number.isInteger(paragraphIndex) &&
    paragraphIndex >= 0 &&
    nextParagraphText !== originalParagraphText
  ) {
    operations.push({
      op: "set_paragraph_text",
      index: paragraphIndex,
      text: String(nextParagraphText),
    });
  }
  if (typeof findText === "string" && findText.length > 0 && findText !== replaceText) {
    operations.push({
      op: exactRunMatch ? "replace_body_text" : "replace_body_substring",
      old: findText,
      new: String(replaceText ?? ""),
    });
  }
  for (const key of ["title", "creator", "subject"]) {
    const before = String(originalCoreProperties?.[key] ?? "");
    const after = String(corePropertiesDraft?.[key] ?? "");
    if (after !== before) {
      operations.push({
        op: "set_core_property",
        property: key,
        value: after,
      });
    }
  }
  return operations;
}
