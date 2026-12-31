#!/usr/bin/env python3
"""Fail when a production Rust file grows back into a god file.

The module split brought every production file under 5,100 lines. The 5,500-line
cap leaves headroom for ordinary growth while forcing the next large feature
into its own module instead of onto the nearest pile. Test files (`tests.rs` and
`*_tests.rs`) are exempt because their size follows coverage rather than
coupling.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
MAX_LINES = 5500


def is_test_file(path: Path) -> bool:
    return path.name == "tests.rs" or path.name.endswith("_tests.rs")


def count_lines(path: Path) -> int:
    return len(path.read_text(encoding="utf-8").splitlines())


def find_offenders(
    src_dir: Path,
    *,
    root: Path | None = None,
    max_lines: int = MAX_LINES,
) -> tuple[list[tuple[Path, int]], tuple[Path, int] | None]:
    base = root if root is not None else src_dir.parent
    offenders: list[tuple[Path, int]] = []
    largest: tuple[Path, int] | None = None
    for path in sorted(src_dir.rglob("*.rs")):
        if is_test_file(path):
            continue
        lines = count_lines(path)
        rel = path.relative_to(base)
        if largest is None or lines > largest[1]:
            largest = (rel, lines)
        if lines > max_lines:
            offenders.append((rel, lines))
    return offenders, largest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root",
        type=Path,
        default=ROOT,
        help="repository root containing src/",
    )
    parser.add_argument(
        "--max-lines",
        type=int,
        default=MAX_LINES,
        help=f"maximum allowed lines per production Rust file (default: {MAX_LINES})",
    )
    args = parser.parse_args(argv)

    src_dir = args.root / "src"
    if not src_dir.is_dir():
        print(f"error: source directory not found: {src_dir}", file=sys.stderr)
        return 1

    offenders, largest = find_offenders(
        src_dir,
        root=args.root,
        max_lines=args.max_lines,
    )
    for rel, lines in offenders:
        print(
            f"{rel.as_posix()}: {lines} lines (cap {args.max_lines}) -- split it into modules"
        )
    if offenders:
        return 1
    if largest is not None:
        print(
            f"file sizes ok (largest: {largest[0].as_posix()} at {largest[1]} lines, "
            f"production cap {args.max_lines} lines)"
        )
    else:
        print(f"file sizes ok (production cap {args.max_lines} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
