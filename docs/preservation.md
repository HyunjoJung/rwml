# Preservation, editing, and conversion

[Back to README](../README.md) · [Compatibility](compatibility.md) · [Errors and warnings](errors-and-warnings.md)

`rwml` separates **package-preserving DOCX editing** (`Document` edit methods,
`EditSession`, and `Document::save`) from **fresh DOCX generation**
(`Document::to_docx` and `write_docx`). Opening a `.docx` retains its OPC
package alongside the read model so supported edits modify only the owning XML
or media parts instead of rewriting the whole document from a lossy model.

## Edit capability (fail-closed gate)

Check `doc.edit_capability()` before offering an editing workflow. Every
mutating method enforces the same check before modifying package state.

| Opened document | `edit_capability().package_preserving` | `read_only_reasons` |
|---|:---:|---|
| Complete `.docx` with lossless OPC metadata | `true` | `[]` |
| Legacy `.doc` | `false` | `[EditReadOnlyReason::LegacyDoc]` |
| `.docx` with one or more unreadable/skipped ZIP entries | `false` | `[EditReadOnlyReason::IncompletePackage]` |
| `.docx` with lossy `[Content_Types].xml`, `.rels`, or case-colliding OPC metadata | `false` | `[EditReadOnlyReason::LossyOpcMetadata]` |

A read-only `Document` remains readable for text, model, export, diagnostics,
and fresh conversion (`to_docx`), but package-preserving edit methods and
`save()` return `Error::Docx` rather than silently dropping unretained parts or
corrupting OPC metadata.

## Package-preservation contract

Inside an editable `.docx`, every ZIP entry starts as raw retained bytes:

- **Lazy promotion:** Only parts actually targeted by an edit are parsed into
  an `XmlTree` and reserialized on `save()`. Untouched parts (themes, styles,
  fonts, settings, custom XML, charts, embeddings, drawings, tracked changes,
  and unknown producer extensions) remain raw bytes and round-trip
  **byte-for-byte per part payload**.
- **Container normalization:** `save()` writes through a fresh ZIP writer with
  default options, so ZIP container metadata (compression method, timestamps,
  extra fields, comments, external attributes, directory entries) is normalized
  and invalid duplicate ZIP part names collapse deterministically to the entry
  exposed by `zip`. The guarantee is **part-payload byte stability**, not
  bit-identical archive framing.
- **Metadata repairs:** `[Content_Types].xml` and `_rels/*.rels` stay verbatim
  unless an edit adds/replaces a part or must repair missing/mistyped content
  typing for a touched part so the saved archive stays Word-openable.
- **Audit trail:** `doc.edited_parts()` returns the package part paths modified
  by edits in the current session (also included in `DocumentReport::edited_parts`).

## Transactional batches with `EditSession`

Individual edit methods on `Document` are independently transactional (a failed
edit leaves the package unchanged). For multi-step edits that must succeed or
fail as one unit, use `Document::edit_session()`:

```rust
use rwml::{CoreProperty, Document};

fn update_template(bytes: &[u8]) -> rwml::Result<Vec<u8>> {
    let mut doc = Document::open(bytes)?;

    {
        let mut session = doc.edit_session()?;
        session.set_core_property(CoreProperty::Title, "Q3 Operations Report")?;
        session.replace_body_text("DRAFT", "FINAL")?;
        session.fill_template_fields([
            ("client-name", "Acme & Co"),
            ("report-period", "2026 Q3"),
        ])?;
        session.commit()?;
    }

    // Read views (text, model, report) are already refreshed by commit().
    assert!(!doc.edited_parts().is_empty());
    doc.save()
}
```

### How `EditSession` works

- **Snapshot on entry:** `edit_session()` verifies editability, clones the
  retained OPC package, and returns a `#[must_use]` `EditSession<'_>` guard
  implementing `Deref<Target = Document>` and `DerefMut`. Nested active
  sessions on the same `Document` are rejected.
- **Rollback by default:** Calling `session.rollback()`, dropping the guard
  without calling `commit()`, or unwinding due to a panic restores the exact
  pre-session package snapshot (including prior touched-part state).
- **Non-poisoning individual errors:** Because each underlying edit method is
  transactional, a failing call inside a session does not corrupt the staged
  package; the caller can recover and still commit, or let the session drop to
  roll back everything.
- **Read-view refresh on `commit()`:** Package-preserving edit methods mutate
  the authoritative OPC package without incrementally patching the cached read
  model. `EditSession::commit()` automatically calls the same validation and
  refresh path as `Document::refresh_read_view()` — serializing the package to
  ephemeral bytes, reparsing all read views (`model`, `text`, metadata, notes,
  comments, fields, shapes, images), and restoring the retained package object
  so `edited_parts()` and future saves stay intact. If serialization or
  reparsing fails, `commit()` restores the original package and returns the
  error.
- **Direct edits without `EditSession`:** Callers that invoke edit methods
  directly on `Document` can call `doc.refresh_read_view()?` if they need
  updated `text()`, `model()`, or `report()` views before `save()` and reopen.

## Supported package-preserving edits

All methods below require the default `docx` feature and a safely editable
`.docx` package (`edit_capability().package_preserving == true`):

