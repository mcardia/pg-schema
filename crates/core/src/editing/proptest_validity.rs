//! Property tests for `specs/model-editing/tasks.md` task 16: every
//! successful [`super::EditOperationService::apply`] leaves a valid,
//! saveable ADR-007 model (plan.md test-strategy row "core model
//! validity"; spec criterion: the edited model remains valid/saveable
//! at every point).
//!
//! Sequences are valid *by construction* for the successful steps:
//! catalog names are `[a-z][a-z0-9_]{0,11}` so
//! [`crate::project::UnsafeSchemaNameError`] cannot fire. Failed apply
//! is included only as an explicit reject that must leave the previous
//! saveable state untouched.

use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

use super::{
    EditOperation, EditOperationService, EntityDraft, EntityKind, EntityRef, SchemaDraft, analyze,
};
use crate::layout::LayoutSnapshot;
use crate::model::{
    CheckConstraintDetails, Column, ColumnGenerationRule, Constraint, ConstraintKind, DataType,
    Deferrability, Definition, DeleteAction, EntityId, Function, Language, MatchType, ObjectName,
    ParallelSafety, Reference, ReferentialAction, RoutineSecurity, RowSecurity, SchemaModel,
    SourceCode, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn,
    Volatility,
};
use crate::project::{FileKind, ProjectWriteInput, validate_project_file, write_project};

