//! Edit-operation catalog: typed create / update / delete payloads for
//! every FR-002 entity type plus schema lifecycle
//! (`specs/model-editing/tasks.md` task 1).
//!
//! This module is the data-structure seam the later validation / apply /
//! impact tasks consume. It does not apply an operation, validate one, or
//! walk dependents — those are subsequent tasks. Delete *apply* (the
//! cascade) is deferred to the cascade task; the [`EditOperation::Delete`]
//! payload exists here so that later task has a typed target to consume.
//!
//! ## Payloads wrap `crate::model` types; they are not a second model
//!
//! [`EntityDraft`] is the C4 "kind-keyed carrier": each variant names one
//! [`EntityKind`] and carries the already-built domain value
//! (`crate::model::Table`, `crate::model::Column`, …). Schema is the one
//! exception — [`crate::model::SchemaModel`] is the full per-schema
//! aggregate (every entity array), not a schema-lifecycle record — so
//! create / rename use [`SchemaDraft`] (`id`, `name`, `comment`) rather
//! than an empty `SchemaModel`.
//!
//! ## Parent-table context
//!
//! Spec.md's entity-creation exception: creating a table-scoped entity
//! (column, constraint, index, trigger, policy, partition) requires the
//! parent table. [`EntityRef::with_parent_table`] and the matching
//! [`EntityDraft`] variants make that context unmissable; schema-scoped
//! kinds reject a parent table so an `orders.id` column cannot be
//! addressed as if it were schema-scoped.
//!
//! ## Routine identity
//!
//! [`EntityRef`] follows the C4 seam (`schema` + `name` + `kind`) and
//! the rest of the domain's qualified-name vocabulary (`Reference`,
//! `CrossReferenceGraph`). Two functions or procedures that share a
//! schema and name (PostgreSQL overloads, distinguished by argument
//! types) therefore share one `EntityRef`. That is a known limitation
//! of this identity, not a gap this catalog invents a new key for —
//! apply / impact (tasks 10 and 13) must not resolve a routine
//! `Delete` by name alone when the imported model holds more than one.

use crate::model::{
    Column, CompositeType, Constraint, DomainType, EntityId, EnumType, Extension, Function, Index,
    MaterializedView, ObjectName, Procedure, RlsPolicy, Sequence, Table, Trigger, View,
};
use thiserror::Error;

/// Every entity type the feature must cover for create / edit / delete
/// round-trip parity with import (C4 `EntityKind`), including schema
/// because schema lifecycle is itself an edit operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Schema,
    Table,
    Column,
    Constraint,
    Index,
    View,
    MaterializedView,
    Function,
    Procedure,
    Trigger,
    Sequence,
    Enum,
    Domain,
    Composite,
    Extension,
    Partition,
    RlsPolicy,
}

impl EntityKind {
    /// Declaration order of the C4 `EntityKind` set — the coverage
    /// checklist this catalog is tested against.
    pub const ALL: &'static [Self] = &[
        Self::Schema,
        Self::Table,
        Self::Column,
        Self::Constraint,
        Self::Index,
        Self::View,
        Self::MaterializedView,
        Self::Function,
        Self::Procedure,
        Self::Trigger,
        Self::Sequence,
        Self::Enum,
        Self::Domain,
        Self::Composite,
        Self::Extension,
        Self::Partition,
        Self::RlsPolicy,
    ];

    /// Column, constraint, index, trigger, partition, or RLS policy —
    /// spec.md's table-scoped creation exception.
    pub fn is_table_scoped(self) -> bool {
        matches!(
            self,
            Self::Column
                | Self::Constraint
                | Self::Index
                | Self::Trigger
                | Self::Partition
                | Self::RlsPolicy
        )
    }
}

/// [`EntityRef`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EntityRefError {
    /// A table-scoped kind was addressed without a parent table.
    #[error("entity kind {kind:?} requires a parent table")]
    ParentTableRequired { kind: EntityKind },
    /// A schema-scoped or database-scoped kind was given a parent table.
    #[error("entity kind {kind:?} does not take a parent table")]
    ParentTableNotApplicable { kind: EntityKind },
    /// [`EntityKind::Schema`] was addressed through [`EntityRef::new`]
    /// — use [`EntityRef::for_schema`] so `schema` and `name` cannot
    /// disagree.
    #[error("a schema target must be built with EntityRef::for_schema")]
    SchemaIdentityMismatch,
}

