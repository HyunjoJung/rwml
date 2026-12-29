import { createServer } from "node:http";
import { readFile, stat } from "node:fs/promises";
import { dirname, extname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const viewerRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const defaultDistDir = join(viewerRoot, "dist");

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".wasm": "application/wasm",
  ".txt": "text/plain; charset=utf-8",
  ".doc": "application/octet-stream",
  ".docx": "application/octet-stream",
  ".rtf": "application/rtf",
};

function normalizeBasePath(basePath = "/") {
  let clean = String(basePath || "/").trim();
  if (!clean.startsWith("/")) clean = `/${clean}`;
  if (!clean.endsWith("/")) clean = `${clean}/`;
  return clean;
}

export async function startViewerServer({
  distDir = defaultDistDir,
  basePath = "/",
  host = "127.0.0.1",
  port = 0,
} = {}) {
  const root = resolve(distDir);
  const prefix = normalizeBasePath(basePath);

  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url || "/", `http://${host}`);
      let pathname = decodeURIComponent(url.pathname);
      if (prefix !== "/" && pathname === prefix.slice(0, -1)) {
        res.writeHead(302, { Location: prefix });
        res.end();
        return;
      }
      if (!pathname.startsWith(prefix)) {
        res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Not found");
        return;
      }
      let rel = pathname.slice(prefix.length);
      if (!rel || rel.endsWith("/")) {
        rel = `${rel}index.html`;
      }
      const target = resolve(root, rel);
      const nested = relative(root, target);
      if (nested.startsWith("..") || isAbsolute(nested)) {
        res.writeHead(403, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Forbidden");
        return;
      }
      const info = await stat(target);
      if (!info.isFile()) {
        res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Not found");
        return;
      }
      const payload = await readFile(target);
      const contentType = MIME_TYPES[extname(target).toLowerCase()] || "application/octet-stream";
      res.writeHead(200, {
        "Content-Type": contentType,
        "Cache-Control": "no-store",
        "X-Content-Type-Options": "nosniff",
      });
      res.end(payload);
    } catch {
      res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
      res.end("Not found");
    }
  });

  await new Promise((accept, reject) => {
    server.once("error", reject);
    server.listen(port, host, accept);
  });

  const address = server.address();
  const actualPort = typeof address === "object" && address ? address.port : port;
  const origin = `http://${host}:${actualPort}`;
  return {
    server,
    origin,
    url: `${origin}${prefix}`,
    close: () => new Promise((accept) => server.close(accept)),
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const port = Number(process.env.PORT || 4173);
  const basePath = process.env.RWML_BASE_PATH || "/";
  const instance = await startViewerServer({ port, basePath });
  console.log(`rwml viewer serving ${defaultDistDir} at ${instance.url}`);
}
