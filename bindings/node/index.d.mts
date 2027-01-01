export type {
  DocumentFormat,
  RwmlErrorKind,
  OpenOptions,
  EditableParagraph,
} from "./index.js";

export {
  RwmlError,
  Document,
  open,
  openPath,
  extractText,
  toPdf,
  hasRenderSupport,
  version,
} from "./index.js";

import type {
  RwmlError,
  Document,
  open,
  openPath,
  extractText,
  toPdf,
  hasRenderSupport,
  version,
} from "./index.js";

declare const rwmlNative: {
  RwmlError: typeof RwmlError;
  Document: typeof Document;
  open: typeof open;
  openPath: typeof openPath;
  extractText: typeof extractText;
  toPdf: typeof toPdf;
  hasRenderSupport: typeof hasRenderSupport;
  version: typeof version;
};

export default rwmlNative;
