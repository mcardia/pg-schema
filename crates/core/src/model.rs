//! `model/` — the pure-Rust domain types for every PostgreSQL entity type
//! `docs/reference/model-files.md` defines (ADR-007's per-schema model
//! file), populated incrementally across `specs/reverse-engineering/`
//! tasks 2-5. Task 2 provided tables (including partitioning), columns,
//! and the three data-type kinds (enums, domains, composites). This task
//! (3) adds constraints ([`Constraint`], primary key/unique/foreign
//! key/check/exclusion) and indexes ([`Index`], including partial,
//! expression, and operator-class forms), wired into [`table::Table`]'s
//! `constraints`/`indexes` fields. Views/materialized
//! views/functions/procedures/triggers/sequences/extensions/RLS policies
//! (task 4) and the cross-reference graph (task 5) land in later
//! commits — [`table::Table`] therefore does not yet carry the
//! `triggers`, `rowSecurityEnabled`, `rowSecurityForced`, or
//! `rlsPolicies` fields model-files.md's Table shape ultimately defines;
//! those fields are added when task 4 lands. The per-schema model file's
//! own top-level aggregate (`formatVersion`, `id`, `name`, `comment`,
//! plus every entity-array field) is likewise not built here — it needs
//! entity types (views, functions, sequences, extensions, …) this task
//! does not own, so its assembly is deferred to whichever later task
//! first needs it.
//!
//! Every type below follows model-files.md's Modeling conventions.
//! `dataType` fields are PostgreSQL's own canonical type string, carried
//! verbatim ([`DataType`]). Every entity carries an opaque, app-assigned
//! merge identity ([`EntityId`]) whose *algorithm* belongs to
//! `specs/reverse-engineering/tasks.md` task 8, not this one — this
//! module only fixes that the field exists, is a non-blank string, and is
//! stable for the entity's lifetime. A pointer from one entity to another
//! crosses via the qualified-name [`Reference`] shape, never `id`
//! (Modeling conventions: References between entities).
//!
//! Serialization to the ADR-007 JSON shape is deliberately out of scope
//! here: field *names* and *shapes* mirror the document exactly, but
//! turning that into `Serialize`/`Deserialize` is an adapter concern
//! (`crates/adapter-fs`, `specs/project-save-load/`), matching this
//! codebase's existing split (`crates/adapter-config`'s
//! `JsonDefinitionStore` owns JSON for `crate::connection`'s domain types
//! the same way). Nothing in this module derives `Serialize`/
//! `Deserialize` — ADR-003's pure-core boundary.
//!
//! ## "Non-blank" means blank-after-trim, but the stored value is never
//! trimmed
//!
//! `crate::connection`'s newtypes (`ConnectionName`, `Host`, …) trim and
//! store the trimmed value, because those fields are typed by a human
//! into a UI form. Every string validated here (`EntityId`, `ObjectName`,
//! `DataType`, `Reference`'s qualified name) is instead sourced from — or
//! destined to round-trip byte-for-byte back into — the PostgreSQL
//! catalog: `format_type()` output, `attname`, `relname`, and so on.
//! PostgreSQL quoted identifiers can legally carry meaningful leading or
//! trailing whitespace (`CREATE TABLE " x " (...)` is a table legitimately
//! named `" x "`, distinct from one named `"x"`), so trimming and storing
//! the trimmed value would silently corrupt such an identifier on a
//! re-import/resave round trip. This module therefore checks blankness
//! the same way `non_empty` in `crate::connection::definition` does
//! (`str::trim().is_empty()`), so "non-blank" means the same thing
//! everywhere in this codebase, but always stores the original, untrimmed
//! value once a string clears that check (`identity.rs`'s
//! `preserves_surrounding_whitespace_verbatim_once_accepted` and its
//! siblings in `name.rs`/`data_type.rs`/`reference.rs` are the regression
//! guard). A whitespace-*only* identifier (`"   "`) is a different case
//! from a padded one: model-files.md's own non-blank mandate makes it
//! unrepresentable by this module regardless of trimming — a deliberate
//! consequence of honoring that mandate, not an oversight this module
//! could relax by trimming differently.
//!
//! ## Where this module's shape diverges from a literal field-for-field
//! reading of model-files.md, and why
//!
//! Two entities have a documented "mutually exclusive" or conditional
//! relationship among several JSON fields. Rather than modeling each JSON
//! field as its own `Option` and validating the relationship at
//! construction time — which would also push [`column::Column::new`] and
//! [`table::Table::new`] past `clippy::too_many_arguments`'s default
//! threshold — this module groups the related fields into a value type
//! that makes the illegal combination unrepresentable (ADR-003: "illegal
//! states unrepresentable"):
//!
//! - [`column::Column`]'s `defaultExpression`/`identityGeneration`/
//!   `generatedExpression` (documented "mutually exclusive ... PostgreSQL
//!   itself does not allow combining them") become one
//!   [`column::ColumnGenerationRule`] field.
//! - [`table::Table`]'s `partitionStrategy`/`partitionKey` pair becomes
//!   one `Option<`[`table::Partitioning`]`>`, and its
//!   `partitionOf`/`partitionBound`/`isDefaultPartition` triple becomes
//!   one `Option<`[`table::PartitionMembership`]`>` — see
//!   [`table`]'s module docs for why these two stay independent
//!   `Option`s rather than folding into one enum together: model-files.md's
//!   prose for `partitionStrategy` ("null for an unpartitioned table or a
//!   partition itself") appears to preclude PostgreSQL's own
//!   sub-partitioning feature, a defect this task found and is flagging
//!   rather than silently working around.
//!
//! In both cases every accessor a reader would expect from the document's
//! flat field list still exists (`Column::default_expression`,
//! `Table::partition_strategy`, …) with the exact same nullability the
//! document specifies — the grouping is an internal representation
//! choice a consumer of this module never has to know about, not a
//! deviation from the document's observable shape.
//!
//! [`constraint::Constraint`] applies the same "illegal states
//! unrepresentable" principle to its own `deferrable`/`initiallyDeferred`
//! pair ([`constraint::Deferrability`] — PostgreSQL itself rejects `NOT
//! DEFERRABLE INITIALLY DEFERRED` at DDL time) and, jointly with
//! [`index::Index`], to the "exactly one of column/expression"
//! constraint an index column entry and an exclusion element both carry
//! ([`column_or_expression::ColumnOrExpression`], shared by both rather
//! than duplicated). Unlike `Column`/`Table` above, `Constraint`'s
//! `kind`-dependent fields are **not** flattened onto one struct:
//! model-files.md documents `Constraint` as one shape whose fields beyond
//! `id`/`name`/`kind` genuinely differ *by key presence*, not by
//! nullability, so [`constraint::ConstraintKind`]'s enum-of-variants is
//! the literal shape, not an internal simplification of a flatter one —
//! see [`constraint::Constraint`]'s module docs, which also record a
//! genuine field-list gap this task found in model-files.md's
//! `foreignKey` kind (missing `notValid`, unlike `check`), flagged
//! rather than silently added.
//!
//! A catalog-surface fidelity audit (the documentation-amendment stage
//! between `specs/reverse-engineering/tasks.md` tasks 3 and 4) applied the
//! same principle twice more: [`column::IdentitySequence`] is folded into
//! [`column::ColumnGenerationRule::Identity`] rather than added as a
//! sibling `Option` on [`column::Column`] (`column.rs`'s module docs), and
//! [`operator_class::OperatorClass`] groups an operator class's bare name
//! with its PostgreSQL 13+ parameters — PostgreSQL's own grammar rejects
//! parameters without a preceding class name — shared by
//! [`index::IndexColumn`] and [`constraint::ExclusionElement`] rather than
//! duplicated (`operator_class.rs`'s module docs), mirroring
//! `ColumnOrExpression` above.