const SCHEMA_ID: &str = "id_s0";
const TABLE_ID: &str = "id_t0";
const COLUMN_ID: &str = "id_c0";
const NESTED_COLUMN_ID: &str = "id_c1";
const NESTED_CONSTRAINT_ID: &str = "id_k0";
const FK_TABLE_ID: &str = "id_t1";
const FK_COLUMN_ID: &str = "id_t1_c0";
const FK_CONSTRAINT_ID: &str = "id_fk0";
const VIEW_ID: &str = "id_v0";
const VIEW_PLUS_ID: &str = "id_v1";
const EXTRA_SCHEMA_ID: &str = "id_s1";
const FUNCTION_ID: &str = "id_fn0";
const TRIGGER_ID: &str = "id_trg0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NestedKind {
    Column,
    CheckConstraint,
    UniqueConstraint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenameTarget {
    Schema,
    Table,
    Nested,
    /// Renaming a standalone routine, not a schema/table/column: proves
    /// the trigger's structured [`Reference`] to its function
    /// (`super::rename::Rename::function`) survives, the same shape as
    /// the fatal finding this step repairs (a renamed function a
    /// trigger names left [`crate::project::semantic`]'s
    /// `MissingInternalReference` on reload).
    Function,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeleteTarget {
    Schema,
    Table,
    Nested,
}

/// One generated script: the required create / nested / rename / delete
/// steps plus optional extra schema and explicit rejects.
#[derive(Debug, Clone)]
struct ValidityScript {
    nested: NestedKind,
    rename: RenameTarget,
    delete: DeleteTarget,
    rename_name: String,
    extra_schema: bool,
    leading_reject: bool,
    mid_reject: bool,
}

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

fn name(value: &str) -> ObjectName {
    ObjectName::new(value).unwrap()
}

fn integer_type() -> DataType {
    DataType::new("integer").unwrap()
}

fn simple_column(column_id: &str, column_name: &str) -> Column {
    Column::new(
        id(column_id),
        name(column_name),
        integer_type(),
        None,
        true,
        ColumnGenerationRule::None,
        None,
    )
}

fn table_from_parts(
    table_id: &str,
    table_name: &str,
    columns: Vec<Column>,
    constraints: Vec<Constraint>,
) -> Table {
    Table::new(
        id(table_id),
        name(table_name),
        None,
        false,
        columns,
        constraints,
        Vec::new(),
        Vec::new(),
        RowSecurity::new(false, false),
        Vec::new(),
        None,
        None,
    )
}

fn table_renamed(table: &Table, new_name: ObjectName) -> Table {
    Table::new(
        table.id().clone(),
        new_name,
        table.comment().map(str::to_string),
        table.unlogged(),
        table.columns().to_vec(),
        table.constraints().to_vec(),
        table.indexes().to_vec(),
        table.triggers().to_vec(),
        table.row_security(),
        table.rls_policies().to_vec(),
        table.partitioning().cloned(),
        table.partition_membership().cloned(),
    )
}

fn unique_constraint(constraint_id: &str, constraint_name: &str, column: &str) -> Constraint {
    Constraint::new(
        id(constraint_id),
        name(constraint_name),
        ConstraintKind::Unique {
            columns: vec![column.into()],
            include: Vec::new(),
            nulls_not_distinct: false,
            deferrability: Deferrability::NotDeferrable,
        },
    )
}

fn check_constraint(constraint_id: &str, constraint_name: &str) -> Constraint {
    Constraint::new(
        id(constraint_id),
        name(constraint_name),
        ConstraintKind::Check(CheckConstraintDetails::new("c0 > 0", false, false).unwrap()),
    )
}

fn fk_constraint(constraint_id: &str, constraint_name: &str, referenced: &str) -> Constraint {
    Constraint::new(
        id(constraint_id),
        name(constraint_name),
        ConstraintKind::ForeignKey {
            columns: vec!["c0".into()],
            referenced_table: Reference::new(referenced, false).unwrap(),
            referenced_columns: vec!["c0".into()],
            on_delete: DeleteAction::NoAction,
            on_update: ReferentialAction::NoAction,
            match_type: MatchType::Simple,
            deferrability: Deferrability::NotDeferrable,
            not_valid: false,
        },
    )
}

fn schema_create(schema_id: &str, schema_name: &str) -> EditOperation {
    EditOperation::Create(EntityDraft::Schema(SchemaDraft::new(
        id(schema_id),
        name(schema_name),
        None,
    )))
}

fn table_create(schema: &str, table: Table) -> EditOperation {
    EditOperation::Create(EntityDraft::Table {
        schema: name(schema),
        table,
    })
}

fn simple_view(view_id: &str, view_name: &str, dependency: &str) -> View {
    View::new(
        id(view_id),
        name(view_name),
        vec![ViewColumn::new(name("total"), integer_type(), None)],
        Definition::new("SELECT 1").unwrap(),
        vec![Reference::new(dependency, false).unwrap()],
        None,
        false,
        false,
        None,
    )
}

fn view_create(schema: &str, view: View) -> EditOperation {
    EditOperation::Create(EntityDraft::View {
        schema: name(schema),
        view,
    })
}

fn simple_trigger_function(function_id: &str, function_name: &str) -> Function {
    Function::new(
        id(function_id),
        name(function_name),
        Vec::new(),
        integer_type(),
        false,
        Language::new("plpgsql").unwrap(),
        Volatility::Volatile,
        RoutineSecurity::Invoker,
        Vec::new(),
        false,
        ParallelSafety::Unsafe,
        false,
        100.0,
        0.0,
        SourceCode::new("BEGIN RETURN NEW; END").unwrap(),
        None,
    )
}

fn function_create(schema: &str, function: Function) -> EditOperation {
    EditOperation::Create(EntityDraft::Function {
        schema: name(schema),
        function,
    })
}

fn function_update(target_name: &str, schema: &str, function: Function) -> EditOperation {
    EditOperation::Update {
        target: EntityRef::new(name(schema), name(target_name), EntityKind::Function).unwrap(),
        draft: EntityDraft::Function {
            schema: name(schema),
            function,
        },
    }
}

fn trigger_referencing(trigger_id: &str, trigger_name: &str, function_qualified: &str) -> Trigger {
    Trigger::new(
        id(trigger_id),
        name(trigger_name),
        TriggerTiming::Before,
        vec![TriggerEvent::Insert],
        TriggerLevel::Row,
        Reference::new(function_qualified, false).unwrap(),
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

fn trigger_create(schema: &str, table: &str, trigger: Trigger) -> EditOperation {
    EditOperation::Create(EntityDraft::Trigger {
        schema: name(schema),
        table: name(table),
        trigger,
    })
}

fn qualified(schema: &str, object: &str) -> String {
    format!("{schema}.{object}")
}

fn split_qualified(qualified_name: &str) -> Option<(&str, &str)> {
    qualified_name.split_once('.')
}

fn split_column_qualified(qualified_name: &str) -> Option<(&str, &str, &str)> {
    let (schema, rest) = qualified_name.split_once('.')?;
    let (table, column) = rest.split_once('.')?;
    Some((schema, table, column))
}

fn relation_exists(schemas: &[SchemaModel], qualified_name: &str) -> bool {
    let Some((schema_name, object_name)) = split_qualified(qualified_name) else {
        return false;
    };
    schemas.iter().any(|schema| {
        schema.name().as_str() == schema_name
            && (schema
                .tables()
                .iter()
                .any(|table| table.name().as_str() == object_name)
                || schema
                    .views()
                    .iter()
                    .any(|view| view.name().as_str() == object_name)
                || schema
                    .materialized_views()
                    .iter()
                    .any(|view| view.name().as_str() == object_name))
    })
}

fn routine_exists(schemas: &[SchemaModel], qualified_name: &str) -> bool {
    let Some((schema_name, object_name)) = split_qualified(qualified_name) else {
        return false;
    };
    schemas.iter().any(|schema| {
        schema.name().as_str() == schema_name
            && (schema
                .functions()
                .iter()
                .any(|function| function.name().as_str() == object_name)
                || schema
                    .procedures()
                    .iter()
                    .any(|procedure| procedure.name().as_str() == object_name))
    })
}

fn table_named<'a>(schemas: &'a [SchemaModel], qualified_name: &str) -> Option<&'a Table> {
    let (schema_name, object_name) = split_qualified(qualified_name)?;
    schemas.iter().find_map(|schema| {
        (schema.name().as_str() == schema_name)
            .then(|| {
                schema
                    .tables()
                    .iter()
                    .find(|table| table.name().as_str() == object_name)
            })
            .flatten()
    })
}

fn column_exists(schemas: &[SchemaModel], qualified_name: &str) -> bool {
    let Some((schema_name, table_name, column_name)) = split_column_qualified(qualified_name)
    else {
        return false;
    };
    schemas.iter().any(|schema| {
        schema.name().as_str() == schema_name
            && schema.tables().iter().any(|table| {
                table.name().as_str() == table_name
                    && table
                        .columns()
                        .iter()
                        .any(|column| column.name().as_str() == column_name)
            })
    })
}

fn assert_in_model_reference(
    schemas: &[SchemaModel],
    reference: &Reference,
    kind: &str,
    relation: bool,
) -> Result<(), TestCaseError> {
    if reference.external() {
        return Ok(());
    }
    let target = reference.qualified_name();
    let found = if relation {
        relation_exists(schemas, target)
    } else {
        routine_exists(schemas, target)
    };
    if found {
        Ok(())
    } else {
        Err(TestCaseError::fail(format!(
            "{kind} points at missing in-model {target}"
        )))
    }
}

/// Walks stored `Reference`s on remaining entities (FK, view deps,
/// partition parent, trigger function, sequence owned-by). Independent of
/// [`crate::model::CrossReferenceGraph::resolve`], which marks a missing
/// target `external` and would make a graph-knownness check tautological.
fn assert_stored_references_resolve(schemas: &[SchemaModel]) -> Result<(), TestCaseError> {
    for schema in schemas {
        for table in schema.tables() {
            for constraint in table.constraints() {
                if let ConstraintKind::ForeignKey {
                    referenced_table,
                    referenced_columns,
                    ..
                } = constraint.kind()
                {
                    assert_in_model_reference(schemas, referenced_table, "foreign key", true)?;
                    if !referenced_table.external() {
                        let Some(parent) = table_named(schemas, referenced_table.qualified_name())
                        else {
                            continue;
                        };
                        for column in referenced_columns {
                            if !parent
                                .columns()
                                .iter()
                                .any(|existing| existing.name().as_str() == column)
                            {
                                return Err(TestCaseError::fail(format!(
                                    "foreign key {} references missing column {column} on {}",
                                    constraint.name().as_str(),
                                    referenced_table.qualified_name()
                                )));
                            }
                        }
                    }
                }
            }
            if let Some(parent) = table.partition_of() {
                assert_in_model_reference(schemas, parent, "partition parent", true)?;
            }
            for trigger in table.triggers() {
                assert_in_model_reference(schemas, trigger.function(), "trigger function", false)?;
                if let Some(constraint_table) = trigger.constraint_table() {
                    assert_in_model_reference(
                        schemas,
                        constraint_table,
                        "constraint-trigger table",
                        true,
                    )?;
                }
            }
        }
        for view in schema.views() {
            for dependency in view.dependencies() {
                assert_in_model_reference(schemas, dependency, "view dependency", true)?;
            }
        }
        for materialized_view in schema.materialized_views() {
            for dependency in materialized_view.dependencies() {
                assert_in_model_reference(schemas, dependency, "matview dependency", true)?;
            }
        }
        for sequence in schema.sequences() {
            if let Some(owned_by) = sequence.owned_by()
                && !owned_by.external()
                && !column_exists(schemas, owned_by.qualified_name())
            {
                return Err(TestCaseError::fail(format!(
                    "sequence {} owned_by missing {}",
                    sequence.name().as_str(),
                    owned_by.qualified_name()
                )));
            }
        }
    }
    Ok(())
}

fn entity_exists(schemas: &[SchemaModel], target: &EntityRef) -> bool {
    match target.kind() {
        EntityKind::Schema => schemas.iter().any(|schema| schema.name() == target.name()),
        EntityKind::Table | EntityKind::Partition => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .tables()
                    .iter()
                    .any(|table| table.name() == target.name())
        }),
        EntityKind::Column => nested_exists(schemas, target, |table| {
            table
                .columns()
                .iter()
                .any(|column| column.name() == target.name())
        }),
        EntityKind::Constraint => nested_exists(schemas, target, |table| {
            table
                .constraints()
                .iter()
                .any(|constraint| constraint.name() == target.name())
        }),
        EntityKind::Index => nested_exists(schemas, target, |table| {
            table
                .indexes()
                .iter()
                .any(|index| index.name() == target.name())
        }),
        EntityKind::Trigger => nested_exists(schemas, target, |table| {
            table
                .triggers()
                .iter()
                .any(|trigger| trigger.name() == target.name())
        }),
        EntityKind::RlsPolicy => nested_exists(schemas, target, |table| {
            table
                .rls_policies()
                .iter()
                .any(|policy| policy.name() == target.name())
        }),
        EntityKind::View => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .views()
                    .iter()
                    .any(|view| view.name() == target.name())
        }),
        EntityKind::MaterializedView => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .materialized_views()
                    .iter()
                    .any(|view| view.name() == target.name())
        }),
        EntityKind::Function => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .functions()
                    .iter()
                    .any(|function| function.name() == target.name())
        }),
        EntityKind::Procedure => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .procedures()
                    .iter()
                    .any(|procedure| procedure.name() == target.name())
        }),
        EntityKind::Sequence => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .sequences()
                    .iter()
                    .any(|sequence| sequence.name() == target.name())
        }),
        EntityKind::Enum => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .enum_types()
                    .iter()
                    .any(|enum_type| enum_type.name() == target.name())
        }),
        EntityKind::Domain => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .domain_types()
                    .iter()
                    .any(|domain| domain.name() == target.name())
        }),
        EntityKind::Composite => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .composite_types()
                    .iter()
                    .any(|composite| composite.name() == target.name())
        }),
        EntityKind::Extension => false,
    }
}

