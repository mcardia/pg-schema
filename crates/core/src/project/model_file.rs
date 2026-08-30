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
    AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, CheckOption, Column,
    ColumnGenerationRule, ColumnOrExpression, CompositeAttribute, CompositeType, Constraint,
    ConstraintKind, ConstraintTriggerDetails, DataType, Deferrability, Definition, DeleteAction,
    DomainCheckConstraint, DomainType, EntityId, EnumType, ExclusionElement, Function,
    IdentityGeneration, IdentitySequence, Index, IndexColumn, Language, MatchType,
    MaterializedView, NullsOrder, ObjectName, OperatorClass, ParallelSafety, PartitionMembership,
    PartitionStrategy, Partitioning, PolicyCommand, Procedure, ReferentialAction, RlsPolicy,
    RoutineSecurity, RowSecurity, SchemaModel, Sequence, SortOrder, SourceCode, Table, Trigger,
    TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
};
use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

use super::canonical_json;
use super::reference_dto::{ReferenceDto, ReferenceRead, reference_dto, reference_from_read};
use super::unknown_fields::{EntityKind, UnknownFields};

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
    /// This model file's own top-level unrecognized fields, keyed by this
    /// schema's own `id` (`EntityKind::SchemaModelFile` — distinct from
    /// the manifest's own `EntityKind::ManifestSchemaEntry` for the
    /// identical id string, `super::unknown_fields`'s own module docs).
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// Renders one schema's own model file as canonical JSON — the
/// per-schema counterpart of `manifest::manifest_json`/
/// `layout_file::layout_json`. `unknown` merges back every unrecognized
/// field a prior load captured anywhere in this schema's own model file
/// (`super::unknown_fields`'s own module docs) — an entity no longer
/// present in `schema` (deleted since it was loaded) simply never has its
/// captured fields looked up here, so they are not re-emitted
/// (Versioning policy: "the object it is attached to still exists").
pub(super) fn schema_model_to_json(schema: &SchemaModel, unknown: &UnknownFields) -> String {
    canonical_json(&SchemaModelFileDto {
        format_version: super::FORMAT_VERSION,
        id: schema.id().as_str().to_string(),
        name: schema.name().as_str().to_string(),
        comment: schema.comment().map(str::to_string),
        sequences: schema
            .sequences()
            .iter()
            .map(|sequence| sequence_dto(sequence, unknown))
            .collect(),
        enum_types: schema
            .enum_types()
            .iter()
            .map(|enum_type| enum_type_dto(enum_type, unknown))
            .collect(),
        domain_types: schema
            .domain_types()
            .iter()
            .map(|domain| domain_type_dto(domain, unknown))
            .collect(),
        composite_types: schema
            .composite_types()
            .iter()
            .map(|composite| composite_type_dto(composite, unknown))
            .collect(),
        tables: schema
            .tables()
            .iter()
            .map(|table| table_dto(table, unknown))
            .collect(),
        views: schema
            .views()
            .iter()
            .map(|view| view_dto(view, unknown))
            .collect(),
        materialized_views: schema
            .materialized_views()
            .iter()
            .map(|view| materialized_view_dto(view, unknown))
            .collect(),
        functions: schema
            .functions()
            .iter()
            .map(|function| function_dto(function, unknown))
            .collect(),
        procedures: schema
            .procedures()
            .iter()
            .map(|procedure| procedure_dto(procedure, unknown))
            .collect(),
        extra: unknown.entity_fields(EntityKind::SchemaModelFile, schema.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn sequence_dto(sequence: &Sequence, unknown: &UnknownFields) -> SequenceDto {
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
        extra: unknown.entity_fields(EntityKind::Sequence, sequence.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn enum_type_dto(enum_type: &EnumType, unknown: &UnknownFields) -> EnumTypeDto {
    EnumTypeDto {
        id: enum_type.id().as_str().to_string(),
        name: enum_type.name().as_str().to_string(),
        values: enum_type.values().to_vec(),
        comment: enum_type.comment().map(str::to_string),
        extra: unknown.entity_fields(EntityKind::EnumType, enum_type.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn domain_type_dto(domain: &DomainType, unknown: &UnknownFields) -> DomainTypeDto {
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
        extra: unknown.entity_fields(EntityKind::DomainType, domain.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn composite_type_dto(composite: &CompositeType, unknown: &UnknownFields) -> CompositeTypeDto {
    CompositeTypeDto {
        id: composite.id().as_str().to_string(),
        name: composite.name().as_str().to_string(),
        attributes: composite
            .attributes()
            .iter()
            .map(composite_attribute_dto)
            .collect(),
        comment: composite.comment().map(str::to_string),
        extra: unknown.entity_fields(EntityKind::CompositeType, composite.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn table_dto(table: &Table, unknown: &UnknownFields) -> TableDto {
    TableDto {
        id: table.id().as_str().to_string(),
        name: table.name().as_str().to_string(),
        comment: table.comment().map(str::to_string),
        unlogged: table.unlogged(),
        columns: table
            .columns()
            .iter()
            .map(|column| column_dto(column, unknown))
            .collect(),
        constraints: table
            .constraints()
            .iter()
            .map(|constraint| constraint_dto(constraint, unknown))
            .collect(),
        indexes: table
            .indexes()
            .iter()
            .map(|index| index_dto(index, unknown))
            .collect(),
        triggers: table
            .triggers()
            .iter()
            .map(|trigger| trigger_dto(trigger, unknown))
            .collect(),
        row_security_enabled: table.row_security().enabled(),
        row_security_forced: table.row_security().forced(),
        rls_policies: table
            .rls_policies()
            .iter()
            .map(|policy| rls_policy_dto(policy, unknown))
            .collect(),
        partition_strategy: table.partition_strategy().map(partition_strategy_str),
        partition_key: table.partition_key().map(<[String]>::to_vec),
        partition_of: table.partition_of().map(reference_dto),
        partition_bound: table.partition_bound().map(str::to_string),
        is_default_partition: table.is_default_partition(),
        extra: unknown.entity_fields(EntityKind::Table, table.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn column_dto(column: &Column, unknown: &UnknownFields) -> ColumnDto {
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
        extra: unknown.entity_fields(EntityKind::Column, column.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn index_dto(index: &Index, unknown: &UnknownFields) -> IndexDto {
    IndexDto {
        id: index.id().as_str().to_string(),
        name: index.name().as_str().to_string(),
        unique: index.unique(),
        method: index.method().as_str().to_string(),
        columns: index.columns().iter().map(index_column_dto).collect(),
        include: index.include().to_vec(),
        nulls_not_distinct: index.nulls_not_distinct(),
        predicate: index.predicate().map(str::to_string),
        extra: unknown.entity_fields(EntityKind::Index, index.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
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
    #[serde(flatten)]
    extra: Map<String, Value>,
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
    #[serde(flatten)]
    extra: Map<String, Value>,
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
    #[serde(flatten)]
    extra: Map<String, Value>,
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
    #[serde(flatten)]
    extra: Map<String, Value>,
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

fn constraint_dto(constraint: &Constraint, unknown: &UnknownFields) -> ConstraintDto {
    let id = constraint.id().as_str().to_string();
    let name = constraint.name().as_str().to_string();
    // Every kind shares the same `EntityKind::Constraint` capture, keyed
    // by the constraint's own id regardless of which per-kind shape it
    // takes (`unknown_fields`'s own module docs: "there is one
    // constraint id regardless of kind").
    let extra = unknown.entity_fields(EntityKind::Constraint, &id);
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
            extra,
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
            extra,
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
            extra,
        }),
        ConstraintKind::Check(details) => ConstraintDto::Check(CheckConstraintDto {
            id,
            name,
            kind: "check",
            expression: details.expression().to_string(),
            not_valid: details.not_valid(),
            no_inherit: details.no_inherit(),
            extra,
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
            extra,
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn trigger_dto(trigger: &Trigger, unknown: &UnknownFields) -> TriggerDto {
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
        extra: unknown.entity_fields(EntityKind::Trigger, trigger.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn rls_policy_dto(policy: &RlsPolicy, unknown: &UnknownFields) -> RlsPolicyDto {
    RlsPolicyDto {
        id: policy.id().as_str().to_string(),
        name: policy.name().as_str().to_string(),
        permissive: policy.permissive(),
        command: policy_command_str(policy.command()),
        roles: policy.roles().to_vec(),
        using_expression: policy.using_expression().map(str::to_string),
        with_check_expression: policy.with_check_expression().map(str::to_string),
        comment: policy.comment().map(str::to_string),
        extra: unknown.entity_fields(EntityKind::RlsPolicy, policy.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn view_dto(view: &View, unknown: &UnknownFields) -> ViewDto {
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
        extra: unknown.entity_fields(EntityKind::View, view.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn materialized_view_dto(view: &MaterializedView, unknown: &UnknownFields) -> MaterializedViewDto {
    MaterializedViewDto {
        id: view.id().as_str().to_string(),
        name: view.name().as_str().to_string(),
        columns: view.columns().iter().map(view_column_dto).collect(),
        definition: view.definition().as_str().to_string(),
        dependencies: view.dependencies().iter().map(reference_dto).collect(),
        populated: view.populated(),
        indexes: view
            .indexes()
            .iter()
            .map(|index| index_dto(index, unknown))
            .collect(),
        comment: view.comment().map(str::to_string),
        extra: unknown.entity_fields(EntityKind::MaterializedView, view.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn function_dto(function: &Function, unknown: &UnknownFields) -> FunctionDto {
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
        extra: unknown.entity_fields(EntityKind::Function, function.id().as_str()),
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn procedure_dto(procedure: &Procedure, unknown: &UnknownFields) -> ProcedureDto {
    ProcedureDto {
        id: procedure.id().as_str().to_string(),
        name: procedure.name().as_str().to_string(),
        arguments: procedure.arguments().iter().map(argument_dto).collect(),
        language: procedure.language().as_str().to_string(),
        security: routine_security_str(procedure.security()),
        config_parameters: procedure.config_parameters().to_vec(),
        source_code: procedure.source_code().as_str().to_string(),
        comment: procedure.comment().map(str::to_string),
        extra: unknown.entity_fields(EntityKind::Procedure, procedure.id().as_str()),
    }
}

// =====================================================================
// Reader pass 2 (`specs/project-save-load/tasks.md` task 7): the inverse
// of everything above.
//
// One `#[derive(Deserialize)]` `*Read` struct per `*Dto` above (`super`'s
// own module docs: "the writer's own established per-entity-DTO
// convention"), each an owned counterpart -- `&'static str`-typed enum
// fields on the `*Dto` side become plain owned `String`s here, parsed
// against the identical closed set the matching `*_str` function above
// writes (a `*_from_str` inverse per enum, kept next to its own `*_str`
// sibling below each entity's DTOs) -- and a pure `*_from_read` function
// per entity turning it into the real `crate::model` domain type via the
// same constructors this file's own test fixtures already call
// (`model_file.rs`'s test module, and every `crate::model` entity's own
// `#[cfg(test)]` module).
//
// `Constraint` is the one shape whose `*Dto` side needed a hand-written
// `Serialize` impl instead of an ordinary derive (module docs above:
// "delegates to whichever per-`kind` struct `constraint_dto` built"). Its
// read side needs its own hand-written impl too, for a different reason:
// [`ConstraintKindRead`] is an internally tagged enum (`#[serde(tag =
// "kind")]`), and [`ConstraintRead`] originally flattened it onto its own
// `id`/`name` alongside a second, sibling `#[serde(flatten)] extra:
// Map<String, Value>` catch-all field -- two flatten fields on the same
// struct. Serde's flatten machinery buffers every field a struct's own
// named (non-flatten) fields did not claim into one shared pool, then
// deserializes *each* flatten field from that *entire* pool
// independently -- so the catch-all had no visibility into which keys
// the typed enum sibling already consumed, and captured every one of
// them as if unrecognized. Concretely: loading a schema-valid, unedited
// `primaryKey` constraint captured `columns`/`deferrable`/`include`/
// `initiallyDeferred`/`kind` into `extra` even though `kind` already
// owned every one of them, and the next save wrote each of those fields
// twice (the struct's own declared fields first, the stale captured copy
// last) -- which `serde_json`'s own last-wins duplicate-key parsing then
// silently resurrected on the *following* load, discarding any edit made
// to that constraint between the two saves. A struct cannot safely
// combine an internally tagged enum flatten with a catch-all `Map<String,
// Value>` flatten and expect the catch-all to exclude the enum's own
// consumed keys; [`ConstraintRead`]'s manual [`Deserialize`] impl below
// is the fix, not the enum/flatten declaration above (kept only for
// [`ConstraintKindRead`]'s own field parsing, never combined with a
// second flatten on the same struct again): deserialize the whole object
// into one flat [`Map`] first, take `id`/`name` out of it directly,
// deserialize [`ConstraintKindRead`] from a *clone* of what remains, then
// remove from the real map every key that parse just claimed --
// computed by re-serializing the parsed value and reading back its own
// key set (`kind` discriminator included) rather than a hand-maintained
// per-variant field list, so it can never drift from the enum's own
// field declarations. Whatever is left in the map afterwards is
// genuinely unrecognized by every one of the five shapes. This also
// lifts the "already-parsed `serde_json::Value`, not a forward-only byte
// stream" caveat the flatten-based approach needed: [`Map`]/[`Value`]
// deserialize generically from *any* `serde::Deserializer`, so this impl
// has no such restriction.
//
// Every fallible step here is a defensive `Result`, not an `expect` --
// `manifest.rs`'s own read-side module docs give the full rationale
// (`docs/reference/model-file.schema.json` already constrains every one
// of these fields, so none of this should ever actually fail against a
// file that already passed pass-1 schema validation, but trusting that
// alignment unconditionally is exactly the "version-skewed schema at
// runtime" caveat `docs/standards/logging-errors.md`'s narrow
// true-invariant permission names). `formatVersion` is deliberately not
// read here for the same reason as `manifest.rs`/`layout_file.rs`'s own
// read sides.
//
// Cross-file/cross-array semantic invariants (Manifest and Layout file:
// Invariants) are not this module's job either way -- see `super`'s own
// module docs; this file only turns one already-schema-valid model file
// into an already-valid `SchemaModel`, exactly as `schema_model_to_json`
// only turns one `SchemaModel` into JSON.

// ---------------------------------------------------------------------
// Sequence
// ---------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SequenceRead {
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
    owned_by: Option<ReferenceRead>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn sequence_from_read(read: SequenceRead, unknown: &mut UnknownFields) -> Result<Sequence, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Sequence, id.as_str(), read.extra);
    let owned_by = read
        .owned_by
        .map(|r| reference_from_read(r).map_err(|error| error.to_string()))
        .transpose()?;
    Ok(Sequence::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        DataType::new(read.data_type).map_err(|error| error.to_string())?,
        read.unlogged,
        read.start_value,
        read.increment_by,
        read.min_value,
        read.max_value,
        read.cache_size,
        read.cycle,
        owned_by,
        read.comment,
    ))
}

// ---------------------------------------------------------------------
// Data types: enum, domain, composite
// ---------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnumTypeRead {
    id: String,
    name: String,
    values: Vec<String>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn enum_type_from_read(
    read: EnumTypeRead,
    unknown: &mut UnknownFields,
) -> Result<EnumType, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::EnumType, id.as_str(), read.extra);
    Ok(EnumType::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.values,
        read.comment,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DomainCheckConstraintRead {
    name: Option<String>,
    expression: String,
    not_valid: bool,
}

fn domain_check_constraint_from_read(
    read: DomainCheckConstraintRead,
) -> Result<DomainCheckConstraint, String> {
    let name = read
        .name
        .map(ObjectName::new)
        .transpose()
        .map_err(|error| error.to_string())?;
    Ok(DomainCheckConstraint::new(
        name,
        read.expression,
        read.not_valid,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DomainTypeRead {
    id: String,
    name: String,
    base_type: String,
    collation: Option<String>,
    not_null: bool,
    default_expression: Option<String>,
    check_constraints: Vec<DomainCheckConstraintRead>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn domain_type_from_read(
    read: DomainTypeRead,
    unknown: &mut UnknownFields,
) -> Result<DomainType, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::DomainType, id.as_str(), read.extra);
    let check_constraints = read
        .check_constraints
        .into_iter()
        .map(domain_check_constraint_from_read)
        .collect::<Result<Vec<_>, String>>()?;
    Ok(DomainType::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        DataType::new(read.base_type).map_err(|error| error.to_string())?,
        read.collation,
        read.not_null,
        read.default_expression,
        check_constraints,
        read.comment,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompositeAttributeRead {
    name: String,
    data_type: String,
    collation: Option<String>,
    comment: Option<String>,
}

fn composite_attribute_from_read(
    read: CompositeAttributeRead,
) -> Result<CompositeAttribute, String> {
    Ok(CompositeAttribute::new(
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        DataType::new(read.data_type).map_err(|error| error.to_string())?,
        read.collation,
        read.comment,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompositeTypeRead {
    id: String,
    name: String,
    attributes: Vec<CompositeAttributeRead>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn composite_type_from_read(
    read: CompositeTypeRead,
    unknown: &mut UnknownFields,
) -> Result<CompositeType, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::CompositeType, id.as_str(), read.extra);
    let attributes = read
        .attributes
        .into_iter()
        .map(composite_attribute_from_read)
        .collect::<Result<Vec<_>, String>>()?;
    Ok(CompositeType::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        attributes,
        read.comment,
    ))
}

// ---------------------------------------------------------------------
// Table, Column
// ---------------------------------------------------------------------

fn partition_strategy_from_str(value: &str) -> Result<PartitionStrategy, String> {
    match value {
        "range" => Ok(PartitionStrategy::Range),
        "list" => Ok(PartitionStrategy::List),
        "hash" => Ok(PartitionStrategy::Hash),
        other => Err(format!("unrecognized partitionStrategy value {other:?}")),
    }
}

fn deferrability_from_read(deferrable: bool, initially_deferred: bool) -> Deferrability {
    if deferrable {
        Deferrability::Deferrable { initially_deferred }
    } else {
        Deferrability::NotDeferrable
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TableRead {
    id: String,
    name: String,
    comment: Option<String>,
    unlogged: bool,
    columns: Vec<ColumnRead>,
    constraints: Vec<ConstraintRead>,
    indexes: Vec<IndexRead>,
    triggers: Vec<TriggerRead>,
    row_security_enabled: bool,
    row_security_forced: bool,
    rls_policies: Vec<RlsPolicyRead>,
    partition_strategy: Option<String>,
    partition_key: Option<Vec<String>>,
    partition_of: Option<ReferenceRead>,
    partition_bound: Option<String>,
    is_default_partition: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// Rebuilds [`Table`]'s two partitioning facets from the five flat JSON
/// fields they stand in for (model-files.md's Table section:
/// `partitionKey`/`partitionBound` are each "null unless
/// partitionStrategy"/"partitionOf is set", and `isDefaultPartition` is
/// "true only for" a partition, i.e. only meaningful when `partitionOf`
/// is set). The JSON Schema has no `if`/`then` binding these pairs
/// together (unlike `identityGeneration`/`identitySequence`, module docs
/// on [`column_generation_rule_from_read`]), so a schema-valid file can
/// still set one side of a pair without the other; rather than silently
/// absorb that into a wrong default (an empty key, an empty bound, or a
/// dropped `isDefaultPartition`), each inconsistent shape is refused
/// here, the same defensive posture `column_generation_rule_from_read`
/// already applies to its own flattened, mutually exclusive fields.
fn table_from_read(read: TableRead, unknown: &mut UnknownFields) -> Result<Table, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Table, id.as_str(), read.extra);
    let partitioning = match (read.partition_strategy, read.partition_key) {
        (Some(strategy), Some(key)) => Some(Partitioning::new(
            partition_strategy_from_str(&strategy)?,
            key,
        )),
        (Some(_), None) => {
            return Err("partitionKey is required when partitionStrategy is set".to_string());
        }
        (None, Some(key)) if !key.is_empty() => {
            return Err("partitionStrategy is required when partitionKey has entries".to_string());
        }
        (None, _) => None,
    };
    let partition_membership = match read.partition_of {
        Some(parent) => {
            let bound = read
                .partition_bound
                .ok_or_else(|| "partitionBound is required when partitionOf is set".to_string())?;
            Some(PartitionMembership::new(
                reference_from_read(parent).map_err(|error| error.to_string())?,
                bound,
                read.is_default_partition,
            ))
        }
        None if read.is_default_partition => {
            return Err("partitionOf is required when isDefaultPartition is true".to_string());
        }
        None => None,
    };

    Ok(Table::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.comment,
        read.unlogged,
        read.columns
            .into_iter()
            .map(|column| column_from_read(column, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.constraints
            .into_iter()
            .map(|constraint| constraint_from_read(constraint, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.indexes
            .into_iter()
            .map(|index| index_from_read(index, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.triggers
            .into_iter()
            .map(|trigger| trigger_from_read(trigger, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        RowSecurity::new(read.row_security_enabled, read.row_security_forced),
        read.rls_policies
            .into_iter()
            .map(|policy| rls_policy_from_read(policy, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        partitioning,
        partition_membership,
    ))
}

fn identity_generation_from_str(value: &str) -> Result<IdentityGeneration, String> {
    match value {
        "always" => Ok(IdentityGeneration::Always),
        "byDefault" => Ok(IdentityGeneration::ByDefault),
        other => Err(format!("unrecognized identityGeneration value {other:?}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdentitySequenceRead {
    data_type: String,
    unlogged: bool,
    start_value: i64,
    increment_by: i64,
    min_value: i64,
    max_value: i64,
    cache_size: i64,
    cycle: bool,
}

fn identity_sequence_from_read(read: IdentitySequenceRead) -> Result<IdentitySequence, String> {
    Ok(IdentitySequence::new(
        DataType::new(read.data_type).map_err(|error| error.to_string())?,
        read.unlogged,
        read.start_value,
        read.increment_by,
        read.min_value,
        read.max_value,
        read.cache_size,
        read.cycle,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ColumnRead {
    id: String,
    name: String,
    data_type: String,
    collation: Option<String>,
    not_null: bool,
    default_expression: Option<String>,
    identity_generation: Option<String>,
    identity_sequence: Option<IdentitySequenceRead>,
    generated_expression: Option<String>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// Rebuilds [`ColumnGenerationRule`] from the four flat, mutually
/// exclusive JSON fields it stands in for (`column.rs`'s own module
/// docs) -- the one place this reader re-derives an "illegal states
/// unrepresentable" grouping from its flattened wire form, mirroring
/// [`table_from_read`]'s identical job for `Table`'s two partitioning
/// facets.
fn column_generation_rule_from_read(
    default_expression: Option<String>,
    identity_generation: Option<String>,
    identity_sequence: Option<IdentitySequenceRead>,
    generated_expression: Option<String>,
) -> Result<ColumnGenerationRule, String> {
    match (
        default_expression,
        identity_generation,
        generated_expression,
    ) {
        (None, None, None) => Ok(ColumnGenerationRule::None),
        (Some(expression), None, None) => Ok(ColumnGenerationRule::DefaultExpression(expression)),
        (None, Some(mode), None) => {
            let mode = identity_generation_from_str(&mode)?;
            let sequence = identity_sequence.ok_or_else(|| {
                "identitySequence is required when identityGeneration is set".to_string()
            })?;
            Ok(ColumnGenerationRule::Identity(
                mode,
                identity_sequence_from_read(sequence)?,
            ))
        }
        (None, None, Some(expression)) => Ok(ColumnGenerationRule::GeneratedExpression(expression)),
        _ => Err(
            "defaultExpression, identityGeneration, and generatedExpression are mutually exclusive"
                .to_string(),
        ),
    }
}

fn column_from_read(read: ColumnRead, unknown: &mut UnknownFields) -> Result<Column, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Column, id.as_str(), read.extra);
    let generation_rule = column_generation_rule_from_read(
        read.default_expression,
        read.identity_generation,
        read.identity_sequence,
        read.generated_expression,
    )?;
    Ok(Column::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        DataType::new(read.data_type).map_err(|error| error.to_string())?,
        read.collation,
        read.not_null,
        generation_rule,
        read.comment,
    ))
}

// ---------------------------------------------------------------------
// Column-or-expression targets shared by Index and Constraint::Exclusion
// ---------------------------------------------------------------------

fn sort_order_from_str(value: &str) -> Result<SortOrder, String> {
    match value {
        "asc" => Ok(SortOrder::Asc),
        "desc" => Ok(SortOrder::Desc),
        other => Err(format!("unrecognized sortOrder value {other:?}")),
    }
}

fn nulls_order_from_str(value: &str) -> Result<NullsOrder, String> {
    match value {
        "first" => Ok(NullsOrder::First),
        "last" => Ok(NullsOrder::Last),
        other => Err(format!("unrecognized nullsOrder value {other:?}")),
    }
}

fn column_or_expression_from_read(
    column: Option<String>,
    expression: Option<String>,
) -> Result<ColumnOrExpression, String> {
    match (column, expression) {
        (Some(column), None) => Ok(ColumnOrExpression::Column(column)),
        (None, Some(expression)) => Ok(ColumnOrExpression::Expression(expression)),
        _ => Err("exactly one of column/expression must be set".to_string()),
    }
}

fn operator_class_from_read(
    operator_class: Option<String>,
    operator_class_parameters: Option<BTreeMap<String, String>>,
) -> Option<OperatorClass> {
    operator_class
        .map(|name| OperatorClass::new(name, operator_class_parameters.unwrap_or_default()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexColumnRead {
    column: Option<String>,
    expression: Option<String>,
    operator_class: Option<String>,
    operator_class_parameters: Option<BTreeMap<String, String>>,
    sort_order: Option<String>,
    nulls_order: Option<String>,
    collation: Option<String>,
}

fn index_column_from_read(read: IndexColumnRead) -> Result<IndexColumn, String> {
    Ok(IndexColumn::new(
        column_or_expression_from_read(read.column, read.expression)?,
        operator_class_from_read(read.operator_class, read.operator_class_parameters),
        read.sort_order
            .as_deref()
            .map(sort_order_from_str)
            .transpose()?,
        read.nulls_order
            .as_deref()
            .map(nulls_order_from_str)
            .transpose()?,
        read.collation,
    ))
}

/// Also derives [`Serialize`], for the same reason as
/// [`super::reference_dto::ReferenceRead`] (its own doc comment):
/// `ConstraintRead`'s hand-written `Deserialize` impl below needs to
/// re-serialize a parsed `ConstraintKindRead::Exclusion` variant to
/// discover exactly which keys it consumed, and `elements` is that
/// variant's own field.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExclusionElementRead {
    column: Option<String>,
    expression: Option<String>,
    operator_class: Option<String>,
    operator_class_parameters: Option<BTreeMap<String, String>>,
    sort_order: Option<String>,
    nulls_order: Option<String>,
    collation: Option<String>,
    operator: String,
}

fn exclusion_element_from_read(read: ExclusionElementRead) -> Result<ExclusionElement, String> {
    Ok(ExclusionElement::new(
        column_or_expression_from_read(read.column, read.expression)?,
        operator_class_from_read(read.operator_class, read.operator_class_parameters),
        read.sort_order
            .as_deref()
            .map(sort_order_from_str)
            .transpose()?,
        read.nulls_order
            .as_deref()
            .map(nulls_order_from_str)
            .transpose()?,
        read.collation,
        read.operator,
    ))
}

// ---------------------------------------------------------------------
// Index
// ---------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexRead {
    id: String,
    name: String,
    unique: bool,
    method: String,
    columns: Vec<IndexColumnRead>,
    include: Vec<String>,
    nulls_not_distinct: bool,
    predicate: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn index_from_read(read: IndexRead, unknown: &mut UnknownFields) -> Result<Index, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Index, id.as_str(), read.extra);
    Ok(Index::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.unique,
        AccessMethod::new(read.method).map_err(|error| error.to_string())?,
        read.columns
            .into_iter()
            .map(index_column_from_read)
            .collect::<Result<Vec<_>, String>>()?,
        read.include,
        read.nulls_not_distinct,
        read.predicate,
    ))
}

// ---------------------------------------------------------------------
// Constraint -- one shape per `kind` (module docs above)
// ---------------------------------------------------------------------

fn referential_action_from_str(value: &str) -> Result<ReferentialAction, String> {
    match value {
        "noAction" => Ok(ReferentialAction::NoAction),
        "restrict" => Ok(ReferentialAction::Restrict),
        "cascade" => Ok(ReferentialAction::Cascade),
        "setNull" => Ok(ReferentialAction::SetNull),
        "setDefault" => Ok(ReferentialAction::SetDefault),
        other => Err(format!("unrecognized referential action value {other:?}")),
    }
}

/// `onDeleteSetColumns` (`columns`) is only meaningful alongside
/// `onDelete: "setNull"`/`"setDefault"` (model-files.md's Constraint
/// section: "`null` when `onDelete` is not `"setNull"`/`"setDefault"`").
/// The JSON Schema has no `if`/`then` forbidding a non-empty
/// `onDeleteSetColumns` on the other three `onDelete` values, so a
/// schema-valid file can still carry one; rather than silently drop it
/// (the `columns` argument was never read for those three arms), it is
/// refused here, the same defensive posture [`table_from_read`] applies
/// to its own flattened partitioning fields.
fn delete_action_from_read(
    on_delete: &str,
    columns: Option<Vec<String>>,
) -> Result<DeleteAction, String> {
    let has_set_columns = columns.as_ref().is_some_and(|columns| !columns.is_empty());
    match on_delete {
        "noAction" | "restrict" | "cascade" if has_set_columns => Err(
            "onDeleteSetColumns is only allowed when onDelete is setNull or setDefault".to_string(),
        ),
        "noAction" => Ok(DeleteAction::NoAction),
        "restrict" => Ok(DeleteAction::Restrict),
        "cascade" => Ok(DeleteAction::Cascade),
        "setNull" => Ok(DeleteAction::SetNull { columns }),
        "setDefault" => Ok(DeleteAction::SetDefault { columns }),
        other => Err(format!("unrecognized onDelete value {other:?}")),
    }
}

fn match_type_from_str(value: &str) -> Result<MatchType, String> {
    match value {
        "simple" => Ok(MatchType::Simple),
        "full" => Ok(MatchType::Full),
        "partial" => Ok(MatchType::Partial),
        other => Err(format!("unrecognized matchType value {other:?}")),
    }
}

/// Also derives [`Serialize`] — [`ConstraintRead`]'s hand-written
/// [`Deserialize`] impl below re-serializes a parsed value of this enum
/// to discover exactly which JSON keys it consumed (that impl's own doc
/// comment above has the full rationale).
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ConstraintKindRead {
    #[serde(rename_all = "camelCase")]
    PrimaryKey {
        columns: Vec<String>,
        include: Vec<String>,
        deferrable: bool,
        initially_deferred: bool,
    },
    #[serde(rename_all = "camelCase")]
    Unique {
        columns: Vec<String>,
        include: Vec<String>,
        nulls_not_distinct: bool,
        deferrable: bool,
        initially_deferred: bool,
    },
    #[serde(rename_all = "camelCase")]
    ForeignKey {
        columns: Vec<String>,
        referenced_table: ReferenceRead,
        referenced_columns: Vec<String>,
        on_delete: String,
        on_delete_set_columns: Option<Vec<String>>,
        on_update: String,
        match_type: String,
        deferrable: bool,
        initially_deferred: bool,
        not_valid: bool,
    },
    #[serde(rename_all = "camelCase")]
    Check {
        expression: String,
        not_valid: bool,
        no_inherit: bool,
    },
    #[serde(rename_all = "camelCase")]
    Exclusion {
        using: String,
        elements: Vec<ExclusionElementRead>,
        predicate: Option<String>,
        include: Vec<String>,
        deferrable: bool,
        initially_deferred: bool,
    },
}

#[derive(Debug)]
struct ConstraintRead {
    id: String,
    name: String,
    kind: ConstraintKindRead,
    extra: Map<String, Value>,
}

/// Hand-written — not derived — for the exact reason this file's own
/// comment block above [`ConstraintKindRead`] explains in full: a
/// derived `#[serde(flatten)]` on both `kind` and `extra` would let
/// `extra` re-capture every field `kind` already claimed.
impl<'de> Deserialize<'de> for ConstraintRead {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let mut fields = Map::<String, Value>::deserialize(deserializer)?;

        let id = fields
            .remove("id")
            .ok_or_else(|| DeError::missing_field("id"))
            .and_then(|value| serde_json::from_value(value).map_err(D::Error::custom))?;
        let name = fields
            .remove("name")
            .ok_or_else(|| DeError::missing_field("name"))
            .and_then(|value| serde_json::from_value(value).map_err(D::Error::custom))?;

        // Parse `kind` from a clone of whatever remains (it needs the
        // discriminator plus its own variant's fields, all still
        // present in `fields` at this point), then remove from the real
        // `fields` map every key that parse actually consumed --
        // re-serializing it back is what makes this immune to drift if
        // a variant ever gains or loses a field (comment block above).
        let kind: ConstraintKindRead =
            serde_json::from_value(Value::Object(fields.clone())).map_err(D::Error::custom)?;
        if let Value::Object(consumed) = serde_json::to_value(&kind).map_err(D::Error::custom)? {
            for key in consumed.keys() {
                fields.remove(key);
            }
        }

        Ok(ConstraintRead {
            id,
            name,
            kind,
            extra: fields,
        })
    }
}

fn constraint_from_read(
    read: ConstraintRead,
    unknown: &mut UnknownFields,
) -> Result<Constraint, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Constraint, id.as_str(), read.extra);
    let name = ObjectName::new(read.name).map_err(|error| error.to_string())?;
    let kind = match read.kind {
        ConstraintKindRead::PrimaryKey {
            columns,
            include,
            deferrable,
            initially_deferred,
        } => ConstraintKind::PrimaryKey {
            columns,
            include,
            deferrability: deferrability_from_read(deferrable, initially_deferred),
        },
        ConstraintKindRead::Unique {
            columns,
            include,
            nulls_not_distinct,
            deferrable,
            initially_deferred,
        } => ConstraintKind::Unique {
            columns,
            include,
            nulls_not_distinct,
            deferrability: deferrability_from_read(deferrable, initially_deferred),
        },
        ConstraintKindRead::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            on_delete,
            on_delete_set_columns,
            on_update,
            match_type,
            deferrable,
            initially_deferred,
            not_valid,
        } => ConstraintKind::ForeignKey {
            columns,
            referenced_table: reference_from_read(referenced_table)
                .map_err(|error| error.to_string())?,
            referenced_columns,
            on_delete: delete_action_from_read(&on_delete, on_delete_set_columns)?,
            on_update: referential_action_from_str(&on_update)?,
            match_type: match_type_from_str(&match_type)?,
            deferrability: deferrability_from_read(deferrable, initially_deferred),
            not_valid,
        },
        ConstraintKindRead::Check {
            expression,
            not_valid,
            no_inherit,
        } => ConstraintKind::Check(
            CheckConstraintDetails::new(expression, not_valid, no_inherit)
                .map_err(|error| error.to_string())?,
        ),
        ConstraintKindRead::Exclusion {
            using,
            elements,
            predicate,
            include,
            deferrable,
            initially_deferred,
        } => ConstraintKind::Exclusion {
            using: AccessMethod::new(using).map_err(|error| error.to_string())?,
            elements: elements
                .into_iter()
                .map(exclusion_element_from_read)
                .collect::<Result<Vec<_>, String>>()?,
            predicate,
            include,
            deferrability: deferrability_from_read(deferrable, initially_deferred),
        },
    };
    Ok(Constraint::new(id, name, kind))
}

// ---------------------------------------------------------------------
// Trigger
// ---------------------------------------------------------------------

fn trigger_timing_from_str(value: &str) -> Result<TriggerTiming, String> {
    match value {
        "before" => Ok(TriggerTiming::Before),
        "after" => Ok(TriggerTiming::After),
        "insteadOf" => Ok(TriggerTiming::InsteadOf),
        other => Err(format!("unrecognized timing value {other:?}")),
    }
}

fn trigger_event_from_str(value: &str) -> Result<TriggerEvent, String> {
    match value {
        "insert" => Ok(TriggerEvent::Insert),
        "update" => Ok(TriggerEvent::Update),
        "delete" => Ok(TriggerEvent::Delete),
        "truncate" => Ok(TriggerEvent::Truncate),
        other => Err(format!("unrecognized trigger event value {other:?}")),
    }
}

fn trigger_level_from_str(value: &str) -> Result<TriggerLevel, String> {
    match value {
        "row" => Ok(TriggerLevel::Row),
        "statement" => Ok(TriggerLevel::Statement),
        other => Err(format!("unrecognized level value {other:?}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TriggerRead {
    id: String,
    name: String,
    timing: String,
    events: Vec<String>,
    level: String,
    function: ReferenceRead,
    arguments: Vec<String>,
    columns: Option<Vec<String>>,
    when_expression: Option<String>,
    old_transition_table_name: Option<String>,
    new_transition_table_name: Option<String>,
    enabled: bool,
    is_constraint_trigger: bool,
    deferrable: bool,
    initially_deferred: bool,
    constraint_table: Option<ReferenceRead>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn trigger_from_read(read: TriggerRead, unknown: &mut UnknownFields) -> Result<Trigger, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Trigger, id.as_str(), read.extra);
    let events = read
        .events
        .iter()
        .map(|event| trigger_event_from_str(event))
        .collect::<Result<Vec<_>, String>>()?;
    let constraint_table = read
        .constraint_table
        .map(reference_from_read)
        .transpose()
        .map_err(|error| error.to_string())?;
    let constraint_trigger = if read.is_constraint_trigger {
        Some(ConstraintTriggerDetails::new(
            deferrability_from_read(read.deferrable, read.initially_deferred),
            constraint_table,
        ))
    } else {
        None
    };

    Ok(Trigger::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        trigger_timing_from_str(&read.timing)?,
        events,
        trigger_level_from_str(&read.level)?,
        reference_from_read(read.function).map_err(|error| error.to_string())?,
        read.arguments,
        read.columns,
        read.when_expression,
        read.old_transition_table_name
            .map(ObjectName::new)
            .transpose()
            .map_err(|error| error.to_string())?,
        read.new_transition_table_name
            .map(ObjectName::new)
            .transpose()
            .map_err(|error| error.to_string())?,
        read.enabled,
        constraint_trigger,
        read.comment,
    ))
}

// ---------------------------------------------------------------------
// Row-level security policy
// ---------------------------------------------------------------------

fn policy_command_from_str(value: &str) -> Result<PolicyCommand, String> {
    match value {
        "all" => Ok(PolicyCommand::All),
        "select" => Ok(PolicyCommand::Select),
        "insert" => Ok(PolicyCommand::Insert),
        "update" => Ok(PolicyCommand::Update),
        "delete" => Ok(PolicyCommand::Delete),
        other => Err(format!("unrecognized command value {other:?}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RlsPolicyRead {
    id: String,
    name: String,
    permissive: bool,
    command: String,
    roles: Vec<String>,
    using_expression: Option<String>,
    with_check_expression: Option<String>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn rls_policy_from_read(
    read: RlsPolicyRead,
    unknown: &mut UnknownFields,
) -> Result<RlsPolicy, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::RlsPolicy, id.as_str(), read.extra);
    Ok(RlsPolicy::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.permissive,
        policy_command_from_str(&read.command)?,
        read.roles,
        read.using_expression,
        read.with_check_expression,
        read.comment,
    ))
}

// ---------------------------------------------------------------------
// View, Materialized view
// ---------------------------------------------------------------------

fn check_option_from_str(value: &str) -> Result<CheckOption, String> {
    match value {
        "cascaded" => Ok(CheckOption::Cascaded),
        "local" => Ok(CheckOption::Local),
        other => Err(format!("unrecognized checkOption value {other:?}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewColumnRead {
    name: String,
    data_type: String,
    comment: Option<String>,
}

fn view_column_from_read(read: ViewColumnRead) -> Result<ViewColumn, String> {
    Ok(ViewColumn::new(
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        DataType::new(read.data_type).map_err(|error| error.to_string())?,
        read.comment,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewRead {
    id: String,
    name: String,
    columns: Vec<ViewColumnRead>,
    definition: String,
    dependencies: Vec<ReferenceRead>,
    check_option: Option<String>,
    security_barrier: bool,
    security_invoker: bool,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn view_from_read(read: ViewRead, unknown: &mut UnknownFields) -> Result<View, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::View, id.as_str(), read.extra);
    Ok(View::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.columns
            .into_iter()
            .map(view_column_from_read)
            .collect::<Result<Vec<_>, String>>()?,
        Definition::new(read.definition).map_err(|error| error.to_string())?,
        read.dependencies
            .into_iter()
            .map(reference_from_read)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?,
        read.check_option
            .as_deref()
            .map(check_option_from_str)
            .transpose()?,
        read.security_barrier,
        read.security_invoker,
        read.comment,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MaterializedViewRead {
    id: String,
    name: String,
    columns: Vec<ViewColumnRead>,
    definition: String,
    dependencies: Vec<ReferenceRead>,
    populated: bool,
    indexes: Vec<IndexRead>,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn materialized_view_from_read(
    read: MaterializedViewRead,
    unknown: &mut UnknownFields,
) -> Result<MaterializedView, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::MaterializedView, id.as_str(), read.extra);
    Ok(MaterializedView::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.columns
            .into_iter()
            .map(view_column_from_read)
            .collect::<Result<Vec<_>, String>>()?,
        Definition::new(read.definition).map_err(|error| error.to_string())?,
        read.dependencies
            .into_iter()
            .map(reference_from_read)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?,
        read.populated,
        read.indexes
            .into_iter()
            .map(|index| index_from_read(index, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.comment,
    ))
}

// ---------------------------------------------------------------------
// Function, Procedure
// ---------------------------------------------------------------------

fn argument_mode_from_str(value: &str) -> Result<ArgumentMode, String> {
    match value {
        "in" => Ok(ArgumentMode::In),
        "out" => Ok(ArgumentMode::Out),
        "inout" => Ok(ArgumentMode::InOut),
        "variadic" => Ok(ArgumentMode::Variadic),
        "table" => Ok(ArgumentMode::Table),
        other => Err(format!("unrecognized mode value {other:?}")),
    }
}

fn volatility_from_str(value: &str) -> Result<Volatility, String> {
    match value {
        "immutable" => Ok(Volatility::Immutable),
        "stable" => Ok(Volatility::Stable),
        "volatile" => Ok(Volatility::Volatile),
        other => Err(format!("unrecognized volatility value {other:?}")),
    }
}

fn routine_security_from_str(value: &str) -> Result<RoutineSecurity, String> {
    match value {
        "invoker" => Ok(RoutineSecurity::Invoker),
        "definer" => Ok(RoutineSecurity::Definer),
        other => Err(format!("unrecognized security value {other:?}")),
    }
}

fn parallel_safety_from_str(value: &str) -> Result<ParallelSafety, String> {
    match value {
        "safe" => Ok(ParallelSafety::Safe),
        "restricted" => Ok(ParallelSafety::Restricted),
        "unsafe" => Ok(ParallelSafety::Unsafe),
        other => Err(format!("unrecognized parallelSafety value {other:?}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArgumentRead {
    name: Option<String>,
    data_type: String,
    mode: String,
    default_expression: Option<String>,
}

fn argument_from_read(read: ArgumentRead) -> Result<Argument, String> {
    let name = read
        .name
        .map(ObjectName::new)
        .transpose()
        .map_err(|error| error.to_string())?;
    Ok(Argument::new(
        name,
        DataType::new(read.data_type).map_err(|error| error.to_string())?,
        argument_mode_from_str(&read.mode)?,
        read.default_expression,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FunctionRead {
    id: String,
    name: String,
    arguments: Vec<ArgumentRead>,
    return_type: String,
    returns_set: bool,
    language: String,
    volatility: String,
    security: String,
    config_parameters: Vec<String>,
    strict: bool,
    parallel_safety: String,
    leakproof: bool,
    estimated_cost: f64,
    estimated_rows: f64,
    source_code: String,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn function_from_read(read: FunctionRead, unknown: &mut UnknownFields) -> Result<Function, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Function, id.as_str(), read.extra);
    Ok(Function::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.arguments
            .into_iter()
            .map(argument_from_read)
            .collect::<Result<Vec<_>, String>>()?,
        DataType::new(read.return_type).map_err(|error| error.to_string())?,
        read.returns_set,
        Language::new(read.language).map_err(|error| error.to_string())?,
        volatility_from_str(&read.volatility)?,
        routine_security_from_str(&read.security)?,
        read.config_parameters,
        read.strict,
        parallel_safety_from_str(&read.parallel_safety)?,
        read.leakproof,
        read.estimated_cost,
        read.estimated_rows,
        SourceCode::new(read.source_code).map_err(|error| error.to_string())?,
        read.comment,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProcedureRead {
    id: String,
    name: String,
    arguments: Vec<ArgumentRead>,
    language: String,
    security: String,
    config_parameters: Vec<String>,
    source_code: String,
    comment: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn procedure_from_read(
    read: ProcedureRead,
    unknown: &mut UnknownFields,
) -> Result<Procedure, String> {
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    unknown.capture_entity(EntityKind::Procedure, id.as_str(), read.extra);
    Ok(Procedure::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.arguments
            .into_iter()
            .map(argument_from_read)
            .collect::<Result<Vec<_>, String>>()?,
        Language::new(read.language).map_err(|error| error.to_string())?,
        routine_security_from_str(&read.security)?,
        read.config_parameters,
        SourceCode::new(read.source_code).map_err(|error| error.to_string())?,
        read.comment,
    ))
}

// ---------------------------------------------------------------------
// Top-level per-schema model file
// ---------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SchemaModelFileRead {
    id: String,
    name: String,
    comment: Option<String>,
    sequences: Vec<SequenceRead>,
    enum_types: Vec<EnumTypeRead>,
    domain_types: Vec<DomainTypeRead>,
    composite_types: Vec<CompositeTypeRead>,
    tables: Vec<TableRead>,
    views: Vec<ViewRead>,
    materialized_views: Vec<MaterializedViewRead>,
    functions: Vec<FunctionRead>,
    procedures: Vec<ProcedureRead>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// Parses `value` (already validated against `model-file.schema.json` by
/// pass 1) into a real [`SchemaModel`] -- the per-schema counterpart of
/// `manifest::manifest_from_value`/`layout_file::layout_file_from_value`,
/// and the inverse of [`schema_model_to_json`]. `Err(reason)` only in the
/// defensive cases this section's own module docs spell out. `unknown`
/// accumulates every unrecognized field found anywhere in this schema's
/// own model file, keyed by the entity it was found on
/// (`super::unknown_fields`'s own module docs) -- including this file's
/// own top-level fields, captured under `EntityKind::SchemaModelFile`
/// keyed by this schema's own `id`.
pub(super) fn schema_model_from_value(
    value: serde_json::Value,
    unknown: &mut UnknownFields,
) -> Result<SchemaModel, String> {
    let read: SchemaModelFileRead =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    let id = EntityId::new(read.id).map_err(|error| error.to_string())?;
    // `formatVersion` is not a named field on `SchemaModelFileRead`
    // (`manifest.rs`'s own module docs give the shared rationale: pass 1
    // already refused anything newer, and there is only one shape to
    // read today), so it lands in `extra` alongside any genuinely
    // unrecognized field -- strip it before capturing, or a later
    // `schema_model_to_json` would re-emit it a second time: once as its
    // own always-stamped `formatVersion` field, once again from the
    // merged-back `extra` map.
    let mut extra = read.extra;
    extra.remove("formatVersion");
    unknown.capture_entity(EntityKind::SchemaModelFile, id.as_str(), extra);

    Ok(SchemaModel::new(
        id,
        ObjectName::new(read.name).map_err(|error| error.to_string())?,
        read.comment,
        read.sequences
            .into_iter()
            .map(|sequence| sequence_from_read(sequence, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.enum_types
            .into_iter()
            .map(|enum_type| enum_type_from_read(enum_type, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.domain_types
            .into_iter()
            .map(|domain| domain_type_from_read(domain, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.composite_types
            .into_iter()
            .map(|composite| composite_type_from_read(composite, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.tables
            .into_iter()
            .map(|table| table_from_read(table, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.views
            .into_iter()
            .map(|view| view_from_read(view, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.materialized_views
            .into_iter()
            .map(|view| materialized_view_from_read(view, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.functions
            .into_iter()
            .map(|function| function_from_read(function, unknown))
            .collect::<Result<Vec<_>, String>>()?,
        read.procedures
            .into_iter()
            .map(|procedure| procedure_from_read(procedure, unknown))
            .collect::<Result<Vec<_>, String>>()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AccessMethod, CheckConstraintDetails, ColumnGenerationRule, ColumnOrExpression, DataType,
        Deferrability, Definition, DeleteAction, EntityId, ExclusionElement, Language, MatchType,
        ObjectName, Reference, ReferentialAction, RowSecurity, SourceCode,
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

    /// A single-table schema wrapping `table` -- the harness the
    /// partitioning/`onDeleteSetColumns` defensive tests below share to
    /// avoid repeating [`SchemaModel::new`]'s full argument list.
    fn schema_with_table(table: Table) -> SchemaModel {
        SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    #[test]
    fn stamps_format_version_1() {
        let json = schema_model_to_json(&a_schema(), &UnknownFields::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["formatVersion"], 1);
    }

    #[test]
    fn ends_with_a_trailing_newline() {
        let json = schema_model_to_json(&a_schema(), &UnknownFields::new());
        assert!(json.ends_with('\n'));
        assert!(!json.ends_with("\n\n"));
    }

    #[test]
    fn uses_two_space_indentation() {
        let json = schema_model_to_json(&a_schema(), &UnknownFields::new());
        // The second line is the first nested field; model-files.md's own
        // fenced examples, and adapter-config's own convention, use two
        // spaces.
        let second_line = json.lines().nth(1).unwrap();
        assert!(second_line.starts_with("  \""), "got: {second_line:?}");
        assert!(!second_line.starts_with("   \""), "got: {second_line:?}");
    }

    #[test]
    fn top_level_key_order_matches_the_per_schema_model_file_field_table() {
        let json = schema_model_to_json(&a_schema(), &UnknownFields::new());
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
        let json = schema_model_to_json(&schema, &UnknownFields::new());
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
        let json = canonical_json(&constraint_dto(&constraint, &UnknownFields::new()));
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
        let json = canonical_json(&constraint_dto(&constraint, &UnknownFields::new()));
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
        let plain_dto = column_dto(&plain, &UnknownFields::new());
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
        let identity_dto = column_dto(&identity, &UnknownFields::new());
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
        let json = canonical_json(&index_dto(&index, &UnknownFields::new()));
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
        let json = canonical_json(&view_dto(&view, &UnknownFields::new()));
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
        let json = canonical_json(&function_dto(&function, &UnknownFields::new()));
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
        let json = canonical_json(&sequence_dto(&sequence, &UnknownFields::new()));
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
        let json = canonical_json(&sequence_dto(&sequence, &UnknownFields::new()));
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
        let json = canonical_json(&enum_type_dto(&enum_type, &UnknownFields::new()));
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
        let json = canonical_json(&domain_type_dto(&domain, &UnknownFields::new()));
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
        let json = canonical_json(&composite_type_dto(&composite, &UnknownFields::new()));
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
        let json = canonical_json(&trigger_dto(&trigger, &UnknownFields::new()));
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
        let json = canonical_json(&rls_policy_dto(&policy, &UnknownFields::new()));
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
        let json = canonical_json(&materialized_view_dto(
            &materialized_view,
            &UnknownFields::new(),
        ));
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
        let json = canonical_json(&procedure_dto(&procedure, &UnknownFields::new()));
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
        let json = canonical_json(&constraint_dto(&constraint, &UnknownFields::new()));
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
        let json = canonical_json(&constraint_dto(&constraint, &UnknownFields::new()));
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
        let json = canonical_json(&constraint_dto(&constraint, &UnknownFields::new()));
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

    // ---------------------------------------------------------------
    // Reader pass 2: `schema_model_from_value` (task 7).
    // ---------------------------------------------------------------

    #[test]
    fn schema_model_from_value_round_trips_a_schema_with_a_table_and_a_primary_key() {
        let pkey = Constraint::new(
            id("con_pkey"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            Some("Sales orders".to_string()),
            false,
            vec![Column::new(
                id("col_id"),
                name("id"),
                data_type("integer"),
                None,
                true,
                ColumnGenerationRule::None,
                None,
            )],
            vec![pkey],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let original = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            Some("Sales schema".to_string()),
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table],
            vec![],
            vec![],
            vec![],
            vec![],
        );

        let json = schema_model_to_json(&original, &UnknownFields::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        let round_tripped = schema_model_from_value(value, &mut UnknownFields::new()).unwrap();

        assert_eq!(round_tripped, original);
    }

    #[test]
    fn schema_model_from_value_reports_a_missing_required_field_defensively() {
        let mut value: serde_json::Value =
            serde_json::from_str(&schema_model_to_json(&a_schema(), &UnknownFields::new()))
                .unwrap();
        value.as_object_mut().unwrap().remove("name");

        assert!(schema_model_from_value(value, &mut UnknownFields::new()).is_err());
    }

    #[test]
    fn schema_model_from_value_reports_an_unrecognized_enum_value_defensively() {
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                vec!["created_at".to_string()],
            )),
            None,
        );
        let schema = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let mut value: serde_json::Value =
            serde_json::from_str(&schema_model_to_json(&schema, &UnknownFields::new())).unwrap();
        value["tables"][0]["partitionStrategy"] = serde_json::json!("sideways");

        assert!(schema_model_from_value(value, &mut UnknownFields::new()).is_err());
    }

    // ---------------------------------------------------------------
    // Reader pass 2, cascade-amendment: field-pairs the JSON Schema does
    // not bind together via `if`/`then` (unlike `identityGeneration`/
    // `identitySequence`), so a hand-edited or version-skewed file can be
    // schema-valid yet internally inconsistent. `table_from_read`'s own
    // module doc comment above names the rationale; each test below
    // starts from a real, consistent value the writer would produce and
    // knocks one field out of consistency with its counterpart.
    // ---------------------------------------------------------------

    #[test]
    fn schema_model_from_value_reports_a_partition_strategy_without_a_partition_key_defensively() {
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                vec!["created_at".to_string()],
            )),
            None,
        );
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["tables"][0]["partitionKey"] = serde_json::Value::Null;

        let error = schema_model_from_value(value, &mut UnknownFields::new()).unwrap_err();
        assert!(
            error.contains("partitionKey"),
            "expected a partitionKey-naming error, got: {error}"
        );
    }

    #[test]
    fn schema_model_from_value_reports_a_partition_key_without_a_partition_strategy_defensively() {
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                vec!["created_at".to_string()],
            )),
            None,
        );
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["tables"][0]["partitionStrategy"] = serde_json::Value::Null;

        let error = schema_model_from_value(value, &mut UnknownFields::new()).unwrap_err();
        assert!(
            error.contains("partitionStrategy"),
            "expected a partitionStrategy-naming error, got: {error}"
        );
    }

    #[test]
    fn schema_model_from_value_reports_a_partition_of_without_a_partition_bound_defensively() {
        let table = Table::new(
            id("tbl_orders_2024"),
            name("orders_2024"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            Some(PartitionMembership::new(
                Reference::new("sales.orders", false).unwrap(),
                "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
                false,
            )),
        );
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["tables"][0]["partitionBound"] = serde_json::Value::Null;

        let error = schema_model_from_value(value, &mut UnknownFields::new()).unwrap_err();
        assert!(
            error.contains("partitionBound"),
            "expected a partitionBound-naming error, got: {error}"
        );
    }

    #[test]
    fn schema_model_from_value_reports_a_default_partition_flag_without_a_partition_of_defensively()
    {
        let table = empty_table("orders");
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["tables"][0]["isDefaultPartition"] = serde_json::json!(true);

        let error = schema_model_from_value(value, &mut UnknownFields::new()).unwrap_err();
        assert!(
            error.contains("partitionOf"),
            "expected a partitionOf-naming error, got: {error}"
        );
    }

    #[test]
    fn schema_model_from_value_reports_on_delete_set_columns_with_a_non_set_action_defensively() {
        let fk = Constraint::new(
            id("con_fk"),
            name("orders_customer_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["customer_id".to_string()],
                referenced_table: Reference::new("sales.customers", false).unwrap(),
                referenced_columns: vec!["customer_id".to_string()],
                on_delete: DeleteAction::Cascade,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![fk],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["tables"][0]["constraints"][0]["onDeleteSetColumns"] =
            serde_json::json!(["customer_id"]);

        let error = schema_model_from_value(value, &mut UnknownFields::new()).unwrap_err();
        assert!(
            error.contains("onDeleteSetColumns"),
            "expected an onDeleteSetColumns-naming error, got: {error}"
        );
    }

    // ---------------------------------------------------------------
    // Unknown-field capture and merge-back (task 8): every nesting depth
    // this file covers -- the top-level schema object itself, a
    // table-level entity, and a deeply-nested column/constraint --
    // mirroring `manifest::tests`/`layout_file::tests`'s own established
    // pattern for this exact concern.
    // ---------------------------------------------------------------

    #[test]
    fn schema_model_from_value_never_captures_the_files_own_format_version_as_unrecognized() {
        // formatVersion is not a named field on SchemaModelFileRead
        // (module docs on schema_model_from_value's own "strip it before
        // capturing" comment) -- without stripping it, it would land in
        // `extra` and a later schema_model_to_json would emit it twice.
        let value: serde_json::Value =
            serde_json::from_str(&schema_model_to_json(&a_schema(), &UnknownFields::new()))
                .unwrap();
        // Belt-and-suspenders: the raw value really does declare
        // formatVersion at the top level (not, say, absent), so this test
        // exercises the real capture-and-strip path, not a vacuous case.
        assert_eq!(value["formatVersion"], 1);
        let mut unknown = UnknownFields::new();

        let schema = schema_model_from_value(value, &mut unknown).unwrap();

        assert!(unknown.is_empty());
        let json = schema_model_to_json(&schema, &unknown);
        let resaved: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            resaved
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| *k == "formatVersion")
                .count(),
            1
        );
    }

    #[test]
    fn schema_model_from_value_captures_an_unrecognized_top_level_field() {
        let mut value: serde_json::Value =
            serde_json::from_str(&schema_model_to_json(&a_schema(), &UnknownFields::new()))
                .unwrap();
        value["aFieldFromTheFuture"] = serde_json::json!(true);
        let mut unknown = UnknownFields::new();

        schema_model_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.entity_fields(EntityKind::SchemaModelFile, "sch_hr")["aFieldFromTheFuture"],
            serde_json::json!(true)
        );
    }

    #[test]
    fn schema_model_from_value_captures_an_unrecognized_field_on_a_table() {
        let mut value: serde_json::Value =
            serde_json::from_str(&schema_model_to_json(&a_schema(), &UnknownFields::new()))
                .unwrap();
        value["tables"][0]["fromAnExternalEditor"] = serde_json::json!("kept");
        let mut unknown = UnknownFields::new();

        schema_model_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.entity_fields(EntityKind::Table, "tbl_employees")["fromAnExternalEditor"],
            serde_json::json!("kept")
        );
    }

    #[test]
    fn schema_model_from_value_captures_an_unrecognized_field_on_a_column() {
        let column = Column::new(
            id("col_id"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![column],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["tables"][0]["columns"][0]["fromAnExternalEditor"] = serde_json::json!("kept");
        let mut unknown = UnknownFields::new();

        schema_model_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.entity_fields(EntityKind::Column, "col_id")["fromAnExternalEditor"],
            serde_json::json!("kept")
        );
    }

    #[test]
    fn schema_model_from_value_captures_an_unrecognized_field_on_a_constraint() {
        let pk = Constraint::new(
            id("con_pkey"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![pk],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["tables"][0]["constraints"][0]["fromAnExternalEditor"] = serde_json::json!("kept");
        let mut unknown = UnknownFields::new();

        let schema = schema_model_from_value(value, &mut unknown).unwrap();

        // The regression this test guards directly: before the
        // `ConstraintRead` double-flatten fix (module docs on its own
        // `Deserialize` impl), this captured map also carried every one
        // of `primaryKey`'s own fields (`columns`/`deferrable`/
        // `include`/`initiallyDeferred`/`kind`) alongside the
        // genuinely unrecognized one -- asserting the map's *only* key
        // is the deliberately-added one, not merely that it is present,
        // is what catches that.
        let captured = unknown.entity_fields(EntityKind::Constraint, "con_pkey");
        assert_eq!(
            captured.keys().collect::<Vec<_>>(),
            vec!["fromAnExternalEditor"],
            "a primaryKey constraint's own fields must never be captured as unrecognized"
        );
        assert_eq!(captured["fromAnExternalEditor"], serde_json::json!("kept"));

        // Dedicated merge-back proof (cascade review: "merge-back tests
        // are thinner than capture tests, and a `Constraint` merge-back
        // test would have caught this bug on its own" -- the stale
        // duplicate the pre-fix bug reattached would have landed among
        // `primaryKey`'s own documented fields, not strictly after them,
        // so asserting the captured field is the object's *last* key is
        // exactly the check that would have failed before the fix).
        let resaved: serde_json::Value =
            serde_json::from_str(&schema_model_to_json(&schema, &unknown)).unwrap();
        let resaved_constraint = &resaved["tables"][0]["constraints"][0];
        let keys: Vec<&str> = resaved_constraint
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
                "initiallyDeferred",
                "fromAnExternalEditor",
            ],
            "the captured field must merge back exactly once, after every one of primaryKey's own documented fields"
        );
        assert_eq!(resaved_constraint["fromAnExternalEditor"], "kept");
    }

    #[test]
    fn loading_an_unedited_constraint_of_every_kind_captures_no_unknown_fields() {
        // The direct proof the `ConstraintRead` double-flatten fix
        // exists for (module docs on its own `Deserialize` impl): a
        // schema-valid, *unedited* constraint of every one of the five
        // kinds must capture nothing at all -- before the fix, every one
        // of these captured its own kind's fields into
        // `EntityKind::Constraint`'s bucket even though nothing here was
        // ever unrecognized.
        let primary_key = Constraint::new(
            id("con_pkey"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let unique = Constraint::new(
            id("con_unique"),
            name("orders_unique"),
            ConstraintKind::Unique {
                columns: vec!["id".to_string()],
                include: vec![],
                nulls_not_distinct: true,
                deferrability: Deferrability::Deferrable {
                    initially_deferred: true,
                },
            },
        );
        let foreign_key = Constraint::new(
            id("con_fk"),
            name("orders_customer_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["customer_id".to_string()],
                referenced_table: Reference::new("sales.customers", false).unwrap(),
                referenced_columns: vec!["customer_id".to_string()],
                on_delete: DeleteAction::SetNull {
                    columns: Some(vec!["customer_id".to_string()]),
                },
                on_update: ReferentialAction::Cascade,
                match_type: MatchType::Full,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let check = Constraint::new(
            id("con_check"),
            name("orders_total_check"),
            ConstraintKind::Check(CheckConstraintDetails::new("total >= 0", false, false).unwrap()),
        );
        let exclusion = Constraint::new(
            id("con_excl"),
            name("orders_no_overlap"),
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
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![primary_key, unique, foreign_key, check, exclusion],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();

        let mut unknown = UnknownFields::new();
        schema_model_from_value(value, &mut unknown).unwrap();

        for constraint_id in ["con_pkey", "con_unique", "con_fk", "con_check", "con_excl"] {
            assert!(
                unknown
                    .entity_fields(EntityKind::Constraint, constraint_id)
                    .is_empty(),
                "{constraint_id} captured {:?} -- every one of its own fields is documented, none of them are unrecognized",
                unknown.entity_fields(EntityKind::Constraint, constraint_id)
            );
        }
    }

    #[test]
    fn schema_model_to_json_merges_a_captured_top_level_field_after_every_documented_field() {
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert("aFieldFromTheFuture".to_string(), serde_json::json!(true));
        unknown.capture_entity(EntityKind::SchemaModelFile, "sch_hr", extra);

        let json = schema_model_to_json(&a_schema(), &unknown);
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
                "aFieldFromTheFuture",
            ]
        );
    }

    #[test]
    fn schema_model_to_json_merges_captured_fields_after_documented_fields_sorted_by_key_among_themselves()
     {
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert("zField".to_string(), serde_json::json!(1));
        extra.insert("aField".to_string(), serde_json::json!(2));
        unknown.capture_entity(EntityKind::Table, "tbl_employees", extra);

        let json = schema_model_to_json(&a_schema(), &unknown);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value["tables"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();

        // Every documented Table field, then the two captured fields
        // sorted among themselves ("aField" before "zField") -- module
        // docs on `unknown_fields::UnknownFields::fields_for`.
        assert_eq!(keys.last(), Some(&"zField"));
        let a_index = keys.iter().position(|k| *k == "aField").unwrap();
        let z_index = keys.iter().position(|k| *k == "zField").unwrap();
        assert!(
            a_index < z_index,
            "aField must sort before zField, got: {keys:?}"
        );
        assert!(
            keys.iter().position(|k| *k == "id").unwrap() < a_index,
            "documented fields must precede captured ones, got: {keys:?}"
        );
    }

    #[test]
    fn schema_model_to_json_merges_a_captured_field_back_onto_its_own_column() {
        let column = Column::new(
            id("col_id"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![column],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert(
            "fromAnExternalEditor".to_string(),
            serde_json::json!("kept"),
        );
        unknown.capture_entity(EntityKind::Column, "col_id", extra);

        let json = schema_model_to_json(&schema_with_table(table), &unknown);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        assert_eq!(
            value["tables"][0]["columns"][0]["fromAnExternalEditor"],
            "kept"
        );
    }

    #[test]
    fn schema_model_to_json_never_reattaches_a_captured_field_for_an_entity_no_longer_in_the_input()
    {
        // The exact "deleted object" case Versioning policy names: a
        // table captured on a prior load, but the table it belonged to
        // is gone from this save's own input.
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert(
            "fromAnExternalEditor".to_string(),
            serde_json::json!("kept"),
        );
        unknown.capture_entity(EntityKind::Table, "tbl_long_deleted", extra);

        let json = schema_model_to_json(&a_schema(), &unknown);
        assert!(!json.contains("fromAnExternalEditor"));
    }

    #[test]
    fn a_full_load_captures_fields_at_every_nesting_depth_and_the_next_save_round_trips_them_all() {
        // The end-to-end proof: an externally hand-edited file (unknown
        // fields at the top level, a table, and a column) survives a
        // full schema_model_from_value -> schema_model_to_json cycle
        // byte-for-byte on every one of those fields, without this test
        // ever touching write_project/load_project directly (that full
        // pipeline is proven separately in `super::writer`/`super::semantic`
        // tests).
        let column = Column::new(
            id("col_id"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![column],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let mut value: serde_json::Value = serde_json::from_str(&schema_model_to_json(
            &schema_with_table(table),
            &UnknownFields::new(),
        ))
        .unwrap();
        value["fromTheSchemaItself"] = serde_json::json!("kept");
        value["tables"][0]["fromTheTable"] = serde_json::json!("kept");
        value["tables"][0]["columns"][0]["fromTheColumn"] = serde_json::json!("kept");

        let mut unknown = UnknownFields::new();
        let schema = schema_model_from_value(value, &mut unknown).unwrap();

        let resaved = schema_model_to_json(&schema, &unknown);
        let resaved_value: serde_json::Value = serde_json::from_str(&resaved).unwrap();

        assert_eq!(resaved_value["fromTheSchemaItself"], "kept");
        assert_eq!(resaved_value["tables"][0]["fromTheTable"], "kept");
        assert_eq!(
            resaved_value["tables"][0]["columns"][0]["fromTheColumn"],
            "kept"
        );
    }

    #[test]
    fn every_remaining_entity_kind_captures_and_merges_back_its_own_unrecognized_field() {
        // Fix 3 (project-save-load task 8 amendment, cascade review): a
        // per-entity coverage gap -- `Sequence`/`EnumType`/`DomainType`/
        // `CompositeType`/`Index`/`Trigger`/`RlsPolicy`/`View`/
        // `MaterializedView`/`Function`/`Procedure` are all wired for
        // capture (write) and lookup/merge-back (read) in this module,
        // but none had a dedicated round-trip test proving a field
        // captured on that specific kind survives to the next save,
        // placed after its own documented fields. Table-driven: the
        // eleven cases are otherwise identical in shape -- inject one
        // unrecognized field at the entity's own JSON pointer, load,
        // assert the capture landed under the right `EntityKind` keyed
        // by the right id (catches a copy-pasted wrong kind/id), resave,
        // assert the field survives as that entity's own last key.
        struct Case {
            label: &'static str,
            kind: EntityKind,
            entity_id: &'static str,
            schema: SchemaModel,
            pointer: &'static str,
        }

        #[allow(clippy::too_many_arguments)]
        fn schema_with(
            sequences: Vec<Sequence>,
            enum_types: Vec<EnumType>,
            domain_types: Vec<DomainType>,
            composite_types: Vec<CompositeType>,
            tables: Vec<Table>,
            views: Vec<View>,
            materialized_views: Vec<MaterializedView>,
            functions: Vec<Function>,
            procedures: Vec<Procedure>,
        ) -> SchemaModel {
            SchemaModel::new(
                id("sch_x"),
                name("x"),
                None,
                sequences,
                enum_types,
                domain_types,
                composite_types,
                tables,
                views,
                materialized_views,
                functions,
                procedures,
            )
        }

        let index_table = Table::new(
            id("tbl_for_index"),
            name("for_index"),
            None,
            false,
            vec![],
            vec![],
            vec![Index::new(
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
            )],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let trigger_table = Table::new(
            id("tbl_for_trigger"),
            name("for_trigger"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![Trigger::new(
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
            )],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let rls_table = Table::new(
            id("tbl_for_rls"),
            name("for_rls"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(true, false),
            vec![RlsPolicy::new(
                id("pol_x"),
                name("x"),
                true,
                PolicyCommand::Select,
                vec![],
                None,
                None,
                None,
            )],
            None,
            None,
        );

        let cases = vec![
            Case {
                label: "Sequence",
                kind: EntityKind::Sequence,
                entity_id: "seq_x",
                schema: schema_with(
                    vec![Sequence::new(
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
                        None,
                        None,
                    )],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/sequences/0",
            },
            Case {
                label: "EnumType",
                kind: EntityKind::EnumType,
                entity_id: "enm_x",
                schema: schema_with(
                    vec![],
                    vec![EnumType::new(
                        id("enm_x"),
                        name("x"),
                        vec!["a".to_string()],
                        None,
                    )],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/enumTypes/0",
            },
            Case {
                label: "DomainType",
                kind: EntityKind::DomainType,
                entity_id: "dom_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![DomainType::new(
                        id("dom_x"),
                        name("x"),
                        data_type("citext"),
                        None,
                        false,
                        None,
                        vec![],
                        None,
                    )],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/domainTypes/0",
            },
            Case {
                label: "CompositeType",
                kind: EntityKind::CompositeType,
                entity_id: "cmp_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![CompositeType::new(id("cmp_x"), name("x"), vec![], None)],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/compositeTypes/0",
            },
            Case {
                label: "Index",
                kind: EntityKind::Index,
                entity_id: "idx_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![index_table],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/tables/0/indexes/0",
            },
            Case {
                label: "Trigger",
                kind: EntityKind::Trigger,
                entity_id: "trg_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![trigger_table],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/tables/0/triggers/0",
            },
            Case {
                label: "RlsPolicy",
                kind: EntityKind::RlsPolicy,
                entity_id: "pol_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![rls_table],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/tables/0/rlsPolicies/0",
            },
            Case {
                label: "View",
                kind: EntityKind::View,
                entity_id: "vw_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![View::new(
                        id("vw_x"),
                        name("x"),
                        vec![],
                        Definition::new("SELECT 1").unwrap(),
                        vec![],
                        None,
                        false,
                        false,
                        None,
                    )],
                    vec![],
                    vec![],
                    vec![],
                ),
                pointer: "/views/0",
            },
            Case {
                label: "MaterializedView",
                kind: EntityKind::MaterializedView,
                entity_id: "mvw_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![MaterializedView::new(
                        id("mvw_x"),
                        name("x"),
                        vec![],
                        Definition::new("SELECT 1").unwrap(),
                        vec![],
                        false,
                        vec![],
                        None,
                    )],
                    vec![],
                    vec![],
                ),
                pointer: "/materializedViews/0",
            },
            Case {
                label: "Function",
                kind: EntityKind::Function,
                entity_id: "fn_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![Function::new(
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
                    )],
                    vec![],
                ),
                pointer: "/functions/0",
            },
            Case {
                label: "Procedure",
                kind: EntityKind::Procedure,
                entity_id: "prc_x",
                schema: schema_with(
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![Procedure::new(
                        id("prc_x"),
                        name("x"),
                        vec![],
                        Language::new("sql").unwrap(),
                        RoutineSecurity::Invoker,
                        vec![],
                        SourceCode::new("BEGIN END;").unwrap(),
                        None,
                    )],
                ),
                pointer: "/procedures/0",
            },
        ];

        for case in cases {
            let baseline = schema_model_to_json(&case.schema, &UnknownFields::new());
            let mut value: serde_json::Value = serde_json::from_str(&baseline).unwrap();
            {
                let entity = value.pointer_mut(case.pointer).unwrap_or_else(|| {
                    panic!(
                        "{}: pointer {:?} not found in baseline JSON: {baseline}",
                        case.label, case.pointer
                    )
                });
                entity["fromAnExternalEditor"] = serde_json::json!("kept");
            }

            let mut unknown = UnknownFields::new();
            let schema = schema_model_from_value(value, &mut unknown).unwrap();

            assert_eq!(
                unknown.entity_fields(case.kind, case.entity_id)["fromAnExternalEditor"],
                serde_json::json!("kept"),
                "{}: the captured field must land under EntityKind::{:?} keyed by {:?}",
                case.label,
                case.kind,
                case.entity_id
            );

            let resaved = schema_model_to_json(&schema, &unknown);
            let resaved_value: serde_json::Value = serde_json::from_str(&resaved).unwrap();
            let resaved_entity = resaved_value.pointer(case.pointer).unwrap_or_else(|| {
                panic!(
                    "{}: pointer {:?} not found in resaved JSON: {resaved}",
                    case.label, case.pointer
                )
            });
            assert_eq!(
                resaved_entity["fromAnExternalEditor"],
                serde_json::json!("kept"),
                "{}: the captured field must merge back onto its own object",
                case.label
            );
            let keys: Vec<&str> = resaved_entity
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(
                keys.last(),
                Some(&"fromAnExternalEditor"),
                "{}: the captured field must be placed after every one of this entity's own documented fields, got: {keys:?}",
                case.label
            );
        }
    }
}
