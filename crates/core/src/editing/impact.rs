//! Impact analyzer (`specs/model-editing/tasks.md` task 13): the analyze
//! half of C4 `ImpactAnalyzer`. Given a model and an [`EntityRef`]
//! target, walks the existing [`CrossReferenceGraph`] and returns an
//! [`ImpactReport`]. Does not mutate the model. Cascade removal is
//! task 14.
//!
//! ## Built from [`CrossReferenceGraph`], not a second graph
//!
//! Reverse engineering already records every FK, view dependency,
//! trigger-function, constraint-trigger table, partition-parent, and
//! sequence-owned-by edge (`crates/core/src/reverse_engineering/orchestrator.rs`).
//! This module rebuilds that same graph from the in-memory
//! [`SchemaModel`] list — same `register_entity` / `record` /
//! [`CrossReferenceKind`] vocabulary, qualified-name keys, catalog
//! namespaces — and queries `references_to` / `references_from`. It
//! does not invent a parallel graph type.
//!
//! ## Dependents versus external
//!
//! `dependents` are model-internal objects that reference the target
//! (C4 `DependencyKind`: foreign keys, views, triggers, partitions,
//! sequence defaults). `external` holds informational out-of-model
//! targets the deleted entity (or, for a schema, its content) points
//! at — spec Deletion exception: listed, not blockers.
//!
//! ## Schema delete
//!
//! Spec Schema management exception: the impact list is the schema's
//! whole content. Top-level occupants are listed as dependents;
//! `EntityRef.kind` identifies each occupant. `via` is the C4 relation
//! when the occupant is one (view, partition, sequence). Other
//! occupants are not graph edges — callers key off `entity.kind()`.
//! Cross-schema incoming edges are appended so a later cascade cannot
//! leave dangling references.

use super::{EntityKind, EntityRef};
use crate::model::{
    ConstraintKind, CrossReferenceGraph, CrossReferenceKind, EntityNamespace, ObjectName,
    ResolvedReference, SchemaModel, Table, Trigger,
};

/// How a [`Dependent`] relates to the deletion target (C4 `DependencyKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyKind {
    ForeignKey,
    View,
    Trigger,
    Partition,
    SequenceDefault,
}

/// One object on an [`ImpactReport`] (C4 `Dependent`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependent {
    entity: EntityRef,
    via: DependencyKind,
}

impl Dependent {
    fn new(entity: EntityRef, via: DependencyKind) -> Self {
        Self { entity, via }
    }

    pub fn entity(&self) -> &EntityRef {
        &self.entity
    }

    pub fn via(&self) -> DependencyKind {
        self.via
    }
}

/// Dependents of a deletion target, plus informational external refs
/// (C4 `ImpactReport`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImpactReport {
    dependents: Vec<Dependent>,
    external: Vec<Dependent>,
}

impl ImpactReport {
    pub fn dependents(&self) -> &[Dependent] {
        &self.dependents
    }

    pub fn external(&self) -> &[Dependent] {
        &self.external
    }
}

/// C4 `ImpactAnalyzer.analyze`: walk the cross-reference graph for
/// `target` without mutating `schemas`.
pub fn analyze(schemas: &[SchemaModel], target: &EntityRef) -> ImpactReport {
    if target.kind() == EntityKind::Schema {
        return analyze_schema(schemas, target.name());
    }

    let graph = cross_reference_graph(schemas);
    let mut dependents = Vec::new();
    let mut external = Vec::new();
    for key in target_lookup_keys(schemas, target) {
        collect_incoming(schemas, &graph, &key, &mut dependents);
        collect_outgoing(
            &graph,
            &key,
            target.kind() == EntityKind::Sequence,
            &mut dependents,
            &mut external,
        );
    }
    ImpactReport {
        dependents,
        external,
    }
}

fn analyze_schema(schemas: &[SchemaModel], schema_name: &ObjectName) -> ImpactReport {
    let Some(schema) = schema_named(schemas, schema_name) else {
        return ImpactReport::default();
    };
    let graph = cross_reference_graph(schemas);
    let mut dependents = schema_content_dependents(schema);
    let mut external = Vec::new();
    for key in schema_lookup_keys(schema) {
        collect_incoming(schemas, &graph, &key, &mut dependents);
        collect_outgoing(&graph, &key, true, &mut dependents, &mut external);
    }
    ImpactReport {
        dependents,
        external,
    }
}

