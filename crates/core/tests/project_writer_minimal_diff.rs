//! Proves `crate::project::write_project`'s minimal-diff guarantees
//! (`specs/project-save-load/tasks.md` task 5; `writer.rs`'s own module
//! doc: "Per-schema file granularity, layout isolation, byte-identical
//! resave, and the no-connection-details invariant are ... task 5's own
//! dedicated, separately tested concern") against spec.md's own acceptance
//! criteria:
//!
//! - "Given a just-saved project, when the user saves again without
//!   changes, then every file is byte-identical (zero git diff)."
//! - "Given an edit to one schema, when the user saves, then only that
//!   schema's model file (and the manifest, if applicable) changes; given
//!   only table moves, then only the layout file changes."
//! - "Given any project directory, then no connection host details or
//!   credentials appear in any file — a project references a connection by
//!   name only (verifiable by inspection)."
//!
//! ## Why this file builds its own fixture instead of reusing
//! `project_writer_schema_validation.rs`'s
//!
//! Each file under `tests/` compiles as its own separate binary crate, so
//! `project_writer_schema_validation.rs`'s own fixture builders
//! (`sales_schema`, `hr_schema`, …) are not visible here — they are private
//! functions in a different crate as far as the compiler is concerned.
//! Moving them into a shared `tests/common/mod.rs` purely for this task
//! would be a larger refactor than this task's own scope, and that file's
//! own fixture is deliberately maximal (every `Constraint`/`kind`, every
//! index shape, partitioning, …) for a different job — proving JSON Schema
//! conformance — where this task needs a fixture shaped for comparison:
//! two clearly distinct, independently editable schemas, at least one
//! extension, and at least one user-owned layout position, built through
//! small variation points (`sales_schema(with_extra_column,
//! check_not_valid)`) so a "before" and an "after" `ProjectWriteInput` can
//! differ in exactly one intended way per test.
//!
//! ## The no-connection-details invariant: why a structural argument, not
//! only a runtime check
//!
//! [`ProjectWriteInput`] bundles exactly three borrows —
//! `&[pg_schema_core::model::SchemaModel]`, `&[pg_schema_core::model::
//! Extension]`, `&pg_schema_core::layout::LayoutSnapshot]` — and nothing
//! else reaches `write_project`. Having read every one of those types'
//! field lists (`crates/core/src/model/schema_model.rs`,
//! `.../model/extension.rs`, `.../layout/store.rs`, and every entity type
//! `SchemaModel` transitively owns — `Table`, `Column`, `Constraint`,
//! `Index`, `Trigger`, `RlsPolicy`, `View`, `MaterializedView`, `Sequence`,
//! `EnumType`, `DomainType`, `CompositeType`, `Function`, `Procedure`, and
//! the shared `Reference`): none carries a host, port, database name,
//! username, TLS mode, or credential field of any kind — every field on
//! every one of these types is either an identity (`EntityId`/
//! `ObjectName`), a PostgreSQL-vocabulary structural fact (a data type, an
//! expression, a boolean flag, a `Reference` to another *catalog* object),
//! or free text (`comment`). `docs/reference/app-config.md`'s own
//! `ConnectionDefinition` shape — the one type in this whole codebase that
//! *does* carry `host`/`port`/`database`/`user`/`tlsMode` — lives in a
//! wholly separate bounded context (`crate::connection`) that
//! `crate::project`'s writer module never imports from (`writer.rs`'s own
//! `use` list has no `crate::connection` path, confirmed by reading the
//! module in full). No connection detail can reach this writer's output
//! because there is no code path by which one could arrive at its input in
//! the first place — this is `docs/reference/model-files.md`'s own words
//! for the same fact: "the acceptance-criterion invariant this section
//! exists to satisfy by construction, not by a rule a validator checks."
//!
//! Rust's type system cannot express "no reachable field is named `host`"
//! as a compile-time check without machinery (a custom derive walking
//! every nested type, or a linter rule) disproportionate to the actual
//! risk surface — three small, fully-read, hand-written DTO modules with
//! no macro-generated fields. The structural argument above is the
//! documented substitute a full read of the type graph gives instead. The
//! runtime test below
//! (`no_json_key_anywhere_in_the_output_matches_a_real_connectiondefinition_field_name`)
//! is this file's belt-and-suspenders complement to that argument, and
//! goes a step further than `project_writer_schema_validation.rs`'s own
//! `the_full_file_set_together_carries_no_data_the_manifest_must_never_carry`
//! in two ways: it checks *exact* JSON key names (parsed, not
//! lowercase-substring matched), which is what avoids a false positive on
//! the layout file's own legitimate `userOwned` key against a naive
//! `"user"` substring filter; and its forbidden-term list is exactly
//! `docs/reference/app-config.md`'s own `ConnectionDefinition` field names
//! (`host`, `port`, `database`, `user`, `tlsMode`), the real shape a
//! connection detail would take if one ever leaked, rather than an
//! independently hand-picked subset.

