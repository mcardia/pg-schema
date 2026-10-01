//! `project` — the ADR-007 project-directory serialization domain: pure
//! functions that map the already-assembled domain model
//! (`crate::model::SchemaModel`, `crate::model::Extension`) and diagram
//! layout (`crate::layout::LayoutSnapshot`) to and from the canonical JSON
//! file set `docs/reference/model-files.md` fixes (a manifest, one model
//! file per database schema, and a layout file). The writer direction —
//! [`writer::write_project`] and everything it calls — is
//! `specs/project-save-load/tasks.md` task 4's. The reader direction's
//! first pass — per-file JSON Schema validation, [`reader::FileKind`]/
//! [`reader::validate_project_file`] — is task 6's (module docs on
//! [`reader`] itself). The reader's second pass — deserializing each
//! schema-valid file into real domain values, the cross-file/cross-array
//! semantic invariants Manifest: Invariants and Layout file: Invariants
//! name, and assembling the fully loaded project ([`semantic::LoadedProject`]/
//! [`semantic::load_project`]) — is task 7's (module docs on [`semantic`]
//! itself). Unknown-field round-trip ([`unknown_fields::UnknownFields`],
//! threaded through every DTO/read pair below) and version migration
//! ([`migration`], its own module docs) are task 8's, now built.
//! Dirty-state derivation ([`dirty::DirtyState`], its own module docs) is
//! task 9's: a pure comparison between a current
//! [`crate::workspace_state::WorkspaceState`] and the last one recorded
//! as saved — no file I/O, no wiring into the app's actual save/load
//! flow (that is task 12's).
//!
//! ## Why this crate now depends on `serde`/`serde_json`
//!
//! `crate::layout::store`'s own module docs, written before this task
//! existed, note that `LayoutSnapshot` "gains no `serde`/`serde_json`
//! dependency ... plain hand-validated Rust types only" — true of the
//! domain aggregate itself, and still true after this task: no type under
//! `crate::model` or `crate::layout` gains a `#[derive(Serialize)]`
//! anywhere. What changes is that `crate::project` itself, a new pure-core
//! module whose entire job is producing canonical JSON strings, needs a
//! JSON writer — reinventing one (string escaping, float formatting,
//! pretty-printing) would risk exactly the correctness bugs a well-tested
//! library exists to avoid (a `sourceCode`/`expression` field can contain
//! quotes, backslashes, and newlines verbatim, e.g. a stored-procedure
//! body or a regex-based `CHECK` expression — see model-files.md's own
//! worked examples). `serde_json` is already a pinned workspace dependency
//! (`crates/adapter-config` already depends on it, at the same version) —
//! this task reuses it rather than adding a new one. Neither `serde` nor
//! `serde_json` is Qt or tokio, so the ADR-003 pure-core guard
//! (`docs/standards/TESTING.md`: "zero Qt and zero tokio dependencies")
//! is unaffected.
//!
//! ## Domain types stay serde-free; only this module's own DTOs derive it
//!
//! Every JSON shape this module writes is its own private DTO struct
//! (`model_file`/`manifest`/`layout_file` below), built from `crate::model`
//! /`crate::layout` accessors by a pure mapping function — never a
//! `#[derive(Serialize)]` on a domain type itself. This mirrors
//! `crates/adapter-config`'s own established convention
//! (`ConnectionsFile`/`LanguageOverrideFile`: a dedicated file-shape DTO,
//! `#[serde(rename_all = "camelCase")]`, converted from the domain
//! aggregate by a `From` impl or a plain function) and keeps the
//! separation ADR-003/hexagonal architecture asks for: a domain type's
//! shape is dictated by the domain's own invariants (`crate::model::Column`'s
//! `ColumnGenerationRule` enum makes an illegal combination of
//! `defaultExpression`/`identityGeneration`/`generatedExpression`
//! unrepresentable, for instance), while a DTO's shape is dictated by the
//! JSON file format instead. Where a domain type's internal representation
//! and the flat JSON shape diverge, the domain type's own accessors already
//! project onto the flat, documented fields (column.rs's own module docs:
//! "the enum is an internal representation choice ... mapping it back to
//! the three literal JSON fields" — originally scoped to `adapter-fs`,
//! superseded by plan.md's decision to keep the writer in pure core); this
//! module calls exactly those accessors.
//!
//! ## Canonical serialization, concretely
//!
//! Every DTO struct's field declaration order is model-files.md's own
//! field-table order for that entity — `serde_json`'s struct serializer
//! streams fields in declaration order (never sorted, and independent of
//! any `serde_json::Value`/`Map` behavior), so declaration order alone
//! fixes stable key order without needing `serde_json`'s `preserve_order`
//! feature anywhere in this crate. `serde_json::to_string_pretty` is used
//! throughout — its default `PrettyFormatter` indents with two spaces,
//! matching every fenced JSON example in model-files.md and
//! `crates/adapter-config`'s own established convention. A `Constraint`'s
//! `kind`-dependent shape (model-files.md: "a JSON constraint object does
//! not carry, say, `referencedTable` unless `kind` is `"foreignKey"`") is
//! the one place a single Rust enum's variants map to genuinely different
//! JSON field sets; `model_file::ConstraintDto` is a small hand-written
//! `Serialize` impl that delegates to one of five per-`kind` structs
//! (module docs there) rather than an internally-tagged/`#[serde(flatten)]`
//! enum — deliberately, so key order is fixed by an ordinary derived
//! struct's field order in every case, with no reliance on serde's
//! flatten/tagging internals.
//!
//! `formatVersion` is stamped by this module alone, as the literal
//! constant `1` ([`FORMAT_VERSION`]) — never read from `SchemaModel`,
//! `Extension`, or `LayoutSnapshot`, none of which carry a version field
//! of their own (`crate::model::SchemaModel::format_version` already
//! documents why: "every `SchemaModel` this module can build is freshly
//! assembled from a live import, never loaded from a file"). Every file
//! this module writes carries the same constant.
//!
//! ## Deterministic array ordering
//!
//! Every array nested inside one schema's own model file (`columns`,
//! `constraints`, `indexes`, `triggers`, `rlsPolicies`, and the schema's
//! own `sequences`/`enumTypes`/`domainTypes`/`compositeTypes`/`tables`/
//! `views`/`materializedViews`/`functions`/`procedures`) is written in
//! exactly the order the input `SchemaModel`/`Table`/… gives it — never
//! resorted. model-files.md's Modeling conventions section is explicit
//! that some of these orders are themselves PostgreSQL-meaningful (column
//! `attnum` order, enum label order, partition-key order, foreign-key
//! column order) and must never be resorted; for the rest (e.g. a table's
//! own `constraints` array), the document is deliberately silent on any
//! ordering beyond determinism, and the order extraction/assembly already
//! produced (`specs/reverse-engineering/tasks.md`'s own tests: "declared
//! order must be preserved exactly, not merely counted") already satisfies
//! that — resorting here would only risk *breaking* an order that is
//! sometimes meaningful, for no benefit where it is not.
//!
//! The two arrays with no such input order to preserve — a manifest's
//! `schemas`/`extensions`, and a layout file's own `schemas` groups
//! (model-files.md: "the exact ordering key is the writer's own choice")
//! — are sorted by this module using each entry's own `name` (a schema's
//! or an extension's unqualified name), ordinary byte-wise `str` ordering.
//! `name` is chosen because every reader already has it in hand (both
//! arrays carry `name` right next to `id`) and it is what a human
//! skimming a diff or a directory listing recognizes fastest — an
//! arbitrary but stable, documented, and tested tie-break
//! (`writer::tests` below).
//!
//! ## The writer's input type, and why it does not take
//! `reverse_engineering::ImportOutcome` directly
//!
//! [`writer::ProjectWriteInput`] bundles `&[SchemaModel]`, `&[Extension]`,
//! and `&LayoutSnapshot` — not a borrowed `&ImportOutcome`, even though
//! that type already exposes `schemas()`/`extensions()` accessors shaped
//! almost identically. Coupling the writer to `reverse_engineering`'s own
//! outcome type would tie "saving a project" to "having just run an
//! import," which is already false today (a reload from disk, and later a
//! model-editing session, both need to save a model with no import in
//! sight) and would pull an unrelated bounded context's type into this
//! one's public API for no benefit `ImportOutcome`'s own two accessors
//! could not give just as well passed as plain slices. `ImportOutcome`
//! also carries `external_reference_notices()`, which this writer has no
//! use for.
//!
//! ## What this module deliberately does not do
//!
//! - **No file I/O.** Every function here is a pure `&T -> String`/`&T ->
//!   ProjectFileSet` mapping; nothing opens a file, creates a directory, or
//!   touches a path beyond computing the *string* a manifest's `path`
//!   field should read (`crates/adapter-fs`, task 10, turns
//!   [`writer::ProjectFileSet`] into files on disk via the atomic
//!   temp-plus-rename protocol).
//! - **No minimal-diff proof beyond what canonical serialization already
//!   gives for free.** Per-schema file granularity, layout isolation,
//!   byte-identical resave, and the no-connection-details invariant are
//!   `specs/project-save-load/tasks.md` task 5's own dedicated, separately
//!   tested concern (this task's own brief: "task 5 will add focused tests
//!   proving the minimal-diff properties specifically").
//! - **No reading beyond pass-1 schema validation, in `reader`.**
//!   [`reader::validate_project_file`] (task 6) only validates one raw
//!   file at a time against its own published schema — it never
//!   assembles a project, resolves a cross-file reference, or checks
//!   identity uniqueness. That is [`semantic`]'s job (task 7), not
//!   `reader`'s — see [`semantic`]'s own module docs for the full
//!   division of labor. Unknown-field round-trip ([`unknown_fields`]) and
//!   version migration ([`migration`]) are task 8's, both now built:
//!   `semantic::load_project` runs migration first, per file, then
//!   threads one `UnknownFields` accumulator through every DTO read.

