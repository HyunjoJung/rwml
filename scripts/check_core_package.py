#!/usr/bin/env python3
"""Fail closed when the published rwml crate leaks dev/corpus bloat or drifts."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import tarfile
import tomllib


SCHEMA = "rwml.core-package-gate.v1"
ROOT = Path(__file__).resolve().parents[1]
RELEASE_VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
EXPECTED_MSRV = "1.88"
MAX_ARCHIVE_BYTES = 2 << 20
MAX_UNPACKED_BYTES = 10 << 20
MAX_FILES = 160

ALLOWED_DEPENDENCIES = {
    "cfb",
    "encoding_rs",
    "flate2",
    "krilla",
    "parley",
    "quick-xml",
    "rwml-fonts",
    "skrifa",
    "thiserror",
    "zip",
}

EXPECTED_FEATURES = {
    "bundled-fonts": ["render", "dep:rwml-fonts"],
    "default": ["docx"],
    "docx": ["dep:zip", "dep:quick-xml", "dep:flate2"],
    "external-wasm-bindings": [],
    "render": ["dep:krilla", "dep:parley", "dep:skrifa"],
}

FORBIDDEN_TOP_LEVEL = {
    ".github",
    "bindings",
    "corpus",
    "docs",
    "fuzz",
    "local",
    "rwml-fonts",
    "scripts",
    "target",
    "tests",
    "viewer",
}

INTERNAL_PLANNING_PREFIXES = (
    "ROADMAP-",
    "MIGRATION-",
    "TRD-",
    "PRD-",
)
INTERNAL_PLANNING_BASENAMES = {"TRD.MD", "PRD.MD"}


def _safe_member_name(name: str) -> PurePosixPath | None:
    path = PurePosixPath(name)
    if not name or path.is_absolute() or ".." in path.parts or "\\" in name:
        return None
    return path


def _has_git_or_path_dep(table: object) -> bool:
    if not isinstance(table, dict):
        return False
    for dependency in table.values():
        if isinstance(dependency, dict) and any(
            key in dependency for key in ("git", "path")
        ):
            return True
    return False


def validate(
    crate: Path, manifest: Path = ROOT / "Cargo.toml"
) -> tuple[list[str], dict[str, object]]:
    errors: list[str] = []
    expected_version = None
    try:
        source_package = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]
        if not isinstance(source_package, dict):
            raise ValueError("invalid source core package metadata")
        candidate_version = source_package.get("version")
        if (
            source_package.get("name") != "rwml"
            or not isinstance(candidate_version, str)
            or RELEASE_VERSION.fullmatch(candidate_version) is None
        ):
            raise ValueError("invalid source core package identity")
        expected_version = candidate_version
    except (OSError, UnicodeError, KeyError, TypeError, ValueError):
        errors.append("source manifest must identify an rwml stable release")

    archive_bytes = crate.stat().st_size if crate.is_file() else 0
    archive_sha256 = ""
    file_count = 0
    unpacked_bytes = 0
    package_name = None
    package_version = None
    dependencies: list[str] = []
    features: dict[str, list[str]] = {}

    if not crate.is_file():
        errors.append("crate archive is missing")
    else:
        digest = hashlib.sha256()
        with crate.open("rb") as stream:
            for chunk in iter(lambda: stream.read(1 << 20), b""):
                digest.update(chunk)
        archive_sha256 = digest.hexdigest()
        if archive_bytes > MAX_ARCHIVE_BYTES:
            errors.append(
                f"archive bytes {archive_bytes} exceed {MAX_ARCHIVE_BYTES}"
            )
        try:
            with tarfile.open(crate, "r:gz") as package:
                members = package.getmembers()
                roots: set[str] = set()
                regular: dict[PurePosixPath, tarfile.TarInfo] = {}
                for member in members:
                    path = _safe_member_name(member.name)
                    if path is None:
                        errors.append("archive contains an unsafe member path")
                        continue
                    if path.parts:
                        roots.add(path.parts[0])
                    if member.isdir():
                        continue
                    if not member.isfile():
                        errors.append("archive contains a non-regular member")
                        continue
                    if path in regular:
                        errors.append("archive contains a duplicate member path")
                        continue
                    regular[path] = member
                    file_count += 1
                    unpacked_bytes += member.size

                if len(roots) != 1:
                    errors.append("archive must contain exactly one package root")
                    root = None
                else:
                    root = next(iter(roots))
                    if expected_version is not None and root != f"rwml-{expected_version}":
                        errors.append(
                            "archive root does not match source package identity"
                        )

                if file_count > MAX_FILES:
                    errors.append(f"file count {file_count} exceeds {MAX_FILES}")
                if unpacked_bytes > MAX_UNPACKED_BYTES:
                    errors.append(
                        f"unpacked bytes {unpacked_bytes} exceed {MAX_UNPACKED_BYTES}"
                    )

                if root is not None:
                    for path in regular:
                        relative = path.parts[1:]
                        if not relative:
                            errors.append("archive contains a file at its package root")
                            continue
                        if relative[0] in FORBIDDEN_TOP_LEVEL:
                            errors.append(f"forbidden package subtree: {relative[0]}")
                        if relative[0] == ".env" or relative[0].startswith(".env."):
                            errors.append(f"forbidden environment file: {relative[0]}")
                        if (
                            len(relative) >= 2
                            and relative[0] == "examples"
                            and relative[1] == "wasm-demo"
                        ):
                            errors.append(
                                "forbidden browser demo subtree: examples/wasm-demo"
                            )
                        basename = relative[-1].upper()
                        if (
                            basename.startswith(INTERNAL_PLANNING_PREFIXES)
                            or basename in INTERNAL_PLANNING_BASENAMES
                        ):
                            errors.append("internal planning document entered the package")

                    required = {
                        PurePosixPath(root, "Cargo.lock"),
                        PurePosixPath(root, "Cargo.toml"),
                        PurePosixPath(root, "Cargo.toml.orig"),
                        PurePosixPath(root, "LICENSE"),
                        PurePosixPath(root, "README.md"),
                        PurePosixPath(root, "assets", "blank.docx"),
                        PurePosixPath(root, "src", "lib.rs"),
                    }
                    missing = sorted(str(path) for path in required - regular.keys())
                    if missing:
                        errors.append("required package files are missing")

                    manifest_member = regular.get(PurePosixPath(root, "Cargo.toml"))
                    if manifest_member is not None:
                        stream = package.extractfile(manifest_member)
                        manifest_bytes = stream.read() if stream is not None else b""
                        try:
                            packaged = tomllib.loads(manifest_bytes.decode("utf-8"))
                        except (UnicodeDecodeError, tomllib.TOMLDecodeError):
                            errors.append("packaged Cargo.toml is invalid")
                        else:
                            metadata = packaged.get("package", {})
                            package_name = metadata.get("name")
                            package_version = metadata.get("version")
                            if (
                                package_name != "rwml"
                                or package_version != expected_version
                            ):
                                errors.append(
                                    "package identity does not match source manifest"
                                )
                            if metadata.get("rust-version") != EXPECTED_MSRV:
                                errors.append(
                                    f"packaged core MSRV is not {EXPECTED_MSRV}"
                                )
                            dependencies = sorted(packaged.get("dependencies", {}))
                            if set(dependencies) != ALLOWED_DEPENDENCIES:
                                errors.append("core dependency profile changed")
                            has_local_dep = _has_git_or_path_dep(
                                packaged.get("dependencies", {})
                            )
                            if not has_local_dep:
                                for target in packaged.get("target", {}).values():
                                    if isinstance(target, dict) and _has_git_or_path_dep(
                                        target.get("dependencies", {})
                                    ):
                                        has_local_dep = True
                                        break
                            if has_local_dep:
                                errors.append(
                                    "package contains a git or path dependency"
                                )
                            raw_features = packaged.get("features", {})
                            features = {
                                str(name): [str(value) for value in values]
                                for name, values in raw_features.items()
                                if isinstance(values, list)
                            }
                            if features != EXPECTED_FEATURES:
                                errors.append("core feature semantics changed")
        except (tarfile.TarError, OSError):
            errors.append("crate archive is not a readable gzip tar package")

    report: dict[str, object] = {
        "schema": SCHEMA,
        "passed": not errors,
        "package": {"name": package_name, "version": package_version},
        "archive_sha256": archive_sha256,
        "actual": {
            "archive_bytes": archive_bytes,
            "unpacked_bytes": unpacked_bytes,
            "files": file_count,
        },
        "limits": {
            "archive_bytes": MAX_ARCHIVE_BYTES,
            "unpacked_bytes": MAX_UNPACKED_BYTES,
            "files": MAX_FILES,
        },
        "dependencies": dependencies,
        "features": features,
        "errors": errors,
    }
    return errors, report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("crate", type=Path)
    parser.add_argument(
        "--manifest",
        type=Path,
        default=ROOT / "Cargo.toml",
        help="checked-out source manifest that owns the expected package version",
    )
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    errors, report = validate(args.crate, args.manifest)
    rendered = json.dumps(
        report, ensure_ascii=True, sort_keys=True, separators=(",", ":")
    )
    print(rendered)
    if args.output is not None:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(rendered + "\n", encoding="utf-8")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