fn collect_incoming(
    schemas: &[SchemaModel],
    graph: &CrossReferenceGraph,
    key: &str,
    dependents: &mut Vec<Dependent>,
) {
    for edge in graph.references_to(key) {
        for dependent in dependents_for_incoming(schemas, &edge) {
            push_unique(dependents, dependent);
        }
    }
}

fn collect_outgoing(
    graph: &CrossReferenceGraph,
    key: &str,
    include_owned_column: bool,
    dependents: &mut Vec<Dependent>,
    external: &mut Vec<Dependent>,
) {
    for edge in graph.references_from(key) {
        if include_owned_column
            && edge.kind() == CrossReferenceKind::SequenceOwnedBy
            && !edge.target().external()
            && let Some(dependent) = column_dependent_for_owned_by(edge.target().qualified_name())
        {
            push_unique(dependents, dependent);
        }
        if let Some(notice) = external_dependent(&edge) {
            push_unique(external, notice);
        }
    }
}

fn push_unique(list: &mut Vec<Dependent>, dependent: Dependent) {
    if !list.iter().any(|existing| existing == &dependent) {
        list.push(dependent);
    }
}

fn cross_reference_graph(schemas: &[SchemaModel]) -> CrossReferenceGraph {
    let mut graph = CrossReferenceGraph::new();
    for schema in schemas {
        register_relations_and_routines(&mut graph, schema);
    }
    for schema in schemas {
        record_table_edges(&mut graph, schema);
        record_view_edges(&mut graph, schema);
        record_sequence_edges(&mut graph, schema);
    }
    graph
}

fn register_relations_and_routines(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for table in schema.tables() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            table.name(),
        );
        register_columns(graph, schema.name(), table);
    }
    for view in schema.views() {
        register(graph, EntityNamespace::Relation, schema.name(), view.name());
    }
    for materialized_view in schema.materialized_views() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            materialized_view.name(),
        );
    }
    for sequence in schema.sequences() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            sequence.name(),
        );
    }
    for function in schema.functions() {
        register(
            graph,
            EntityNamespace::Routine,
            schema.name(),
            function.name(),
        );
    }
    for procedure in schema.procedures() {
        register(
            graph,
            EntityNamespace::Routine,
            schema.name(),
            procedure.name(),
        );
    }
}

fn record_table_edges(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for table in schema.tables() {
        let table_qn = qualified_name(schema.name(), table.name());
        for constraint in table.constraints() {
            if let ConstraintKind::ForeignKey {
                referenced_table, ..
            } = constraint.kind()
            {
                record(
                    graph,
                    &table_qn,
                    CrossReferenceKind::ForeignKey,
                    referenced_table.qualified_name(),
                );
            }
        }
        if let Some(parent) = table.partition_of() {
            record(
                graph,
                &table_qn,
                CrossReferenceKind::PartitionParent,
                parent.qualified_name(),
            );
        }
        for trigger in table.triggers() {
            record(
                graph,
                &table_qn,
                CrossReferenceKind::TriggerFunction,
                trigger.function().qualified_name(),
            );
            if let Some(constraint_table) = trigger.constraint_table() {
                record(
                    graph,
                    &table_qn,
                    CrossReferenceKind::ConstraintTriggerTable,
                    constraint_table.qualified_name(),
                );
            }
        }
    }
}

fn record_view_edges(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for view in schema.views() {
        let view_qn = qualified_name(schema.name(), view.name());
        for dependency in view.dependencies() {
            record(
                graph,
                &view_qn,
                CrossReferenceKind::ViewDependency,
                dependency.qualified_name(),
            );
        }
    }
    for materialized_view in schema.materialized_views() {
        let mv_qn = qualified_name(schema.name(), materialized_view.name());
        for dependency in materialized_view.dependencies() {
            record(
                graph,
                &mv_qn,
                CrossReferenceKind::ViewDependency,
                dependency.qualified_name(),
            );
        }
    }
}

fn record_sequence_edges(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for sequence in schema.sequences() {
        let sequence_qn = qualified_name(schema.name(), sequence.name());
        if let Some(owned_by) = sequence.owned_by() {
            record(
                graph,
                &sequence_qn,
                CrossReferenceKind::SequenceOwnedBy,
                owned_by.qualified_name(),
            );
        }
    }
}

