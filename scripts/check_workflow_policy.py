#!/usr/bin/env python3
"""Enforce GitHub Actions SHA pinning, least-privilege permissions, and workflow integrity."""

from __future__ import annotations

import argparse
import fnmatch
from pathlib import Path
import re
import sys


ROOT = Path(__file__).resolve().parents[1]
WORKFLOW_DIR = ".github/workflows"
EXPECTED_WORKFLOWS = (
    "binary-candidate.yml",
    "ci.yml",
    "codeql.yml",
    "fuzz.yml",
    "node-bindings.yml",
    "node-package-release.yml",
    "python-bindings.yml",
    "python-package-release.yml",
    "release.yml",
    "render-hardening.yml",
    "render-oracle.yml",
    "viewer-pages.yml",
    "wasm-package-release.yml",
    "wasm-package.yml",
)

ACTION_RE = re.compile(
    r"^\s*(?:-\s*)?uses:\s*[\"']?(?P<spec>[^\s\"'#]+)[\"']?"
    r"(?:\s+#\s*(?P<comment>.+?))?\s*$"
)
FULL_SHA_RE = re.compile(r"[0-9a-f]{40}")
REMOTE_ACTION_RE = re.compile(r"[^/\s]+/[^@\s]+@.+")

FUZZ_NIGHTLY_VERSION = "nightly-2026-12-15"
CARGO_FUZZ_VERSION = "0.13.2"
FUZZ_TARGETS = ("parse", "author", "edit", "field", "render", "rtf")

REVIEWED_ACTION_PINS: dict[str, set[tuple[str, str]]] = {
    "actions/checkout": {
        ("3d3c42e5aac5ba805825da76410c181273ba90b1", "v7.0.1"),
    },
    "actions/setup-python": {
        ("6d4fd22b20465ccc0f7354476588e8df7c9ca0e0", "v7.1.0"),
    },
    "actions/setup-node": {
        ("8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce", "v7.2.0"),
    },
    "actions/upload-artifact": {
        ("cf430e030ddbb5b0abf93d22962f4752f3646cd9", "v7.0.2"),
    },
    "actions/download-artifact": {
        ("9000827ccba6bdab643e8b6fd33ac0654aef8333", "v8.0.2"),
    },
    "actions/configure-pages": {
        ("45bfe0192ca1faeb007ade9deae92b16b8254a0d", "v6.0.0"),
    },
    "actions/upload-pages-artifact": {
        ("184611a949513b20f61dfa428290541c8711cfdf", "v5.0.1"),
    },
    "actions/deploy-pages": {
        ("368f82528645a54fb793d4d04e342629a3f51346", "v5.0.1"),
    },
    "Swatinem/rust-cache": {
        ("d1527c8f67ef9af357290475d4af4b0fab8f12e0", "v2.9.3"),
    },
    "dtolnay/rust-toolchain": {
        ("d915a31d3cb64096b97269d1c7dd6373c82e7d31", "master (2026-12-10)"),
        ("3da603d4464771f1a8c3dd4acb41f03bc8107551", "1.92.0"),
    },
    "EmbarkStudios/cargo-deny-action": {
        ("bb119f768ea239e765aeaef5769558d4f21213aa", "v2.1.5"),
    },
    "github/codeql-action/init": {
        ("536ab0cf61cdc964bbc218ac93b5274e7c297b2c", "v4.39.7"),
    },
    "github/codeql-action/analyze": {
        ("536ab0cf61cdc964bbc218ac93b5274e7c297b2c", "v4.39.7"),
    },
    "docker/setup-buildx-action": {
        ("f87e5991a6d7451dcb8d9637bfbc97413f497069", "v4.4.1"),
    },
    "PyO3/maturin-action": {
        ("e83996d129638aa358a18fbd1dfb82f0b0fb5d3b", "v1.51.0"),
    },
    "pypa/gh-action-pypi-publish": {
        ("7245906fb61fa33a13554f9d5fb856fe61758086", "v1.14.3"),
    },
}


def _without_commented_lines(text: str) -> str:
    return "\n".join(
        "" if line.lstrip().startswith("#") else line for line in text.splitlines()
    )


def _strip_yaml_inline_comment(text: str) -> str:
    quote: str | None = None
    escaped = False
    for index, character in enumerate(text):
        if quote == '"':
            if escaped:
                escaped = False
            elif character == "\\":
                escaped = True
            elif character == quote:
                quote = None
        elif quote == "'":
            if character == quote:
                if index + 1 < len(text) and text[index + 1] == quote:
                    continue
                quote = None
        elif character in {"'", '"'}:
            quote = character
        elif character == "#" and (index == 0 or text[index - 1].isspace()):
            return text[:index].rstrip()
    return text.rstrip()


def _yaml_scalar_name(text: str) -> str | None:
    value = _strip_yaml_inline_comment(text).strip()
    if not value:
        return None
    if value.startswith("'") and value.endswith("'") and len(value) >= 2:
        return value[1:-1].replace("''", "'")
    if value.startswith('"') and value.endswith('"') and len(value) >= 2:
        inner = value[1:-1]
        if "\\" in inner:
            return None
        return inner
    if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_-]*", value):
        return value
    return None


def _yaml_top_level_parts(text: str, separator: str) -> list[str] | None:
    parts: list[str] = []
    start = 0
    stack: list[str] = []
    quote: str | None = None
    escaped = False
    pairs = {"]": "[", "}": "{"}
    for index, character in enumerate(text):
        if quote == '"':
            if escaped:
                escaped = False
            elif character == "\\":
                escaped = True
            elif character == quote:
                quote = None
            continue
        if quote == "'":
            if character == quote:
                if index + 1 < len(text) and text[index + 1] == quote:
                    continue
                quote = None
            continue
        if character in {"'", '"'}:
            quote = character
        elif character in "[{":
            stack.append(character)
        elif character in "]}":
            if not stack or stack.pop() != pairs[character]:
                return None
        elif character == separator and not stack:
            parts.append(text[start:index].strip())
            start = index + 1
    if quote is not None or stack:
        return None
    parts.append(text[start:].strip())
    return parts


def _yaml_mapping_entry(text: str) -> tuple[str, str] | None:
    parts = _yaml_top_level_parts(text, ":")
    if parts is None or len(parts) < 2:
        return None
    key = _yaml_scalar_name(parts[0])
    if key is None:
        return None
    return key, ":".join(parts[1:]).strip()


