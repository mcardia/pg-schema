//! [`Constraint`]: `docs/reference/model-files.md`'s Constraint shape —
//! one shape with a `kind` discriminator; fields beyond `id`, `name`, and
//! `kind` depend on it, mirrored here as [`ConstraintKind`]'s enum
//! variants. Unlike [`super::ColumnGenerationRule`] or
//! [`super::Partitioning`]/[`super::PartitionMembership`] — which group
//! fields that coexist as flat, always-present JSON fields on one entity
//! — a discriminated-union enum is the literal, non-lossy mapping of the
//! document's own shape here: a JSON constraint object does not carry,
//! say, `referencedTable` unless `kind` is `"foreignKey"`, so there is no
//! flat field list to project onto and no separate accessor methods are
//! added beyond `kind()` — a caller matches on [`ConstraintKind`]
//! directly.
//!
//! ## Fidelity amendments: eight gaps found and closed against the live server
//!
//! This task's first pass flagged one field-list gap (`foreignKey` had no
//! `notValid`) rather than resolving it unilaterally, per the standing
//! policy of not silently diverging from `model-files.md`. A cascade
//! review of that pass (`tmp/cascade/re-task3-{findings,validation}.md`)
//! empirically confirmed that finding against a live PG 17 container and
//! found six more of the same class in the same two doc sections — all
//! legal PostgreSQL 14–17 states, all readable back from `pg_catalog`,
//! all silently dropped by the shape as first delivered. The operator
//! ruled all seven get fixed in this same stage rather than deferred
//! (the amendment protocol's cost is one docs-lint run; deferring means
//! `fixtures/acme.sql` — which exercises none of the seven, by design —
//! lets task 12's introspection get built against a knowingly lossy
//! shape). While closing item 7 below (index-column collation), an
//! eighth, symmetric gap surfaced — exclusion elements accept the same
//! per-element `COLLATE` override. It was flagged rather than folded in
//! silently, the operator authorized it in a follow-up round, and it
//! landed in this same stage rather than costing a second amendment to
//! the same section. Every item below was independently re-verified
//! against the live server before landing here, not merely copied from
//! the review:
//!
//! 1. **`foreignKey.notValid`** — the original finding. `ALTER TABLE ...
//!    ADD CONSTRAINT ... FOREIGN KEY (...) REFERENCES ... NOT VALID` is
//!    accepted even with an orphan row already present;
//!    `pg_constraint.convalidated` is documented as meaningful for
//!    foreign key and check constraints alike.
//! 2. **Deferrability on `primaryKey`/`unique`/`exclusion`**, not just
//!    `foreignKey`. All three accept `DEFERRABLE`/`INITIALLY DEFERRED`;
//!    `CHECK` rejects it outright (`ERROR: CHECK constraints cannot be
//!    marked DEFERRABLE`), confirmed live, so `check` does not get the
//!    pair. [`Deferrability`] (already defined below) is reused as-is —
//!    no type change, three more call sites.
//! 3. **Exclusion-element `operatorClass`/`sortOrder`/`nullsOrder`.** An
//!    exclusion constraint is backed by the same index machinery
//!    `CREATE INDEX` uses, so each element admits the identical
//!    per-element shape as [`super::IndexColumn`] — confirmed with
//!    `EXCLUDE USING btree (val text_pattern_ops DESC NULLS LAST WITH
//!    =)`, which round-trips through `pg_get_constraintdef` in full.
//!    [`ExclusionElement`] reuses [`super::SortOrder`]/
//!    [`super::NullsOrder`] rather than redefining them.
//! 4. **`INCLUDE` columns** on `primaryKey`, `unique`, and `exclusion`
//!    (plus [`super::Index`], handled in `index.rs`) — covering indexes
//!    (PG 11+), confirmed via `pg_index.indnatts > indnkeyatts` on a
//!    constraint's own backing index. This is the gap that falsified an
//!    earlier reading of "One object, one place"
//!    (`docs/reference/model-files.md`'s Modeling conventions): a
//!    constraint's backing index can carry `INCLUDE` columns the
//!    constraint's own fields, before this amendment, had no field to
//!    fold them into — dropped, not folded.
//! 5. **`unique.nullsNotDistinct`** (plus `Index.nullsNotDistinct`,
//!    `index.rs`) — PostgreSQL 15+ only, changes uniqueness *semantics*
//!    (multiple `NULL`s become a violation), confirmed via
//!    `pg_index.indnullsnotdistinct` on both a unique constraint's
//!    backing index and a standalone unique index. Noted in
//!    `model-files.md` as an ADR-008 version-compatibility-layer item so
//!    the PG 14 leg (`specs/reverse-engineering/tasks.md` task 9) does
//!    not rediscover it.
//! 6. **`check.noInherit`** — `CHECK ... NO INHERIT`, confirmed rendered
//!    by `pg_get_constraintdef` as `connoinherit`. `fixtures/acme.sql`'s
//!    `customers_credit_limit_cap` sits on the *other* side of this flag
//!    (`connoinherit = f`), so both states are already live in the
//!    reference database once this field exists to read them into.
//! 7. **Index-column collation** — `index.rs`, not this file; noted here
//!    because it was verified in the same pass.
//! 8. **Exclusion-element collation** — the item found while verifying
//!    item 7, not initially authorized, added here once it was. Same
//!    grammar slot as items 3/7: `EXCLUDE USING btree (val COLLATE
//!    "en_US.utf8" WITH =)` round-trips through `pg_get_constraintdef`.
//!    [`ExclusionElement::collation`] mirrors
//!    [`super::IndexColumn::collation`] exactly, making the `elements`
//!    entry fully symmetric with Index's `columns` entry plus `operator`
//!    — item 3's stated goal, now actually achieved rather than
//!    approximately achieved.
//!
//! Operator-class *parameters* (PG 13+, e.g. `tsvector_ops(siglen=100)`)
//! and index storage parameters/tablespace were checked, found real, and
//! explicitly scoped out to a later catalog-surface-fidelity audit rather
//! than added here.
//!
//! ## Follow-up: operator-class parameters, closed
//!
//! That later audit (the documentation-amendment stage between
//! `specs/reverse-engineering/tasks.md` tasks 3 and 4) closed the item
//! flagged above: [`ExclusionElement::operator_class`] is now backed by
//! [`super::OperatorClass`] instead of a bare `String`
//! (`operator_class.rs`'s module docs explain the grouping, shared
//! verbatim with [`super::IndexColumn`]) — confirmed live with `EXCLUDE
//! USING gist (title gist_trgm_ops(siglen=32) WITH =)`, which round-trips
//! through `pg_get_constraintdef` in full and reads back with `indclass`
//! resolving to the bare `gist_trgm_ops` name plus `{siglen=32}` in the
//! backing index's own `pg_attribute.attoptions`. The public accessor's
//! return type is unchanged, so this is additive from a caller's
//! perspective — only construction call sites that name an explicit
//! operator class need updating.

