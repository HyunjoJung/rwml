#!/usr/bin/env python3
"""Validate multi-package identity, lockfile, MSRV, and CHANGELOG alignment.

Package versions remain in their owning manifests. scripts/package-identities.json
records package names, local dependency edges, shared version groups, lockfile
ownership, and supported Rust MSRV floors.
"""

from __future__ import annotations

import datetime
import json
from pathlib import Path
import posixpath
import re
import sys
import tomllib


ROOT = Path(__file__).resolve().parents[1]
POLICY = "scripts/package-identities.json"
SEMVER = re.compile(
    r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)


def _load_toml(path: Path) -> dict:
    return tomllib.loads(path.read_text(encoding="utf-8"))


def _load_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def _path_package_version(lock: dict, name: str) -> str | None:
    matches = [
        package
        for package in lock.get("package", [])
        if package.get("name") == name and "source" not in package
    ]
    if len(matches) != 1:
        return None
    return matches[0].get("version")


def _resolved_package_versions(lock: dict, name: str) -> list[str]:
    return [
        str(package.get("version"))
        for package in lock.get("package", [])
        if package.get("name") == name
    ]


def _validate_package_graph(root: Path) -> list[str]:
    policy = _load_json(root / POLICY)
    if policy.get("schema") != "rwml.package-identities.v1":
        raise ValueError(f"{POLICY}: unsupported schema")

    cargo = policy["cargo"]
    manifests = {name: _load_toml(root / rule["manifest"]) for name, rule in cargo.items()}
    locks = {
        name: _load_toml(root / rule["lockfile"])
        for name, rule in cargo.items()
        if "lockfile" in rule
    }
    versions = {
        name: manifests[rule.get("version_from", name)]["package"].get("version")
        for name, rule in cargo.items()
    }
    errors: list[str] = []

    def same(label: str, actual: object, expected: object) -> None:
        if actual != expected:
            found = actual if actual is not None else "missing/ambiguous"
            errors.append(f"{label}: expected {expected}, found {found}")

    def valid_version(label: str, version: object) -> None:
        if not isinstance(version, str) or SEMVER.fullmatch(version) is None:
            errors.append(f"{label}: expected a package SemVer, found {version}")

    for name, rule in cargo.items():
        relative = rule["manifest"]
        package = manifests[name]["package"]
        same(f"{relative} name", package.get("name"), name)
        valid_version(f"{relative} version", package.get("version"))
        same(f"{relative} version", package.get("version"), versions[name])
        same(
            f"{relative} rust-version",
            package.get("rust-version"),
            policy["rust_floors"][rule["rust_floor"]],
        )
        if "publish" in rule:
            same(f"{relative} publish", package.get("publish"), rule["publish"])

        for section_key, field_key in (
            ("dependencies", "dependencies"),
            ("optional_dependencies", "dependencies"),
            ("dev_dependencies", "dev-dependencies"),
        ):
            for dependency_name in rule.get(section_key, []):
                dependency = manifests[name].get(field_key, {}).get(dependency_name, {})
                if not isinstance(dependency, dict):
                    dependency = {}
                target = cargo[dependency_name]["manifest"]
                expected_path = posixpath.relpath(
                    posixpath.dirname(target) or ".",
                    posixpath.dirname(relative) or ".",
                )
                same(
                    f"{relative} {field_key}.{dependency_name} path",
                    dependency.get("path"),
                    expected_path,
                )
                same(
                    f"{relative} {field_key}.{dependency_name} version",
                    dependency.get("version"),
                    versions[dependency_name],
                )

        if name in locks:
            pending = [name]
            members = set(rule.get("optional_dependencies", [])) | set(
                rule.get("dev_dependencies", [])
            )
            while pending:
                member = pending.pop()
                if member not in members:
                    members.add(member)
                    pending.extend(cargo[member].get("dependencies", []))
            lock_relative = rule["lockfile"]
            for member in sorted(members):
                same(
                    f"{lock_relative} {member}",
                    _path_package_version(locks[name], member),
                    versions[member],
                )

    for label, rule in policy.get("lockfiles", {}).items():
        manifest_relative = rule["manifest"]
        lock_relative = rule["lockfile"]
        manifest = _load_toml(root / manifest_relative)
        lock = _load_toml(root / lock_relative)
        pkg_name = manifest["package"]["name"]
        pkg_version = manifest["package"]["version"]
        same(
            f"{lock_relative} {pkg_name}",
            _path_package_version(lock, pkg_name),
            pkg_version,
        )
        for dependency_name in rule.get("packages", []):
            dependency = manifest.get("dependencies", {}).get(dependency_name, {})
            if not isinstance(dependency, dict):
                dependency = {}
            target = cargo[dependency_name]["manifest"]
            expected_path = posixpath.relpath(
                posixpath.dirname(target) or ".",
                posixpath.dirname(manifest_relative) or ".",
            )
            same(
                f"{manifest_relative} {dependency_name} path",
                dependency.get("path"),
                expected_path,
            )
            same(
                f"{lock_relative} {dependency_name}",
                _path_package_version(lock, dependency_name),
                versions[dependency_name],
            )
        if not label:
            errors.append("lockfile rule must have a non-empty key")

    for name, rule in policy["npm"].items():
        relative = rule["manifest"]
        manifest = _load_json(root / relative)
        same(f"{relative} name", manifest.get("name"), name)
        valid_version(f"{relative} version", manifest.get("version"))
        if "version_from" in rule:
            same(
                f"{relative} version",
                manifest.get("version"),
                versions[rule["version_from"]],
            )

    wb_rule = policy["wasm_bindgen"]
    wb_version = wb_rule["version"]
    valid_version("wasm_bindgen.version", wb_version)
    expected_exact = f"={wb_version}"
    for name in wb_rule["packages"]:
        relative = cargo[name]["manifest"]
        dependency = manifests[name].get("dependencies", {}).get("wasm-bindgen")
        if isinstance(dependency, dict):
            dependency = dependency.get("version")
        same(f"{relative} wasm-bindgen", dependency, expected_exact)
    for lock_relative in wb_rule["lockfiles"]:
        lock = _load_toml(root / lock_relative)
        same(
            f"{lock_relative} wasm-bindgen",
            _resolved_package_versions(lock, "wasm-bindgen"),
            [wb_version],
        )

    return errors