fn qualified_name(schema: &ObjectName, object: &ObjectName) -> String {
    format!("{}.{}", schema.as_str(), object.as_str())
}

fn register(
    graph: &mut CrossReferenceGraph,
    namespace: EntityNamespace,
    schema: &ObjectName,
    object: &ObjectName,
) {
    graph
        .register_entity(namespace, qualified_name(schema, object))
        .expect("a qualified name built from two already-validated ObjectNames is never blank");
}

fn record(graph: &mut CrossReferenceGraph, source: &str, kind: CrossReferenceKind, target: &str) {
    graph.record(source, kind, target).expect(
        "source/target qualified names built from already-validated values are never blank",
    );
}

fn register_columns(graph: &mut CrossReferenceGraph, schema: &ObjectName, table: &Table) {
    for column in table.columns() {
        let table_qn = qualified_name(schema, table.name());
        graph
            .register_entity(
                EntityNamespace::Relation,
                format!("{table_qn}.{}", column.name().as_str()),
            )
            .expect("a qualified name built from already-validated ObjectNames is never blank");
    }
}

fn schema_named<'a>(schemas: &'a [SchemaModel], name: &ObjectName) -> Option<&'a SchemaModel> {
    schemas.iter().find(|schema| schema.name() == name)
}

fn find_table<'a>(schema: &'a SchemaModel, table_name: &ObjectName) -> Option<&'a Table> {
    schema
        .tables()
        .iter()
        .find(|table| table.name() == table_name)
}

fn find_table_in_model<'a>(
    schemas: &'a [SchemaModel],
    schema_name: &ObjectName,
    table_name: &ObjectName,
) -> Option<&'a Table> {
    schema_named(schemas, schema_name).and_then(|schema| find_table(schema, table_name))
}

fn split_qualified(qualified: &str) -> Option<(ObjectName, ObjectName)> {
    let (schema, object) = qualified.split_once('.')?;
    Some((ObjectName::new(schema).ok()?, ObjectName::new(object).ok()?))
}

fn split_column_qualified(qualified: &str) -> Option<(ObjectName, ObjectName, ObjectName)> {
    let (schema, rest) = qualified.split_once('.')?;
    let (table, column) = rest.split_once('.')?;
    Some((
        ObjectName::new(schema).ok()?,
        ObjectName::new(table).ok()?,
        ObjectName::new(column).ok()?,
    ))
}

fn dependency_kind(kind: CrossReferenceKind) -> DependencyKind {
    match kind {
        CrossReferenceKind::ForeignKey => DependencyKind::ForeignKey,
        CrossReferenceKind::ViewDependency => DependencyKind::View,
        CrossReferenceKind::TriggerFunction | CrossReferenceKind::ConstraintTriggerTable => {
            DependencyKind::Trigger
        }
        CrossReferenceKind::PartitionParent => DependencyKind::Partition,
        CrossReferenceKind::SequenceOwnedBy => DependencyKind::SequenceDefault,
    }
}

/// `via` for a schema occupant that is not itself a C4 graph relation.
/// Callers identify those rows by [`EntityRef::kind`]. The stored value
/// keeps [`Dependent`] well-typed and is not an incoming graph edge.
fn occupancy_via() -> DependencyKind {
    DependencyKind::ForeignKey
}

fn schema_occupant(schema: &ObjectName, object: &ObjectName, kind: EntityKind) -> Dependent {
    let via = match kind {
        EntityKind::View | EntityKind::MaterializedView => DependencyKind::View,
        EntityKind::Sequence => DependencyKind::SequenceDefault,
        EntityKind::Trigger => DependencyKind::Trigger,
        EntityKind::Partition => DependencyKind::Partition,
        EntityKind::Constraint => DependencyKind::ForeignKey,
        _ => occupancy_via(),
    };
    Dependent::new(
        EntityRef::new(schema.clone(), object.clone(), kind)
            .expect("schema occupants listed here are not table-scoped"),
        via,
    )
}

