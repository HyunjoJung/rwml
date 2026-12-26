import hashlib
import importlib.util
import json
import pathlib
import stat
import struct
import sys
import tempfile
import unittest
import zipfile


SCRIPT = (
    pathlib.Path(__file__).resolve().parents[1] / "scripts" / "binary_candidate.py"
)
SPEC = importlib.util.spec_from_file_location("binary_candidate", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
binary_candidate = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = binary_candidate
SPEC.loader.exec_module(binary_candidate)


def _fake_elf_x64() -> bytes:
    header = bytearray(64)
    header[0:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<H", header, 18, 62)
    return bytes(header)


def _fake_pe_x64() -> bytes:
    data = bytearray(128)
    data[0:2] = b"MZ"
    struct.pack_into("<I", data, 60, 64)
    data[64:68] = b"PE\0\0"
    struct.pack_into("<H", data, 68, 0x8664)
    return bytes(data)


def _fake_macho_arm64() -> bytes:
    header = bytearray(32)
    header[0:4] = b"\xcf\xfa\xed\xfe"
    struct.pack_into("<I", header, 4, 0x0100000C)
    return bytes(header)


class BinaryCandidateTests(unittest.TestCase):
    def test_verify_header_accepts_expected_architectures_and_rejects_mismatch(self) -> None:
        binary_candidate.verify_header(_fake_pe_x64(), "windows-x64")
        binary_candidate.verify_header(_fake_elf_x64(), "linux-x64")
        binary_candidate.verify_header(_fake_macho_arm64(), "macos-arm64")

        with self.assertRaises(ValueError):
            binary_candidate.verify_header(_fake_elf_x64(), "windows-x64")
        with self.assertRaises(ValueError):
            binary_candidate.verify_header(b"not-a-binary", "linux-x64")

    def test_read_archive_roundtrips_valid_candidate_and_detects_tampering(self) -> None:
        revision = "a" * 40
        selected = "linux-x64"
        stem = binary_candidate.candidate_name("0.1.8", revision, selected)
        bin_rel = binary_candidate.binary_path(selected)
        payloads = {
            bin_rel: _fake_elf_x64(),
            "LICENSE": b"MIT\n",
            "THIRD_PARTY_LICENSES.md": b"# Third-Party Licenses\n",
            "README.txt": b"rwml CLI 0.1.8\n",
        }
        manifest = {
            "schema": binary_candidate.SCHEMA,
            "stage": "prepared",
            "candidate": stem,
            "source_revision": revision,
            "source_tree": "b" * 40,
            "source_archive_sha256": "c" * 64,
            "source_files": {"Cargo.toml": "d" * 64, "Cargo.lock": "e" * 64},
            "version": "0.1.8",
            "platform": selected,
            "target": "x86_64-unknown-linux-gnu",
            "planned_runner": "ubuntu-24.04",
            "compiler": {
                "toolchain": "1.92.0",
                "rustc_verbose": "rustc 1.92.0 (test)\nhost: x86_64-unknown-linux-gnu\n",
                "cargo_version": "cargo 1.92.0 (test)",
            },
            "host": {"system": "Linux"},
            "files": {
                name: {
                    "bytes": len(data),
                    "sha256": hashlib.sha256(data).hexdigest(),
                    "mode": 0o755 if name == bin_rel else 0o644,
                }
                for name, data in sorted(payloads.items())
            },
        }
        with tempfile.TemporaryDirectory() as tmp:
            archive_path = pathlib.Path(tmp) / f"{stem}.zip"
            with zipfile.ZipFile(
                archive_path, "w", compression=zipfile.ZIP_DEFLATED, allowZip64=False
            ) as archive:
                for name, data in sorted(
                    (payloads | {"candidate.json": binary_candidate.encoded(manifest)}).items()
                ):
                    info = zipfile.ZipInfo(f"{stem}/{name}", (1980, 1, 1, 0, 0, 0))
                    info.create_system = 3
                    info.compress_type = zipfile.ZIP_DEFLATED
                    info.external_attr = (
                        stat.S_IFREG | (0o755 if name == bin_rel else 0o644)
                    ) << 16
                    archive.writestr(info, data)
            archive_hash = binary_candidate.sha256_file(archive_path)
            checked, extracted_payloads = binary_candidate.read_archive(
                archive_path, revision, selected, archive_hash
            )
            self.assertEqual(checked["candidate"], stem)
            self.assertEqual(extracted_payloads[bin_rel], payloads[bin_rel])

            with self.assertRaisesRegex(ValueError, "checksum"):
                binary_candidate.read_archive(archive_path, revision, selected, "0" * 64)


if __name__ == "__main__":
    unittest.main()
