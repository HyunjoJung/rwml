import pathlib
import unittest


WORKFLOW = (
    pathlib.Path(__file__).resolve().parents[1] / ".github" / "workflows" / "ci.yml"
)


class CiWorkflowTests(unittest.TestCase):
    def test_ci_workflow_runs_public_hygiene_audit(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("python3 scripts/public_hygiene_audit.py", text)

    def test_ci_workflow_runs_no_default_gate(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("cargo test --all-targets", text)
        self.assertIn("cargo test --all-targets --no-default-features", text)
        self.assertIn("cargo test --all-targets --features render", text)

    def test_ci_workflow_runs_python_tooling_tests(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn(
            '"$RUNNER_TEMP/rwml-python-tools/bin/python" -m unittest '
            "discover -s tests -p 'test_*.py'",
            text,
        )

    def test_ci_installs_pinned_python_tools_before_tests_and_edit_validation(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        install = "- name: Install pinned Python validation tools"
        tests = "- name: Python release and evidence tooling tests"
        edits = "- name: Package-preserving edit interoperability"

        self.assertIn("PyMuPDF==1.28.2 Pillow==12.3.0 python-docx==1.2.0", text)
        self.assertIn('assert docx.__version__ == "1.2.0"', text)
        self.assertIn('assert pymupdf.__version__ == "1.28.2"', text)
        self.assertIn('assert PIL.__version__ == "12.3.0"', text)
        self.assertLess(text.index(install), text.index(tests))
        self.assertLess(text.index(tests), text.index(edits))
        self.assertIn(
            "cargo run --locked --example validate_edit --features docx", text
        )
        self.assertIn("scripts/validate_edit_check.py", text)

    def test_windows_python_tests_use_the_same_pinned_tool_environment(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        windows = text[text.index("  windows-portability:\n") : text.index("\n  wasm:\n")]

        self.assertIn("PyMuPDF==1.28.2 Pillow==12.3.0 python-docx==1.2.0", windows)
        self.assertLess(
            windows.index("- name: Install pinned Python validation tools"),
            windows.index("- name: Python release and evidence tooling tests"),
        )
        self.assertIn("python -m unittest discover -s tests", windows)

    def test_ci_workflow_runs_bundled_font_gate(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn(
            "cargo test --test bundled_fonts --all-features --locked", text
        )

    def test_ci_workflow_runs_release_mode_performance_gate(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn(
            "cargo test --release --test performance --locked -- --ignored --nocapture",
            text,
        )

    def test_ci_workflow_builds_and_executes_wasm_bindings(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        for command in [
            "cargo install wasm-bindgen-cli --version 0.2.126 --locked",
            "cargo build --lib --target wasm32-unknown-unknown --locked",
            "wasm-bindgen --target nodejs --out-dir target/wasm-node",
            "node tests/wasm_node_smoke.cjs target/wasm-node corpus/public/synthetic/comments.docx",
            "node tests/wasm_demo_report_format.mjs",
        ]:
            self.assertIn(command, text)

    def test_ci_workflow_checks_fuzz_targets_and_public_corpus_determinism(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn(
            "cargo check --manifest-path fuzz/Cargo.toml --all-targets --locked",
            text,
        )
        self.assertIn("python3 scripts/gen_public_corpus.py --check", text)

    def test_ci_workflow_builds_no_default_msrv_surface(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        msrv_job = text[text.index("  msrv:\n") :]

        self.assertIn('toolchain: "1.88.0"', msrv_job)
        self.assertIn('toolchain: "1.92.0"', msrv_job)
        self.assertIn("cargo build --no-default-features", msrv_job)

    def test_ci_workflow_checks_patch_compatible_public_api(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        check_job = text[text.index("  check:\n") : text.index("\n  installed-product:\n")]

        self.assertIn("fetch-depth: 0", text)
        self.assertIn('toolchain: "1.92.0"', check_job)
        self.assertNotIn("toolchain: stable", check_job)
        self.assertIn(
            "cargo install cargo-semver-checks --version 0.48.0 --locked", text
        )
        self.assertIn("run: python3 scripts/semver_check.py\n", check_job)
        self.assertIn("run: python3 scripts/check_public_api.py\n", check_job)
        self.assertNotIn("cargo semver-checks check-release --baseline-rev", text)

    def test_ci_workflow_runs_pinned_rustsec_audit(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        check_job = text[
            text.index("  check:\n") : text.index("\n  installed-product:\n")
        ]

        self.assertIn("python3 scripts/check_workflow_policy.py", check_job)
        self.assertIn("python3 scripts/check_release_identity.py", check_job)
        self.assertIn(
            "cargo install cargo-audit --version 0.22.1 --locked", check_job
        )
        self.assertIn("run: cargo audit", check_job)
        self.assertIn("EmbarkStudios/cargo-deny-action@", check_job)
        self.assertIn("arguments: --locked --all-features", check_job)

    def test_ci_workflow_enforces_feature_matrix_clippy_locked_docs_and_package_gate(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        check_job = text[
            text.index("  check:\n") : text.index("\n  installed-product:\n")
        ]
        wasm_job = text[text.index("  wasm:\n") : text.index("\n  msrv:\n")]

        for expected in [
            "cargo clippy --all-targets --locked -- -D warnings",
            "cargo clippy --no-default-features --all-targets --locked -- -D warnings",
            "cargo clippy --all-targets --all-features --locked -- -D warnings",
            "cargo clippy --manifest-path rwml-fonts/Cargo.toml --all-targets --offline -- -D warnings",
            "cargo test --all-targets --locked",
            "cargo test --all-targets --no-default-features --locked",
            "cargo test --all-targets --features render --locked",
            "cargo test --doc --all-features --locked",
            'RUSTDOCFLAGS: "-D warnings"',
            "cargo doc --no-deps --all-features --locked",
            "python3 scripts/generate-sbom.py",
            "python3 scripts/check_core_package.py",
            "python3 scripts/public_hygiene_audit.py --archive",
        ]:
            self.assertIn(expected, check_job)

        self.assertIn("components: clippy", wasm_job)
        self.assertIn(
            "cargo clippy --manifest-path bindings/wasm/Cargo.toml --target wasm32-unknown-unknown --locked -- -D warnings",
            wasm_job,
        )

    def test_ci_workflow_runs_three_os_installed_product_smoke(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        installed_job = text[
            text.index("  installed-product:\n") : text.index("\n  windows-portability:\n")
        ]

        for expected in [
            "ubuntu-latest",
            "macos-latest",
            "windows-latest",
            "cargo test --test cli --locked",
            "cargo package --locked",
            "python3 scripts/check_core_package.py",
            'cargo install --path "target/package/rwml-${PACKAGE_VERSION}" --locked --root target/installed-product',
            "extract corpus/public/synthetic/comments.docx",
            "diagnose corpus/public/synthetic/comments.docx",
        ]:
            self.assertIn(expected, installed_job)

    def test_ci_workflow_runs_windows_portability_gate(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        windows_job = text[
            text.index("  windows-portability:\n") : text.index("\n  wasm:\n")
        ]

        for expected in [
            "runs-on: windows-latest",
            "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1",
            "dtolnay/rust-toolchain@d915a31d3cb64096b97269d1c7dd6373c82e7d31 # master (2026-12-10)",
            'toolchain: "1.92.0"',
            "actions/setup-python@6d4fd22b20465ccc0f7354476588e8df7c9ca0e0 # v7.1.0",
            'python-version: "3.13"',
            "PyMuPDF==1.28.2 Pillow==12.3.0 python-docx==1.2.0",
            'assert docx.__version__ == "1.2.0"',
            'assert pymupdf.__version__ == "1.28.2"',
            'assert PIL.__version__ == "12.3.0"',
            "python scripts/gen_public_corpus.py --check",
            "PYTHONDONTWRITEBYTECODE: \"1\"",
            "python -m unittest discover -s tests -p 'test_*.py'",
        ]:
            self.assertIn(expected, windows_job)


if __name__ == "__main__":
    unittest.main()