def _trigger_names_from_value(value: str) -> set[str] | None:
    value = _strip_yaml_inline_comment(value).strip()
    if value in {"", "~", "null", "Null", "NULL"}:
        return set()
    if value.startswith("[") and value.endswith("]"):
        parts = _yaml_top_level_parts(value[1:-1], ",")
        if parts is None:
            return None
        names = {_yaml_scalar_name(part) for part in parts if part}
        return None if None in names else {name for name in names if name is not None}
    if value.startswith("{") and value.endswith("}"):
        parts = _yaml_top_level_parts(value[1:-1], ",")
        if parts is None:
            return None
        names: set[str] = set()
        for part in parts:
            if not part:
                continue
            entry = _yaml_mapping_entry(part)
            if entry is None:
                return None
            names.add(entry[0])
        return names
    name = _yaml_scalar_name(value)
    return None if name is None else {name}


def _workflow_trigger_names(text: str) -> tuple[set[str], list[str]]:
    lines = text.splitlines()
    on_entries: list[tuple[int, str]] = []
    for index, line in enumerate(lines):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if len(line) != len(line.lstrip(" ")):
            continue
        entry = _yaml_mapping_entry(_strip_yaml_inline_comment(line))
        if entry is not None and entry[0] == "on":
            on_entries.append((index, entry[1]))
    if not on_entries:
        return set(), ["workflow is missing a top-level on trigger"]
    if len(on_entries) != 1:
        return set(), ["workflow must contain exactly one top-level on trigger"]

    start, value = on_entries[0]
    if value:
        names = _trigger_names_from_value(value)
        if names is None:
            return set(), ["workflow on trigger uses an unsupported YAML value"]
        return names, []

    body: list[tuple[int, str]] = []
    for line in lines[start + 1 :]:
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        indent = len(line) - len(line.lstrip(" "))
        if indent == 0:
            break
        body.append((indent, _strip_yaml_inline_comment(line.lstrip(" "))))
    if not body:
        return set(), []

    event_indent = min(indent for indent, line in body if line)
    event_lines = [line for indent, line in body if indent == event_indent and line]
    sequence = all(line.startswith("- ") for line in event_lines)
    names: set[str] = set()
    for line in event_lines:
        if sequence:
            name = _yaml_scalar_name(line[2:])
        else:
            entry = _yaml_mapping_entry(line)
            name = None if entry is None else entry[0]
        if name is None:
            return set(), [
                "workflow on trigger block is not a supported YAML collection"
            ]
        names.add(name)
    return names, []


def _top_level_block(text: str, key: str) -> tuple[str | None, list[tuple[str, str]]]:
    """Extract a top-level YAML mapping block's inline value or child key/value pairs."""

    lines = text.splitlines()
    for index, line in enumerate(lines):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if len(line) != len(line.lstrip(" ")):
            continue
        entry = _yaml_mapping_entry(_strip_yaml_inline_comment(line))
        if entry is not None and entry[0] == key:
            if entry[1]:
                return entry[1], []
            children: list[tuple[str, str]] = []
            for child in lines[index + 1 :]:
                if not child.strip() or child.lstrip().startswith("#"):
                    continue
                indent = len(child) - len(child.lstrip(" "))
                if indent == 0:
                    break
                child_entry = _yaml_mapping_entry(
                    _strip_yaml_inline_comment(child.lstrip(" "))
                )
                if child_entry is not None:
                    children.append(child_entry)
            return "", children
    return None, []


def _job_blocks(text: str) -> dict[str, str]:
    """Extract top-level job blocks under `jobs:` keyed by job ID."""

    lines = _without_commented_lines(text).splitlines()
    jobs_start: int | None = None
    for index, line in enumerate(lines):
        if not line.strip():
            continue
        if len(line) == len(line.lstrip(" ")):
            entry = _yaml_mapping_entry(_strip_yaml_inline_comment(line))
            if entry is not None and entry[0] == "jobs":
                jobs_start = index
                break
    if jobs_start is None:
        return {}

    blocks: dict[str, list[str]] = {}
    current_job: str | None = None
    for line in lines[jobs_start + 1 :]:
        if not line.strip():
            if current_job is not None:
                blocks[current_job].append(line)
            continue
        indent = len(line) - len(line.lstrip(" "))
        if indent == 0:
            break
        if indent == 2:
            entry = _yaml_mapping_entry(_strip_yaml_inline_comment(line.lstrip(" ")))
            if entry is not None:
                current_job = entry[0]
                blocks[current_job] = [line]
                continue
        if current_job is not None:
            blocks[current_job].append(line)
    return {name: "\n".join(body) for name, body in blocks.items()}


def _job_mapping_block(
    job_text: str, key: str
) -> tuple[str | None, list[tuple[str, str]]]:
    """Extract a 4-space job property's inline scalar or 6-space child pairs."""

    lines = job_text.splitlines()
    for index, line in enumerate(lines):
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip(" "))
        if indent != 4:
            continue
        entry = _yaml_mapping_entry(_strip_yaml_inline_comment(line.lstrip(" ")))
        if entry is not None and entry[0] == key:
            if entry[1]:
                return entry[1], []
            children: list[tuple[str, str]] = []
            for child in lines[index + 1 :]:
                if not child.strip():
                    continue
                child_indent = len(child) - len(child.lstrip(" "))
                if child_indent <= 4:
                    break
                if child_indent == 6:
                    child_entry = _yaml_mapping_entry(
                        _strip_yaml_inline_comment(child.lstrip(" "))
                    )
                    if child_entry is not None:
                        children.append(child_entry)
            return "", children
    return None, []


def _parse_permissions_map(
    inline_value: str | None, children: list[tuple[str, str]]
) -> dict[str, str] | None:
    """Normalize a YAML permissions block or inline flow mapping to a dict."""

    if inline_value is None:
        return None
    if inline_value:
        stripped = inline_value.strip()
        if stripped == "{}":
            return {}
        if stripped.startswith("{") and stripped.endswith("}"):
            parts = _yaml_top_level_parts(stripped[1:-1], ",")
            if parts is None:
                return None
            result: dict[str, str] = {}
            for part in parts:
                if not part:
                    continue
                entry = _yaml_mapping_entry(part)
                if entry is None:
                    return None
                value = _yaml_scalar_name(entry[1])
                if value is None:
                    return None
                result[entry[0]] = value
            return result
        return None
    result = {}
    for scope, access in children:
        value = _yaml_scalar_name(access)
        if value is None:
            return None
        result[scope] = value
    return result


