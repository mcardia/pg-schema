//! Proves `crate::project::write_project`'s real output validates against
//! the real published JSON Schemas (`docs/reference/model-files.md`'s own
//! standard for this exact kind of artifact — task 4's brief: "build a
//! representative `SchemaModel`/`Extension`/layout input ... and confirm
//! your writer's real output validates against
//! `docs/reference/{manifest,model-file,layout-file}.schema.json`").
//!
//! ## Why Python's `jsonschema`, not a new Rust dependency
//!
//! This workspace has no JSON-Schema-validating crate yet (checked:
//! `jsonschema` is absent from `Cargo.lock`). Two free/OSS options exist
//! (task 4's own brief names both): add the `jsonschema` crate
//! (crates.io, Apache-2.0/MIT) as a dev-dependency, or shell out to the
//! `jsonschema` Python package the coordinating session already used to
//! verify `docs/reference/*.schema.json` themselves
//! (`specs/project-save-load/tasks.md` tasks 1-2). This test takes the
//! second path: the Rust `jsonschema` crate's default features pull in
//! `reqwest` (HTTP `$ref` resolution) and its own TLS stack — a lot of
//! transitive dependency weight for a test that only ever validates
//! against local files with no external `$ref`s (confirmed:
//! `docs/reference/*.schema.json` each declare their own `$defs` and no
//! cross-file `$ref`, per model-files.md's own "Published JSON Schemas"
//! section) — whereas Python's `jsonschema` is already the exact tool
//! this same corpus was verified with, is free/OSS (MIT), and needs no
//! new Cargo dependency at all. This also matches the operator's own
//! standing Scripting Language Policy: structured-content parsing/
//! validation belongs in Python, not a shell one-liner reimplementing
//! JSON Schema semantics.

use std::io::Write;
use std::process::{Command, Stdio};