| Area | Methods on `Document` |
|---|---|
| Text replacement | `replace_body_text(old, new)`, `replace_header_footer_text(old, new)`, `replace_note_text(old, new)`, `replace_text_in_part(part_name, old, new)` |
| Bounded body blocks | `body_blocks()`, `insert_body_paragraph(block_index, text)`, `remove_body_block(block_index)`, `move_body_block(from_index, to_index)` |
| Template fields & content controls | `fill_template_fields(values)`, `fill_content_control_by_tag(tag, text)`, `fill_content_controls_by_tag(values)`, `set_field_result(field_index, result)`, `set_field_result_in_part(part_name, field_index, result)` |
| Tables & hyperlinks | `set_table_cell_text(table_index, row_index, col_index, text)`, `set_hyperlink_target(hyperlink_index, target)` |
| Comments & notes | `add_comment_on_text(anchor_text, comment_text, author)`, `set_comment_text(comment_id, text)`, `add_footnote_on_text(anchor_text, note_text)`, `add_endnote_on_text(anchor_text, note_text)` |
| Tracked changes | `accept_all_revisions()`, `reject_all_revisions()` |
| Raster images (validated bytes) | `add_image_png`, `add_image_jpeg`, `add_image_gif`, `add_image_bmp`, `add_image_tiff`, `add_image_webp` and `replace_image_*` counterparts |
| Core document properties | `set_core_property(CoreProperty, value)` (`Title`, `Subject`, `Creator`, `Description`, `Keywords`, `LastModifiedBy`, `Category`, `ContentStatus`, `Created`, `Modified`, `LastPrinted`, `Revision`, `Version`) |

`body_blocks()` exposes direct body `BodyBlockKind::{Paragraph, Table, ContentControl}`
indices for the current package tree; re-enumerate after structural edits or
save/reopen cycles.

`add_image_*` and `replace_image_*` validate raster headers and dimensions
before inserting media parts. (By contrast, fresh authoring through `write_docx`
writes `Image::bytes` verbatim under the declared MIME type.)

`XmlTree` editing bounds element nesting to **256**, total nodes per part to
**8,000,000**, and attributes per element to **65,536**; exceeding these returns
`Error::Docx` without mutating the retained package.

## Fresh conversion (`to_docx`) and `write_docx`

When converting a legacy `.doc` to `.docx` — or regenerating a clean `.docx`
from a `DocModel` — preservation of original archive parts does not apply:

| Path | Input | What it preserves or emits |
|---|---|---|
| `Document::save()` | Editable opened `.docx` or `Document::new()` | Retains original OPC package; untouched part payloads are byte-stable. Rejects `.doc` and incomplete packages. |
| `Document::to_docx()` | Opened `.doc` or `.docx` | Generates a fresh `.docx` from the shared model plus private source layout hints (section column layouts/gaps/separators/RTL, running-surface distances, paragraph/cell line spacing, pagination hints, tab stops, column breaks). Deduplicates shared header/footer parts across sections so each shared part is written once. Promotes bounded note bodies into native footnote/endnote parts when eligible. |
| `rwml to-docx` (CLI) | `.doc` or `.docx` file | Generates a fresh `.docx` using the same source hints and shared header/footer deduplication, while keeping footnotes and endnotes at the end of the body so rich note formatting, links, images, and tables are retained even when outside the bounded native-note subset. |
| `write_docx(&model)` / `try_write_docx(&model)` | Any `DocModel` | Model-only fresh `.docx` writer. Serializes supported blocks, styles, lists, tables, images, charts, sections, headers/footers, internal `#bookmark` links, and authored metadata. Does not carry private source layout hints or unknown parts from an opened package, and cannot deduplicate identical headers across sections because `DocModel` stores owned copies per section. |

### `to_docx` conversion constraints

- **Model boundary:** Unknown parts, arbitrary OfficeArt/floating drawings,
  macros, themes, custom XML from an opened source, and unmodeled chart
  styling/formulas are not carried through `to_docx()`.
- **Bounded opened-DOCX note promotion:** `Document::to_docx()` promotes
  eligible opened-DOCX footnotes/endnotes into native note parts (including
  bounded text, links, validated raster images, literal-cache charts, and
  context-free deterministic fields). Unsupported note bodies fall back
  independently to normalized single-paragraph text.
- **Missing picture bytes:** If a picture omitted its bytes due to a reader
  limit (`ContentWarning::OmittedPictures`), converted `.docx` output emits a
  visible `[rwml image placeholder: bytes unavailable]` note consistently in
  both body and running headers/footers.
- **Table nesting limit:** `try_write_docx` rejects models nesting more than
  **64** tables (`MAX_MODEL_TABLE_DEPTH`); infallible `write_docx` returns an
  empty `Vec<u8>`.

## Explicit non-goals

- In-place editing of legacy binary `.doc` files or writing `.doc` output.
- A generic low-level OOXML/XML DOM editor.
- Silent package regeneration when `save()` cannot preserve an incomplete or
  metadata-lossy `.docx`.
- Automatic recalculation of Word layout-dependent fields or execution of
  macros/external links during edits.
