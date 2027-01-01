from __future__ import annotations

import os
from typing import Literal, Union

BufferLike = Union[bytes, bytearray, memoryview]
PathLike = Union[str, os.PathLike[str]]
DocumentFormat = Literal["docx", "doc", "rtf"]

__version__: str

class RwmlError(Exception):
    kind: str
    message: str
    details: dict[str, object] | None

    def __init__(
        self,
        message: str,
        *,
        kind: str = "unknown",
        details: dict[str, object] | None = None,
    ) -> None: ...

class Document:
    @property
    def format(self) -> DocumentFormat: ...
    def text(self) -> str: ...
    def main_text(self) -> str: ...
    def annotation_text(self) -> str: ...
    def to_markdown(self) -> str: ...
    def to_html(self) -> str: ...
    def to_docx(self) -> bytes: ...
    def to_pdf(self) -> bytes: ...
    def report_json(self) -> str: ...
    def model_json(self) -> str: ...
    def edit_capability_json(self) -> str: ...
    def inspect_editable_paragraphs(self) -> list[dict[str, object]]: ...
    def replace_body_text(self, old: str, new: str) -> int: ...
    def replace_body_substring(self, old: str, new: str) -> int:
        """Replace matching substrings inside body text runs.

        In rwml 0.3.0 this method delegates through rwml::wasm::edit_docx
        (16 MiB saved .docx ceiling). For >16 MiB packages, prefer native
        replace_body_text(), set_table_cell_text(), or set_core_property().
        """
        ...
    def set_body_paragraph_text(self, index: int, text: str) -> None:
        """Rewrite a directly editable body paragraph by index.

        In rwml 0.3.0 this method delegates through rwml::wasm::edit_docx
        (16 MiB saved .docx ceiling). For >16 MiB packages, prefer native
        replace_body_text(), set_table_cell_text(), or set_core_property().
        """
        ...
    def set_table_cell_text(
        self, table: int, row: int, col: int, text: str
    ) -> None: ...
    def set_core_property(self, name: str, value: str) -> None: ...
    def apply_edit_operations(self, ops_json: str) -> list[str]:
        """Atomically apply a JSON array of package-preserving edit operations.

        Batches using native EditSession operations run directly in memory
        without a 16 MiB cap; batches containing set_paragraph_text or
        replace_body_substring delegate via rwml::wasm::edit_docx (16 MiB cap).
        """
        ...
    def save(self) -> bytes: ...
    def save_path(self, path: PathLike) -> None: ...

def open(
    data: BufferLike,
    *,
    max_input_bytes: int | None = None,
    max_decompressed_bytes: int | None = None,
    max_text_bytes: int | None = None,
    max_pages: int | None = None,
) -> Document: ...

def open_path(
    path: PathLike,
    *,
    max_input_bytes: int | None = None,
    max_decompressed_bytes: int | None = None,
    max_text_bytes: int | None = None,
    max_pages: int | None = None,
) -> Document: ...

def extract_text(
    data: BufferLike,
    *,
    max_input_bytes: int | None = None,
    max_decompressed_bytes: int | None = None,
    max_text_bytes: int | None = None,
) -> str: ...

def to_pdf(
    data: BufferLike,
    *,
    max_input_bytes: int | None = None,
    max_decompressed_bytes: int | None = None,
    max_text_bytes: int | None = None,
    max_pages: int | None = None,
) -> bytes: ...

def has_render_support() -> bool: ...
def version() -> str: ...

__all__ = [
    "Document",
    "RwmlError",
    "__version__",
    "extract_text",
    "has_render_support",
    "open",
    "open_path",
    "to_pdf",
    "version",
]
