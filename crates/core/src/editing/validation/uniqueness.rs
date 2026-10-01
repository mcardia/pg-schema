//! Namespace-aware name uniqueness (`specs/model-editing/tasks.md` task 3).
//!
//! Namespaces follow PostgreSQL catalog rules, not a flattened
//! schema-wide name set. Nested name clashes emit [`super::FieldPath`]
//! strings (`columns[1].name`, `indexes[0].name`, …) so the diagnostic
//! points at the draft field; the entity's own catalog name still uses
//! `name`. The in-memory model is the same split
//! [`crate::model::SchemaModel`] / [`crate::model::Extension`] already
//! use (`SchemaModel` is per-schema; extensions are database-scoped).
//!
//! ## Catalog namespaces
//!
//! - Schema names are unique across the model (`pg_namespace`).
//! - `pg_class` (`relnamespace`, `relname`): tables (including
//!   partitions), views, materialized views, sequences, indexes, and
//!   composite types. A PK / UNIQUE / EXCLUSION constraint's backing
//!   index occupies this namespace under the constraint name (the
//!   model folds that index into the [`crate::model::Constraint`] —
//!   model-files.md "One object, one place"). CHECK and FOREIGN KEY
//!   names do not. A table, partition, or materialized-view draft
//!   unifies its own relation name with nested index names and
//!   PK / UNIQUE / EXCLUSION names as one `pg_class` set before
//!   comparing against committed occupants.
//! - `pg_type` (`typnamespace`, `typname`): enums, domains, composites,
//!   and the composite row type PostgreSQL creates for every table,
//!   view, and materialized view. A table named `foo` therefore
//!   collides with an enum named `foo`; a sequence named `foo` does
//!   not.
//! - `pg_constraint` (`connamespace`, `conname`): table constraints
//!   (schema-scoped, not table-scoped) and named domain CHECKs.
//! - `pg_proc`: functions and procedures together. Identity is name plus
//!   input argument types (`IN` / `INOUT` / `VARIADIC`), matching
//!   `pg_proc.proargtypes`. `OUT` and `TABLE` arguments do not
//!   participate. Overloads with different input types are allowed.
//! - Columns (`pg_attribute`) are unique per table. RLS policies
//!   (`pg_policy`) and triggers (`pg_trigger`) are unique per table.
//! - Extensions (`pg_extension.extname`) are unique across the model.
//!
//! ## Routine lookup (not [`super::super::EntityRef`])
//!
//! [`super::super::EntityRef`] is schema + name + kind and does not
//! encode a signature (task 1 catalog docs). Uniqueness for a function
//! or procedure looks up occupants by the draft's `name` plus the input
//! argument types above — never by inventing a new `EntityRef` identity.
//! An [`super::super::EditOperation::Update`] excludes the occupant
//! whose [`crate::model::EntityId`] matches the draft's id so a rename
//! does not collide with itself; sibling overloads of the same name
//! stay in the set.
//!
//! Delete never introduces a name clash and returns an empty report.

use super::{Diagnostic, DiagnosticKind, FieldPath, ValidationReport};
use crate::editing::{EditOperation, EntityDraft};
use crate::model::{
    Argument, ArgumentMode, ConstraintKind, EntityId, Extension, MaterializedView, ObjectName,
    SchemaModel, Table,
};
use std::collections::HashSet;

fn name_path() -> FieldPath {
    FieldPath::new("name")
}

/// Validates that `operation`'s proposed name is free in the PostgreSQL
/// catalog namespace it belongs to, against `schemas` plus the
/// database-scoped `extensions` slice.
pub fn validate_name_uniqueness(
    schemas: &[SchemaModel],
    extensions: &[Extension],
    operation: &EditOperation,
) -> ValidationReport {
    match operation {
        EditOperation::Delete(_) => ValidationReport::default(),
        EditOperation::Create(draft) => check_draft(schemas, extensions, draft, &HashSet::new()),
        EditOperation::Update { draft, .. } => {
            check_draft(schemas, extensions, draft, &skip_ids(schemas, draft))
        }
    }
}

fn skip_ids(schemas: &[SchemaModel], draft: &EntityDraft) -> HashSet<EntityId> {
    let mut ids = HashSet::new();
    if let Some(id) = draft_id(draft) {
        ids.insert(id.clone());
    }
    match draft {
        EntityDraft::Table { table, .. }
        | EntityDraft::Partition {
            partition: table, ..
        } => {
            if let Some(existing) = table_by_id(schemas, table.id()) {
                ids.extend(nested_table_ids(existing));
            }
        }
        EntityDraft::MaterializedView {
            materialized_view, ..
        } => {
            if let Some(existing) = matview_by_id(schemas, materialized_view.id()) {
                ids.extend(existing.indexes().iter().map(|index| index.id().clone()));
            }
        }
        _ => {}
    }
    ids
}

fn draft_id(draft: &EntityDraft) -> Option<&EntityId> {
    match draft {
        EntityDraft::Schema(schema) => Some(schema.id()),
        EntityDraft::Table { table, .. }
        | EntityDraft::Partition {
            partition: table, ..
        } => Some(table.id()),
        EntityDraft::Column { column, .. } => Some(column.id()),
        EntityDraft::Constraint { constraint, .. } => Some(constraint.id()),
        EntityDraft::Index { index, .. } => Some(index.id()),
        EntityDraft::View { view, .. } => Some(view.id()),
        EntityDraft::MaterializedView {
            materialized_view, ..
        } => Some(materialized_view.id()),
        EntityDraft::Function { function, .. } => Some(function.id()),
        EntityDraft::Procedure { procedure, .. } => Some(procedure.id()),
        EntityDraft::Trigger { trigger, .. } => Some(trigger.id()),
        EntityDraft::Sequence { sequence, .. } => Some(sequence.id()),
        EntityDraft::Enum { enum_type, .. } => Some(enum_type.id()),
        EntityDraft::Domain { domain_type, .. } => Some(domain_type.id()),
        EntityDraft::Composite { composite_type, .. } => Some(composite_type.id()),
        EntityDraft::Extension(extension) => Some(extension.id()),
        EntityDraft::RlsPolicy { policy, .. } => Some(policy.id()),
    }
}

