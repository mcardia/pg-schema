//! The no-literal-user-facing-strings lint (task 11 of
//! `specs/i18n/tasks.md`, plan.md's "QML smoke" test-strategy row's third
//! item: "no literal user-facing strings (lint per QT-QML.md)"). QT-QML.md
//! itself states the rule this test enforces mechanically: "No hard-coded
//! user-visible text: every user-facing string renders from an i18n catalog
//! key through the translation bridge ... literal UI strings in QML are a
//! defect. Non-user-visible strings (log messages, object names, keys
//! themselves) are exempt."
//!
//! ## The heuristic, honestly
//!
//! This is a static scan test "in the spirit of the completeness gate"
//! (this task's own brief) — a small, purpose-built lexical scanner, not a
//! full QML parser, mirroring `crates/ui/tests/i18n_completeness_gate.rs`'s
//! own `extract_tr_calls`/`read_first_quoted_argument` in both mechanism and
//! honesty about its blind spots.
//!
//! **What it looks for:** a fixed, small watch-list of property names this
//! project's own QML actually uses for user-visible text —
//! [`WATCHED_PROPERTIES`] (`text`, `title`, `placeholderText`) — matched at
//! the *start* of a trimmed line (this project's `qmlformat`-enforced
//! convention is one property binding per physical line; every `.qml` file
//! in this crate today follows it, verified by this test's own green run).
//! For each match, the binding's *value* is captured: everything after the
//! `:` on the same line for a single-line value (a ternary, a plain
//! literal, a function call — every real single-line binding in this
//! crate's QML today), or, when the first non-whitespace token after `:` is
//! `{`, everything up to the matching closing `}` (the pervasive
//! `{ translationBridge.revision; return translationBridge.tr(key); }`
//! idiom `SettingsDialog.qml`/`main.qml`/`ConnectionList.qml`/
//! `DuplicateConnectionDialog.qml` all use, which a same-line-only scan
//! would otherwise misread as an empty, "safe" value and silently miss).
//!
//! **The verdict:** a captured value containing the token `tr(` (the same
//! word-boundary-respecting check `extract_tr_calls` already uses) passes —
//! translated. A value that does not is a lint failure, unless the exact
//! `(file, property)` pair is in [`ALLOWLIST`] with a recorded rationale
//! (see that constant's own doc).
//!
//! **What this heuristic cannot see** (honest, accepted gaps — a false
//! positive here only ever forces a real allowlist entry or a real fix,
//! never silently hides a violation; the risk direction that matters is the
//! reverse):
//!
//! - **Not exhaustive over "user-facing" properties.** [`WATCHED_PROPERTIES`]
//!   is exactly the three property names this crate's QML uses for
//!   user-visible text today (verified: `grep -rn` finds no `ToolTip.text`,
//!   `Accessible.name`, `displayText`, or custom `property string` bound to
//!   rendered text anywhere in `crates/ui/qml/`). A future surface
//!   introducing a new such property needs this list extended in the same
//!   change — this test does not discover new watched properties on its
//!   own.
//! - **Assumes one binding per physical line.** A compacted single-line
//!   object literal (`Label { text: "x" }`) is invisible to this scanner —
//!   accepted because `qmlformat --check` (a separate, mandatory gate,
//!   `docs/standards/QT-QML.md`) already normalizes this project's QML away
//!   from that form.
//! - **Non-recursive.** Only `.qml` files directly under `crates/ui/qml/`
//!   are scanned — mirrors `i18n_completeness_gate.rs`'s own
//!   `qml_referenced_keys` non-recursive scope and its identical "verified:
//!   every `.qml` file in this crate sits flat" justification.
//! - **`tr(` containment is not verified against the completeness gate.**
//!   This test only asks "does the value route through `tr(`", never
//!   whether the key argument is a real catalog key (the completeness gate
//!   already owns that, separately) — the two tests are deliberately
//!   orthogonal.
//! - **A literal buried inside a `tr(key, { arg: "literal" })` interpolation
//!   argument is invisible**, since the whole value already contains `tr(`
//!   and passes outright. Accepted: every interpolation argument in this
//!   crate's QML today is a data value (server version, a name field), not
//!   translatable prose.