use super::{
    AccessMethod, ColumnOrExpression, EntityId, NullsOrder, ObjectName, OperatorClass, Reference,
    SortOrder, is_blank,
};
use std::collections::BTreeMap;
use thiserror::Error;

/// `ON DELETE` / `ON UPDATE` action for a foreign key (model-files.md:
/// `onDelete`, whose docs also cover `onUpdate` — "same value set"). A
/// closed set — every variant is always valid, so no runtime validation
/// applies to this field beyond the type system. Used as-is for
/// `onUpdate`, which can never carry the column-list refinement
/// [`DeleteAction`] adds for `onDelete` (module docs on [`DeleteAction`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferentialAction {
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

/// A foreign key's `ON DELETE` action (`onDelete`), plus the optional
/// column-list refinement PostgreSQL 15+ allows on `SET NULL`/`SET
/// DEFAULT` only (`ON DELETE SET NULL (col, ...)`,
/// `pg_constraint.confdelsetcols`) — never on `NO ACTION`/`RESTRICT`/
/// `CASCADE`, and never at all on `ON UPDATE`. A cascade review of the
/// documentation-amendment stage (between
/// `specs/reverse-engineering/tasks.md` tasks 3 and 4) found this gap:
/// confirmed live, `ON DELETE CASCADE (col)` and `ON UPDATE SET NULL
/// (col)` are both syntax errors (`ERROR: syntax error at or near "("`),
/// the same grammar-level-illegal shape `Deferrability` already models
/// for `deferrable`/`initiallyDeferred` — so the column list is folded
/// into exactly the two variants that accept it (ADR-003: illegal states
/// unrepresentable), rather than kept as an independent field that could
/// misrepresent, say, `NoAction` with a column list attached.
/// [`DeleteAction::action`]/[`DeleteAction::set_columns`] project back
/// onto model-files.md's flat `onDelete`/`onDeleteSetColumns` fields, the
/// same technique [`Deferrability`]'s own accessors use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteAction {
    NoAction,
    Restrict,
    Cascade,
    /// `SET NULL`, optionally narrowed to specific referencing columns
    /// (PostgreSQL 15+). `None` sets every referencing column — ordinary,
    /// pre-15 behavior; `pg_constraint.confdelsetcols` is SQL `NULL` in
    /// that case too, confirmed live against `fixtures/acme.sql`'s own
    /// `departments_head_fk` (a bare `ON DELETE SET NULL`).
    SetNull {
        columns: Option<Vec<String>>,
    },
    /// `SET DEFAULT`, same column-list refinement as `SetNull` — confirmed
    /// live, `ON DELETE SET DEFAULT (col)` populates `confdelsetcols`
    /// identically to `SET NULL (col)`.
    SetDefault {
        columns: Option<Vec<String>>,
    },
}