def _parse_stable_semver(version: str) -> tuple[int, int, int] | None:
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version)
    if match is None:
        return None
    return tuple(int(part) for part in match.groups())


def _validate_release_links(changelog: str, version: str) -> list[str]:
    errors: list[str] = []
    unreleased_link = (
        f"[Unreleased]: https://github.com/HyunjoJung/rwml/compare/v{version}...HEAD"
    )
    if unreleased_link not in changelog:
        errors.append(f"CHANGELOG Unreleased comparison: expected {unreleased_link!r}")

    version_link_re = re.compile(
        rf"^\[{re.escape(version)}\]: https://github\.com/HyunjoJung/rwml/"
        rf"(?:compare/v[^.\s]+\.[^.\s]+\.[^.\s]+\.\.\.v{re.escape(version)}|releases/tag/v{re.escape(version)})$",
        re.MULTILINE,
    )
    if version_link_re.search(changelog) is None:
        errors.append(
            f"CHANGELOG release link: expected `[{version}]: https://github.com/HyunjoJung/rwml/...v{version}`"
        )
    return errors


def _validate_changelog(changelog: str, version: str) -> list[str]:
    errors: list[str] = []
    any_version_heading_re = re.compile(
        rf"^## \[{re.escape(version)}\](.*)$", re.MULTILINE
    )
    dated_heading_re = re.compile(
        rf"^## \[{re.escape(version)}\] - (\d{{4}}-\d{{2}}-\d{{2}})$", re.MULTILINE
    )
    any_matches = any_version_heading_re.findall(changelog)
    if any_matches:
        matches = dated_heading_re.findall(changelog)
        if len(matches) != 1 or len(any_matches) != 1:
            errors.append(
                f"CHANGELOG release heading: expected one dated `## [{version}] - YYYY-MM-DD`, found {len(matches)}"
            )
        else:
            try:
                datetime.date.fromisoformat(matches[0])
            except ValueError:
                errors.append(
                    f"CHANGELOG release heading date is invalid: {matches[0]!r}"
                )
        errors.extend(_validate_release_links(changelog, version))
        return errors

    # Unreleased development version (e.g. Cargo.toml bumped to 0.3.0 before tagging):
    # require a non-empty `## [Unreleased]` section and a strictly older latest dated
    # release whose `[Unreleased]` and version links are intact.
    unreleased_match = re.search(r"^## \[Unreleased\]\s*$", changelog, re.MULTILINE)
    if unreleased_match is None:
        errors.append(
            f"CHANGELOG release heading: missing dated `## [{version}] - YYYY-MM-DD` and missing `## [Unreleased]`"
        )
        return errors

    after_unreleased = changelog[unreleased_match.end() :]
    next_heading = re.search(r"^## ", after_unreleased, re.MULTILINE)
    unreleased_body = (
        after_unreleased[: next_heading.start()] if next_heading else after_unreleased
    )
    if not any(
        line.strip() and not line.lstrip().startswith("#")
        for line in unreleased_body.splitlines()
    ):
        errors.append(
            f"CHANGELOG Unreleased section must document upcoming `{version}` changes before release"
        )

    prior_re = re.compile(
        r"^## \[([^\]]+)\] - (\d{4}-\d{2}-\d{2})$", re.MULTILINE
    )
    prior_match = prior_re.search(after_unreleased)
    if prior_match is None:
        errors.append(
            f"CHANGELOG release heading: expected a prior dated release heading before unreleased `{version}`"
        )
        return errors

    prior_version, prior_date = prior_match.group(1), prior_match.group(2)
    try:
        datetime.date.fromisoformat(prior_date)
    except ValueError:
        errors.append(f"CHANGELOG prior release heading date is invalid: {prior_date!r}")

    current_parsed = _parse_stable_semver(version.split("-")[0].split("+")[0])
    prior_parsed = _parse_stable_semver(prior_version)
    if current_parsed is None or prior_parsed is None or prior_parsed >= current_parsed:
        errors.append(
            f"CHANGELOG prior release `{prior_version}` must be older than unreleased version `{version}`"
        )

    errors.extend(_validate_release_links(changelog, prior_version))
    return errors