use pg_schema_core::layout::{LayoutMode, LayoutSnapshot, NodePosition, Position};
use pg_schema_core::model::{
    CheckConstraintDetails, Column, ColumnGenerationRule, Constraint, ConstraintKind, DataType,
    Deferrability, EntityId, Extension, ExtensionVersion, ObjectName, Reference, RowSecurity,
    SchemaModel, Table,
};
use pg_schema_core::project::{ProjectWriteInput, SchemaFile, write_project};

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

fn name(value: &str) -> ObjectName {
    ObjectName::new(value).unwrap()
}

fn dt(value: &str) -> DataType {
    DataType::new(value).unwrap()
}

/// `sales.customers` — the schema this file's tests edit. `with_extra_column`
/// and `check_not_valid` are this fixture's two variation points: each
/// per-schema-granularity test flips exactly one of them between its
/// "before" and "after" input, holding everything else (the other schema,
/// extensions, layout) fixed.
fn customers_table(with_extra_column: bool, check_not_valid: bool) -> Table {
    let mut columns = vec![
        Column::new(
            id("col_sales_customers_id"),
            name("id"),
            dt("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        ),
        Column::new(
            id("col_sales_customers_email"),
            name("email"),
            dt("text"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        ),
    ];
    if with_extra_column {
        columns.push(Column::new(
            id("col_sales_customers_phone"),
            name("phone"),
            dt("text"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        ));
    }

    let primary_key = Constraint::new(
        id("con_sales_customers_pkey"),
        name("customers_pkey"),
        ConstraintKind::PrimaryKey {
            columns: vec!["id".to_string()],
            include: vec![],
            deferrability: Deferrability::NotDeferrable,
        },
    );
    let email_check = Constraint::new(
        id("con_sales_customers_email_check"),
        name("customers_email_check"),
        ConstraintKind::Check(
            CheckConstraintDetails::new("email <> ''", check_not_valid, false).unwrap(),
        ),
    );

    Table::new(
        id("tbl_sales_customers"),
        name("customers"),
        None,
        false,
        columns,
        vec![primary_key, email_check],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        None,
        None,
    )
}

fn sales_schema(with_extra_column: bool, check_not_valid: bool) -> SchemaModel {
    SchemaModel::new(
        id("sch_sales"),
        name("sales"),
        Some("Sales schema".to_string()),
        vec![],
        vec![],
        vec![],
        vec![],
        vec![customers_table(with_extra_column, check_not_valid)],
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

/// `hr.employees` — this file's control schema: every per-schema-granularity
/// test asserts this schema's own model file stays byte-identical while
/// `sales` is edited.
fn hr_schema() -> SchemaModel {
    let employees = Table::new(
        id("tbl_hr_employees"),
        name("employees"),
        None,
        false,
        vec![Column::new(
            id("col_hr_employees_id"),
            name("id"),
            dt("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )],
        vec![],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        None,
        None,
    );
    SchemaModel::new(
        id("sch_hr"),
        name("hr"),
        Some("HR schema".to_string()),
        vec![],
        vec![],
        vec![],
        vec![],
        vec![employees],
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

/// A third, table-free schema, used only by the whole-schema add/remove
/// tests below.
fn audit_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_audit"),
        name("audit"),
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

fn extensions() -> Vec<Extension> {
    vec![Extension::new(
        id("ext_citext"),
        name("citext"),
        ExtensionVersion::new("1.6").unwrap(),
        true,
        Reference::new("public", true).unwrap(),
        Some("case-insensitive text".to_string()),
    )]
}

/// Both tables positioned, one of them (`tbl_sales_customers`) user-owned —
/// enough for the layout-isolation tests below to have a real position and
/// a real `userOwned` flag to flip.
fn layout_with_positions() -> LayoutSnapshot {
    let mut layout = LayoutSnapshot::new();
    layout.set_position(NodePosition::new(
        id("tbl_sales_customers"),
        Position::new(240.0, 96.0),
        true,
    ));
    layout.set_position(NodePosition::new(
        id("tbl_hr_employees"),
        Position::new(10.0, 20.0),
        false,
    ));
    layout
}

/// Looks up the [`SchemaFile`] named `schema_name` in `file_set`'s own
/// `schemas()` — helper shared by every comparative test below so a
/// mismatch reads as "sales's file changed", not "index 0's file changed".
fn schema_file_named<'a>(
    file_set: &'a pg_schema_core::project::ProjectFileSet,
    schema_name: &str,
) -> &'a SchemaFile {
    file_set
        .schemas()
        .iter()
        .find(|schema_file| schema_file.name().as_str() == schema_name)
        .unwrap_or_else(|| panic!("no schema file named {schema_name:?} in the file set"))
}

// ---------------------------------------------------------------------
// 1. Byte-identical resave
// ---------------------------------------------------------------------

#[test]
fn a_multi_schema_project_with_extensions_and_layout_resaves_byte_identical_with_no_input_change() {
    let schemas = vec![sales_schema(false, false), hr_schema()];
    let extensions = extensions();
    let layout = layout_with_positions();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);

    let first = write_project(&input).unwrap();
    let second = write_project(&input).unwrap();

    assert_eq!(
        first.manifest(),
        second.manifest(),
        "the manifest must be byte-identical across two saves of the same input"
    );
    assert_eq!(
        first.layout(),
        second.layout(),
        "the layout file must be byte-identical across two saves of the same input"
    );
    assert_eq!(first.schemas().len(), second.schemas().len());
    for schema_name in ["sales", "hr"] {
        assert_eq!(
            schema_file_named(&first, schema_name).contents(),
            schema_file_named(&second, schema_name).contents(),
            "{schema_name}'s own model file must be byte-identical across two saves of the same input"
        );
    }
}

// ---------------------------------------------------------------------
// 2. Per-schema file granularity — editing inside one schema
// ---------------------------------------------------------------------

#[test]
fn adding_a_column_to_one_schemas_table_touches_only_that_schemas_own_model_file() {
    let extensions = extensions();
    let layout = layout_with_positions();

    let before_schemas = vec![sales_schema(false, false), hr_schema()];
    let before_input = ProjectWriteInput::new(&before_schemas, &extensions, &layout);
    let before = write_project(&before_input).unwrap();

    let after_schemas = vec![sales_schema(true, false), hr_schema()];
    let after_input = ProjectWriteInput::new(&after_schemas, &extensions, &layout);
    let after = write_project(&after_input).unwrap();

    assert_eq!(
        before.manifest(),
        after.manifest(),
        "adding a column changes neither a schema's own id/name nor its file path, so the manifest must stay byte-identical"
    );
    assert_eq!(
        before.layout(),
        after.layout(),
        "the layout file must be unaffected by a model-only edit"
    );
    assert_eq!(
        schema_file_named(&before, "hr").contents(),
        schema_file_named(&after, "hr").contents(),
        "hr was not touched by this edit and must stay byte-identical"
    );
    let sales_before = schema_file_named(&before, "sales").contents();
    let sales_after = schema_file_named(&after, "sales").contents();
    assert_ne!(
        sales_before, sales_after,
        "sales was the edited schema and must change"
    );
    assert!(!sales_before.contains("\"phone\""));
    assert!(sales_after.contains("\"phone\""));
}

#[test]
fn changing_a_constraints_not_valid_flag_in_one_schema_touches_only_that_schemas_own_model_file() {
    let extensions = extensions();
    let layout = layout_with_positions();

    let before_schemas = vec![sales_schema(false, false), hr_schema()];
    let before_input = ProjectWriteInput::new(&before_schemas, &extensions, &layout);
    let before = write_project(&before_input).unwrap();

    let after_schemas = vec![sales_schema(false, true), hr_schema()];
    let after_input = ProjectWriteInput::new(&after_schemas, &extensions, &layout);
    let after = write_project(&after_input).unwrap();

    assert_eq!(before.manifest(), after.manifest());
    assert_eq!(before.layout(), after.layout());
    assert_eq!(
        schema_file_named(&before, "hr").contents(),
        schema_file_named(&after, "hr").contents(),
    );
    let sales_before = schema_file_named(&before, "sales").contents();
    let sales_after = schema_file_named(&after, "sales").contents();
    assert_ne!(sales_before, sales_after);

    let before_value: serde_json::Value = serde_json::from_str(sales_before).unwrap();
    let after_value: serde_json::Value = serde_json::from_str(sales_after).unwrap();
    let not_valid_at = |value: &serde_json::Value| {
        value["tables"][0]["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|constraint| constraint["kind"] == "check")
            .unwrap()["notValid"]
            .as_bool()
            .unwrap()
    };
    assert!(!not_valid_at(&before_value));
    assert!(not_valid_at(&after_value));
}

// ---------------------------------------------------------------------
// 2b. Per-schema file granularity — the manifest-touching case spec.md
// itself distinguishes: adding or removing a whole schema
// ---------------------------------------------------------------------

#[test]
fn adding_a_whole_schema_touches_the_manifest_but_leaves_every_other_schemas_file_byte_identical() {
    let extensions = extensions();
    let layout = layout_with_positions();

    let before_schemas = vec![sales_schema(false, false), hr_schema()];
    let before_input = ProjectWriteInput::new(&before_schemas, &extensions, &layout);
    let before = write_project(&before_input).unwrap();

    let after_schemas = vec![sales_schema(false, false), hr_schema(), audit_schema()];
    let after_input = ProjectWriteInput::new(&after_schemas, &extensions, &layout);
    let after = write_project(&after_input).unwrap();

    assert_ne!(
        before.manifest(),
        after.manifest(),
        "a new schemas[] entry must change the manifest"
    );
    assert_eq!(before.schemas().len(), 2);
    assert_eq!(after.schemas().len(), 3);
    assert_eq!(
        schema_file_named(&before, "sales").contents(),
        schema_file_named(&after, "sales").contents(),
        "sales is unaffected by adding audit and must stay byte-identical"
    );
    assert_eq!(
        schema_file_named(&before, "hr").contents(),
        schema_file_named(&after, "hr").contents(),
        "hr is unaffected by adding audit and must stay byte-identical"
    );
}

#[test]
fn removing_a_whole_schema_touches_the_manifest_but_leaves_the_remaining_schemas_file_byte_identical()
 {
    let extensions = extensions();
    let layout = layout_with_positions();

    let before_schemas = vec![sales_schema(false, false), hr_schema(), audit_schema()];
    let before_input = ProjectWriteInput::new(&before_schemas, &extensions, &layout);
    let before = write_project(&before_input).unwrap();

    let after_schemas = vec![sales_schema(false, false), hr_schema()];
    let after_input = ProjectWriteInput::new(&after_schemas, &extensions, &layout);
    let after = write_project(&after_input).unwrap();

    assert_ne!(
        before.manifest(),
        after.manifest(),
        "removing a schemas[] entry must change the manifest"
    );
    assert_eq!(before.schemas().len(), 3);
    assert_eq!(after.schemas().len(), 2);
    assert_eq!(
        schema_file_named(&before, "sales").contents(),
        schema_file_named(&after, "sales").contents(),
    );
    assert_eq!(
        schema_file_named(&before, "hr").contents(),
        schema_file_named(&after, "hr").contents(),
    );
}

// ---------------------------------------------------------------------
// 3. Layout isolation — the model held fixed, only the layout changes
// ---------------------------------------------------------------------

#[test]
fn moving_one_nodes_position_touches_only_the_layout_file() {
    let schemas = vec![sales_schema(false, false), hr_schema()];
    let extensions = extensions();

    let before_layout = layout_with_positions();
    let before_input = ProjectWriteInput::new(&schemas, &extensions, &before_layout);
    let before = write_project(&before_input).unwrap();

    let mut after_layout = layout_with_positions();
    after_layout.set_position(NodePosition::new(
        id("tbl_sales_customers"),
        Position::new(500.0, 700.0),
        true,
    ));
    let after_input = ProjectWriteInput::new(&schemas, &extensions, &after_layout);
    let after = write_project(&after_input).unwrap();

    assert_eq!(
        before.manifest(),
        after.manifest(),
        "a table move must never touch the manifest"
    );
    assert_eq!(
        schema_file_named(&before, "sales").contents(),
        schema_file_named(&after, "sales").contents(),
        "a table move must never touch a schema's own model file"
    );
    assert_eq!(
        schema_file_named(&before, "hr").contents(),
        schema_file_named(&after, "hr").contents(),
    );
    assert_ne!(
        before.layout(),
        after.layout(),
        "the layout file must change when a node moves"
    );
}

#[test]
fn flipping_one_nodes_user_owned_flag_touches_only_the_layout_file() {
    let schemas = vec![sales_schema(false, false), hr_schema()];
    let extensions = extensions();

    let before_layout = layout_with_positions();
    let before_input = ProjectWriteInput::new(&schemas, &extensions, &before_layout);
    let before = write_project(&before_input).unwrap();

    let mut after_layout = layout_with_positions();
    after_layout.set_position(NodePosition::new(
        id("tbl_hr_employees"),
        Position::new(10.0, 20.0),
        true, // was false in layout_with_positions()
    ));
    let after_input = ProjectWriteInput::new(&schemas, &extensions, &after_layout);
    let after = write_project(&after_input).unwrap();

    assert_eq!(before.manifest(), after.manifest());
    assert_eq!(
        schema_file_named(&before, "sales").contents(),
        schema_file_named(&after, "sales").contents(),
    );
    assert_eq!(
        schema_file_named(&before, "hr").contents(),
        schema_file_named(&after, "hr").contents(),
    );
    assert_ne!(before.layout(), after.layout());
}

#[test]
fn flipping_the_layout_mode_flag_touches_only_the_layout_file() {
    let schemas = vec![sales_schema(false, false), hr_schema()];
    let extensions = extensions();

    let before_layout = layout_with_positions();
    let before_input = ProjectWriteInput::new(&schemas, &extensions, &before_layout);
    let before = write_project(&before_input).unwrap();

    let mut after_layout = layout_with_positions();
    after_layout.set_layout_mode(LayoutMode::Automatic);
    let after_input = ProjectWriteInput::new(&schemas, &extensions, &after_layout);
    let after = write_project(&after_input).unwrap();

    assert_eq!(before.manifest(), after.manifest());
    assert_eq!(
        schema_file_named(&before, "sales").contents(),
        schema_file_named(&after, "sales").contents(),
    );
    assert_eq!(
        schema_file_named(&before, "hr").contents(),
        schema_file_named(&after, "hr").contents(),
    );
    assert_ne!(before.layout(), after.layout());
}

// ---------------------------------------------------------------------
// 4. No connection details in output
// ---------------------------------------------------------------------

/// Recursively collects every JSON object key in `value`, at any nesting
/// depth, appending them to `keys` — used below to check *exact* key names
/// rather than substring-matching the whole serialized text (module docs
/// above explain why that distinction matters).
fn collect_all_keys(value: &serde_json::Value, keys: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, nested) in map {
                keys.push(key.clone());
                collect_all_keys(nested, keys);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_all_keys(item, keys);
            }
        }
        _ => {}
    }
}

#[test]
fn no_json_key_anywhere_in_the_output_matches_a_real_connectiondefinition_field_name() {
    // The exact field names `docs/reference/app-config.md`'s own
    // `ConnectionDefinition` shape carries — the real shape a connection
    // detail would take if one ever leaked into a project file — plus
    // `password`, which that type never carries at all (module docs
    // above), checked here too as defense in depth.
    let forbidden_keys = ["host", "port", "database", "user", "tlsmode", "password"];

    let schemas = vec![sales_schema(false, false), hr_schema()];
    let extensions = extensions();
    let layout = layout_with_positions();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);
    let file_set = write_project(&input).unwrap();

    let mut all_keys = Vec::new();
    for json in [file_set.manifest(), file_set.layout()]
        .into_iter()
        .chain(file_set.schemas().iter().map(SchemaFile::contents))
    {
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        collect_all_keys(&value, &mut all_keys);
    }
    assert!(
        !all_keys.is_empty(),
        "sanity: the fixture must produce some JSON keys"
    );

    for key in &all_keys {
        let lowered = key.to_lowercase();
        assert!(
            !forbidden_keys.contains(&lowered.as_str()),
            "found {key:?} as a JSON key in the writer's output — a real ConnectionDefinition field name must never appear anywhere in a project file"
        );
    }
}