mod dirty;
mod layout_file;
mod manifest;
mod migration;
mod model_file;
mod reader;
mod reference_dto;
mod semantic;
mod unknown_fields;
mod writer;

pub use dirty::DirtyState;
pub use manifest::{LAYOUT_FILE_PATH, UnsafeSchemaNameError};
pub use migration::{MigratedFile, MigrationReport};
pub use reader::{FileKind, ProjectFileReadError, validate_project_file};
pub(crate) use semantic::{
    AssembledProjectError, ProjectReferenceIndex, model_file_labels, reference_index,
    reference_target_present, validate_model,
};
pub use semantic::{LoadedProject, ProjectSemanticError, load_project, visit_entity_ids};
pub use unknown_fields::UnknownFields;
pub use writer::{ProjectFileSet, ProjectWriteInput, SchemaFile, write_project};

/// The only `formatVersion` value this module currently writes — stamped
/// onto every file kind (module docs above), never read from `SchemaModel`,
/// `Extension`, or `LayoutSnapshot`.
const FORMAT_VERSION: u32 = 1;

/// `manifest.json`'s fixed file name, directly under the project
/// directory's own root (model-files.md's Manifest "Location"). `pub`
/// for the identical reason [`LAYOUT_FILE_PATH`] is: the one source of
/// truth `crates/adapter-fs` (task 10) targets, rather than a second,
/// independently hardcoded `"manifest.json"` literal in that crate.
pub const MANIFEST_FILE_NAME: &str = "manifest.json";

/// Pretty-prints `value` as canonical JSON (two-space indentation, the
/// default `serde_json::ser::PrettyFormatter` — module docs above) with a
/// trailing newline, matching `crates/adapter-config`'s own established
/// convention for a text file's contents (`connections.rs`/
/// `language_override.rs`: "`to_string_pretty` never emits a trailing
/// newline; add one so the [file] is a well-formed text file").
///
/// `expect` here is the true-invariant case `docs/standards/logging-errors.md`
/// permits: every DTO this module builds is a plain tree of `String`,
/// `bool`, `i64`, finite `f64`, `Vec`, `Option`, and `BTreeMap<String,
/// String>` values with string-only map keys — none of `serde_json`'s
/// failure modes (a non-string map key, a `NaN`/infinite float) can arise
/// from how these DTOs are constructed.
pub(crate) fn canonical_json<T: serde::Serialize>(value: &T) -> String {
    let mut json = serde_json::to_string_pretty(value)
        .expect("a writer DTO built entirely from plain strings/numbers/bools/collections always serializes");
    json.push('\n');
    json
}