/// Target identity of an existing entity (C4 `EntityRef`).
///
/// `schema` + `name` + `kind` follow the C4 seam. `parent_table` is the
/// spec's table-scoped parent-table context (module docs above): `Some`
/// exactly when [`EntityKind::is_table_scoped`] is true. For
/// [`EntityKind::Schema`], `schema` and `name` are the same schema name
/// ([`EntityRef::for_schema`]). For [`EntityKind::Extension`], `schema` is
/// the install schema (`crate::model::Extension::install_schema`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityRef {
    schema: ObjectName,
    name: ObjectName,
    kind: EntityKind,
    parent_table: Option<ObjectName>,
}

impl EntityRef {
    /// Schema-scoped or database-scoped target. Rejects a table-scoped
    /// [`EntityKind`] — use [`EntityRef::with_parent_table`].
    pub fn new(
        schema: ObjectName,
        name: ObjectName,
        kind: EntityKind,
    ) -> Result<Self, EntityRefError> {
        if kind.is_table_scoped() {
            return Err(EntityRefError::ParentTableRequired { kind });
        }
        if kind == EntityKind::Schema {
            return Err(EntityRefError::SchemaIdentityMismatch);
        }
        Ok(Self {
            schema,
            name,
            kind,
            parent_table: None,
        })
    }

    /// Table-scoped target. Rejects a kind that is not table-scoped —
    /// use [`EntityRef::new`].
    pub fn with_parent_table(
        schema: ObjectName,
        parent_table: ObjectName,
        name: ObjectName,
        kind: EntityKind,
    ) -> Result<Self, EntityRefError> {
        if !kind.is_table_scoped() {
            return Err(EntityRefError::ParentTableNotApplicable { kind });
        }
        Ok(Self {
            schema,
            name,
            kind,
            parent_table: Some(parent_table),
        })
    }

    /// A schema as its own target — `schema` and `name` are the same
    /// identifier because the entity *is* the schema.
    pub fn for_schema(name: ObjectName) -> Self {
        Self {
            schema: name.clone(),
            name,
            kind: EntityKind::Schema,
            parent_table: None,
        }
    }

    pub fn schema(&self) -> &ObjectName {
        &self.schema
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn kind(&self) -> EntityKind {
        self.kind
    }

    pub fn parent_table(&self) -> Option<&ObjectName> {
        self.parent_table.as_ref()
    }
}

/// Create / rename payload for a schema. Not [`crate::model::SchemaModel`]:
/// that type is the full per-schema aggregate, and a schema-lifecycle
/// edit must not require empty entity arrays (module docs above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaDraft {
    id: EntityId,
    name: ObjectName,
    comment: Option<String>,
}

impl SchemaDraft {
    pub fn new(id: EntityId, name: ObjectName, comment: Option<String>) -> Self {
        Self { id, name, comment }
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
}

/// Kind-keyed create / update payload (C4 `EntityDraft`). Each variant
/// wraps the existing `crate::model` type rather than restating its
/// fields. Table-scoped variants carry the parent table; schema-scoped
/// variants carry the owning schema. [`EntityDraft::Extension`] is
/// database-scoped — the install schema lives on the [`Extension`] value
/// itself.
///
/// `PartialEq` only, not `Eq`: [`Function`] carries `f64` cost / row
/// estimates (`function.rs`).
#[derive(Debug, Clone, PartialEq)]
pub enum EntityDraft {
    Schema(SchemaDraft),
    Table {
        schema: ObjectName,
        table: Table,
    },
    Column {
        schema: ObjectName,
        table: ObjectName,
        column: Column,
    },
    Constraint {
        schema: ObjectName,
        table: ObjectName,
        constraint: Constraint,
    },
    Index {
        schema: ObjectName,
        table: ObjectName,
        index: Index,
    },
    View {
        schema: ObjectName,
        view: View,
    },
    MaterializedView {
        schema: ObjectName,
        materialized_view: MaterializedView,
    },
    Function {
        schema: ObjectName,
        function: Function,
    },
    Procedure {
        schema: ObjectName,
        procedure: Procedure,
    },
    Trigger {
        schema: ObjectName,
        table: ObjectName,
        trigger: Trigger,
    },
    Sequence {
        schema: ObjectName,
        sequence: Sequence,
    },
    Enum {
        schema: ObjectName,
        enum_type: EnumType,
    },
    Domain {
        schema: ObjectName,
        domain_type: DomainType,
    },
    Composite {
        schema: ObjectName,
        composite_type: CompositeType,
    },
    Extension(Extension),
    Partition {
        schema: ObjectName,
        parent_table: ObjectName,
        partition: Table,
    },
    RlsPolicy {
        schema: ObjectName,
        table: ObjectName,
        policy: RlsPolicy,
    },
}

impl EntityDraft {
    pub fn kind(&self) -> EntityKind {
        match self {
            Self::Schema(_) => EntityKind::Schema,
            Self::Table { .. } => EntityKind::Table,
            Self::Column { .. } => EntityKind::Column,
            Self::Constraint { .. } => EntityKind::Constraint,
            Self::Index { .. } => EntityKind::Index,
            Self::View { .. } => EntityKind::View,
            Self::MaterializedView { .. } => EntityKind::MaterializedView,
            Self::Function { .. } => EntityKind::Function,
            Self::Procedure { .. } => EntityKind::Procedure,
            Self::Trigger { .. } => EntityKind::Trigger,
            Self::Sequence { .. } => EntityKind::Sequence,
            Self::Enum { .. } => EntityKind::Enum,
            Self::Domain { .. } => EntityKind::Domain,
            Self::Composite { .. } => EntityKind::Composite,
            Self::Extension(_) => EntityKind::Extension,
            Self::Partition { .. } => EntityKind::Partition,
            Self::RlsPolicy { .. } => EntityKind::RlsPolicy,
        }
    }

