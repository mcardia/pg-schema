//! Proves `crate::project::reader::validate_project_file`
//! (`specs/project-save-load/tasks.md` task 6) against **real writer
//! output** — the exact same kind of artifact
//! `tests/project_writer_schema_validation.rs` already proves schema-valid
//! via Python's `jsonschema` (that file's own module docs). This file
//! reuses `write_project` the identical way (module docs there: "reuse or
//! adapt the rich fixtures project-save-load tasks 4/5 already built") to
//! build genuine, byte-for-byte writer output, then feeds it through this
//! task's own Rust reader — proving the reader accepts what the writer
//! actually produces, and that mutating one real, deeply nested field is
//! enough to make the reader refuse it, naming the file and the exact
//! JSON path.
//!
//! Unlike `project_writer_schema_validation.rs`, this file does not need
//! every entity kind covered (that exhaustive proof already exists there,
//! against the same three schemas) — a moderately rich schema (one table
//! with a column and a primary key) is enough real, nested JSON to mutate
//! for the violation-shape tests below.

use pg_schema_core::layout::{LayoutSnapshot, NodePosition, Position};
use pg_schema_core::model::{
    Column, ColumnGenerationRule, Constraint, ConstraintKind, DataType, Deferrability, EntityId,
    Extension, ExtensionVersion, ObjectName, Reference, RowSecurity, SchemaModel, Table,
};
use pg_schema_core::project::validate_project_file;
use pg_schema_core::project::{FileKind, ProjectFileReadError, ProjectWriteInput, write_project};

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

fn name(value: &str) -> ObjectName {
    ObjectName::new(value).unwrap()
}

fn dt(value: &str) -> DataType {
    DataType::new(value).unwrap()
}

fn orders_table() -> Table {
    let order_id = Column::new(
        id("col_order_id"),
        name("order_id"),
        dt("integer"),
        None,
        true,
        ColumnGenerationRule::None,
        None,
    );
    let primary_key = Constraint::new(
        id("con_orders_pkey"),
        name("orders_pkey"),
        ConstraintKind::PrimaryKey {
            columns: vec!["order_id".to_string()],
            include: vec![],
            deferrability: Deferrability::NotDeferrable,
        },
    );
    Table::new(
        id("tbl_orders"),
        name("orders"),
        None,
        false,
        vec![order_id],
        vec![primary_key],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        None,
        None,
    )
}

fn sales_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_sales"),
        name("sales"),
        Some("Sales schema".to_string()),
        vec![],
        vec![],
        vec![],
        vec![],
        vec![orders_table()],
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

fn hr_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_hr"),
        name("hr"),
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
        Some("data type for case-insensitive character strings".to_string()),
    )]
}

fn layout() -> LayoutSnapshot {
    let mut layout = LayoutSnapshot::new();
    layout.set_position(NodePosition::new(
        id("tbl_orders"),
        Position::new(240.0, 96.0),
        true,
    ));
    layout
}

/// Real writer output for a two-schema, one-extension, one-positioned-node
/// project — every test below starts from this and mutates a copy.
struct RealFileSet {
    manifest: String,
    sales_model_file: String,
    layout_file: String,
}

fn real_file_set() -> RealFileSet {
    let schemas = vec![sales_schema(), hr_schema()];
    let extensions = extensions();
    let layout = layout();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);
    let file_set = write_project(&input).unwrap();

    let sales_model_file = file_set
        .schemas()
        .iter()
        .find(|schema_file| schema_file.name().as_str() == "sales")
        .unwrap()
        .contents()
        .to_string();

    RealFileSet {
        manifest: file_set.manifest().to_string(),
        sales_model_file,
        layout_file: file_set.layout().to_string(),
    }
}

fn mutate(json: &str, edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut value: serde_json::Value = serde_json::from_str(json).unwrap();
    edit(&mut value);
    serde_json::to_string(&value).unwrap()
}

#[test]
fn real_writer_output_passes_the_reader_for_every_file_kind() {
    let files = real_file_set();

    assert!(validate_project_file("manifest.json", FileKind::Manifest, &files.manifest).is_ok());
    assert!(
        validate_project_file(
            "schemas/sales.json",
            FileKind::ModelFile,
            &files.sales_model_file,
        )
        .is_ok()
    );
    assert!(validate_project_file("layout.json", FileKind::LayoutFile, &files.layout_file).is_ok());
}

