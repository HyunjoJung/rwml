#!/usr/bin/env python3
"""Mutation unit tests for node-bindings.yml and node-package-release.yml policy rules."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts" / "check_workflow_policy.py"
WORKFLOWS = ROOT / ".github" / "workflows"


def _load():
    spec = importlib.util.spec_from_file_location("check_workflow_policy", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class NodeWorkflowPolicyTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.policy = _load()

    def test_node_bindings_workflow_passes_and_rejects_mutations(self) -> None:
        path = Path(".github/workflows/node-bindings.yml")
        text = (WORKFLOWS / "node-bindings.yml").read_text(encoding="utf-8")
        self.assertEqual(self.policy.audit_node_bindings_workflow(path, text), [])

        for old, new in (
            ("scripts/generate_node_notices.py --check", "true"),
            ("scripts/check_node_package.py", "true"),
            ("test_clean_consumer.mjs", "other.mjs"),
            ("test_rust_parity.mjs", "other.mjs"),
            ("windows-latest", "other-os"),
        ):
            with self.subTest(node_bindings_mutation=old):
                mutated = text.replace(old, new)
                self.assertNotEqual(mutated, text)
                self.assertTrue(
                    self.policy.audit_node_bindings_workflow(path, mutated)
                )

    def test_node_package_release_workflow_passes_and_rejects_mutations(self) -> None:
        path = Path(".github/workflows/node-package-release.yml")
        text = (WORKFLOWS / "node-package-release.yml").read_text(encoding="utf-8")
        self.assertEqual(
            self.policy.audit_node_package_release_workflow(path, text), []
        )

        for old, new in (
            ("    environment: npm-rwml-native\n", ""),
            ("      id-token: write\n", "      contents: write\n"),
            (
                "    permissions:\n      actions: read\n      contents: read\n",
                "    permissions:\n      actions: read\n      contents: read\n      id-token: write\n",
            ),
            ('      - "node-v*"\n', '      - "v*"\n'),
            ("--provenance", ""),
            (
                "pattern: rwml-native-dist-*-${{ needs.verify.outputs.source_attempt }}",
                "pattern: rwml-native-*-${{ needs.verify.outputs.source_attempt }}",
            ),
            (
                "../target/release-checksums/SHA256SUMS",
                "dist/SHA256SUMS",
            ),
            (
                'npm publish --dry-run --ignore-scripts --access public "./${tgz_name}"',
                'npm publish --dry-run --ignore-scripts --access public "dist/${tgz_name}"',
            ),
            (
                'npm publish "./${tgz_name}" --provenance --access public --ignore-scripts',
                'npm publish "dist/${tgz_name}" --provenance --access public --ignore-scripts',
            ),
            (
                'npm publish "./${tgz_name}" --provenance --access public --ignore-scripts',
                'npm publish "${tgz_name}" --provenance --access public --ignore-scripts',
            ),
            ("npm view", "true"),
            ("E404", "E999"),
            ("dist.shasum", "dist.other"),
            ("dist.integrity", "dist.other"),
            ("https://slsa.dev/provenance/v1", "https://example.invalid/v0"),
            ("for attempt in {1..24}; do", "for attempt in 1; do"),
            (
                "npm publish",
                "echo ${{ secrets.NPM_TOKEN }} && npm publish",
            ),
        ):
            with self.subTest(node_release_mutation=old):
                mutated = text.replace(old, new)
                self.assertNotEqual(mutated, text)
                self.assertTrue(
                    self.policy.audit_node_package_release_workflow(path, mutated)
                )


if __name__ == "__main__":
    unittest.main()