use pg_schema_core::layout::{LayoutSnapshot, NodePosition, Position};
use pg_schema_core::model::{
    AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, CheckOption, Column,
    ColumnGenerationRule, ColumnOrExpression, CompositeAttribute, CompositeType, Constraint,
    ConstraintKind, ConstraintTriggerDetails, DataType, Deferrability, Definition, DeleteAction,
    DomainCheckConstraint, DomainType, EntityId, EnumType, ExclusionElement, Extension,
    ExtensionVersion, Function, IdentityGeneration, IdentitySequence, Index, IndexColumn, Language,
    MatchType, MaterializedView, NullsOrder, ObjectName, OperatorClass, ParallelSafety,
    PartitionMembership, PartitionStrategy, Partitioning, PolicyCommand, Procedure, Reference,
    ReferentialAction, RlsPolicy, RoutineSecurity, RowSecurity, SchemaModel, Sequence, SortOrder,
    SourceCode, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn,
    Volatility,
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

/// Builds `sales.orders`: a partitioned parent exercising every
/// `Constraint`/`kind`, both index shapes with operator-class parameters,
/// an ordinary and a constraint trigger, an RLS policy, and every column
/// generation rule.
fn orders_table() -> Table {
    let order_id = Column::new(
        id("col_order_id"),
        name("order_id"),
        dt("integer"),
        None,
        true,
        ColumnGenerationRule::Identity(
            IdentityGeneration::Always,
            IdentitySequence::new(dt("integer"), false, 1, 1, 1, 2_147_483_647, 1, false),
        ),
        None,
    );
    let customer_id = Column::new(
        id("col_customer_id"),
        name("customer_id"),
        dt("uuid"),
        None,
        true,
        ColumnGenerationRule::None,
        None,
    );
    let total = Column::new(
        id("col_total"),
        name("total"),
        dt("numeric(12,2)"),
        None,
        false,
        ColumnGenerationRule::DefaultExpression("0".to_string()),
        None,
    );
    let description = Column::new(
        id("col_description"),
        name("description"),
        dt("text"),
        Some("en_US.utf8".to_string()),
        false,
        ColumnGenerationRule::GeneratedExpression("sku || ' ' || notes".to_string()),
        Some("Derived description".to_string()),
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
    let unique = Constraint::new(
        id("con_orders_customer_unique"),
        name("orders_customer_unique"),
        ConstraintKind::Unique {
            columns: vec!["customer_id".to_string()],
            include: vec!["total".to_string()],
            nulls_not_distinct: true,
            deferrability: Deferrability::NotDeferrable,
        },
    );
    let foreign_key = Constraint::new(
        id("con_orders_customer_fk"),
        name("orders_customer_fk"),
        ConstraintKind::ForeignKey {
            columns: vec!["customer_id".to_string()],
            referenced_table: Reference::new("sales.customers", true).unwrap(),
            referenced_columns: vec!["id".to_string()],
            on_delete: DeleteAction::SetNull {
                columns: Some(vec!["customer_id".to_string()]),
            },
            on_update: ReferentialAction::NoAction,
            match_type: MatchType::Full,
            deferrability: Deferrability::Deferrable {
                initially_deferred: true,
            },
            not_valid: true,
        },
    );
    let check = Constraint::new(
        id("con_orders_total_check"),
        name("orders_total_check"),
        ConstraintKind::Check(CheckConstraintDetails::new("total >= 0", false, true).unwrap()),
    );
    let mut operator_class_parameters = std::collections::BTreeMap::new();
    operator_class_parameters.insert("siglen".to_string(), "32".to_string());
    let exclusion = Constraint::new(
        id("con_orders_excl"),
        name("orders_excl"),
        ConstraintKind::Exclusion {
            using: AccessMethod::new("gist").unwrap(),
            elements: vec![
                ExclusionElement::new(
                    ColumnOrExpression::Column("customer_id".to_string()),
                    None,
                    None,
                    None,
                    None,
                    "=",
                ),
                ExclusionElement::new(
                    ColumnOrExpression::Expression("during".to_string()),
                    Some(OperatorClass::new(
                        "gist_trgm_ops",
                        operator_class_parameters,
                    )),
                    Some(SortOrder::Desc),
                    Some(NullsOrder::Last),
                    Some("en_US.utf8".to_string()),
                    "&&",
                ),
            ],
            predicate: Some("total > 0".to_string()),
            include: vec!["total".to_string()],
            deferrability: Deferrability::NotDeferrable,
        },
    );

    let expression_index = Index::new(
        id("idx_orders_description_lower"),
        name("orders_description_lower_idx"),
        false,
        AccessMethod::new("btree").unwrap(),
        vec![IndexColumn::new(
            ColumnOrExpression::Expression("lower(description)".to_string()),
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
        id("idx_orders_total_partial"),
        name("orders_total_partial_idx"),
        true,
        AccessMethod::new("btree").unwrap(),
        vec![IndexColumn::new(
            ColumnOrExpression::Column("total".to_string()),
            None,
            Some(SortOrder::Asc),
            Some(NullsOrder::First),
            None,
        )],
        vec![],
        true,
        Some("total > 100".to_string()),
    );

    let audit_trigger = Trigger::new(
        id("trg_orders_audit"),
        name("orders_audit"),
        TriggerTiming::After,
        vec![TriggerEvent::Update],
        TriggerLevel::Row,
        Reference::new("audit.log_change", true).unwrap(),
        vec!["arg1".to_string()],
        Some(vec!["total".to_string()]),
        Some("NEW.total <> OLD.total".to_string()),
        None,
        None,
        true,
        None,
        None,
    );
    let constraint_trigger = Trigger::new(
        id("trg_orders_fk_check"),
        name("orders_fk_check"),
        TriggerTiming::After,
        vec![TriggerEvent::Insert],
        TriggerLevel::Row,
        Reference::new("sales.check_fk", false).unwrap(),
        vec![],
        None,
        None,
        None,
        None,
        true,
        Some(ConstraintTriggerDetails::new(
            Deferrability::Deferrable {
                initially_deferred: true,
            },
            Some(Reference::new("legacy.orders_history", true).unwrap()),
        )),
        None,
    );

    let policy = RlsPolicy::new(
        id("pol_orders_sales_read"),
        name("orders_sales_read"),
        true,
        PolicyCommand::Select,
        vec!["acme_sales".to_string()],
        Some("true".to_string()),
        None,
        None,
    );

    Table::new(
        id("tbl_sales_orders"),
        name("orders"),
        None,
        false,
        vec![order_id, customer_id, total, description],
        vec![primary_key, unique, foreign_key, check, exclusion],
        vec![expression_index, partial_index],
        vec![audit_trigger, constraint_trigger],
        RowSecurity::new(true, false),
        vec![policy],
        Some(Partitioning::new(
            PartitionStrategy::Range,
            vec!["order_date".to_string()],
        )),
        None,
    )
}

fn orders_2024_partition() -> Table {
    Table::new(
        id("tbl_sales_orders_2024"),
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
    )
}

fn sales_schema() -> SchemaModel {
    let sequence = Sequence::new(
        id("seq_sales_invoice_number_seq"),
        name("invoice_number_seq"),
        dt("bigint"),
        false,
        10_000,
        1,
        1,
        9_223_372_036_854_775_807,
        20,
        false,
        Some(Reference::new("sales.orders.order_id", false).unwrap()),
        None,
    );
    let enum_type = EnumType::new(
        id("enm_sales_order_status"),
        name("order_status"),
        vec![
            "draft".to_string(),
            "confirmed".to_string(),
            "shipped".to_string(),
        ],
        None,
    );
    let domain_type = DomainType::new(
        id("dom_sales_email_address"),
        name("email_address"),
        dt("citext"),
        None,
        false,
        None,
        vec![DomainCheckConstraint::new(
            None,
            "VALUE ~ '^[^@\\s]+@[^@\\s]+\\.[^@\\s]+$'",
            false,
        )],
        None,
    );
    let composite_type = CompositeType::new(
        id("cmp_sales_address"),
        name("address"),
        vec![CompositeAttribute::new(
            name("city"),
            dt("text"),
            None,
            None,
        )],
        None,
    );

    let view = View::new(
        id("vw_sales_v_order_totals"),
        name("v_order_totals"),
        vec![ViewColumn::new(name("order_id"), dt("bigint"), None)],
        Definition::new("SELECT order_id, sum(total) AS total FROM sales.orders GROUP BY order_id")
            .unwrap(),
        vec![Reference::new("sales.orders", false).unwrap()],
        Some(CheckOption::Cascaded),
        true,
        true,
        Some("Order totals".to_string()),
    );

    let mv_index = Index::new(
        id("idx_sales_mv_stock_summary_pk"),
        name("mv_stock_summary_pk"),
        true,
        AccessMethod::new("btree").unwrap(),
        vec![IndexColumn::new(
            ColumnOrExpression::Column("product_id".to_string()),
            None,
            None,
            None,
            None,
        )],
        vec![],
        false,
        None,
    );
    let materialized_view = MaterializedView::new(
        id("mvw_sales_mv_stock_summary"),
        name("mv_stock_summary"),
        vec![ViewColumn::new(name("product_id"), dt("integer"), None)],
        Definition::new("SELECT product_id FROM inventory.products").unwrap(),
        vec![Reference::new("inventory.products", true).unwrap()],
        false,
        vec![mv_index],
        None,
    );

    let order_total_function = Function::new(
        id("fn_sales_order_total"),
        name("order_total"),
        vec![
            Argument::new(
                Some(name("p_order_id")),
                dt("bigint"),
                ArgumentMode::In,
                None,
            ),
            Argument::new(
                Some(name("p_order_date")),
                dt("date"),
                ArgumentMode::In,
                Some("CURRENT_DATE".to_string()),
            ),
        ],
        dt("numeric"),
        false,
        Language::new("sql").unwrap(),
        Volatility::Stable,
        RoutineSecurity::Invoker,
        vec!["search_path=pg_catalog, pg_temp".to_string()],
        false,
        ParallelSafety::Unsafe,
        false,
        100.0,
        0.0,
        SourceCode::new(
            "SELECT COALESCE(sum(total), 0) FROM sales.orders WHERE order_id = p_order_id",
        )
        .unwrap(),
        None,
    );
    let list_recent_orders_function = Function::new(
        id("fn_sales_list_recent_orders"),
        name("list_recent_orders"),
        vec![
            Argument::new(
                Some(name("order_id")),
                dt("bigint"),
                ArgumentMode::Table,
                None,
            ),
            Argument::new(
                Some(name("total")),
                dt("numeric"),
                ArgumentMode::Table,
                None,
            ),
        ],
        dt("record"),
        true,
        Language::new("sql").unwrap(),
        Volatility::Volatile,
        RoutineSecurity::Definer,
        vec![],
        false,
        ParallelSafety::Safe,
        true,
        100.0,
        100.0,
        SourceCode::new("SELECT order_id, total FROM sales.orders ORDER BY order_id DESC LIMIT 10")
            .unwrap(),
        Some("Recent orders".to_string()),
    );

    let procedure = Procedure::new(
        id("prc_sales_archive_orders"),
        name("archive_orders"),
        vec![Argument::new(Some(name("p_before")), dt("date"), ArgumentMode::In, None)],
        Language::new("plpgsql").unwrap(),
        RoutineSecurity::Definer,
        vec!["search_path=pg_catalog, pg_temp".to_string()],
        SourceCode::new(
            "BEGIN\n  UPDATE sales.orders SET status = 'cancelled' WHERE order_date < p_before;\nEND;",
        )
        .unwrap(),
        None,
    );

    SchemaModel::new(
        id("sch_sales"),
        name("sales"),
        Some("Sales schema".to_string()),
        vec![sequence],
        vec![enum_type],
        vec![domain_type],
        vec![composite_type],
        vec![orders_table(), orders_2024_partition()],
        vec![view],
        vec![materialized_view],
        vec![order_total_function, list_recent_orders_function],
        vec![procedure],
    )
}

fn hr_schema() -> SchemaModel {
    let employee_id = Column::new(
        id("col_hr_employees_employee_id"),
        name("employee_id"),
        dt("integer"),
        None,
        true,
        ColumnGenerationRule::Identity(
            IdentityGeneration::ByDefault,
            IdentitySequence::new(dt("integer"), false, 1, 1, 1, 2_147_483_647, 1, false),
        ),
        None,
    );
    let full_name = Column::new(
        id("col_hr_employees_full_name"),
        name("full_name"),
        dt("text"),
        None,
        false,
        ColumnGenerationRule::GeneratedExpression("first_name || ' ' || last_name".to_string()),
        Some("Stored generated column".to_string()),
    );
    let employees = Table::new(
        id("tbl_hr_employees"),
        name("employees"),
        None,
        false,
        vec![employee_id, full_name],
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
        Some("Employees".to_string()),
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

/// A schema named like the live-verified `CREATE SCHEMA "../evil"`
/// exploit — `ObjectName::new` accepts it (it only rejects a blank
/// value), so it reaches `write_project` exactly as it would from a real
/// import against a database whose DBA created such a schema.
fn evil_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_evil"),
        name("../evil"),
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
    vec![
        Extension::new(
            id("ext_citext"),
            name("citext"),
            ExtensionVersion::new("1.6").unwrap(),
            true,
            Reference::new("public", true).unwrap(),
            Some("data type for case-insensitive character strings".to_string()),
        ),
        Extension::new(
            id("ext_pgcrypto"),
            name("pgcrypto"),
            ExtensionVersion::new("1.3").unwrap(),
            true,
            Reference::new("sales", false).unwrap(),
            None,
        ),
    ]
}

fn layout() -> LayoutSnapshot {
    let mut layout = LayoutSnapshot::new();
    layout.set_position(NodePosition::new(
        id("tbl_sales_orders"),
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

/// Shells out to Python's `jsonschema` package (module docs above) to
/// validate `json` against `schema_file` (a `docs/reference/*.schema.json`
/// path).
fn assert_matches_schema(json: &str, schema_file: &str) {
    let schema_path = format!(
        "{}/../../docs/reference/{schema_file}",
        env!("CARGO_MANIFEST_DIR")
    );
    let validator = r#"
import json
import sys

import jsonschema

with open(sys.argv[1], encoding="utf-8") as schema_file:
    schema = json.load(schema_file)
instance = json.load(sys.stdin)
jsonschema.Draft202012Validator(schema).validate(instance)
"#;

    let mut child = Command::new("python3")
        .arg("-c")
        .arg(validator)
        .arg(&schema_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("python3 with the jsonschema package must be available (docs/standards/TESTING.md's tooling stack; already relied on to author docs/reference/*.schema.json)");

    child
        .stdin
        .take()
        .expect("stdin was piped")
        .write_all(json.as_bytes())
        .expect("writing the instance JSON to python3's stdin must not fail");

    let output = child
        .wait_with_output()
        .expect("python3 must run to completion");
    assert!(
        output.status.success(),
        "writer output failed JSON Schema validation against {schema_file}:\n--- stdout ---\n{}\n--- stderr ---\n{}\n--- instance ---\n{json}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn the_manifest_validates_against_manifest_schema_json() {
    let schemas = vec![sales_schema(), hr_schema()];
    let extensions = extensions();
    let layout = layout();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);
    let file_set = write_project(&input).unwrap();

    assert_matches_schema(file_set.manifest(), "manifest.schema.json");
}

#[test]
fn every_per_schema_model_file_validates_against_model_file_schema_json() {
    let schemas = vec![sales_schema(), hr_schema()];
    let extensions = extensions();
    let layout = layout();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);
    let file_set = write_project(&input).unwrap();

    assert_eq!(file_set.schemas().len(), 2);
    for schema_file in file_set.schemas() {
        assert_matches_schema(schema_file.contents(), "model-file.schema.json");
    }
}

#[test]
fn the_layout_file_validates_against_layout_file_schema_json() {
    let schemas = vec![sales_schema(), hr_schema()];
    let extensions = extensions();
    let layout = layout();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);
    let file_set = write_project(&input).unwrap();

    assert_matches_schema(file_set.layout(), "layout-file.schema.json");
}

#[test]
fn the_full_file_set_together_carries_no_data_the_manifest_must_never_carry() {
    // Belt-and-suspenders alongside `project::manifest`'s own unit test:
    // proven here against the *whole* representative file set — every
    // file it contains (manifest, every per-schema model file, and the
    // layout file), not just the manifest in isolation, so this test's
    // own name and behavior finally match.
    let schemas = vec![sales_schema(), hr_schema()];
    let extensions = extensions();
    let layout = layout();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);
    let file_set = write_project(&input).unwrap();

    let forbidden_terms = ["host", "port", "tlsmode", "password"];
    let whole_file_set = [file_set.manifest(), file_set.layout()]
        .into_iter()
        .chain(file_set.schemas().iter().map(SchemaFile::contents));
    for (label, json) in ["manifest.json", "layout.json"]
        .into_iter()
        .chain(file_set.schemas().iter().map(|schema| schema.path()))
        .zip(whole_file_set)
    {
        let lowered = json.to_lowercase();
        for forbidden in forbidden_terms {
            assert!(
                !lowered.contains(forbidden),
                "{label} must never mention {forbidden}: {json}"
            );
        }
    }
}

#[test]
fn write_project_refuses_a_schema_named_like_the_live_verified_path_escape() {
    // Task 4's own amendment brief: a schema literally named `../evil`
    // (confirmed live: `CREATE SCHEMA "../evil"` succeeds against a real
    // PostgreSQL server) must never reach the writer's real output —
    // proven here through the same public entry point every other test in
    // this file exercises, with a realistic multi-schema/extension input,
    // not just the narrower `project::manifest`/`project::writer` unit
    // tests.
    let schemas = vec![sales_schema(), hr_schema(), evil_schema()];
    let extensions = extensions();
    let layout = layout();
    let input = ProjectWriteInput::new(&schemas, &extensions, &layout);

    let error = write_project(&input).unwrap_err();

    assert_eq!(error.name, "../evil");
}