fn check_draft(
    schemas: &[SchemaModel],
    extensions: &[Extension],
    draft: &EntityDraft,
    skip: &HashSet<EntityId>,
) -> ValidationReport {
    let mut report = ValidationReport::default();
    match draft {
        EntityDraft::Schema(schema) => {
            reject_if_taken(&mut report, schema_occupants(schemas), schema.name(), skip);
        }
        EntityDraft::Table { schema, table } => {
            check_table_like(&mut report, schemas, schema, table, skip);
        }
        EntityDraft::Partition {
            schema, partition, ..
        } => {
            check_table_like(&mut report, schemas, schema, partition, skip);
        }
        EntityDraft::Column {
            schema,
            table,
            column,
        } => {
            if let Some(parent) = table_named(schemas, schema, table) {
                reject_if_taken(&mut report, column_occupants(parent), column.name(), skip);
            }
        }
        EntityDraft::Constraint {
            schema, constraint, ..
        } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_taken(
                    &mut report,
                    constraint_occupants(owner),
                    constraint.name(),
                    skip,
                );
                if constraint_occupies_pg_class(constraint.kind()) {
                    reject_if_taken(
                        &mut report,
                        pg_class_occupants(owner),
                        constraint.name(),
                        skip,
                    );
                }
            }
        }
        EntityDraft::Index { schema, index, .. } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_taken(&mut report, pg_class_occupants(owner), index.name(), skip);
            }
        }
        EntityDraft::View { schema, view } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_taken(
                    &mut report,
                    relation_or_type_occupants(owner),
                    view.name(),
                    skip,
                );
            }
            reject_duplicate_names(
                &mut report,
                "columns",
                view.columns().iter().map(|column| column.name()),
            );
        }
        EntityDraft::MaterializedView {
            schema,
            materialized_view,
        } => {
            reject_intra_draft_matview_pg_class(&mut report, materialized_view);
            if let Some(owner) = schema_named(schemas, schema) {
                let relation_skip = skip_nested_pg_class_vacated_by_matview(
                    matview_by_id(schemas, materialized_view.id()),
                    materialized_view,
                );
                reject_if_taken(
                    &mut report,
                    relation_or_type_occupants(owner),
                    materialized_view.name(),
                    &relation_skip,
                );
                for (index, index_def) in materialized_view.indexes().iter().enumerate() {
                    reject_at(
                        &mut report,
                        pg_class_occupants(owner),
                        index_def.name(),
                        skip,
                        &FieldPath::new("indexes").at(index).field("name"),
                    );
                }
            }
            reject_duplicate_names(
                &mut report,
                "columns",
                materialized_view
                    .columns()
                    .iter()
                    .map(|column| column.name()),
            );
            reject_duplicate_names(
                &mut report,
                "indexes",
                materialized_view.indexes().iter().map(|index| index.name()),
            );
        }
        EntityDraft::Function { schema, function } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_routine_taken(
                    &mut report,
                    routine_occupants(owner),
                    function.name(),
                    &input_argument_types(function.arguments()),
                    skip,
                );
            }
        }
        EntityDraft::Procedure { schema, procedure } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_routine_taken(
                    &mut report,
                    routine_occupants(owner),
                    procedure.name(),
                    &input_argument_types(procedure.arguments()),
                    skip,
                );
            }
        }
        EntityDraft::Trigger {
            schema,
            table,
            trigger,
        } => {
            if let Some(parent) = table_named(schemas, schema, table) {
                reject_if_taken(&mut report, trigger_occupants(parent), trigger.name(), skip);
            }
        }
        EntityDraft::Sequence { schema, sequence } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_taken(
                    &mut report,
                    pg_class_occupants(owner),
                    sequence.name(),
                    skip,
                );
            }
        }
        EntityDraft::Enum { schema, enum_type } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_taken(
                    &mut report,
                    pg_type_occupants(owner),
                    enum_type.name(),
                    skip,
                );
            }
        }
        EntityDraft::Domain {
            schema,
            domain_type,
        } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_taken(
                    &mut report,
                    pg_type_occupants(owner),
                    domain_type.name(),
                    skip,
                );
                for (index, check) in domain_type.check_constraints().iter().enumerate() {
                    if let Some(name) = check.name() {
                        reject_at(
                            &mut report,
                            constraint_occupants(owner),
                            name,
                            skip,
                            &FieldPath::new("checkConstraints").at(index).field("name"),
                        );
                    }
                }
            }
            reject_duplicate_names(
                &mut report,
                "checkConstraints",
                domain_type
                    .check_constraints()
                    .iter()
                    .filter_map(|check| check.name()),
            );
        }
        EntityDraft::Composite {
            schema,
            composite_type,
        } => {
            if let Some(owner) = schema_named(schemas, schema) {
                reject_if_taken(
                    &mut report,
                    relation_or_type_occupants(owner),
                    composite_type.name(),
                    skip,
                );
            }
            reject_duplicate_names(
                &mut report,
                "attributes",
                composite_type
                    .attributes()
                    .iter()
                    .map(|attribute| attribute.name()),
            );
        }
        EntityDraft::Extension(extension) => {
            reject_if_taken(
                &mut report,
                extension_occupants(extensions),
                extension.name(),
                skip,
            );
        }
        EntityDraft::RlsPolicy {
            schema,
            table,
            policy,
        } => {
            if let Some(parent) = table_named(schemas, schema, table) {
                reject_if_taken(&mut report, policy_occupants(parent), policy.name(), skip);
            }
        }
    }
    report
}

