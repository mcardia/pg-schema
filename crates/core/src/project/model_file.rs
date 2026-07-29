//! The per-schema model file's canonical JSON shape
//! (`docs/reference/model-files.md`'s Per-schema model file section and
//! everything Entity type reference defines) — one private DTO struct per
//! entity, each field-ordered exactly as that document's own field
//! tables, converted from `crate::model` accessors by a pure mapping
//! function per entity (`super`'s own module docs: "Domain types stay
//! serde-free; only this module's own DTOs derive it").
//!
//! [`ConstraintDto`] is the one shape whose field *set* depends on a
//! discriminator (`kind`) rather than always carrying every field
//! nullable — model-files.md: "a JSON constraint object does not carry,
//! say, `referencedTable` unless `kind` is `"foreignKey"`". Its
//! hand-written [`serde::Serialize`] impl delegates to whichever
//! per-`kind` struct [`constraint_dto`] built, so every kind still
//! serializes as an ordinary derived struct (declaration-order fields,
//! `super`'s own module docs) with no reliance on `serde`'s internally
//! tagged/`flatten` machinery.

use crate::model::{
    Argument, ArgumentMode, CheckOption, Column, CompositeAttribute, CompositeType, Constraint,
    ConstraintKind, DomainCheckConstraint, DomainType, EnumType, ExclusionElement, Function,
    IdentityGeneration, IdentitySequence, Index, IndexColumn, MatchType, MaterializedView,
    NullsOrder, ParallelSafety, PartitionStrategy, PolicyCommand, Procedure, ReferentialAction,
    RlsPolicy, RoutineSecurity, SchemaModel, Sequence, SortOrder, Table, Trigger, TriggerEvent,
    TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
};
use serde::{Serialize, Serializer};
use std::collections::BTreeMap;

use super::canonical_json;
use super::reference_dto::{ReferenceDto, reference_dto};

// ---------------------------------------------------------------------
// Top-level per-schema model file
// ---------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SchemaModelFileDto {
    format_version: u32,
    id: String,
    name: String,
    comment: Option<String>,
    sequences: Vec<SequenceDto>,
    enum_types: Vec<EnumTypeDto>,
    domain_types: Vec<DomainTypeDto>,
    composite_types: Vec<CompositeTypeDto>,
    tables: Vec<TableDto>,
    views: Vec<ViewDto>,
    materialized_views: Vec<MaterializedViewDto>,
    functions: Vec<FunctionDto>,
    procedures: Vec<ProcedureDto>,
}

/// Renders one schema's own model file as canonical JSON — the
/// per-schema counterpart of `manifest::manifest_json`/
/// `layout_file::layout_json`.
pub(super) fn schema_model_to_json(schema: &SchemaModel) -> String {
    canonical_json(&SchemaModelFileDto {
        format_version: super::FORMAT_VERSION,
        id: schema.id().as_str().to_string(),
        name: schema.name().as_str().to_string(),
        comment: schema.comment().map(str::to_string),
        sequences: schema.sequences().iter().map(sequence_dto).collect(),
        enum_types: schema.enum_types().iter().map(enum_type_dto).collect(),
        domain_types: schema.domain_types().iter().map(domain_type_dto).collect(),
        composite_types: schema
            .composite_types()
            .iter()
            .map(composite_type_dto)
            .collect(),
        tables: schema.tables().iter().map(table_dto).collect(),
        views: schema.views().iter().map(view_dto).collect(),
        materialized_views: schema
            .materialized_views()
            .iter()
            .map(materialized_view_dto)
            .collect(),
        functions: schema.functions().iter().map(function_dto).collect(),
        procedures: schema.procedures().iter().map(procedure_dto).collect(),
    })
}

// ---------------------------------------------------------------------
// Sequence
// ---------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SequenceDto {
    id: String,
    name: String,
    data_type: String,
    unlogged: bool,
    start_value: i64,
    increment_by: i64,
    min_value: i64,
    max_value: i64,
    cache_size: i64,
    cycle: bool,
    owned_by: Option<ReferenceDto>,
    comment: Option<String>,
}

fn sequence_dto(sequence: &Sequence) -> SequenceDto {
    SequenceDto {
        id: sequence.id().as_str().to_string(),
        name: sequence.name().as_str().to_string(),
        data_type: sequence.data_type().as_str().to_string(),
        unlogged: sequence.unlogged(),
        start_value: sequence.start_value(),
        increment_by: sequence.increment_by(),
        min_value: sequence.min_value(),
        max_value: sequence.max_value(),
        cache_size: sequence.cache_size(),
        cycle: sequence.cycle(),
        owned_by: sequence.owned_by().map(reference_dto),
        comment: sequence.comment().map(str::to_string),
    }
}

// ---------------------------------------------------------------------
// Data types: enum, domain, composite
// ---------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EnumTypeDto {
    id: String,
    name: String,
    values: Vec<String>,
    comment: Option<String>,
}

