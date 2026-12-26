#!/usr/bin/env python3
"""Bounded stdlib-only smoke of an already validated, unpacked rwml CLI binary."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
import subprocess
import threading
import zipfile


MAX_OUTPUT = 256 * 1024
STEP_SECONDS = 15


def make_fixture(path: Path) -> bytes:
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
            "<w:p><w:r><w:t>Hello native smoke</w:t></w:r></w:p>"
            "<w:p><w:r><w:t>Second line 42</w:t></w:r></w:p>"
            "</w:body></w:document>"
        ),
    }
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, text in sorted(payloads.items()):
            archive.writestr(
                zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0)),
                (prefix + text).encode("utf-8"),
            )
    return path.read_bytes()


def run_bounded(
    executable: Path,
    arguments: list[str],
    runtime: Path,
    *,
    expected_code: int = 0,
    allow_stderr: bool = False,
) -> tuple[bytes, bytes]:
    process = subprocess.Popen(
        [str(executable), *arguments],
        cwd=runtime,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    outputs = [bytearray(), bytearray()]
    errors: list[str] = []

    def collect(stream, output: bytearray) -> None:
        try:
            while block := stream.read(4096):
                if len(output) + len(block) > MAX_OUTPUT:
                    errors.append("smoke output limit")
                    process.kill()
                    return
                output.extend(block)
        except OSError as error:
            errors.append(str(error))

    threads = [
        threading.Thread(target=collect, args=(stream, output), daemon=True)
        for stream, output in zip((process.stdout, process.stderr), outputs)
    ]
    for thread in threads:
        thread.start()
    try:
        code = process.wait(timeout=STEP_SECONDS)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)
        errors.append("owned CLI smoke step timeout")
        code = -1
    for thread in threads:
        thread.join(timeout=5)
    record = {
        "binary": executable.name,
        "arguments": arguments,
        "exit_code": code,
        "errors": errors,
        "stdout_bytes": len(outputs[0]),
        "stdout_sha256": hashlib.sha256(outputs[0]).hexdigest(),
        "stderr_bytes": len(outputs[1]),
        "stderr": outputs[1].decode("utf-8", errors="replace")[:4096],
    }
    with (runtime / "commands.jsonl").open("a", encoding="utf-8", newline="\n") as stream:
        stream.write(json.dumps(record) + "\n")
    if (
        code != expected_code
        or (not allow_stderr and outputs[1])
        or errors
        or any(thread.is_alive() for thread in threads)
    ):
        raise ValueError(
            f"CLI smoke mismatch for {arguments!r}: code={code}, "
            f"stderr={record['stderr']!r}, errors={errors!r}"
        )
    return bytes(outputs[0]), bytes(outputs[1])


def smoke(unpacked: Path, manifest: dict[str, object], runtime: Path) -> dict[str, object]:
    if runtime.exists():
        raise ValueError("runtime directory must be fresh")
    runtime.mkdir(parents=True)
    suffix = ".exe" if manifest.get("platform") == "windows-x64" else ""
    cli = unpacked / f"bin/rwml{suffix}"
    if not cli.is_file():
        raise ValueError(f"unpacked CLI binary missing: {cli}")

    help_stdout, _ = run_bounded(cli, ["--help"], runtime)
    if not help_stdout.startswith(b"usage: rwml "):
        raise ValueError("unpacked binary --help contract mismatch")

    bad_stdout, bad_stderr = run_bounded(
        cli, ["diagnose"], runtime, expected_code=64, allow_stderr=True
    )
    if bad_stdout or not bad_stderr.startswith(b"usage: "):
        raise ValueError("unpacked binary invalid usage contract mismatch")

    fixture = runtime / "input.docx"
    original = make_fixture(fixture)

    extracted, _ = run_bounded(cli, ["extract", str(fixture)], runtime)
    if extracted.decode("utf-8") != "Hello native smoke\nSecond line 42":
        raise ValueError("CLI extract content mismatch")

    diagnosed, _ = run_bounded(cli, ["diagnose", str(fixture)], runtime)
    report = json.loads(diagnosed.decode("utf-8"))
    if (
        report.get("format") != "docx"
        or report.get("edit", {}).get("package_preserving") is not True
        or report.get("warnings") != []
    ):
        raise ValueError("CLI diagnose report mismatch")

    markdown, _ = run_bounded(cli, ["convert", str(fixture), "md"], runtime)
    if "Hello native smoke" not in markdown.decode("utf-8"):
        raise ValueError("CLI convert md output mismatch")

    html, _ = run_bounded(cli, ["convert", str(fixture), "html"], runtime)
    if "<p>Hello native smoke</p>" not in html.decode("utf-8"):
        raise ValueError("CLI convert html output mismatch")

    saved = runtime / "converted.docx"
    run_bounded(cli, ["to-docx", str(fixture), str(saved)], runtime)
    if not saved.is_file() or saved.is_symlink() or fixture.read_bytes() != original:
        raise ValueError("CLI to-docx failed or mutated original fixture")
    reopened, _ = run_bounded(cli, ["extract", str(saved)], runtime)
    if reopened.decode("utf-8") != "Hello native smoke\nSecond line 42":
        raise ValueError("CLI to-docx roundtrip text mismatch")

    return {
        "status": "passed",
        "unpacked_binary": True,
        "cli_help_and_invalid_usage": True,
        "cli_extract_diagnose_convert_to_docx": True,
        "original_sha256": hashlib.sha256(original).hexdigest(),
        "saved_sha256": hashlib.sha256(saved.read_bytes()).hexdigest(),
    }