#[test]
fn a_missing_required_field_on_a_real_manifest_is_refused() {
    let files = real_file_set();
    let contents = mutate(&files.manifest, |value| {
        value.as_object_mut().unwrap().remove("layoutFile");
    });

    let error = validate_project_file("manifest.json", FileKind::Manifest, &contents)
        .expect_err("a manifest missing its required layoutFile must be refused");

    match error {
        ProjectFileReadError::SchemaViolation {
            file_identity,
            violated_keyword,
            reason,
            ..
        } => {
            assert_eq!(file_identity, "manifest.json");
            assert_eq!(violated_keyword, "required");
            assert!(reason.contains("layoutFile"), "reason was: {reason}");
        }
        other => panic!("expected SchemaViolation, got {other:?}"),
    }
}

#[test]
fn a_wrong_type_deep_inside_a_real_model_file_is_refused_with_its_exact_json_path() {
    let files = real_file_set();
    // `tables[0].columns[0].notNull` is a real, deeply nested boolean the
    // writer actually produced — set to a string instead.
    let contents = mutate(&files.sales_model_file, |value| {
        value["tables"][0]["columns"][0]["notNull"] = serde_json::json!("yes");
    });

    let error = validate_project_file("schemas/sales.json", FileKind::ModelFile, &contents)
        .expect_err("a non-boolean notNull must be refused");

    match error {
        ProjectFileReadError::SchemaViolation {
            file_identity,
            json_path,
            violated_keyword,
            ..
        } => {
            assert_eq!(file_identity, "schemas/sales.json");
            assert_eq!(json_path, "/tables/0/columns/0/notNull");
            assert_eq!(violated_keyword, "type");
        }
        other => panic!("expected SchemaViolation, got {other:?}"),
    }
}

#[test]
fn a_bad_enum_value_on_a_real_layout_file_is_refused() {
    let files = real_file_set();
    let contents = mutate(&files.layout_file, |value| {
        value["layoutMode"] = serde_json::json!("sideways");
    });

    let error = validate_project_file("layout.json", FileKind::LayoutFile, &contents)
        .expect_err("an out-of-enum layoutMode must be refused");

    match error {
        ProjectFileReadError::SchemaViolation {
            file_identity,
            json_path,
            violated_keyword,
            ..
        } => {
            assert_eq!(file_identity, "layout.json");
            assert_eq!(json_path, "/layoutMode");
            assert_eq!(violated_keyword, "enum");
        }
        other => panic!("expected SchemaViolation, got {other:?}"),
    }
}

#[test]
fn a_newer_format_version_on_a_real_file_is_reported_ahead_of_an_unrelated_real_schema_violation() {
    let files = real_file_set();
    // Two independent problems at once: formatVersion is newer than this
    // build supports, AND the required `id` field is also missing (which
    // would, on its own, be an ordinary SchemaViolation). The version
    // check must win.
    let contents = mutate(&files.sales_model_file, |value| {
        value["formatVersion"] = serde_json::json!(2);
        value.as_object_mut().unwrap().remove("id");
    });

    let error = validate_project_file("schemas/sales.json", FileKind::ModelFile, &contents)
        .expect_err("a newer formatVersion must be refused");

    match error {
        ProjectFileReadError::UnsupportedFormatVersion {
            file_identity,
            declared,
            supported,
            ..
        } => {
            assert_eq!(file_identity, "schemas/sales.json");
            assert_eq!(declared, 2);
            assert_eq!(supported, 1);
        }
        other => panic!(
            "expected UnsupportedFormatVersion (not the unrelated missing-id violation), got {other:?}"
        ),
    }
}

#[test]
fn an_unknown_field_added_deep_inside_a_real_file_survives_the_reader() {
    let files = real_file_set();
    let contents = mutate(&files.sales_model_file, |value| {
        value["tables"][0]["columns"][0]["fromAFutureAppVersion"] = serde_json::json!(42);
    });

    let result = validate_project_file("schemas/sales.json", FileKind::ModelFile, &contents);

    assert!(
        result.is_ok(),
        "an unknown field on a real, nested writer object must not be refused: {result:?}"
    );
}