fn nested_exists(
    schemas: &[SchemaModel],
    target: &EntityRef,
    predicate: impl Fn(&Table) -> bool,
) -> bool {
    let Some(parent) = target.parent_table() else {
        return false;
    };
    schemas.iter().any(|schema| {
        schema.name() == target.schema()
            && schema
                .tables()
                .iter()
                .any(|table| table.name() == parent && predicate(table))
    })
}

fn write_model(
    schemas: &[SchemaModel],
    extensions: &[crate::model::Extension],
) -> Result<crate::project::ProjectFileSet, TestCaseError> {
    let layout = LayoutSnapshot::new();
    write_project(&ProjectWriteInput::new(schemas, extensions, &layout))
        .map_err(|error| TestCaseError::fail(format!("write_project refused the model: {error}")))
}

fn assert_writable(
    schemas: &[SchemaModel],
    extensions: &[crate::model::Extension],
) -> Result<(), TestCaseError> {
    write_model(schemas, extensions).map(|_| ())
}

fn assert_saveable(
    schemas: &[SchemaModel],
    extensions: &[crate::model::Extension],
) -> Result<(), TestCaseError> {
    let file_set = write_model(schemas, extensions)?;
    validate_project_file("manifest.json", FileKind::Manifest, file_set.manifest()).map_err(
        |error| TestCaseError::fail(format!("manifest failed ADR-007 schema validate: {error}")),
    )?;
    for schema_file in file_set.schemas() {
        validate_project_file(
            schema_file.path(),
            FileKind::ModelFile,
            schema_file.contents(),
        )
        .map_err(|error| {
            TestCaseError::fail(format!(
                "model file {} failed ADR-007 schema validate: {error}",
                schema_file.path()
            ))
        })?;
    }
    validate_project_file("layout.json", FileKind::LayoutFile, file_set.layout()).map_err(
        |error| TestCaseError::fail(format!("layout failed ADR-007 schema validate: {error}")),
    )?;
    Ok(())
}

