#!/usr/bin/env python3
"""Print one version's CHANGELOG.md section as GitHub release notes.

Fails when the section is missing, duplicated, empty, or not dated, so a release
cannot go out without its notes. GitHub shows every newline in release text as a
line break, so wrapped changelog lines are joined again.
"""

from __future__ import annotations

import argparse
import datetime
import pathlib
import re
import sys


ROOT = pathlib.Path(__file__).resolve().parents[1]
# Lines that start their own block instead of continuing the one above.
BLOCK_START = re.compile(r"\s*(?:[-*+] |\d+[.)] |#{1,6} |>|\||```|~~~)")
FENCE = re.compile(r"\s*(?:```|~~~)")
HEADING = re.compile(r"#{1,6} ")
LINK_DEFINITION = re.compile(r"\[[^\]]+\]: \S+")


def section(changelog: str, version: str) -> list[str]:
    """The lines below the version's dated heading, up to the next version."""
    lines = changelog.splitlines()
    heading = re.compile(rf"## \[{re.escape(version)}\](.*)")
    found = [(index, match[1]) for index, line in enumerate(lines) if (match := heading.fullmatch(line))]
    if len(found) != 1:
        raise ValueError(f"expected one `## [{version}]` section, found {len(found)}")
    start, suffix = found[0]
    date = re.fullmatch(r" - (\d{4}-\d{2}-\d{2})", suffix)
    try:
        datetime.date.fromisoformat(date[1] if date else "")
    except ValueError:
        raise ValueError(f"`{lines[start]}` needs a release date: ## [{version}] - YYYY-MM-DD") from None
    body = []
    for line in lines[start + 1 :]:
        if line.startswith("## "):
            break
        if not LINK_DEFINITION.match(line):
            body.append(line)
    if not any(line.strip() and not HEADING.match(line) for line in body):
        raise ValueError(f"the `## [{version}]` section is empty")
    return body


def unwrap(lines: list[str]) -> str:
    """Join the wrapped lines of each paragraph and list item."""
    output: list[str] = []
    fenced = False
    joinable = False
    for line in lines:
        is_fence = FENCE.match(line) is not None
        if joinable and not fenced and line.strip() and not BLOCK_START.match(line):
            output[-1] += " " + line.strip()
            continue
        output.append(line)
        if is_fence:
            fenced = not fenced
        joinable = bool(line.strip()) and not (fenced or is_fence or HEADING.match(line))
    return "\n".join(output).strip() + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="version without the `v` prefix")
    parser.add_argument("--changelog", type=pathlib.Path, default=ROOT / "CHANGELOG.md")
    parser.add_argument("--output", type=pathlib.Path, help="file to write (default: stdout)")
    args = parser.parse_args(argv)
    try:
        notes = unwrap(section(args.changelog.read_text(encoding="utf-8"), args.version))
    except ValueError as error:
        print(f"release_notes: {args.changelog.name}: {error}", file=sys.stderr)
        return 1
    if args.output:
        args.output.write_bytes(notes.encode("utf-8"))
    else:
        sys.stdout.buffer.write(notes.encode("utf-8"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
