//! Property tests for `specs/model-editing/tasks.md` task 16: every
//! successful [`super::EditOperationService::apply`] leaves a valid,
//! saveable ADR-007 model (plan.md test-strategy row "core model
//! validity"; spec criterion: the edited model remains valid/saveable
//! at every point).
//!
//! Sequences are valid *by construction* for the required steps:
//! catalog names are `[a-z][a-z0-9_]{0,11}` so
//! [`crate::project::UnsafeSchemaNameError`] cannot fire. Failed apply
//! is included as an explicit reject that must leave the previous
//! saveable state untouched.
//!
//! ## The probes
//!
//! Between the required steps and the final delete a script runs up to
//! three [`Probe`]s: one reference-carrying create per reference field of
//! `docs/reference/model-files.md` (an extension's `installSchema`, a
//! trigger's `function` and `constraintTable`, a sequence's `ownedBy`, a
//! foreign key's `referencedTable`, a view's and a materialized view's
//! `dependencies`), each over every combination of the reference being
//! internal or external and its target being present or absent; the three
//! routes by which an external reference's target enters the project; a
//! schema delete that hosts an extension; and a create that reuses an id.
//! A probe states the verdict the project reader's rules give its
//! decisive operation, and the property asserts that exact verdict: a
//! commit the reader would refuse, or a refusal of a state it would
//! accept, fails the case.
//!
//! ## The oracle
//!
//! After every apply, committed or refused, the live model is written and
//! checked three ways: [`walk::walk_file_set`] (an independent reading of
//! the written JSON: ids unique project-wide, every internal reference
//! resolved in its field's namespace, every external one accepted by
//! [`external_reference_accepted`]), [`assert_stored_references_resolve`]
//! (the same rules over the typed model) and `load_project` itself. The
//! walk is the independent half; `load_project` pins that the walk and the
//! reader agree on what they accepted.

use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

use super::{
    EditOperation, EditOperationService, EntityDraft, EntityKind, EntityRef, SchemaDraft, analyze,
};
use crate::layout::LayoutSnapshot;
use crate::model::{
    CheckConstraintDetails, Column, ColumnGenerationRule, Constraint, ConstraintKind,
    ConstraintTriggerDetails, DataType, Deferrability, Definition, DeleteAction, EntityId,
    Extension, ExtensionVersion, Function, Language, MatchType, MaterializedView, ObjectName,
    ParallelSafety, Procedure, Reference, ReferentialAction, RoutineSecurity, RowSecurity,
    SchemaModel, Sequence, SourceCode, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming,
    View, ViewColumn, Volatility,
};
use crate::project::{
    FileKind, ProjectFileSet, ProjectWriteInput, load_project, validate_project_file, write_project,
};

mod walk;

/// The standing rule for an `external: true` reference
/// (`docs/reference/model-files.md`, References between entities): accepted
/// exactly when its target has no entry anywhere in the project. Every
/// expectation of this file about an external reference goes through here.
fn external_reference_accepted(target_present: bool) -> bool {
    !target_present
}

/// Whether a reference carried by a draft is one the reader accepts: an
/// internal one resolves, an external one satisfies
/// [`external_reference_accepted`].
fn reference_commits(external: bool, target_present: bool) -> bool {
    if external {
        external_reference_accepted(target_present)
    } else {
        target_present
    }
}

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
    probes: Vec<Probe>,
}

/// One reference-carrying shape the script commits or is refused. Every
/// name and id a probe mints carries its position (`n`) in the script, so
/// probes never collide with each other or with the script's own entities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    /// Create an extension whose `installSchema` is the live schema
    /// (`present`) or a schema nobody models.
    ExtensionInstall { present: bool, external: bool },
    /// Create a trigger over the script's table bound to a function.
    TriggerFunction {
        target: FunctionTarget,
        external: bool,
    },
    /// Create a constraint trigger whose `constraintTable` is a relation.
    ConstraintTriggerTable {
        target: RelationTarget,
        external: bool,
    },
    /// Create a sequence owned by a column of the script's table, or by a
    /// column nobody models.
    OwnedBy { present: bool, external: bool },
    /// Create a table whose foreign key names the script's table, or one
    /// nobody models.
    ForeignKeyTarget { present: bool, external: bool },
    /// Create a view (or a materialized view) over the script's table, or
    /// over a relation nobody models.
    Dependency {
        materialized: bool,
        present: bool,
        external: bool,
    },
    /// Commit an external reference to an absent target, then create the
    /// target: the commit must keep the model loadable.
    TargetEnters(EntersRoute),
    /// Delete a schema that hosts an internal extension.
    DeleteHostSchema,
    /// Create an entity whose id another entity already holds.
    DuplicateId {
        family: IdFamily,
        collides_with: &'static str,
    },
}