fn assert_live_writable(service: &EditOperationService) -> Result<(), TestCaseError> {
    assert_writable(service.schemas(), service.extensions())?;
    assert_stored_references_resolve(service.schemas())
}

fn assert_live_saveable(service: &EditOperationService) -> Result<(), TestCaseError> {
    assert_saveable(service.schemas(), service.extensions())?;
    assert_stored_references_resolve(service.schemas())
}

fn apply_ok(
    service: &mut EditOperationService,
    operation: &EditOperation,
) -> Result<(), TestCaseError> {
    match service.apply(operation) {
        Ok(_) => assert_live_writable(service),
        Err(error) => Err(TestCaseError::fail(format!(
            "successful-by-construction op failed: {error:?}"
        ))),
    }
}

fn apply_reject(
    service: &mut EditOperationService,
    operation: &EditOperation,
) -> Result<(), TestCaseError> {
    let before_schemas = service.schemas().to_vec();
    let before_extensions = service.extensions().to_vec();
    match service.apply(operation) {
        Ok(outcome) => Err(TestCaseError::fail(format!(
            "expected rejected apply, committed {outcome:?}"
        ))),
        Err(_) => {
            if service.schemas() != before_schemas.as_slice()
                || service.extensions() != before_extensions.as_slice()
            {
                return Err(TestCaseError::fail(
                    "rejected apply mutated the previous saveable state",
                ));
            }
            assert_live_writable(service)
        }
    }
}

