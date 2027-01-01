"use strict";

const fs = require("node:fs");
const path = require("node:path");

function isMuslLinux() {
  if (process.platform !== "linux") {
    return false;
  }
  if (typeof process.report?.getReport === "function") {
    const report = process.report.getReport();
    const header = report && typeof report === "object" ? report.header : null;
    if (header && typeof header === "object" && header.glibcVersionRuntime) {
      return false;
    }
  }
  try {
    const lddPath = "/usr/bin/ldd";
    if (fs.existsSync(lddPath)) {
      const content = fs.readFileSync(lddPath, "utf8");
      if (content.includes("musl")) {
        return true;
      }
      if (content.includes("GNU libc") || content.includes("GLIBC")) {
        return false;
      }
    }
  } catch {
    // Fall through to gnu default when detection is unavailable.
  }
  return false;
}

function resolvePlatformTarget() {
  const { platform, arch } = process;
  if (platform === "win32" && arch === "x64") {
    return {
      triple: "win32-x64-msvc",
      localFile: "rwml-native.win32-x64-msvc.node",
      packageName: "rwml-native-win32-x64-msvc",
    };
  }
  if (platform === "darwin" && arch === "arm64") {
    return {
      triple: "darwin-arm64",
      localFile: "rwml-native.darwin-arm64.node",
      packageName: "rwml-native-darwin-arm64",
    };
  }
  if (platform === "darwin" && arch === "x64") {
    return {
      triple: "darwin-x64",
      localFile: "rwml-native.darwin-x64.node",
      packageName: "rwml-native-darwin-x64",
    };
  }
  if (platform === "linux" && arch === "x64") {
    if (isMuslLinux()) {
      throw new Error(
        "Unsupported Linux libc (musl) for rwml-native; prebuilt binaries target glibc (linux-x64-gnu)"
      );
    }
    return {
      triple: "linux-x64-gnu",
      localFile: "rwml-native.linux-x64-gnu.node",
      packageName: "rwml-native-linux-x64-gnu",
    };
  }
  if (platform === "linux" && arch === "arm64") {
    if (isMuslLinux()) {
      throw new Error(
        "Unsupported Linux libc (musl) for rwml-native; prebuilt binaries target glibc (linux-arm64-gnu)"
      );
    }
    return {
      triple: "linux-arm64-gnu",
      localFile: "rwml-native.linux-arm64-gnu.node",
      packageName: "rwml-native-linux-arm64-gnu",
    };
  }
  throw new Error(
    `Unsupported platform/architecture for rwml-native: ${platform}-${arch}. ` +
      "Supported targets: linux-x64-gnu, linux-arm64-gnu, darwin-x64, darwin-arm64, win32-x64-msvc."
  );
}

let cachedBinding = null;

function loadNativeBinding() {
  if (cachedBinding !== null) {
    return cachedBinding;
  }
  const target = resolvePlatformTarget();
  const loadErrors = [];

  const localPath = path.join(__dirname, target.localFile);
  if (fs.existsSync(localPath)) {
    try {
      cachedBinding = require(localPath);
      return cachedBinding;
    } catch (err) {
      loadErrors.push(`local ${target.localFile}: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  try {
    cachedBinding = require(target.packageName);
    return cachedBinding;
  } catch (err) {
    loadErrors.push(`package ${target.packageName}: ${err instanceof Error ? err.message : String(err)}`);
  }

  throw new Error(
    `Failed to load native binding for rwml-native (${target.triple}). ` +
      `Ensure optional dependency "${target.packageName}" is installed or build locally with "npm run build". ` +
      `Details: ${loadErrors.join("; ")}`
  );
}

module.exports = {
  loadNativeBinding,
  resolvePlatformTarget,
};
