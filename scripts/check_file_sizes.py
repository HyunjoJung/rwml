#!/usr/bin/env python3
"""Fail when a production Rust file grows back into a god file.

The 2026-12 split brought every production file under 5,100 lines
(render.rs is the largest). The cap leaves headroom for ordinary growth
while forcing the next big feature into its own module instead of onto
the nearest pile. Test files are exempt: they are split by the module
they cover, and their size follows coverage, not coupling.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAX_LINES = 5500


def is_test_file(path: Path) -> bool:
    return path.name == "tests.rs" or path.name.endswith("_tests.rs")


def main() -> int:
    offenders = []
    for path in sorted((ROOT / "src").rglob("*.rs")):
        if is_test_file(path):
            continue
        lines = path.read_text(encoding="utf-8").count("\n")
        if lines > MAX_LINES:
            offenders.append((path.relative_to(ROOT), lines))
    for path, lines in offenders:
        print(f"{path}: {lines} lines (cap {MAX_LINES}) — split it into modules")
    if offenders:
        return 1
    print(f"file sizes ok (production cap {MAX_LINES} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
