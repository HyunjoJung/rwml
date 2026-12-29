#!/usr/bin/env python3
"""Validate generated rwml-wasm exports, metadata, CSP compatibility, and bundle budgets."""

from __future__ import annotations

import argparse
import base64
import hashlib
from html.parser import HTMLParser
import json
from pathlib import Path, PurePosixPath
import re
import sys
import tarfile


SCHEMA = "rwml.wasm-bundle-budget.v1"

# Budgets derived from measured rwml-wasm 0.1.8 outputs (~2.3 MB .wasm, ~1.8 MB .tgz).
MAX_WASM_BYTES = 3_584 * 1024  # 3.5 MiB
MAX_JS_BYTES = 128 * 1024  # 128 KiB
MAX_ARCHIVE_BYTES = 2_560 * 1024  # 2.5 MiB
MAX_UNPACKED_BYTES = 8 * 1024 * 1024  # 8 MiB
MAX_NOTICE_BYTES = 512 * 1024  # 512 KiB
MAX_ARCHIVE_MEMBERS = 64

REQUIRED_FILES = (
    "package.json",
    "README.md",
    "LICENSE",
    "THIRD_PARTY_LICENSES.md",
    "THIRD_PARTY_NOTICES.txt",
    "node/rwml_wasm.js",
    "node/rwml_wasm.d.ts",
    "node/rwml_wasm_bg.wasm",
    "node/rwml_wasm_bg.wasm.d.ts",
    "web/rwml_wasm.js",
    "web/rwml_wasm.d.ts",
    "web/rwml_wasm_bg.wasm",
    "web/rwml_wasm_bg.wasm.d.ts",
    "web/package.json",
)
EXPECTED_FILES = frozenset(REQUIRED_FILES)
REQUIRED_TYPES = (
    "RwmlEditResult",
    "RwmlErrorObject",
    "editDocx",
    "extractText",
    "inspectEditableParagraphs",
    "maxEditOperations",
    "maxEditOperationsJsonBytes",
    "maxExportOutputBytes",
    "maxInputBytes",
    "reportJson",
    "toDocx",
    "toHtml",
    "toMarkdown",
)
GIT_SHA_RE = re.compile(r"[0-9a-f]{40}")
SEMVER_RE = re.compile(
    r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$"
)
EXPECTED_AUTHOR = {
    "name": "Hyunjo Jung",
    "url": "https://github.com/HyunjoJung",
}
EXPECTED_KEYWORDS = ["word", "doc", "docx", "wasm", "markdown", "rust"]
UNSAFE_JS_CSP_PATTERNS = (
    ("eval", re.compile(r"\beval\s*\(")),
    ("new Function", re.compile(r"\bnew\s+Function\s*\(")),
)


