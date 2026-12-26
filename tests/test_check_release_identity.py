#!/usr/bin/env python3
"""Tests for multi-package release identity, lockfile, MSRV, and CHANGELOG checks."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import shutil
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "check_release_identity.py"


def _load():
    spec = importlib.util.spec_from_file_location("check_release_identity", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _copy_identity_tree(destination: Path) -> Path:
    files = [
        "Cargo.toml",
        "Cargo.lock",
        "CHANGELOG.md",
        "rwml-fonts/Cargo.toml",
        "bindings/wasm/Cargo.toml",
        "bindings/wasm/Cargo.lock",
        "bindings/wasm/npm/package.json",
        "fuzz/Cargo.toml",
        "fuzz/Cargo.lock",
        "scripts/package-identities.json",
        "scripts/check_core_package.py",
        ".github/workflows/ci.yml",
    ]
    for relative in files:
        source = ROOT / relative
        target = destination / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
    return destination


class ReleaseIdentityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.identity = _load()

    def test_repository_release_identity_passes(self) -> None:
        self.assertEqual(self.identity.validate(ROOT), [])

    def test_detects_manifest_version_drift(self) -> None:
        targets = (
            ("rwml-fonts/Cargo.toml", 'version = "0.1.8"', 'version = "0.1.9"'),
            ("bindings/wasm/Cargo.toml", 'version = "0.1.8"', 'version = "0.1.9"'),
            (
                "bindings/wasm/npm/package.json",
                '"version": "0.1.8"',
                '"version": "0.1.9"',
            ),
        )
        for relative, old, new in targets:
            with self.subTest(manifest=relative):
                with tempfile.TemporaryDirectory() as tmp:
                    tree = _copy_identity_tree(Path(tmp))
                    path = tree / relative
                    text = path.read_text(encoding="utf-8")
                    self.assertIn(old, text)
                    path.write_text(text.replace(old, new, 1), encoding="utf-8")
                    errors = self.identity.validate(tree)
                    self.assertTrue(errors)

    def test_detects_lockfile_version_drift(self) -> None:
        for relative in (
            "Cargo.lock",
            "bindings/wasm/Cargo.lock",
            "fuzz/Cargo.lock",
        ):
            with self.subTest(lockfile=relative):
                with tempfile.TemporaryDirectory() as tmp:
                    tree = _copy_identity_tree(Path(tmp))
                    path = tree / relative
                    text = path.read_text(encoding="utf-8")
                    mutated = text.replace(
                        'name = "rwml"\nversion = "0.1.8"',
                        'name = "rwml"\nversion = "0.1.7"',
                        1,
                    )
                    self.assertNotEqual(mutated, text)
                    path.write_text(mutated, encoding="utf-8")
                    errors = self.identity.validate(tree)
                    self.assertTrue(any(relative in err for err in errors))

    def test_detects_msrv_drift(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tree = _copy_identity_tree(Path(tmp))
            cargo_toml = tree / "Cargo.toml"
            cargo_toml.write_text(
                cargo_toml.read_text(encoding="utf-8").replace(
                    'rust-version = "1.88"', 'rust-version = "1.87"', 1
                ),
                encoding="utf-8",
            )
            errors = self.identity.validate(tree)
            self.assertTrue(any("rust-version" in err for err in errors))

        with tempfile.TemporaryDirectory() as tmp:
            tree = _copy_identity_tree(Path(tmp))
            ci_yml = tree / ".github" / "workflows" / "ci.yml"
            ci_yml.write_text(
                ci_yml.read_text(encoding="utf-8").replace("1.92.0", "1.91.0"),
                encoding="utf-8",
            )
            errors = self.identity.validate(tree)
            self.assertTrue(any("render MSRV 1.92.0" in err for err in errors))

    def test_detects_changelog_missing_heading_or_links(self) -> None:
        mutations = (
            ("## [0.1.8] - 2026-12-26", "## [0.1.8]"),
            (
                "[Unreleased]: https://github.com/HyunjoJung/rwml/compare/v0.1.8...HEAD",
                "[Unreleased]: https://github.com/HyunjoJung/rwml/compare/v0.1.7...HEAD",
            ),
            (
                "[0.1.8]: https://github.com/HyunjoJung/rwml/compare/v0.1.7...v0.1.8",
                "",
            ),
        )
        for old, new in mutations:
            with self.subTest(old=old):
                with tempfile.TemporaryDirectory() as tmp:
                    tree = _copy_identity_tree(Path(tmp))
                    changelog = tree / "CHANGELOG.md"
                    text = changelog.read_text(encoding="utf-8")
                    self.assertIn(old, text)
                    changelog.write_text(text.replace(old, new, 1), encoding="utf-8")
                    errors = self.identity.validate(tree)
                    self.assertTrue(any("CHANGELOG" in err for err in errors))

    def test_detects_npm_package_and_wasm_bindgen_drift(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tree = _copy_identity_tree(Path(tmp))
            npm_path = tree / "bindings" / "wasm" / "npm" / "package.json"
            payload = json.loads(npm_path.read_text(encoding="utf-8"))
            payload["private"] = True
            npm_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
            errors = self.identity.validate(tree)
            self.assertTrue(any("publishable" in err for err in errors))

        with tempfile.TemporaryDirectory() as tmp:
            tree = _copy_identity_tree(Path(tmp))
            wasm_toml = tree / "bindings" / "wasm" / "Cargo.toml"
            wasm_toml.write_text(
                wasm_toml.read_text(encoding="utf-8").replace(
                    'wasm-bindgen = "=0.2.126"', 'wasm-bindgen = "=0.2.125"', 1
                ),
                encoding="utf-8",
            )
            errors = self.identity.validate(tree)
            self.assertTrue(any("wasm-bindgen" in err for err in errors))


if __name__ == "__main__":
    unittest.main()