impl DeleteAction {
    /// Projects onto model-files.md's flat `onDelete` field.
    pub fn action(&self) -> ReferentialAction {
        match self {
            Self::NoAction => ReferentialAction::NoAction,
            Self::Restrict => ReferentialAction::Restrict,
            Self::Cascade => ReferentialAction::Cascade,
            Self::SetNull { .. } => ReferentialAction::SetNull,
            Self::SetDefault { .. } => ReferentialAction::SetDefault,
        }
    }

    /// Projects onto model-files.md's flat `onDeleteSetColumns` field —
    /// `None` when this isn't `SetNull`/`SetDefault`, or is but applies to
    /// every referencing column (module docs above).
    pub fn set_columns(&self) -> Option<&[String]> {
        match self {
            Self::SetNull { columns } | Self::SetDefault { columns } => columns.as_deref(),
            _ => None,
        }
    }
}

/// A foreign key's `MATCH` type (`matchType`). Same rationale as
/// [`ReferentialAction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchType {
    Simple,
    Full,
    Partial,
}

/// A foreign key's `DEFERRABLE`/`INITIALLY DEFERRED` pair
/// (`deferrable`/`initiallyDeferred`). PostgreSQL itself rejects `NOT
/// DEFERRABLE INITIALLY DEFERRED` at DDL time, so "initially deferred
/// while not deferrable" is not a state PostgreSQL can produce; grouping
/// the pair into an enum makes that illegal state unrepresentable here
/// too (ADR-003), matching the house pattern
/// ([`super::ColumnGenerationRule`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deferrability {
    NotDeferrable,
    Deferrable { initially_deferred: bool },
}

impl Deferrability {
    /// Projects onto model-files.md's flat `deferrable` field.
    pub fn deferrable(&self) -> bool {
        matches!(self, Self::Deferrable { .. })
    }

    /// Projects onto model-files.md's flat `initiallyDeferred` field —
    /// `false` (not absent) when not deferrable at all, matching that
    /// field's non-nullable `boolean` type.
    pub fn initially_deferred(&self) -> bool {
        matches!(
            self,
            Self::Deferrable {
                initially_deferred: true
            }
        )
    }
}

/// One element of an exclusion constraint's `elements` array: what it
/// targets (module docs: [`ColumnOrExpression`]), its operator class,
/// ordering, and collation override (module docs above, items 3 and 8 —
/// the identical per-element shape as [`super::IndexColumn`], reusing
/// [`SortOrder`]/[`NullsOrder`] rather than redefining them), plus its
/// operator. model-files.md does not mark `operator` non-blank (unlike
/// `using` on the owning [`ConstraintKind::Exclusion`]), so no validation
/// applies to it beyond the type itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExclusionElement {
    target: ColumnOrExpression,
    operator_class: Option<OperatorClass>,
    sort_order: Option<SortOrder>,
    nulls_order: Option<NullsOrder>,
    collation: Option<String>,
    operator: String,
}

impl ExclusionElement {
    pub fn new(
        target: ColumnOrExpression,
        operator_class: Option<OperatorClass>,
        sort_order: Option<SortOrder>,
        nulls_order: Option<NullsOrder>,
        collation: Option<String>,
        operator: impl Into<String>,
    ) -> Self {
        Self {
            target,
            operator_class,
            sort_order,
            nulls_order,
            collation,
            operator: operator.into(),
        }
    }

    pub fn target(&self) -> &ColumnOrExpression {
        &self.target
    }

    /// The bare operator class name (model-files.md's `operatorClass`).
    pub fn operator_class(&self) -> Option<&str> {
        self.operator_class.as_ref().map(OperatorClass::name)
    }

    /// The operator class's own PostgreSQL 13+ parameters
    /// (model-files.md's `operatorClassParameters`) — `null` when there
    /// is no explicit operator class, or the class takes no parameters
    /// (`operator_class.rs`'s module docs).
    pub fn operator_class_parameters(&self) -> Option<&BTreeMap<String, String>> {
        self.operator_class
            .as_ref()
            .map(OperatorClass::parameters)
            .filter(|parameters| !parameters.is_empty())
    }

    pub fn sort_order(&self) -> Option<SortOrder> {
        self.sort_order
    }

    pub fn nulls_order(&self) -> Option<NullsOrder> {
        self.nulls_order
    }

    /// The element's own `COLLATE` override (`EXCLUDE USING btree (val
    /// COLLATE "..." WITH =)`), independent of the underlying column's
    /// own collation — mirrors [`super::IndexColumn::collation`] exactly
    /// (module docs above, item 8).
    pub fn collation(&self) -> Option<&str> {
        self.collation.as_deref()
    }