fn apply_delete(
    service: &mut EditOperationService,
    target: EntityRef,
) -> Result<(), TestCaseError> {
    let dependents: Vec<EntityRef> = analyze(service.schemas(), &target)
        .dependents()
        .iter()
        .filter(|dependent| dependent.entity().kind() != EntityKind::Column)
        .map(|dependent| dependent.entity().clone())
        .collect();
    service
        .apply(&EditOperation::Delete(target.clone()))
        .map_err(|error| TestCaseError::fail(format!("delete failed: {error:?}")))?;
    assert_live_writable(service)?;
    for dependent in &dependents {
        if entity_exists(service.schemas(), dependent) {
            return Err(TestCaseError::fail(format!(
                "dependent {:?} {} survived cascade",
                dependent.kind(),
                dependent.name().as_str()
            )));
        }
    }
    Ok(())
}

fn table_by_id<'a>(
    schemas: &'a [SchemaModel],
    table_id: &EntityId,
) -> Result<(&'a SchemaModel, &'a Table), TestCaseError> {
    schemas
        .iter()
        .find_map(|schema| {
            schema
                .tables()
                .iter()
                .find(|table| table.id() == table_id)
                .map(|table| (schema, table))
        })
        .ok_or_else(|| TestCaseError::fail("expected table id to remain in the live model"))
}

