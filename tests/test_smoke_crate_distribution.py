import importlib.util
import io
import pathlib
import sys
import tarfile
import tempfile
import unittest


SCRIPT = (
    pathlib.Path(__file__).resolve().parents[1]
    / "scripts"
    / "smoke_crate_distribution.py"
)
SPEC = importlib.util.spec_from_file_location("smoke_crate_distribution", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
smoke_dist = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = smoke_dist
SPEC.loader.exec_module(smoke_dist)


class SmokeCrateDistributionTests(unittest.TestCase):
    def test_safe_member_target_rejects_traversal_and_windows_devices(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            dest = pathlib.Path(tmp)
            for bad in (
                "../escape.txt",
                "/abs/path.txt",
                "rwml-0.1.8/..\\escape.txt",
                "rwml-0.1.8/CON.txt",
                "rwml-0.1.8/dir:stream",
                "rwml-0.1.8/trailing. ",
            ):
                with self.subTest(bad=bad):
                    with self.assertRaises(smoke_dist.SmokeError):
                        smoke_dist._safe_member_target(bad, dest)

    def test_safe_extract_rejects_symlinks_and_multiple_roots(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            sym_crate = root / "sym.crate"
            with tarfile.open(sym_crate, "w:gz") as archive:
                info = tarfile.TarInfo("rwml-0.1.8/link")
                info.type = tarfile.SYMTYPE
                info.linkname = "Cargo.toml"
                archive.addfile(info)
            with self.assertRaisesRegex(smoke_dist.SmokeError, "link"):
                smoke_dist._safe_extract_crate(sym_crate, root / "out1")

            multi_crate = root / "multi.crate"
            with tarfile.open(multi_crate, "w:gz") as archive:
                for name in ("a/Cargo.toml", "b/Cargo.toml"):
                    data = b"[package]\n"
                    info = tarfile.TarInfo(name)
                    info.size = len(data)
                    archive.addfile(info, io.BytesIO(data))
            with self.assertRaisesRegex(smoke_dist.SmokeError, "one package root"):
                smoke_dist._safe_extract_crate(multi_crate, root / "out2")

    def test_safe_extract_and_package_version_reads_rwml_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            crate = root / "rwml-0.1.8.crate"
            manifest = b'[package]\nname = "rwml"\nversion = "0.1.8"\n'
            with tarfile.open(crate, "w:gz") as archive:
                info = tarfile.TarInfo("rwml-0.1.8/Cargo.toml")
                info.size = len(manifest)
                archive.addfile(info, io.BytesIO(manifest))
            extracted = smoke_dist._safe_extract_crate(crate, root / "out")
            self.assertEqual(smoke_dist._package_version(extracted), "0.1.8")

    def test_write_consumer_includes_fonts_patch_when_provided(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            consumer = pathlib.Path(tmp) / "consumer"
            fonts_dir = pathlib.Path(tmp) / "fonts"
            smoke_dist._write_consumer(
                consumer, 'path = "../rwml"', fonts_patch=fonts_dir
            )
            toml_text = (consumer / "Cargo.toml").read_text(encoding="utf-8")
            main_rs = (consumer / "src" / "main.rs").read_text(encoding="utf-8")
            self.assertIn("[patch.crates-io]", toml_text)
            self.assertIn("rwml-fonts", toml_text)
            self.assertIn("rwml external consumer ok:", main_rs)

    def test_parse_args_enforces_mutually_exclusive_source(self) -> None:
        parsed = smoke_dist.parse_args(["--registry-version", "0.1.8"])
        self.assertEqual(parsed.registry_version, "0.1.8")
        self.assertIsNone(parsed.crate)
        with self.assertRaises(SystemExit):
            smoke_dist.parse_args(["--crate", "a.crate", "--registry-version", "0.1.8"])


if __name__ == "__main__":
    unittest.main()