/// What a trigger's `function` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FunctionTarget {
    Function,
    /// A procedure of that name only: a procedure never binds a trigger.
    ProcedureOnly,
    Absent,
}

/// What a constraint trigger's `constraintTable` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelationTarget {
    Table,
    View,
    Sequence,
    Absent,
}

/// The three ways an external reference's target comes to exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntersRoute {
    /// A schema is created over an external extension's `installSchema`.
    Schema,
    /// A table is created over an external foreign key's target.
    Table,
    /// A column is added over an external `ownedBy` target.
    Column,
}

/// The kind of the entity a [`Probe::DuplicateId`] creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdFamily {
    Schema,
    Table,
    /// A table whose column reuses the id.
    TableColumn,
    Extension,
    Function,
}

/// What the decisive operation of a probe did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Committed,
    Refused,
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

fn schema_exists(schemas: &[SchemaModel], schema_name: &str) -> bool {
    schemas
        .iter()
        .any(|schema| schema.name().as_str() == schema_name)
}

/// Tables, views, materialized views and sequences: the namespace of a
/// constraint trigger's `constraintTable` and of a view's dependencies.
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
                    .any(|view| view.name().as_str() == object_name)
                || schema
                    .sequences()
                    .iter()
                    .any(|sequence| sequence.name().as_str() == object_name))
    })
}