    pub fn operator(&self) -> &str {
        &self.operator
    }
}

/// [`CheckConstraintDetails`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CheckConstraintDetailsError {
    /// The check expression was empty (or only whitespace).
    #[error("check constraint expression must not be blank")]
    BlankExpression,
}

/// A `CHECK` constraint's own fields (`expression`, `notValid`,
/// `noInherit`) — grouped into their own fallible-constructor type
/// because `expression` is the one [`ConstraintKind`] field
/// model-files.md marks "non-blank" (Constraint: check), unlike every
/// other raw expression/predicate string this module carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckConstraintDetails {
    expression: String,
    not_valid: bool,
    no_inherit: bool,
}

impl CheckConstraintDetails {
    /// Builds check-constraint details, rejecting a blank expression
    /// (`crate::model`'s docs: "non-blank" means blank-after-trim, but
    /// the stored value is never trimmed).
    pub fn new(
        expression: impl Into<String>,
        not_valid: bool,
        no_inherit: bool,
    ) -> Result<Self, CheckConstraintDetailsError> {
        let expression = expression.into();
        if is_blank(&expression) {
            Err(CheckConstraintDetailsError::BlankExpression)
        } else {
            Ok(Self {
                expression,
                not_valid,
                no_inherit,
            })
        }
    }

    /// The raw `CHECK` expression.
    pub fn expression(&self) -> &str {
        &self.expression
    }

    /// `NOT VALID` — the constraint is declared but not yet enforced
    /// against existing rows (ADR-009 hard case).
    pub fn not_valid(&self) -> bool {
        self.not_valid
    }

    /// `NO INHERIT` — the check is not propagated to child tables in an
    /// inheritance hierarchy (module docs above, item 6).
    pub fn no_inherit(&self) -> bool {
        self.no_inherit
    }
}

/// The `kind`-dependent fields of a [`Constraint`] (model-files.md:
/// Constraint) — see the module docs for why this is a discriminated
/// union rather than a flat struct with optional fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstraintKind {
    PrimaryKey {
        /// Column names, in constraint-declared order.
        columns: Vec<String>,
        /// `INCLUDE` payload columns (covering index, PG 11+; not part
        /// of the key), in declaration order. May be empty (module docs
        /// above, item 4).
        include: Vec<String>,
        deferrability: Deferrability,
    },
    Unique {
        /// Column names, in constraint-declared order.
        columns: Vec<String>,
        /// `INCLUDE` payload columns, same rationale as `PrimaryKey`
        /// above. May be empty.
        include: Vec<String>,
        /// `NULLS NOT DISTINCT` (module docs above, item 5). PostgreSQL
        /// 15+ only; `false` on PostgreSQL 14.
        nulls_not_distinct: bool,
        deferrability: Deferrability,
    },
    ForeignKey {
        /// Referencing columns, in order.
        columns: Vec<String>,
        /// The target table (Modeling conventions: References between
        /// entities).
        referenced_table: Reference,
        /// Referenced columns, same order as `columns`.
        referenced_columns: Vec<String>,
        /// `onDelete` plus its optional column-list refinement
        /// ([`DeleteAction`]'s module docs).
        on_delete: DeleteAction,
        on_update: ReferentialAction,
        match_type: MatchType,
        deferrability: Deferrability,
        /// `NOT VALID` (module docs above, item 1 — the original
        /// finding this task flagged and, in this same stage, fixed).
        not_valid: bool,
    },
    Check(CheckConstraintDetails),
    Exclusion {
        /// Index access method (`gist`, `btree`, …).
        using: AccessMethod,
        /// Exclusion elements, in declaration order.
        elements: Vec<ExclusionElement>,
        /// Partial-exclusion `WHERE` clause, or `None`.
        predicate: Option<String>,
        /// `INCLUDE` payload columns, same rationale as `PrimaryKey`
        /// above. May be empty.
        include: Vec<String>,
        deferrability: Deferrability,
    },
}

/// A PostgreSQL table constraint: `id`, `name`, and its `kind`-dependent
/// fields (module docs above). Every component is already valid on the
/// way in ([`CheckConstraintDetails::new`] is the one fallible piece, and
/// is already resolved by the time a [`ConstraintKind::Check`] value
/// exists), so construction here is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constraint {
    id: EntityId,
    name: ObjectName,
    kind: ConstraintKind,
}

