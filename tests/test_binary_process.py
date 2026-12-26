import importlib.util
import io
import json
import os
import pathlib
import sys
import tempfile
import unittest


SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "scripts" / "binary_process.py"
SPEC = importlib.util.spec_from_file_location("binary_process", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
binary_process = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = binary_process
SPEC.loader.exec_module(binary_process)


class BinaryProcessTests(unittest.TestCase):
    def test_owned_command_executes_and_closes_cleanly(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            owner = binary_process.OwnedCommand(
                [sys.executable, "-c", "print('owned-ok')"], cwd=tmp
            )
            try:
                assert owner.process is not None and owner.process.stdout is not None
                out = owner.process.stdout.read().decode("utf-8")
                code = owner.process.wait(timeout=10)
            finally:
                owner.close()
        self.assertEqual(code, 0)
        self.assertEqual(out.strip(), "owned-ok")
        if os.name == "nt":
            phases = [item["phase"] for item in owner.observations]
            self.assertIn("assigned-before-gate", phases)

    def test_owned_command_kills_sleeping_process_tree(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            owner = binary_process.OwnedCommand(
                [sys.executable, "-c", "import time; time.sleep(30)"], cwd=tmp
            )
            try:
                owner.kill()
                assert owner.process is not None
                code = owner.process.wait(timeout=10)
            finally:
                owner.close()
        self.assertNotEqual(code, 0)

    def test_worker_rejects_missing_gate_or_invalid_arguments(self) -> None:
        with self.assertRaisesRegex(ValueError, "gate absent"):
            binary_process.worker(
                [json.dumps([sys.executable, "-c", "pass"])],
                stream=io.BytesIO(b"wrong-gate\n"),
            )
        with self.assertRaisesRegex(ValueError, "command shape"):
            binary_process.worker([json.dumps([])], stream=io.BytesIO(binary_process.GATE))
        with self.assertRaisesRegex(ValueError, "arguments"):
            binary_process.worker([], stream=io.BytesIO(binary_process.GATE))


if __name__ == "__main__":
    unittest.main()
