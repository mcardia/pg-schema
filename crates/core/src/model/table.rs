//! [`Table`]: `docs/reference/model-files.md`'s Table shape — covers
//! ordinary, partitioned, and partition tables uniformly. Task 2
//! provided `id`, `name`, `comment`, `columns`, and the partition fields;
//! this task (3) adds `constraints` and `indexes`.
//! `triggers`/`rowSecurityEnabled`/`rowSecurityForced`/`rlsPolicies`
//! (task 4) are added to this struct when that task lands
//! (`specs/reverse-engineering/tasks.md`'s explicit task boundaries).
//!
//! ## Partitioning: two independent optional facets, not one enum
//!
//! model-files.md's Table row for `partitionStrategy` reads: "`"range"`,
//! `"list"`, or `"hash"` for a partitioned parent; `null` for an
//! unpartitioned table or a partition itself." Read literally, that
//! precludes a table from being both a partition (`partitionOf` set) and
//! a partitioned parent (`partitionStrategy` set) at once. PostgreSQL
//! itself allows exactly that combination: **sub-partitioning**, where a
//! partition is declared `PARTITION OF parent ... PARTITION BY RANGE
//! (...)` and is simultaneously a partition of `parent` *and* the
//! partitioned parent of its own children — a mainstream, documented
//! PostgreSQL feature since version 11, not an exotic edge case.
//! Enforcing the document's literal prose as a hard invariant here would
//! make a legal PostgreSQL configuration unrepresentable, so this module
//! does not. [`Table::partitioning`] (the `partitionStrategy`/
//! `partitionKey` pair) and [`Table::partition_membership`] (the
//! `partitionOf`/`partitionBound`/`isDefaultPartition` triple) are
//! modeled as two independent `Option` fields for exactly this reason —
//! both `Some` at once *is* a sub-partitioned partition, and the type
//! deliberately does not forbid it. **This is a defect this task found in
//! model-files.md's prose, flagged rather than silently worked around;
//! the document's shape — field types and nullability — is unaffected and
//! is implemented as documented.**

use super::{Column, Constraint, EntityId, Index, ObjectName, Reference};

/// A partitioned parent's own partitioning declaration (`PARTITION BY
/// RANGE/LIST/HASH (...)`), model-files.md's `"range"`/`"list"`/`"hash"`
/// closed set. Every variant is always valid, so no runtime validation
/// applies beyond the type system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartitionStrategy {
    Range,
    List,
    Hash,
}

/// A partitioned parent's partitioning declaration: `partitionStrategy`
/// plus `partitionKey`, which model-files.md documents as always present
/// together ("`partitionKey` ... null unless `partitionStrategy` is
/// set"). `None` on [`Table`] for an unpartitioned table or a partition
/// that is not itself further sub-partitioned (module docs above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partitioning {
    strategy: PartitionStrategy,
    key: Vec<String>,
}

impl Partitioning {
    pub fn new(strategy: PartitionStrategy, key: Vec<String>) -> Self {
        Self { strategy, key }
    }

    pub fn strategy(&self) -> PartitionStrategy {
        self.strategy
    }

    /// Partition key columns/expressions, in declaration order.
    pub fn key(&self) -> &[String] {
        &self.key
    }
}

/// A partition's membership in its parent table: `partitionOf` plus
/// `partitionBound` (always present together — every partition has a
/// bound, even the `DEFAULT` one) and `isDefaultPartition`. `None` on
/// [`Table`] for anything that is not itself a partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionMembership {
    parent: Reference,
    bound: String,
    is_default: bool,
}

impl PartitionMembership {
    pub fn new(parent: Reference, bound: impl Into<String>, is_default: bool) -> Self {
        Self {
            parent,
            bound: bound.into(),
            is_default,
        }
    }

    pub fn parent(&self) -> &Reference {
        &self.parent
    }

    /// The raw `FOR VALUES ...` clause (or `DEFAULT`, for the default
    /// partition).
    pub fn bound(&self) -> &str {
        &self.bound
    }

    /// `true` only for the partition created with `PARTITION OF ...
    /// DEFAULT`.
    pub fn is_default(&self) -> bool {
        self.is_default
    }
}

/// A PostgreSQL table: `id`, `name`, `comment`, `unlogged`, its `columns`
/// in PostgreSQL's own order, its `constraints` and `indexes`, and its
/// partitioning facets (module docs above). See the module docs for the
/// fields task 4 adds later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    id: EntityId,
    name: ObjectName,
    comment: Option<String>,
    unlogged: bool,
    columns: Vec<Column>,
    constraints: Vec<Constraint>,
    indexes: Vec<Index>,
    partitioning: Option<Partitioning>,
    partition_membership: Option<PartitionMembership>,
}