fn schema_content_dependents(schema: &SchemaModel) -> Vec<Dependent> {
    let schema_name = schema.name();
    let mut dependents = Vec::new();
    for sequence in schema.sequences() {
        dependents.push(schema_occupant(
            schema_name,
            sequence.name(),
            EntityKind::Sequence,
        ));
    }
    for enum_type in schema.enum_types() {
        dependents.push(schema_occupant(
            schema_name,
            enum_type.name(),
            EntityKind::Enum,
        ));
    }
    for domain in schema.domain_types() {
        dependents.push(schema_occupant(
            schema_name,
            domain.name(),
            EntityKind::Domain,
        ));
    }
    for composite in schema.composite_types() {
        dependents.push(schema_occupant(
            schema_name,
            composite.name(),
            EntityKind::Composite,
        ));
    }
    for table in schema.tables() {
        if let Some(parent) = table.partition_of()
            && let Some((_, parent_table)) = split_qualified(parent.qualified_name())
        {
            dependents.push(Dependent::new(
                EntityRef::with_parent_table(
                    schema_name.clone(),
                    parent_table,
                    table.name().clone(),
                    EntityKind::Partition,
                )
                .expect("Partition is table-scoped"),
                DependencyKind::Partition,
            ));
            continue;
        }
        dependents.push(schema_occupant(
            schema_name,
            table.name(),
            EntityKind::Table,
        ));
    }
    for view in schema.views() {
        dependents.push(schema_occupant(schema_name, view.name(), EntityKind::View));
    }
    for materialized_view in schema.materialized_views() {
        dependents.push(schema_occupant(
            schema_name,
            materialized_view.name(),
            EntityKind::MaterializedView,
        ));
    }
    for function in schema.functions() {
        dependents.push(schema_occupant(
            schema_name,
            function.name(),
            EntityKind::Function,
        ));
    }
    for procedure in schema.procedures() {
        dependents.push(schema_occupant(
            schema_name,
            procedure.name(),
            EntityKind::Procedure,
        ));
    }
    dependents
}

fn schema_lookup_keys(schema: &SchemaModel) -> Vec<String> {
    let mut keys = Vec::new();
    for table in schema.tables() {
        let table_qn = qualified_name(schema.name(), table.name());
        keys.push(table_qn.clone());
        for column in table.columns() {
            keys.push(format!("{table_qn}.{}", column.name().as_str()));
        }
    }
    for view in schema.views() {
        keys.push(qualified_name(schema.name(), view.name()));
    }
    for materialized_view in schema.materialized_views() {
        keys.push(qualified_name(schema.name(), materialized_view.name()));
    }
    for sequence in schema.sequences() {
        keys.push(qualified_name(schema.name(), sequence.name()));
    }
    for function in schema.functions() {
        keys.push(qualified_name(schema.name(), function.name()));
    }
    for procedure in schema.procedures() {
        keys.push(qualified_name(schema.name(), procedure.name()));
    }
    keys
}

fn target_lookup_keys(schemas: &[SchemaModel], target: &EntityRef) -> Vec<String> {
    match target.kind() {
        EntityKind::Schema => Vec::new(),
        EntityKind::Column => {
            let parent = target
                .parent_table()
                .expect("Column is table-scoped so parent_table is Some");
            vec![format!(
                "{}.{}.{}",
                target.schema().as_str(),
                parent.as_str(),
                target.name().as_str()
            )]
        }
        EntityKind::Table | EntityKind::Partition => {
            let qualified = qualified_name(target.schema(), target.name());
            let mut keys = vec![qualified.clone()];
            if let Some(table) = find_table_in_model(schemas, target.schema(), target.name()) {
                for column in table.columns() {
                    keys.push(format!("{qualified}.{}", column.name().as_str()));
                }
            }
            keys
        }
        _ => vec![qualified_name(target.schema(), target.name())],
    }
}

