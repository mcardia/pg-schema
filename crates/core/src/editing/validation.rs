//! Validation engine (`specs/model-editing/tasks.md` task 2): PostgreSQL
//! identifier rules, quoting support, and the reserved-word non-blocking
//! warning.
//!
//! This module is the identifier, uniqueness, and contradictory-
//! definition slices of the engine C4 names `ValidationEngine`. There
//! is no apply / commit pipeline.
//!
//! ## ObjectName is the name; this module does not invent a second grammar
//!
//! [`crate::model::ObjectName`] already stores the catalog name — the
//! string `pg_class.relname` / `pg_attribute.attname` hold, not the SQL
//! source form with surrounding quotes. Quoted identifiers that carry
//! spaces, leading digits, or reserved words are therefore already
//! representable as `ObjectName` (its own docs, and `crate::model`'s
//! "stored value is never trimmed" note). This function validates that
//! stored name against PostgreSQL identifier rules *with quoting
//! support*: a name that is not a valid unquoted identifier is still
//! accepted, because it can be emitted as a delimited identifier. The
//! only names that cannot be quoted are blank (same blank-after-trim
//! rule as `ObjectName`), a name containing NUL, and a name longer than
//! `NAMEDATALEN` − 1 bytes (63).
//!
//! Reserved words are accepted the same way — via quoting — and produce
//! a [`Severity::Warning`]. That warning is an editing-validation
//! concern; [`ObjectName::new`] is intentionally left unchanged.

use thiserror::Error;

mod contradictions;
mod field_path;
mod uniqueness;

pub use contradictions::validate_contradictory_definitions;
pub use field_path::FieldPath;
pub(in crate::editing) use uniqueness::input_argument_types;
pub use uniqueness::validate_name_uniqueness;

/// PostgreSQL `NAMEDATALEN` - 1: the maximum identifier length in bytes.
pub const MAX_IDENTIFIER_BYTES: usize = 63;

/// Diagnostic severity (C4 `Severity`). [`Self::Warning`] is the
/// reserved-word-via-quoting non-blocking signal; it does not fail
/// [`ValidationReport::is_valid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// Machine-readable validation outcome. `Display` is for logs only —
/// the UI maps each variant to an i18n key
/// (docs/standards/logging-errors.md).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DiagnosticKind {
    /// An affected SQL field needs rebinding that rename cannot perform.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// Empty, or only whitespace — the same blank-after-trim rule as
    /// [`crate::model::ObjectName`].
    #[error("identifier must not be blank")]
    IdentifierBlank,
    /// Quoted identifiers may contain any character except NUL.
    #[error("identifier must not contain a NUL byte")]
    IdentifierContainsNul,
    /// Longer than [`MAX_IDENTIFIER_BYTES`] bytes. `len` and `max` are
    /// the machine-readable parameters.
    #[error("identifier is {len} bytes; PostgreSQL identifiers are at most {max} bytes")]
    IdentifierTooLong { len: usize, max: usize },
    /// A reserved word used as an identifier. Accepted via quoting;
    /// severity is always [`Severity::Warning`].
    #[error("reserved word used as an identifier")]
    ReservedWord,
    /// The catalog name is already taken in the PostgreSQL namespace
    /// this entity belongs to. `name` is the colliding catalog name.
    #[error("name {name} is already used in this namespace")]
    DuplicateName { name: String },
    /// `serial` / `bigserial` / `smallserial` combined with a generated
    /// expression or identity. `data_type` is the catalog type string.
    #[error("serial type {data_type} cannot combine with generated or identity")]
    SerialAndGenerated { data_type: String },
    /// A foreign key `referencedTable` is not in the model and is not
    /// marked external.
    #[error("referenced table {qualified_name} is not in the model")]
    MissingReferencedTable { qualified_name: String },
    /// A foreign key `referencedColumns` entry is not on the target
    /// table. `qualified_name` is the referenced table.
    #[error("referenced column {column} is not on {qualified_name}")]
    MissingReferencedColumn {
        qualified_name: String,
        column: String,
    },
    /// A PK, unique, index, or FK names a column that is not on the
    /// parent table.
    #[error("column {column} is not on the parent table")]
    MissingParentColumn { column: String },
    /// An internal reference names a target the project does not hold, in
    /// the namespace its field fixes (`target_kind`: `schema`, `column`,
    /// `table`, `function` or `relation`). Raised by the commit-time reader
    /// gate for a reference other than a foreign key.
    #[error("internal {target_kind} reference {qualified_name} is not in the project")]
    MissingReference {
        qualified_name: String,
        target_kind: String,
    },
    /// The id is already held by another entity of the project; every entity
    /// has one project-wide identity.
    #[error("entity id {id} is already used by another entity")]
    DuplicateEntityId { id: String },
    /// A reference marked external names a target the project holds, and the
    /// project reader refuses that.
    #[error(
        "{target_kind} reference {qualified_name} is marked external but resolves in the project"
    )]
    ExternalReferenceResolves {
        qualified_name: String,
        target_kind: String,
    },
}