fn schema_by_id<'a>(
    schemas: &'a [SchemaModel],
    schema_id: &EntityId,
) -> Result<&'a SchemaModel, TestCaseError> {
    schemas
        .iter()
        .find(|schema| schema.id() == schema_id)
        .ok_or_else(|| TestCaseError::fail("expected schema id to remain in the live model"))
}

fn nested_create(schema: &str, table: &str, nested: NestedKind) -> EditOperation {
    match nested {
        NestedKind::Column => EditOperation::Create(EntityDraft::Column {
            schema: name(schema),
            table: name(table),
            column: simple_column(NESTED_COLUMN_ID, "c1"),
        }),
        NestedKind::CheckConstraint => EditOperation::Create(EntityDraft::Constraint {
            schema: name(schema),
            table: name(table),
            constraint: check_constraint(NESTED_CONSTRAINT_ID, "k0"),
        }),
        NestedKind::UniqueConstraint => EditOperation::Create(EntityDraft::Constraint {
            schema: name(schema),
            table: name(table),
            constraint: unique_constraint(NESTED_CONSTRAINT_ID, "k0", "c0"),
        }),
    }
}

fn nested_kind(nested: NestedKind) -> EntityKind {
    match nested {
        NestedKind::Column => EntityKind::Column,
        NestedKind::CheckConstraint | NestedKind::UniqueConstraint => EntityKind::Constraint,
    }
}

fn nested_id(nested: NestedKind) -> EntityId {
    match nested {
        NestedKind::Column => id(NESTED_COLUMN_ID),
        NestedKind::CheckConstraint | NestedKind::UniqueConstraint => id(NESTED_CONSTRAINT_ID),
    }
}

fn find_nested_name(table: &Table, nested: NestedKind) -> Result<ObjectName, TestCaseError> {
    let wanted = nested_id(nested);
    match nested {
        NestedKind::Column => table
            .columns()
            .iter()
            .find(|column| column.id() == &wanted)
            .map(|column| column.name().clone())
            .ok_or_else(|| TestCaseError::fail("nested column missing")),
        NestedKind::CheckConstraint | NestedKind::UniqueConstraint => table
            .constraints()
            .iter()
            .find(|constraint| constraint.id() == &wanted)
            .map(|constraint| constraint.name().clone())
            .ok_or_else(|| TestCaseError::fail("nested constraint missing")),
    }
}

