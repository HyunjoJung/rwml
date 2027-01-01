"use strict";

const RWML_ERROR_PREFIX = "__RWML_ERROR__:";

class RwmlError extends Error {
  /**
   * @param {string} message
   * @param {string} [kind]
   * @param {Record<string, unknown>} [details]
   */
  constructor(message, kind = "internal_error", details = undefined) {
    super(message);
    this.name = "RwmlError";
    this.kind = kind;
    if (details !== undefined && details !== null) {
      this.details = details;
    } else {
      this.details = undefined;
    }
    if (Error.captureStackTrace) {
      Error.captureStackTrace(this, RwmlError);
    }
  }
}

/**
 * Convert a native N-API error carrying the structured `__RWML_ERROR__:` payload
 * into a typed `RwmlError` instance; pass through `TypeError`/`RangeError`/other errors.
 *
 * @param {unknown} err
 * @returns {never}
 */
function rethrowMapped(err) {
  if (err instanceof RwmlError) {
    throw err;
  }
  if (err instanceof Error && typeof err.message === "string") {
    const idx = err.message.indexOf(RWML_ERROR_PREFIX);
    if (idx !== -1) {
      const rawJson = err.message.slice(idx + RWML_ERROR_PREFIX.length);
      let parsed;
      try {
        parsed = JSON.parse(rawJson);
      } catch {
        throw new RwmlError(err.message, "internal_error");
      }
      if (parsed && typeof parsed === "object" && typeof parsed.kind === "string") {
        const message =
          typeof parsed.message === "string" ? parsed.message : err.message;
        const details =
          parsed.details && typeof parsed.details === "object" && !Array.isArray(parsed.details)
            ? parsed.details
            : undefined;
        throw new RwmlError(message, parsed.kind, details);
      }
    }
  }
  throw err;
}

module.exports = {
  RWML_ERROR_PREFIX,
  RwmlError,
  rethrowMapped,
};
