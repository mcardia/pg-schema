//! [`Table`]: `docs/reference/model-files.md`'s Table shape — covers
//! ordinary, partitioned, and partition tables uniformly. Task 2 provided
//! `id`, `name`, `comment`, `columns`, and the partition fields; task 3
//! added `constraints` and `indexes`. This task (4) adds `triggers`,
//! [`RowSecurity`] (`rowSecurityEnabled`/`rowSecurityForced`), and
//! `rlsPolicies` — the last fields model-files.md's Table shape defines.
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
//!
//! ## `rowSecurityEnabled`/`rowSecurityForced` grouped into [`RowSecurity`]
//!
//! Task 3's cascade review flagged these two adjacent, identically typed
//! booleans as exactly the kind of pair a positional constructor cannot
//! protect against (a caller swapping them compiles cleanly and silently
//! flips RLS enforcement). [`RowSecurity`] groups them, mirroring
//! [`Partitioning`]/[`PartitionMembership`] in this same file. Unlike
//! those two, `RowSecurity` is not `Option`-wrapped on [`Table`]: both
//! flags are always-present, non-nullable booleans on every table
//! (model-files.md), not a facet that is sometimes absent — grouping here
//! only solves the positional-parameter-confusion problem, not an
//! optionality one. The two fields also stay independent `bool`s inside
//! `RowSecurity` rather than folding further into an enum
//! (`RowSecurity::new`'s doc comment: confirmed live, `FORCE ROW LEVEL
//! SECURITY` with RLS itself not enabled is legal PostgreSQL state,
//! `relrowsecurity = f, relforcerowsecurity = t`) — the same "two
//! independently observable bools, not one enum" precedent
//! [`super::Index`]'s own module docs already establish for
//! `unique`/`nulls_not_distinct`.

use super::{Column, Constraint, EntityId, Index, ObjectName, Reference, RlsPolicy, Trigger};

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

/// A table's row-level security posture: `ALTER TABLE ... ENABLE ROW
/// LEVEL SECURITY` plus `FORCE ROW LEVEL SECURITY` (model-files.md's
/// `rowSecurityEnabled`/`rowSecurityForced`), grouped only to protect
/// [`Table::new`]'s two adjacent, identically typed positional
/// parameters (module docs above) — not to forbid any state.
///
/// Do not fold `enabled`/`forced` into an enum (e.g. a `Forced` variant
/// implying `Enabled`) without re-running this probe: confirmed live,
/// `ALTER TABLE ... FORCE ROW LEVEL SECURITY` on a table that never ran
/// `ENABLE ROW LEVEL SECURITY` is accepted and leaves `relrowsecurity =
/// f, relforcerowsecurity = t` — a real, catalog-observed combination an
/// enum collapsing the two would make unrepresentable, the same failure
/// mode [`super::Index`]'s own `unique`/`nulls_not_distinct` module docs
/// warn against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSecurity {
    enabled: bool,
    forced: bool,
}

impl RowSecurity {
    pub fn new(enabled: bool, forced: bool) -> Self {
        Self { enabled, forced }
    }

    /// `ALTER TABLE ... ENABLE ROW LEVEL SECURITY`.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// `ALTER TABLE ... FORCE ROW LEVEL SECURITY` — independent of
    /// `enabled` (module docs above: a real, legal combination even when
    /// `false`).
    pub fn forced(&self) -> bool {
        self.forced
    }
}

/// A PostgreSQL table: `id`, `name`, `comment`, `unlogged`, its `columns`
/// in PostgreSQL's own order, its `constraints`, `indexes`, and
/// `triggers`, its row-level-security posture and `rlsPolicies`, and its
/// partitioning facets (module docs above). See the module docs for why
/// `RowSecurity` groups `rowSecurityEnabled`/`rowSecurityForced` rather
/// than carrying them as two more positional `bool`s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    id: EntityId,
    name: ObjectName,
    comment: Option<String>,
    unlogged: bool,
    columns: Vec<Column>,
    constraints: Vec<Constraint>,
    indexes: Vec<Index>,
    triggers: Vec<Trigger>,
    row_security: RowSecurity,
    rls_policies: Vec<RlsPolicy>,
    partitioning: Option<Partitioning>,
    partition_membership: Option<PartitionMembership>,
}

impl Table {
    // `Table` is a flat record whose fields are each independently
    // required or independently optional (module docs above) — there is
    // no cross-field relationship left to group away beyond what
    // `RowSecurity`/`Partitioning`/`PartitionMembership` already fold in
    // (`triggers` and `rls_policies` are each independent of every other
    // field, including each other and `row_security`), so the extra
    // parameter count is accepted here rather than introducing a builder
    // for its own sake — reconsidered at this task's own field count (12
    // parameters, up from 9) and still the smallest honest option: a
    // builder would trade one clippy `#[allow]` for boilerplate this
    // module has no other instance of, for a type whose fields are all
    // still independently well-typed (no adjacent-and-confusable pair
    // remains ungrouped after `RowSecurity`).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        comment: Option<String>,
        unlogged: bool,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
        indexes: Vec<Index>,
        triggers: Vec<Trigger>,
        row_security: RowSecurity,
        rls_policies: Vec<RlsPolicy>,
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
            triggers,
            row_security,
            rls_policies,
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

    /// This table's triggers (model-files.md: Table's `triggers`).
    pub fn triggers(&self) -> &[Trigger] {
        &self.triggers
    }

    /// This table's row-level-security posture (module docs above).
    pub fn row_security(&self) -> RowSecurity {
        self.row_security
    }