fn rename_nested(
    schema: &str,
    table: &Table,
    nested: NestedKind,
    new_name: &str,
) -> Result<EditOperation, TestCaseError> {
    let current = find_nested_name(table, nested)?;
    let target = EntityRef::with_parent_table(
        name(schema),
        table.name().clone(),
        current,
        nested_kind(nested),
    )
    .unwrap();
    let draft = match nested {
        NestedKind::Column => {
            let column = table
                .columns()
                .iter()
                .find(|column| column.id() == &nested_id(nested))
                .ok_or_else(|| TestCaseError::fail("nested column missing for rename"))?;
            EntityDraft::Column {
                schema: name(schema),
                table: table.name().clone(),
                column: Column::new(
                    column.id().clone(),
                    name(new_name),
                    column.data_type().clone(),
                    column.collation().map(str::to_string),
                    column.not_null(),
                    column.generation_rule().clone(),
                    column.comment().map(str::to_string),
                ),
            }
        }
        NestedKind::CheckConstraint | NestedKind::UniqueConstraint => {
            let constraint = table
                .constraints()
                .iter()
                .find(|constraint| constraint.id() == &nested_id(nested))
                .ok_or_else(|| TestCaseError::fail("nested constraint missing for rename"))?;
            EntityDraft::Constraint {
                schema: name(schema),
                table: table.name().clone(),
                constraint: Constraint::new(
                    constraint.id().clone(),
                    name(new_name),
                    constraint.kind().clone(),
                ),
            }
        }
    };
    Ok(EditOperation::Update { target, draft })
}

fn run_script(script: ValidityScript) -> Result<(), TestCaseError> {
    let mut service = EditOperationService::new(Vec::new(), Vec::new());
    assert_live_saveable(&service)?;

    if script.leading_reject {
        apply_reject(
            &mut service,
            &EditOperation::Delete(
                EntityRef::new(name("s0"), name("missing"), EntityKind::Table).unwrap(),
            ),
        )?;
    }

    apply_ok(&mut service, &schema_create(SCHEMA_ID, "s0"))?;
    apply_ok(
        &mut service,
        &table_create(
            "s0",
            table_from_parts(TABLE_ID, "t0", vec![simple_column(COLUMN_ID, "c0")], vec![]),
        ),
    )?;
    apply_ok(&mut service, &nested_create("s0", "t0", script.nested))?;
    apply_ok(
        &mut service,
        &function_create("s0", simple_trigger_function(FUNCTION_ID, "audit")),
    )?;
    apply_ok(
        &mut service,
        &trigger_create(
            "s0",
            "t0",
            trigger_referencing(TRIGGER_ID, "trg_audit", "s0.audit"),
        ),
    )?;

    match script.rename {
        RenameTarget::Schema => {
            apply_ok(
                &mut service,
                &EditOperation::Update {
                    target: EntityRef::for_schema(name("s0")),
                    draft: EntityDraft::Schema(SchemaDraft::new(
                        id(SCHEMA_ID),
                        name(&script.rename_name),
                        None,
                    )),
                },
            )?;
        }
        RenameTarget::Table => {
            let (schema, table) = table_by_id(service.schemas(), &id(TABLE_ID))?;
            let schema_name = schema.name().as_str().to_string();
            let current_name = table.name().as_str().to_string();
            let renamed = table_renamed(table, name(&script.rename_name));
            apply_ok(
                &mut service,
                &EditOperation::Update {
                    target: EntityRef::new(
                        name(&schema_name),
                        name(&current_name),
                        EntityKind::Table,
                    )
                    .unwrap(),
                    draft: EntityDraft::Table {
                        schema: name(&schema_name),
                        table: renamed,
                    },
                },
            )?;
        }
        RenameTarget::Nested => {
            let (schema, table) = table_by_id(service.schemas(), &id(TABLE_ID))?;
            let schema_name = schema.name().as_str().to_string();
            let operation = rename_nested(&schema_name, table, script.nested, &script.rename_name)?;
            apply_ok(&mut service, &operation)?;
        }
        RenameTarget::Function => {
            apply_ok(
                &mut service,
                &function_update(
                    "audit",
                    "s0",
                    simple_trigger_function(FUNCTION_ID, &script.rename_name),
                ),
            )?;
        }
    }

    let (schema, table) = table_by_id(service.schemas(), &id(TABLE_ID))?;
    let schema_name = schema.name().as_str().to_string();
    let referenced = qualified(schema.name().as_str(), table.name().as_str());
    apply_ok(
        &mut service,
        &table_create(
            &schema_name,
            table_from_parts(
                FK_TABLE_ID,
                "t1",
                vec![simple_column(FK_COLUMN_ID, "c0")],
                vec![fk_constraint(FK_CONSTRAINT_ID, "fk0", &referenced)],
            ),
        ),
    )?;

    apply_ok(
        &mut service,
        &view_create(&schema_name, simple_view(VIEW_ID, "v0", &referenced)),
    )?;
    apply_ok(
        &mut service,
        &view_create(
            &schema_name,
            simple_view(VIEW_PLUS_ID, "v1", &qualified(&schema_name, "v0")),
        ),
    )?;

    if script.extra_schema {
        apply_ok(&mut service, &schema_create(EXTRA_SCHEMA_ID, "s1"))?;
    }

    if script.mid_reject {
        let live_name = schema_by_id(service.schemas(), &id(SCHEMA_ID))?
            .name()
            .as_str()
            .to_string();
        apply_reject(&mut service, &schema_create("id_dup", &live_name))?;
    }

    let (schema, table) = table_by_id(service.schemas(), &id(TABLE_ID))?;
    let schema_name = schema.name().as_str().to_string();
    let table_name = table.name().as_str().to_string();
    let target = match script.delete {
        DeleteTarget::Schema => EntityRef::for_schema(name(&schema_name)),
        DeleteTarget::Table => {
            EntityRef::new(name(&schema_name), name(&table_name), EntityKind::Table).unwrap()
        }
        DeleteTarget::Nested => {
            let nested_name = find_nested_name(table, script.nested)?;
            EntityRef::with_parent_table(
                name(&schema_name),
                name(&table_name),
                nested_name,
                nested_kind(script.nested),
            )
            .unwrap()
        }
    };
    apply_delete(&mut service, target)?;
    assert_live_saveable(&service)
}

