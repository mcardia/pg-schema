//! [`Table`]: `docs/reference/model-files.md`'s Table shape — covers
//! ordinary, partitioned, and partition tables uniformly. This task (2)
//! provides `id`, `name`, `comment`, `columns`, and the partition fields;
//! `constraints`/`indexes` (task 3) and `triggers`/`rowSecurityEnabled`/
//! `rowSecurityForced`/`rlsPolicies` (task 4) are added to this struct
//! when their owning task lands (`specs/reverse-engineering/tasks.md`'s
//! explicit task boundaries).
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

use super::{Column, EntityId, ObjectName, Reference};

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

/// A PostgreSQL table: `id`, `name`, `comment`, its `columns` in
/// PostgreSQL's own order, and its partitioning facets (module docs
/// above). See the module docs for the fields task 3 and task 4 add
/// later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    id: EntityId,
    name: ObjectName,
    comment: Option<String>,
    columns: Vec<Column>,
    partitioning: Option<Partitioning>,
    partition_membership: Option<PartitionMembership>,
}

impl Table {
    pub fn new(
        id: EntityId,
        name: ObjectName,
        comment: Option<String>,
        columns: Vec<Column>,
        partitioning: Option<Partitioning>,
        partition_membership: Option<PartitionMembership>,
    ) -> Self {
        Self {
            id,
            name,
            comment,
            columns,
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

    /// Columns exactly as PostgreSQL's own column order (`attnum`,
    /// dropped columns excluded) gives them.
    pub fn columns(&self) -> &[Column] {
        &self.columns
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
    use super::super::{ColumnGenerationRule, DataType};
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
            vec![
                a_column_named("col_first", "first"),
                a_column_named("col_second", "second"),
            ],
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
}
