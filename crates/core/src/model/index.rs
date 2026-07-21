//! [`Index`]: `docs/reference/model-files.md`'s Index shape — indexes not
//! backing a constraint (Modeling conventions: One object, one place — a
//! primary key, unique, or exclusion constraint's backing index is
//! folded into the owning [`super::Constraint`], never duplicated here;
//! deciding which `pg_index` rows qualify for this array versus a
//! constraint's own fields is an introspection-time concern,
//! `specs/reverse-engineering/tasks.md` task 12, not this module's).
//!
//! A catalog-surface fidelity audit (the documentation-amendment stage
//! between `specs/reverse-engineering/tasks.md` tasks 3 and 4) added
//! operator-class parameters (PG 13+, e.g. `gist_trgm_ops(siglen=32)`) —
//! task 3's own module docs (`constraint.rs`) explicitly scoped this out
//! to a later pass rather than adding it unverified. [`IndexColumn::operator_class`]
//! is now backed by [`super::OperatorClass`] instead of a bare `String`
//! (`operator_class.rs`'s module docs explain the grouping); the public
//! accessor's return type is unchanged, so this is additive from a
//! caller's perspective — only construction call sites that name an
//! explicit operator class need updating.

use super::{AccessMethod, ColumnOrExpression, EntityId, ObjectName, OperatorClass};
use std::collections::BTreeMap;

/// Ascending/descending column order (`sortOrder`). A closed set — every
/// variant is always valid, so no runtime validation applies to this
/// field beyond the type system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

/// `NULLS FIRST` / `NULLS LAST` (`nullsOrder`). A closed set, same
/// rationale as [`SortOrder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NullsOrder {
    First,
    Last,
}

/// One entry of an index's `columns` array: what it targets (module
/// docs: [`ColumnOrExpression`]), its operator class, its ordering, and
/// its collation override — each independently nullable/optional per
/// model-files.md (`null` for an access method that doesn't support
/// ordering, e.g. `gin`/`gist`/`hash`; deciding when that applies is an
/// introspection-time concern, not this type's). `collation` is the
/// index column's own `COLLATE` override (`CREATE INDEX ... (col COLLATE
/// "...")`, `pg_index.indcollation`), independent of the underlying
/// column's own collation — confirmed live: PG 17 renders the index's
/// `COLLATE` clause in `pg_get_indexdef` regardless of the column's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexColumn {
    target: ColumnOrExpression,
    operator_class: Option<OperatorClass>,
    sort_order: Option<SortOrder>,
    nulls_order: Option<NullsOrder>,
    collation: Option<String>,
}

impl IndexColumn {
    pub fn new(
        target: ColumnOrExpression,
        operator_class: Option<OperatorClass>,
        sort_order: Option<SortOrder>,
        nulls_order: Option<NullsOrder>,
        collation: Option<String>,
    ) -> Self {
        Self {
            target,
            operator_class,
            sort_order,
            nulls_order,
            collation,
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

    pub fn collation(&self) -> Option<&str> {
        self.collation.as_deref()
    }
}

/// A PostgreSQL index not backing a constraint (module docs above):
/// `id`, `name`, `unique`, its access `method`, ordered `columns`, its
/// `INCLUDE` payload columns, `nullsNotDistinct`, and an optional
/// partial-index `predicate`. Every component is already valid on the
/// way in, so construction is infallible.
///
/// `unique` and `nulls_not_distinct` are deliberately two independent
/// `bool` fields rather than grouped into one type the way
/// [`super::Deferrability`] groups `deferrable`/`initiallyDeferred`. Do
/// not "tidy" this into an enum (e.g. `Uniqueness::NullsNotDistinct`
/// nested under a unique variant) without re-running this probe: unlike
/// `NOT DEFERRABLE INITIALLY DEFERRED`, which PostgreSQL rejects
/// outright, `NULLS NOT DISTINCT` on a non-unique index is legal —
/// confirmed live and independently reconfirmed: `CREATE INDEX ...
/// NULLS NOT DISTINCT` on a non-unique index is accepted and
/// `pg_index` shows `indisunique = f, indnullsnotdistinct = t` on the
/// same row, even though the flag has no effect there. Grouping the two
/// fields would make that real, catalog-observed PostgreSQL state
/// unrepresentable — precisely the failure mode task 2's cascade review
/// hunted for in the sub-partitioning case (`table.rs`'s module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    id: EntityId,
    name: ObjectName,
    unique: bool,
    method: AccessMethod,
    columns: Vec<IndexColumn>,
    include: Vec<String>,
    nulls_not_distinct: bool,
    predicate: Option<String>,
}

impl Index {
    // See `Table::new`'s `#[allow]` comment (`table.rs`) for the general
    // policy this follows: a flat record with no cross-field
    // relationship to group away.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        unique: bool,
        method: AccessMethod,
        columns: Vec<IndexColumn>,
        include: Vec<String>,
        nulls_not_distinct: bool,
        predicate: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            unique,
            method,
            columns,
            include,
            nulls_not_distinct,
            predicate,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn unique(&self) -> bool {
        self.unique
    }