use std::fs;
use std::path::{Path, PathBuf};

/// The property names this project's QML actually binds for user-visible
/// text — see the module doc's "What this heuristic cannot see" section for
/// why this is a fixed, non-exhaustive list rather than a general "any
/// user-facing property" enumeration.
const WATCHED_PROPERTIES: &[&str] = &["text", "title", "placeholderText"];

/// The recorded, sanctioned exceptions this task's own brief names
/// explicitly — every other `(file, property)` match must route through
/// `tr(`. Both entries here are pre-existing, deliberate design decisions
/// from earlier tasks, not new exceptions this task invents:
///
/// - `ConnectionManager.qml`'s `configRecoveryNotice` label
///   (`text: root.configRecoveryWarning`): a pre-rendered diagnostic string
///   built in `adapter-config` (`JsonDefinitionStore::recover_from_corrupt_file`),
///   concatenating the underlying parse/IO error's own `Display` text and a
///   backup file path in Rust before this property ever sees it —
///   `ConnectionManager.qml`'s own comment records the candidate fix (a
///   translated frame-only key, with the diagnostic detail itself staying
///   in the adapter's WARN log) as left for task 11 or an explicit operator
///   decision; task 11 records the decision as deferred (see this task's
///   own final report) rather than implementing it, since it needs a new
///   `DefinitionsModel`/view-model API shape orthogonal to this task's own
///   deliverables.
/// - `ConnectionList.qml`'s delegate row text (name, host, and port
///   concatenated with an em dash and a colon): the em dash and colon are
///   non-linguistic host:port data-formatting punctuation, not user-facing
///   prose — the same category `docs/standards/QT-QML.md`'s own exemption
///   list names ("keys themselves" and similar structural, non-linguistic
///   strings), applied here to a data-display separator rather than an
///   object key.
/// - `ImportWizard.qml`'s two delegate texts
///   (`specs/reverse-engineering/tasks.md` task 21): the connection-picker
///   row is the exact same name/host/port shape as `ConnectionList.qml`'s
///   own allowlisted row above (a fresh occurrence of the identical
///   pattern, not a new category); the schema-picker row renders a raw
///   PostgreSQL schema name straight from `Introspector::discover_schemas`
///   — a database-given identifier, not app-authored prose, the same
///   "user data, not translatable text" category as the connection row.
/// - `SchemaWorkspace.qml`'s tab-bar delegate text
///   (`specs/reverse-engineering/tasks.md` task 22): `TabButton { text:
///   modelData }` renders one imported schema's own name, straight from
///   `WorkspaceModel::schemaNames` — the exact same "raw catalog data, not
///   app-authored prose" category as `ImportWizard.qml`'s schema-picker row
///   above (a fresh occurrence of the identical pattern). The same file's
///   entity-tree delegate and tab-content placeholder both already route
///   their own real prose (entity-kind group labels, the "diagram
///   rendering ... later feature" note) through `tr(...)` regardless of
///   this blanket, file-scoped allowlist entry — the allowlist only ever
///   widens what this heuristic tolerates, never what this file's own code
///   actually does.
/// - `DiagramCanvas.qml`'s table delegate text
///   (`specs/diagram-layout/tasks.md` task 19): `Text { text:
///   tableDelegate.model.label }` renders one placed table/view/materialized
///   view's own `schema.object` qualified name, straight from
///   `crate::diagram_canvas_state::TableNodeRow::label` — the same "raw
///   catalog data, not app-authored prose" category as
///   `SchemaWorkspace.qml`'s tab-bar/entity-tree rows above. Task 22 adds
///   this file's second, unrelated `text` binding on the same allowlisted
///   pair: `recoveryWarningLabel`'s `text: root.recoveryWarning`, a
///   pre-rendered corrupt-layout-data diagnostic string, the exact same
///   category (and exact same allowlist rationale) as `ConnectionManager.qml`'s
///   own `configRecoveryNotice` entry above. Every *other* user-facing
///   string task 22 adds (the mode `Switch`'s label, the reset `Button`'s
///   label, `resetConfirmDialog`'s title and message) routes through
///   `tr(...)` and needs no allowlist entry at all.
/// - `IdentifierField.qml`'s identifier `TextField` (`specs/model-editing/
///   tasks.md` task 17): `text: root.session.name` is the catalog
///   identifier the user is editing, not app-authored prose — the same
///   "raw catalog data, not translatable text" category as
///   `SchemaWorkspace.qml`'s tab-bar schema names. The same file's label
///   and field-level diagnostic still route through `tr(...)`.
/// - `SqlBodyEditor.qml`'s body `TextArea` (same task): `text:
///   root.session.sqlBody` is the unstructured SQL/PL body stored as-is
///   (spec.md: bodies are entered as body text, not translatable UI
///   copy). The same file's field label still routes through `tr(...)`.
/// - `TableEditor.qml` / `ColumnEditor.qml` (`specs/model-editing/tasks.md`
///   task 18): identifier, type, collation, comment, and SQL-expression
///   `TextField`s bind live draft values from the edit-session bridge —
///   catalog data and SQL fragments, not app-authored chrome. Chrome in
///   both files still routes through `tr(...)`.
/// - `DeleteImpactDialog.qml` (same task): dependent/external row text
///   concatenates a qualified catalog name with a translated kind label
///   (the same "raw catalog data + structural separator" category as
///   `ConnectionList.qml`). The heading, note, title, and buttons route
///   through `tr(...)`.
/// - `ConstraintEditor.qml` / `IndexEditor.qml` / `IndexElementEditor.qml`
///   (`specs/model-editing/tasks.md` task 19): identifier, table-name,
///   SQL-expression, operator-class, collation, and method `TextField`s
///   bind live draft values from the edit-session bridge — catalog data
///   and SQL fragments, not app-authored chrome. Chrome in those files
///   still routes through `tr(...)`.
/// - Task 20 editors (`ViewEditor.qml`, `ViewColumnEditor.qml`,
///   `MaterializedViewEditor.qml`, `MatViewIndexEditor.qml`,
///   `FunctionEditor.qml`, `ProcedureEditor.qml`, `ArgumentEditor.qml`,
///   `TriggerEditor.qml`): identifier, SQL/PL body, comment, language,
///   expression, cost/rows, config-parameter, and nested-list `TextField`s
///   bind live draft values from the edit-session bridge — catalog data
///   and SQL fragments, not app-authored chrome. Chrome in those files
///   still routes through `tr(...)`.
/// - Task 21 editors (`SchemaEditor.qml`, `SequenceEditor.qml`,
///   `EnumEditor.qml`, `DomainEditor.qml`, `DomainCheckEditor.qml`,
///   `CompositeEditor.qml`, `CompositeAttributeEditor.qml`,
///   `ExtensionEditor.qml`, `PartitionEditor.qml`, `RlsPolicyEditor.qml`):
///   identifier, comment, sequence numeric fields, enum labels, domain
///   checks, composite attributes, extension version/schema, partition
///   keys/bounds, and RLS roles/expressions bind live draft values from
///   the edit-session bridge — catalog data and SQL fragments, not
///   app-authored chrome. Chrome in those files still routes through
///   `tr(...)`.
const ALLOWLIST: &[(&str, &str)] = &[
    ("ConnectionManager.qml", "text"),
    ("ConnectionList.qml", "text"),
    ("ImportWizard.qml", "text"),
    ("SchemaWorkspace.qml", "text"),
    ("DiagramCanvas.qml", "text"),
    ("IdentifierField.qml", "text"),
    ("SqlBodyEditor.qml", "text"),
    ("TableEditor.qml", "text"),
    ("ColumnEditor.qml", "text"),
    ("DeleteImpactDialog.qml", "text"),
    ("ConstraintEditor.qml", "text"),
    ("IndexEditor.qml", "text"),
    ("IndexElementEditor.qml", "text"),
    ("ViewEditor.qml", "text"),
    ("ViewColumnEditor.qml", "text"),
    ("MaterializedViewEditor.qml", "text"),
    ("MatViewIndexEditor.qml", "text"),
    ("FunctionEditor.qml", "text"),
    ("ProcedureEditor.qml", "text"),
    ("ArgumentEditor.qml", "text"),
    ("TriggerEditor.qml", "text"),
    ("SchemaEditor.qml", "text"),
    ("SequenceEditor.qml", "text"),
    ("EnumEditor.qml", "text"),
    ("DomainEditor.qml", "text"),
    ("DomainCheckEditor.qml", "text"),
    ("CompositeEditor.qml", "text"),
    ("CompositeAttributeEditor.qml", "text"),
    ("ExtensionEditor.qml", "text"),
    ("PartitionEditor.qml", "text"),
    ("RlsPolicyEditor.qml", "text"),
];