fn nested_kind_strategy() -> impl Strategy<Value = NestedKind> {
    prop_oneof![
        Just(NestedKind::Column),
        Just(NestedKind::CheckConstraint),
        Just(NestedKind::UniqueConstraint),
    ]
}

fn rename_target_strategy() -> impl Strategy<Value = RenameTarget> {
    prop_oneof![
        Just(RenameTarget::Schema),
        Just(RenameTarget::Table),
        Just(RenameTarget::Nested),
        Just(RenameTarget::Function),
    ]
}

fn delete_target_strategy() -> impl Strategy<Value = DeleteTarget> {
    prop_oneof![
        Just(DeleteTarget::Schema),
        Just(DeleteTarget::Table),
        Just(DeleteTarget::Nested),
    ]
}

/// Safe `[a-z][a-z0-9_]{0,11}` names that cannot collide with the
/// script's fixed `s0` / `t0` / `t1` / `c0` / `c1` / `k0` / `fk0` /
/// `s1` / `v0` / `v1` occupants (`z` prefix).
fn rename_name_strategy() -> impl Strategy<Value = String> {
    (0u8..=15).prop_map(|index| format!("z{index}"))
}

fn validity_script() -> impl Strategy<Value = ValidityScript> {
    (
        nested_kind_strategy(),
        rename_target_strategy(),
        delete_target_strategy(),
        rename_name_strategy(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(nested, rename, delete, rename_name, extra_schema, leading_reject, mid_reject)| {
                ValidityScript {
                    nested,
                    rename,
                    delete,
                    rename_name,
                    extra_schema,
                    leading_reject,
                    mid_reject,
                }
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    /// After every successful apply, live `schemas` + `extensions` write
    /// as an ADR-007 project. JSON Schema validation runs at the empty
    /// start and after the last apply (per-step `validate_project_file`
    /// would recompile validators on every apply). Remaining stored
    /// references (FK, view deps, …) must still name in-model objects.
    /// Rejected ops leave that state untouched.
    #[test]
    fn arbitrary_valid_edit_sequences_yield_a_saveable_adr007_model(
        script in validity_script(),
    ) {
        run_script(script)?;
    }
}
