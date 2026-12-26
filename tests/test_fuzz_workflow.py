import pathlib
import unittest


WORKFLOW = (
    pathlib.Path(__file__).resolve().parents[1]
    / ".github"
    / "workflows"
    / "fuzz.yml"
)


class FuzzWorkflowTests(unittest.TestCase):
    def test_fuzz_workflow_triggers_and_pins_toolchain(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("pull_request:", text)
        self.assertIn("schedule:", text)
        self.assertIn("workflow_dispatch:", text)
        self.assertIn("FUZZ_NIGHTLY_VERSION:", text)
        self.assertIn("CARGO_FUZZ_VERSION:", text)
        self.assertIn(
            'cargo install cargo-fuzz --version "$CARGO_FUZZ_VERSION" --locked',
            text,
        )
        self.assertIn("python3 scripts/fuzz_seeds.py materialize", text)
        self.assertIn("python3 scripts/fuzz_seeds.py replay", text)
        self.assertIn("fuzz/artifacts/**", text)

    def test_fuzz_targets_use_materialized_seed_corpora(self):
        text = WORKFLOW.read_text(encoding="utf-8")

        for target in ("parse", "author", "edit", "field", "render"):
            self.assertIn(
                f'cargo +"$FUZZ_NIGHTLY_VERSION" fuzz run {target} target/fuzz-seeds/{target} --',
                text,
            )


if __name__ == "__main__":
    unittest.main()