impl Constraint {
    pub fn new(id: EntityId, name: ObjectName, kind: ConstraintKind) -> Self {
        Self { id, name, kind }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// The constraint's `kind`-dependent fields directly — see the
    /// module docs for why there is no flat-field projection here the
    /// way [`super::Column::default_expression`] or
    /// [`super::Table::partition_strategy`] provide.
    pub fn kind(&self) -> &ConstraintKind {
        &self.kind
    }
}

#[cfg(test)]
mod tests {
    use super::super::{AccessMethod, ColumnOrExpression, EntityId, ObjectName, Reference};
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    #[test]
    fn builds_a_primary_key_constraint_and_preserves_column_order() {
        let constraint = Constraint::new(
            id("con_pkey"),
            name("order_items_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["product_id".to_string(), "warehouse_id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::PrimaryKey {
                columns,
                include,
                deferrability,
            } => {
                assert_eq!(
                    columns,
                    &["product_id".to_string(), "warehouse_id".to_string()]
                );
                assert!(include.is_empty());
                assert!(!deferrability.deferrable());
            }
            _ => panic!("expected PrimaryKey"),
        }
    }

    #[test]
    fn builds_a_primary_key_constraint_with_include_columns_and_preserves_their_order() {
        // PRIMARY KEY (id) INCLUDE (extra, more) — confirmed live: PG 17
        // accepts INCLUDE on a primary key constraint, readback via
        // pg_index.indnatts > indnkeyatts.
        let constraint = Constraint::new(
            id("con_pkey_incl"),
            name("probe_incl_pk"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec!["extra".to_string(), "more".to_string()],
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::PrimaryKey { include, .. } => {
                assert_eq!(
                    include,
                    &["extra".to_string(), "more".to_string()],
                    "INCLUDE column order must be preserved exactly, not merely counted"
                );
            }
            _ => panic!("expected PrimaryKey"),
        }
    }

    #[test]
    fn builds_a_deferrable_primary_key_constraint() {
        // PRIMARY KEY (id) DEFERRABLE INITIALLY DEFERRED — confirmed
        // live: PG 17 accepts deferrability on a primary key constraint,
        // not just foreign keys.
        let constraint = Constraint::new(
            id("con_pkey_defer"),
            name("probe_defer_pk"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::Deferrable {
                    initially_deferred: true,
                },
            },
        );

        match constraint.kind() {
            ConstraintKind::PrimaryKey { deferrability, .. } => {
                assert!(deferrability.deferrable());
                assert!(deferrability.initially_deferred());
            }
            _ => panic!("expected PrimaryKey"),
        }
    }

    #[test]
    fn builds_a_unique_constraint() {
        let constraint = Constraint::new(
            id("con_unique"),
            name("employees_email_key"),
            ConstraintKind::Unique {
                columns: vec!["email".to_string()],
                include: vec![],
                nulls_not_distinct: false,
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::Unique {
                columns,
                include,
                nulls_not_distinct,
                deferrability,
            } => {
                assert_eq!(columns, &["email".to_string()]);
                assert!(include.is_empty());
                assert!(!nulls_not_distinct);
                assert!(!deferrability.deferrable());
            }
            _ => panic!("expected Unique"),
        }
    }

    #[test]
    fn builds_a_unique_constraint_with_include_columns_and_preserves_their_order() {
        let constraint = Constraint::new(
            id("con_unique_incl"),
            name("probe_incl_u"),
            ConstraintKind::Unique {
                columns: vec!["val".to_string()],
                include: vec!["extra".to_string(), "more".to_string()],
                nulls_not_distinct: false,
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::Unique { include, .. } => {
                assert_eq!(
                    include,
                    &["extra".to_string(), "more".to_string()],
                    "INCLUDE column order must be preserved exactly, not merely counted"
                );
            }
            _ => panic!("expected Unique"),
        }
    }

    #[test]
    fn builds_a_unique_constraint_with_nulls_not_distinct() {
        // UNIQUE NULLS NOT DISTINCT (val) — PG 15+, confirmed live via
        // pg_index.indnullsnotdistinct on the backing index.
        let constraint = Constraint::new(
            id("con_unique_nnd"),
            name("probe_nnd_u"),
            ConstraintKind::Unique {
                columns: vec!["val".to_string()],
                include: vec![],
                nulls_not_distinct: true,
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::Unique {
                nulls_not_distinct, ..
            } => assert!(nulls_not_distinct),
            _ => panic!("expected Unique"),
        }
    }

    #[test]
    fn builds_a_deferrable_unique_constraint() {
        let constraint = Constraint::new(
            id("con_unique_defer"),
            name("probe_defer_uniq"),
            ConstraintKind::Unique {
                columns: vec!["val".to_string()],
                include: vec![],
                nulls_not_distinct: false,
                deferrability: Deferrability::Deferrable {
                    initially_deferred: false,
                },
            },
        );

        match constraint.kind() {
            ConstraintKind::Unique { deferrability, .. } => {
                assert!(deferrability.deferrable());
                assert!(!deferrability.initially_deferred());
            }
            _ => panic!("expected Unique"),
        }
    }

    #[test]
    fn builds_a_foreign_key_constraint() {
        // fixtures/acme.sql's own departments_head_fk: a bare `ON DELETE
        // SET NULL` (no column list) — confirmed live,
        // pg_constraint.confdelsetcols is SQL NULL for it.
        let constraint = Constraint::new(
            id("con_fk"),
            name("departments_head_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["head_id".to_string()],
                referenced_table: Reference::new("hr.employees", false).unwrap(),
                referenced_columns: vec!["employee_id".to_string()],
                on_delete: DeleteAction::SetNull { columns: None },
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );

        match constraint.kind() {
            ConstraintKind::ForeignKey {
                columns,
                referenced_table,
                referenced_columns,
                on_delete,
                on_update,
                match_type,
                deferrability,
                not_valid,
            } => {
                assert_eq!(columns, &["head_id".to_string()]);
                assert_eq!(referenced_table.qualified_name(), "hr.employees");
                assert_eq!(referenced_columns, &["employee_id".to_string()]);
                assert_eq!(on_delete.action(), ReferentialAction::SetNull);
                assert_eq!(on_delete.set_columns(), None);
                assert_eq!(*on_update, ReferentialAction::NoAction);
                assert_eq!(*match_type, MatchType::Simple);
                assert!(!deferrability.deferrable());
                assert!(!deferrability.initially_deferred());
                assert!(!not_valid);
            }
            _ => panic!("expected ForeignKey"),
        }
    }

    #[test]
    fn builds_a_foreign_key_with_a_set_null_column_list() {
        // FOREIGN KEY (x, y) REFERENCES parent(a, b) ON DELETE SET NULL
        // (y) — confirmed live: pg_constraint.confdelsetcols = {2},
        // narrower than the full `columns` list; a naive round trip
        // assuming plain SET NULL would widen the action to every
        // referencing column instead of just `y`.
        let constraint = Constraint::new(
            id("con_fk_setnull_cols"),
            name("probe_setnull_cols_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["x".to_string(), "y".to_string()],
                referenced_table: Reference::new("probe.parent", false).unwrap(),
                referenced_columns: vec!["a".to_string(), "b".to_string()],
                on_delete: DeleteAction::SetNull {
                    columns: Some(vec!["y".to_string()]),
                },
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );

        match constraint.kind() {
            ConstraintKind::ForeignKey { on_delete, .. } => {
                assert_eq!(on_delete.action(), ReferentialAction::SetNull);
                assert_eq!(on_delete.set_columns(), Some(&["y".to_string()][..]));
            }
            _ => panic!("expected ForeignKey"),
        }
    }

    #[test]
    fn builds_a_foreign_key_with_a_set_default_column_list() {
        // ON DELETE SET DEFAULT (y) — confirmed live: the same
        // confdelsetcols mechanism as SET NULL's column list.
        let action = DeleteAction::SetDefault {
            columns: Some(vec!["y".to_string()]),
        };

        assert_eq!(action.action(), ReferentialAction::SetDefault);
        assert_eq!(action.set_columns(), Some(&["y".to_string()][..]));
    }

    #[test]
    fn a_delete_action_without_set_null_or_set_default_carries_no_set_columns() {
        assert_eq!(DeleteAction::NoAction.set_columns(), None);
        assert_eq!(DeleteAction::Restrict.set_columns(), None);
        assert_eq!(DeleteAction::Cascade.set_columns(), None);
    }

    #[test]
    fn builds_a_not_valid_foreign_key_constraint() {
        // ALTER TABLE ... ADD CONSTRAINT ... FOREIGN KEY (...) REFERENCES
        // ... NOT VALID — confirmed live, accepted even with an orphan
        // row already present; pg_constraint.convalidated = f.
        let constraint = Constraint::new(
            id("con_fk_notvalid"),
            name("probe_child_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["parent_id".to_string()],
                referenced_table: Reference::new("public.probe_parent", false).unwrap(),
                referenced_columns: vec!["id".to_string()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: true,
            },
        );

        match constraint.kind() {
            ConstraintKind::ForeignKey { not_valid, .. } => assert!(not_valid),
            _ => panic!("expected ForeignKey"),
        }
    }

    #[test]
    fn a_composite_foreign_key_preserves_column_order_on_both_sides() {
        // fixtures/acme.sql: order_items references orders' composite
        // partition key (order_id, order_date) — a two-column FK where
        // order is meaningful on both `columns` and `referencedColumns`
        // (same order, model-files.md), not merely their set of names.
        let constraint = Constraint::new(
            id("con_fk_composite"),
            name("order_items_order_id_order_date_fkey"),
            ConstraintKind::ForeignKey {
                columns: vec!["order_id".to_string(), "order_date".to_string()],
                referenced_table: Reference::new("sales.orders", false).unwrap(),
                referenced_columns: vec!["order_id".to_string(), "order_date".to_string()],
                on_delete: DeleteAction::Cascade,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );

        match constraint.kind() {
            ConstraintKind::ForeignKey {
                columns,
                referenced_columns,
                ..
            } => {
                assert_eq!(columns, &["order_id".to_string(), "order_date".to_string()]);
                assert_eq!(
                    referenced_columns,
                    &["order_id".to_string(), "order_date".to_string()]
                );
            }
            _ => panic!("expected ForeignKey"),
        }
    }

    #[test]
    fn a_deferrable_foreign_key_can_be_initially_deferred() {
        let deferrability = Deferrability::Deferrable {
            initially_deferred: true,
        };

        assert!(deferrability.deferrable());
        assert!(deferrability.initially_deferred());
    }

    #[test]
    fn a_deferrable_foreign_key_need_not_be_initially_deferred() {
        let deferrability = Deferrability::Deferrable {
            initially_deferred: false,
        };

        assert!(deferrability.deferrable());
        assert!(!deferrability.initially_deferred());
    }

    #[test]
    fn builds_a_check_constraint() {
        let details = CheckConstraintDetails::new("credit_limit <= 1000000", true, false).unwrap();
        let constraint = Constraint::new(
            id("con_check"),
            name("customers_credit_limit_cap"),
            ConstraintKind::Check(details),
        );

        match constraint.kind() {
            ConstraintKind::Check(details) => {
                assert_eq!(details.expression(), "credit_limit <= 1000000");
                assert!(details.not_valid());
                assert!(!details.no_inherit());
            }
            _ => panic!("expected Check"),
        }
    }

    #[test]
    fn builds_a_check_constraint_with_no_inherit() {
        // CHECK (val > 0) NO INHERIT — confirmed live via
        // pg_constraint.connoinherit; fixtures/acme.sql's own
        // customers_credit_limit_cap sits on the *other* side of this
        // flag (connoinherit = f), so both states are live in the
        // reference database.
        let details = CheckConstraintDetails::new("val > 0", false, true).unwrap();
        let constraint = Constraint::new(
            id("con_check_noinherit"),
            name("probe_noinherit_c"),
            ConstraintKind::Check(details),
        );

        match constraint.kind() {
            ConstraintKind::Check(details) => assert!(details.no_inherit()),
            _ => panic!("expected Check"),
        }
    }

    #[test]
    fn rejects_a_blank_check_expression() {
        assert_eq!(
            CheckConstraintDetails::new("", false, false),
            Err(CheckConstraintDetailsError::BlankExpression)
        );
    }

    #[test]
    fn rejects_a_whitespace_only_check_expression() {
        assert_eq!(
            CheckConstraintDetails::new("   ", false, false),
            Err(CheckConstraintDetailsError::BlankExpression)
        );
    }

    #[test]
    fn preserves_surrounding_whitespace_in_a_check_expression_verbatim_once_accepted() {
        let details = CheckConstraintDetails::new("  VALUE > 0  ", false, false).unwrap();
        assert_eq!(details.expression(), "  VALUE > 0  ");
    }

    #[test]
    fn builds_an_exclusion_constraint_and_preserves_element_order() {
        let constraint = Constraint::new(
            id("con_excl"),
            name("promotions_product_id_during_excl"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![
                    ExclusionElement::new(
                        ColumnOrExpression::Column("product_id".to_string()),
                        None,
                        None,
                        None,
                        None,
                        "=",
                    ),
                    ExclusionElement::new(
                        ColumnOrExpression::Column("during".to_string()),
                        None,
                        None,
                        None,
                        None,
                        "&&",
                    ),
                ],
                predicate: None,
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::Exclusion {
                using,
                elements,
                predicate,
                include,
                deferrability,
            } => {
                assert_eq!(using.as_str(), "gist");
                assert_eq!(predicate, &None);
                assert!(include.is_empty());
                assert!(!deferrability.deferrable());
                let operators: Vec<&str> =
                    elements.iter().map(ExclusionElement::operator).collect();
                assert_eq!(
                    operators,
                    ["=", "&&"],
                    "exclusion element order must be preserved exactly, not merely counted"
                );
                assert_eq!(elements[0].target().column(), Some("product_id"));
                assert_eq!(elements[1].target().column(), Some("during"));
            }
            _ => panic!("expected Exclusion"),
        }
    }

    #[test]
    fn builds_an_exclusion_element_with_an_operator_class_and_explicit_ordering() {
        // EXCLUDE USING btree (val text_pattern_ops DESC NULLS LAST WITH
        // =) — confirmed live: round-trips through pg_get_constraintdef
        // in full (the probe stage 1's own review missed: DESC's default
        // NULLS FIRST would have been silently elided, masking the gap).
        let element = ExclusionElement::new(
            ColumnOrExpression::Column("val".to_string()),
            Some(OperatorClass::new("text_pattern_ops", BTreeMap::new())),
            Some(SortOrder::Desc),
            Some(NullsOrder::Last),
            None,
            "=",
        );

        assert_eq!(element.operator_class(), Some("text_pattern_ops"));
        assert_eq!(element.operator_class_parameters(), None);
        assert_eq!(element.sort_order(), Some(SortOrder::Desc));
        assert_eq!(element.nulls_order(), Some(NullsOrder::Last));
        assert_eq!(element.operator(), "=");
    }

    #[test]
    fn builds_an_exclusion_element_with_operator_class_parameters() {
        // EXCLUDE USING gist (title gist_trgm_ops(siglen=32) WITH =) —
        // confirmed live: round-trips through pg_get_constraintdef in
        // full; indclass resolves to the bare class name, {siglen=32}
        // lives in the backing index's own pg_attribute.attoptions.
        let mut parameters = BTreeMap::new();
        parameters.insert("siglen".to_string(), "32".to_string());
        let element = ExclusionElement::new(
            ColumnOrExpression::Column("title".to_string()),
            Some(OperatorClass::new("gist_trgm_ops", parameters)),
            None,
            None,
            None,
            "=",
        );

        assert_eq!(element.operator_class(), Some("gist_trgm_ops"));
        assert_eq!(
            element
                .operator_class_parameters()
                .and_then(|p| p.get("siglen")),
            Some(&"32".to_string())
        );
    }

    #[test]
    fn builds_an_exclusion_element_with_a_collation_override() {
        // EXCLUDE USING btree (val COLLATE "en_US.utf8" WITH =) —
        // confirmed live: the same per-element COLLATE grammar slot
        // Index's own columns entry has (module docs above, item 8),
        // independent of the underlying column's own collation.
        let element = ExclusionElement::new(
            ColumnOrExpression::Column("val".to_string()),
            None,
            None,
            None,
            Some("en_US.utf8".to_string()),
            "=",
        );

        assert_eq!(element.collation(), Some("en_US.utf8"));
    }

    #[test]
    fn an_exclusion_element_without_an_operator_class_or_ordering_carries_none() {
        let element = ExclusionElement::new(
            ColumnOrExpression::Column("product_id".to_string()),
            None,
            None,
            None,
            None,
            "=",
        );

        assert_eq!(element.operator_class(), None);
        assert_eq!(element.operator_class_parameters(), None);
        assert_eq!(element.sort_order(), None);
        assert_eq!(element.nulls_order(), None);
        assert_eq!(element.collation(), None);
    }

    #[test]
    fn builds_an_exclusion_constraint_with_include_columns_and_preserves_their_order() {
        // EXCLUDE USING gist (dur WITH &&) INCLUDE (extra, more) —
        // confirmed live: legal on an exclusion constraint too, not just
        // primaryKey/unique.
        let constraint = Constraint::new(
            id("con_excl_incl"),
            name("probe_incl_excl_x"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column("dur".to_string()),
                    None,
                    None,
                    None,
                    None,
                    "&&",
                )],
                predicate: None,
                include: vec!["extra".to_string(), "more".to_string()],
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::Exclusion { include, .. } => {
                assert_eq!(
                    include,
                    &["extra".to_string(), "more".to_string()],
                    "INCLUDE column order must be preserved exactly, not merely counted"
                );
            }
            _ => panic!("expected Exclusion"),
        }
    }

    #[test]
    fn builds_a_deferrable_exclusion_constraint() {
        // EXCLUDE USING gist (val WITH =) DEFERRABLE INITIALLY DEFERRED —
        // confirmed live: exclusion constraints are deferrable too, not
        // just primaryKey/unique/foreignKey.
        let constraint = Constraint::new(
            id("con_excl_defer"),
            name("probe_excl_x"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column("val".to_string()),
                    None,
                    None,
                    None,
                    None,
                    "=",
                )],
                predicate: None,
                include: vec![],
                deferrability: Deferrability::Deferrable {
                    initially_deferred: true,
                },
            },
        );

        match constraint.kind() {
            ConstraintKind::Exclusion { deferrability, .. } => {
                assert!(deferrability.deferrable());
                assert!(deferrability.initially_deferred());
            }
            _ => panic!("expected Exclusion"),
        }
    }

    #[test]
    fn an_exclusion_constraint_can_carry_a_partial_predicate() {
        let constraint = Constraint::new(
            id("con_excl_partial"),
            name("promo_excl"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Expression("circle(pos, radius)".to_string()),
                    None,
                    None,
                    None,
                    None,
                    "&&",
                )],
                predicate: Some("active".to_string()),
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );

        match constraint.kind() {
            ConstraintKind::Exclusion { predicate, .. } => {
                assert_eq!(predicate.as_deref(), Some("active"));
            }
            _ => panic!("expected Exclusion"),
        }
    }
}