    pub fn method(&self) -> &AccessMethod {
        &self.method
    }

    /// Column/expression entries in declaration order — leftmost-prefix
    /// order is semantically load-bearing for a btree index (and
    /// meaningful for the DDL round trip of every other access method)
    /// and must be preserved, not merely counted.
    pub fn columns(&self) -> &[IndexColumn] {
        &self.columns
    }

    /// `INCLUDE` payload columns (covering index, PG 11+; not part of
    /// the key), in declaration order.
    pub fn include(&self) -> &[String] {
        &self.include
    }

    /// `NULLS NOT DISTINCT` (PG 15+) — module docs above for why this
    /// stays independent of `unique` rather than grouped.
    pub fn nulls_not_distinct(&self) -> bool {
        self.nulls_not_distinct
    }

    pub fn predicate(&self) -> Option<&str> {
        self.predicate.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{AccessMethod, ColumnOrExpression, EntityId, ObjectName};
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn btree() -> AccessMethod {
        AccessMethod::new("btree").unwrap()
    }

    fn plain_column(column_name: &str) -> IndexColumn {
        IndexColumn::new(
            ColumnOrExpression::Column(column_name.to_string()),
            None,
            None,
            None,
            None,
        )
    }

    #[test]
    fn builds_a_plain_btree_index_and_preserves_column_order() {
        let index = Index::new(
            id("idx_x"),
            name("x_idx"),
            false,
            btree(),
            vec![plain_column("last_name"), plain_column("first_name")],
            vec![],
            false,
            None,
        );

        assert!(!index.unique());
        assert_eq!(index.method().as_str(), "btree");
        assert_eq!(index.predicate(), None);
        assert!(index.include().is_empty());
        assert!(!index.nulls_not_distinct());
        let column_names: Vec<Option<&str>> = index
            .columns()
            .iter()
            .map(|c| c.target().column())
            .collect();
        assert_eq!(
            column_names,
            [Some("last_name"), Some("first_name")],
            "index column order must be preserved exactly, not merely counted"
        );
    }

    #[test]
    fn builds_a_unique_index() {
        let index = Index::new(
            id("idx_unique"),
            name("unique_idx"),
            true,
            btree(),
            vec![plain_column("email")],
            vec![],
            false,
            None,
        );

        assert!(index.unique());
    }

    #[test]
    fn builds_an_expression_index() {
        let index = Index::new(
            id("idx_expr"),
            name("products_name_lower_idx"),
            false,
            btree(),
            vec![IndexColumn::new(
                ColumnOrExpression::Expression("lower(name)".to_string()),
                None,
                None,
                None,
                None,
            )],
            vec![],
            false,
            None,
        );

        assert_eq!(
            index.columns()[0].target().expression(),
            Some("lower(name)")
        );
        assert_eq!(index.columns()[0].target().column(), None);
    }

    #[test]
    fn builds_a_partial_index() {
        let index = Index::new(
            id("idx_partial"),
            name("products_active_idx"),
            false,
            btree(),
            vec![plain_column("sku")],
            vec![],
            false,
            Some("active".to_string()),
        );

        assert_eq!(index.predicate(), Some("active"));
    }

    #[test]
    fn builds_an_index_column_with_an_operator_class_and_explicit_ordering() {
        let column = IndexColumn::new(
            ColumnOrExpression::Column("last_name".to_string()),
            Some(OperatorClass::new("text_pattern_ops", BTreeMap::new())),
            Some(SortOrder::Desc),
            Some(NullsOrder::First),
            None,
        );

        assert_eq!(column.operator_class(), Some("text_pattern_ops"));
        assert_eq!(column.operator_class_parameters(), None);
        assert_eq!(column.sort_order(), Some(SortOrder::Desc));
        assert_eq!(column.nulls_order(), Some(NullsOrder::First));
    }

    #[test]
    fn builds_an_index_column_with_operator_class_parameters() {
        // CREATE INDEX ... USING gist (title gist_trgm_ops(siglen=32)) —
        // confirmed live: indclass resolves to the bare class name,
        // {siglen=32} lives in the index relation's own
        // pg_attribute.attoptions.
        let mut parameters = BTreeMap::new();
        parameters.insert("siglen".to_string(), "32".to_string());
        let column = IndexColumn::new(
            ColumnOrExpression::Column("title".to_string()),
            Some(OperatorClass::new("gist_trgm_ops", parameters)),
            None,
            None,
            None,
        );

        assert_eq!(column.operator_class(), Some("gist_trgm_ops"));
        assert_eq!(
            column
                .operator_class_parameters()
                .and_then(|p| p.get("siglen")),
            Some(&"32".to_string())
        );
    }

    #[test]
    fn an_index_column_without_operator_class_or_ordering_carries_none() {
        let column = plain_column("sku");

        assert_eq!(column.operator_class(), None);
        assert_eq!(column.operator_class_parameters(), None);
        assert_eq!(column.sort_order(), None);
        assert_eq!(column.nulls_order(), None);
        assert_eq!(column.collation(), None);
    }

    #[test]
    fn builds_an_index_column_with_a_collation_override() {
        // CREATE INDEX ... (name COLLATE "en_US.utf8") — independent of the
        // underlying column's own collation (verified live: PG 17 renders
        // the index's own COLLATE clause in pg_get_indexdef regardless of
        // what the column itself is declared with).
        let column = IndexColumn::new(
            ColumnOrExpression::Column("name".to_string()),
            None,
            None,
            None,
            Some("en_US.utf8".to_string()),
        );

        assert_eq!(column.collation(), Some("en_US.utf8"));
    }

    #[test]
    fn builds_an_index_with_include_columns_and_preserves_their_order() {
        // Covering index (PG 11+): CREATE INDEX ... (val) INCLUDE (extra, more).
        let index = Index::new(
            id("idx_covering"),
            name("products_covering_idx"),
            false,
            btree(),
            vec![plain_column("val")],
            vec!["extra".to_string(), "more".to_string()],
            false,
            None,
        );

        assert_eq!(
            index.include(),
            ["extra".to_string(), "more".to_string()],
            "INCLUDE column order must be preserved exactly, not merely counted"
        );
    }

    #[test]
    fn builds_a_unique_index_with_nulls_not_distinct() {
        // UNIQUE NULLS NOT DISTINCT (PG 15+): CREATE UNIQUE INDEX ... NULLS NOT DISTINCT.
        let index = Index::new(
            id("idx_nnd"),
            name("products_nnd_idx"),
            true,
            btree(),
            vec![plain_column("sku")],
            vec![],
            true,
            None,
        );

        assert!(index.nulls_not_distinct());
    }

    #[test]
    fn a_freshly_built_index_has_no_include_columns_and_is_not_nulls_not_distinct() {
        let index = Index::new(
            id("idx_plain"),
            name("plain_idx"),
            false,
            btree(),
            vec![plain_column("val")],
            vec![],
            false,
            None,
        );

        assert!(index.include().is_empty());
        assert!(!index.nulls_not_distinct());
    }
}
