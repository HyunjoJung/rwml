#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const NODE_DIR = path.resolve(__dirname, "..");
const REPO_ROOT = path.resolve(NODE_DIR, "..", "..");
const MAIN_PKG = JSON.parse(
  fs.readFileSync(path.join(NODE_DIR, "package.json"), "utf8")
);

const TARGET_MAP = {
  "x86_64-pc-windows-msvc": {
    triple: "win32-x64-msvc",
    os: ["win32"],
    cpu: ["x64"],
    cdylib: "rwml_native.dll",
  },
  "x86_64-unknown-linux-gnu": {
    triple: "linux-x64-gnu",
    os: ["linux"],
    cpu: ["x64"],
    libc: ["glibc"],
    cdylib: "librwml_native.so",
  },
  "aarch64-unknown-linux-gnu": {
    triple: "linux-arm64-gnu",
    os: ["linux"],
    cpu: ["arm64"],
    libc: ["glibc"],
    cdylib: "librwml_native.so",
  },
  "x86_64-apple-darwin": {
    triple: "darwin-x64",
    os: ["darwin"],
    cpu: ["x64"],
    cdylib: "librwml_native.dylib",
  },
  "aarch64-apple-darwin": {
    triple: "darwin-arm64",
    os: ["darwin"],
    cpu: ["arm64"],
    cdylib: "librwml_native.dylib",
  },
};

function detectHostRustTarget() {
  const { platform, arch } = process;
  if (platform === "win32" && arch === "x64") return "x86_64-pc-windows-msvc";
  if (platform === "linux" && arch === "x64") return "x86_64-unknown-linux-gnu";
  if (platform === "linux" && arch === "arm64") return "aarch64-unknown-linux-gnu";
  if (platform === "darwin" && arch === "x64") return "x86_64-apple-darwin";
  if (platform === "darwin" && arch === "arm64") return "aarch64-apple-darwin";
  throw new Error(`Unsupported host platform/arch: ${platform}-${arch}`);
}

function parseArgs(argv) {
  const opts = {
    release: true,
    render: false,
    locked: true,
    offline: false,
    target: null,
    toolchain: null,
    stagePlatformDir: null,
    copyLocal: true,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--debug") {
      opts.release = false;
    } else if (arg === "--release") {
      opts.release = true;
    } else if (arg === "--render") {
      opts.render = true;
    } else if (arg === "--no-locked") {
      opts.locked = false;
    } else if (arg === "--offline") {
      opts.offline = true;
    } else if (arg === "--no-copy-local") {
      opts.copyLocal = false;
    } else if (arg === "--target") {
      opts.target = argv[++i];
    } else if (arg === "--toolchain") {
      opts.toolchain = argv[++i];
    } else if (arg === "--stage-platform") {
      opts.stagePlatformDir = argv[++i];
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return opts;
}

function stagePlatformPackage(stageDir, info, binarySourcePath) {
  const pkgName = `rwml-native-${info.triple}`;
  const nodeFileName = `rwml-native.${info.triple}.node`;
  fs.rmSync(stageDir, { recursive: true, force: true });
  fs.mkdirSync(stageDir, { recursive: true });

  fs.copyFileSync(binarySourcePath, path.join(stageDir, nodeFileName));
  fs.copyFileSync(path.join(NODE_DIR, "LICENSE"), path.join(stageDir, "LICENSE"));
  const noticesPath = path.join(NODE_DIR, "THIRD_PARTY_NOTICES.txt");
  if (fs.existsSync(noticesPath)) {
    fs.copyFileSync(noticesPath, path.join(stageDir, "THIRD_PARTY_NOTICES.txt"));
  }

  const readme = [
    `# ${pkgName}`,
    "",
    `Prebuilt native binary (\`${info.triple}\`) for [\`rwml-native\`](https://www.npmjs.com/package/rwml-native).`,
    "",
    "Install `rwml-native` directly instead of installing this platform package manually.",
    "",
  ].join("\n");
  fs.writeFileSync(path.join(stageDir, "README.md"), readme, "utf8");

  const pkgJson = {
    name: pkgName,
    version: MAIN_PKG.version,
    description: `Prebuilt ${info.triple} native binary for rwml-native`,
    license: MAIN_PKG.license,
    author: MAIN_PKG.author,
    repository: MAIN_PKG.repository,
    homepage: MAIN_PKG.homepage,
    os: info.os,
    cpu: info.cpu,
    ...(info.libc ? { libc: info.libc } : {}),
    main: `./${nodeFileName}`,
    files: [
      nodeFileName,
      "README.md",
      "LICENSE",
      ...(fs.existsSync(noticesPath) ? ["THIRD_PARTY_NOTICES.txt"] : []),
    ],
    engines: MAIN_PKG.engines,
    publishConfig: MAIN_PKG.publishConfig,
  };
  fs.writeFileSync(
    path.join(stageDir, "package.json"),
    `${JSON.stringify(pkgJson, null, 2)}\n`,
    "utf8"
  );
  console.log(`Staged platform package ${pkgName} at ${stageDir}`);
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const rustTarget = opts.target || detectHostRustTarget();
  const info = TARGET_MAP[rustTarget];
  if (!info) {
    throw new Error(`Unsupported Rust target: ${rustTarget}`);
  }

  const cargoArgs = [];
  if (opts.toolchain) {
    cargoArgs.push(`+${opts.toolchain}`);
  }
  cargoArgs.push(
    "build",
    "--manifest-path",
    path.join(NODE_DIR, "Cargo.toml")
  );
  if (opts.release) {
    cargoArgs.push("--release");
  }
  if (opts.locked) {
    cargoArgs.push("--locked");
  }
  if (opts.offline) {
    cargoArgs.push("--offline");
  }
  if (opts.render) {
    cargoArgs.push("--features", "render,bundled-fonts");
  }
  if (opts.target) {
    cargoArgs.push("--target", opts.target);
  }

  console.log(`Running: cargo ${cargoArgs.join(" ")}`);
  execFileSync("cargo", cargoArgs, {
    cwd: REPO_ROOT,
    stdio: "inherit",
  });

  const profileDir = opts.release ? "release" : "debug";
  const cargoTargetRoot = process.env.CARGO_TARGET_DIR
    ? path.resolve(process.env.CARGO_TARGET_DIR)
    : path.join(NODE_DIR, "target");
  const targetDir = opts.target
    ? path.join(cargoTargetRoot, opts.target, profileDir)
    : path.join(cargoTargetRoot, profileDir);
  const builtBinary = path.join(targetDir, info.cdylib);
  if (!fs.existsSync(builtBinary)) {
    throw new Error(`Expected compiled binary not found: ${builtBinary}`);
  }

  if (opts.copyLocal) {
    const localOut = path.join(NODE_DIR, `rwml-native.${info.triple}.node`);
    fs.copyFileSync(builtBinary, localOut);
    console.log(`Copied native addon to ${localOut}`);
  }

  if (opts.stagePlatformDir) {
    stagePlatformPackage(path.resolve(opts.stagePlatformDir), info, builtBinary);
  }
}

main();
