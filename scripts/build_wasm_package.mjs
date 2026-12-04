import { execFileSync } from "node:child_process";
import { copyFile, lstat, mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { dirname, join, resolve, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const requested = process.argv[2] || "target/wasm-package";
if (!/^target\/[a-zA-Z0-9][a-zA-Z0-9_-]*$/.test(requested) || process.argv.length > 3) {
  throw new Error("Usage: node scripts/build_wasm_package.mjs [target/fresh-package-directory]");
}
const output = join(root, requested);
for (const path of [join(root, "target"), output]) {
  try {
    const info = await lstat(path);
    if (info.isSymbolicLink() || path === output || !info.isDirectory()) throw new Error(`Refusing existing/unsafe output: ${path}`);
  } catch (error) { if (error.code !== "ENOENT") throw error; }
}
const run = (command, args, options = {}) => execFileSync(command, args, { cwd: root, stdio: "inherit", ...options });
const bindgen = run("wasm-bindgen", ["--version"], { encoding: "utf8", stdio: "pipe" }).trim();
if (bindgen !== "wasm-bindgen 0.2.126") throw new Error(`Expected wasm-bindgen 0.2.126, got ${bindgen}`);
const metadata = JSON.parse(await readFile(join(root, "bindings/wasm/npm/package.json"), "utf8"));
for (const manifest of ["Cargo.toml", "bindings/wasm/Cargo.toml"]) {
  const version = (await readFile(join(root, manifest), "utf8")).match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  if (metadata.version !== version) throw new Error(`Package version differs from ${manifest}`);
}
run("cargo", ["+1.92.0", "build", "--manifest-path", "bindings/wasm/Cargo.toml", "--target",
  "wasm32-unknown-unknown", "--release", "--locked", "--offline", "--jobs", "2",
  "--target-dir", "target/wasm-build"]);
await mkdir(output); // Exclusive creation also rejects a destination added during the build.
for (const [directory, target] of [["node", "nodejs"], ["web", "web"]]) {
  run("wasm-bindgen", ["target/wasm-build/wasm32-unknown-unknown/release/rwml_wasm.wasm",
    "--target", target, "--typescript", "--out-name", "rwml_wasm", "--out-dir", join(output, directory)]);
}
for (const [from, to] of [
  ["bindings/wasm/npm/package.json", "package.json"],
  ["bindings/wasm/npm/web-package.json", "web/package.json"],
  ["bindings/wasm/npm/README.md", "README.md"],
  ["LICENSE", "LICENSE"], ["THIRD_PARTY_LICENSES.md", "THIRD_PARTY_LICENSES.md"],
  ["bindings/wasm/THIRD_PARTY_NOTICES.txt", "THIRD_PARTY_NOTICES.txt"],
]) await copyFile(join(root, from), join(output, to));
const files = [];
async function inventory(path) {
  for (const entry of await readdir(path, { withFileTypes: true })) {
    const file = join(path, entry.name);
    if (entry.isDirectory()) await inventory(file);
    else {
      if (!entry.isFile()) throw new Error("Package contains a nonregular file");
      const payload = await readFile(file);
      files.push({ path: relative(output, file).replaceAll("\\", "/"), bytes: payload.length,
        sha256: createHash("sha256").update(payload).digest("hex") });
    }
  }
}
await inventory(output);
await writeFile(`${output}-files.json`, `${JSON.stringify({ package: metadata.name, version: metadata.version,
  files }, null, 2)}\n`, { flag: "wx" });
console.log(`Built ${relative(root, output)}; review and npm pack this directory. Nothing was published.`);