def audit_action_pins(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    seen_codeql: dict[str, tuple[str, str]] = {}
    for line_no, line in enumerate(text.splitlines(), start=1):
        if line.lstrip().startswith("#"):
            continue
        match = ACTION_RE.match(line)
        if match is None:
            continue
        spec = match.group("spec")
        comment = (match.group("comment") or "").strip()
        if spec.startswith("./"):
            continue
        if REMOTE_ACTION_RE.fullmatch(spec) is None:
            errors.append(f"{path}:{line_no}: unsupported action reference {spec!r}")
            continue
        action, ref = spec.rsplit("@", 1)
        if FULL_SHA_RE.fullmatch(ref) is None:
            errors.append(
                f"{path}:{line_no}: {spec} must be pinned to a full immutable commit SHA"
            )
            continue
        if not comment:
            errors.append(f"{path}:{line_no}: {spec} needs a version comment")
            continue
        allowed = REVIEWED_ACTION_PINS.get(action)
        if allowed is not None and (ref, comment) not in allowed:
            errors.append(
                f"{path}:{line_no}: {action}@{ref} # {comment} does not match reviewed pins"
            )
        if action in {"github/codeql-action/init", "github/codeql-action/analyze"}:
            seen_codeql[action] = (ref, comment)

    if len(seen_codeql) == 2 and len(set(seen_codeql.values())) != 1:
        errors.append(
            f"{path}: github/codeql-action/init and analyze must share the exact same pinned SHA and version"
        )
    return errors


def audit_permissions(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    inline_value, children = _top_level_block(text, "permissions")
    if inline_value is None:
        errors.append(f"{path}: missing top-level least-privilege permissions block")
        return errors

    if inline_value:
        normalized = inline_value.strip()
        if normalized not in {"{}", "read-all"}:
            errors.append(
                f"{path}: top-level permissions must be explicit least-privilege (got {normalized!r})"
            )
        elif normalized == "read-all":
            errors.append(
                f"{path}: top-level permissions must explicitly scope contents: read instead of read-all"
            )
        return errors

    if not children:
        errors.append(f"{path}: top-level permissions block is empty")
        return errors

    for scope, access in children:
        if access != "read" or scope != "contents":
            errors.append(
                f"{path}: top-level permissions may only grant contents: read (found {scope}: {access})"
            )

    active = _without_commented_lines(text)
    if re.search(r"^\s*permissions:\s*write-all\b", active, re.MULTILINE):
        errors.append(f"{path}: permissions: write-all is forbidden")
    if path.name not in {
        "wasm-package-release.yml",
        "python-package-release.yml",
        "node-package-release.yml",
        "viewer-pages.yml",
    } and re.search(
        r"\bid-token:\s*write\b", active
    ):
        errors.append(
            f"{path}: id-token: write is restricted to OIDC release and GitHub Pages workflows"
        )
    return errors


def audit_triggers(path: Path, text: str) -> list[str]:
    triggers, errors = _workflow_trigger_names(text)
    if errors:
        return [f"{path}: {error}" for error in errors]
    if "pull_request_target" in triggers:
        return [f"{path}: pull_request_target is forbidden"]
    return []


def audit_ci_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("push", "pull_request"):
        if required not in triggers:
            errors.append(f"{path}: CI workflow must trigger on {required}")

    active = _without_commented_lines(text)
    required_snippets = {
        "python3 scripts/check_workflow_policy.py": "workflow policy linter step",
        "python3 scripts/check_release_identity.py": "release identity gate step",
        "python3 scripts/public_hygiene_audit.py": "public hygiene audit step",
        "python3 scripts/public_hygiene_audit.py --archive": "packaged crate hygiene archive scan",
        "python3 scripts/generate-sbom.py": "deterministic SBOM generation step",
        "python3 scripts/check_core_package.py": "core package gate step",
        "cargo check --manifest-path fuzz/Cargo.toml --all-targets --locked": "fuzz target compilation check",
        "EmbarkStudios/cargo-deny-action@": "cargo-deny security/license gate",
        "cargo audit": "RustSec cargo-audit check",
        "python3 scripts/semver_check.py": "semver compatibility check",
        "python3 scripts/check_public_api.py": "frozen public API and rustdoc contract gate",
        "public-parity:": "external pinned public corpus baseline job",
        "python3 scripts/fetch-public-corpus.py": "pinned external public corpus fetch step",
        "python3 scripts/verify_public_baseline.py": "public corpus baseline and doc marker gate",
        "installed-product:": "3-OS installed-product smoke job",
        "ubuntu-latest": "Linux installed-product runner",
        "macos-latest": "macOS installed-product runner",
        "windows-latest": "Windows installed-product runner",
        "cargo test --test cli --locked": "CLI integration test in installed-product",
        "cargo package --locked": "packaged crate verification in installed-product",
        "cargo install --path": "packaged crate CLI installation smoke",
    }
    for snippet, label in required_snippets.items():
        if snippet not in active:
            errors.append(f"{path}: missing required {label} ({snippet!r})")
    return errors


def audit_codeql_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("push", "pull_request", "schedule", "workflow_dispatch"):
        if required not in triggers:
            errors.append(f"{path}: CodeQL workflow must trigger on {required}")

    active = _without_commented_lines(text)
    for snippet, label in (
        ("security-events: write", "job security-events: write permission"),
        (
            "cargo build --all-targets --all-features --locked",
            "locked all-targets all-features CodeQL build",
        ),
        ("github/codeql-action/init@", "CodeQL init step"),
        ("github/codeql-action/analyze@", "CodeQL analyze step"),
    ):
        if snippet not in active:
            errors.append(f"{path}: missing {label}")
    return errors


def audit_fuzz_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("pull_request", "schedule", "workflow_dispatch"):
        if required not in triggers:
            errors.append(f"{path}: fuzz workflow must trigger on {required}")

    active = _without_commented_lines(text)
    required_snippets = [
        (f'FUZZ_NIGHTLY_VERSION: "{FUZZ_NIGHTLY_VERSION}"', "pinned FUZZ_NIGHTLY_VERSION"),
        (f'CARGO_FUZZ_VERSION: "{CARGO_FUZZ_VERSION}"', "pinned CARGO_FUZZ_VERSION"),
        (
            'cargo install cargo-fuzz --version "$CARGO_FUZZ_VERSION" --locked',
            "pinned locked cargo-fuzz install",
        ),
        ("python3 scripts/check_workflow_policy.py", "workflow policy check"),
        ("python3 scripts/fuzz_seeds.py materialize", "seed materialization step"),
        ("python3 scripts/fuzz_seeds.py replay", "seed replay step"),
        ("actions/upload-artifact@", "fuzz crash/log artifact upload"),
        ("fuzz/artifacts/**", "fuzz crash artifact upload path"),
        ("if: always()", "always-run artifact upload condition"),
    ]
    for snippet, label in required_snippets:
        if snippet not in active:
            errors.append(f"{path}: missing {label}")

    if "cargo install cargo-fuzz --locked" in active:
        errors.append(f"{path}: cargo-fuzz install must pin --version")

    for target in FUZZ_TARGETS:
        expected = f'cargo +"$FUZZ_NIGHTLY_VERSION" fuzz run {target} target/fuzz-seeds/{target} -- '
        if expected not in active:
            errors.append(f"{path}: missing pinned fuzz smoke invocation for target {target!r}")
    return errors


def audit_release_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    if triggers != {"push", "workflow_dispatch"}:
        errors.append(
            f"{path}: release workflow must trigger only on push tags and workflow_dispatch (got {sorted(triggers)})"
        )

    active = _without_commented_lines(text)
    if "--token" in active:
        errors.append(f"{path}: release workflow must not pass tokens via --token CLI flags")
    if "cargo info" in active:
        errors.append(
            f"{path}: release workflow must verify live crates.io visibility via publish_crate.py --wait-visible instead of local cargo info"
        )
    for snippet, label in (
        ("python3 scripts/check_workflow_policy.py", "workflow policy gate"),
        ("python3 scripts/check_release_identity.py", "release identity gate"),
        ("python3 scripts/generate-sbom.py", "deterministic SBOM generation"),
        ("python3 scripts/compare_release_bundles.py", "two-candidate reproducibility comparison"),
        ("python3 scripts/smoke_crate_distribution.py", "crate distribution smoke"),
        ("--wait-visible", "live crates.io registry visibility wait"),
        ("public_hygiene_audit.py", "public hygiene audit"),
        ("--archive", "packaged archive hygiene audit"),
    ):
        if snippet not in active:
            errors.append(f"{path}: missing {label}")

    jobs = _job_blocks(text)
    publish_job = jobs.get("publish")
    if publish_job is None:
        errors.append(f"{path}: release workflow is missing publish job")
    else:
        env_value, _ = _job_mapping_block(publish_job, "environment")
        if _yaml_scalar_name(env_value or "") != "crates-io":
            errors.append(
                f"{path}: publish job must target protected environment: crates-io"
            )
    for job_name, job_body in jobs.items():
        if job_name == "publish":
            continue
        env_value, _ = _job_mapping_block(job_body, "environment")
        if _yaml_scalar_name(env_value or "") == "crates-io":
            errors.append(
                f"{path}: non-publish job {job_name!r} must not bind environment: crates-io"
            )
    return errors


def audit_wasm_package_release_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    if triggers != {"push", "workflow_dispatch"}:
        errors.append(
            f"{path}: WASM release workflow must trigger only on push tags and workflow_dispatch (got {sorted(triggers)})"
        )

    active = _without_commented_lines(text)
    for tag_pattern in ("v*", "wasm-v*"):
        if f'"{tag_pattern}"' not in active and f"'{tag_pattern}'" not in active:
            errors.append(
                f"{path}: WASM release workflow must trigger on tag pattern {tag_pattern!r}"
            )
    if "rehearse_publication:" not in active:
        errors.append(
            f"{path}: WASM release workflow must support workflow_dispatch rehearse_publication"
        )
    for forbidden in ("NPM_TOKEN", "NODE_AUTH_TOKEN", "secrets."):
        if forbidden in active:
            errors.append(
                f"{path}: OIDC npm release workflow must not reference long-lived secret/token {forbidden!r}"
            )

    jobs = _job_blocks(text)
    for required_job in ("verify", "publish"):
        if required_job not in jobs:
            errors.append(
                f"{path}: WASM release workflow is missing required job {required_job!r}"
            )

    for job_name, job_body in jobs.items():
        perm_inline, perm_children = _job_mapping_block(job_body, "permissions")
        perm_map = _parse_permissions_map(perm_inline, perm_children)
        env_value, _ = _job_mapping_block(job_body, "environment")
        env_name = _yaml_scalar_name(env_value or "")
        if job_name == "publish":
            if env_name != "npm-rwml-wasm":
                errors.append(
                    f"{path}: publish job must target protected environment: npm-rwml-wasm"
                )
            if perm_map != {"contents": "read", "id-token": "write"}:
                errors.append(
                    f"{path}: publish job permissions must be exactly contents: read and id-token: write"
                )
            needs_value, _ = _job_mapping_block(job_body, "needs")
            if _yaml_scalar_name(needs_value or "") != "verify":
                errors.append(f"{path}: publish job must depend on verify job")
            if_value, _ = _job_mapping_block(job_body, "if")
            if (
                not if_value
                or "github.event_name == 'push'" not in if_value
                or "startsWith(github.ref, 'refs/tags/')" not in if_value
            ):
                errors.append(
                    f"{path}: publish job must be gated to push refs/tags/ events"
                )
        else:
            if re.search(r"\bid-token:\s*write\b", job_body):
                errors.append(
                    f"{path}: non-publish job {job_name!r} must not grant id-token: write"
                )
            if env_name == "npm-rwml-wasm":
                errors.append(
                    f"{path}: non-publish job {job_name!r} must not bind environment: npm-rwml-wasm"
                )
            if perm_map is not None:
                for scope, access in perm_map.items():
                    if access != "read" or scope not in {"contents", "actions"}:
                        errors.append(
                            f"{path}: non-publish job {job_name!r} may only grant read permissions (found {scope}: {access})"
                        )

    verify_job = jobs.get("verify", "")
    for snippet, label in (
        ("python3 scripts/check_workflow_policy.py", "workflow policy gate"),
        ("python3 scripts/check_release_identity.py", "release identity gate"),
        ("python3 scripts/generate_wasm_notices.py --check", "WASM third-party notices check"),
        ("node scripts/build_wasm_package.mjs", "WASM package build"),
        ("node tests/wasm_package_node.mjs", "Node WASM consumer test"),
        ("node tests/wasm_package_consumer.mjs", "Node/TypeScript consumer contract test"),
        ("node tests/wasm_package_browser.mjs", "Chromium WASM browser test"),
        ("python3 scripts/check_wasm_package.py", "WASM bundle size and CSP gate"),
        ("python3 scripts/public_hygiene_audit.py --archive", "WASM archive hygiene scan"),
        ("python3 scripts/generate-sbom.py", "CycloneDX SBOM generation"),
        ("actions/upload-artifact@", "verified tarball artifact upload"),
    ):
        if snippet not in verify_job:
            errors.append(f"{path}: verify job missing {label} ({snippet!r})")

    publish_job = jobs.get("publish", "")
    for snippet, label in (
        ('registry-url: "https://registry.npmjs.org"', "explicit public npm registry URL"),
        ("package-manager-cache: false", "disabled mutable package-manager cache"),
        ("actions/download-artifact@", "verified tarball artifact download"),
        ("digest-mismatch: error", "strict artifact digest verification"),
        ("npm --version", "npm version check for OIDC Trusted Publishing"),
        ("sha256sum --check", "tarball SHA-256 verification"),
        ("npm publish", "npm publish invocation"),
        ("--provenance", "npm provenance flag"),
        ("--access public", "public npm access flag"),
        ("npm audit signatures --json --include-attestations", "npm registry signature audit"),
        ("scripts/check_npm_registry_evidence.py", "npm registry provenance verification"),
        ("--workflow .github/workflows/wasm-package-release.yml", "provenance workflow binding"),
    ):
        if snippet not in publish_job:
            errors.append(f"{path}: publish job missing {label} ({snippet!r})")

    return errors


def audit_wasm_package_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    active = _without_commented_lines(text)
    for snippet, label in (
        ("python3 scripts/check_wasm_package.py", "WASM bundle budget and metadata gate"),
        ("python3 scripts/public_hygiene_audit.py --archive", "WASM tarball archive hygiene scan"),
    ):
        if snippet not in active:
            errors.append(f"{path}: missing {label}")
    return errors


def audit_binary_candidate_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("push", "pull_request", "workflow_dispatch"):
        if required not in triggers:
            errors.append(f"{path}: binary candidate workflow must trigger on {required}")
    active = _without_commented_lines(text)
    for snippet, label in (
        ("windows-x64", "Windows x64 candidate matrix target"),
        ("linux-x64", "Linux x64 candidate matrix target"),
        ("macos-arm64", "macOS arm64 candidate matrix target"),
        ("scripts/binary_candidate.py build", "native binary candidate build and verification"),
        ("scripts/check_workflow_policy.py", "workflow policy gate"),
    ):
        if snippet not in active:
            errors.append(f"{path}: missing {label}")
    return errors


def audit_render_hardening_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("push", "pull_request", "schedule", "workflow_dispatch"):
        if required not in triggers:
            errors.append(f"{path}: render hardening workflow must trigger on {required}")
    active = _without_commented_lines(text)
    for snippet, label in (
        ("poppler-utils", "Poppler PDF inspection tools"),
        ("scripts/render_hardening_smoke.py", "Poppler PDF reopen and text extraction smoke"),
        ("scripts/measure-performance.py", "Peak RSS and wall-time regression gate"),
        ("--max-rss-mib", "Peak RSS ceiling"),
        ("scripts/check_workflow_policy.py", "workflow policy gate"),
    ):
        if snippet not in active:
            errors.append(f"{path}: missing {label}")
    return errors


def audit_viewer_pages_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("push", "pull_request", "workflow_dispatch"):
        if required not in triggers:
            errors.append(f"{path}: viewer pages workflow must trigger on {required}")

    jobs = _job_blocks(text)
    for required_job in ("build", "deploy"):
        if required_job not in jobs:
            errors.append(
                f"{path}: viewer pages workflow is missing required job {required_job!r}"
            )

    for job_name, job_body in jobs.items():
        perm_inline, perm_children = _job_mapping_block(job_body, "permissions")
        perm_map = _parse_permissions_map(perm_inline, perm_children)
        env_inline, env_children = _job_mapping_block(job_body, "environment")
        env_name = _yaml_scalar_name(env_inline or "")
        if not env_name:
            for key, value in env_children:
                if key == "name":
                    env_name = _yaml_scalar_name(value)
                    break

        if job_name == "deploy":
            if env_name != "github-pages":
                errors.append(
                    f"{path}: deploy job must target environment: github-pages"
                )
            if perm_map != {"pages": "write", "id-token": "write"}:
                errors.append(
                    f"{path}: deploy job permissions must be exactly pages: write and id-token: write"
                )
            needs_value, _ = _job_mapping_block(job_body, "needs")
            if _yaml_scalar_name(needs_value or "") != "build":
                errors.append(f"{path}: deploy job must depend on build job")
            if_value, _ = _job_mapping_block(job_body, "if")
            if not if_value or "needs.build.outputs.deploy_pages == 'true'" not in if_value:
                errors.append(
                    f"{path}: deploy job must be gated on needs.build.outputs.deploy_pages == 'true'"
                )
        else:
            if re.search(r"\b(?:id-token|pages):\s*write\b", job_body):
                errors.append(
                    f"{path}: non-deploy job {job_name!r} must not grant pages/id-token write permissions"
                )
            if env_name == "github-pages":
                errors.append(
                    f"{path}: non-deploy job {job_name!r} must not bind environment: github-pages"
                )
            if perm_map is not None:
                for scope, access in perm_map.items():
                    if access != "read" or scope != "contents":
                        errors.append(
                            f"{path}: non-deploy job {job_name!r} may only grant contents: read (found {scope}: {access})"
                        )

    build_job = jobs.get("build", "")
    for snippet, label in (
        ("python3 scripts/check_workflow_policy.py", "workflow policy gate"),
        ("node scripts/build_wasm_package.mjs", "WASM package build"),
        ("npm --prefix viewer test", "viewer unit test step"),
        ("npm --prefix viewer run build", "viewer static build step"),
        ("python3 scripts/check_wasm_package.py", "WASM CSP and bundle check"),
        ("npm --prefix viewer run test:browser", "Playwright browser E2E smoke step"),
        ("actions/configure-pages@", "GitHub Pages configuration step"),
        ("actions/upload-pages-artifact@", "GitHub Pages artifact upload step"),
        ("if: always()", "always-run transient cache cleanup condition"),
        ("target/wasm-package", "transient WASM output cleanup before rust-cache save"),
    ):
        if snippet not in build_job:
            errors.append(f"{path}: build job missing {label} ({snippet!r})")

    deploy_job = jobs.get("deploy", "")
    if "actions/deploy-pages@" not in deploy_job:
        errors.append(f"{path}: deploy job missing actions/deploy-pages step")

    return errors


def audit_python_bindings_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("push", "pull_request"):
        if required not in triggers:
            errors.append(f"{path}: Python bindings workflow must trigger on {required}")
    active = _without_commented_lines(text)
    for snippet, label in (
        ("python3 scripts/check_workflow_policy.py", "workflow policy gate"),
        ("scripts/generate_python_notices.py --check", "Python third-party notices check"),
        ("scripts/check_python_package.py", "Python wheel and typing stub gate"),
        ("extension-module,render,bundled-fonts", "render+bundled-fonts wheel verification"),
        ("maturin sdist", "isolated sdist build verification"),
        ("ubuntu-24.04", "Linux wheel verification runner"),
        ("macos-latest", "macOS wheel verification runner"),
        ("windows-latest", "Windows wheel verification runner"),
    ):
        if snippet not in active:
            errors.append(f"{path}: missing {label} ({snippet!r})")
    return errors


def audit_python_package_release_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    if triggers != {"push", "workflow_dispatch"}:
        errors.append(
            f"{path}: Python release workflow must trigger only on push tags and workflow_dispatch (got {sorted(triggers)})"
        )
    active = _without_commented_lines(text)
    if '"python-v*"' not in active and "'python-v*'" not in active:
        errors.append(f"{path}: Python release workflow must trigger on python-v* tags")
    if "rehearse_publication:" not in active:
        errors.append(
            f"{path}: Python release workflow must support workflow_dispatch rehearse_publication"
        )
    for forbidden in ("TWINE_PASSWORD", "PYPI_API_TOKEN", "secrets.", "dist/SHA256SUMS", "> SHA256SUMS"):
        if forbidden in active:
            errors.append(
                f"{path}: OIDC PyPI release workflow must not contain {forbidden!r}"
            )

    jobs = _job_blocks(text)
    for required_job in ("verify", "build-wheels", "build-sdist", "rehearse", "publish"):
        if required_job not in jobs:
            errors.append(
                f"{path}: Python release workflow is missing required job {required_job!r}"
            )

    for job_name, job_body in jobs.items():
        perm_inline, perm_children = _job_mapping_block(job_body, "permissions")
        perm_map = _parse_permissions_map(perm_inline, perm_children)
        env_value, _ = _job_mapping_block(job_body, "environment")
        env_name = _yaml_scalar_name(env_value or "")
        if job_name == "publish":
            if env_name != "pypi-rwml-py":
                errors.append(
                    f"{path}: publish job must target protected environment: pypi-rwml-py"
                )
            if perm_map != {"contents": "read", "id-token": "write"}:
                errors.append(
                    f"{path}: publish job permissions must be exactly contents: read and id-token: write"
                )
            if_value, _ = _job_mapping_block(job_body, "if")
            if (
                not if_value
                or "github.event_name == 'push'" not in if_value
                or "startsWith(github.ref, 'refs/tags/python-v')" not in if_value
            ):
                errors.append(
                    f"{path}: publish job must be gated to push refs/tags/python-v events"
                )
        else:
            if re.search(r"\bid-token:\s*write\b", job_body):
                errors.append(
                    f"{path}: non-publish job {job_name!r} must not grant id-token: write"
                )
            if env_name == "pypi-rwml-py":
                errors.append(
                    f"{path}: non-publish job {job_name!r} must not bind environment: pypi-rwml-py"
                )
            if job_name == "verify" and perm_map != {"actions": "read", "contents": "read"}:
                errors.append(
                    f"{path}: verify job permissions must be actions: read and contents: read"
                )

    verify_job = jobs.get("verify", "")
    for snippet, label in (
        ("require_successful_push ci.yml", "exact-SHA CI verification"),
        ("require_successful_push codeql.yml", "exact-SHA CodeQL verification"),
        ("require_successful_push python-bindings.yml", "exact-SHA Python bindings verification"),
        ('git rev-list -n 1 "$GITHUB_REF_NAME"', "tag-to-commit binding verification"),
    ):
        if snippet not in verify_job:
            errors.append(f"{path}: verify job missing {label} ({snippet!r})")

    build_wheels_job = jobs.get("build-wheels", "")
    if "name: rwml-py-dist-wheel-" not in build_wheels_job:
        errors.append(
            f"{path}: build-wheels job must upload artifacts prefixed with rwml-py-dist-wheel-"
        )
    if "mkdir -p target/release-wheels" not in build_wheels_job:
        errors.append(
            f"{path}: build-wheels job must pre-create runner-owned target/release-wheels before maturin-action"
        )
    elif (
        "PyO3/maturin-action@" in build_wheels_job
        and build_wheels_job.index("mkdir -p target/release-wheels")
        > build_wheels_job.index("PyO3/maturin-action@")
    ):
        errors.append(
            f"{path}: build-wheels job must run mkdir -p target/release-wheels before PyO3/maturin-action"
        )
    if "python -m venv target/" in build_wheels_job:
        errors.append(
            f"{path}: build-wheels job must create smoke-venv under $RUNNER_TEMP instead of target/"
        )
    for snippet, label in (
        ("ubuntu-24.04-arm", "native ARM64 Linux wheel runner"),
        ("dnf install -y fontconfig-devel", "dnf fontconfig-devel branch"),
        ("yum install -y fontconfig-devel", "yum fontconfig-devel branch"),
        ("apt-get install -y libfontconfig1-dev", "apt-get libfontconfig1-dev branch"),
        ("smoke-venv", "isolated smoke-test virtualenv"),
        ("$RUNNER_TEMP", "runner temp directory for smoke-test virtualenv"),
    ):
        if snippet not in build_wheels_job:
            errors.append(f"{path}: build-wheels job missing {label} ({snippet!r})")
    build_sdist_job = jobs.get("build-sdist", "")
    if "name: rwml-py-dist-sdist-" not in build_sdist_job:
        errors.append(
            f"{path}: build-sdist job must upload artifacts prefixed with rwml-py-dist-sdist-"
        )

    for consumer_job_name in ("rehearse", "publish"):
        consumer_body = jobs.get(consumer_job_name, "")
        patterns = re.findall(r"^\s*pattern:\s*(.+?)\s*$", consumer_body, re.MULTILINE)
        if not patterns:
            errors.append(
                f"{path}: {consumer_job_name} job is missing download-artifact pattern"
            )
            continue
        for raw_pattern in patterns:
            cleaned = _strip_yaml_inline_comment(raw_pattern).strip().strip("\"'")
            glob_pattern = re.sub(r"\$\{\{[^}]+\}\}", "1", cleaned)
            if fnmatch.fnmatchcase(
                "rwml-py-sbom-0000000000000000000000000000000000000000-1", glob_pattern
            ):
                errors.append(
                    f"{path}: {consumer_job_name} download-artifact pattern {cleaned!r} must not match rwml-py-sbom-* artifacts"
                )
            if not fnmatch.fnmatchcase(
                "rwml-py-dist-wheel-linux-x86_64-1", glob_pattern
            ) or not fnmatch.fnmatchcase("rwml-py-dist-sdist-1", glob_pattern):
                errors.append(
                    f"{path}: {consumer_job_name} download-artifact pattern {cleaned!r} must match rwml-py-dist-wheel-* and rwml-py-dist-sdist-* artifacts"
                )

    publish_job = jobs.get("publish", "")
    for snippet, label in (
        ("actions/download-artifact@", "verified distribution download"),
        ("digest-mismatch: error", "strict artifact digest verification"),
        ("sha256sum --check --strict", "strict per-artifact SHA-256 verification"),
        ("FETCH_HEAD^{commit}", "hosted tag commit re-verification"),
        ("../target/release-checksums/SHA256SUMS", "checksum file written outside dist/"),
        ("pypa/gh-action-pypi-publish@", "OIDC PyPI Trusted Publishing action"),
    ):
        if snippet not in publish_job:
            errors.append(f"{path}: publish job missing {label} ({snippet!r})")
    return errors


def audit_node_bindings_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    for required in ("push", "pull_request"):
        if required not in triggers:
            errors.append(f"{path}: Node bindings workflow must trigger on {required}")
    active = _without_commented_lines(text)
    for snippet, label in (
        ("python3 scripts/check_workflow_policy.py", "workflow policy gate"),
        ("scripts/generate_node_notices.py --check", "Node third-party notices check"),
        ("scripts/check_node_package.py", "Node package and declaration gate"),
        ("render,bundled-fonts", "render+bundled-fonts clippy verification"),
        ("test_clean_consumer.mjs", "clean CJS/ESM/TS consumer smoke"),
        ("test_rust_parity.mjs", "native Rust parity verification"),
        ("ubuntu-24.04", "Linux addon verification runner"),
        ("macos-latest", "macOS addon verification runner"),
        ("windows-latest", "Windows addon verification runner"),
    ):
        if snippet not in active:
            errors.append(f"{path}: missing {label} ({snippet!r})")
    return errors


def audit_node_package_release_workflow(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    triggers, trigger_errors = _workflow_trigger_names(text)
    errors.extend(f"{path}: {err}" for err in trigger_errors)
    if triggers != {"push", "workflow_dispatch"}:
        errors.append(
            f"{path}: Node release workflow must trigger only on push tags and workflow_dispatch (got {sorted(triggers)})"
        )
    active = _without_commented_lines(text)
    if '"node-v*"' not in active and "'node-v*'" not in active:
        errors.append(f"{path}: Node release workflow must trigger on node-v* tags")
    if '"v*"' in active or "'v*'" in active:
        errors.append(f"{path}: Node release workflow must not trigger on core v* tags")
    if "rehearse_publication:" not in active:
        errors.append(
            f"{path}: Node release workflow must support workflow_dispatch rehearse_publication"
        )
    for forbidden in (
        "NPM_TOKEN",
        "NODE_AUTH_TOKEN",
        "secrets.",
        "dist/SHA256SUMS",
        "> SHA256SUMS",
    ):
        if forbidden in active:
            errors.append(
                f"{path}: OIDC npm release workflow must not contain {forbidden!r}"
            )

    jobs = _job_blocks(text)
    for required_job in ("verify", "build-main", "build-platforms", "rehearse", "publish"):
        if required_job not in jobs:
            errors.append(
                f"{path}: Node release workflow is missing required job {required_job!r}"
            )

    for job_name, job_body in jobs.items():
        perm_inline, perm_children = _job_mapping_block(job_body, "permissions")
        perm_map = _parse_permissions_map(perm_inline, perm_children)
        env_value, _ = _job_mapping_block(job_body, "environment")
        env_name = _yaml_scalar_name(env_value or "")
        if job_name == "publish":
            if env_name != "npm-rwml-native":
                errors.append(
                    f"{path}: publish job must target protected environment: npm-rwml-native"
                )
            if perm_map != {"contents": "read", "id-token": "write"}:
                errors.append(
                    f"{path}: publish job permissions must be exactly contents: read and id-token: write"
                )
            if_value, _ = _job_mapping_block(job_body, "if")
            if (
                not if_value
                or "github.event_name == 'push'" not in if_value
                or "startsWith(github.ref, 'refs/tags/node-v')" not in if_value
            ):
                errors.append(
                    f"{path}: publish job must be gated to push refs/tags/node-v events"
                )
        else:
            if re.search(r"\bid-token:\s*write\b", job_body):
                errors.append(
                    f"{path}: non-publish job {job_name!r} must not grant id-token: write"
                )
            if env_name == "npm-rwml-native":
                errors.append(
                    f"{path}: non-publish job {job_name!r} must not bind environment: npm-rwml-native"
                )
            if job_name == "verify" and perm_map != {
                "actions": "read",
                "contents": "read",
            }:
                errors.append(
                    f"{path}: verify job permissions must be actions: read and contents: read"
                )

    verify_job = jobs.get("verify", "")
    for snippet, label in (
        ("require_successful_push ci.yml", "exact-SHA CI verification"),
        ("require_successful_push codeql.yml", "exact-SHA CodeQL verification"),
        ("require_successful_push node-bindings.yml", "exact-SHA Node bindings verification"),
        ('git rev-list -n 1 "$GITHUB_REF_NAME"', "tag-to-commit binding verification"),
        ("name: rwml-native-sbom-", "SBOM artifact upload prefix"),
    ):
        if snippet not in verify_job:
            errors.append(f"{path}: verify job missing {label} ({snippet!r})")

    build_main_job = jobs.get("build-main", "")
    if "name: rwml-native-dist-main-" not in build_main_job:
        errors.append(
            f"{path}: build-main job must upload artifacts prefixed with rwml-native-dist-main-"
        )
    build_platforms_job = jobs.get("build-platforms", "")
    if "name: rwml-native-dist-platform-" not in build_platforms_job:
        errors.append(
            f"{path}: build-platforms job must upload artifacts prefixed with rwml-native-dist-platform-"
        )

    for consumer_job_name in ("rehearse", "publish"):
        consumer_body = jobs.get(consumer_job_name, "")
        patterns = re.findall(r"^\s*pattern:\s*(.+?)\s*$", consumer_body, re.MULTILINE)
        if not patterns:
            errors.append(
                f"{path}: {consumer_job_name} job is missing download-artifact pattern"
            )
            continue
        for raw_pattern in patterns:
            cleaned = _strip_yaml_inline_comment(raw_pattern).strip().strip("\"'")
            glob_pattern = re.sub(r"\$\{\{[^}]+\}\}", "1", cleaned)
            if fnmatch.fnmatchcase(
                "rwml-native-sbom-0000000000000000000000000000000000000000-1",
                glob_pattern,
            ):
                errors.append(
                    f"{path}: {consumer_job_name} download-artifact pattern {cleaned!r} must not match rwml-native-sbom-* artifacts"
                )
            if not fnmatch.fnmatchcase(
                "rwml-native-dist-platform-linux-x64-gnu-1", glob_pattern
            ) or not fnmatch.fnmatchcase("rwml-native-dist-main-1", glob_pattern):
                errors.append(
                    f"{path}: {consumer_job_name} download-artifact pattern {cleaned!r} must match rwml-native-dist-platform-* and rwml-native-dist-main-* artifacts"
                )

        # Ensure every `npm publish` invocation passes an explicit `./`-prefixed
        # tarball path (never a bare `dist/...` 2-segment path, which npm parses
        # as a GitHub repository shorthand).
        joined_body = re.sub(r"\\\n\s*", " ", consumer_body)
        publish_lines = [
            line.strip()
            for line in joined_body.splitlines()
            if re.search(r"\bnpm\s+publish\b", line)
        ]
        if not publish_lines:
            errors.append(
                f"{path}: {consumer_job_name} job is missing npm publish command"
            )
        for cmd_line in publish_lines:
            if re.search(r'(?:^|\s)["\']?dist/', cmd_line):
                errors.append(
                    f"{path}: {consumer_job_name} npm publish must not pass bare dist/ path ({cmd_line!r})"
                )
            if not re.search(r'(?:^|\s)["\']?\./[^\s"\']+["\']?(?:\s|$)', cmd_line):
                errors.append(
                    f"{path}: {consumer_job_name} npm publish must pass an explicit ./-prefixed tarball path ({cmd_line!r})"
                )

    publish_job = jobs.get("publish", "")
    for snippet, label in (
        ('registry-url: "https://registry.npmjs.org"', "explicit public npm registry URL"),
        ("package-manager-cache: false", "disabled mutable package-manager cache"),
        ("actions/download-artifact@", "verified distribution download"),
        ("digest-mismatch: error", "strict artifact digest verification"),
        ("sha256sum --check --strict", "strict per-artifact SHA-256 verification"),
        ("FETCH_HEAD^{commit}", "hosted tag commit re-verification"),
        ("../target/release-checksums/SHA256SUMS", "checksum file written outside dist/"),
        ("npm view", "idempotent preflight and post-publish registry lookup"),
        ("E404", "strict E404 check before publishing"),
        ("dist.shasum", "registry tarball shasum verification"),
        ("dist.integrity", "registry tarball integrity verification"),
        ("dist.attestations", "registry attestations verification"),
        ("https://slsa.dev/provenance/v1", "SLSA provenance v1 predicate verification"),
        ("for attempt in {1..24}; do", "post-publish registry propagation polling"),
        ("npm publish", "npm publish invocation"),
        ("--provenance", "SLSA provenance flag"),
        ("--access public", "public npm access flag"),
    ):
        if snippet not in publish_job:
            errors.append(f"{path}: publish job missing {label} ({snippet!r})")
    return errors


def audit_repository(root: Path = ROOT) -> list[str]:
    workflow_dir = root / WORKFLOW_DIR
    if not workflow_dir.is_dir():
        return [f"{WORKFLOW_DIR}: directory is missing"]

    found = sorted(
        path
        for path in workflow_dir.iterdir()
        if path.is_file() and path.suffix in {".yml", ".yaml"}
    )
    found_names = {path.name for path in found}
    errors: list[str] = []
    for expected in EXPECTED_WORKFLOWS:
        if expected not in found_names:
            errors.append(f"{WORKFLOW_DIR}/{expected}: required workflow is missing")

    for path in found:
        rel = path.relative_to(root)
        text = path.read_text(encoding="utf-8")
        errors.extend(audit_action_pins(rel, text))
        errors.extend(audit_permissions(rel, text))
        errors.extend(audit_triggers(rel, text))
        if path.name == "ci.yml":
            errors.extend(audit_ci_workflow(rel, text))
        elif path.name == "codeql.yml":
            errors.extend(audit_codeql_workflow(rel, text))
        elif path.name == "fuzz.yml":
            errors.extend(audit_fuzz_workflow(rel, text))
        elif path.name == "release.yml":
            errors.extend(audit_release_workflow(rel, text))
        elif path.name == "wasm-package.yml":
            errors.extend(audit_wasm_package_workflow(rel, text))
        elif path.name == "wasm-package-release.yml":
            errors.extend(audit_wasm_package_release_workflow(rel, text))
        elif path.name == "binary-candidate.yml":
            errors.extend(audit_binary_candidate_workflow(rel, text))
        elif path.name == "render-hardening.yml":
            errors.extend(audit_render_hardening_workflow(rel, text))
        elif path.name == "viewer-pages.yml":
            errors.extend(audit_viewer_pages_workflow(rel, text))
        elif path.name == "python-bindings.yml":
            errors.extend(audit_python_bindings_workflow(rel, text))
        elif path.name == "python-package-release.yml":
            errors.extend(audit_python_package_release_workflow(rel, text))
        elif path.name == "node-bindings.yml":
            errors.extend(audit_node_bindings_workflow(rel, text))
        elif path.name == "node-package-release.yml":
            errors.extend(audit_node_package_release_workflow(rel, text))

    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args(argv)
    errors = audit_repository(args.root)
    if errors:
        for error in errors:
            print(f"workflow policy: {error}", file=sys.stderr)
        return 1
    print(f"workflow policy: ok ({len(EXPECTED_WORKFLOWS)} workflows verified)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