fn dependents_for_incoming(schemas: &[SchemaModel], edge: &ResolvedReference) -> Vec<Dependent> {
    let via = dependency_kind(edge.kind());
    let Some((schema_name, object_name)) = split_qualified(edge.source()) else {
        return Vec::new();
    };
    let Some(schema) = schema_named(schemas, &schema_name) else {
        return Vec::new();
    };
    match edge.kind() {
        CrossReferenceKind::ForeignKey => find_table(schema, &object_name)
            .into_iter()
            .flat_map(|table| {
                table
                    .constraints()
                    .iter()
                    .filter_map(move |constraint| match constraint.kind() {
                        ConstraintKind::ForeignKey {
                            referenced_table, ..
                        } if referenced_table.qualified_name()
                            == edge.target().qualified_name() =>
                        {
                            Some(Dependent::new(
                                EntityRef::with_parent_table(
                                    schema.name().clone(),
                                    table.name().clone(),
                                    constraint.name().clone(),
                                    EntityKind::Constraint,
                                )
                                .expect("Constraint is table-scoped"),
                                via,
                            ))
                        }
                        _ => None,
                    })
            })
            .collect(),
        CrossReferenceKind::ViewDependency => {
            if let Some(view) = schema
                .views()
                .iter()
                .find(|view| view.name() == &object_name)
            {
                return vec![Dependent::new(
                    EntityRef::new(schema.name().clone(), view.name().clone(), EntityKind::View)
                        .expect("View is schema-scoped"),
                    via,
                )];
            }
            if let Some(materialized_view) = schema
                .materialized_views()
                .iter()
                .find(|view| view.name() == &object_name)
            {
                return vec![Dependent::new(
                    EntityRef::new(
                        schema.name().clone(),
                        materialized_view.name().clone(),
                        EntityKind::MaterializedView,
                    )
                    .expect("MaterializedView is schema-scoped"),
                    via,
                )];
            }
            Vec::new()
        }
        CrossReferenceKind::TriggerFunction => find_table(schema, &object_name)
            .into_iter()
            .flat_map(|table| {
                table
                    .triggers()
                    .iter()
                    .filter(move |trigger| {
                        trigger.function().qualified_name() == edge.target().qualified_name()
                    })
                    .map(move |trigger| trigger_dependent(schema, table, trigger, via))
            })
            .collect(),
        CrossReferenceKind::ConstraintTriggerTable => find_table(schema, &object_name)
            .into_iter()
            .flat_map(|table| {
                table
                    .triggers()
                    .iter()
                    .filter(move |trigger| {
                        trigger.constraint_table().is_some_and(|reference| {
                            reference.qualified_name() == edge.target().qualified_name()
                        })
                    })
                    .map(move |trigger| trigger_dependent(schema, table, trigger, via))
            })
            .collect(),
        CrossReferenceKind::PartitionParent => find_table(schema, &object_name)
            .into_iter()
            .filter(|table| {
                table.partition_of().is_some_and(|reference| {
                    reference.qualified_name() == edge.target().qualified_name()
                })
            })
            .filter_map(|table| {
                let parent = table.partition_of()?;
                let (_, parent_table) = split_qualified(parent.qualified_name())?;
                Some(Dependent::new(
                    EntityRef::with_parent_table(
                        schema.name().clone(),
                        parent_table,
                        table.name().clone(),
                        EntityKind::Partition,
                    )
                    .expect("Partition is table-scoped"),
                    via,
                ))
            })
            .collect(),
        CrossReferenceKind::SequenceOwnedBy => schema
            .sequences()
            .iter()
            .find(|sequence| sequence.name() == &object_name)
            .map(|sequence| {
                Dependent::new(
                    EntityRef::new(
                        schema.name().clone(),
                        sequence.name().clone(),
                        EntityKind::Sequence,
                    )
                    .expect("Sequence is schema-scoped"),
                    via,
                )
            })
            .into_iter()
            .collect(),
    }
}

fn trigger_dependent(
    schema: &SchemaModel,
    table: &Table,
    trigger: &Trigger,
    via: DependencyKind,
) -> Dependent {
    Dependent::new(
        EntityRef::with_parent_table(
            schema.name().clone(),
            table.name().clone(),
            trigger.name().clone(),
            EntityKind::Trigger,
        )
        .expect("Trigger is table-scoped"),
        via,
    )
}

fn column_dependent_for_owned_by(target_qualified_name: &str) -> Option<Dependent> {
    let (schema, table, column) = split_column_qualified(target_qualified_name)?;
    Some(Dependent::new(
        EntityRef::with_parent_table(schema, table, column, EntityKind::Column)
            .expect("Column is table-scoped"),
        DependencyKind::SequenceDefault,
    ))
}

