export type DocumentFormat = "docx" | "doc" | "rtf";

export type RwmlErrorKind =
  | "malformed_document"
  | "encrypted_document"
  | "limit_exceeded"
  | "read_only_document"
  | "edit_rejected"
  | "unsupported_feature"
  | "no_text"
  | "io_error"
  | "render_error"
  | "internal_error";

export interface OpenOptions {
  /** Maximum raw input byte length accepted before reading/parsing. */
  maxInputBytes?: number;
  /** Maximum decompressed XML/package byte budget while opening `.docx`. */
  maxDecompressedBytes?: number;
  /** Maximum extracted UTF-8 text byte budget. */
  maxTextBytes?: number;
  /** Maximum PDF page count rendered by `toPdf()`. */
  maxPages?: number;
}

export interface EditableParagraph {
  /** Zero-based directly editable body paragraph index. */
  index: number;
  /** Current text content of the paragraph. */
  text: string;
}

/**
 * Typed error raised by all `rwml-native` operations on malformed, encrypted,
 * over-limit, read-only, edit-rejected, unsupported-feature, or I/O failures.
 */
export declare class RwmlError extends Error {
  readonly name: "RwmlError";
  readonly kind: RwmlErrorKind;
  readonly details?: Record<string, unknown>;
  constructor(message: string, kind?: RwmlErrorKind, details?: Record<string, unknown>);
}

/**
 * An opened Word document (`.docx`, `.doc`, or `.rtf`).
 * Obtain an instance via {@link open} or {@link openPath}.
 */
export declare class Document {
  private constructor();

  /** Detected source format: `"docx"`, `"doc"`, or `"rtf"`. */
  readonly format: DocumentFormat;

  /** Return normalized plain text across all sub-documents. */
  text(): string;

  /** Return normalized main body text. */
  mainText(): string;

  /** Return extracted comment/annotation text. */
  annotationText(): string;

  /** Render the document as GitHub-Flavored Markdown. */
  toMarkdown(): string;

  /** Render the document as semantic HTML with inline base64 images. */
  toHtml(): string;

  /** Convert the document to a fresh `.docx` Buffer, bounded by `DEFAULT_MAX_EXPORT_BYTES`. */
  toDocx(): Buffer;

  /**
   * Render the document to a PDF Buffer.
   * Throws `RwmlError` with `kind === "unsupported_feature"` when built without `render`.
   */
  toPdf(): Buffer;

  /** Return machine-readable `DocumentReport` + `ContentWarning` JSON. */
  reportJson(): string;

  /**
   * Return streaming, depth-bounded (max 64) and byte-bounded structured JSON
   * for `DocModel` and document annotations.
   */
  modelJson(): string;

  /** Return JSON describing package-preserving edit capability and read-only reasons. */
  editCapabilityJson(): string;

  /** Inspect directly editable body paragraphs (`[]` for read-only `.doc`/`.rtf`). */
  inspectEditableParagraphs(): EditableParagraph[];

  /**
   * Replace exact matching body text runs while preserving untouched `.docx` parts.
   * Executes natively with no 16 MiB adapter cap.
   * Throws `RwmlError(kind="read_only_document")` on `.doc`/`.rtf`.
   */
  replaceBodyText(oldText: string, newText: string): number;

  /**
   * Replace matching substrings inside body text runs while preserving untouched `.docx` parts.
   *
   * Note: In `rwml 0.3.0`, this method delegates through `rwml::wasm::edit_docx`,
   * which enforces a 16 MiB saved `.docx` output ceiling. For larger `.docx` packages,
   * use native `replaceBodyText`, `setTableCellText`, `setCoreProperty`, or native
   * `applyEditOperations` operations.
   */
  replaceBodySubstring(oldText: string, newText: string): number;

  /**
   * Set the text of a directly editable body paragraph by index.
   *
   * Note: In `rwml 0.3.0`, this method delegates through `rwml::wasm::edit_docx`,
   * which enforces a 16 MiB saved `.docx` output ceiling. For larger `.docx` packages,
   * use native `replaceBodyText`, `setTableCellText`, `setCoreProperty`, or native
   * `applyEditOperations` operations.
   */
  setBodyParagraphText(index: number, text: string): void;

  /**
   * Set the text of table cell `(table, row, col)` while preserving untouched `.docx` parts.
   * Executes natively with no 16 MiB adapter cap.
   */
  setTableCellText(table: number, row: number, col: number, text: string): void;

  /**
   * Set a `.docx` core document property (e.g. `"title"`, `"creator"`, `"subject"`).
   * Executes natively with no 16 MiB adapter cap.
   */
  setCoreProperty(name: string, value: string): void;

  /**
   * Atomically apply a JSON array of package-preserving edit operations and return edited part paths.
   *
   * Native `rwml 0.3.0` `EditSession` operations (`replace_body_text`,
   * `replace_header_footer_text`, `replace_note_text`, `set_core_property`,
   * `insert_body_paragraph`, `remove_body_block`, `move_body_block`,
   * `set_table_cell_text`, `accept_all_revisions`, `reject_all_revisions`,
   * `set_hyperlink_target`, `set_comment_text`, `fill_content_control_by_tag`)
   * execute directly in memory with no 16 MiB cap. Batches containing
   * `set_paragraph_text` or `replace_body_substring` delegate through
   * `rwml::wasm::edit_docx` (16 MiB cap in `rwml 0.3.0`, and cannot be mixed in
   * the same batch with `set_hyperlink_target`, `set_comment_text`, or
   * `fill_content_control_by_tag`).
   */
  applyEditOperations(opsJson: string): string[];

  /** Save the retained `.docx` package to a Buffer with untouched parts preserved verbatim. */
  save(): Buffer;

  /**
   * Save the retained `.docx` package to a filesystem path.
   * Fails closed before touching or truncating the destination file if read-only or invalid.
   */
  savePath(path: string): void;
}

/** Open a `.docx`, `.doc`, or `.rtf` document from a `Buffer` or `Uint8Array`. */
export declare function open(data: Buffer | Uint8Array, options?: OpenOptions): Document;

/**
 * Open a `.docx`, `.doc`, or `.rtf` document from a filesystem path.
 * Checks file metadata and bounded stream length against `options.maxInputBytes`
 * before reading the file into memory.
 */
export declare function openPath(path: string, options?: OpenOptions): Document;

/** Extract normalized plain text directly from `.docx`, `.doc`, or `.rtf` bytes. */
export declare function extractText(data: Buffer | Uint8Array, options?: OpenOptions): string;

/**
 * Render `.docx`, `.doc`, or `.rtf` bytes directly to a PDF Buffer.
 * Throws `RwmlError` with `kind === "unsupported_feature"` when built without `render`.
 */
export declare function toPdf(data: Buffer | Uint8Array, options?: OpenOptions): Buffer;

/** Return `true` when this native addon includes PDF rendering support. */
export declare function hasRenderSupport(): boolean;

/** Return the `rwml-native` package version string (e.g. `"0.3.0"`). */
export declare function version(): string;
