"use strict";

const { loadNativeBinding } = require("./binding.js");
const { RwmlError, rethrowMapped } = require("./errors.js");

const kNativeDoc = Symbol("rwml.nativeDocument");
const OPEN_OPTION_KEYS = [
  "maxInputBytes",
  "maxDecompressedBytes",
  "maxTextBytes",
  "maxPages",
];

function assertBytes(data, argName = "data") {
  if (
    Buffer.isBuffer(data) ||
    data instanceof Uint8Array ||
    Object.prototype.toString.call(data) === "[object Uint8Array]"
  ) {
    return data;
  }
  throw new TypeError(`${argName} must be a Buffer or Uint8Array`);
}

function assertString(value, argName) {
  if (typeof value !== "string") {
    throw new TypeError(`${argName} must be a string`);
  }
  return value;
}

function assertNonNegativeSafeInt(value, argName) {
  if (typeof value !== "number") {
    throw new TypeError(`${argName} must be a number`);
  }
  if (!Number.isFinite(value) || !Number.isInteger(value) || value < 0 || value > Number.MAX_SAFE_INTEGER) {
    throw new RangeError(`${argName} must be a non-negative safe integer`);
  }
  return value;
}

function validateOpenOptions(options) {
  if (options === undefined || options === null) {
    return undefined;
  }
  if (typeof options !== "object" || Array.isArray(options)) {
    throw new TypeError("options must be an object");
  }
  const normalized = {};
  for (const key of OPEN_OPTION_KEYS) {
    const val = options[key];
    if (val !== undefined) {
      normalized[key] = assertNonNegativeSafeInt(val, `options.${key}`);
    }
  }
  return normalized;
}

function callNative(fn) {
  try {
    return fn();
  } catch (err) {
    rethrowMapped(err);
  }
}

class Document {
  constructor(sentinel, nativeDoc) {
    if (sentinel !== kNativeDoc) {
      throw new TypeError("Document cannot be constructed directly; use open() or openPath()");
    }
    Object.defineProperty(this, kNativeDoc, {
      value: nativeDoc,
      enumerable: false,
      configurable: false,
      writable: false,
    });
  }

  get format() {
    const native = loadNativeBinding();
    return callNative(() => native.docFormat(this[kNativeDoc]));
  }

  text() {
    const native = loadNativeBinding();
    return callNative(() => native.docText(this[kNativeDoc]));
  }

  mainText() {
    const native = loadNativeBinding();
    return callNative(() => native.docMainText(this[kNativeDoc]));
  }

  annotationText() {
    const native = loadNativeBinding();
    return callNative(() => native.docAnnotationText(this[kNativeDoc]));
  }

  toMarkdown() {
    const native = loadNativeBinding();
    return callNative(() => native.docToMarkdown(this[kNativeDoc]));
  }

  toHtml() {
    const native = loadNativeBinding();
    return callNative(() => native.docToHtml(this[kNativeDoc]));
  }

  toDocx() {
    const native = loadNativeBinding();
    return callNative(() => native.docToDocx(this[kNativeDoc]));
  }

  toPdf() {
    const native = loadNativeBinding();
    return callNative(() => native.docToPdf(this[kNativeDoc]));
  }

  reportJson() {
    const native = loadNativeBinding();
    return callNative(() => native.docReportJson(this[kNativeDoc]));
  }

  modelJson() {
    const native = loadNativeBinding();
    return callNative(() => native.docModelJson(this[kNativeDoc]));
  }

  editCapabilityJson() {
    const native = loadNativeBinding();
    return callNative(() => native.docEditCapabilityJson(this[kNativeDoc]));
  }

  inspectEditableParagraphs() {
    const native = loadNativeBinding();
    return callNative(() => native.docInspectEditableParagraphs(this[kNativeDoc]));
  }

  replaceBodyText(oldText, newText) {
    assertString(oldText, "oldText");
    assertString(newText, "newText");
    const native = loadNativeBinding();
    return callNative(() => native.docReplaceBodyText(this[kNativeDoc], oldText, newText));
  }

  replaceBodySubstring(oldText, newText) {
    assertString(oldText, "oldText");
    assertString(newText, "newText");
    const native = loadNativeBinding();
    return callNative(() => native.docReplaceBodySubstring(this[kNativeDoc], oldText, newText));
  }

  setBodyParagraphText(index, text) {
    assertNonNegativeSafeInt(index, "index");
    assertString(text, "text");
    const native = loadNativeBinding();
    return callNative(() => native.docSetBodyParagraphText(this[kNativeDoc], index, text));
  }

  setTableCellText(table, row, col, text) {
    assertNonNegativeSafeInt(table, "table");
    assertNonNegativeSafeInt(row, "row");
    assertNonNegativeSafeInt(col, "col");
    assertString(text, "text");
    const native = loadNativeBinding();
    return callNative(() => native.docSetTableCellText(this[kNativeDoc], table, row, col, text));
  }

  setCoreProperty(name, value) {
    assertString(name, "name");
    assertString(value, "value");
    const native = loadNativeBinding();
    return callNative(() => native.docSetCoreProperty(this[kNativeDoc], name, value));
  }

  applyEditOperations(opsJson) {
    assertString(opsJson, "opsJson");
    const native = loadNativeBinding();
    return callNative(() => native.docApplyEditOperations(this[kNativeDoc], opsJson));
  }

  save() {
    const native = loadNativeBinding();
    return callNative(() => native.docSave(this[kNativeDoc]));
  }

  savePath(filePath) {
    assertString(filePath, "path");
    const native = loadNativeBinding();
    return callNative(() => native.docSavePath(this[kNativeDoc], filePath));
  }
}

function open(data, options) {
  const bytes = assertBytes(data, "data");
  const opts = validateOpenOptions(options);
  const native = loadNativeBinding();
  const handle = callNative(() => native.open(bytes, opts));
  return new Document(kNativeDoc, handle);
}

function openPath(filePath, options) {
  assertString(filePath, "path");
  const opts = validateOpenOptions(options);
  const native = loadNativeBinding();
  const handle = callNative(() => native.openPath(filePath, opts));
  return new Document(kNativeDoc, handle);
}

function extractText(data, options) {
  const bytes = assertBytes(data, "data");
  const opts = validateOpenOptions(options);
  const native = loadNativeBinding();
  return callNative(() => native.extractText(bytes, opts));
}

function toPdf(data, options) {
  const bytes = assertBytes(data, "data");
  const opts = validateOpenOptions(options);
  const native = loadNativeBinding();
  return callNative(() => native.toPdf(bytes, opts));
}

function hasRenderSupport() {
  const native = loadNativeBinding();
  return Boolean(native.hasRenderSupport());
}

function version() {
  const native = loadNativeBinding();
  return String(native.version());
}

module.exports = {
  RwmlError,
  Document,
  open,
  openPath,
  extractText,
  toPdf,
  hasRenderSupport,
  version,
};
