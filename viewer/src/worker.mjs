import init, {
  extractText,
  maxExportOutputBytes,
  maxInputBytes,
  reportJson,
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
      };
      return cachedLimits;
    });
  }
  return initPromise;
}

function parseDocument(bytes) {
  const started = performance.now();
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

  const rawReportJson = reportJson(bytes);
  const report = JSON.parse(rawReportJson);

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

self.addEventListener("message", async (event) => {
  const { id, type, buffer } = event.data || {};
  try {
    const limits = await ensureReady();
    if (type === "init") {
      self.postMessage({ id, ok: true, limits });
      return;
    }
    if (type === "parse") {
      const bytes = buffer instanceof Uint8Array
        ? buffer
        : new Uint8Array(buffer || new ArrayBuffer(0));
      const result = parseDocument(bytes);
      self.postMessage({ id, ok: true, result, limits });
      return;
    }
    throw new Error(`Unsupported worker request type: ${String(type)}`);
  } catch (error) {
    self.postMessage({ id, ok: false, error: serializeError(error) });
  }
});
