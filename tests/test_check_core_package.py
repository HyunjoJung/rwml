from __future__ import annotations

import importlib.util
import io
from pathlib import Path
import tarfile
import tempfile
import tomllib
import unittest


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "check_core_package", ROOT / "scripts" / "check_core_package.py"
)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


FEATURES = """
[features]
bundled-fonts = ["render", "dep:rwml-fonts"]
default = ["docx"]
docx = ["dep:zip", "dep:quick-xml", "dep:flate2"]
external-wasm-bindings = []
render = ["dep:krilla", "dep:parley", "dep:skrifa"]
"""
DEPENDENCIES = "\n".join(
    f'[dependencies.{name}]\nversion = "1"'
    for name in sorted(MODULE.ALLOWED_DEPENDENCIES)
)
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))[
    "package"
]["version"]
MANIFEST = f"""
[package]
name = "rwml"
version = "{VERSION}"
rust-version = "1.88"
{FEATURES}
{DEPENDENCIES}
"""


def write_crate(
    path: Path,
    extra: dict[str, bytes] | None = None,
    *,
    remove: set[str] | None = None,
    duplicate: str | None = None,
    version: str = VERSION,
    root: str | None = None,
    manifest_text: str | None = None,
) -> None:
    files: dict[str, bytes] = {
        "Cargo.lock": b"lock",
        "Cargo.toml": (
            manifest_text
            if manifest_text is not None
            else MANIFEST.replace(
                f'version = "{VERSION}"', f'version = "{version}"', 1
            )
        ).encode("utf-8"),
        "Cargo.toml.orig": b"original",
        "LICENSE": b"MIT",
        "README.md": b"rwml",
        "assets/blank.docx": b"PK\x03\x04",
        "src/lib.rs": b"#![forbid(unsafe_code)]",
    }
    for key in remove or set():
        files.pop(key, None)
    files.update(extra or {})
    package_root = root or f"rwml-{version}"
    with tarfile.open(path, "w:gz") as package:
        for relative, payload in files.items():
            info = tarfile.TarInfo(f"{package_root}/{relative}")
            info.size = len(payload)
            package.addfile(info, io.BytesIO(payload))
        if duplicate is not None:
            payload = b"duplicate"
            info = tarfile.TarInfo(f"{package_root}/{duplicate}")
            info.size = len(payload)
            package.addfile(info, io.BytesIO(payload))