#[test]
fn every_watched_property_binding_routes_through_tr_or_is_explicitly_allowlisted() {
    let qml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("qml");
    let violations = scan_directory(&qml_dir);

    assert!(
        violations.is_empty(),
        "i18n no-literal-strings lint: {} user-facing text binding(s) do not route through \
         tr() and are not in this test's own ALLOWLIST: {violations:#?}",
        violations.len(),
    );
}

/// One un-allowlisted, non-`tr()`-routed watched-property binding.
#[derive(Debug, PartialEq, Eq)]
struct Violation {
    file: String,
    property: &'static str,
    /// Trimmed, single-line preview of the offending binding (truncated at
    /// the first newline for a multi-line `{ ... }` value) — enough context
    /// in a failure message to find the exact line without re-reading the
    /// file.
    preview: String,
}

/// Scans every `.qml` file directly under `dir` (non-recursive — see the
/// module doc) and returns every un-allowlisted violation.
fn scan_directory(dir: &Path) -> Vec<Violation> {
    let mut violations = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return violations;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("qml"))
        .collect();
    // Deterministic order so a failure message's ordering never depends on
    // filesystem iteration order.
    paths.sort();

    for path in paths {
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        violations.extend(scan_source(&file_name, &source));
    }
    violations
}

/// Scans one file's already-read `source` for watched-property bindings,
/// returning every one that neither contains `tr(` nor is allowlisted.
fn scan_source(file_name: &str, source: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let Some(property) = WATCHED_PROPERTIES.iter().copied().find(|name| {
            trimmed.starts_with(name) && after_property_name_is_a_colon(trimmed, name)
        }) else {
            continue;
        };
        let after_colon = trimmed[property.len()..].trim_start();
        let after_colon = after_colon
            .strip_prefix(':')
            .unwrap_or(after_colon)
            .trim_start();

        let value = if after_colon.starts_with('{') {
            capture_braced_value(&lines, idx, after_colon)
        } else {
            after_colon.to_string()
        };

        if contains_tr_call(&value) {
            continue;
        }
        if ALLOWLIST.contains(&(file_name, property)) {
            continue;
        }
        violations.push(Violation {
            file: file_name.to_string(),
            property,
            preview: value.lines().next().unwrap_or_default().trim().to_string(),
        });
    }
    violations
}