/// Field-level diagnostic (C4 `Diagnostic`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    field: Option<String>,
    severity: Severity,
    kind: DiagnosticKind,
}

impl Diagnostic {
    fn error(field: &str, kind: DiagnosticKind) -> Self {
        Self {
            field: Some(field.to_string()),
            severity: Severity::Error,
            kind,
        }
    }

    fn at(field: &FieldPath, kind: DiagnosticKind) -> Self {
        Self::error(&field.to_string(), kind)
    }

    pub fn field(&self) -> Option<&str> {
        self.field.as_deref()
    }

    pub fn severity(&self) -> Severity {
        self.severity
    }

    pub fn kind(&self) -> &DiagnosticKind {
        &self.kind
    }
}

/// Collection of field-level diagnostics (C4 `ValidationReport`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidationReport {
    diagnostics: Vec<Diagnostic>,
}

impl ValidationReport {
    fn push(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Combine reports. [`Self::is_valid`] is unchanged: still true
    /// exactly when no diagnostic is [`Severity::Error`].
    pub fn compose(parts: impl IntoIterator<Item = Self>) -> Self {
        let mut combined = Self::default();
        for mut part in parts {
            combined.diagnostics.append(&mut part.diagnostics);
        }
        combined
    }

    /// True when no diagnostic is [`Severity::Error`]. Warnings
    /// (reserved words) do not fail the report.
    pub fn is_valid(&self) -> bool {
        self.diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error)
    }
}

/// Validates `input` as a PostgreSQL identifier for `field`.
///
/// `input` is the catalog name [`crate::model::ObjectName`] stores —
/// not SQL source with surrounding quotes. Names that need quoting
/// (spaces, leading digits, reserved words) are accepted; reserved
/// words add a non-blocking warning on `field`.
pub fn validate_identifier(field: &str, input: &str) -> ValidationReport {
    if input.trim().is_empty() {
        return report(field, Severity::Error, DiagnosticKind::IdentifierBlank);
    }
    if input.contains('\0') {
        return report(
            field,
            Severity::Error,
            DiagnosticKind::IdentifierContainsNul,
        );
    }
    let len = input.len();
    if len > MAX_IDENTIFIER_BYTES {
        return report(
            field,
            Severity::Error,
            DiagnosticKind::IdentifierTooLong {
                len,
                max: MAX_IDENTIFIER_BYTES,
            },
        );
    }
    if is_reserved_word(input) {
        return report(field, Severity::Warning, DiagnosticKind::ReservedWord);
    }
    ValidationReport::default()
}

/// A report with one [`Severity::Error`] diagnostic that carries no field,
/// for a refusal whose cause lies outside the entity the draft carries (a
/// reference held by some other entity, so no field of the drafted entity
/// can be named).
pub(super) fn unanchored(kind: DiagnosticKind) -> ValidationReport {
    ValidationReport {
        diagnostics: vec![Diagnostic {
            field: None,
            severity: Severity::Error,
            kind,
        }],
    }
}

/// A report with one [`Severity::Error`] diagnostic anchored at `field`, a
/// field path the editor of the drafted entity already renders, built from a
/// location the commit computed (so a runtime string, not a [`FieldPath`]).
pub(super) fn anchored(field: String, kind: DiagnosticKind) -> ValidationReport {
    ValidationReport {
        diagnostics: vec![Diagnostic {
            field: Some(field),
            severity: Severity::Error,
            kind,
        }],
    }
}