impl Table {
    // `Table` is a flat record whose fields are each independently
    // required or independently optional (module docs above) — there is
    // no cross-field relationship to group away, unlike
    // `ColumnGenerationRule`/`Partitioning` (`crate::model`'s module
    // docs), so the extra parameter count is accepted here rather than
    // introducing a builder for its own sake.
    //
    // Task 4 handoff (cascade review of task 3,
    // tmp/cascade/re-task3-{findings,validation}.md, Finding 4): task 4
    // adds `triggers`, `row_security_enabled`, `row_security_forced`,
    // and `rls_policies` to this constructor. The two RLS booleans are
    // adjacent and identically typed — exactly the kind of pair a
    // positional constructor cannot protect against, unlike this task's
    // own `Vec<Constraint>` vs `Vec<Index>` addition, which the compiler
    // catches on any swap. Do not add them as two more bare `bool`
    // parameters; group them into a `RowSecurity { enabled, forced }`
    // type, mirroring `Partitioning`/`PartitionMembership` in this same
    // file. Do not create that type now — it would be speculative
    // structure for fields that do not yet exist on `Table` (YAGNI).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        comment: Option<String>,
        unlogged: bool,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
        indexes: Vec<Index>,
        partitioning: Option<Partitioning>,
        partition_membership: Option<PartitionMembership>,
    ) -> Self {
        Self {
            id,
            name,
            comment,
            unlogged,
            columns,
            constraints,
            indexes,
            partitioning,
            partition_membership,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// `CREATE UNLOGGED TABLE` / `relpersistence = 'u'` — the physical-
    /// storage carve-out model-files.md's What this shape deliberately
    /// does not carry section states explicitly.
    pub fn unlogged(&self) -> bool {
        self.unlogged
    }

    /// Columns exactly as PostgreSQL's own column order (`attnum`,
    /// dropped columns excluded) gives them.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Primary key, unique, foreign key, check, and exclusion
    /// constraints (model-files.md: Table's `constraints`).
    pub fn constraints(&self) -> &[Constraint] {
        &self.constraints
    }

    /// Indexes not backing a constraint (model-files.md: Table's
    /// `indexes`; Modeling conventions: One object, one place).
    pub fn indexes(&self) -> &[Index] {
        &self.indexes
    }

    /// This table's own partitioning declaration, if it is a partitioned
    /// parent (module docs above: independent of, and combinable with,
    /// [`Table::partition_membership`]).
    pub fn partitioning(&self) -> Option<&Partitioning> {
        self.partitioning.as_ref()
    }

    /// This table's membership in a parent table, if it is itself a
    /// partition (module docs above: independent of, and combinable
    /// with, [`Table::partitioning`]).
    pub fn partition_membership(&self) -> Option<&PartitionMembership> {
        self.partition_membership.as_ref()
    }

    /// Projects [`Table::partitioning`] onto model-files.md's flat
    /// `partitionStrategy` field.
    pub fn partition_strategy(&self) -> Option<PartitionStrategy> {
        self.partitioning.as_ref().map(Partitioning::strategy)
    }

    /// Projects [`Table::partitioning`] onto model-files.md's flat
    /// `partitionKey` field.
    pub fn partition_key(&self) -> Option<&[String]> {
        self.partitioning.as_ref().map(Partitioning::key)
    }

    /// Projects [`Table::partition_membership`] onto model-files.md's
    /// flat `partitionOf` field.
    pub fn partition_of(&self) -> Option<&Reference> {
        self.partition_membership
            .as_ref()
            .map(PartitionMembership::parent)
    }

    /// Projects [`Table::partition_membership`] onto model-files.md's
    /// flat `partitionBound` field.
    pub fn partition_bound(&self) -> Option<&str> {
        self.partition_membership
            .as_ref()
            .map(PartitionMembership::bound)
    }

    /// Projects [`Table::partition_membership`] onto model-files.md's
    /// flat `isDefaultPartition` field — `false` (not `null`) when the
    /// table is not a partition at all, matching that field's
    /// non-nullable `boolean` type.
    pub fn is_default_partition(&self) -> bool {
        self.partition_membership
            .as_ref()
            .is_some_and(PartitionMembership::is_default)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        AccessMethod, CheckConstraintDetails, ColumnGenerationRule, ColumnOrExpression,
        ConstraintKind, DataType, Deferrability, IndexColumn,
    };
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn a_column_named(id_value: &str, name_value: &str) -> Column {
        Column::new(
            id(id_value),
            name(name_value),
            DataType::new("integer").unwrap(),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    #[test]
    fn builds_an_ordinary_unpartitioned_table() {
        let table = Table::new(
            id("tbl_x"),
            name("x"),
            None,
            false,
            vec![
                a_column_named("col_first", "first"),
                a_column_named("col_second", "second"),
            ],
            vec![],
            vec![],
            None,
            None,
        );

        // Column order is PostgreSQL's own `attnum` order (model-files.md)
        // and must be preserved, not merely counted.
        let column_names: Vec<&str> = table.columns().iter().map(|c| c.name().as_str()).collect();
        assert_eq!(column_names, ["first", "second"]);
        assert!(table.partitioning().is_none());
        assert!(table.partition_membership().is_none());
        assert_eq!(table.partition_strategy(), None);
        assert_eq!(table.partition_key(), None);
        assert!(table.partition_of().is_none());
        assert_eq!(table.partition_bound(), None);
        assert!(!table.is_default_partition());
    }

    #[test]
    fn builds_a_partitioned_parent() {
        let table = Table::new(
            id("tbl_sales_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                vec!["region".to_string(), "order_date".to_string()],
            )),
            None,
        );

        assert_eq!(table.partition_strategy(), Some(PartitionStrategy::Range));
        // Partition key order is declaration order (model-files.md) and
        // must be preserved, not merely counted.
        assert_eq!(
            table.partition_key(),
            Some(&["region".to_string(), "order_date".to_string()][..])
        );
        assert!(table.partition_membership().is_none());
    }

    #[test]
    fn builds_an_ordinary_partition() {
        let table = Table::new(
            id("tbl_sales_orders_2024"),
            name("orders_2024"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            None,
            Some(PartitionMembership::new(
                Reference::new("sales.orders", false).unwrap(),
                "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
                false,
            )),
        );

        assert_eq!(
            table.partition_of().map(Reference::qualified_name),
            Some("sales.orders")
        );
        assert_eq!(
            table.partition_bound(),
            Some("FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')")
        );
        assert!(!table.is_default_partition());
        assert!(table.partitioning().is_none());
    }

    #[test]
    fn builds_the_default_partition() {
        let table = Table::new(
            id("tbl_sales_orders_default"),
            name("orders_default"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            None,
            Some(PartitionMembership::new(
                Reference::new("sales.orders", false).unwrap(),
                "DEFAULT",
                true,
            )),
        );

        assert!(table.is_default_partition());
    }

    #[test]
    fn builds_a_sub_partitioned_partition() {
        // A partition that is itself further partitioned: both
        // `partitioning` and `partition_membership` are `Some` at once.
        // This is the case model-files.md's prose appears to preclude
        // (see the module docs) — this test is the regression guard for
        // the deliberate choice not to enforce that reading.
        let table = Table::new(
            id("tbl_sales_orders_2024"),
            name("orders_2024"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::List,
                vec!["region".to_string()],
            )),
            Some(PartitionMembership::new(
                Reference::new("sales.orders", false).unwrap(),
                "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
                false,
            )),
        );

        assert!(table.partitioning().is_some());
        assert!(table.partition_membership().is_some());
        assert_eq!(table.partition_strategy(), Some(PartitionStrategy::List));
        assert_eq!(
            table.partition_of().map(Reference::qualified_name),
            Some("sales.orders")
        );
    }

    #[test]
    fn a_freshly_built_table_has_no_constraints_or_indexes() {
        let table = Table::new(
            id("tbl_x"),
            name("x"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            None,
            None,
        );

        assert!(table.constraints().is_empty());
        assert!(table.indexes().is_empty());
    }

    #[test]
    fn carries_its_constraints_and_indexes_and_preserves_their_order() {
        let pkey = Constraint::new(
            id("con_pkey"),
            name("order_items_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["product_id".to_string(), "warehouse_id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let check = Constraint::new(
            id("con_check"),
            name("stock_quantity_non_negative"),
            ConstraintKind::Check(
                CheckConstraintDetails::new("quantity >= 0", false, false).unwrap(),
            ),
        );
        let expr_index = Index::new(
            id("idx_lower_name"),
            name("products_name_lower_idx"),
            false,
            AccessMethod::new("btree").unwrap(),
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
        let partial_index = Index::new(
            id("idx_active"),
            name("products_active_idx"),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![IndexColumn::new(
                ColumnOrExpression::Column("sku".to_string()),
                None,
                None,
                None,
                None,
            )],
            vec![],
            false,
            Some("active".to_string()),
        );

        let table = Table::new(
            id("tbl_order_items"),
            name("order_items"),
            None,
            false,
            vec![],
            vec![pkey, check],
            vec![expr_index, partial_index],
            None,
            None,
        );

        // Declared order must be preserved exactly, not merely counted
        // or reachable by lookup.
        let constraint_names: Vec<&str> = table
            .constraints()
            .iter()
            .map(|c| c.name().as_str())
            .collect();
        assert_eq!(
            constraint_names,
            ["order_items_pkey", "stock_quantity_non_negative"]
        );

        let index_names: Vec<&str> = table.indexes().iter().map(|i| i.name().as_str()).collect();
        assert_eq!(
            index_names,
            ["products_name_lower_idx", "products_active_idx"]
        );
    }

    #[test]
    fn an_ordinary_table_is_not_unlogged() {
        let table = Table::new(
            id("tbl_x"),
            name("x"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            None,
            None,
        );

        assert!(!table.unlogged());
    }

    #[test]
    fn builds_an_unlogged_table() {
        // CREATE UNLOGGED TABLE — confirmed live: relpersistence = 'u',
        // the physical-storage carve-out (What this shape deliberately
        // does not carry, model-files.md).
        let table = Table::new(
            id("tbl_x"),
            name("x"),
            None,
            true,
            vec![],
            vec![],
            vec![],
            None,
            None,
        );

        assert!(table.unlogged());
    }
}