/// Functions only: a procedure never binds a trigger.
fn function_exists(schemas: &[SchemaModel], qualified_name: &str) -> bool {
    let Some((schema_name, object_name)) = split_qualified(qualified_name) else {
        return false;
    };
    schemas.iter().any(|schema| {
        schema.name().as_str() == schema_name
            && schema
                .functions()
                .iter()
                .any(|function| function.name().as_str() == object_name)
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

/// A stored reference must be one the reader accepts: resolved when
/// internal, unresolved when external.
fn assert_reference_decided(
    reference: &Reference,
    kind: &str,
    target_present: bool,
) -> Result<(), TestCaseError> {
    if reference_commits(reference.external(), target_present) {
        Ok(())
    } else {
        Err(TestCaseError::fail(format!(
            "{kind} {} reference {} while its target is {}",
            if reference.external() {
                "external"
            } else {
                "internal"
            },
            reference.qualified_name(),
            if target_present { "present" } else { "absent" },
        )))
    }
}

/// Walks stored `Reference`s on remaining entities (an extension's install
/// schema, FK, view deps, partition parent, trigger function and
/// `constraintTable`, sequence owned-by) in the namespace the reference
/// document assigns each field. Independent of
/// [`crate::model::CrossReferenceGraph::resolve`], which marks a missing
/// target `external` and would make a graph-knownness check tautological.
/// Duplicate ids are the JSON walk's ([`walk::walk_file_set`]).
fn assert_stored_references_resolve(
    schemas: &[SchemaModel],
    extensions: &[Extension],
) -> Result<(), TestCaseError> {
    for extension in extensions {
        let install_schema = extension.install_schema();
        assert_reference_decided(
            install_schema,
            "extension install schema",
            schema_exists(schemas, install_schema.qualified_name()),
        )?;
    }
    for schema in schemas {
        for table in schema.tables() {
            for constraint in table.constraints() {
                if let ConstraintKind::ForeignKey {
                    referenced_table,
                    referenced_columns,
                    ..
                } = constraint.kind()
                {
                    let parent = table_named(schemas, referenced_table.qualified_name());
                    assert_reference_decided(referenced_table, "foreign key", parent.is_some())?;
                    if let (false, Some(parent)) = (referenced_table.external(), parent) {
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
                assert_reference_decided(
                    parent,
                    "partition parent",
                    table_named(schemas, parent.qualified_name()).is_some(),
                )?;
            }
            for trigger in table.triggers() {
                assert_reference_decided(
                    trigger.function(),
                    "trigger function",
                    function_exists(schemas, trigger.function().qualified_name()),
                )?;
                if let Some(constraint_table) = trigger.constraint_table() {
                    assert_reference_decided(
                        constraint_table,
                        "constraint-trigger table",
                        relation_exists(schemas, constraint_table.qualified_name()),
                    )?;
                }
            }
        }
        for view in schema.views() {
            for dependency in view.dependencies() {
                assert_reference_decided(
                    dependency,
                    "view dependency",
                    relation_exists(schemas, dependency.qualified_name()),
                )?;
            }
        }
        for materialized_view in schema.materialized_views() {
            for dependency in materialized_view.dependencies() {
                assert_reference_decided(
                    dependency,
                    "matview dependency",
                    relation_exists(schemas, dependency.qualified_name()),
                )?;
            }
        }
        for sequence in schema.sequences() {
            if let Some(owned_by) = sequence.owned_by() {
                assert_reference_decided(
                    owned_by,
                    "sequence owned-by",
                    column_exists(schemas, owned_by.qualified_name()),
                )?;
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
    extensions: &[Extension],
) -> Result<ProjectFileSet, TestCaseError> {
    let layout = LayoutSnapshot::new();
    write_project(&ProjectWriteInput::new(schemas, extensions, &layout))
        .map_err(|error| TestCaseError::fail(format!("write_project refused the model: {error}")))
}

/// Reads a written file set back through the project reader.
fn assert_loads(file_set: &ProjectFileSet) -> Result<(), TestCaseError> {
    let parse = |text: &str| {
        serde_json::from_str::<serde_json::Value>(text)
            .map_err(|error| TestCaseError::fail(format!("a written file is not JSON: {error}")))
    };
    let mut schema_files = std::collections::HashMap::new();
    for file in file_set.schemas() {
        schema_files.insert(file.path().to_string(), parse(file.contents())?);
    }
    load_project(
        parse(file_set.manifest())?,
        &schema_files,
        parse(file_set.layout())?,
    )
    .map(|_| ())
    .map_err(|error| TestCaseError::fail(format!("load_project refused the saved model: {error}")))
}

fn assert_saveable(schemas: &[SchemaModel], extensions: &[Extension]) -> Result<(), TestCaseError> {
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

/// The live model writes, is accepted by the independent walk, resolves its
/// stored references over the typed model, and reloads through
/// `load_project`.
fn assert_live_loadable(service: &EditOperationService) -> Result<(), TestCaseError> {
    let file_set = write_model(service.schemas(), service.extensions())?;
    walk::walk_file_set(&file_set)
        .map_err(|violation| TestCaseError::fail(format!("independent walk: {violation}")))?;
    assert_stored_references_resolve(service.schemas(), service.extensions())?;
    assert_loads(&file_set)
}

/// [`assert_live_loadable`] plus ADR-007 JSON Schema validation of every
/// written file.
fn assert_live_saveable(service: &EditOperationService) -> Result<(), TestCaseError> {
    assert_saveable(service.schemas(), service.extensions())?;
    assert_live_loadable(service)
}

/// Applies `operation` and asserts the verdict the caller derived from the
/// reader's rules. A refusal leaves schemas, extensions and history
/// untouched; either way the live model stays loadable.
fn apply_expecting(
    service: &mut EditOperationService,
    operation: &EditOperation,
    expect_commit: bool,
    what: &str,
) -> Result<Verdict, TestCaseError> {
    let before_schemas = service.schemas().to_vec();
    let before_extensions = service.extensions().to_vec();
    let before_history = service.history().len();
    match (service.apply(operation), expect_commit) {
        (Ok(_), true) => {
            assert_live_loadable(service)?;
            Ok(Verdict::Committed)
        }
        (Err(error), true) => Err(TestCaseError::fail(format!(
            "{what}: expected a commit, refused: {error:?}"
        ))),
        (Ok(outcome), false) => Err(TestCaseError::fail(format!(
            "{what}: expected a refusal, committed {outcome:?}"
        ))),
        (Err(_), false) => {
            if service.schemas() != before_schemas.as_slice()
                || service.extensions() != before_extensions.as_slice()
                || service.history().len() != before_history
            {
                return Err(TestCaseError::fail(format!(
                    "{what}: a refused apply changed the previous saveable state"
                )));
            }
            assert_live_loadable(service)?;
            Ok(Verdict::Refused)
        }
    }
}

fn apply_ok(
    service: &mut EditOperationService,
    operation: &EditOperation,
) -> Result<(), TestCaseError> {
    apply_expecting(service, operation, true, "successful-by-construction op").map(|_| ())
}

fn apply_reject(
    service: &mut EditOperationService,
    operation: &EditOperation,
) -> Result<(), TestCaseError> {
    apply_expecting(service, operation, false, "explicit reject").map(|_| ())
}

/// An extension must follow its install schema out of the model: one
/// installed in the deleted schema is detached to `external`, every other
/// extension is untouched.
fn assert_extensions_after_delete(
    before: &[Extension],
    after: &[Extension],
    deleted_schema: &str,
) -> Result<(), TestCaseError> {
    if before.len() != after.len() {
        return Err(TestCaseError::fail(
            "a delete changed the number of extensions",
        ));
    }
    for (old, new) in before.iter().zip(after) {
        let detached = !old.install_schema().external()
            && old.install_schema().qualified_name() == deleted_schema;
        let expected = if detached {
            Extension::new(
                old.id().clone(),
                old.name().clone(),
                old.version().clone(),
                old.relocatable(),
                old.install_schema().with_external(true),
                old.comment().map(str::to_string),
            )
        } else {
            old.clone()
        };
        if new != &expected {
            return Err(TestCaseError::fail(format!(
                "extension {} after deleting schema {deleted_schema}: expected {expected:?}, found {new:?}",
                old.name().as_str()
            )));
        }
    }
    Ok(())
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
    let extensions_before = service.extensions().to_vec();
    service
        .apply(&EditOperation::Delete(target.clone()))
        .map_err(|error| TestCaseError::fail(format!("delete failed: {error:?}")))?;
    assert_live_loadable(service)?;
    if target.kind() == EntityKind::Schema {
        assert_extensions_after_delete(
            &extensions_before,
            service.extensions(),
            target.name().as_str(),
        )?;
    } else if service.extensions() != extensions_before.as_slice() {
        return Err(TestCaseError::fail(
            "a delete that is not a schema delete changed an extension",
        ));
    }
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

fn probe_id(position: usize, stem: &str) -> String {
    format!("id_q{position}{stem}")
}

fn probe_name(position: usize, stem: &str) -> String {
    format!("q{position}{stem}")
}

fn probe_extension(position: usize, id_stem: &str, host: &str, external: bool) -> Extension {
    Extension::new(
        id(&probe_id(position, id_stem)),
        name(&probe_name(position, "ext")),
        ExtensionVersion::new("1.0").unwrap(),
        true,
        Reference::new(host, external).unwrap(),
        None,
    )
}

fn extension_create(extension: Extension) -> EditOperation {
    EditOperation::Create(EntityDraft::Extension(extension))
}

fn probe_procedure(procedure_id: &str, procedure_name: &str) -> Procedure {
    Procedure::new(
        id(procedure_id),
        name(procedure_name),
        Vec::new(),
        Language::new("plpgsql").unwrap(),
        RoutineSecurity::Invoker,
        Vec::new(),
        SourceCode::new("BEGIN END").unwrap(),
        None,
    )
}

fn procedure_create(schema: &str, procedure: Procedure) -> EditOperation {
    EditOperation::Create(EntityDraft::Procedure {
        schema: name(schema),
        procedure,
    })
}

fn probe_sequence(sequence_id: &str, sequence_name: &str, owned_by: Option<Reference>) -> Sequence {
    Sequence::new(
        id(sequence_id),
        name(sequence_name),
        DataType::new("bigint").unwrap(),
        false,
        1,
        1,
        1,
        i64::MAX,
        1,
        false,
        owned_by,
        None,
    )
}

fn sequence_create(schema: &str, sequence: Sequence) -> EditOperation {
    EditOperation::Create(EntityDraft::Sequence {
        schema: name(schema),
        sequence,
    })
}

fn probe_view(view_id: &str, view_name: &str, dependency: Reference) -> (View, MaterializedView) {
    let columns = vec![ViewColumn::new(name("total"), integer_type(), None)];
    let definition = Definition::new("SELECT 1").unwrap();
    (
        View::new(
            id(view_id),
            name(view_name),
            columns.clone(),
            definition.clone(),
            vec![dependency.clone()],
            None,
            false,
            false,
            None,
        ),
        MaterializedView::new(
            id(view_id),
            name(view_name),
            columns,
            definition,
            vec![dependency],
            true,
            Vec::new(),
            None,
        ),
    )
}

/// A row trigger over a table bound to `function`, optionally a
/// constraint trigger over `constraint_table`.
fn probe_trigger(
    trigger_id: &str,
    trigger_name: &str,
    function: Reference,
    constraint_table: Option<Reference>,
) -> Trigger {
    Trigger::new(
        id(trigger_id),
        name(trigger_name),
        TriggerTiming::After,
        vec![TriggerEvent::Insert],
        TriggerLevel::Row,
        function,
        Vec::new(),
        None,
        None,
        None,
        None,
        true,
        constraint_table
            .map(|table| ConstraintTriggerDetails::new(Deferrability::NotDeferrable, Some(table))),
        None,
    )
}

/// A table with one column `c0` and, when `foreign_key` is set, a foreign
/// key (id, name, referenced table) onto that table's `c0`.
fn probe_table(
    table_id: &str,
    table_name: &str,
    column_id: &str,
    foreign_key: Option<(&str, &str, Reference)>,
) -> Table {
    let constraints = foreign_key
        .map(|(constraint_id, constraint_name, referenced)| {
            Constraint::new(
                id(constraint_id),
                name(constraint_name),
                ConstraintKind::ForeignKey {
                    columns: vec!["c0".into()],
                    referenced_table: referenced,
                    referenced_columns: vec!["c0".into()],
                    on_delete: DeleteAction::NoAction,
                    on_update: ReferentialAction::NoAction,
                    match_type: MatchType::Simple,
                    deferrability: Deferrability::NotDeferrable,
                    not_valid: false,
                },
            )
        })
        .into_iter()
        .collect();
    table_from_parts(
        table_id,
        table_name,
        vec![simple_column(column_id, "c0")],
        constraints,
    )
}

fn reference(qualified_name: &str, external: bool) -> Reference {
    Reference::new(qualified_name, external).unwrap()
}

/// The live names of the script's schema and table: renames may have
/// changed them since the script created them.
fn live_names(service: &EditOperationService) -> Result<(String, String), TestCaseError> {
    let (schema, table) = table_by_id(service.schemas(), &id(TABLE_ID))?;
    Ok((
        schema.name().as_str().to_string(),
        table.name().as_str().to_string(),
    ))
}

/// Runs one probe over the live model and returns the verdict of its
/// decisive operation. Every setup operation of a probe commits; the
/// decisive one is asserted against the reader's rules by
/// [`apply_expecting`].
fn run_probe(
    service: &mut EditOperationService,
    probe: Probe,
    position: usize,
) -> Result<Verdict, TestCaseError> {
    let (schema, table) = live_names(service)?;
    let pid = |stem: &str| probe_id(position, stem);
    let pname = |stem: &str| probe_name(position, stem);
    match probe {
        Probe::ExtensionInstall { present, external } => {
            let host = if present {
                schema.clone()
            } else {
                pname("gone")
            };
            apply_expecting(
                service,
                &extension_create(probe_extension(position, "e", &host, external)),
                reference_commits(external, present),
                "extension install schema",
            )
        }
        Probe::TriggerFunction { target, external } => {
            let function = qualified(&schema, &pname("fn"));
            match target {
                FunctionTarget::Function => apply_ok(
                    service,
                    &function_create(&schema, simple_trigger_function(&pid("f"), &pname("fn"))),
                )?,
                FunctionTarget::ProcedureOnly => apply_ok(
                    service,
                    &procedure_create(&schema, probe_procedure(&pid("f"), &pname("fn"))),
                )?,
                FunctionTarget::Absent => {}
            }
            let trigger = probe_trigger(
                &pid("g"),
                &pname("trg"),
                reference(&function, external),
                None,
            );
            apply_expecting(
                service,
                &trigger_create(&schema, &table, trigger),
                reference_commits(external, target == FunctionTarget::Function),
                "trigger function",
            )
        }
        Probe::ConstraintTriggerTable { target, external } => {
            apply_ok(
                service,
                &function_create(&schema, simple_trigger_function(&pid("f"), &pname("fn"))),
            )?;
            let relation = match target {
                RelationTarget::Table => qualified(&schema, &table),
                RelationTarget::View => {
                    let (view, _) = probe_view(
                        &pid("v"),
                        &pname("rel"),
                        reference(&qualified(&schema, &table), false),
                    );
                    apply_ok(service, &view_create(&schema, view))?;
                    qualified(&schema, &pname("rel"))
                }
                RelationTarget::Sequence => {
                    apply_ok(
                        service,
                        &sequence_create(&schema, probe_sequence(&pid("s"), &pname("rel"), None)),
                    )?;
                    qualified(&schema, &pname("rel"))
                }
                RelationTarget::Absent => qualified(&schema, &pname("none")),
            };
            let trigger = probe_trigger(
                &pid("g"),
                &pname("trg"),
                reference(&qualified(&schema, &pname("fn")), false),
                Some(reference(&relation, external)),
            );
            apply_expecting(
                service,
                &trigger_create(&schema, &table, trigger),
                reference_commits(external, target != RelationTarget::Absent),
                "constraint trigger table",
            )
        }
        Probe::OwnedBy { present, external } => {
            let column = if present {
                "c0".to_string()
            } else {
                pname("none")
            };
            let owner = format!("{schema}.{table}.{column}");
            apply_expecting(
                service,
                &sequence_create(
                    &schema,
                    probe_sequence(&pid("s"), &pname("seq"), Some(reference(&owner, external))),
                ),
                reference_commits(external, present),
                "sequence owned-by",
            )
        }
        Probe::ForeignKeyTarget { present, external } => {
            let referenced = if present {
                qualified(&schema, &table)
            } else {
                qualified(&schema, &pname("none"))
            };
            let created = probe_table(
                &pid("t"),
                &pname("t"),
                &pid("tc"),
                Some((&pid("k"), &pname("fk"), reference(&referenced, external))),
            );
            apply_expecting(
                service,
                &table_create(&schema, created),
                reference_commits(external, present),
                "foreign key target",
            )
        }
        Probe::Dependency {
            materialized,
            present,
            external,
        } => {
            let dependency = if present {
                qualified(&schema, &table)
            } else {
                qualified(&schema, &pname("none"))
            };
            let (view, materialized_view) =
                probe_view(&pid("v"), &pname("dep"), reference(&dependency, external));
            let operation = if materialized {
                EditOperation::Create(EntityDraft::MaterializedView {
                    schema: name(&schema),
                    materialized_view,
                })
            } else {
                view_create(&schema, view)
            };
            apply_expecting(
                service,
                &operation,
                reference_commits(external, present),
                "view dependency",
            )
        }
        Probe::TargetEnters(route) => {
            let late = pname("late");
            match route {
                EntersRoute::Schema => {
                    apply_ok(
                        service,
                        &extension_create(probe_extension(position, "e", &late, true)),
                    )?;
                    apply_expecting(
                        service,
                        &schema_create(&pid("s"), &late),
                        true,
                        "schema created over an external install schema",
                    )
                }
                EntersRoute::Table => {
                    let holder = probe_table(
                        &pid("t"),
                        &pname("t"),
                        &pid("tc"),
                        Some((
                            &pid("k"),
                            &pname("fk"),
                            reference(&qualified(&schema, &late), true),
                        )),
                    );
                    apply_ok(service, &table_create(&schema, holder))?;
                    apply_expecting(
                        service,
                        &table_create(&schema, probe_table(&pid("l"), &late, &pid("lc"), None)),
                        true,
                        "table created over an external foreign key target",
                    )
                }
                EntersRoute::Column => {
                    let owner = format!("{schema}.{table}.{late}");
                    apply_ok(
                        service,
                        &sequence_create(
                            &schema,
                            probe_sequence(&pid("s"), &pname("seq"), Some(reference(&owner, true))),
                        ),
                    )?;
                    apply_expecting(
                        service,
                        &EditOperation::Create(EntityDraft::Column {
                            schema: name(&schema),
                            table: name(&table),
                            column: simple_column(&pid("c"), &late),
                        }),
                        true,
                        "column added over an external ownedBy target",
                    )
                }
            }
        }
        Probe::DeleteHostSchema => {
            let host = pname("host");
            apply_ok(service, &schema_create(&pid("s"), &host))?;
            apply_ok(
                service,
                &extension_create(probe_extension(position, "e", &host, false)),
            )?;
            apply_delete(service, EntityRef::for_schema(name(&host)))?;
            Ok(Verdict::Committed)
        }
        Probe::DuplicateId {
            family,
            collides_with,
        } => {
            let operation = match family {
                IdFamily::Schema => schema_create(collides_with, &pname("d")),
                IdFamily::Table => table_create(
                    &schema,
                    probe_table(collides_with, &pname("d"), &pid("dc"), None),
                ),
                IdFamily::TableColumn => table_create(
                    &schema,
                    probe_table(&pid("d"), &pname("d"), collides_with, None),
                ),
                IdFamily::Extension => extension_create(Extension::new(
                    id(collides_with),
                    name(&pname("d")),
                    ExtensionVersion::new("1.0").unwrap(),
                    true,
                    reference(&pname("gone"), true),
                    None,
                )),
                IdFamily::Function => {
                    function_create(&schema, simple_trigger_function(collides_with, &pname("d")))
                }
            };
            apply_expecting(service, &operation, false, "create reusing an id")
        }
    }
}

fn run_script(script: ValidityScript) -> Result<Vec<Verdict>, TestCaseError> {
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

    let mut verdicts = Vec::new();
    for (position, probe) in script.probes.iter().enumerate() {
        verdicts.push(run_probe(&mut service, *probe, position)?);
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
    assert_live_saveable(&service)?;
    Ok(verdicts)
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

impl Probe {
    /// Every probe: the whole space, so the generator and the exhaustive
    /// test draw from one list.
    fn all() -> Vec<Probe> {
        const FLAGS: [bool; 2] = [false, true];
        const DUPLICATED_IDS: [&str; 5] = [SCHEMA_ID, TABLE_ID, COLUMN_ID, FUNCTION_ID, TRIGGER_ID];
        let mut probes = Vec::new();
        for present in FLAGS {
            for external in FLAGS {
                probes.push(Probe::ExtensionInstall { present, external });
                probes.push(Probe::OwnedBy { present, external });
                probes.push(Probe::ForeignKeyTarget { present, external });
                for materialized in FLAGS {
                    probes.push(Probe::Dependency {
                        materialized,
                        present,
                        external,
                    });
                }
            }
        }
        for external in FLAGS {
            for target in [
                FunctionTarget::Function,
                FunctionTarget::ProcedureOnly,
                FunctionTarget::Absent,
            ] {
                probes.push(Probe::TriggerFunction { target, external });
            }
            for target in [
                RelationTarget::Table,
                RelationTarget::View,
                RelationTarget::Sequence,
                RelationTarget::Absent,
            ] {
                probes.push(Probe::ConstraintTriggerTable { target, external });
            }
        }
        for route in [EntersRoute::Schema, EntersRoute::Table, EntersRoute::Column] {
            probes.push(Probe::TargetEnters(route));
        }
        probes.push(Probe::DeleteHostSchema);
        for family in [
            IdFamily::Schema,
            IdFamily::Table,
            IdFamily::TableColumn,
            IdFamily::Extension,
            IdFamily::Function,
        ] {
            for collides_with in DUPLICATED_IDS {
                probes.push(Probe::DuplicateId {
                    family,
                    collides_with,
                });
            }
        }
        probes
    }

    /// The reference field or route the probe drives.
    fn family(self) -> &'static str {
        match self {
            Probe::ExtensionInstall { .. } => "installSchema",
            Probe::TriggerFunction { .. } => "function",
            Probe::ConstraintTriggerTable { .. } => "constraintTable",
            Probe::OwnedBy { .. } => "ownedBy",
            Probe::ForeignKeyTarget { .. } => "referencedTable",
            Probe::Dependency { .. } => "dependencies",
            Probe::TargetEnters(_) => "target enters",
            Probe::DeleteHostSchema => "schema delete",
            Probe::DuplicateId { .. } => "duplicate id",
        }
    }
}

fn probes_strategy() -> impl Strategy<Value = Vec<Probe>> {
    prop::collection::vec(prop::sample::select(Probe::all()), 0..=3)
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
        probes_strategy(),
    )
        .prop_map(
            |(
                nested,
                rename,
                delete,
                rename_name,
                extra_schema,
                leading_reject,
                mid_reject,
                probes,
            )| {
                ValidityScript {
                    nested,
                    rename,
                    delete,
                    rename_name,
                    extra_schema,
                    leading_reject,
                    mid_reject,
                    probes,
                }
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    /// After every apply, live `schemas` + `extensions` write as an
    /// ADR-007 project that the independent walk accepts and
    /// `load_project` reads back. JSON Schema validation runs at the empty
    /// start and after the last apply (per-step `validate_project_file`
    /// would recompile validators on every apply). Each probe's decisive
    /// operation commits exactly when the reader's rules accept the state
    /// it would leave; a refused operation leaves the state and the
    /// history untouched.
    #[test]
    fn arbitrary_valid_edit_sequences_yield_a_saveable_adr007_model(
        script in validity_script(),
    ) {
        run_script(script)?;
    }
}

/// The probe space driven exhaustively, each probe alone under every
/// delete target and under the two renames that change the names a probe
/// resolves (the schema's and the table's; a nested or function rename
/// leaves them as they are): the generator above reaches every shape, and
/// every verdict is the reader's.
#[test]
fn every_probe_is_driven_under_every_delete_target_and_name_changing_rename() {
    use std::collections::BTreeMap;

    let probes = Probe::all();
    let mut tally: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut scripts = 0usize;
    for probe in &probes {
        for rename in [RenameTarget::Schema, RenameTarget::Table] {
            for delete in [
                DeleteTarget::Schema,
                DeleteTarget::Table,
                DeleteTarget::Nested,
            ] {
                let verdicts = run_script(ValidityScript {
                    nested: NestedKind::Column,
                    rename,
                    delete,
                    rename_name: "z0".to_string(),
                    extra_schema: false,
                    leading_reject: false,
                    mid_reject: false,
                    probes: vec![*probe],
                })
                .unwrap_or_else(|error| panic!("{probe:?} {rename:?} {delete:?}: {error}"));
                scripts += 1;
                let entry = tally.entry(probe.family()).or_default();
                match verdicts[0] {
                    Verdict::Committed => entry.0 += 1,
                    Verdict::Refused => entry.1 += 1,
                }
            }
        }
    }
    assert_eq!(scripts, probes.len() * 6);
    for family in [
        "installSchema",
        "function",
        "constraintTable",
        "ownedBy",
        "referencedTable",
        "dependencies",
    ] {
        let (committed, refused) = tally[family];
        assert!(
            committed > 0 && refused > 0,
            "{family}: {committed} committed, {refused} refused"
        );
    }
    for family in ["target enters", "schema delete"] {
        let (committed, refused) = tally[family];
        assert!(
            committed > 0 && refused == 0,
            "{family}: {committed} committed, {refused} refused"
        );
    }
    let (committed, refused) = tally["duplicate id"];
    assert!(
        committed == 0 && refused > 0,
        "duplicate id: {committed} committed, {refused} refused"
    );
}