pub(super) fn unsupported_rename(entity: String, field: String) -> ValidationReport {
    report(
        "name",
        Severity::Error,
        DiagnosticKind::UnsupportedRename { entity, field },
    )
}

fn report(field: &str, severity: Severity, kind: DiagnosticKind) -> ValidationReport {
    ValidationReport {
        diagnostics: vec![Diagnostic {
            field: Some(field.to_string()),
            severity,
            kind,
        }],
    }
}

/// PostgreSQL reserved keywords that cannot be used as identifiers
/// without quoting: `pg_get_keywords()` categories `R` (reserved) and
/// `T` (reserved, may still be a function or type name). Category `C`
/// (column-name keywords such as `between`) is omitted — those words
/// do not need quoting as table or column names. Sourced from
/// PostgreSQL 17; `system_user` is reserved from 16 onward and is
/// included so a name that needs quoting on a supported major is
/// always flagged.
const RESERVED_WORDS: &[&str] = &[
    "all",
    "analyse",
    "analyze",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "asymmetric",
    "authorization",
    "binary",
    "both",
    "case",
    "cast",
    "check",
    "collate",
    "collation",
    "column",
    "concurrently",
    "constraint",
    "create",
    "cross",
    "current_catalog",
    "current_date",
    "current_role",
    "current_schema",
    "current_time",
    "current_timestamp",
    "current_user",
    "default",
    "deferrable",
    "desc",
    "distinct",
    "do",
    "else",
    "end",
    "except",
    "false",
    "fetch",
    "for",
    "foreign",
    "freeze",
    "from",
    "full",
    "grant",
    "group",
    "having",
    "ilike",
    "in",
    "initially",
    "inner",
    "intersect",
    "into",
    "is",
    "isnull",
    "join",
    "lateral",
    "leading",
    "left",
    "like",
    "limit",
    "localtime",
    "localtimestamp",
    "natural",
    "not",
    "notnull",
    "null",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "outer",
    "overlaps",
    "placing",
    "primary",
    "references",
    "returning",
    "right",
    "select",
    "session_user",
    "similar",
    "some",
    "symmetric",
    "system_user",
    "table",
    "tablesample",
    "then",
    "to",
    "trailing",
    "true",
    "union",
    "unique",
    "user",
    "using",
    "variadic",
    "verbose",
    "when",
    "where",
    "window",
    "with",
];

