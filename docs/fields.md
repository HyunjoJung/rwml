# Word fields and table formulas

[Back to README](../README.md) · [Compatibility](compatibility.md) · [Errors and warnings](errors-and-warnings.md)

Word documents use fields (`w:fldSimple` and `w:fldChar` complex fields in
`.docx`, and field markers in `.doc`) for cross-references, numbering, document
properties, expressions, and table calculations. `rwml` preserves every field's
instruction and cached visible result, evaluates a deterministic bounded subset,
and reports everything else explicitly instead of guessing.

## Inspecting fields

```rust
use rwml::{Document, FieldContext};

let doc = Document::open(&std::fs::read("report.docx")?)?;

// Document-derived evaluation only (deterministic, no wall clock or OS user).
for field in doc.fields() {
    println!(
        "{:?} | instr={} | cached={} | computed={:?}",
        field.kind, field.instruction, field.result, field.computed_result
    );
}

// Supply external inputs explicitly to evaluate volatile/merge fields.
let ctx = FieldContext::new()
    .now("2026-06-22T09:30:00Z")
    .user_name("Alex Kim")
    .user_initials("AK")
    .merge_value("client-name", "Acme & Co")
    .include_text("clause.docx", "Standard terms.");

for field in doc.fields_with_context(&ctx) {
    println!("{} => {:?}", field.instruction, field.computed_result);
}
```

Key APIs:

- `Document::fields(&self) -> Vec<Field>` — fields in the main document story.
- `Document::fields_in_part(&self, part_name: &str) -> Result<Vec<Field>>` —
  fields in a specific `.docx` part (such as `word/header1.xml`,
  `word/footnotes.xml`, or `word/comments.xml`).
- `Document::fields_with_context(&self, context: &FieldContext) -> Vec<Field>` —
  fills `computed_result` for fields that depend on caller-supplied context
  without overriding results already computed from document semantics.

Each `Field` carries:

- `kind: FieldKind` — classified from the first instruction token
  (`Hyperlink`, `Page`, `Toc`, `Filename`, `MergeField`, `Ref`, `PageRef`,
  `NoteRef`, `TocEntry`, `Sequence`, `DocumentInfo(String)`, `Dynamic(String)`,
  `InsertedContent(String)`, `MailMerge(String)`, `ReferenceIndex(String)`,
  `Numbering(String)`, `DocumentStructure(String)`, `Display(String)`,
  `Action(String)`, `Compatibility(String)`, `Barcode(String)`,
  `FormField(String)`, or `Unknown(String)`).
- `instruction: String` — normalized field instruction text.
- `result: String` — cached visible display text stored in the document.
- `computed_result: Option<String>` — deterministic computed value when
  supported and unambiguous; `None` when cached text is preserved instead.

## Deterministic evaluation scope

### Evaluated from document semantics (`.docx`)

| Field family | Supported deterministic subset |
|---|---|
| References & notes | `REF` (including direct bookmark refs, paragraph/relative-context numbering, note-reference anchors), `NOTEREF` / `FTNREF`, `PAGEREF` (bounded structural page contexts), `PAGE` (trusted structural/rendered body contexts) |
| Structure & TOC | `SECTION`, `SECTIONPAGES`, `REVNUM`, `STYLEREF` (bounded structural/style-reference subset), `TC` (hidden marker), `TOC` (from document headings and matching `TC \f` entries) |
| Numbering & sequences | `SEQ` (source-order counters and heading-scoped resets), `AUTONUM`, `AUTONUMLGL`, `AUTONUMOUT`, `BIDIOUTLINE`, and bounded level-1 `LISTNUM` (`NumberDefault`/`LegalDefault` and bare `LISTNUM`) |
| Document properties | `DOCPROPERTY`, `DOCVARIABLE`, core/extended info aliases (`AUTHOR`, `TITLE`, `SUBJECT`, `KEYWORDS`, `COMMENTS`, `CATEGORY`, `LASTSAVEDBY`, `CREATEDATE`, `SAVEDATE`, `PRINTDATE`, `FILESIZE`, etc.) when present in the package |
| Expressions & control | `=` scalar and table formulas, `IF`, `COMPARE`, `QUOTE`, `SET`, `ASK` (with explicit default), `FILLIN` (with explicit default), `NEXT`, `NEXTIF`, `SKIPIF` |
| Legacy forms | `FORMTEXT`, `FORMCHECKBOX`, `FORMDROPDOWN` from `w:ffData` current/default state |
| Display, markers & actions | Bounded plain-text or hidden-output subsets of `SYMBOL`, `EQ`, `ADVANCE`, `RD`, `TA`, `XE`, `GOTOBUTTON`, `MACROBUTTON`, `PRINT` (never executes macros, navigation, or print side effects) |