fn enum_type_dto(enum_type: &EnumType) -> EnumTypeDto {
    EnumTypeDto {
        id: enum_type.id().as_str().to_string(),
        name: enum_type.name().as_str().to_string(),
        values: enum_type.values().to_vec(),
        comment: enum_type.comment().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DomainCheckConstraintDto {
    name: Option<String>,
    expression: String,
    not_valid: bool,
}

fn domain_check_constraint_dto(check: &DomainCheckConstraint) -> DomainCheckConstraintDto {
    DomainCheckConstraintDto {
        name: check.name().map(|name| name.as_str().to_string()),
        expression: check.expression().to_string(),
        not_valid: check.not_valid(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DomainTypeDto {
    id: String,
    name: String,
    base_type: String,
    collation: Option<String>,
    not_null: bool,
    default_expression: Option<String>,
    check_constraints: Vec<DomainCheckConstraintDto>,
    comment: Option<String>,
}

fn domain_type_dto(domain: &DomainType) -> DomainTypeDto {
    DomainTypeDto {
        id: domain.id().as_str().to_string(),
        name: domain.name().as_str().to_string(),
        base_type: domain.base_type().as_str().to_string(),
        collation: domain.collation().map(str::to_string),
        not_null: domain.not_null(),
        default_expression: domain.default_expression().map(str::to_string),
        check_constraints: domain
            .check_constraints()
            .iter()
            .map(domain_check_constraint_dto)
            .collect(),
        comment: domain.comment().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CompositeAttributeDto {
    name: String,
    data_type: String,
    collation: Option<String>,
    comment: Option<String>,
}

fn composite_attribute_dto(attribute: &CompositeAttribute) -> CompositeAttributeDto {
    CompositeAttributeDto {
        name: attribute.name().as_str().to_string(),
        data_type: attribute.data_type().as_str().to_string(),
        collation: attribute.collation().map(str::to_string),
        comment: attribute.comment().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CompositeTypeDto {
    id: String,
    name: String,
    attributes: Vec<CompositeAttributeDto>,
    comment: Option<String>,
}

fn composite_type_dto(composite: &CompositeType) -> CompositeTypeDto {
    CompositeTypeDto {
        id: composite.id().as_str().to_string(),
        name: composite.name().as_str().to_string(),
        attributes: composite
            .attributes()
            .iter()
            .map(composite_attribute_dto)
            .collect(),
        comment: composite.comment().map(str::to_string),
    }
}

// ---------------------------------------------------------------------
// Table, Column
// ---------------------------------------------------------------------

fn partition_strategy_str(strategy: PartitionStrategy) -> &'static str {
    match strategy {
        PartitionStrategy::Range => "range",
        PartitionStrategy::List => "list",
        PartitionStrategy::Hash => "hash",
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TableDto {
    id: String,
    name: String,
    comment: Option<String>,
    unlogged: bool,
    columns: Vec<ColumnDto>,
    constraints: Vec<ConstraintDto>,
    indexes: Vec<IndexDto>,
    triggers: Vec<TriggerDto>,
    row_security_enabled: bool,
    row_security_forced: bool,
    rls_policies: Vec<RlsPolicyDto>,
    partition_strategy: Option<&'static str>,
    partition_key: Option<Vec<String>>,
    partition_of: Option<ReferenceDto>,
    partition_bound: Option<String>,
    is_default_partition: bool,
}

fn table_dto(table: &Table) -> TableDto {
    TableDto {
        id: table.id().as_str().to_string(),
        name: table.name().as_str().to_string(),
        comment: table.comment().map(str::to_string),
        unlogged: table.unlogged(),
        columns: table.columns().iter().map(column_dto).collect(),
        constraints: table.constraints().iter().map(constraint_dto).collect(),
        indexes: table.indexes().iter().map(index_dto).collect(),
        triggers: table.triggers().iter().map(trigger_dto).collect(),
        row_security_enabled: table.row_security().enabled(),
        row_security_forced: table.row_security().forced(),
        rls_policies: table.rls_policies().iter().map(rls_policy_dto).collect(),
        partition_strategy: table.partition_strategy().map(partition_strategy_str),
        partition_key: table.partition_key().map(<[String]>::to_vec),
        partition_of: table.partition_of().map(reference_dto),
        partition_bound: table.partition_bound().map(str::to_string),
        is_default_partition: table.is_default_partition(),
    }
}

fn identity_generation_str(generation: IdentityGeneration) -> &'static str {
    match generation {
        IdentityGeneration::Always => "always",
        IdentityGeneration::ByDefault => "byDefault",
    }
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct IdentitySequenceDto {
    data_type: String,
    unlogged: bool,
    start_value: i64,
    increment_by: i64,
    min_value: i64,
    max_value: i64,
    cache_size: i64,
    cycle: bool,
}

fn identity_sequence_dto(sequence: &IdentitySequence) -> IdentitySequenceDto {
    IdentitySequenceDto {
        data_type: sequence.data_type().as_str().to_string(),
        unlogged: sequence.unlogged(),
        start_value: sequence.start_value(),
        increment_by: sequence.increment_by(),
        min_value: sequence.min_value(),
        max_value: sequence.max_value(),
        cache_size: sequence.cache_size(),
        cycle: sequence.cycle(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ColumnDto {
    id: String,
    name: String,
    data_type: String,
    collation: Option<String>,
    not_null: bool,
    default_expression: Option<String>,
    identity_generation: Option<&'static str>,
    identity_sequence: Option<IdentitySequenceDto>,
    generated_expression: Option<String>,
    comment: Option<String>,
}

fn column_dto(column: &Column) -> ColumnDto {
    // `ColumnGenerationRule` groups `defaultExpression`/`identityGeneration`/
    // `identitySequence`/`generatedExpression` for mutual exclusivity
    // (`column.rs`'s own module docs); `Column`'s own accessors already
    // project the internal enum back onto the four flat, always-present
    // JSON fields this DTO carries, so no match on the enum is needed here.
    ColumnDto {
        id: column.id().as_str().to_string(),
        name: column.name().as_str().to_string(),
        data_type: column.data_type().as_str().to_string(),
        collation: column.collation().map(str::to_string),
        not_null: column.not_null(),
        default_expression: column.default_expression().map(str::to_string),
        identity_generation: column.identity_generation().map(identity_generation_str),
        identity_sequence: column.identity_sequence().map(identity_sequence_dto),
        generated_expression: column.generated_expression().map(str::to_string),
        comment: column.comment().map(str::to_string),
    }
}

// ---------------------------------------------------------------------
// Column-or-expression targets shared by Index and Constraint::Exclusion
// ---------------------------------------------------------------------

fn sort_order_str(order: SortOrder) -> &'static str {
    match order {
        SortOrder::Asc => "asc",
        SortOrder::Desc => "desc",
    }
}

fn nulls_order_str(order: NullsOrder) -> &'static str {
    match order {
        NullsOrder::First => "first",
        NullsOrder::Last => "last",
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct IndexColumnDto {
    column: Option<String>,
    expression: Option<String>,
    operator_class: Option<String>,
    operator_class_parameters: Option<BTreeMap<String, String>>,
    sort_order: Option<&'static str>,
    nulls_order: Option<&'static str>,
    collation: Option<String>,
}

fn index_column_dto(column: &IndexColumn) -> IndexColumnDto {
    IndexColumnDto {
        column: column.target().column().map(str::to_string),
        expression: column.target().expression().map(str::to_string),
        operator_class: column.operator_class().map(str::to_string),
        operator_class_parameters: column.operator_class_parameters().cloned(),
        sort_order: column.sort_order().map(sort_order_str),
        nulls_order: column.nulls_order().map(nulls_order_str),
        collation: column.collation().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExclusionElementDto {
    column: Option<String>,
    expression: Option<String>,
    operator_class: Option<String>,
    operator_class_parameters: Option<BTreeMap<String, String>>,
    sort_order: Option<&'static str>,
    nulls_order: Option<&'static str>,
    collation: Option<String>,
    operator: String,
}

fn exclusion_element_dto(element: &ExclusionElement) -> ExclusionElementDto {
    ExclusionElementDto {
        column: element.target().column().map(str::to_string),
        expression: element.target().expression().map(str::to_string),
        operator_class: element.operator_class().map(str::to_string),
        operator_class_parameters: element.operator_class_parameters().cloned(),
        sort_order: element.sort_order().map(sort_order_str),
        nulls_order: element.nulls_order().map(nulls_order_str),
        collation: element.collation().map(str::to_string),
        operator: element.operator().to_string(),
    }
}

// ---------------------------------------------------------------------
// Index
// ---------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct IndexDto {
    id: String,
    name: String,
    unique: bool,
    method: String,
    columns: Vec<IndexColumnDto>,
    include: Vec<String>,
    nulls_not_distinct: bool,
    predicate: Option<String>,
}

fn index_dto(index: &Index) -> IndexDto {
    IndexDto {
        id: index.id().as_str().to_string(),
        name: index.name().as_str().to_string(),
        unique: index.unique(),
        method: index.method().as_str().to_string(),
        columns: index.columns().iter().map(index_column_dto).collect(),
        include: index.include().to_vec(),
        nulls_not_distinct: index.nulls_not_distinct(),
        predicate: index.predicate().map(str::to_string),
    }
}

// ---------------------------------------------------------------------
// Constraint — one shape per `kind` (module docs above)
// ---------------------------------------------------------------------

fn referential_action_str(action: ReferentialAction) -> &'static str {
    match action {
        ReferentialAction::NoAction => "noAction",
        ReferentialAction::Restrict => "restrict",
        ReferentialAction::Cascade => "cascade",
        ReferentialAction::SetNull => "setNull",
        ReferentialAction::SetDefault => "setDefault",
    }
}

fn match_type_str(match_type: MatchType) -> &'static str {
    match match_type {
        MatchType::Simple => "simple",
        MatchType::Full => "full",
        MatchType::Partial => "partial",
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PrimaryKeyConstraintDto {
    id: String,
    name: String,
    kind: &'static str,
    columns: Vec<String>,
    include: Vec<String>,
    deferrable: bool,
    initially_deferred: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UniqueConstraintDto {
    id: String,
    name: String,
    kind: &'static str,
    columns: Vec<String>,
    include: Vec<String>,
    nulls_not_distinct: bool,
    deferrable: bool,
    initially_deferred: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ForeignKeyConstraintDto {
    id: String,
    name: String,
    kind: &'static str,
    columns: Vec<String>,
    referenced_table: ReferenceDto,
    referenced_columns: Vec<String>,
    on_delete: &'static str,
    on_delete_set_columns: Option<Vec<String>>,
    on_update: &'static str,
    match_type: &'static str,
    deferrable: bool,
    initially_deferred: bool,
    not_valid: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckConstraintDto {
    id: String,
    name: String,
    kind: &'static str,
    expression: String,
    not_valid: bool,
    no_inherit: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExclusionConstraintDto {
    id: String,
    name: String,
    kind: &'static str,
    using: String,
    elements: Vec<ExclusionElementDto>,
    predicate: Option<String>,
    include: Vec<String>,
    deferrable: bool,
    initially_deferred: bool,
}

/// One shape with a `kind` discriminator (module docs above) — this
/// hand-written [`Serialize`] impl delegates to whichever per-`kind`
/// struct [`constraint_dto`] built, so key order always comes from an
/// ordinary derived struct's field declaration order, never from serde's
/// internally tagged/`flatten` machinery.
#[derive(Debug)]
enum ConstraintDto {
    PrimaryKey(PrimaryKeyConstraintDto),
    Unique(UniqueConstraintDto),
    ForeignKey(ForeignKeyConstraintDto),
    Check(CheckConstraintDto),
    Exclusion(ExclusionConstraintDto),
}

impl Serialize for ConstraintDto {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::PrimaryKey(dto) => dto.serialize(serializer),
            Self::Unique(dto) => dto.serialize(serializer),
            Self::ForeignKey(dto) => dto.serialize(serializer),
            Self::Check(dto) => dto.serialize(serializer),
            Self::Exclusion(dto) => dto.serialize(serializer),
        }
    }
}

fn constraint_dto(constraint: &Constraint) -> ConstraintDto {
    let id = constraint.id().as_str().to_string();
    let name = constraint.name().as_str().to_string();
    match constraint.kind() {
        ConstraintKind::PrimaryKey {
            columns,
            include,
            deferrability,
        } => ConstraintDto::PrimaryKey(PrimaryKeyConstraintDto {
            id,
            name,
            kind: "primaryKey",
            columns: columns.clone(),
            include: include.clone(),
            deferrable: deferrability.deferrable(),
            initially_deferred: deferrability.initially_deferred(),
        }),
        ConstraintKind::Unique {
            columns,
            include,
            nulls_not_distinct,
            deferrability,
        } => ConstraintDto::Unique(UniqueConstraintDto {
            id,
            name,
            kind: "unique",
            columns: columns.clone(),
            include: include.clone(),
            nulls_not_distinct: *nulls_not_distinct,
            deferrable: deferrability.deferrable(),
            initially_deferred: deferrability.initially_deferred(),
        }),
        ConstraintKind::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            on_delete,
            on_update,
            match_type,
            deferrability,
            not_valid,
        } => ConstraintDto::ForeignKey(ForeignKeyConstraintDto {
            id,
            name,
            kind: "foreignKey",
            columns: columns.clone(),
            referenced_table: reference_dto(referenced_table),
            referenced_columns: referenced_columns.clone(),
            on_delete: referential_action_str(on_delete.action()),
            on_delete_set_columns: on_delete.set_columns().map(<[String]>::to_vec),
            on_update: referential_action_str(*on_update),
            match_type: match_type_str(*match_type),
            deferrable: deferrability.deferrable(),
            initially_deferred: deferrability.initially_deferred(),
            not_valid: *not_valid,
        }),
        ConstraintKind::Check(details) => ConstraintDto::Check(CheckConstraintDto {
            id,
            name,
            kind: "check",
            expression: details.expression().to_string(),
            not_valid: details.not_valid(),
            no_inherit: details.no_inherit(),
        }),
        ConstraintKind::Exclusion {
            using,
            elements,
            predicate,
            include,
            deferrability,
        } => ConstraintDto::Exclusion(ExclusionConstraintDto {
            id,
            name,
            kind: "exclusion",
            using: using.as_str().to_string(),
            elements: elements.iter().map(exclusion_element_dto).collect(),
            predicate: predicate.clone(),
            include: include.clone(),
            deferrable: deferrability.deferrable(),
            initially_deferred: deferrability.initially_deferred(),
        }),
    }
}

// ---------------------------------------------------------------------
// Trigger
// ---------------------------------------------------------------------

fn trigger_timing_str(timing: TriggerTiming) -> &'static str {
    match timing {
        TriggerTiming::Before => "before",
        TriggerTiming::After => "after",
        TriggerTiming::InsteadOf => "insteadOf",
    }
}

fn trigger_event_str(event: TriggerEvent) -> &'static str {
    match event {
        TriggerEvent::Insert => "insert",
        TriggerEvent::Update => "update",
        TriggerEvent::Delete => "delete",
        TriggerEvent::Truncate => "truncate",
    }
}

fn trigger_level_str(level: TriggerLevel) -> &'static str {
    match level {
        TriggerLevel::Row => "row",
        TriggerLevel::Statement => "statement",
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TriggerDto {
    id: String,
    name: String,
    timing: &'static str,
    events: Vec<&'static str>,
    level: &'static str,
    function: ReferenceDto,
    arguments: Vec<String>,
    columns: Option<Vec<String>>,
    when_expression: Option<String>,
    old_transition_table_name: Option<String>,
    new_transition_table_name: Option<String>,
    enabled: bool,
    is_constraint_trigger: bool,
    deferrable: bool,
    initially_deferred: bool,
    constraint_table: Option<ReferenceDto>,
    comment: Option<String>,
}

fn trigger_dto(trigger: &Trigger) -> TriggerDto {
    TriggerDto {
        id: trigger.id().as_str().to_string(),
        name: trigger.name().as_str().to_string(),
        timing: trigger_timing_str(trigger.timing()),
        events: trigger
            .events()
            .iter()
            .copied()
            .map(trigger_event_str)
            .collect(),
        level: trigger_level_str(trigger.level()),
        function: reference_dto(trigger.function()),
        arguments: trigger.arguments().to_vec(),
        columns: trigger.columns().map(<[String]>::to_vec),
        when_expression: trigger.when_expression().map(str::to_string),
        old_transition_table_name: trigger
            .old_transition_table_name()
            .map(|name| name.as_str().to_string()),
        new_transition_table_name: trigger
            .new_transition_table_name()
            .map(|name| name.as_str().to_string()),
        enabled: trigger.enabled(),
        is_constraint_trigger: trigger.is_constraint_trigger(),
        deferrable: trigger.deferrable(),
        initially_deferred: trigger.initially_deferred(),
        constraint_table: trigger.constraint_table().map(reference_dto),
        comment: trigger.comment().map(str::to_string),
    }
}

// ---------------------------------------------------------------------
// Row-level security policy
// ---------------------------------------------------------------------

fn policy_command_str(command: PolicyCommand) -> &'static str {
    match command {
        PolicyCommand::All => "all",
        PolicyCommand::Select => "select",
        PolicyCommand::Insert => "insert",
        PolicyCommand::Update => "update",
        PolicyCommand::Delete => "delete",
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RlsPolicyDto {
    id: String,
    name: String,
    permissive: bool,
    command: &'static str,
    roles: Vec<String>,
    using_expression: Option<String>,
    with_check_expression: Option<String>,
    comment: Option<String>,
}

fn rls_policy_dto(policy: &RlsPolicy) -> RlsPolicyDto {
    RlsPolicyDto {
        id: policy.id().as_str().to_string(),
        name: policy.name().as_str().to_string(),
        permissive: policy.permissive(),
        command: policy_command_str(policy.command()),
        roles: policy.roles().to_vec(),
        using_expression: policy.using_expression().map(str::to_string),
        with_check_expression: policy.with_check_expression().map(str::to_string),
        comment: policy.comment().map(str::to_string),
    }
}

// ---------------------------------------------------------------------
// View, Materialized view
// ---------------------------------------------------------------------

fn check_option_str(option: CheckOption) -> &'static str {
    match option {
        CheckOption::Cascaded => "cascaded",
        CheckOption::Local => "local",
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewColumnDto {
    name: String,
    data_type: String,
    comment: Option<String>,
}

fn view_column_dto(column: &ViewColumn) -> ViewColumnDto {
    ViewColumnDto {
        name: column.name().as_str().to_string(),
        data_type: column.data_type().as_str().to_string(),
        comment: column.comment().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewDto {
    id: String,
    name: String,
    columns: Vec<ViewColumnDto>,
    definition: String,
    dependencies: Vec<ReferenceDto>,
    check_option: Option<&'static str>,
    security_barrier: bool,
    security_invoker: bool,
    comment: Option<String>,
}

fn view_dto(view: &View) -> ViewDto {
    ViewDto {
        id: view.id().as_str().to_string(),
        name: view.name().as_str().to_string(),
        columns: view.columns().iter().map(view_column_dto).collect(),
        definition: view.definition().as_str().to_string(),
        dependencies: view.dependencies().iter().map(reference_dto).collect(),
        check_option: view.check_option().map(check_option_str),
        security_barrier: view.security_barrier(),
        security_invoker: view.security_invoker(),
        comment: view.comment().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MaterializedViewDto {
    id: String,
    name: String,
    columns: Vec<ViewColumnDto>,
    definition: String,
    dependencies: Vec<ReferenceDto>,
    populated: bool,
    indexes: Vec<IndexDto>,
    comment: Option<String>,
}

fn materialized_view_dto(view: &MaterializedView) -> MaterializedViewDto {
    MaterializedViewDto {
        id: view.id().as_str().to_string(),
        name: view.name().as_str().to_string(),
        columns: view.columns().iter().map(view_column_dto).collect(),
        definition: view.definition().as_str().to_string(),
        dependencies: view.dependencies().iter().map(reference_dto).collect(),
        populated: view.populated(),
        indexes: view.indexes().iter().map(index_dto).collect(),
        comment: view.comment().map(str::to_string),
    }
}

// ---------------------------------------------------------------------
// Function, Procedure
// ---------------------------------------------------------------------

fn argument_mode_str(mode: ArgumentMode) -> &'static str {
    match mode {
        ArgumentMode::In => "in",
        ArgumentMode::Out => "out",
        ArgumentMode::InOut => "inout",
        ArgumentMode::Variadic => "variadic",
        ArgumentMode::Table => "table",
    }
}

fn volatility_str(volatility: Volatility) -> &'static str {
    match volatility {
        Volatility::Immutable => "immutable",
        Volatility::Stable => "stable",
        Volatility::Volatile => "volatile",
    }
}

fn routine_security_str(security: RoutineSecurity) -> &'static str {
    match security {
        RoutineSecurity::Invoker => "invoker",
        RoutineSecurity::Definer => "definer",
    }
}

fn parallel_safety_str(safety: ParallelSafety) -> &'static str {
    match safety {
        ParallelSafety::Safe => "safe",
        ParallelSafety::Restricted => "restricted",
        ParallelSafety::Unsafe => "unsafe",
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArgumentDto {
    name: Option<String>,
    data_type: String,
    mode: &'static str,
    default_expression: Option<String>,
}

fn argument_dto(argument: &Argument) -> ArgumentDto {
    ArgumentDto {
        name: argument.name().map(|name| name.as_str().to_string()),
        data_type: argument.data_type().as_str().to_string(),
        mode: argument_mode_str(argument.mode()),
        default_expression: argument.default_expression().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FunctionDto {
    id: String,
    name: String,
    arguments: Vec<ArgumentDto>,
    return_type: String,
    returns_set: bool,
    language: String,
    volatility: &'static str,
    security: &'static str,
    config_parameters: Vec<String>,
    strict: bool,
    parallel_safety: &'static str,
    leakproof: bool,
    estimated_cost: f64,
    estimated_rows: f64,
    source_code: String,
    comment: Option<String>,
}

fn function_dto(function: &Function) -> FunctionDto {
    FunctionDto {
        id: function.id().as_str().to_string(),
        name: function.name().as_str().to_string(),
        arguments: function.arguments().iter().map(argument_dto).collect(),
        return_type: function.return_type().as_str().to_string(),
        returns_set: function.returns_set(),
        language: function.language().as_str().to_string(),
        volatility: volatility_str(function.volatility()),
        security: routine_security_str(function.security()),
        config_parameters: function.config_parameters().to_vec(),
        strict: function.strict(),
        parallel_safety: parallel_safety_str(function.parallel_safety()),
        leakproof: function.leakproof(),
        estimated_cost: function.estimated_cost(),
        estimated_rows: function.estimated_rows(),
        source_code: function.source_code().as_str().to_string(),
        comment: function.comment().map(str::to_string),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProcedureDto {
    id: String,
    name: String,
    arguments: Vec<ArgumentDto>,
    language: String,
    security: &'static str,
    config_parameters: Vec<String>,
    source_code: String,
    comment: Option<String>,
}

fn procedure_dto(procedure: &Procedure) -> ProcedureDto {
    ProcedureDto {
        id: procedure.id().as_str().to_string(),
        name: procedure.name().as_str().to_string(),
        arguments: procedure.arguments().iter().map(argument_dto).collect(),
        language: procedure.language().as_str().to_string(),
        security: routine_security_str(procedure.security()),
        config_parameters: procedure.config_parameters().to_vec(),
        source_code: procedure.source_code().as_str().to_string(),
        comment: procedure.comment().map(str::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AccessMethod, CheckConstraintDetails, ColumnGenerationRule, ColumnOrExpression, DataType,
        Deferrability, Definition, EntityId, Language, ObjectName, Reference, RowSecurity,
        SourceCode,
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

    fn empty_table(table_name: &str) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn a_schema() -> SchemaModel {
        SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            Some("Employees and departments".to_string()),
            vec![],
            vec![],
            vec![],
            vec![],
            vec![empty_table("employees")],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    #[test]
    fn stamps_format_version_1() {
        let json = schema_model_to_json(&a_schema());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["formatVersion"], 1);
    }

    #[test]
    fn ends_with_a_trailing_newline() {
        let json = schema_model_to_json(&a_schema());
        assert!(json.ends_with('\n'));
        assert!(!json.ends_with("\n\n"));
    }

    #[test]
    fn uses_two_space_indentation() {
        let json = schema_model_to_json(&a_schema());
        // The second line is the first nested field; model-files.md's own
        // fenced examples, and adapter-config's own convention, use two
        // spaces.
        let second_line = json.lines().nth(1).unwrap();
        assert!(second_line.starts_with("  \""), "got: {second_line:?}");
        assert!(!second_line.starts_with("   \""), "got: {second_line:?}");
    }

    #[test]
    fn top_level_key_order_matches_the_per_schema_model_file_field_table() {
        let json = schema_model_to_json(&a_schema());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "formatVersion",
                "id",
                "name",
                "comment",
                "sequences",
                "enumTypes",
                "domainTypes",
                "compositeTypes",
                "tables",
                "views",
                "materializedViews",
                "functions",
                "procedures",
            ]
        );
    }

    #[test]
    fn preserves_table_array_order_exactly_as_given() {
        let schema = SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![empty_table("b"), empty_table("a")],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let json = schema_model_to_json(&schema);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let table_names: Vec<&str> = value["tables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            table_names,
            ["b", "a"],
            "the writer must never resort a table array it was given"
        );
    }

    #[test]
    fn a_primary_key_constraint_carries_only_its_own_kinds_fields() {
        let constraint = Constraint::new(
            id("con_pkey"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let json = canonical_json(&constraint_dto(&constraint));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "kind",
                "columns",
                "include",
                "deferrable",
                "initiallyDeferred"
            ]
        );
        assert_eq!(value["kind"], "primaryKey");
    }

    #[test]
    fn a_foreign_key_constraint_carries_the_documented_field_order() {
        let constraint = Constraint::new(
            id("con_fk"),
            name("departments_head_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["head_id".to_string()],
                referenced_table: Reference::new("hr.employees", false).unwrap(),
                referenced_columns: vec!["employee_id".to_string()],
                on_delete: crate::model::DeleteAction::SetNull { columns: None },
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let json = canonical_json(&constraint_dto(&constraint));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "kind",
                "columns",
                "referencedTable",
                "referencedColumns",
                "onDelete",
                "onDeleteSetColumns",
                "onUpdate",
                "matchType",
                "deferrable",
                "initiallyDeferred",
                "notValid",
            ]
        );
        assert_eq!(value["kind"], "foreignKey");
        assert_eq!(value["onDelete"], "setNull");
        assert_eq!(value["referencedTable"]["qualifiedName"], "hr.employees");
    }

    #[test]
    fn a_column_carries_its_identity_sequence_only_when_it_has_one() {
        let plain = Column::new(
            id("col_x"),
            name("x"),
            data_type("text"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );
        let plain_dto = column_dto(&plain);
        assert_eq!(plain_dto.identity_generation, None);
        assert_eq!(plain_dto.identity_sequence, None);

        let identity = Column::new(
            id("col_id"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::Identity(
                IdentityGeneration::Always,
                IdentitySequence::new(
                    data_type("integer"),
                    false,
                    1,
                    1,
                    1,
                    2_147_483_647,
                    1,
                    false,
                ),
            ),
            None,
        );
        let identity_dto = column_dto(&identity);
        assert_eq!(identity_dto.identity_generation, Some("always"));
        assert!(identity_dto.identity_sequence.is_some());
    }

    #[test]
    fn an_index_column_carries_exactly_one_of_column_or_expression() {
        let column = IndexColumn::new(
            ColumnOrExpression::Expression("lower(name)".to_string()),
            None,
            None,
            None,
            None,
        );
        let dto = index_column_dto(&column);
        assert_eq!(dto.expression.as_deref(), Some("lower(name)"));
        assert_eq!(dto.column, None);
    }

    #[test]
    fn an_index_uses_btree_method_and_the_documented_key_order() {
        let index = Index::new(
            id("idx_x"),
            name("x_idx"),
            true,
            AccessMethod::new("btree").unwrap(),
            vec![IndexColumn::new(
                ColumnOrExpression::Column("email".to_string()),
                None,
                None,
                None,
                None,
            )],
            vec![],
            false,
            None,
        );
        let json = canonical_json(&index_dto(&index));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "unique",
                "method",
                "columns",
                "include",
                "nullsNotDistinct",
                "predicate"
            ]
        );
    }

    #[test]
    fn a_view_carries_the_documented_key_order() {
        let view = View::new(
            id("vw_x"),
            name("x"),
            vec![],
            Definition::new("SELECT 1").unwrap(),
            vec![],
            None,
            false,
            false,
            None,
        );
        let json = canonical_json(&view_dto(&view));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "columns",
                "definition",
                "dependencies",
                "checkOption",
                "securityBarrier",
                "securityInvoker",
                "comment",
            ]
        );
    }

    #[test]
    fn a_function_carries_the_documented_key_order() {
        let function = Function::new(
            id("fn_x"),
            name("x"),
            vec![],
            data_type("integer"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Stable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 1").unwrap(),
            None,
        );
        let json = canonical_json(&function_dto(&function));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "arguments",
                "returnType",
                "returnsSet",
                "language",
                "volatility",
                "security",
                "configParameters",
                "strict",
                "parallelSafety",
                "leakproof",
                "estimatedCost",
                "estimatedRows",
                "sourceCode",
                "comment",
            ]
        );
    }

    #[test]
    fn a_64_bit_sequence_bound_serializes_as_an_exact_json_integer_never_a_rounded_double() {
        let sequence = Sequence::new(
            id("seq_x"),
            name("x"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
            None,
            None,
        );
        let json = canonical_json(&sequence_dto(&sequence));
        assert!(
            json.contains("9223372036854775807"),
            "an i64-typed field must never round-trip through f64: {json}"
        );
    }

    // ---------------------------------------------------------------
    // Key-order coverage for the remaining DTO shapes (cascade review
    // Finding 3): every shape below gets the same literal `.keys()`
    // assertion the six pre-existing tests above already use, each
    // checked against model-files.md's own field-table order for that
    // entity — a JSON Schema does not constrain key order, only field
    // presence/type, so this is the only place that order is proven.
    // ---------------------------------------------------------------

    #[test]
    fn a_sequence_carries_the_documented_key_order() {
        let sequence = Sequence::new(
            id("seq_x"),
            name("x"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            100,
            1,
            false,
            Some(Reference::new("sales.orders.order_id", false).unwrap()),
            None,
        );
        let json = canonical_json(&sequence_dto(&sequence));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "dataType",
                "unlogged",
                "startValue",
                "incrementBy",
                "minValue",
                "maxValue",
                "cacheSize",
                "cycle",
                "ownedBy",
                "comment",
            ]
        );
    }

    #[test]
    fn an_enum_type_carries_the_documented_key_order() {
        let enum_type = EnumType::new(
            id("enm_x"),
            name("x"),
            vec!["staff".to_string(), "manager".to_string()],
            None,
        );
        let json = canonical_json(&enum_type_dto(&enum_type));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["id", "name", "values", "comment"]);
    }

    #[test]
    fn a_domain_type_carries_the_documented_key_order() {
        let domain = DomainType::new(
            id("dom_x"),
            name("x"),
            data_type("citext"),
            None,
            false,
            None,
            vec![],
            None,
        );
        let json = canonical_json(&domain_type_dto(&domain));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "baseType",
                "collation",
                "notNull",
                "defaultExpression",
                "checkConstraints",
                "comment",
            ]
        );
    }

    #[test]
    fn a_composite_type_carries_the_documented_key_order() {
        let composite = CompositeType::new(id("cmp_x"), name("x"), vec![], None);
        let json = canonical_json(&composite_type_dto(&composite));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["id", "name", "attributes", "comment"]);
    }

    #[test]
    fn a_trigger_carries_the_documented_key_order() {
        let trigger = Trigger::new(
            id("trg_x"),
            name("x"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new("audit.log_change", true).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        let json = canonical_json(&trigger_dto(&trigger));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "timing",
                "events",
                "level",
                "function",
                "arguments",
                "columns",
                "whenExpression",
                "oldTransitionTableName",
                "newTransitionTableName",
                "enabled",
                "isConstraintTrigger",
                "deferrable",
                "initiallyDeferred",
                "constraintTable",
                "comment",
            ]
        );
    }

    #[test]
    fn an_rls_policy_carries_the_documented_key_order() {
        let policy = RlsPolicy::new(
            id("pol_x"),
            name("x"),
            true,
            PolicyCommand::Select,
            vec![],
            None,
            None,
            None,
        );
        let json = canonical_json(&rls_policy_dto(&policy));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "permissive",
                "command",
                "roles",
                "usingExpression",
                "withCheckExpression",
                "comment",
            ]
        );
    }

    #[test]
    fn a_materialized_view_carries_the_documented_key_order() {
        let materialized_view = MaterializedView::new(
            id("mvw_x"),
            name("x"),
            vec![],
            Definition::new("SELECT 1").unwrap(),
            vec![],
            false,
            vec![],
            None,
        );
        let json = canonical_json(&materialized_view_dto(&materialized_view));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "columns",
                "definition",
                "dependencies",
                "populated",
                "indexes",
                "comment",
            ]
        );
    }

    #[test]
    fn a_procedure_carries_the_documented_key_order() {
        let procedure = Procedure::new(
            id("prc_x"),
            name("x"),
            vec![],
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new("SELECT 1").unwrap(),
            None,
        );
        let json = canonical_json(&procedure_dto(&procedure));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "arguments",
                "language",
                "security",
                "configParameters",
                "sourceCode",
                "comment",
            ]
        );
    }

    #[test]
    fn a_unique_constraint_carries_the_documented_field_order() {
        let constraint = Constraint::new(
            id("con_unique"),
            name("orders_customer_unique"),
            ConstraintKind::Unique {
                columns: vec!["customer_id".to_string()],
                include: vec![],
                nulls_not_distinct: false,
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let json = canonical_json(&constraint_dto(&constraint));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "kind",
                "columns",
                "include",
                "nullsNotDistinct",
                "deferrable",
                "initiallyDeferred",
            ]
        );
        assert_eq!(value["kind"], "unique");
    }

    #[test]
    fn a_check_constraint_carries_the_documented_field_order() {
        let constraint = Constraint::new(
            id("con_check"),
            name("orders_total_check"),
            ConstraintKind::Check(CheckConstraintDetails::new("total >= 0", false, false).unwrap()),
        );
        let json = canonical_json(&constraint_dto(&constraint));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["id", "name", "kind", "expression", "notValid", "noInherit"]
        );
        assert_eq!(value["kind"], "check");
    }

    #[test]
    fn an_exclusion_constraint_carries_the_documented_field_order() {
        let constraint = Constraint::new(
            id("con_excl"),
            name("orders_excl"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column("customer_id".to_string()),
                    None,
                    None,
                    None,
                    None,
                    "=",
                )],
                predicate: None,
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let json = canonical_json(&constraint_dto(&constraint));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id",
                "name",
                "kind",
                "using",
                "elements",
                "predicate",
                "include",
                "deferrable",
                "initiallyDeferred",
            ]
        );
        assert_eq!(value["kind"], "exclusion");
    }
}