fn is_reserved_word(name: &str) -> bool {
    RESERVED_WORDS
        .binary_search(&name.to_ascii_lowercase().as_str())
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ObjectName;

    const FIELD: &str = "name";

    fn kinds(report: &ValidationReport) -> Vec<&DiagnosticKind> {
        report.diagnostics().iter().map(Diagnostic::kind).collect()
    }

    #[test]
    fn accepts_a_plain_unquoted_identifier() {
        let report = validate_identifier(FIELD, "orders");
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn accepts_a_name_that_requires_quoting() {
        let report = validate_identifier(FIELD, "my table");
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn accepts_a_leading_digit_name_via_quoting() {
        let report = validate_identifier(FIELD, "123abc");
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn accepts_a_unicode_letter_identifier() {
        let report = validate_identifier(FIELD, "café");
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn rejects_a_blank_identifier_with_a_field_level_error() {
        let report = validate_identifier(FIELD, "");
        assert!(!report.is_valid());
        assert_eq!(report.diagnostics().len(), 1);
        let diagnostic = &report.diagnostics()[0];
        assert_eq!(diagnostic.field(), Some(FIELD));
        assert_eq!(diagnostic.severity(), Severity::Error);
        assert_eq!(diagnostic.kind(), &DiagnosticKind::IdentifierBlank);
    }

    #[test]
    fn rejects_a_whitespace_only_identifier_with_a_field_level_error() {
        let report = validate_identifier(FIELD, "   ");
        assert!(!report.is_valid());
        assert_eq!(kinds(&report), vec![&DiagnosticKind::IdentifierBlank]);
        assert_eq!(report.diagnostics()[0].field(), Some(FIELD));
        assert_eq!(report.diagnostics()[0].severity(), Severity::Error);
    }

    #[test]
    fn rejects_a_nul_byte_with_a_field_level_error() {
        let report = validate_identifier(FIELD, "ord\0ers");
        assert!(!report.is_valid());
        assert_eq!(kinds(&report), vec![&DiagnosticKind::IdentifierContainsNul]);
        assert_eq!(report.diagnostics()[0].field(), Some(FIELD));
        assert_eq!(report.diagnostics()[0].severity(), Severity::Error);
    }

    #[test]
    fn accepts_an_identifier_of_exactly_63_bytes() {
        let name = "a".repeat(MAX_IDENTIFIER_BYTES);
        let report = validate_identifier(FIELD, &name);
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn rejects_an_identifier_longer_than_63_bytes_with_a_field_level_error() {
        let name = "a".repeat(MAX_IDENTIFIER_BYTES + 1);
        let report = validate_identifier(FIELD, &name);
        assert!(!report.is_valid());
        assert_eq!(
            kinds(&report),
            vec![&DiagnosticKind::IdentifierTooLong {
                len: MAX_IDENTIFIER_BYTES + 1,
                max: MAX_IDENTIFIER_BYTES,
            }]
        );
        assert_eq!(report.diagnostics()[0].field(), Some(FIELD));
        assert_eq!(report.diagnostics()[0].severity(), Severity::Error);
    }

    #[test]
    fn rejects_a_utf8_identifier_whose_byte_length_exceeds_63() {
        // 32 × U+00E9 (`é`) is 64 bytes, 32 chars.
        let name = "é".repeat(32);
        assert_eq!(name.len(), MAX_IDENTIFIER_BYTES + 1);
        let report = validate_identifier(FIELD, &name);
        assert!(!report.is_valid());
        assert_eq!(
            kinds(&report),
            vec![&DiagnosticKind::IdentifierTooLong {
                len: MAX_IDENTIFIER_BYTES + 1,
                max: MAX_IDENTIFIER_BYTES,
            }]
        );
    }

    #[test]
    fn reserved_word_is_a_non_blocking_warning() {
        let report = validate_identifier(FIELD, "select");
        assert!(report.is_valid(), "a reserved word is accepted via quoting");
        assert_eq!(report.diagnostics().len(), 1);
        let diagnostic = &report.diagnostics()[0];
        assert_eq!(diagnostic.field(), Some(FIELD));
        assert_eq!(diagnostic.severity(), Severity::Warning);
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
    }

    #[test]
    fn reserved_word_warning_is_case_insensitive() {
        for input in ["SELECT", "Select", "user", "USER", "Table"] {
            let report = validate_identifier(FIELD, input);
            assert!(report.is_valid(), "{input}");
            assert_eq!(
                kinds(&report),
                vec![&DiagnosticKind::ReservedWord],
                "{input}"
            );
            assert_eq!(report.diagnostics()[0].severity(), Severity::Warning);
        }
    }

    #[test]
    fn reserved_type_func_keyword_is_also_a_warning() {
        let report = validate_identifier(FIELD, "join");
        assert!(report.is_valid());
        assert_eq!(kinds(&report), vec![&DiagnosticKind::ReservedWord]);
    }

    #[test]
    fn col_name_keyword_is_not_a_reserved_word_warning() {
        let report = validate_identifier(FIELD, "between");
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn object_name_still_accepts_a_reserved_word() {
        assert!(ObjectName::new("select").is_ok());
        let report = validate_identifier(FIELD, ObjectName::new("select").unwrap().as_str());
        assert!(report.is_valid());
        assert_eq!(kinds(&report), vec![&DiagnosticKind::ReservedWord]);
    }

    #[test]
    fn object_name_still_accepts_a_name_that_requires_quoting() {
        let name = ObjectName::new("my table").unwrap();
        let report = validate_identifier(FIELD, name.as_str());
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn reserved_word_table_is_sorted() {
        let mut sorted = RESERVED_WORDS.to_vec();
        sorted.sort_unstable();
        assert_eq!(RESERVED_WORDS, sorted.as_slice());
    }
}
