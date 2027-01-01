"""Native Python bindings for rwml (.doc, .docx, .rtf reading, editing, and PDF preview)."""

from __future__ import annotations

from ._errors import RwmlError
from ._rwml_py import (
    Document,
    extract_text,
    has_render_support,
    open,
    open_path,
    to_pdf,
    version,
)

__version__: str = version()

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
