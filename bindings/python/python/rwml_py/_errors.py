"""Structured exception type for rwml_py."""

from __future__ import annotations


class RwmlError(Exception):
    """Typed exception raised by rwml_py for document, limit, edit, and I/O errors."""

    kind: str
    message: str
    details: dict[str, object] | None

    def __init__(
        self,
        message: str,
        *,
        kind: str = "unknown",
        details: dict[str, object] | None = None,
    ) -> None:
        super().__init__(message)
        self.kind = kind
        self.message = message
        self.details = details

    def __repr__(self) -> str:
        return (
            f"RwmlError(kind={self.kind!r}, message={self.message!r}, "
            f"details={self.details!r})"
        )