class CorePackageGateTests(unittest.TestCase):
    def test_accepts_bounded_core_package(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            crate = Path(directory) / "rwml.crate"
            write_crate(crate)
            errors, report = MODULE.validate(crate)
        self.assertEqual(errors, [])
        self.assertTrue(report["passed"])
        self.assertEqual(report["dependencies"], sorted(MODULE.ALLOWED_DEPENDENCIES))
        self.assertEqual(report["features"], MODULE.EXPECTED_FEATURES)

    def test_accepts_version_owned_by_source_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            manifest = Path(directory) / "Cargo.toml"
            manifest.write_text(
                '[package]\nname = "rwml"\nversion = "1.2.3"\n',
                encoding="utf-8",
            )
            crate = Path(directory) / "rwml.crate"
            write_crate(crate, version="1.2.3")
            errors, report = MODULE.validate(crate, manifest)
        self.assertEqual(errors, [])
        self.assertEqual(report["package"], {"name": "rwml", "version": "1.2.3"})

    def test_rejects_version_or_root_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            crate = Path(directory) / "rwml.crate"
            write_crate(crate, version="9.9.9")
            errors, report = MODULE.validate(crate)
        self.assertIn("package identity does not match source manifest", errors)
        self.assertIn("archive root does not match source package identity", errors)
        self.assertFalse(report["passed"])

    def test_rejects_missing_or_invalid_source_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            crate = Path(directory) / "rwml.crate"
            write_crate(crate)
            manifest = Path(directory) / "Cargo.toml"
            for content in (
                None,
                "invalid TOML",
                'package = "not a table"',
                '[package]\nname = "other"\nversion = "1.2.3"\n',
                '[package]\nname = "rwml"\nversion = "1.2.3-rc.1"\n',
            ):
                with self.subTest(content=content):
                    if content is not None:
                        manifest.write_text(content, encoding="utf-8")
                    errors, report = MODULE.validate(crate, manifest)
                    self.assertIn(
                        "source manifest must identify an rwml stable release", errors
                    )
                    self.assertFalse(report["passed"])

    def test_manifest_excludes_forbidden_dev_and_corpus_trees(self) -> None:
        manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        excluded = set(manifest["package"]["exclude"])
        for entry in (
            ".github/",
            "bindings/",
            "corpus/",
            "docs/",
            "examples/wasm-demo/",
            "fuzz/",
            "rwml-fonts/",
            "scripts/",
            "tests/",
            "viewer/",
        ):
            self.assertIn(entry, excluded)

    def test_rejects_forbidden_subtrees_and_internal_docs(self) -> None:
        cases = [
            ("corpus/public/synthetic/comments.docx", "forbidden package subtree: corpus"),
            ("scripts/release_preflight.py", "forbidden package subtree: scripts"),
            ("tests/public_corpus.rs", "forbidden package subtree: tests"),
            ("viewer/index.html", "forbidden package subtree: viewer"),
            ("bindings/wasm/Cargo.toml", "forbidden package subtree: bindings"),
            ("fuzz/Cargo.toml", "forbidden package subtree: fuzz"),
            ("rwml-fonts/Cargo.toml", "forbidden package subtree: rwml-fonts"),
            ("examples/wasm-demo/index.html", "forbidden browser demo subtree: examples/wasm-demo"),
            (".env.local", "forbidden environment file: .env.local"),
            ("ROADMAP-internal.md", "internal planning document entered the package"),
        ]
        for rel_path, expected_error in cases:
            with self.subTest(path=rel_path), tempfile.TemporaryDirectory() as directory:
                crate = Path(directory) / "rwml.crate"
                write_crate(crate, {rel_path: b"payload"})
                errors, report = MODULE.validate(crate)
                self.assertIn(expected_error, errors)
                self.assertFalse(report["passed"])

    def test_rejects_missing_required_blank_template(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            crate = Path(directory) / "rwml.crate"
            write_crate(crate, remove={"assets/blank.docx"})
            errors, report = MODULE.validate(crate)
        self.assertIn("required package files are missing", errors)
        self.assertFalse(report["passed"])

    def test_rejects_unexpected_dependency_and_path_dependency(self) -> None:
        extra_dep_manifest = MANIFEST + '\n[dependencies.unexpected]\nversion = "1"\n'
        path_dep_manifest = MANIFEST.replace(
            '[dependencies.rwml-fonts]\nversion = "1"',
            '[dependencies.rwml-fonts]\nversion = "1"\npath = "rwml-fonts"',
        )
        with tempfile.TemporaryDirectory() as directory:
            crate1 = Path(directory) / "extra.crate"
            write_crate(crate1, manifest_text=extra_dep_manifest)
            errors1, _ = MODULE.validate(crate1)

            crate2 = Path(directory) / "path.crate"
            write_crate(crate2, manifest_text=path_dep_manifest)
            errors2, _ = MODULE.validate(crate2)
        self.assertIn("core dependency profile changed", errors1)
        self.assertIn("package contains a git or path dependency", errors2)

    def test_rejects_feature_drift_and_msrv_drift(self) -> None:
        drifted_features = MANIFEST.replace(
            'default = ["docx"]',
            'default = ["docx", "render"]',
        )
        drifted_msrv = MANIFEST.replace('rust-version = "1.88"', 'rust-version = "1.90"')
        with tempfile.TemporaryDirectory() as directory:
            crate1 = Path(directory) / "feat.crate"
            write_crate(crate1, manifest_text=drifted_features)
            errors1, _ = MODULE.validate(crate1)

            crate2 = Path(directory) / "msrv.crate"
            write_crate(crate2, manifest_text=drifted_msrv)
            errors2, _ = MODULE.validate(crate2)
        self.assertIn("core feature semantics changed", errors1)
        self.assertIn("packaged core MSRV is not 1.88", errors2)

    def test_rejects_unpacked_size_and_file_count_over_budget(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            oversized = Path(directory) / "oversized.crate"
            write_crate(
                oversized,
                {"src/blob.bin": b"0" * (MODULE.MAX_UNPACKED_BYTES + 1)},
            )
            errors_size, _ = MODULE.validate(oversized)

            too_many = Path(directory) / "too_many.crate"
            extra_files = {
                f"src/mod_{index}.rs": b"" for index in range(MODULE.MAX_FILES + 1)
            }
            write_crate(too_many, extra_files)
            errors_count, _ = MODULE.validate(too_many)
        self.assertTrue(any("unpacked bytes" in error for error in errors_size))
        self.assertTrue(any("file count" in error for error in errors_count))

    def test_rejects_duplicate_member_paths(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            crate = Path(directory) / "rwml.crate"
            write_crate(crate, duplicate="README.md")
            errors, _ = MODULE.validate(crate)
        self.assertIn("archive contains a duplicate member path", errors)


if __name__ == "__main__":
    unittest.main()