    /// This table's RLS policies — meaningful even when
    /// `row_security().enabled()` is `false` (model-files.md: a policy
    /// can exist before RLS is switched on).
    pub fn rls_policies(&self) -> &[RlsPolicy] {
        &self.rls_policies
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
        ConstraintKind, DataType, Deferrability, IndexColumn, PolicyCommand, TriggerEvent,
        TriggerLevel, TriggerTiming,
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

    fn no_row_security() -> RowSecurity {
        RowSecurity::new(false, false)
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
            vec![],
            no_row_security(),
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
            vec![],
            no_row_security(),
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
            vec![],
            no_row_security(),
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
            vec![],
            no_row_security(),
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
            vec![],
            no_row_security(),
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
            vec![],
            no_row_security(),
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
            vec![],
            no_row_security(),
            vec![],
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
            vec![],
            no_row_security(),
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
            vec![],
            no_row_security(),
            vec![],
            None,
            None,
        );

        assert!(table.unlogged());
    }

    fn a_trigger_named(id_value: &str, name_value: &str) -> Trigger {
        Trigger::new(
            id(id_value),
            name(name_value),
            TriggerTiming::After,
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            Reference::new("audit.log_change", false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        )
    }

    #[test]
    fn a_freshly_built_table_has_no_triggers_or_rls_policies() {
        let table = Table::new(
            id("tbl_x"),
            name("x"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            no_row_security(),
            vec![],
            None,
            None,
        );

        assert!(table.triggers().is_empty());
        assert!(table.rls_policies().is_empty());
        assert!(!table.row_security().enabled());
        assert!(!table.row_security().forced());
    }

    #[test]
    fn carries_its_triggers_and_preserves_their_order() {
        // fixtures/acme.sql's sales.customers carries both
        // customers_touch_updated and customers_audit, in that
        // declaration order.
        let table = Table::new(
            id("tbl_sales_customers"),
            name("customers"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![
                a_trigger_named("trg_touch", "customers_touch_updated"),
                a_trigger_named("trg_audit", "customers_audit"),
            ],
            no_row_security(),
            vec![],
            None,
            None,
        );

        let trigger_names: Vec<&str> = table.triggers().iter().map(|t| t.name().as_str()).collect();
        assert_eq!(
            trigger_names,
            ["customers_touch_updated", "customers_audit"],
            "trigger order must be preserved exactly, not merely counted"
        );
    }

    #[test]
    fn row_level_security_can_be_enabled_and_forced_together() {
        // fixtures/acme.sql's own sales.customers: ENABLE ROW LEVEL
        // SECURITY followed by FORCE ROW LEVEL SECURITY.
        let table = Table::new(
            id("tbl_sales_customers"),
            name("customers"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(true, true),
            vec![],
            None,
            None,
        );

        assert!(table.row_security().enabled());
        assert!(table.row_security().forced());
    }

    #[test]
    fn row_level_security_can_be_forced_while_not_enabled() {
        // ALTER TABLE ... FORCE ROW LEVEL SECURITY without a prior ENABLE
        // — confirmed live: relrowsecurity = f, relforcerowsecurity = t.
        // A real PostgreSQL state RowSecurity must keep representable
        // (module docs above).
        let row_security = RowSecurity::new(false, true);

        assert!(!row_security.enabled());
        assert!(row_security.forced());
    }

    #[test]
    fn rls_policies_are_meaningful_even_when_row_security_is_disabled() {
        // model-files.md: "meaningful even when rowSecurityEnabled is
        // false (a policy can exist before RLS is switched on)".
        let policy = RlsPolicy::new(
            id("pol_x"),
            name("orders_sales_read"),
            true,
            PolicyCommand::Select,
            vec!["acme_sales".to_string()],
            Some("status <> 'cancelled'".to_string()),
            None,
            None,
        );
        let table = Table::new(
            id("tbl_sales_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            no_row_security(),
            vec![policy],
            None,
            None,
        );

        assert!(!table.row_security().enabled());
        assert_eq!(table.rls_policies().len(), 1);
    }

    #[test]
    fn carries_its_rls_policies_and_preserves_their_order() {
        // fixtures/acme.sql's sales.customers carries three policies in
        // declaration order: customers_sales_read, customers_admin_all,
        // customers_credit_guard.
        let read = RlsPolicy::new(
            id("pol_read"),
            name("customers_sales_read"),
            true,
            PolicyCommand::Select,
            vec!["acme_sales".to_string()],
            Some("account_manager IS NOT NULL".to_string()),
            None,
            None,
        );
        let admin_all = RlsPolicy::new(
            id("pol_admin"),
            name("customers_admin_all"),
            true,
            PolicyCommand::All,
            vec!["acme_admin".to_string()],
            Some("true".to_string()),
            Some("true".to_string()),
            None,
        );
        let credit_guard = RlsPolicy::new(
            id("pol_guard"),
            name("customers_credit_guard"),
            false,
            PolicyCommand::Update,
            vec!["acme_sales".to_string()],
            Some("credit_limit <= 100000".to_string()),
            None,
            None,
        );

        let table = Table::new(
            id("tbl_sales_customers"),
            name("customers"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(true, true),
            vec![read, admin_all, credit_guard],
            None,
            None,
        );

        let policy_names: Vec<&str> = table
            .rls_policies()
            .iter()
            .map(|p| p.name().as_str())
            .collect();
        assert_eq!(
            policy_names,
            [
                "customers_sales_read",
                "customers_admin_all",
                "customers_credit_guard"
            ],
            "RLS policy order must be preserved exactly, not merely counted"
        );
    }
}