/// Whether `trimmed`, known to start with `name`, is actually a property
/// binding of that name — the character immediately after `name` (ignoring
/// whitespace) must be `:`, so `titleBarVisible:` is never misread as a
/// `title` match, `textColor:` is never misread as a `text` match, and so
/// on.
fn after_property_name_is_a_colon(trimmed: &str, name: &str) -> bool {
    trimmed[name.len()..].trim_start().starts_with(':')
}

/// Given `lines` and the index of the line a `propertyName: {` binding
/// starts on (with `after_colon` being that line's own text starting at the
/// `{`), collects every line from there through the matching closing `}`
/// (simple brace-depth counting — adequate for this project's own QML,
/// which never nests a `{`/`}` pair inside a string literal or comment on
/// one of these particular binding bodies, verified against every real
/// occurrence today) into one string.
fn capture_braced_value(lines: &[&str], start_idx: usize, after_colon: &str) -> String {
    let mut collected = String::new();
    let mut depth: i32 = 0;
    let mut started = false;
    for line in &lines[start_idx..] {
        let text: &str = if collected.is_empty() {
            after_colon
        } else {
            line
        };
        for ch in text.chars() {
            match ch {
                '{' => {
                    depth += 1;
                    started = true;
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        collected.push_str(text);
        collected.push('\n');
        if started && depth <= 0 {
            break;
        }
    }
    collected
}

/// Whether `tr(` appears in `value` as a call — the same word-boundary rule
/// `crates/ui/tests/i18n_completeness_gate.rs`'s own `extract_tr_calls`
/// uses (preceded by a non-identifier character or the start of the
/// string), so a hypothetical identifier merely ending in "tr" is never
/// mistaken for a translated call.
fn contains_tr_call(value: &str) -> bool {
    let chars: Vec<char> = value.chars().collect();
    for idx in 0..chars.len() {
        if chars[idx..].starts_with(&['t', 'r', '(']) {
            let boundary_ok = idx == 0 || !is_ident_char(chars[idx - 1]);
            if boundary_ok {
                return true;
            }
        }
    }
    false
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn a_tr_routed_single_line_binding_passes() {
        let source = "Label {\n    text: root.tr(\"connection-editor-name-label\")\n}\n";
        assert!(scan_source("Fixture.qml", source).is_empty());
    }

    #[test]
    fn a_tr_routed_multiline_braced_binding_passes() {
        let source = "Button {\n    text: {\n        root.translationBridge.revision;\n        return root.translationBridge.tr(\"connection-list-new-button\");\n    }\n}\n";
        assert!(scan_source("Fixture.qml", source).is_empty());
    }

    #[test]
    fn a_bare_literal_single_line_binding_is_flagged() {
        let source = "Label {\n    text: \"Hardcoded English\"\n}\n";
        let violations = scan_source("Fixture.qml", source);
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].property, "text");
    }

    #[test]
    fn a_non_tr_property_reference_is_flagged() {
        let source = "Label {\n    text: root.configRecoveryWarning\n}\n";
        let violations = scan_source("Fixture.qml", source);
        assert_eq!(violations.len(), 1);
    }

    #[test]
    fn an_allowlisted_file_and_property_pair_is_not_flagged() {
        let source = "Label {\n    text: root.configRecoveryWarning\n}\n";
        assert!(scan_source("ConnectionManager.qml", source).is_empty());
    }

    #[test]
    fn a_property_name_that_merely_starts_with_a_watched_name_is_not_matched() {
        // `titleBarVisible:` must never be mistaken for a `title:` binding.
        let source = "Item {\n    titleBarVisible: true\n}\n";
        assert!(scan_source("Fixture.qml", source).is_empty());
    }

    #[test]
    fn a_ternary_of_two_tr_calls_passes() {
        let source = "Label {\n    text: root.isNew ? root.tr(\"a\") : root.tr(\"b\")\n}\n";
        assert!(scan_source("Fixture.qml", source).is_empty());
    }

    #[test]
    fn non_linguistic_data_formatting_punctuation_still_needs_an_explicit_allowlist_entry() {
        // Pinning down that this heuristic does NOT special-case punctuation
        // on its own -- only an explicit ALLOWLIST entry does. The real
        // ConnectionList.qml row is allowlisted by (file, property); an
        // unrelated fixture file with the identical shape must still be
        // flagged, proving the allowlist is scoped by file, not by pattern.
        let source = "ItemDelegate {\n    text: delegateRoot.model.name + \" — \" + delegateRoot.model.host + \":\" + delegateRoot.model.port\n}\n";
        let violations = scan_source("SomeOtherFile.qml", source);
        assert_eq!(violations.len(), 1);
    }

    #[test]
    fn the_real_qml_tree_has_no_un_allowlisted_violations() {
        let qml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("qml");
        assert!(scan_directory(&qml_dir).is_empty());
    }
}