class _HtmlCspPolicy(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.inline_style = False
        self.inline_script = False

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        attributes = dict(attrs)
        if tag == "style" or "style" in attributes:
            self.inline_style = True
        if tag == "script" and attributes.get("src") is None:
            self.inline_script = True


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _file_digest(path: Path, algorithm: str) -> bytes:
    digest = hashlib.new(algorithm)
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.digest()


def _safe_archive_name(name: str) -> str | None:
    if "\\" in name or "\0" in name:
        return None
    path = PurePosixPath(name)
    if path.is_absolute() or ".." in path.parts or not path.parts:
        return None
    if path.parts[0] != "package" or len(path.parts) < 2:
        return None
    return PurePosixPath(*path.parts[1:]).as_posix()


def check_html_csp(path: Path) -> list[str]:
    errors: list[str] = []
    try:
        html = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as error:
        return [f"invalid HTML file {path.name}: {error}"]
    policy = _HtmlCspPolicy()
    policy.feed(html)
    policy.close()
    if policy.inline_style or policy.inline_script:
        errors.append(f"{path.name} must not require unsafe-inline CSP")
    return errors


def validate(
    package_dir: Path,
    archive: Path | None = None,
    git_rev: str | None = None,
    npm_pack: Path | None = None,
    check_html: list[Path] | None = None,
) -> tuple[list[str], dict[str, object]]:
    errors: list[str] = []
    files: dict[str, dict[str, int | str]] = {}
    actual_files: set[str] = set()
    if not package_dir.is_dir():
        errors.append(f"package directory does not exist: {package_dir}")
    else:
        for path in package_dir.rglob("*"):
            relative = path.relative_to(package_dir).as_posix()
            if path.is_symlink():
                errors.append(f"package contains symbolic link: {relative}")
            elif path.is_file():
                actual_files.add(relative)
                if path.suffix.lower() in {".html", ".htm"}:
                    errors.extend(check_html_csp(path))

    for html_path in check_html or []:
        errors.extend(check_html_csp(html_path))

    missing_files = EXPECTED_FILES - actual_files
    unexpected_files = actual_files - EXPECTED_FILES
    for relative in sorted(missing_files):
        errors.append(f"missing package file: {relative}")
    for relative in sorted(unexpected_files):
        errors.append(f"unexpected package file: {relative}")
    for relative in REQUIRED_FILES:
        path = package_dir / relative
        if not path.is_file():
            continue
        files[relative] = {"bytes": path.stat().st_size, "sha256": _sha256(path)}

    metadata_path = package_dir / "package.json"
    metadata: dict[str, object] = {}
    if metadata_path.is_file():
        try:
            decoded = json.loads(metadata_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            errors.append(f"invalid package.json: {error}")
        else:
            if isinstance(decoded, dict):
                metadata = decoded
            else:
                errors.append("package.json must contain a JSON object")

    if metadata.get("name") != "rwml-wasm":
        errors.append("package.json name must be rwml-wasm")
    version = metadata.get("version")
    if not isinstance(version, str) or SEMVER_RE.fullmatch(version) is None:
        errors.append("package.json version must be valid SemVer")
    if metadata.get("license") != "MIT":
        errors.append("package.json license must be MIT")
    if metadata.get("author") != EXPECTED_AUTHOR:
        errors.append("package.json author must identify the public maintainer")
    if metadata.get("repository") != {
        "type": "git",
        "url": "git+https://github.com/HyunjoJung/rwml.git",
        "directory": "bindings/wasm",
    }:
        errors.append("package.json repository must identify the public binding source")
    if metadata.get("homepage") != "https://github.com/HyunjoJung/rwml":
        errors.append("package.json homepage must identify the public repository")
    if metadata.get("keywords") != EXPECTED_KEYWORDS:
        errors.append("package.json keywords must identify the supported formats")
    if metadata.get("engines") != {"node": ">=20"}:
        errors.append("package.json engines must require Node.js 20 or newer")
    publish_config = metadata.get("publishConfig")
    if not isinstance(publish_config, dict) or publish_config.get("access") != "public":
        errors.append("package.json publishConfig.access must be public")
    if not isinstance(publish_config, dict) or publish_config.get("provenance") is not True:
        errors.append("package.json publishConfig.provenance must be true")
    if metadata.get("private") is True:
        errors.append("package.json must be publishable")
    if metadata.get("main") != "./node/rwml_wasm.js":
        errors.append("package.json main must select the Node binding")
    if "module" in metadata or "browser" in metadata:
        errors.append("package.json must use conditional exports for browser selection")
    if metadata.get("types") != "./node/rwml_wasm.d.ts":
        errors.append("package.json types must select Node declarations")
    if metadata.get("type") != "commonjs":
        errors.append("package.json type must preserve the Node CommonJS entry point")
    if metadata.get("sideEffects") is not False:
        errors.append("package.json sideEffects must be false")
    for field in ("dependencies", "optionalDependencies", "peerDependencies"):
        if metadata.get(field) not in (None, {}):
            errors.append(f"package.json must remain free of {field}")

    expected_exports = {
        ".": {
            "browser": {
                "types": "./web/rwml_wasm.d.ts",
                "default": "./web/rwml_wasm.js",
            },
            "node": {
                "types": "./node/rwml_wasm.d.ts",
                "default": "./node/rwml_wasm.js",
            },
            "types": "./node/rwml_wasm.d.ts",
            "default": "./node/rwml_wasm.js",
        },
        "./web": {
            "types": "./web/rwml_wasm.d.ts",
            "default": "./web/rwml_wasm.js",
        },
        "./web/rwml_wasm_bg.wasm": "./web/rwml_wasm_bg.wasm",
    }
    if metadata.get("exports") != expected_exports:
        errors.append(
            "package.json exports must map condition-correct web and Node bindings"
        )
    required_package_files = [
        "node",
        "web",
        "README.md",
        "LICENSE",
        "THIRD_PARTY_LICENSES.md",
        "THIRD_PARTY_NOTICES.txt",
    ]
    if metadata.get("files") != required_package_files:
        errors.append("package.json files must list exactly the npm release assets")

    license_summary_path = package_dir / "THIRD_PARTY_LICENSES.md"
    license_summary: dict[str, int | str] | None = None
    if license_summary_path.is_file():
        notice_text = license_summary_path.read_text(encoding="utf-8")
        if "Third-Party" not in notice_text and "third-party" not in notice_text.lower():
            errors.append("third-party license summary is missing expected heading")
        license_summary = {
            "bytes": license_summary_path.stat().st_size,
            "sha256": _sha256(license_summary_path),
        }

    generated_notice_path = package_dir / "THIRD_PARTY_NOTICES.txt"
    generated_notice: dict[str, int | str] | None = None
    if generated_notice_path.is_file():
        payload = generated_notice_path.read_bytes()
        try:
            generated_text = payload.decode("utf-8")
        except UnicodeDecodeError as error:
            errors.append(f"generated third-party notice must be UTF-8: {error}")
        else:
            if len(payload) > MAX_NOTICE_BYTES:
                errors.append("generated third-party notice exceeds its size budget")
            if b"\r" in payload:
                errors.append("generated third-party notice must use LF line endings")
            required_notice_text = (
                "RWML WASM THIRD-PARTY NOTICES\n",
                "Generated by scripts/generate_wasm_notices.py. Do not edit manually.",
                "Scope: bindings/wasm/Cargo.toml, wasm32-unknown-unknown",
                "PACKAGE: wasm-bindgen ",
                "LEGAL TEXT SHA-256: ",
            )
            for required in required_notice_text:
                if required not in generated_text:
                    errors.append(
                        f"generated third-party notice is missing: {required.strip()}"
                    )
            lock_match = re.search(
                r"^Cargo\.lock SHA-256: ([0-9a-f]{64})$",
                generated_text,
                re.MULTILINE,
            )
            counts_match = re.search(
                r"^Third-party packages: ([1-9][0-9]*); unique legal texts: ([1-9][0-9]*)$",
                generated_text,
                re.MULTILINE,
            )
            if lock_match is None:
                errors.append(
                    "generated third-party notice lacks a locked Cargo.lock SHA-256"
                )
            if counts_match is None:
                errors.append(
                    "generated third-party notice lacks package/legal-text counts"
                )
            else:
                if int(counts_match.group(1)) != generated_text.count("\nPACKAGE: "):
                    errors.append("generated third-party notice package count differs")
                if int(counts_match.group(2)) != generated_text.count(
                    "\nLEGAL TEXT SHA-256: "
                ):
                    errors.append(
                        "generated third-party notice legal-text count differs"
                    )
            if "file://" in generated_text or re.search(
                r"(?:[A-Za-z]:\\|/(?:Users|home)/[^/\s]+/)", generated_text
            ):
                errors.append("generated third-party notice contains a host path")
            generated_notice = {
                "bytes": len(payload),
                "sha256": _sha256_bytes(payload),
            }

    web_metadata_path = package_dir / "web" / "package.json"
    if web_metadata_path.is_file():
        try:
            web_metadata = json.loads(web_metadata_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            errors.append(f"invalid web/package.json: {error}")
        else:
            if web_metadata != {"type": "module"}:
                errors.append("web/package.json must mark the browser binding as ESM")

    csp_checks: dict[str, bool] = {}
    for target in ("node", "web"):
        declarations = package_dir / target / "rwml_wasm.d.ts"
        if declarations.is_file():
            text = declarations.read_text(encoding="utf-8")
            for symbol in REQUIRED_TYPES:
                if symbol not in text:
                    errors.append(f"{target} declarations omit {symbol}")
            has_default_init = "export default function" in text
            if target == "node" and has_default_init:
                errors.append(
                    "node declarations must not advertise browser initialization"
                )
            if target == "web" and not has_default_init:
                errors.append(
                    "web declarations must advertise browser initialization"
                )
        wasm = package_dir / target / "rwml_wasm_bg.wasm"
        if wasm.is_file():
            size = wasm.stat().st_size
            if wasm.read_bytes()[:4] != b"\0asm":
                errors.append(f"{target} output is not a WebAssembly module")
            if size > MAX_WASM_BYTES:
                errors.append(
                    f"{target} wasm bundle is {size} bytes; budget is {MAX_WASM_BYTES}"
                )
        glue = package_dir / target / "rwml_wasm.js"
        if glue.is_file():
            if glue.stat().st_size > MAX_JS_BYTES:
                errors.append(
                    f"{target} JavaScript glue is {glue.stat().st_size} bytes; "
                    f"budget is {MAX_JS_BYTES}"
                )
            glue_text = glue.read_text(encoding="utf-8", errors="replace")
            csp_ok = True
            for label, pattern in UNSAFE_JS_CSP_PATTERNS:
                if pattern.search(glue_text):
                    csp_ok = False
                    errors.append(
                        f"{target} JavaScript glue uses {label} (violates strict CSP)"
                    )
            csp_checks[f"{target}/rwml_wasm.js"] = csp_ok

    archive_data: dict[str, object] | None = None
    if archive is not None:
        if not archive.is_file():
            errors.append(f"missing npm archive: {archive}")
        else:
            if isinstance(version, str) and SEMVER_RE.fullmatch(version):
                expected_name = f"rwml-wasm-{version}.tgz"
                if archive.name != expected_name:
                    errors.append(f"npm archive name must be {expected_name}")
            archive_data = {
                "name": archive.name,
                "bytes": archive.stat().st_size,
                "sha256": _sha256(archive),
                "shasum": _file_digest(archive, "sha1").hex(),
                "integrity": "sha512-"
                + base64.b64encode(_file_digest(archive, "sha512")).decode("ascii"),
            }
            if archive.stat().st_size > MAX_ARCHIVE_BYTES:
                errors.append(
                    f"npm archive is {archive.stat().st_size} bytes; "
                    f"budget is {MAX_ARCHIVE_BYTES}"
                )
            try:
                with tarfile.open(archive, "r|gz") as package:
                    archive_files: list[str] = []
                    archive_hashes: dict[str, str] = {}
                    unpacked_bytes = 0
                    for member_index, member in enumerate(package, start=1):
                        if member_index > MAX_ARCHIVE_MEMBERS:
                            errors.append(
                                "npm archive contains more than "
                                f"{MAX_ARCHIVE_MEMBERS} members"
                            )
                            break
                        if member.size < 0:
                            errors.append(
                                f"npm archive member has invalid size: {member.name}"
                            )
                            break
                        unpacked_bytes += member.size
                        if unpacked_bytes > MAX_UNPACKED_BYTES:
                            errors.append(
                                f"npm archive expands to more than {MAX_UNPACKED_BYTES} bytes"
                            )
                            break
                        relative = _safe_archive_name(member.name)
                        if relative is None:
                            errors.append(
                                f"npm archive contains unsafe member: {member.name}"
                            )
                            continue
                        if not member.isfile():
                            errors.append(
                                f"npm archive contains non-file member: {relative}"
                            )
                            continue
                        archive_files.append(relative)
                        source = files.get(relative)
                        if source is None or archive_files.count(relative) > 1:
                            continue
                        if member.size != source["bytes"]:
                            errors.append(
                                f"npm archive member size differs: {relative}"
                            )
                            continue
                        extracted = package.extractfile(member)
                        if extracted is None:
                            errors.append(
                                f"npm archive member is unreadable: {relative}"
                            )
                            continue
                        payload = extracted.read()
                        if len(payload) != member.size:
                            errors.append(
                                f"npm archive member size differs: {relative}"
                            )
                            continue
                        archive_hashes[relative] = _sha256_bytes(payload)
            except (OSError, tarfile.TarError) as error:
                errors.append(f"invalid npm archive: {error}")
            else:
                archive_data["unpacked_bytes"] = unpacked_bytes
                archive_file_set = set(archive_files)
                if len(archive_files) != len(archive_file_set):
                    errors.append("npm archive contains duplicate files")
                for relative in sorted(EXPECTED_FILES - archive_file_set):
                    errors.append(f"npm archive missing file: {relative}")
                for relative in sorted(archive_file_set - EXPECTED_FILES):
                    errors.append(f"npm archive contains unexpected file: {relative}")
                for relative in sorted(EXPECTED_FILES & archive_file_set):
                    source = files.get(relative)
                    packed_sha = archive_hashes.get(relative)
                    if source is not None and packed_sha != source["sha256"]:
                        errors.append(
                            f"npm archive member differs from package directory: {relative}"
                        )

    npm_pack_data: dict[str, int | str] | None = None
    if npm_pack is not None:
        if archive is None or archive_data is None:
            errors.append("npm pack receipt requires a validated archive")
        elif not npm_pack.is_file():
            errors.append(f"missing npm pack receipt: {npm_pack}")
        else:
            try:
                receipt = json.loads(npm_pack.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError) as error:
                errors.append(f"invalid npm pack receipt: {error}")
            else:
                if (
                    not isinstance(receipt, list)
                    or len(receipt) != 1
                    or not isinstance(receipt[0], dict)
                ):
                    errors.append("npm pack receipt must contain exactly one package")
                else:
                    row = receipt[0]
                    expected_receipt = {
                        "name": metadata.get("name"),
                        "version": metadata.get("version"),
                        "filename": archive_data.get("name"),
                        "size": archive_data.get("bytes"),
                        "unpackedSize": archive_data.get("unpacked_bytes"),
                        "shasum": archive_data.get("shasum"),
                        "integrity": archive_data.get("integrity"),
                        "entryCount": len(EXPECTED_FILES),
                    }
                    for field, expected in expected_receipt.items():
                        if row.get(field) != expected:
                            errors.append(f"npm pack receipt differs: {field}")
                    npm_pack_data = {
                        "bytes": npm_pack.stat().st_size,
                        "sha256": _sha256(npm_pack),
                    }

    normalized_git_rev = git_rev.lower() if git_rev is not None else None
    if (
        normalized_git_rev is not None
        and GIT_SHA_RE.fullmatch(normalized_git_rev) is None
    ):
        errors.append("git revision must be a full lowercase SHA-1")

    report: dict[str, object] = {
        "schema": SCHEMA,
        "git_rev": normalized_git_rev,
        "package": {"name": metadata.get("name"), "version": metadata.get("version")},
        "budgets": {
            "wasm_bytes_per_target": MAX_WASM_BYTES,
            "javascript_bytes_per_target": MAX_JS_BYTES,
            "npm_archive_bytes": MAX_ARCHIVE_BYTES,
            "npm_unpacked_bytes": MAX_UNPACKED_BYTES,
            "third_party_notice_bytes": MAX_NOTICE_BYTES,
        },
        "csp": csp_checks,
        "files": dict(sorted(files.items())),
        "license_summary": license_summary,
        "third_party_notice": generated_notice,
        "archive": archive_data,
        "npm_pack": npm_pack_data,
        "passed": not errors,
    }
    return errors, report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package_dir", type=Path)
    parser.add_argument("--archive", type=Path)
    parser.add_argument("--git-rev")
    parser.add_argument("--npm-pack", type=Path)
    parser.add_argument("--check-html", action="append", type=Path, default=[])
    parser.add_argument("--write-report", type=Path)
    args = parser.parse_args(argv)

    errors, report = validate(
        args.package_dir,
        args.archive,
        args.git_rev,
        args.npm_pack,
        check_html=args.check_html,
    )
    if args.write_report:
        args.write_report.parent.mkdir(parents=True, exist_ok=True)
        args.write_report.write_text(
            json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
    if errors:
        for error in errors:
            print(f"WASM package: {error}", file=sys.stderr)
        return 1
    print(
        "WASM package: "
        f"version={report['package']['version']} files={len(report['files'])} budgets=ok"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