    /// Parent table for a table-scoped draft; `None` otherwise.
    pub fn parent_table(&self) -> Option<&ObjectName> {
        match self {
            Self::Column { table, .. }
            | Self::Constraint { table, .. }
            | Self::Index { table, .. }
            | Self::Trigger { table, .. }
            | Self::RlsPolicy { table, .. } => Some(table),
            Self::Partition { parent_table, .. } => Some(parent_table),
            Self::Schema(_)
            | Self::Table { .. }
            | Self::View { .. }
            | Self::MaterializedView { .. }
            | Self::Function { .. }
            | Self::Procedure { .. }
            | Self::Sequence { .. }
            | Self::Enum { .. }
            | Self::Domain { .. }
            | Self::Composite { .. }
            | Self::Extension(_) => None,
        }
    }
}

/// Typed create / update / delete payload (C4 `EditOperation`).
///
/// `PartialEq` only — [`EntityDraft`] is `PartialEq` because it can
/// carry a [`Function`].
#[derive(Debug, Clone, PartialEq)]
pub enum EditOperation {
    Create(EntityDraft),
    Update {
        target: EntityRef,
        draft: EntityDraft,
    },
    Delete(EntityRef),
}

impl EditOperation {
    pub fn kind(&self) -> EntityKind {
        match self {
            Self::Create(draft) => draft.kind(),
            Self::Update { target, .. } | Self::Delete(target) => target.kind(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AccessMethod, CheckConstraintDetails, Column, ColumnGenerationRule, ColumnOrExpression,
        CompositeAttribute, CompositeType, Constraint, ConstraintKind, DataType, Definition,
        DomainType, EntityId, EnumType, Extension, ExtensionVersion, Function, Index, IndexColumn,
        Language, MaterializedView, ObjectName, ParallelSafety, PartitionMembership, PolicyCommand,
        Procedure, Reference, RlsPolicy, RoutineSecurity, RowSecurity, Sequence, SourceCode, Table,
        Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
    };

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn sample_column() -> Column {
        Column::new(
            id("col_id"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn sample_table() -> Table {
        Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![sample_column()],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn sample_partition() -> Table {
        Table::new(
            id("tbl_orders_p0"),
            name("orders_p0"),
            None,
            false,
            vec![sample_column()],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            Some(PartitionMembership::new(
                Reference::new("sales.orders", false).unwrap(),
                "FOR VALUES FROM (0) TO (100)",
                false,
            )),
        )
    }

    fn sample_constraint() -> Constraint {
        Constraint::new(
            id("con_positive"),
            name("orders_id_positive"),
            ConstraintKind::Check(CheckConstraintDetails::new("id > 0", false, false).unwrap()),
        )
    }

    fn sample_index() -> Index {
        Index::new(
            id("idx_orders_id"),
            name("orders_id_idx"),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![IndexColumn::new(
                ColumnOrExpression::Column("id".into()),
                None,
                None,
                None,
                None,
            )],
            Vec::new(),
            false,
            None,
        )
    }

    fn sample_view() -> View {
        View::new(
            id("view_order_totals"),
            name("order_totals"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT count(*) AS total FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn sample_materialized_view() -> MaterializedView {
        MaterializedView::new(
            id("matview_order_totals"),
            name("order_totals_mv"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT count(*) AS total FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            true,
            Vec::new(),
            None,
        )
    }

    fn sample_function() -> Function {
        Function::new(
            id("fn_add_one"),
            name("add_one"),
            Vec::new(),
            data_type("integer"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            Vec::new(),
            true,
            ParallelSafety::Safe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn sample_procedure() -> Procedure {
        Procedure::new(
            id("proc_refresh"),
            name("refresh_totals"),
            Vec::new(),
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            Vec::new(),
            SourceCode::new("REFRESH MATERIALIZED VIEW sales.order_totals_mv").unwrap(),
            None,
        )
    }

    fn sample_trigger() -> Trigger {
        Trigger::new(
            id("trg_orders_audit"),
            name("orders_audit"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new("audit.log_change", false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        )
    }

    fn sample_sequence() -> Sequence {
        Sequence::new(
            id("seq_orders"),
            name("orders_id_seq"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            None,
            None,
        )
    }

    fn sample_enum() -> EnumType {
        EnumType::new(
            id("enum_status"),
            name("order_status"),
            vec!["pending".into(), "shipped".into()],
            None,
        )
    }

    fn sample_domain() -> DomainType {
        DomainType::new(
            id("domain_email"),
            name("email"),
            data_type("text"),
            None,
            false,
            None,
            Vec::new(),
            None,
        )
    }

    fn sample_composite() -> CompositeType {
        CompositeType::new(
            id("comp_address"),
            name("address"),
            vec![CompositeAttribute::new(
                name("city"),
                data_type("text"),
                None,
                None,
            )],
            None,
        )
    }

    fn sample_extension() -> Extension {
        Extension::new(
            id("ext_pgcrypto"),
            name("pgcrypto"),
            ExtensionVersion::new("1.3").unwrap(),
            true,
            Reference::new("public", false).unwrap(),
            None,
        )
    }

    fn sample_policy() -> RlsPolicy {
        RlsPolicy::new(
            id("pol_orders_select"),
            name("orders_select"),
            true,
            PolicyCommand::Select,
            Vec::new(),
            Some("true".into()),
            None,
            None,
        )
    }

    fn sample_schema_draft() -> SchemaDraft {
        SchemaDraft::new(id("sch_sales"), name("sales"), None)
    }

    fn schema_scoped_ref(kind: EntityKind, object: &str) -> EntityRef {
        EntityRef::new(name("sales"), name(object), kind).unwrap()
    }

    fn table_scoped_ref(kind: EntityKind, object: &str) -> EntityRef {
        EntityRef::with_parent_table(name("sales"), name("orders"), name(object), kind).unwrap()
    }

    fn draft_for(kind: EntityKind) -> EntityDraft {
        match kind {
            EntityKind::Schema => EntityDraft::Schema(sample_schema_draft()),
            EntityKind::Table => EntityDraft::Table {
                schema: name("sales"),
                table: sample_table(),
            },
            EntityKind::Column => EntityDraft::Column {
                schema: name("sales"),
                table: name("orders"),
                column: sample_column(),
            },
            EntityKind::Constraint => EntityDraft::Constraint {
                schema: name("sales"),
                table: name("orders"),
                constraint: sample_constraint(),
            },
            EntityKind::Index => EntityDraft::Index {
                schema: name("sales"),
                table: name("orders"),
                index: sample_index(),
            },
            EntityKind::View => EntityDraft::View {
                schema: name("sales"),
                view: sample_view(),
            },
            EntityKind::MaterializedView => EntityDraft::MaterializedView {
                schema: name("sales"),
                materialized_view: sample_materialized_view(),
            },
            EntityKind::Function => EntityDraft::Function {
                schema: name("sales"),
                function: sample_function(),
            },
            EntityKind::Procedure => EntityDraft::Procedure {
                schema: name("sales"),
                procedure: sample_procedure(),
            },
            EntityKind::Trigger => EntityDraft::Trigger {
                schema: name("sales"),
                table: name("orders"),
                trigger: sample_trigger(),
            },
            EntityKind::Sequence => EntityDraft::Sequence {
                schema: name("sales"),
                sequence: sample_sequence(),
            },
            EntityKind::Enum => EntityDraft::Enum {
                schema: name("sales"),
                enum_type: sample_enum(),
            },
            EntityKind::Domain => EntityDraft::Domain {
                schema: name("sales"),
                domain_type: sample_domain(),
            },
            EntityKind::Composite => EntityDraft::Composite {
                schema: name("sales"),
                composite_type: sample_composite(),
            },
            EntityKind::Extension => EntityDraft::Extension(sample_extension()),
            EntityKind::Partition => EntityDraft::Partition {
                schema: name("sales"),
                parent_table: name("orders"),
                partition: sample_partition(),
            },
            EntityKind::RlsPolicy => EntityDraft::RlsPolicy {
                schema: name("sales"),
                table: name("orders"),
                policy: sample_policy(),
            },
        }
    }

    fn target_for(kind: EntityKind) -> EntityRef {
        if kind == EntityKind::Schema {
            EntityRef::for_schema(name("sales"))
        } else if kind.is_table_scoped() {
            table_scoped_ref(kind, "target")
        } else {
            schema_scoped_ref(kind, "target")
        }
    }

    #[test]
    fn catalog_covers_every_fr002_entity_kind_plus_schema() {
        assert_eq!(
            EntityKind::ALL,
            &[
                EntityKind::Schema,
                EntityKind::Table,
                EntityKind::Column,
                EntityKind::Constraint,
                EntityKind::Index,
                EntityKind::View,
                EntityKind::MaterializedView,
                EntityKind::Function,
                EntityKind::Procedure,
                EntityKind::Trigger,
                EntityKind::Sequence,
                EntityKind::Enum,
                EntityKind::Domain,
                EntityKind::Composite,
                EntityKind::Extension,
                EntityKind::Partition,
                EntityKind::RlsPolicy,
            ]
        );
    }

    #[test]
    fn every_kind_has_typed_create_update_and_delete_payloads() {
        for &kind in EntityKind::ALL {
            let draft = draft_for(kind);
            assert_eq!(draft.kind(), kind);

            let create = EditOperation::Create(draft.clone());
            assert_eq!(create.kind(), kind);

            let target = target_for(kind);
            assert_eq!(target.kind(), kind);
            let update = EditOperation::Update {
                target: target.clone(),
                draft,
            };
            assert_eq!(update.kind(), kind);

            let delete = EditOperation::Delete(target);
            assert_eq!(delete.kind(), kind);
        }
    }

    #[test]
    fn schema_lifecycle_payloads_cover_create_rename_and_delete() {
        let created =
            SchemaDraft::new(id("sch_inventory"), name("inventory"), Some("stock".into()));
        let create = EditOperation::Create(EntityDraft::Schema(created.clone()));
        match create {
            EditOperation::Create(EntityDraft::Schema(draft)) => {
                assert_eq!(draft.id(), created.id());
                assert_eq!(draft.name().as_str(), "inventory");
                assert_eq!(draft.comment(), Some("stock"));
            }
            other => panic!("expected schema create, got {other:?}"),
        }

        let rename = EditOperation::Update {
            target: EntityRef::for_schema(name("inventory")),
            draft: EntityDraft::Schema(SchemaDraft::new(
                id("sch_inventory"),
                name("warehouse"),
                Some("stock".into()),
            )),
        };
        match rename {
            EditOperation::Update {
                target,
                draft: EntityDraft::Schema(draft),
            } => {
                assert_eq!(target.kind(), EntityKind::Schema);
                assert_eq!(target.name().as_str(), "inventory");
                assert_eq!(draft.name().as_str(), "warehouse");
            }
            other => panic!("expected schema rename, got {other:?}"),
        }

        let delete = EditOperation::Delete(EntityRef::for_schema(name("inventory")));
        match delete {
            EditOperation::Delete(target) => {
                assert_eq!(target.kind(), EntityKind::Schema);
                assert_eq!(target.name().as_str(), "inventory");
                assert!(target.parent_table().is_none());
            }
            other => panic!("expected schema delete, got {other:?}"),
        }
    }

    #[test]
    fn drafts_reuse_existing_model_types_without_redefining_shapes() {
        let table = sample_table();
        let column = sample_column();
        let constraint = sample_constraint();
        let index = sample_index();
        let view = sample_view();
        let materialized_view = sample_materialized_view();
        let function = sample_function();
        let procedure = sample_procedure();
        let trigger = sample_trigger();
        let sequence = sample_sequence();
        let enum_type = sample_enum();
        let domain_type = sample_domain();
        let composite_type = sample_composite();
        let extension = sample_extension();
        let partition = sample_partition();
        let policy = sample_policy();

        let table_draft = EntityDraft::Table {
            schema: name("sales"),
            table: table.clone(),
        };
        match table_draft {
            EntityDraft::Table {
                schema,
                table: carried,
            } => {
                assert_eq!(schema.as_str(), "sales");
                assert_eq!(carried, table);
            }
            other => panic!("expected table draft, got {other:?}"),
        }

        let column_draft = EntityDraft::Column {
            schema: name("sales"),
            table: name("orders"),
            column: column.clone(),
        };
        match column_draft {
            EntityDraft::Column {
                column: carried, ..
            } => assert_eq!(carried, column),
            other => panic!("expected column draft, got {other:?}"),
        }

        let constraint_draft = EntityDraft::Constraint {
            schema: name("sales"),
            table: name("orders"),
            constraint: constraint.clone(),
        };
        match constraint_draft {
            EntityDraft::Constraint {
                constraint: carried,
                ..
            } => assert_eq!(carried, constraint),
            other => panic!("expected constraint draft, got {other:?}"),
        }

        let index_draft = EntityDraft::Index {
            schema: name("sales"),
            table: name("orders"),
            index: index.clone(),
        };
        match index_draft {
            EntityDraft::Index { index: carried, .. } => assert_eq!(carried, index),
            other => panic!("expected index draft, got {other:?}"),
        }

        let view_draft = EntityDraft::View {
            schema: name("sales"),
            view: view.clone(),
        };
        match view_draft {
            EntityDraft::View { view: carried, .. } => assert_eq!(carried, view),
            other => panic!("expected view draft, got {other:?}"),
        }

        let materialized_view_draft = EntityDraft::MaterializedView {
            schema: name("sales"),
            materialized_view: materialized_view.clone(),
        };
        match materialized_view_draft {
            EntityDraft::MaterializedView {
                materialized_view: carried,
                ..
            } => assert_eq!(carried, materialized_view),
            other => panic!("expected materialized-view draft, got {other:?}"),
        }

        let function_draft = EntityDraft::Function {
            schema: name("sales"),
            function: function.clone(),
        };
        match function_draft {
            EntityDraft::Function {
                function: carried, ..
            } => assert_eq!(carried, function),
            other => panic!("expected function draft, got {other:?}"),
        }

        let procedure_draft = EntityDraft::Procedure {
            schema: name("sales"),
            procedure: procedure.clone(),
        };
        match procedure_draft {
            EntityDraft::Procedure {
                procedure: carried, ..
            } => assert_eq!(carried, procedure),
            other => panic!("expected procedure draft, got {other:?}"),
        }

        let trigger_draft = EntityDraft::Trigger {
            schema: name("sales"),
            table: name("orders"),
            trigger: trigger.clone(),
        };
        match trigger_draft {
            EntityDraft::Trigger {
                trigger: carried, ..
            } => assert_eq!(carried, trigger),
            other => panic!("expected trigger draft, got {other:?}"),
        }

        let sequence_draft = EntityDraft::Sequence {
            schema: name("sales"),
            sequence: sequence.clone(),
        };
        match sequence_draft {
            EntityDraft::Sequence {
                sequence: carried, ..
            } => assert_eq!(carried, sequence),
            other => panic!("expected sequence draft, got {other:?}"),
        }

        let enum_draft = EntityDraft::Enum {
            schema: name("sales"),
            enum_type: enum_type.clone(),
        };
        match enum_draft {
            EntityDraft::Enum {
                enum_type: carried, ..
            } => assert_eq!(carried, enum_type),
            other => panic!("expected enum draft, got {other:?}"),
        }

        let domain_draft = EntityDraft::Domain {
            schema: name("sales"),
            domain_type: domain_type.clone(),
        };
        match domain_draft {
            EntityDraft::Domain {
                domain_type: carried,
                ..
            } => assert_eq!(carried, domain_type),
            other => panic!("expected domain draft, got {other:?}"),
        }

        let composite_draft = EntityDraft::Composite {
            schema: name("sales"),
            composite_type: composite_type.clone(),
        };
        match composite_draft {
            EntityDraft::Composite {
                composite_type: carried,
                ..
            } => assert_eq!(carried, composite_type),
            other => panic!("expected composite draft, got {other:?}"),
        }

        let extension_draft = EntityDraft::Extension(extension.clone());
        match extension_draft {
            EntityDraft::Extension(carried) => assert_eq!(carried, extension),
            other => panic!("expected extension draft, got {other:?}"),
        }

        let partition_draft = EntityDraft::Partition {
            schema: name("sales"),
            parent_table: name("orders"),
            partition: partition.clone(),
        };
        match partition_draft {
            EntityDraft::Partition {
                parent_table,
                partition: carried,
                ..
            } => {
                assert_eq!(parent_table.as_str(), "orders");
                assert_eq!(carried, partition);
                assert!(carried.partition_membership().is_some());
            }
            other => panic!("expected partition draft, got {other:?}"),
        }

        let policy_draft = EntityDraft::RlsPolicy {
            schema: name("sales"),
            table: name("orders"),
            policy: policy.clone(),
        };
        match policy_draft {
            EntityDraft::RlsPolicy {
                policy: carried, ..
            } => assert_eq!(carried, policy),
            other => panic!("expected rls-policy draft, got {other:?}"),
        }
    }

    #[test]
    fn table_scoped_kinds_require_a_parent_table_on_entity_ref() {
        for &kind in EntityKind::ALL {
            if !kind.is_table_scoped() {
                continue;
            }
            assert_eq!(
                EntityRef::new(name("sales"), name("id"), kind),
                Err(EntityRefError::ParentTableRequired { kind })
            );
            let target =
                EntityRef::with_parent_table(name("sales"), name("orders"), name("id"), kind)
                    .unwrap();
            assert_eq!(
                target.parent_table().map(ObjectName::as_str),
                Some("orders")
            );
        }
    }

    #[test]
    fn schema_scoped_kinds_reject_a_parent_table_on_entity_ref() {
        for &kind in EntityKind::ALL {
            if kind.is_table_scoped() {
                continue;
            }
            assert_eq!(
                EntityRef::with_parent_table(name("sales"), name("orders"), name("target"), kind),
                Err(EntityRefError::ParentTableNotApplicable { kind })
            );
            if kind == EntityKind::Schema {
                assert_eq!(
                    EntityRef::new(name("sales"), name("target"), kind),
                    Err(EntityRefError::SchemaIdentityMismatch)
                );
                assert!(
                    EntityRef::for_schema(name("sales"))
                        .parent_table()
                        .is_none()
                );
            } else {
                let target = EntityRef::new(name("sales"), name("target"), kind).unwrap();
                assert!(target.parent_table().is_none());
            }
        }
    }

    #[test]
    fn table_scoped_drafts_carry_parent_table_context() {
        for &kind in EntityKind::ALL {
            let draft = draft_for(kind);
            if kind.is_table_scoped() {
                assert_eq!(
                    draft.parent_table().map(ObjectName::as_str),
                    Some("orders"),
                    "{kind:?} draft must carry the parent table"
                );
            } else {
                assert!(
                    draft.parent_table().is_none(),
                    "{kind:?} draft must not invent a parent table"
                );
            }
        }
    }

    #[test]
    fn schema_entity_ref_uses_the_schema_name_for_both_fields() {
        let target = EntityRef::for_schema(name("hr"));
        assert_eq!(target.kind(), EntityKind::Schema);
        assert_eq!(target.schema().as_str(), "hr");
        assert_eq!(target.name().as_str(), "hr");
        assert!(target.parent_table().is_none());
    }

    #[test]
    fn schema_kind_cannot_be_built_through_new() {
        assert_eq!(
            EntityRef::new(name("sales"), name("hr"), EntityKind::Schema),
            Err(EntityRefError::SchemaIdentityMismatch)
        );
        assert_eq!(
            EntityRef::new(name("sales"), name("sales"), EntityKind::Schema),
            Err(EntityRefError::SchemaIdentityMismatch),
            "even a matching pair must go through for_schema"
        );
    }
}