### Evaluated only with `FieldContext`

`FieldContext` keeps evaluation deterministic by requiring callers to pass
external state explicitly:

| `FieldContext` setter | Fields enabled | Notes |
|---|---|---|
| `.now("yyyy-MM-ddTHH:mm:ss...")` | `DATE`, `TIME` with an explicit `\@` format picture | Pictureless `DATE`/`TIME` remain cached because they depend on locale defaults. |
| `.user_name(...)` | `USERNAME` without a literal override | — |
| `.user_initials(...)` | `USERINITIALS` without a literal override | — |
| `.user_address(...)` | `USERADDRESS` without a literal override | — |
| `.merge_value(name, value)` | `MERGEFIELD` (including `\b`, `\f`, and text-format switches) | Names fold case-insensitively like document properties (`Client Name`, `client-name`, `client_name` match). |
| `.include_text(source, text)` | `INCLUDETEXT` keyed by the first source operand | Never reads the filesystem or network. |

### Preserved as cached display text

Fields whose values depend on external applications, network/file access,
missing bookmarks, unsupported switches, or Word's pagination engine keep their
stored `Field::result` with `computed_result: None`:

- `INCLUDEPICTURE`, `LINK`, `EMBED`, `DATABASE`, `DDE`, `DDEAUTO`, `IMPORT`,
  `INCLUDE`, `AUTOTEXT`, `AUTOTEXTLIST`, and `INCLUDETEXT` without context;
- `ADDRESSBLOCK`, `GREETINGLINE`, `MERGEREC`, `MERGESEQ`, and `MERGEFIELD`
  without context;
- `BARCODE`, `DISPLAYBARCODE`, `MERGEBARCODE`;
- `PRIVATE`, `ADDIN`, `DATA`, `GLOSSARY`, `HTMLACTIVEX`;
- generated `BIBLIOGRAPHY`, `CITATION`, `INDEX`, `TOA` fields;
- layout-dependent `PAGE`/`PAGEREF`/`NUMPAGES`/`STYLEREF` cases outside the
  deterministic structural subset.

## Formula fields (`=`) and table formulas

### Scalar `=` expression evaluator

Supports arithmetic (`+`, `-`, `*`, `/`, right-associative `^`, unary `+/-`),
comparisons (`=`, `<>`, `<`, `<=`, `>`, `>=` returning `1` or `0`), numeric
literals, field/document bookmarks holding finite numbers, numeric picture
switches (`\#`), general number switches (`\* Arabic`, `ArabicDash`,
`alphabetic`, `ALPHABETIC`, `roman`, `ROMAN`, `Ordinal`, `CardText`, `OrdText`,
`Hex`, `DollarText`), and text-case switches (`\* Upper`, `Lower`, `Caps`,
`FirstCap`).

Supported formula functions (case-insensitive):

```text
ABS  AND  AVERAGE  COUNT  DEFINED  FALSE  IF  INT
MAX  MIN  MOD  NOT  OR  PRODUCT  ROUND  SIGN  SUM  TRUE
```

- `IF(cond, then_expr, else_expr)` short-circuits the unselected branch.
- `DEFINED(expr_or_bookmark)` evaluates to `1` if the bookmark exists or the
  expression computes cleanly, and `0` otherwise.
- `ROUND(value, digits)` accepts integer `digits` in `-12..=12`.
- Division by zero, `MOD` by zero, or non-finite intermediate values yield no
  computed result (cached text is preserved).