fn check_table_like(
    report: &mut ValidationReport,
    schemas: &[SchemaModel],
    schema: &ObjectName,
    table: &Table,
    skip: &HashSet<EntityId>,
) {
    reject_intra_draft_pg_class(report, table);
    if let Some(owner) = schema_named(schemas, schema) {
        let relation_skip =
            skip_nested_pg_class_vacated_by_table(table_by_id(schemas, table.id()), table);
        reject_if_taken(
            report,
            relation_or_type_occupants(owner),
            table.name(),
            &relation_skip,
        );
        for (index, constraint) in table.constraints().iter().enumerate() {
            let path = FieldPath::new("constraints").at(index).field("name");
            reject_at(
                report,
                constraint_occupants(owner),
                constraint.name(),
                skip,
                &path,
            );
            if constraint_occupies_pg_class(constraint.kind()) {
                reject_at(
                    report,
                    pg_class_occupants(owner),
                    constraint.name(),
                    skip,
                    &path,
                );
            }
        }
        for (index, index_def) in table.indexes().iter().enumerate() {
            reject_at(
                report,
                pg_class_occupants(owner),
                index_def.name(),
                skip,
                &FieldPath::new("indexes").at(index).field("name"),
            );
        }
    }
    reject_duplicate_names(
        report,
        "columns",
        table.columns().iter().map(|column| column.name()),
    );
    reject_duplicate_names(
        report,
        "constraints",
        table
            .constraints()
            .iter()
            .map(|constraint| constraint.name()),
    );
    reject_duplicate_names(
        report,
        "indexes",
        table.indexes().iter().map(|index| index.name()),
    );
    reject_duplicate_names(
        report,
        "rlsPolicies",
        table.rls_policies().iter().map(|policy| policy.name()),
    );
    reject_duplicate_names(
        report,
        "triggers",
        table.triggers().iter().map(|trigger| trigger.name()),
    );
}

fn reject_if_taken(
    report: &mut ValidationReport,
    occupants: Vec<Named>,
    name: &ObjectName,
    skip: &HashSet<EntityId>,
) {
    reject_at(report, occupants, name, skip, &name_path());
}

fn reject_at(
    report: &mut ValidationReport,
    occupants: Vec<Named>,
    name: &ObjectName,
    skip: &HashSet<EntityId>,
    field: &FieldPath,
) {
    if occupants
        .iter()
        .any(|occupant| occupant.name == *name && !skip.contains(&occupant.id))
    {
        push_duplicate(report, field, name);
    }
}

fn reject_if_routine_taken(
    report: &mut ValidationReport,
    occupants: Vec<RoutineNamed>,
    name: &ObjectName,
    input_types: &[&str],
    skip: &HashSet<EntityId>,
) {
    if occupants.iter().any(|occupant| {
        occupant.name == *name
            && occupant.input_types == input_types
            && !skip.contains(&occupant.id)
    }) {
        push_duplicate(report, &name_path(), name);
    }
}

fn reject_duplicate_names<'a>(
    report: &mut ValidationReport,
    array_field: &'static str,
    names: impl IntoIterator<Item = &'a ObjectName>,
) {
    let mut seen = HashSet::new();
    for (index, name) in names.into_iter().enumerate() {
        if !seen.insert(name.as_str()) {
            push_duplicate(
                report,
                &FieldPath::new(array_field).at(index).field("name"),
                name,
            );
        }
    }
}

fn reject_intra_draft_pg_class(report: &mut ValidationReport, table: &Table) {
    let mut seen = HashSet::new();
    seen.insert(table.name().as_str());
    for (index, index_def) in table.indexes().iter().enumerate() {
        if !seen.insert(index_def.name().as_str()) {
            push_duplicate(
                report,
                &FieldPath::new("indexes").at(index).field("name"),
                index_def.name(),
            );
        }
    }
    for (index, constraint) in table.constraints().iter().enumerate() {
        if constraint_occupies_pg_class(constraint.kind())
            && !seen.insert(constraint.name().as_str())
        {
            push_duplicate(
                report,
                &FieldPath::new("constraints").at(index).field("name"),
                constraint.name(),
            );
        }
    }
}

fn reject_intra_draft_matview_pg_class(report: &mut ValidationReport, view: &MaterializedView) {
    let mut seen = HashSet::new();
    seen.insert(view.name().as_str());
    for (index, index_def) in view.indexes().iter().enumerate() {
        if !seen.insert(index_def.name().as_str()) {
            push_duplicate(
                report,
                &FieldPath::new("indexes").at(index).field("name"),
                index_def.name(),
            );
        }
    }
}

fn push_duplicate(report: &mut ValidationReport, field: &FieldPath, name: &ObjectName) {
    if report
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.kind() == &duplicate_kind(name))
    {
        return;
    }
    report.push(Diagnostic::at(field, duplicate_kind(name)));
}

fn duplicate_kind(name: &ObjectName) -> DiagnosticKind {
    DiagnosticKind::DuplicateName {
        name: name.as_str().to_string(),
    }
}

struct Named {
    id: EntityId,
    name: ObjectName,
}

fn named(id: &EntityId, name: &ObjectName) -> Named {
    Named {
        id: id.clone(),
        name: name.clone(),
    }
}

struct RoutineNamed {
    id: EntityId,
    name: ObjectName,
    input_types: Vec<String>,
}

pub(in crate::editing) fn input_argument_types(arguments: &[Argument]) -> Vec<&str> {
    arguments
        .iter()
        .filter(|argument| {
            matches!(
                argument.mode(),
                ArgumentMode::In | ArgumentMode::InOut | ArgumentMode::Variadic
            )
        })
        .map(|argument| argument.data_type().as_str())
        .collect()
}

fn constraint_occupies_pg_class(kind: &ConstraintKind) -> bool {
    matches!(
        kind,
        ConstraintKind::PrimaryKey { .. }
            | ConstraintKind::Unique { .. }
            | ConstraintKind::Exclusion { .. }
    )
}

fn schema_named<'a>(schemas: &'a [SchemaModel], name: &ObjectName) -> Option<&'a SchemaModel> {
    schemas.iter().find(|schema| schema.name() == name)
}

fn table_named<'a>(
    schemas: &'a [SchemaModel],
    schema: &ObjectName,
    table: &ObjectName,
) -> Option<&'a Table> {
    schema_named(schemas, schema)?
        .tables()
        .iter()
        .find(|candidate| candidate.name() == table)
}

