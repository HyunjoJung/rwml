#!/usr/bin/env python3
"""Verify external public-corpus reports and public docs against one checked-in baseline."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys


ROOT = Path(__file__).resolve().parents[1]
DEFAULT_BASELINE = ROOT / "tests" / "oracles" / "public-corpus-baseline.json"
DEFAULT_EXPECTATIONS = ROOT / "tests" / "oracles" / "public-corpus-expectations.json"
DEFAULT_README = ROOT / "README.md"
DEFAULT_README_KO = ROOT / "README.ko.md"
DEFAULT_VALIDATION_DOC = ROOT / "docs" / "validation.md"
BASELINE_SCHEMA = "rwml.public-corpus-baseline.v1"
EXPECTATIONS_SCHEMA = "rwml.public-corpus-expectations.v1"
REPORT_SCHEMA = "rwml.corpus-report.v1"
MANIFEST_SCHEMA = "rwml.public-corpus-manifest.v1"

VALIDATION_START = "<!-- public-corpus-baseline:start -->"
VALIDATION_END = "<!-- public-corpus-baseline:end -->"
README_EN_START = "<!-- public-corpus-summary:en:start -->"
README_EN_END = "<!-- public-corpus-summary:en:end -->"
README_KO_START = "<!-- public-corpus-summary:ko:start -->"
README_KO_END = "<!-- public-corpus-summary:ko:end -->"


def load_baseline(path: Path) -> dict:
    payload = json.loads(path.read_text(encoding="utf-8"))
    if payload.get("schema") != BASELINE_SCHEMA:
        raise ValueError(f"unexpected baseline schema: {payload.get('schema')!r}")
    return payload


def load_expectations(path: Path) -> dict:
    payload = json.loads(path.read_text(encoding="utf-8"))
    if payload.get("schema") != EXPECTATIONS_SCHEMA:
        raise ValueError(
            f"unexpected expectations schema: {payload.get('schema')!r}"
        )
    if payload.get("default_outcome") != "open":
        raise ValueError("public corpus expectations default_outcome must be 'open'")
    return payload


def _index_rejects(expectations: dict) -> tuple[dict[str, dict], list[str]]:
    errors: list[str] = []
    rejects: dict[str, dict] = {}
    for row in expectations.get("rejects", []):
        missing = [
            field
            for field in ("source", "path", "kind", "decision", "reason")
            if not row.get(field)
        ]
        if missing:
            errors.append(
                f"incomplete expectation entry (missing {', '.join(missing)}): {row!r}"
            )
            continue
        rel_path = f"{row['source']}/{row['path']}"
        if rel_path in rejects:
            errors.append(f"duplicate expectation entry: {rel_path}")
            continue
        rejects[rel_path] = row
    return rejects, errors


def verify_expectations_against_baseline(
    expectations: dict, baseline: dict
) -> list[str]:
    rejects, errors = _index_rejects(expectations)
    corpus = baseline["corpus"]
    total = int(corpus["total"])
    opened = int(corpus["opened"])
    failed = int(corpus["failed"])
    expected_rejections = int(corpus["expected_rejections"])
    unexpected_failures = int(corpus["unexpected_failures"])
    unexpected_accepts = int(corpus["unexpected_accepts"])

    if opened + failed != total:
        errors.append(
            f"baseline totals inconsistent: opened({opened}) + failed({failed}) != total({total})"
        )
    if unexpected_failures != 0:
        errors.append(
            f"baseline unexpected_failures must be 0, found {unexpected_failures}"
        )
    if unexpected_accepts != 0:
        errors.append(
            f"baseline unexpected_accepts must be 0, found {unexpected_accepts}"
        )
    if expected_rejections != failed:
        errors.append(
            f"baseline expected_rejections({expected_rejections}) != failed({failed})"
        )
    if len(rejects) != expected_rejections:
        errors.append(
            f"expectations rejects count ({len(rejects)}) != baseline expected_rejections ({expected_rejections})"
        )

    ext_total = sum(int(row["total"]) for row in corpus["by_ext"].values())
    ext_opened = sum(int(row["opened"]) for row in corpus["by_ext"].values())
    ext_failed = sum(int(row["failed"]) for row in corpus["by_ext"].values())
    if ext_total != total or ext_opened != opened or ext_failed != failed:
        errors.append("baseline by_ext sums do not match corpus totals")
    return errors


def verify_corpus_report(
    report: dict,
    expectations: dict,
    baseline_corpus: dict,
    manifest: dict | None = None,
) -> list[str]:
    errors: list[str] = []
    if report.get("schema") != REPORT_SCHEMA:
        return [f"unexpected corpus-report schema: {report.get('schema')!r}"]

    rejects, exp_errors = _index_rejects(expectations)
    errors.extend(exp_errors)

    files = report.get("files", [])
    seen_paths: set[str] = set()
    opened = 0
    failed = 0
    expected_rejections = 0
    unexpected_failures: list[str] = []
    unexpected_accepts: list[str] = []
    by_ext: dict[str, dict[str, int]] = {}

    for entry in files:
        rel_path = str(entry.get("path", ""))
        ext = str(entry.get("ext", ""))
        status = str(entry.get("status", ""))
        error_kind = entry.get("error_kind")
        if rel_path in seen_paths:
            errors.append(f"duplicate file in corpus report: {rel_path}")
            continue
        seen_paths.add(rel_path)

        row = by_ext.setdefault(ext, {"total": 0, "opened": 0, "failed": 0})
        row["total"] += 1

        reject = rejects.get(rel_path)
        if status == "opened":
            opened += 1
            row["opened"] += 1
            if reject is not None:
                unexpected_accepts.append(
                    f"{rel_path} (expected reject kind={reject['kind']})"
                )
        elif status == "failed":
            failed += 1
            row["failed"] += 1
            if reject is not None and error_kind == reject["kind"]:
                expected_rejections += 1
            elif reject is not None:
                unexpected_failures.append(
                    f"{rel_path} (expected kind={reject['kind']}, found kind={error_kind})"
                )
            else:
                unexpected_failures.append(
                    f"{rel_path} (kind={error_kind}, error={entry.get('error')})"
                )
        else:
            errors.append(f"{rel_path}: unknown status {status!r}")

    if manifest is not None:
        if manifest.get("schema") != MANIFEST_SCHEMA:
            errors.append(f"unexpected manifest schema: {manifest.get('schema')!r}")
        else:
            manifest_files = manifest.get("files", [])
            fetch_failed = [
                f"{item.get('source')}/{item.get('path')}"
                for item in manifest_files
                if item.get("status") == "failed"
            ]
            if fetch_failed:
                errors.append(
                    f"manifest contains {len(fetch_failed)} failed fetches: {fetch_failed[:5]}"
                )
            expected_paths = {
                f"{item.get('source')}/{item.get('path')}" for item in manifest_files
            }
            missing_from_report = sorted(expected_paths - seen_paths)
            extra_in_report = sorted(seen_paths - expected_paths)
            if missing_from_report:
                errors.append(
                    f"corpus report missing {len(missing_from_report)} manifest files: {missing_from_report[:5]}"
                )
            if extra_in_report:
                errors.append(
                    f"corpus report has {len(extra_in_report)} unexpected files not in manifest: {extra_in_report[:5]}"
                )

    stale_rejects = sorted(set(rejects) - seen_paths)
    if stale_rejects:
        errors.append(
            f"expectations reference files absent from corpus report: {stale_rejects[:5]}"
        )

    actual_summary = {
        "total": len(files),
        "opened": opened,
        "failed": failed,
        "expected_rejections": expected_rejections,
        "unexpected_failures": len(unexpected_failures),
        "unexpected_accepts": len(unexpected_accepts),
    }
    for key, actual_value in actual_summary.items():
        if report.get(key) is not None and key in {"total", "opened", "failed"}:
            if int(report[key]) != actual_value:
                errors.append(
                    f"corpus report header {key}={report[key]} disagrees with file rows ({actual_value})"
                )
        expected_value = int(baseline_corpus[key])
        if actual_value != expected_value:
            errors.append(
                f"corpus {key}: expected {expected_value}, found {actual_value}"
            )

    if unexpected_failures:
        errors.append(
            "unexpected failures: " + "; ".join(unexpected_failures[:10])
        )
    if unexpected_accepts:
        errors.append(
            "unexpected accepts: " + "; ".join(unexpected_accepts[:10])
        )

    for ext, expected_row in baseline_corpus["by_ext"].items():
        actual_row = by_ext.get(ext)
        if actual_row != expected_row:
            errors.append(
                f"corpus by_ext {ext}: expected {expected_row}, found {actual_row}"
            )
    extra_exts = sorted(set(by_ext) - set(baseline_corpus["by_ext"]))
    if extra_exts:
        errors.append(f"corpus report has unexpected extensions: {extra_exts}")

    return errors


def validation_block(baseline: dict) -> str:
    corpus = baseline["corpus"]
    by_ext = corpus["by_ext"]
    sources = baseline["sources"]
    source_rows = [
        f"| `{name}` | `{meta['repo']}@{meta['ref'][:12]}` (`{meta['path']}`) | {meta['license']} |"
        for name, meta in sorted(sources.items())
    ]
    return "\n".join(
        [
            VALIDATION_START,
            f"**External pinned public corpus ({baseline['as_of']}).** The pinned fetch recipe",
            f"(`scripts/fetch-public-corpus.py`) downloads {corpus['total']} redistributable Word",
            f"files ({by_ext['.doc']['total']} `.doc` and {by_ext['.docx']['total']} `.docx`) at",
            "immutable upstream commits into gitignored `local/public-corpus/`.",
            f"`rwml corpus-report` opens {corpus['opened']} files ({by_ext['.doc']['opened']} `.doc`,",
            f"{by_ext['.docx']['opened']} `.docx`); the remaining {corpus['expected_rejections']} are",
            "explicit expected rejections recorded in `tests/oracles/public-corpus-expectations.json`",
            "(encrypted/obfuscated files, Word 2.0 or non-Word inputs, corrupt containers, or malformed",
            f"streams). Unexpected failures: {corpus['unexpected_failures']}; unexpected accepts: {corpus['unexpected_accepts']}.",
            "",
            "| Source | Pinned upstream path | License |",
            "|---|---|---|",
            *source_rows,
            "",
            "| Extension | Total | Opened | Expected rejections |",
            "|---|---:|---:|---:|",
            f"| `.doc` | {by_ext['.doc']['total']} | {by_ext['.doc']['opened']} | {by_ext['.doc']['failed']} |",
            f"| `.docx` | {by_ext['.docx']['total']} | {by_ext['.docx']['opened']} | {by_ext['.docx']['failed']} |",
            f"| **Total** | **{corpus['total']}** | **{corpus['opened']}** | **{corpus['expected_rejections']}** |",
            VALIDATION_END,
        ]
    )


def readme_en_block(baseline: dict) -> str:
    corpus = baseline["corpus"]
    by_ext = corpus["by_ext"]
    return "\n".join(
        [
            README_EN_START,
            f"**External public corpus ({baseline['as_of']}):** {corpus['total']} pinned Word files",
            f"({by_ext['.doc']['total']} `.doc`, {by_ext['.docx']['total']} `.docx` from Apache POI",
            f"and `python-docx`), {corpus['opened']} opened, {corpus['expected_rejections']} explicit",
            f"expected rejections, {corpus['unexpected_failures']} unexpected failures, and",
            f"{corpus['unexpected_accepts']} unexpected accepts (`rwml corpus-report`).",
            README_EN_END,
        ]
    )


def readme_ko_block(baseline: dict) -> str:
    corpus = baseline["corpus"]
    by_ext = corpus["by_ext"]
    return "\n".join(
        [
            README_KO_START,
            f"**외부 공개 말뭉치({baseline['as_of']}):** 고정 커밋 공개 Word 파일 {corpus['total']}개",
            f"(Apache POI 및 `python-docx` 출처 `.doc` {by_ext['.doc']['total']}개, `.docx` {by_ext['.docx']['total']}개)",
            f"중 {corpus['opened']}개를 열었고 {corpus['expected_rejections']}개는 예상된 거절입니다.",
            f"예상 밖 실패는 {corpus['unexpected_failures']}건, 예상 밖 수용은 {corpus['unexpected_accepts']}건입니다 (`rwml corpus-report`).",
            README_KO_END,
        ]
    )


def _verify_document_block(
    text: str,
    expected: str,
    start_marker: str,
    end_marker: str,
    label: str,
) -> list[str]:
    start_count = text.count(start_marker)
    end_count = text.count(end_marker)
    if start_count != 1 or end_count != 1:
        return [
            f"{label} public-corpus markers must appear exactly once "
            f"(start={start_count}, end={end_count})"
        ]
    start = text.find(start_marker)
    end = text.find(end_marker)
    if end < start:
        return [f"{label} public-corpus markers are out of order"]
    actual = text[start : end + len(end_marker)]
    return [] if actual == expected else [
        f"{label} public-corpus block differs from baseline"
    ]


def verify_validation_document(text: str, baseline: dict) -> list[str]:
    return _verify_document_block(
        text,
        validation_block(baseline),
        VALIDATION_START,
        VALIDATION_END,
        "validation document",
    )


def verify_readme(text: str, baseline: dict) -> list[str]:
    return _verify_document_block(
        text,
        readme_en_block(baseline),
        README_EN_START,
        README_EN_END,
        "English README",
    )


def verify_readme_ko(text: str, baseline: dict) -> list[str]:
    return _verify_document_block(
        text,
        readme_ko_block(baseline),
        README_KO_START,
        README_KO_END,
        "Korean README",
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, default=DEFAULT_BASELINE)
    parser.add_argument("--expectations", type=Path, default=DEFAULT_EXPECTATIONS)
    parser.add_argument("--corpus-report", type=Path)
    parser.add_argument("--manifest", type=Path)
    parser.add_argument("--readme", type=Path)
    parser.add_argument("--readme-ko", type=Path)
    parser.add_argument("--validation-doc", type=Path)
    parser.add_argument("--render-readme", action="store_true")
    parser.add_argument("--render-readme-ko", action="store_true")
    parser.add_argument("--render-validation-doc", action="store_true")
    args = parser.parse_args(sys.argv[1:] if argv is None else argv)

    try:
        baseline = load_baseline(args.baseline)
        if args.render_readme:
            print(readme_en_block(baseline))
            return 0
        if args.render_readme_ko:
            print(readme_ko_block(baseline))
            return 0
        if args.render_validation_doc:
            print(validation_block(baseline))
            return 0

        expectations = load_expectations(args.expectations)
        errors: list[str] = []
        errors.extend(verify_expectations_against_baseline(expectations, baseline))

        explicit_targets = any(
            [
                args.corpus_report,
                args.readme,
                args.readme_ko,
                args.validation_doc,
            ]
        )

        if args.corpus_report:
            report_data = json.loads(
                args.corpus_report.read_text(encoding="utf-8-sig")
            )
            manifest_data = (
                json.loads(args.manifest.read_text(encoding="utf-8"))
                if args.manifest
                else None
            )
            errors.extend(
                verify_corpus_report(
                    report_data, expectations, baseline["corpus"], manifest_data
                )
            )

        readme = args.readme if explicit_targets else DEFAULT_README
        readme_ko = args.readme_ko if explicit_targets else DEFAULT_README_KO
        validation_doc = (
            args.validation_doc if explicit_targets else DEFAULT_VALIDATION_DOC
        )

        if readme:
            errors.extend(verify_readme(readme.read_text(encoding="utf-8"), baseline))
        if readme_ko:
            errors.extend(
                verify_readme_ko(readme_ko.read_text(encoding="utf-8"), baseline)
            )
        if validation_doc:
            errors.extend(
                verify_validation_document(
                    validation_doc.read_text(encoding="utf-8"), baseline
                )
            )
    except (OSError, ValueError, KeyError, json.JSONDecodeError) as error:
        print(f"public baseline: {error}", file=sys.stderr)
        return 2

    if errors:
        for error in errors:
            print(f"public baseline: {error}", file=sys.stderr)
        return 1
    corpus = baseline["corpus"]
    print(
        f"public baseline: verified ({corpus['total']} total, {corpus['opened']} opened, "
        f"{corpus['expected_rejections']} expected rejections, "
        f"{corpus['unexpected_failures']} unexpected failures)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
