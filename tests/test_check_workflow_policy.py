#!/usr/bin/env python3
"""Tests for the GitHub Actions workflow supply-chain and integrity policy linter."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "check_workflow_policy.py"
WORKFLOWS = ROOT / ".github" / "workflows"


def _load():
    spec = importlib.util.spec_from_file_location("check_workflow_policy", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class WorkflowPolicyTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.policy = _load()

    def test_repository_workflows_pass(self) -> None:
        self.assertEqual(self.policy.audit_repository(ROOT), [])

    def test_rejects_mutable_action_ref(self) -> None:
        errors = self.policy.audit_action_pins(
            Path(".github/workflows/example.yml"),
            "steps:\n  - uses: actions/checkout@v7 # v7.0.1\n",
        )
        self.assertTrue(any("full immutable commit SHA" in error for error in errors))

    def test_rejects_sha_pin_without_version_comment(self) -> None:
        errors = self.policy.audit_action_pins(
            Path(".github/workflows/example.yml"),
            "steps:\n  - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1\n",
        )
        self.assertTrue(any("needs a version comment" in error for error in errors))

    def test_rejects_unreviewed_pin_for_known_action(self) -> None:
        errors = self.policy.audit_action_pins(
            Path(".github/workflows/example.yml"),
            f"steps:\n  - uses: actions/checkout@{'a' * 40} # v7.0.1\n",
        )
        self.assertTrue(any("does not match reviewed pins" in error for error in errors))

    def test_rejects_mismatched_codeql_action_pins(self) -> None:
        text = (WORKFLOWS / "codeql.yml").read_text(encoding="utf-8")
        mutated = text.replace(
            "github/codeql-action/analyze@536ab0cf61cdc964bbc218ac93b5274e7c297b2c # v4.39.7",
            "github/codeql-action/analyze@1c5b675653bb5c22dbe9b12b556ec555138e09fd # v4.38.1",
            1,
        )
        self.assertNotEqual(mutated, text)
        self.assertTrue(self.policy.audit_action_pins(Path("codeql.yml"), mutated))

    def test_enforces_top_level_least_privilege_permissions(self) -> None:
        path = Path(".github/workflows/example.yml")
        self.assertEqual(
            self.policy.audit_permissions(path, "permissions:\n  contents: read\n"),
            [],
        )
        for bad in (
            "on: push\njobs: {}\n",
            "permissions: write-all\n",
            "permissions: read-all\n",
            "permissions:\n  contents: write\n",
            "permissions:\n  contents: read\njobs:\n  job:\n    permissions: write-all\n",
            "permissions:\n  contents: read\njobs:\n  job:\n    permissions:\n      id-token: write\n",
        ):
            with self.subTest(bad=bad):
                self.assertTrue(self.policy.audit_permissions(path, bad))

    def test_rejects_pull_request_target(self) -> None:
        path = Path(".github/workflows/example.yml")
        for trigger in (
            "on: pull_request_target\n",
            "on: [push, pull_request_target]\n",
            "on:\n  pull_request_target:\n",
        ):
            with self.subTest(trigger=trigger):
                errors = self.policy.audit_triggers(path, trigger)
                self.assertTrue(any("pull_request_target" in error for error in errors))

    def test_ci_workflow_mutations_fail(self) -> None:
        original = (WORKFLOWS / "ci.yml").read_text(encoding="utf-8")
        self.assertEqual(self.policy.audit_ci_workflow(Path("ci.yml"), original), [])
        for snippet in (
            "python3 scripts/check_workflow_policy.py",
            "python3 scripts/check_release_identity.py",
            "installed-product:",
            "macos-latest",
        ):
            with self.subTest(removed=snippet):
                mutated = original.replace(snippet, "")
                self.assertNotEqual(mutated, original)
                self.assertTrue(self.policy.audit_ci_workflow(Path("ci.yml"), mutated))

    def test_codeql_workflow_mutations_fail(self) -> None:
        original = (WORKFLOWS / "codeql.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_codeql_workflow(Path("codeql.yml"), original), []
        )
        for old, new in (
            ("schedule:", "# schedule:"),
            (
                "cargo build --all-targets --all-features --locked",
                "cargo build --all-targets",
            ),
        ):
            with self.subTest(old=old):
                mutated = original.replace(old, new, 1)
                self.assertNotEqual(mutated, original)
                self.assertTrue(
                    self.policy.audit_codeql_workflow(Path("codeql.yml"), mutated)
                )

    def test_fuzz_workflow_mutations_fail(self) -> None:
        original = (WORKFLOWS / "fuzz.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_fuzz_workflow(Path("fuzz.yml"), original), []
        )
        for old, new in (
            (
                'cargo install cargo-fuzz --version "$CARGO_FUZZ_VERSION" --locked',
                "cargo install cargo-fuzz --locked",
            ),
            ("python3 scripts/fuzz_seeds.py replay", "true"),
            ("fuzz run author", "fuzz run other"),
            ("fuzz run field", "fuzz run other"),
            ("if: always()", "if: failure()"),
        ):
            with self.subTest(old=old):
                mutated = original.replace(old, new, 1)
                self.assertNotEqual(mutated, original)
                self.assertTrue(
                    self.policy.audit_fuzz_workflow(Path("fuzz.yml"), mutated)
                )

    def test_release_wasm_binary_and_render_hardening_workflows_pass_and_reject_mutations(self) -> None:
        release_text = (WORKFLOWS / "release.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_release_workflow(Path("release.yml"), release_text), []
        )
        self.assertTrue(
            self.policy.audit_release_workflow(
                Path("release.yml"), release_text.replace("--wait-visible", "cargo info")
            )
        )
        self.assertTrue(
            self.policy.audit_release_workflow(
                Path("release.yml"),
                release_text.replace("    environment: crates-io\n", "", 1),
            )
        )

        wasm_release_text = (WORKFLOWS / "wasm-package-release.yml").read_text(
            encoding="utf-8"
        )
        self.assertEqual(
            self.policy.audit_wasm_package_release_workflow(
                Path("wasm-package-release.yml"), wasm_release_text
            ),
            [],
        )
        self.assertLess(
            wasm_release_text.index(
                'cargo +"$RUST_VERSION" fetch --manifest-path bindings/wasm/Cargo.toml --locked'
            ),
            wasm_release_text.index("python3 scripts/generate_wasm_notices.py --check"),
        )
        for old, new in (
            ("    environment: npm-rwml-wasm\n", ""),
            ("      id-token: write\n", "      contents: write\n"),
            (
                "    permissions:\n      actions: read\n      contents: read\n",
                "    permissions:\n      actions: read\n      contents: read\n      id-token: write\n",
            ),
            ("      - \"wasm-v*\"\n", ""),
            ("scripts/check_npm_registry_evidence.py", "scripts/other.py"),
            ("--provenance", ""),
            ("npm publish", "echo ${{ secrets.NPM_TOKEN }} && npm publish"),
        ):
            with self.subTest(wasm_release_mutation=old):
                mutated = wasm_release_text.replace(old, new, 1)
                self.assertNotEqual(mutated, wasm_release_text)
                self.assertTrue(
                    self.policy.audit_wasm_package_release_workflow(
                        Path("wasm-package-release.yml"), mutated
                    )
                )

        wasm_text = (WORKFLOWS / "wasm-package.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_wasm_package_workflow(Path("wasm-package.yml"), wasm_text),
            [],
        )
        self.assertTrue(
            self.policy.audit_wasm_package_workflow(
                Path("wasm-package.yml"),
                wasm_text.replace("python3 scripts/check_wasm_package.py", "true"),
            )
        )

        binary_text = (WORKFLOWS / "binary-candidate.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_binary_candidate_workflow(
                Path("binary-candidate.yml"), binary_text
            ),
            [],
        )
        self.assertTrue(
            self.policy.audit_binary_candidate_workflow(
                Path("binary-candidate.yml"),
                binary_text.replace("macos-arm64", "other"),
            )
        )

        render_text = (WORKFLOWS / "render-hardening.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_render_hardening_workflow(
                Path("render-hardening.yml"), render_text
            ),
            [],
        )
        self.assertTrue(
            self.policy.audit_render_hardening_workflow(
                Path("render-hardening.yml"),
                render_text.replace("--max-rss-mib", "--max-other"),
            )
        )

    def test_wasm_release_workflow_cleans_transient_outputs_and_waits_for_npm_cdn(
        self,
    ) -> None:
        wasm_release_text = (WORKFLOWS / "wasm-package-release.yml").read_text(
            encoding="utf-8"
        )
        jobs = self.policy._job_blocks(wasm_release_text)

        cached_jobs = [
            name for name, body in jobs.items() if "Swatinem/rust-cache@" in body
        ]
        self.assertEqual(cached_jobs, ["verify"])

        verify_job = jobs["verify"]
        cleanup_marker = "      - name: Remove transient WASM outputs before cache save\n"
        upload_marker = "      - name: Upload verified package candidate\n"
        self.assertIn(cleanup_marker, verify_job)
        self.assertLess(verify_job.index(upload_marker), verify_job.index(cleanup_marker))
        cleanup_step = verify_job[verify_job.index(cleanup_marker) :]
        self.assertIn("if: always()", cleanup_step)
        for transient_path in (
            "target/wasm-package",
            "target/wasm-package-files.json",
            "target/wasm-fixtures",
            "target/npm-artifact",
            "target/npm-consumer",
            "target/npm-tools",
        ):
            self.assertIn(transient_path, cleanup_step)

        publish_job = jobs["publish"]
        verify_step_marker = (
            "      - name: Verify registry provenance and installed consumer\n"
        )
        self.assertIn(verify_step_marker, publish_job)
        verify_step = publish_job[publish_job.index(verify_step_marker) :]
        next_step = verify_step.find("\n      - ", len(verify_step_marker))
        if next_step != -1:
            verify_step = verify_step[:next_step]

        poll_match = re.search(
            r'for attempt in \{1\.\.(\d+)\}; do.*?npm view "\$spec".*?'
            r'test "\$attempt" -lt (\d+)\s+sleep (\d+)\s+done',
            verify_step,
            re.DOTALL,
        )
        self.assertIsNotNone(
            poll_match, "missing npm view CDN propagation polling loop"
        )
        assert poll_match is not None
        attempts = int(poll_match.group(1))
        bound = int(poll_match.group(2))
        interval = int(poll_match.group(3))
        self.assertEqual(attempts, bound)
        self.assertGreaterEqual(attempts * interval, 240)

    def test_viewer_pages_workflow_passes_and_rejects_mutations(self) -> None:
        viewer_text = (WORKFLOWS / "viewer-pages.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_viewer_pages_workflow(
                Path("viewer-pages.yml"), viewer_text
            ),
            [],
        )
        for old, new in (
            ("      name: github-pages\n", "      name: other\n"),
            ("      id-token: write\n", "      contents: write\n"),
            ("    permissions:\n      contents: read\n", "    permissions:\n      contents: read\n      pages: write\n"),
            ("npm --prefix viewer run test:browser", "true"),
            ("if: always()", "if: success()"),
        ):
            with self.subTest(viewer_mutation=old):
                mutated = viewer_text.replace(old, new, 1)
                self.assertNotEqual(mutated, viewer_text)
                self.assertTrue(
                    self.policy.audit_viewer_pages_workflow(
                        Path("viewer-pages.yml"), mutated
                    )
                )

    def test_python_package_release_workflow_passes_and_rejects_mutations(self) -> None:
        py_release_text = (WORKFLOWS / "python-package-release.yml").read_text(
            encoding="utf-8"
        )
        self.assertEqual(
            self.policy.audit_python_package_release_workflow(
                Path("python-package-release.yml"), py_release_text
            ),
            [],
        )
        for old, new in (
            ("        run: mkdir -p target/release-wheels\n", "        run: true\n"),
            ('python -m venv "$SMOKE_VENV"', "python -m venv target/smoke-venv"),
            ("os: ubuntu-24.04-arm", "os: ubuntu-24.04"),
            (
                "apt-get update && apt-get install -y libfontconfig1-dev pkg-config",
                "true",
            ),
            ("    environment: pypi-rwml-py\n", ""),
            ("      id-token: write\n", "      contents: write\n"),
        ):
            with self.subTest(py_release_mutation=old):
                mutated = py_release_text.replace(old, new, 1)
                self.assertNotEqual(mutated, py_release_text)
                self.assertTrue(
                    self.policy.audit_python_package_release_workflow(
                        Path("python-package-release.yml"), mutated
                    )
                )


if __name__ == "__main__":
    unittest.main()
