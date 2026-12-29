import init, {
  editDocx,
  extractText,
  inspectEditableParagraphs,
  maxEditOperations,
  maxEditOperationsJsonBytes,
  maxExportOutputBytes,
  maxInputBytes,
  reportJson,
  toDocx,
  toHtml,
  toMarkdown,
} from "../runtime/rwml-wasm/rwml_wasm.js";

let initPromise = null;
let cachedLimits = null;

function serializeError(error) {
  if (error instanceof Error) {
    return {
      name: error.name || "Error",
      kind: typeof error.kind === "string" ? error.kind : null,
      location: typeof error.location === "string" ? error.location : null,
      cause: typeof error.cause === "string" ? error.cause : null,
      message: error.message || String(error),
    };
  }
  return {
    name: "Error",
    kind: null,
    location: null,
    cause: null,
    message: String(error),
  };
}

async function ensureReady() {
  if (!initPromise) {
    initPromise = init().then(() => {
      cachedLimits = {
        maxInputBytes: maxInputBytes(),
        maxExportOutputBytes: maxExportOutputBytes(),
        maxEditOperationsJsonBytes: maxEditOperationsJsonBytes(),
        maxEditOperations: maxEditOperations(),
      };
      return cachedLimits;
    });
  }
  return initPromise;
}

function checkInputLimit(bytes) {
  const limits = cachedLimits;
  if (bytes.byteLength > limits.maxInputBytes) {
    throw Object.assign(
      new Error(`Input exceeds ${limits.maxInputBytes} bytes`),
      {
        name: "RwmlError",
        kind: "input_too_large",
        location: "input",
        cause: null,
      },
    );
  }
}

function parseDocument(bytes, overrideReportJson = null) {
  const started = performance.now();
  checkInputLimit(bytes);

  const rawReportJson = typeof overrideReportJson === "string"
    ? overrideReportJson
    : reportJson(bytes);
  const report = JSON.parse(rawReportJson);

  let editableInfo = null;
  try {
    editableInfo = JSON.parse(inspectEditableParagraphs(bytes));
  } catch {
    editableInfo = {
      schema_version: 1,
      format: report.format,
      package_preserving: Boolean(report.edit?.package_preserving),
      read_only_reasons: Array.isArray(report.edit?.read_only_reasons)
        ? report.edit.read_only_reasons
        : [],
      core_properties: report.core_properties || {},
      body_block_count: 0,
      paragraphs: [],
    };
  }

  let html = "";
  let htmlError = null;
  try {
    html = toHtml(bytes);
  } catch (error) {
    htmlError = serializeError(error);
  }

  let markdown = "";
  let markdownError = null;
  try {
    markdown = toMarkdown(bytes);
  } catch (error) {
    markdownError = serializeError(error);
  }

  let text = "";
  let textError = null;
  try {
    text = extractText(bytes);
  } catch (error) {
    textError = serializeError(error);
  }

  const elapsedMs = Math.max(0, Math.round(performance.now() - started));
  return {
    report,
    rawReportJson,
    editableInfo,
    html,
    htmlError,
    markdown,
    markdownError,
    text,
    textError,
    elapsedMs,
    byteLength: bytes.byteLength,
  };
}

function toBytes(buffer) {
  return buffer instanceof Uint8Array
    ? buffer
    : new Uint8Array(buffer || new ArrayBuffer(0));
}

self.addEventListener("message", async (event) => {
  const { id, type, buffer, operationsJson } = event.data || {};
  try {
    const limits = await ensureReady();
    if (type === "init") {
      self.postMessage({ id, ok: true, limits });
      return;
    }
    if (type === "parse") {
      const bytes = toBytes(buffer);
      const result = parseDocument(bytes);
      self.postMessage({ id, ok: true, result, limits });
      return;
    }
    if (type === "toDocx") {
      const bytes = toBytes(buffer);
      checkInputLimit(bytes);
      const converted = toDocx(bytes);
      const transferable = converted.slice();
      self.postMessage(
        { id, ok: true, buffer: transferable.buffer, limits },
        [transferable.buffer],
      );
      return;
    }
    if (type === "editDocx") {
      const bytes = toBytes(buffer);
      checkInputLimit(bytes);
      const edited = editDocx(bytes, String(operationsJson ?? "[]"));
      const editedBytes = edited.bytes instanceof Uint8Array
        ? edited.bytes
        : new Uint8Array(edited.bytes);
      const result = parseDocument(editedBytes, edited.reportJson);
      const transferable = editedBytes.slice();
      self.postMessage(
        {
          id,
          ok: true,
          buffer: transferable.buffer,
          editedParts: Array.isArray(edited.editedParts) ? edited.editedParts : [],
          appliedOperations: Number(edited.appliedOperations) || 0,
          result,
          limits,
        },
        [transferable.buffer],
      );
      return;
    }
    throw new Error(`Unsupported worker request type: ${String(type)}`);
  } catch (error) {
    self.postMessage({ id, ok: false, error: serializeError(error) });
  }
});
