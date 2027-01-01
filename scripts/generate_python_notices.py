#!/usr/bin/env python3
"""Generate legal notices for the locked rwml-py production dependency closure."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "bindings" / "python" / "Cargo.toml"
LOCK = ROOT / "bindings" / "python" / "Cargo.lock"
OUTPUT = ROOT / "bindings" / "python" / "THIRD_PARTY_NOTICES.txt"


def payload(toolchain: str | None = None) -> bytes:
    cmd = ["cargo"]
    if toolchain:
        cmd.append(f"+{toolchain}")
    cmd.extend(
        [
            "metadata",
            "--manifest-path",
            str(MANIFEST),
            "--format-version",
            "1",
            "--all-features",
            "--locked",
            "--offline",
        ]
    )
    metadata = json.loads(
        subprocess.check_output(cmd, cwd=ROOT, text=True, encoding="utf-8")
    )
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    pending, visited = [metadata["resolve"]["root"]], set()
    while pending:
        current = pending.pop()
        if current in visited:
            continue
        visited.add(current)
        pending.extend(
            d["pkg"]
            for d in nodes[current]["deps"]
            if any(k["kind"] in (None, "build") for k in d["dep_kinds"])
        )

    checksums = {
        (p["name"], p["version"]): p.get("checksum")
        for p in tomllib.loads(LOCK.read_text(encoding="utf-8"))["package"]
    }

    texts: dict[str, str] = {}
    sections: list[str] = []
    third_party = sorted(
        (packages[p] for p in visited if packages[p]["source"]),
        key=lambda p: (p["name"], p["version"]),
    )
    for package in third_party:
        directory = Path(package["manifest_path"]).parent
        legal = sorted(
            p
            for p in directory.rglob("*")
            if p.is_file()
            and p.name.lower().startswith(
                ("license", "licence", "copying", "copyright", "notice", "unlicense")
            )
        )
        if package.get("license_file"):
            explicit = directory / package["license_file"]
            if explicit.is_file() and explicit not in legal:
                legal.append(explicit)
                legal.sort()
        if not legal:
            if not package.get("license"):
                raise ValueError(
                    f"Missing legal text and SPDX license for {package['name']} {package['version']}"
                )
            lines = [
                "=" * 79,
                f"PACKAGE: {package['name']} {package['version']}",
                f"Declared license: {package['license']}",
                f"Registry archive SHA-256: {checksums[(package['name'], package['version'])]}",
                "Legal files: (none packaged in crate archive; SPDX license declared in Cargo.toml)",
            ]
            sections.append("\n".join(lines))
            continue
        lines = [
            "=" * 79,
            f"PACKAGE: {package['name']} {package['version']}",
            f"Declared license: {package['license']}",
            f"Registry archive SHA-256: {checksums[(package['name'], package['version'])]}",
            "Legal files:",
        ]
        for path in legal:
            if path.is_symlink() or not path.resolve().is_relative_to(
                directory.resolve()
            ):
                raise ValueError(f"Legal file escapes its crate: {path}")
            data = path.read_bytes()
            if len(data) > 4 * 1024 * 1024:
                raise ValueError(f"Legal file exceeds review bound: {path}")
            digest = hashlib.sha256(data).hexdigest()
            texts[digest] = (
                data.decode("utf-8", errors="replace")
                .replace("\r\n", "\n")
                .replace("\r", "\n")
            )
            lines.append(f"- {path.relative_to(directory).as_posix()}: {digest}")
        sections.append("\n".join(lines))

    # Also include rwml-fonts OFL notices when bundled-fonts is part of the closure.
    fonts_dir = ROOT / "rwml-fonts"
    ofl_files = sorted(fonts_dir.glob("OFL*.txt"))
    if ofl_files:
        lines = [
            "=" * 79,
            "PACKAGE: rwml-fonts (local bundled Noto Sans subsets)",
            "Declared license: OFL-1.1",
            "Legal files:",
        ]
        for path in ofl_files:
            data = path.read_bytes()
            digest = hashlib.sha256(data).hexdigest()
            texts[digest] = (
                data.decode("utf-8")
                .replace("\r\n", "\n")
                .replace("\r", "\n")
            )
            lines.append(f"- {path.relative_to(fonts_dir).as_posix()}: {digest}")
        sections.append("\n".join(lines))

    lock_sha = hashlib.sha256(LOCK.read_bytes()).hexdigest()
    header = (
        "RWML PYTHON THIRD-PARTY NOTICES\n"
        "Generated by scripts/generate_python_notices.py. Do not edit manually.\n\n"
        "Scope: bindings/python/Cargo.toml (--all-features, all target platforms);\n"
        "normal and build dependency edges, including proc-macro support and\n"
        "optional bundled font subsets; zero Python runtime dependencies.\n"
        "Legal texts are deduplicated by raw SHA-256 and displayed with LF newlines.\n"
        f"Cargo.lock SHA-256: {lock_sha}\n"
        f"Third-party packages: {len(sections)}; unique legal texts: {len(texts)}\n"
    )
    legal_texts = [
        f"{'=' * 79}\nLEGAL TEXT SHA-256: {digest}\n\n{text.rstrip()}"
        for digest, text in sorted(texts.items())
    ]
    return ("\n\n".join([header, *sections, *legal_texts]) + "\n").encode("utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument(
        "--toolchain",
        default=None,
        help="optional rustup toolchain override (e.g. 1.92.0)",
    )
    args = parser.parse_args(argv)
    expected = payload(toolchain=args.toolchain)
    if args.check:
        if not OUTPUT.is_file() or OUTPUT.read_bytes() != expected:
            print(
                "Python notices differ from the locked dependency closure",
                file=sys.stderr,
            )
            return 1
        print("Python third-party notices: ok")
        return 0
    OUTPUT.write_bytes(expected)
    print(f"Wrote {OUTPUT.relative_to(ROOT).as_posix()} ({len(expected)} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