fn external_dependent(edge: &ResolvedReference) -> Option<Dependent> {
    if !edge.target().external() {
        return None;
    }
    let via = dependency_kind(edge.kind());
    let entity = match edge.kind() {
        CrossReferenceKind::TriggerFunction => {
            let (schema, object) = split_qualified(edge.target().qualified_name())?;
            EntityRef::new(schema, object, EntityKind::Function).ok()?
        }
        CrossReferenceKind::SequenceOwnedBy => {
            let (schema, table, column) = split_column_qualified(edge.target().qualified_name())?;
            EntityRef::with_parent_table(schema, table, column, EntityKind::Column).ok()?
        }
        CrossReferenceKind::ForeignKey
        | CrossReferenceKind::ConstraintTriggerTable
        | CrossReferenceKind::PartitionParent
        | CrossReferenceKind::ViewDependency => {
            let (schema, object) = split_qualified(edge.target().qualified_name())?;
            EntityRef::new(schema, object, EntityKind::Table).ok()?
        }
    };
    Some(Dependent::new(entity, via))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        Argument, ArgumentMode, Column, ColumnGenerationRule, CompositeAttribute, CompositeType,
        Constraint, ConstraintKind, ConstraintTriggerDetails, DataType, Deferrability, Definition,
        DeleteAction, DomainType, EntityId, EnumType, Function, Language, MatchType,
        MaterializedView, ParallelSafety, PartitionMembership, Procedure, Reference,
        ReferentialAction, RoutineSecurity, RowSecurity, Sequence, SourceCode, Table, Trigger,
        TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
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

    fn simple_column(column_id: &str, column_name: &str) -> Column {
        Column::new(
            id(column_id),
            name(column_name),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn simple_table(table_id: &str, table_name: &str, columns: Vec<Column>) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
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

    fn table_with_fk(
        table_id: &str,
        table_name: &str,
        constraint_id: &str,
        constraint_name: &str,
        referenced: &str,
        external: bool,
    ) -> Table {
        let fk = Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into()],
                referenced_table: Reference::new(referenced, external).unwrap(),
                referenced_columns: vec!["id".into()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            vec![fk],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn table_with_trigger(table_id: &str, table_name: &str, function: &str) -> Table {
        let trigger = Trigger::new(
            id("trg_audit"),
            name("orders_audit"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function, false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            vec![trigger],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn table_with_constraint_trigger(
        table_id: &str,
        table_name: &str,
        function: &str,
        constraint_table: &str,
    ) -> Table {
        let trigger = Trigger::new(
            id("trg_ri"),
            name("orders_ri"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function, false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::NotDeferrable,
                Some(Reference::new(constraint_table, false).unwrap()),
            )),
            None,
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            vec![trigger],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn partition_table(table_id: &str, table_name: &str, parent: &str) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            Some(PartitionMembership::new(
                Reference::new(parent, false).unwrap(),
                "FOR VALUES FROM (0) TO (100)",
                false,
            )),
        )
    }

    fn schema_with_tables(schema_id: &str, schema_name: &str, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            tables,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn simple_view(view_id: &str, view_name: &str, dependency: &str) -> View {
        View::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn simple_matview(view_id: &str, view_name: &str, dependency: &str) -> MaterializedView {
        MaterializedView::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, false).unwrap()],
            true,
            Vec::new(),
            None,
        )
    }

    fn simple_sequence(sequence_id: &str, sequence_name: &str, owned_by: Option<&str>) -> Sequence {
        Sequence::new(
            id(sequence_id),
            name(sequence_name),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            owned_by.map(|qualified| Reference::new(qualified, false).unwrap()),
            None,
        )
    }

    fn simple_function(function_id: &str, function_name: &str) -> Function {
        Function::new(
            id(function_id),
            name(function_name),
            vec![Argument::new(
                None,
                data_type("integer"),
                ArgumentMode::In,
                None,
            )],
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

    fn ref_of(schema: &str, object: &str, kind: EntityKind) -> EntityRef {
        EntityRef::new(name(schema), name(object), kind).unwrap()
    }

    fn names_and_kinds(report: &ImpactReport) -> Vec<(EntityKind, String)> {
        report
            .dependents()
            .iter()
            .map(|dependent| {
                (
                    dependent.entity().kind(),
                    dependent.entity().name().as_str().to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn analyze_lists_a_foreign_key_constraint_as_a_dependent() {
        let schemas = vec![
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![simple_table(
                    "tbl_employees",
                    "employees",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_fk(
                    "tbl_orders",
                    "orders",
                    "con_fk",
                    "orders_employees_fk",
                    "hr.employees",
                    false,
                )],
            ),
        ];

        let report = analyze(&schemas, &ref_of("hr", "employees", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        let dependent = &report.dependents()[0];
        assert_eq!(dependent.via(), DependencyKind::ForeignKey);
        assert_eq!(dependent.entity().kind(), EntityKind::Constraint);
        assert_eq!(dependent.entity().schema().as_str(), "sales");
        assert_eq!(dependent.entity().name().as_str(), "orders_employees_fk");
        assert_eq!(
            dependent.entity().parent_table().map(ObjectName::as_str),
            Some("orders")
        );
        assert!(report.external().is_empty());
    }

    #[test]
    fn analyze_lists_a_view_that_depends_on_the_target() {
        let view = simple_view("view_totals", "order_totals", "sales.orders");
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![view],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::View);
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::View);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "order_totals"
        );
    }

    #[test]
    fn analyze_lists_a_materialized_view_that_depends_on_the_target() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            vec![simple_matview(
                "mv_totals",
                "order_totals_mv",
                "sales.orders",
            )],
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::View);
        assert_eq!(
            report.dependents()[0].entity().kind(),
            EntityKind::MaterializedView
        );
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "order_totals_mv"
        );
    }

    #[test]
    fn analyze_lists_a_trigger_that_calls_the_target_function() {
        let schemas = vec![
            SchemaModel::new(
                id("sch_audit"),
                name("audit"),
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![simple_function("fn_log", "log_change")],
                Vec::new(),
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_trigger(
                    "tbl_orders",
                    "orders",
                    "audit.log_change",
                )],
            ),
        ];

        let report = analyze(
            &schemas,
            &ref_of("audit", "log_change", EntityKind::Function),
        );

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::Trigger);
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Trigger);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "orders_audit"
        );
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_constraint_trigger_that_references_the_target_table() {
        let schemas = vec![
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![simple_table(
                    "tbl_employees",
                    "employees",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_constraint_trigger(
                    "tbl_orders",
                    "orders",
                    "audit.log_change",
                    "hr.employees",
                )],
            ),
        ];

        let report = analyze(&schemas, &ref_of("hr", "employees", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::Trigger);
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Trigger);
        assert_eq!(report.dependents()[0].entity().name().as_str(), "orders_ri");
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_partition_of_the_target_table() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![
                simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
                partition_table("tbl_orders_p0", "orders_p0", "sales.orders"),
            ],
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::Partition);
        assert_eq!(
            report.dependents()[0].entity().kind(),
            EntityKind::Partition
        );
        assert_eq!(report.dependents()[0].entity().name().as_str(), "orders_p0");
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_sequence_owned_by_a_column_of_the_target_table() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_order_id", "order_id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Sequence);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "invoice_number_seq"
        );
    }

    #[test]
    fn analyze_lists_the_owned_column_when_deleting_a_sequence() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_order_id", "order_id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(
            &schemas,
            &ref_of("sales", "invoice_number_seq", EntityKind::Sequence),
        );

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Column);
        assert_eq!(report.dependents()[0].entity().name().as_str(), "order_id");
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_sequence_owned_by_the_target_column() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_order_id", "order_id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(
            &schemas,
            &EntityRef::with_parent_table(
                name("sales"),
                name("orders"),
                name("order_id"),
                EntityKind::Column,
            )
            .unwrap(),
        );

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Sequence);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "invoice_number_seq"
        );
    }

    #[test]
    fn analyze_lists_external_references_as_informational_not_dependents() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![table_with_fk(
                "tbl_orders",
                "orders",
                "con_fk",
                "orders_legacy_fk",
                "other_app.legacy_customers",
                true,
            )],
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert!(report.dependents().is_empty());
        assert_eq!(report.external().len(), 1);
        assert_eq!(report.external()[0].via(), DependencyKind::ForeignKey);
        assert_eq!(report.external()[0].entity().schema().as_str(), "other_app");
        assert_eq!(
            report.external()[0].entity().name().as_str(),
            "legacy_customers"
        );
    }

    #[test]
    fn analyze_schema_delete_lists_the_schema_whole_content() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence("seq_invoice", "invoice_number_seq", None)],
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            vec![DomainType::new(
                id("dom_positive"),
                name("positive_int"),
                data_type("integer"),
                None,
                false,
                None,
                Vec::new(),
                None,
            )],
            vec![CompositeType::new(
                id("comp_addr"),
                name("address"),
                vec![CompositeAttribute::new(
                    name("city"),
                    data_type("text"),
                    None,
                    None,
                )],
                None,
            )],
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![simple_view("view_totals", "order_totals", "sales.orders")],
            vec![simple_matview(
                "mv_totals",
                "order_totals_mv",
                "sales.orders",
            )],
            vec![simple_function("fn_add", "add")],
            vec![Procedure::new(
                id("proc_run"),
                name("run_job"),
                Vec::new(),
                Language::new("sql").unwrap(),
                RoutineSecurity::Invoker,
                Vec::new(),
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )],
        )];

        let report = analyze(&schemas, &EntityRef::for_schema(name("sales")));

        let listed = names_and_kinds(&report);
        assert!(listed.contains(&(EntityKind::Table, "orders".into())));
        assert!(listed.contains(&(EntityKind::View, "order_totals".into())));
        assert!(listed.contains(&(EntityKind::Sequence, "invoice_number_seq".into())));
        assert!(listed.contains(&(EntityKind::Enum, "status".into())));
        assert!(listed.contains(&(EntityKind::Function, "add".into())));
        assert!(listed.contains(&(EntityKind::Procedure, "run_job".into())));
        assert!(listed.contains(&(EntityKind::Domain, "positive_int".into())));
        assert!(listed.contains(&(EntityKind::Composite, "address".into())));
        assert!(listed.contains(&(EntityKind::MaterializedView, "order_totals_mv".into())));
        let view = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::View)
            .unwrap();
        assert_eq!(view.via(), DependencyKind::View);
        let sequence = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Sequence)
            .unwrap();
        assert_eq!(sequence.via(), DependencyKind::SequenceDefault);
        let table = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Table)
            .unwrap();
        assert_eq!(table.via(), occupancy_via());
        let occupant_enum = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Enum)
            .unwrap();
        assert_eq!(occupant_enum.via(), occupancy_via());
    }

    #[test]
    fn analyze_schema_delete_also_lists_cross_schema_dependents() {
        let schemas = vec![
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![table_with_fk(
                    "tbl_departments",
                    "departments",
                    "con_fk",
                    "departments_orders_fk",
                    "sales.orders",
                    false,
                )],
            ),
        ];

        let report = analyze(&schemas, &EntityRef::for_schema(name("sales")));

        let listed = names_and_kinds(&report);
        assert!(listed.contains(&(EntityKind::Table, "orders".into())));
        assert!(listed.contains(&(EntityKind::Constraint, "departments_orders_fk".into())));
        let fk = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Constraint)
            .unwrap();
        assert_eq!(fk.via(), DependencyKind::ForeignKey);
        assert_eq!(fk.entity().schema().as_str(), "hr");
    }

    #[test]
    fn analyze_schema_delete_also_lists_cross_schema_view_dependents() {
        let schemas = vec![
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            SchemaModel::new(
                id("sch_hr"),
                name("hr"),
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![simple_view("view_from_hr", "order_summary", "sales.orders")],
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ),
        ];

        let report = analyze(&schemas, &EntityRef::for_schema(name("sales")));

        let listed = names_and_kinds(&report);
        assert!(listed.contains(&(EntityKind::Table, "orders".into())));
        assert!(listed.contains(&(EntityKind::View, "order_summary".into())));
        let view = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::View)
            .unwrap();
        assert_eq!(view.via(), DependencyKind::View);
        assert_eq!(view.entity().schema().as_str(), "hr");
    }

    #[test]
    fn analyze_does_not_mutate_the_model() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![
                simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
                partition_table("tbl_orders_p0", "orders_p0", "sales.orders"),
            ],
        )];
        let before = schemas.clone();

        let _ = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(schemas, before);
    }

    #[test]
    fn analyze_of_an_unreferenced_entity_is_empty() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert!(report.dependents().is_empty());
        assert!(report.external().is_empty());
    }
}