### Table formulas

Inside a `.docx` table cell (`w:tbl`), `=` fields can additionally address
other cells in the same table:

- **Directional arguments:** `LEFT`, `RIGHT`, `ABOVE`, `BELOW` (skipping
  `w:tblHeader` header rows in vertical scans).
- **Row/column tokens:** `R` (current row) and `C` (current column, refused
  when merged spans make column alignment ambiguous).
- **A1 cell and range references:** single cells such as `A1`, `B2` and ranges
  such as `A1:C3`. References are parsed as whole tokens (so `1E2` is `100`,
  not `1` followed by cell `E2`, and `2A1` is not treated as a cell reference).
- **Span safety:** When a table contains merged cells (`w:gridSpan > 1` or
  `w:vMerge`), formulas are evaluated only when every referenced row or
  directional scan stays within span-free rows; otherwise the formula keeps its
  cached result rather than misaligning columns.
- **Self-reference and chained formulas:** Self-references and cells containing
  unevaluated formulas are not substituted; previously computed cells in the
  same pass promote their computed value when unambiguous.

## Resource ceilings and budgets

All field and formula evaluators enforce fixed ceilings so hostile or deeply
nested instructions cannot cause stack overflow or quadratic runtime:

| Limit | Constant | Value | Accounting rule |
|---|---|---:|---|
| Parenthesis / `EQ` nesting depth | `MAX_FIELD_EXPRESSION_DEPTH` | **64** | Open parentheses in `=` expressions; nested layouts in `EQ`. |
| Formula character reads | `MAX_FORMULA_READS` | **1,048,576** (`1 << 20`) | Each character counts `1 + current_paren_depth` because nested table-formula resolution rescans inner levels. |
| Table cells read by one formula | `MAX_FORMULA_CELLS` | **1,048,576** (`1 << 20`) | Each row counts as `1` cell, and each cell counts `1 + cell_text_bytes / 64`, so long cell text is accounted proportionally to scan work. |
| Table cells read by all formulas in one document | `MAX_DOCUMENT_FORMULA_CELLS` | **16,777,216** (`1 << 24`) | Shared `FormulaCellBudget` across the document's stories. |

When any of these limits is exceeded, the table formula evaluator returns
`TableFormulaResult::Refused` (never falling back to the non-table scalar
evaluator, which could misread the expression), `Field::computed_result` stays
`None`, the stored cached text in `Field::result` is preserved, and the field
is counted under `UnsupportedFieldEvaluation`.

## `UnsupportedFieldEvaluation` and reason reporting

Whenever a document contains one or more fields whose values `rwml` did not
evaluate:

1. `DocumentReport::features.unsupported_field_kinds` lists counts per
   `FieldKind`.
2. `DocumentReport::features.unsupported_field_reasons` groups those counts by
   `FieldEvaluationReason`:
   - `UnknownField` — instruction class is outside rwml's known set.
   - `UnresolvedBookmark` — target bookmark or scope could not be resolved.
   - `UnsupportedSwitch` — instruction includes a switch that can alter output.
   - `NoComputedResult` — instruction syntax is recognized, but the document
     lacks a computable value or hit an evaluator bound (such as expression
     depth, read budget, table cell budget, or merged-cell span ambiguity).
3. `DocumentReport::warnings` includes
   `DocumentWarning::UnsupportedFieldEvaluation { count, field_kinds }`.
4. `RenderReport::warnings` includes
   `RenderWarning::UnsupportedFieldEvaluation { count, field_kinds }` when
   rendering to PDF (cached visible text is drawn).
5. On individual model runs (`Run::field_unsupported_reason`),
   `Option<FieldUnsupportedReason>` records `UnresolvedBookmark`,
   `UnsupportedSwitch`, or `NoComputedResult` when an imported field run
   remains cached.

`UnsupportedFieldEvaluation` is a **fidelity warning**, not a content-loss
error: the document's cached field text is still present in `text()`,
`to_markdown()`, `to_html()`, and PDF previews. To detect missing or damaged
document content, inspect `Document::content_warnings()` as described in
[Errors and warnings](errors-and-warnings.md).
