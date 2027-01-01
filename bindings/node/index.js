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
    return callNative(() => this[kNativeDoc].format);
  }

  text() {
    return callNative(() => this[kNativeDoc].text());
  }

  mainText() {
    return callNative(() => this[kNativeDoc].mainText());
  }

  annotationText() {
    return callNative(() => this[kNativeDoc].annotationText());
  }

  toMarkdown() {
    return callNative(() => this[kNativeDoc].toMarkdown());
  }

  toHtml() {
    return callNative(() => this[kNativeDoc].toHtml());
  }

  toDocx() {
    return callNative(() => this[kNativeDoc].toDocx());
  }

  toPdf() {
    return callNative(() => this[kNativeDoc].toPdf());
  }

  reportJson() {
    return callNative(() => this[kNativeDoc].reportJson());
  }

  modelJson() {
    return callNative(() => this[kNativeDoc].modelJson());
  }

  editCapabilityJson() {
    return callNative(() => this[kNativeDoc].editCapabilityJson());
  }

  inspectEditableParagraphs() {
    return callNative(() => this[kNativeDoc].inspectEditableParagraphs());
  }

  replaceBodyText(oldText, newText) {
    assertString(oldText, "oldText");
    assertString(newText, "newText");
    return callNative(() => this[kNativeDoc].replaceBodyText(oldText, newText));
  }

  replaceBodySubstring(oldText, newText) {
    assertString(oldText, "oldText");
    assertString(newText, "newText");
    return callNative(() => this[kNativeDoc].replaceBodySubstring(oldText, newText));
  }

  setBodyParagraphText(index, text) {
    assertNonNegativeSafeInt(index, "index");
    assertString(text, "text");
    return callNative(() => this[kNativeDoc].setBodyParagraphText(index, text));
  }

  setTableCellText(table, row, col, text) {
    assertNonNegativeSafeInt(table, "table");
    assertNonNegativeSafeInt(row, "row");
    assertNonNegativeSafeInt(col, "col");
    assertString(text, "text");
    return callNative(() => this[kNativeDoc].setTableCellText(table, row, col, text));
  }

  setCoreProperty(name, value) {
    assertString(name, "name");
    assertString(value, "value");
    return callNative(() => this[kNativeDoc].setCoreProperty(name, value));
  }

  applyEditOperations(opsJson) {
    assertString(opsJson, "opsJson");
    return callNative(() => this[kNativeDoc].applyEditOperations(opsJson));
  }

  save() {
    return callNative(() => this[kNativeDoc].save());
  }

  savePath(filePath) {
    assertString(filePath, "path");
    return callNative(() => this[kNativeDoc].savePath(filePath));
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