def _validate_msrv_alignment(root: Path, policy: dict) -> list[str]:
    errors: list[str] = []
    core_msrv = policy["rust_floors"]["core"]
    render_msrv = policy["rust_floors"]["render"]

    core_package_gate = root / "scripts" / "check_core_package.py"
    if core_package_gate.is_file():
        gate_text = core_package_gate.read_text(encoding="utf-8")
        expected_literal = f'EXPECTED_MSRV = "{core_msrv}"'
        if expected_literal not in gate_text:
            errors.append(
                f"scripts/check_core_package.py MSRV: expected {expected_literal!r}"
            )

    ci_workflow = root / ".github" / "workflows" / "ci.yml"
    if ci_workflow.is_file():
        ci_text = ci_workflow.read_text(encoding="utf-8")
        if f"{core_msrv}.0" not in ci_text:
            errors.append(f".github/workflows/ci.yml must test core MSRV {core_msrv}.0")
        if f"{render_msrv}.0" not in ci_text:
            errors.append(f".github/workflows/ci.yml must test render MSRV {render_msrv}.0")

    return errors


def validate(root: Path = ROOT) -> list[str]:
    policy = _load_json(root / POLICY)
    errors = _validate_package_graph(root)
    root_manifest = _load_toml(root / "Cargo.toml")
    wasm_manifest = _load_toml(root / "bindings" / "wasm" / "Cargo.toml")
    npm_manifest = _load_json(root / "bindings" / "wasm" / "npm" / "package.json")
    changelog = (root / "CHANGELOG.md").read_text(encoding="utf-8")
    version = root_manifest["package"]["version"]

    dependency = wasm_manifest.get("dependencies", {}).get("rwml", {})
    if dependency.get("default-features") is not False:
        errors.append("WASM rwml dependency must set default-features = false")
    features = dependency.get("features", [])
    if "external-wasm-bindings" not in features:
        errors.append("WASM rwml dependency must enable external-wasm-bindings")

    if npm_manifest.get("private") is True:
        errors.append("WASM npm package must remain publishable")
    expected_entries = {
        "main": "./node/rwml_wasm.js",
        "types": "./node/rwml_wasm.d.ts",
    }
    for field, expected in expected_entries.items():
        if npm_manifest.get(field) != expected:
            errors.append(f"WASM npm {field}: expected {expected}")
    if "module" in npm_manifest or "browser" in npm_manifest:
        errors.append("WASM npm must use conditional exports for browser selection")
    if npm_manifest.get("engines", {}).get("node") != ">=20":
        errors.append("WASM npm engines.node must be >=20")
    required_files = {
        "node",
        "web",
        "README.md",
        "LICENSE",
        "THIRD_PARTY_LICENSES.md",
        "THIRD_PARTY_NOTICES.txt",
    }
    if not required_files.issubset(set(npm_manifest.get("files", []))):
        errors.append("WASM npm files must include runtime, docs, notices, and license")

    errors.extend(_validate_changelog(changelog, version))
    errors.extend(_validate_msrv_alignment(root, policy))

    return errors


def main() -> int:
    try:
        errors = validate()
        root_manifest = _load_toml(ROOT / "Cargo.toml")
        policy = _load_json(ROOT / POLICY)
    except (OSError, KeyError, ValueError, TypeError) as error:
        print(f"release identity: {error}", file=sys.stderr)
        return 2

    if errors:
        for error in errors:
            print(f"release identity: {error}", file=sys.stderr)
        return 1

    package = root_manifest["package"]
    print(
        "release identity: "
        f"version={package['version']} "
        f"core-msrv={policy['rust_floors']['core']} "
        f"render-msrv={policy['rust_floors']['render']} "
        "manifests=ok locks=ok changelog=ok npm=ok"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