fn table_by_id<'a>(schemas: &'a [SchemaModel], id: &EntityId) -> Option<&'a Table> {
    schemas
        .iter()
        .flat_map(SchemaModel::tables)
        .find(|table| table.id() == id)
}

fn matview_by_id<'a>(schemas: &'a [SchemaModel], id: &EntityId) -> Option<&'a MaterializedView> {
    schemas
        .iter()
        .flat_map(SchemaModel::materialized_views)
        .find(|view| view.id() == id)
}

fn nested_pg_class(table: &Table) -> impl Iterator<Item = (&EntityId, &ObjectName)> + '_ {
    table
        .indexes()
        .iter()
        .map(|index| (index.id(), index.name()))
        .chain(
            table
                .constraints()
                .iter()
                .filter(|constraint| constraint_occupies_pg_class(constraint.kind()))
                .map(|constraint| (constraint.id(), constraint.name())),
        )
}

fn skip_nested_pg_class_vacated_by_table(
    existing: Option<&Table>,
    draft: &Table,
) -> HashSet<EntityId> {
    let mut skip = HashSet::new();
    skip.insert(draft.id().clone());
    let Some(existing) = existing else {
        return skip;
    };
    for (id, name) in nested_pg_class(existing) {
        let still_claimed = nested_pg_class(draft)
            .any(|(draft_id, draft_name)| draft_id == id && draft_name == name);
        if !still_claimed {
            skip.insert(id.clone());
        }
    }
    skip
}

fn skip_nested_pg_class_vacated_by_matview(
    existing: Option<&MaterializedView>,
    draft: &MaterializedView,
) -> HashSet<EntityId> {
    let mut skip = HashSet::new();
    skip.insert(draft.id().clone());
    let Some(existing) = existing else {
        return skip;
    };
    for index in existing.indexes() {
        let still_claimed = draft
            .indexes()
            .iter()
            .any(|candidate| candidate.id() == index.id() && candidate.name() == index.name());
        if !still_claimed {
            skip.insert(index.id().clone());
        }
    }
    skip
}

fn nested_table_ids(table: &Table) -> impl Iterator<Item = EntityId> + '_ {
    table
        .columns()
        .iter()
        .map(|column| column.id().clone())
        .chain(table.constraints().iter().map(|c| c.id().clone()))
        .chain(table.indexes().iter().map(|index| index.id().clone()))
        .chain(table.triggers().iter().map(|trigger| trigger.id().clone()))
        .chain(
            table
                .rls_policies()
                .iter()
                .map(|policy| policy.id().clone()),
        )
}

fn schema_occupants(schemas: &[SchemaModel]) -> Vec<Named> {
    schemas
        .iter()
        .map(|schema| named(schema.id(), schema.name()))
        .collect()
}

fn extension_occupants(extensions: &[Extension]) -> Vec<Named> {
    extensions
        .iter()
        .map(|extension| named(extension.id(), extension.name()))
        .collect()
}

fn pg_class_occupants(schema: &SchemaModel) -> Vec<Named> {
    let mut occupants = Vec::new();
    for table in schema.tables() {
        occupants.push(named(table.id(), table.name()));
        occupants.extend(
            table
                .indexes()
                .iter()
                .map(|index| named(index.id(), index.name())),
        );
        occupants.extend(
            table
                .constraints()
                .iter()
                .filter(|constraint| constraint_occupies_pg_class(constraint.kind()))
                .map(|constraint| named(constraint.id(), constraint.name())),
        );
    }
    occupants.extend(
        schema
            .views()
            .iter()
            .map(|view| named(view.id(), view.name())),
    );
    for view in schema.materialized_views() {
        occupants.push(named(view.id(), view.name()));
        occupants.extend(
            view.indexes()
                .iter()
                .map(|index| named(index.id(), index.name())),
        );
    }
    occupants.extend(
        schema
            .sequences()
            .iter()
            .map(|sequence| named(sequence.id(), sequence.name())),
    );
    occupants.extend(
        schema
            .composite_types()
            .iter()
            .map(|composite| named(composite.id(), composite.name())),
    );
    occupants
}

fn pg_type_occupants(schema: &SchemaModel) -> Vec<Named> {
    let mut occupants = Vec::new();
    occupants.extend(
        schema
            .enum_types()
            .iter()
            .map(|enum_type| named(enum_type.id(), enum_type.name())),
    );
    occupants.extend(
        schema
            .domain_types()
            .iter()
            .map(|domain| named(domain.id(), domain.name())),
    );
    occupants.extend(
        schema
            .composite_types()
            .iter()
            .map(|composite| named(composite.id(), composite.name())),
    );
    occupants.extend(
        schema
            .tables()
            .iter()
            .map(|table| named(table.id(), table.name())),
    );
    occupants.extend(
        schema
            .views()
            .iter()
            .map(|view| named(view.id(), view.name())),
    );
    occupants.extend(
        schema
            .materialized_views()
            .iter()
            .map(|view| named(view.id(), view.name())),
    );
    occupants
}

fn relation_or_type_occupants(schema: &SchemaModel) -> Vec<Named> {
    let mut occupants = pg_class_occupants(schema);
    occupants.extend(pg_type_occupants(schema));
    occupants
}

fn constraint_occupants(schema: &SchemaModel) -> Vec<Named> {
    let mut occupants = Vec::new();
    for table in schema.tables() {
        occupants.extend(
            table
                .constraints()
                .iter()
                .map(|constraint| named(constraint.id(), constraint.name())),
        );
    }
    for domain in schema.domain_types() {
        occupants.extend(
            domain
                .check_constraints()
                .iter()
                .filter_map(|check| check.name().map(|name| named(domain.id(), name))),
        );
    }
    occupants
}

fn column_occupants(table: &Table) -> Vec<Named> {
    table
        .columns()
        .iter()
        .map(|column| named(column.id(), column.name()))
        .collect()
}

