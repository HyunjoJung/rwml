#!/usr/bin/env python3
"""Verify deterministic rwml PDF rendering by reopening with Poppler (pdfinfo/pdftotext)."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile


SCHEMA = "rwml.render-hardening-pdf.v1"
ROOT = Path(__file__).resolve().parents[1]


def _tool_version(executable: str) -> dict[str, str]:
    resolved = shutil.which(executable)
    if not resolved:
        raise RuntimeError(f"required Poppler tool not found on PATH: {executable}")
    completed = subprocess.run(
        [resolved, "-v"],
        check=False,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    combined = (completed.stderr or completed.stdout).strip()
    first_line = combined.splitlines()[0] if combined else ""
    return {
        "executable": Path(resolved).name,
        "version_line": first_line,
    }


def parse_pdfinfo_pages(output: str) -> int:
    match = re.search(r"^Pages:\s+([1-9][0-9]*)\s*$", output, re.MULTILINE)
    if match is None:
        raise RuntimeError(f"pdfinfo did not report a positive page count: {output!r}")
    return int(match.group(1))


def make_multilingual_docx(path: Path) -> Path:
    prefix = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
    payloads = {
        "[Content_Types].xml": (
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '<Override PartName="/word/document.xml" '
            'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
            "</Types>"
        ),
        "_rels/.rels": (
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" '
            'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" '
            'Target="word/document.xml"/>'
            "</Relationships>"
        ),
        "word/document.xml": (
            '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
            "<w:body>"
            "<w:p><w:r><w:t>Latin render smoke 2026</w:t></w:r></w:p>"
            "<w:p><w:r><w:t>\ud55c\uae00 \ubb38\uc11c \ub80c\ub354 \uac80\uc99d</w:t></w:r></w:p>"
            "<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>\u0645\u0631\u062d\u0628\u0627</w:t></w:r></w:p>"
            "</w:body></w:document>"
        ),
    }
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, text in sorted(payloads.items()):
            archive.writestr(
                zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0)),
                (prefix + text).encode("utf-8"),
            )
    return path


def verify_pdf_case(
    binary: Path,
    label: str,
    input_path: Path,
    expected_tokens: list[str],
    work_dir: Path,
) -> dict[str, object]:
    first_pdf = work_dir / f"{label}-1.pdf"
    second_pdf = work_dir / f"{label}-2.pdf"
    report_path = work_dir / f"{label}-report.json"

    for pdf_out, with_report in ((first_pdf, True), (second_pdf, False)):
        cmd = [str(binary), "to-pdf", str(input_path), str(pdf_out)]
        if with_report:
            cmd.extend(["--report-json", str(report_path)])
        completed = subprocess.run(
            cmd,
            check=False,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if completed.returncode != 0:
            raise RuntimeError(
                f"rwml to-pdf failed for {label} ({completed.returncode}): {completed.stderr}"
            )
        if not pdf_out.is_file() or not pdf_out.read_bytes().startswith(b"%PDF"):
            raise RuntimeError(f"rwml to-pdf did not produce a PDF for {label}")

    first_bytes = first_pdf.read_bytes()
    second_bytes = second_pdf.read_bytes()
    deterministic = first_bytes == second_bytes
    if not deterministic:
        raise RuntimeError(f"PDF output is not deterministic for {label}")

    render_report = json.loads(report_path.read_text(encoding="utf-8"))
    reported_pages = render_report.get("pages")

    info = subprocess.run(
        ["pdfinfo", str(first_pdf)],
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    poppler_pages = parse_pdfinfo_pages(info.stdout)
    if reported_pages != poppler_pages:
        raise RuntimeError(
            f"{label}: render report pages ({reported_pages}) != pdfinfo pages ({poppler_pages})"
        )

    extracted = subprocess.run(
        ["pdftotext", "-enc", "UTF-8", str(first_pdf), "-"],
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    text = extracted.stdout
    if not text.strip():
        raise RuntimeError(f"{label}: Poppler pdftotext extracted empty text")
    missing = [token for token in expected_tokens if token not in text]
    if missing:
        raise RuntimeError(
            f"{label}: Poppler pdftotext missing expected tokens {missing!r}"
        )

    return {
        "label": label,
        "pdf_bytes": len(first_bytes),
        "pdf_sha256": hashlib.sha256(first_bytes).hexdigest(),
        "deterministic": deterministic,
        "pages": poppler_pages,
        "extracted_chars": len(text.strip()),
        "checked_tokens": expected_tokens,
        "passed": True,
    }


def run_smoke(binary: Path) -> dict[str, object]:
    if not binary.is_file():
        raise FileNotFoundError(f"rwml binary does not exist: {binary}")
    poppler = {
        "pdfinfo": _tool_version("pdfinfo"),
        "pdftotext": _tool_version("pdftotext"),
    }
    cases: list[dict[str, object]] = []
    with tempfile.TemporaryDirectory(prefix="rwml-render-hardening-") as tmp:
        work = Path(tmp)
        multilingual = make_multilingual_docx(work / "multilingual.docx")
        plan = [
            (
                "multilingual",
                multilingual,
                ["Latin", "2026", "\ud55c\uae00", "\ubb38\uc11c"],
            ),
            (
                "comments",
                ROOT / "corpus" / "public" / "synthetic" / "comments.docx",
                ["Alpha", "Beta"],
            ),
            (
                "kitchen-sink",
                ROOT / "corpus" / "public" / "synthetic" / "kitchen_sink.docx",
                ["PLAIN", "COMMENTED", "A1"],
            ),
            (
                "rtl-table",
                ROOT / "corpus" / "public" / "synthetic" / "rtl-table.docx",
                [],
            ),
        ]
        for label, path, tokens in plan:
            if not path.is_file():
                raise FileNotFoundError(path)
            cases.append(verify_pdf_case(binary, label, path, tokens, work))

    return {
        "schema": SCHEMA,
        "poppler": poppler,
        "passed": all(bool(case["passed"]) for case in cases),
        "cases": cases,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--bin",
        type=Path,
        default=ROOT / "target" / "release" / "rwml",
        help="rwml CLI binary built with --features bundled-fonts",
    )
    parser.add_argument("--output", type=Path, help="optional JSON report output path")
    args = parser.parse_args(argv)
    try:
        report = run_smoke(args.bin)
    except (OSError, RuntimeError, subprocess.CalledProcessError, ValueError) as error:
        print(f"render-hardening-smoke: {error}", file=sys.stderr)
        return 1
    rendered = json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(rendered, encoding="utf-8")
    else:
        sys.stdout.write(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
