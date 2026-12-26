import importlib.util
import io
import json
import pathlib
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from unittest import mock


SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "scripts" / "generate-sbom.py"
SPEC = importlib.util.spec_from_file_location("generate_sbom", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
generate_sbom = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = generate_sbom
SPEC.loader.exec_module(generate_sbom)


def _sample_metadata(root_name: str, version: str, deps: list[dict[str, object]]) -> dict[str, object]:
    root_id = f"path+file:///workspace/{root_name}#{version}"
    return {
        "workspace_members": [root_id],
        "packages": [
            {
                "id": root_id,
                "name": root_name,
                "version": version,
                "license": "MIT",
                "source": None,
            },
            *deps,
        ],
    }


class GenerateSbomTests(unittest.TestCase):
    def test_single_manifest_produces_deterministic_cyclonedx_1_5(self) -> None:
        dep_b = {
            "id": "registry+https://github.com/rust-lang/crates.io-index#zip@9.0.5",
            "name": "zip",
            "version": "9.0.5",
            "license": "MIT",
            "source": "registry+https://github.com/rust-lang/crates.io-index",
        }
        dep_a = {
            "id": "registry+https://github.com/rust-lang/crates.io-index#cfb@0.17.0",
            "name": "cfb",
            "version": "0.17.0",
            "license": "MIT",
            "source": "registry+https://github.com/rust-lang/crates.io-index",
        }
        first = generate_sbom.make_sbom(_sample_metadata("rwml", "0.1.8", [dep_b, dep_a]))
        second = generate_sbom.make_sbom(_sample_metadata("rwml", "0.1.8", [dep_a, dep_b]))

        self.assertEqual(first, second)
        self.assertEqual(first["bomFormat"], "CycloneDX")
        self.assertEqual(first["specVersion"], "1.5")
        self.assertEqual(first["version"], 1)
        self.assertEqual(first["metadata"]["component"]["name"], "rwml")
        self.assertEqual(
            [item["name"] for item in first["components"]],
            ["cfb", "zip"],
        )
        self.assertNotIn("timestamp", first["metadata"])

    def test_multi_manifest_deduplicates_shared_dependencies(self) -> None:
        shared = {
            "id": "registry+https://github.com/rust-lang/crates.io-index#cfb@0.17.0",
            "name": "cfb",
            "version": "0.17.0",
            "license": "MIT",
            "source": "registry+https://github.com/rust-lang/crates.io-index",
        }
        wasm_only = {
            "id": "registry+https://github.com/rust-lang/crates.io-index#wasm-bindgen@0.2.126",
            "name": "wasm-bindgen",
            "version": "0.2.126",
            "license": "MIT OR Apache-2.0",
            "source": "registry+https://github.com/rust-lang/crates.io-index",
        }
        sbom = generate_sbom.make_sbom(
            [
                _sample_metadata("rwml", "0.1.8", [shared]),
                _sample_metadata("rwml-wasm", "0.1.8", [shared, wasm_only]),
            ]
        )

        self.assertEqual(sbom["metadata"]["component"]["name"], "rwml-distribution")
        self.assertEqual(sbom["metadata"]["component"]["version"], "0.1.8")
        self.assertEqual(
            [item["name"] for item in sbom["metadata"]["component"]["components"]],
            ["rwml", "rwml-wasm"],
        )
        self.assertEqual(
            [item["name"] for item in sbom["components"]],
            ["cfb", "wasm-bindgen"],
        )

    def test_main_writes_sorted_json_output_file(self) -> None:
        sample = _sample_metadata("rwml", "0.1.8", [])
        with tempfile.TemporaryDirectory() as tmp:
            output = pathlib.Path(tmp) / "sbom.cdx.json"
            with mock.patch.object(
                generate_sbom, "cargo_metadata", return_value=sample
            ):
                code = generate_sbom.main(
                    ["--manifest-path", "Cargo.toml", "--output", str(output)]
                )
            self.assertEqual(code, 0)
            payload = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(payload["bomFormat"], "CycloneDX")
            self.assertEqual(payload["specVersion"], "1.5")

    def test_main_prints_stdout_when_no_output_given(self) -> None:
        sample = _sample_metadata("rwml", "0.1.8", [])
        buf = io.StringIO()
        with mock.patch.object(
            generate_sbom, "cargo_metadata", return_value=sample
        ), redirect_stdout(buf):
            code = generate_sbom.main([])
        self.assertEqual(code, 0)
        payload = json.loads(buf.getvalue())
        self.assertEqual(payload["metadata"]["component"]["name"], "rwml")


if __name__ == "__main__":
    unittest.main()