fn policy_occupants(table: &Table) -> Vec<Named> {
    table
        .rls_policies()
        .iter()
        .map(|policy| named(policy.id(), policy.name()))
        .collect()
}

fn trigger_occupants(table: &Table) -> Vec<Named> {
    table
        .triggers()
        .iter()
        .map(|trigger| named(trigger.id(), trigger.name()))
        .collect()
}

fn routine_occupants(schema: &SchemaModel) -> Vec<RoutineNamed> {
    let mut occupants = Vec::new();
    for function in schema.functions() {
        occupants.push(RoutineNamed {
            id: function.id().clone(),
            name: function.name().clone(),
            input_types: input_argument_types(function.arguments())
                .into_iter()
                .map(str::to_string)
                .collect(),
        });
    }
    for procedure in schema.procedures() {
        occupants.push(RoutineNamed {
            id: procedure.id().clone(),
            name: procedure.name().clone(),
            input_types: input_argument_types(procedure.arguments())
                .into_iter()
                .map(str::to_string)
                .collect(),
        });
    }
    occupants
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::{EntityKind, EntityRef, SchemaDraft};
    use crate::model::{
        AccessMethod, Argument, CheckConstraintDetails, Column, ColumnGenerationRule,
        ColumnOrExpression, CompositeAttribute, CompositeType, Constraint, ConstraintKind,
        DataType, Definition, DomainCheckConstraint, DomainType, EnumType, ExtensionVersion,
        Function, Index, IndexColumn, Language, MaterializedView, ParallelSafety, PolicyCommand,
        Procedure, Reference, RlsPolicy, RoutineSecurity, RowSecurity, Sequence, SourceCode,
        Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
    };

    const SALES: &str = "sales";
    const HR: &str = "hr";

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn obj(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn empty_schema(name: &str) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{name}")),
            obj(name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    fn column(name: &str) -> Column {
        Column::new(
            id(&format!("col_{name}")),
            obj(name),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn table(name: &str, columns: Vec<Column>) -> Table {
        Table::new(
            id(&format!("tbl_{name}")),
            obj(name),
            None,
            false,
            columns,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn table_with(
        name: &str,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
        indexes: Vec<Index>,
        triggers: Vec<Trigger>,
        policies: Vec<RlsPolicy>,
    ) -> Table {
        Table::new(
            id(&format!("tbl_{name}")),
            obj(name),
            None,
            false,
            columns,
            constraints,
            indexes,
            triggers,
            RowSecurity::new(false, false),
            policies,
            None,
            None,
        )
    }

    fn schema_with_tables(name: &str, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{name}")),
            obj(name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            tables,
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    fn check_constraint(name: &str) -> Constraint {
        Constraint::new(
            id(&format!("con_{name}")),
            obj(name),
            ConstraintKind::Check(CheckConstraintDetails::new("id > 0", false, false).unwrap()),
        )
    }

    fn unique_constraint(name: &str) -> Constraint {
        Constraint::new(
            id(&format!("con_{name}")),
            obj(name),
            ConstraintKind::Unique {
                columns: vec!["id".into()],
                include: vec![],
                nulls_not_distinct: false,
                deferrability: crate::model::Deferrability::NotDeferrable,
            },
        )
    }

    fn index(name: &str) -> Index {
        Index::new(
            id(&format!("idx_{name}")),
            obj(name),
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

    fn view(name: &str) -> View {
        View::new(
            id(&format!("view_{name}")),
            obj(name),
            vec![ViewColumn::new(obj("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![],
            None,
            false,
            false,
            None,
        )
    }

    fn sequence(name: &str) -> Sequence {
        Sequence::new(
            id(&format!("seq_{name}")),
            obj(name),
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

    fn enum_type(name: &str) -> EnumType {
        EnumType::new(
            id(&format!("enum_{name}")),
            obj(name),
            vec!["a".into(), "b".into()],
            None,
        )
    }

    fn domain_type(name: &str) -> DomainType {
        DomainType::new(
            id(&format!("domain_{name}")),
            obj(name),
            data_type("text"),
            None,
            false,
            None,
            Vec::new(),
            None,
        )
    }

    fn composite_type(name: &str) -> CompositeType {
        CompositeType::new(
            id(&format!("comp_{name}")),
            obj(name),
            vec![CompositeAttribute::new(
                obj("city"),
                data_type("text"),
                None,
                None,
            )],
            None,
        )
    }

    fn function(name: &str, arg_types: &[&str]) -> Function {
        function_with_id(
            &format!("fn_{name}_{}", arg_types.join("_")),
            name,
            arg_types,
        )
    }

    fn function_with_id(entity_id: &str, name: &str, arg_types: &[&str]) -> Function {
        Function::new(
            id(entity_id),
            obj(name),
            arg_types
                .iter()
                .map(|ty| Argument::new(None, data_type(ty), ArgumentMode::In, None))
                .collect(),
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

    fn procedure(name: &str, arg_types: &[&str]) -> Procedure {
        Procedure::new(
            id(&format!("proc_{name}_{}", arg_types.join("_"))),
            obj(name),
            arg_types
                .iter()
                .map(|ty| Argument::new(None, data_type(ty), ArgumentMode::In, None))
                .collect(),
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            Vec::new(),
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn policy(name: &str) -> RlsPolicy {
        RlsPolicy::new(
            id(&format!("pol_{name}")),
            obj(name),
            true,
            PolicyCommand::Select,
            Vec::new(),
            Some("true".into()),
            None,
            None,
        )
    }

    fn trigger(name: &str) -> Trigger {
        Trigger::new(
            id(&format!("trg_{name}")),
            obj(name),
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

    fn extension(name: &str) -> Extension {
        Extension::new(
            id(&format!("ext_{name}")),
            obj(name),
            ExtensionVersion::new("1.0").unwrap(),
            true,
            Reference::new("public", false).unwrap(),
            None,
        )
    }

    fn sales_with_orders() -> SchemaModel {
        schema_with_tables(SALES, vec![table("orders", vec![column("id")])])
    }

    fn duplicate(report: &ValidationReport) -> Option<&str> {
        match report.diagnostics().first().map(Diagnostic::kind) {
            Some(DiagnosticKind::DuplicateName { name }) => Some(name.as_str()),
            _ => None,
        }
    }

    fn assert_duplicate(report: &ValidationReport, name: &str) {
        assert_duplicate_at(report, name, "name");
    }

    fn assert_duplicate_at(report: &ValidationReport, name: &str, field: &str) {
        assert!(!report.is_valid());
        assert_eq!(report.diagnostics().len(), 1);
        let diagnostic = &report.diagnostics()[0];
        assert_eq!(diagnostic.field(), Some(field));
        assert_eq!(diagnostic.severity(), super::super::Severity::Error);
        assert_eq!(duplicate(report), Some(name));
    }

    fn assert_valid(report: &ValidationReport) {
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    #[test]
    fn delete_does_not_report_a_name_clash() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Delete(
            EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
        );
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn create_schema_with_a_unique_name_is_valid() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Schema(SchemaDraft::new(
            id("sch_inventory"),
            obj("inventory"),
            None,
        )));
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn create_schema_with_a_duplicate_name_is_rejected() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Schema(SchemaDraft::new(
            id("sch_sales_2"),
            obj(SALES),
            None,
        )));
        assert_duplicate(&validate_name_uniqueness(&schemas, &[], &operation), SALES);
    }

    #[test]
    fn rename_schema_to_its_own_name_is_valid() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Update {
            target: EntityRef::for_schema(obj(SALES)),
            draft: EntityDraft::Schema(SchemaDraft::new(id("sch_sales"), obj(SALES), None)),
        };
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn rename_schema_to_another_schema_is_rejected() {
        let schemas = [empty_schema(SALES), empty_schema(HR)];
        let operation = EditOperation::Update {
            target: EntityRef::for_schema(obj(SALES)),
            draft: EntityDraft::Schema(SchemaDraft::new(id("sch_sales"), obj(HR), None)),
        };
        assert_duplicate(&validate_name_uniqueness(&schemas, &[], &operation), HR);
    }

    #[test]
    fn create_table_duplicate_in_the_same_schema_is_rejected() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: Table::new(
                id("tbl_orders_new"),
                obj("orders"),
                None,
                false,
                vec![column("id")],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                RowSecurity::new(false, false),
                Vec::new(),
                None,
                None,
            ),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders",
        );
    }

    #[test]
    fn create_table_with_the_same_name_in_another_schema_is_valid() {
        let schemas = [sales_with_orders(), empty_schema(HR)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(HR),
            table: table("orders", vec![column("id")]),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn create_table_collides_with_a_view_in_the_schema() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![view("order_totals")],
            vec![],
            vec![],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table("order_totals", vec![column("id")]),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "order_totals",
        );
    }

    #[test]
    fn create_table_collides_with_a_sequence_in_pg_class() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![sequence("orders_id_seq")],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table("orders_id_seq", vec![column("id")]),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders_id_seq",
        );
    }

    #[test]
    fn create_table_collides_with_an_index_in_pg_class() {
        let schemas = [schema_with_tables(
            SALES,
            vec![table_with(
                "orders",
                vec![column("id")],
                vec![],
                vec![index("orders_id_idx")],
                vec![],
                vec![],
            )],
        )];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table("orders_id_idx", vec![column("id")]),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders_id_idx",
        );
    }

    #[test]
    fn create_partition_lives_in_the_schema_relation_namespace() {
        let schemas = [sales_with_orders()];
        let partition = Table::new(
            id("tbl_orders_p0"),
            obj("orders"),
            None,
            false,
            vec![column("id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let operation = EditOperation::Create(EntityDraft::Partition {
            schema: obj(SALES),
            parent_table: obj("orders"),
            partition,
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders",
        );
    }

    #[test]
    fn create_column_duplicate_on_the_same_table_is_rejected() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Create(EntityDraft::Column {
            schema: obj(SALES),
            table: obj("orders"),
            column: Column::new(
                id("col_id_new"),
                obj("id"),
                data_type("integer"),
                None,
                true,
                ColumnGenerationRule::None,
                None,
            ),
        });
        assert_duplicate(&validate_name_uniqueness(&schemas, &[], &operation), "id");
    }

    #[test]
    fn create_column_with_the_same_name_on_another_table_is_valid() {
        let schemas = [schema_with_tables(
            SALES,
            vec![
                table("orders", vec![column("id")]),
                table("customers", vec![column("email")]),
            ],
        )];
        let operation = EditOperation::Create(EntityDraft::Column {
            schema: obj(SALES),
            table: obj("customers"),
            column: column("id"),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn rename_column_to_its_own_name_is_valid() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Update {
            target: EntityRef::with_parent_table(
                obj(SALES),
                obj("orders"),
                obj("id"),
                EntityKind::Column,
            )
            .unwrap(),
            draft: EntityDraft::Column {
                schema: obj(SALES),
                table: obj("orders"),
                column: column("id"),
            },
        };
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn create_constraint_duplicate_in_the_schema_is_rejected() {
        let schemas = [schema_with_tables(
            SALES,
            vec![
                table_with(
                    "orders",
                    vec![column("id")],
                    vec![check_constraint("positive_id")],
                    vec![],
                    vec![],
                    vec![],
                ),
                table("customers", vec![column("id")]),
            ],
        )];
        let operation = EditOperation::Create(EntityDraft::Constraint {
            schema: obj(SALES),
            table: obj("customers"),
            constraint: Constraint::new(
                id("con_positive_id_new"),
                obj("positive_id"),
                ConstraintKind::Check(CheckConstraintDetails::new("id > 0", false, false).unwrap()),
            ),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "positive_id",
        );
    }

    #[test]
    fn create_constraint_with_the_same_name_in_another_schema_is_valid() {
        let schemas = [
            schema_with_tables(
                SALES,
                vec![table_with(
                    "orders",
                    vec![column("id")],
                    vec![check_constraint("positive_id")],
                    vec![],
                    vec![],
                    vec![],
                )],
            ),
            schema_with_tables(HR, vec![table("employees", vec![column("id")])]),
        ];
        let operation = EditOperation::Create(EntityDraft::Constraint {
            schema: obj(HR),
            table: obj("employees"),
            constraint: check_constraint("positive_id"),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn unique_constraint_name_occupies_pg_class() {
        let schemas = [schema_with_tables(
            SALES,
            vec![table_with(
                "orders",
                vec![column("id")],
                vec![unique_constraint("orders_id_key")],
                vec![],
                vec![],
                vec![],
            )],
        )];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table("orders_id_key", vec![column("id")]),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders_id_key",
        );
    }

    #[test]
    fn check_constraint_name_does_not_occupy_pg_class() {
        let schemas = [schema_with_tables(
            SALES,
            vec![table_with(
                "orders",
                vec![column("id")],
                vec![check_constraint("positive_id")],
                vec![],
                vec![],
                vec![],
            )],
        )];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table("positive_id", vec![column("id")]),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn function_overload_with_different_input_types_is_valid() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![function("add", &["integer"])],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Function {
            schema: obj(SALES),
            function: function("add", &["text"]),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn function_with_the_same_input_types_is_rejected() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![function("add", &["integer"])],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Function {
            schema: obj(SALES),
            function: function_with_id("fn_add_dup", "add", &["integer"]),
        });
        assert_duplicate(&validate_name_uniqueness(&schemas, &[], &operation), "add");
    }

    #[test]
    fn procedure_collides_with_a_function_of_the_same_signature() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![function("refresh", &["integer"])],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Procedure {
            schema: obj(SALES),
            procedure: procedure("refresh", &["integer"]),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "refresh",
        );
    }

    #[test]
    fn out_arguments_do_not_participate_in_routine_uniqueness() {
        let mut existing = function("add", &["integer"]);
        existing = Function::new(
            existing.id().clone(),
            existing.name().clone(),
            vec![
                Argument::new(None, data_type("integer"), ArgumentMode::In, None),
                Argument::new(None, data_type("text"), ArgumentMode::Out, None),
            ],
            existing.return_type().clone(),
            existing.returns_set(),
            existing.language().clone(),
            existing.volatility(),
            existing.security(),
            existing.config_parameters().to_vec(),
            existing.strict(),
            existing.parallel_safety(),
            existing.leakproof(),
            existing.estimated_cost(),
            existing.estimated_rows(),
            existing.source_code().clone(),
            existing.comment().map(str::to_string),
        );
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![existing],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Function {
            schema: obj(SALES),
            function: function_with_id("fn_add_in_only", "add", &["integer"]),
        });
        assert_duplicate(&validate_name_uniqueness(&schemas, &[], &operation), "add");
    }

    #[test]
    fn rename_function_does_not_collide_with_itself() {
        let existing = function("add", &["integer"]);
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![existing.clone()],
            vec![],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("add"), EntityKind::Function).unwrap(),
            draft: EntityDraft::Function {
                schema: obj(SALES),
                function: existing,
            },
        };
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn rename_function_collides_with_a_sibling_overload() {
        let existing = function("add", &["integer"]);
        let sibling = function("add", &["text"]);
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![existing.clone(), sibling],
            vec![],
        )];
        let renamed = function_with_id(existing.id().as_str(), "add", &["text"]);
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("add"), EntityKind::Function).unwrap(),
            draft: EntityDraft::Function {
                schema: obj(SALES),
                function: renamed,
            },
        };
        assert_duplicate(&validate_name_uniqueness(&schemas, &[], &operation), "add");
    }

    #[test]
    fn create_enum_collides_with_a_domain_in_pg_type() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![domain_type("status")],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Enum {
            schema: obj(SALES),
            enum_type: enum_type("status"),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "status",
        );
    }

    #[test]
    fn create_enum_collides_with_a_composite_in_pg_type() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![],
            vec![composite_type("address")],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Enum {
            schema: obj(SALES),
            enum_type: enum_type("address"),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "address",
        );
    }

    #[test]
    fn create_enum_collides_with_a_table_row_type() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Create(EntityDraft::Enum {
            schema: obj(SALES),
            enum_type: enum_type("orders"),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders",
        );
    }

    #[test]
    fn create_sequence_does_not_collide_with_an_enum() {
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![enum_type("status")],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Sequence {
            schema: obj(SALES),
            sequence: sequence("status"),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn rls_policy_duplicate_on_the_same_table_is_rejected() {
        let schemas = [schema_with_tables(
            SALES,
            vec![table_with(
                "orders",
                vec![column("id")],
                vec![],
                vec![],
                vec![],
                vec![policy("orders_select")],
            )],
        )];
        let operation = EditOperation::Create(EntityDraft::RlsPolicy {
            schema: obj(SALES),
            table: obj("orders"),
            policy: RlsPolicy::new(
                id("pol_orders_select_new"),
                obj("orders_select"),
                true,
                PolicyCommand::Select,
                Vec::new(),
                Some("true".into()),
                None,
                None,
            ),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders_select",
        );
    }

    #[test]
    fn rls_policy_with_the_same_name_on_another_table_is_valid() {
        let schemas = [schema_with_tables(
            SALES,
            vec![
                table_with(
                    "orders",
                    vec![column("id")],
                    vec![],
                    vec![],
                    vec![],
                    vec![policy("orders_select")],
                ),
                table("customers", vec![column("id")]),
            ],
        )];
        let operation = EditOperation::Create(EntityDraft::RlsPolicy {
            schema: obj(SALES),
            table: obj("customers"),
            policy: policy("orders_select"),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn trigger_duplicate_on_the_same_table_is_rejected() {
        let schemas = [schema_with_tables(
            SALES,
            vec![table_with(
                "orders",
                vec![column("id")],
                vec![],
                vec![],
                vec![trigger("orders_audit")],
                vec![],
            )],
        )];
        let operation = EditOperation::Create(EntityDraft::Trigger {
            schema: obj(SALES),
            table: obj("orders"),
            trigger: Trigger::new(
                id("trg_orders_audit_new"),
                obj("orders_audit"),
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
            ),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders_audit",
        );
    }

    #[test]
    fn extension_duplicate_is_rejected() {
        let extensions = [extension("pgcrypto")];
        let operation = EditOperation::Create(EntityDraft::Extension(Extension::new(
            id("ext_pgcrypto_new"),
            obj("pgcrypto"),
            ExtensionVersion::new("1.3").unwrap(),
            true,
            Reference::new("public", false).unwrap(),
            None,
        )));
        assert_duplicate(
            &validate_name_uniqueness(&[], &extensions, &operation),
            "pgcrypto",
        );
    }

    #[test]
    fn extension_rename_to_its_own_name_is_valid() {
        let existing = extension("pgcrypto");
        let extensions = [existing.clone()];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj("public"), obj("pgcrypto"), EntityKind::Extension).unwrap(),
            draft: EntityDraft::Extension(existing),
        };
        assert_valid(&validate_name_uniqueness(&[], &extensions, &operation));
    }

    #[test]
    fn create_index_collides_with_a_table_in_pg_class() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Create(EntityDraft::Index {
            schema: obj(SALES),
            table: obj("orders"),
            index: index("orders"),
        });
        assert_duplicate(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders",
        );
    }

    #[test]
    fn create_table_with_nested_index_named_like_the_table_is_rejected() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table_with(
                "orders",
                vec![column("id")],
                vec![],
                vec![index("orders")],
                vec![],
                vec![],
            ),
        });
        assert_duplicate_at(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders",
            "indexes[0].name",
        );
    }

    #[test]
    fn create_table_with_unique_named_like_the_table_is_rejected() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table_with(
                "orders",
                vec![column("id")],
                vec![unique_constraint("orders")],
                vec![],
                vec![],
                vec![],
            ),
        });
        assert_duplicate_at(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders",
            "constraints[0].name",
        );
    }

    #[test]
    fn create_table_with_unique_and_index_sharing_a_name_is_rejected() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table_with(
                "orders",
                vec![column("id")],
                vec![unique_constraint("foo")],
                vec![index("foo")],
                vec![],
                vec![],
            ),
        });
        assert_duplicate_at(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "foo",
            "constraints[0].name",
        );
    }

    #[test]
    fn create_table_with_check_named_like_the_table_is_valid() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table_with(
                "orders",
                vec![column("id")],
                vec![check_constraint("orders")],
                vec![],
                vec![],
                vec![],
            ),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn create_materialized_view_with_nested_index_named_like_the_view_is_rejected() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::MaterializedView {
            schema: obj(SALES),
            materialized_view: MaterializedView::new(
                id("mv_order_totals"),
                obj("order_totals"),
                vec![ViewColumn::new(obj("total"), data_type("bigint"), None)],
                Definition::new("SELECT 1").unwrap(),
                vec![],
                true,
                vec![index("order_totals")],
                None,
            ),
        });
        assert_duplicate_at(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "order_totals",
            "indexes[0].name",
        );
    }

    #[test]
    fn create_table_constraint_collides_with_named_domain_check() {
        let domain = DomainType::new(
            id("domain_positive_int"),
            obj("positive_int"),
            data_type("integer"),
            None,
            false,
            None,
            vec![DomainCheckConstraint::new(
                Some(obj("positive_id")),
                "VALUE > 0",
                false,
            )],
            None,
        );
        let schemas = [SchemaModel::new(
            id("sch_sales"),
            obj(SALES),
            None,
            vec![],
            vec![],
            vec![domain],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table_with(
                "orders",
                vec![column("id")],
                vec![check_constraint("positive_id")],
                vec![],
                vec![],
                vec![],
            ),
        });
        assert_duplicate_at(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "positive_id",
            "constraints[0].name",
        );
    }

    #[test]
    fn create_table_with_duplicate_column_names_in_the_draft_is_rejected() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table(
                "orders",
                vec![
                    column("id"),
                    Column::new(
                        id("col_id_2"),
                        obj("id"),
                        data_type("integer"),
                        None,
                        true,
                        ColumnGenerationRule::None,
                        None,
                    ),
                ],
            ),
        });
        assert_duplicate_at(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "id",
            "columns[1].name",
        );
    }

    #[test]
    fn rename_table_to_its_own_name_is_valid() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![column("id")]),
            },
        };
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn rename_table_keeping_its_unique_constraint_is_valid() {
        let existing = table_with(
            "orders",
            vec![column("id")],
            vec![unique_constraint("orders_id_key")],
            vec![],
            vec![],
            vec![],
        );
        let schemas = [schema_with_tables(SALES, vec![existing.clone()])];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: existing,
            },
        };
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }

    #[test]
    fn rename_table_to_its_own_index_name_is_rejected() {
        let existing = table_with(
            "orders",
            vec![column("id")],
            vec![],
            vec![index("orders_idx")],
            vec![],
            vec![],
        );
        let schemas = [schema_with_tables(SALES, vec![existing.clone()])];
        let renamed = Table::new(
            existing.id().clone(),
            obj("orders_idx"),
            None,
            false,
            existing.columns().to_vec(),
            existing.constraints().to_vec(),
            existing.indexes().to_vec(),
            existing.triggers().to_vec(),
            RowSecurity::new(false, false),
            existing.rls_policies().to_vec(),
            None,
            None,
        );
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: renamed,
            },
        };
        assert_duplicate_at(
            &validate_name_uniqueness(&schemas, &[], &operation),
            "orders_idx",
            "indexes[0].name",
        );
    }

    #[test]
    fn function_and_table_may_share_a_name() {
        let schemas = [sales_with_orders()];
        let operation = EditOperation::Create(EntityDraft::Function {
            schema: obj(SALES),
            function: function("orders", &[]),
        });
        assert_valid(&validate_name_uniqueness(&schemas, &[], &operation));
    }
}
