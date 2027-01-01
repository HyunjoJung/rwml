import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const mod = require("./index.js");

export const RwmlError = mod.RwmlError;
export const Document = mod.Document;
export const open = mod.open;
export const openPath = mod.openPath;
export const extractText = mod.extractText;
export const toPdf = mod.toPdf;
export const hasRenderSupport = mod.hasRenderSupport;
export const version = mod.version;

export default mod;