mod access_method;
mod column;
mod column_or_expression;
mod composite_type;
mod constraint;
mod data_type;
mod domain_type;
mod enum_type;
mod identity;
mod index;
mod name;
mod operator_class;
mod reference;
mod table;

pub use access_method::{AccessMethod, AccessMethodError};
pub use column::{Column, ColumnGenerationRule, IdentityGeneration, IdentitySequence};
pub use column_or_expression::ColumnOrExpression;
pub use composite_type::{CompositeAttribute, CompositeType};
pub use constraint::{
    CheckConstraintDetails, CheckConstraintDetailsError, Constraint, ConstraintKind, Deferrability,
    DeleteAction, ExclusionElement, MatchType, ReferentialAction,
};
pub use data_type::{DataType, DataTypeError};
pub use domain_type::{DomainCheckConstraint, DomainType};
pub use enum_type::EnumType;
pub use identity::{EntityId, IdentityError};
pub use index::{Index, IndexColumn, NullsOrder, SortOrder};
pub use name::{ObjectName, ObjectNameError};
pub use operator_class::OperatorClass;
pub use reference::{Reference, ReferenceError};
pub use table::{PartitionMembership, PartitionStrategy, Partitioning, Table};

/// Shared blank-check for every non-blank string field this module
/// validates: blank means "empty once surrounding whitespace is
/// trimmed," matching `crate::connection`'s vocabulary — see the module
/// docs above for why the *stored* value is nonetheless never trimmed.
fn is_blank(value: &str) -> bool {
    value.trim().is_empty()
}
