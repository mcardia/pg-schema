//! Contradictory-definition checks (`specs/model-editing/tasks.md` task 4).
//!
//! Spec examples: a column both serial and generated; an FK to a missing
//! column. Same-class dangling references the draft can represent: an
//! FK to a missing non-external table, and PK / unique / index column
//! names that are not on the parent table or materialized view.
//!
//! [`crate::model::ColumnGenerationRule`] already makes combining
//! default / identity / generated unrepresentable — that invariant is
//! locked by a test here, not re-implemented. `serial` / `bigserial` /
//! `smallserial` as a [`crate::model::DataType`] string plus
//! [`crate::model::ColumnGenerationRule::GeneratedExpression`] or
//! [`crate::model::ColumnGenerationRule::Identity`] *is* representable
//! and is rejected.
//!
//! External [`crate::model::Reference`]s (`external: true`) are
//! informational for deletion (spec Deletion exception) — this slice
//! does not fail solely because an external FK target is absent.
//! Delete is a no-op (dangling-after-delete is the impact/cascade
//! task). View / function / trigger source is not parsed.

use super::{Diagnostic, DiagnosticKind, FieldPath, ValidationReport};
use crate::editing::{EditOperation, EntityDraft};
use crate::model::{
    Column, ColumnGenerationRule, Constraint, ConstraintKind, Index, MaterializedView, ObjectName,
    Reference, SchemaModel, Table,
};
use std::collections::HashSet;

/// Validates that `operation` does not carry a contradictory definition
/// against `schemas`.
pub fn validate_contradictory_definitions(
    schemas: &[SchemaModel],
    operation: &EditOperation,
) -> ValidationReport {
    match operation {
        EditOperation::Delete(_) => ValidationReport::default(),
        EditOperation::Create(draft) | EditOperation::Update { draft, .. } => {
            check_draft(schemas, draft)
        }
    }
}

fn check_draft(schemas: &[SchemaModel], draft: &EntityDraft) -> ValidationReport {
    let mut report = ValidationReport::default();
    match draft {
        EntityDraft::Table { schema, table } => {
            check_table_like(&mut report, schemas, schema, table);
        }
        EntityDraft::Partition {
            schema, partition, ..
        } => {
            check_table_like(&mut report, schemas, schema, partition);
        }
        EntityDraft::Column { column, .. } => {
            check_column(&mut report, column, None);
        }
        EntityDraft::Constraint {
            schema,
            table,
            constraint,
        } => {
            let parent = table_named(schemas, schema, table);
            check_constraint(&mut report, schemas, parent, None, constraint, None);
        }
        EntityDraft::Index {
            schema,
            table,
            index,
        } => {
            let names = parent_column_names(schemas, schema, table);
            check_index(&mut report, names.as_ref(), index, None);
        }
        EntityDraft::MaterializedView {
            materialized_view, ..
        } => {
            check_materialized_view(&mut report, materialized_view);
        }
        _ => {}
    }
    report
}

fn check_table_like(
    report: &mut ValidationReport,
    schemas: &[SchemaModel],
    schema: &ObjectName,
    table: &Table,
) {
    let draft = Some((schema, table));
    for (index, column) in table.columns().iter().enumerate() {
        let prefix = FieldPath::new("columns").at(index);
        check_column(report, column, Some(&prefix));
    }
    for (index, constraint) in table.constraints().iter().enumerate() {
        let prefix = FieldPath::new("constraints").at(index);
        check_constraint(
            report,
            schemas,
            Some(table),
            draft,
            constraint,
            Some(&prefix),
        );
    }
    let names = column_names(table);
    for (index, index_def) in table.indexes().iter().enumerate() {
        let prefix = FieldPath::new("indexes").at(index);
        check_index(report, Some(&names), index_def, Some(&prefix));
    }
}

fn check_materialized_view(report: &mut ValidationReport, view: &MaterializedView) {
    let names = matview_column_names(view);
    for (index, index_def) in view.indexes().iter().enumerate() {
        let prefix = FieldPath::new("indexes").at(index);
        check_index(report, Some(&names), index_def, Some(&prefix));
    }
}

fn check_column(report: &mut ValidationReport, column: &Column, prefix: Option<&FieldPath>) {
    if !is_serial_type(column.data_type().as_str()) {
        return;
    }
    let field = match column.generation_rule() {
        ColumnGenerationRule::GeneratedExpression(_) => "generatedExpression",
        ColumnGenerationRule::Identity(_, _) => "identityGeneration",
        ColumnGenerationRule::None | ColumnGenerationRule::DefaultExpression(_) => return,
    };
    let path = match prefix {
        Some(prefix) => prefix.clone().field(field),
        None => FieldPath::new(field),
    };
    report.push(Diagnostic::at(
        &path,
        DiagnosticKind::SerialAndGenerated {
            data_type: column.data_type().as_str().to_string(),
        },
    ));
}

fn is_serial_type(data_type: &str) -> bool {
    data_type.eq_ignore_ascii_case("serial")
        || data_type.eq_ignore_ascii_case("bigserial")
        || data_type.eq_ignore_ascii_case("smallserial")
}

fn check_constraint(
    report: &mut ValidationReport,
    schemas: &[SchemaModel],
    parent: Option<&Table>,
    draft: Option<(&ObjectName, &Table)>,
    constraint: &Constraint,
    prefix: Option<&FieldPath>,
) {
    match constraint.kind() {
        ConstraintKind::PrimaryKey {
            columns, include, ..
        }
        | ConstraintKind::Unique {
            columns, include, ..
        } => {
            if let Some(parent) = parent {
                let names = column_names(parent);
                reject_missing_named_columns(report, &names, columns, prefix, "columns");
                reject_missing_named_columns(report, &names, include, prefix, "include");
            }
        }
        ConstraintKind::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            ..
        } => {
            if let Some(parent) = parent {
                reject_missing_named_columns(
                    report,
                    &column_names(parent),
                    columns,
                    prefix,
                    "columns",
                );
            }
            check_fk_target(
                report,
                schemas,
                draft,
                referenced_table,
                referenced_columns,
                prefix,
            );
        }
        ConstraintKind::Check(_) | ConstraintKind::Exclusion { .. } => {}
    }
}

fn check_fk_target(
    report: &mut ValidationReport,
    schemas: &[SchemaModel],
    draft: Option<(&ObjectName, &Table)>,
    referenced: &Reference,
    referenced_columns: &[String],
    prefix: Option<&FieldPath>,
) {
    match resolve_referenced_table(schemas, draft, referenced) {
        Target::External => {}
        Target::Missing => {
            let path = match prefix {
                Some(prefix) => prefix.clone().field("referencedTable"),
                None => FieldPath::new("referencedTable"),
            };
            report.push(Diagnostic::at(
                &path,
                DiagnosticKind::MissingReferencedTable {
                    qualified_name: referenced.qualified_name().to_string(),
                },
            ));
        }
        Target::Present(table) => {
            let names = column_names(table);
            for (index, column) in referenced_columns.iter().enumerate() {
                if !names.contains(column.as_str()) {
                    let path = indexed(prefix, "referencedColumns", index);
                    report.push(Diagnostic::at(
                        &path,
                        DiagnosticKind::MissingReferencedColumn {
                            qualified_name: referenced.qualified_name().to_string(),
                            column: column.clone(),
                        },
                    ));
                }
            }
        }
    }
}

fn check_index(
    report: &mut ValidationReport,
    parent_names: Option<&HashSet<&str>>,
    index: &Index,
    prefix: Option<&FieldPath>,
) {
    let Some(names) = parent_names else {
        return;
    };
    for (i, entry) in index.columns().iter().enumerate() {
        let Some(column) = entry.target().column() else {
            continue;
        };
        if !names.contains(column) {
            let path = indexed(prefix, "columns", i);
            report.push(Diagnostic::at(
                &path,
                DiagnosticKind::MissingParentColumn {
                    column: column.to_string(),
                },
            ));
        }
    }
    reject_missing_named_columns(report, names, index.include(), prefix, "include");
}

fn reject_missing_named_columns(
    report: &mut ValidationReport,
    names: &HashSet<&str>,
    columns: &[String],
    prefix: Option<&FieldPath>,
    array_name: &'static str,
) {
    for (index, column) in columns.iter().enumerate() {
        if !names.contains(column.as_str()) {
            let path = indexed(prefix, array_name, index);
            report.push(Diagnostic::at(
                &path,
                DiagnosticKind::MissingParentColumn {
                    column: column.clone(),
                },
            ));
        }
    }
}

fn indexed(prefix: Option<&FieldPath>, array_name: &'static str, index: usize) -> FieldPath {
    match prefix {
        Some(prefix) => prefix.clone().field(array_name).at(index),
        None => FieldPath::new(array_name).at(index),
    }
}

enum Target<'a> {
    External,
    Missing,
    Present(&'a Table),
}

fn resolve_referenced_table<'a>(
    schemas: &'a [SchemaModel],
    draft: Option<(&'a ObjectName, &'a Table)>,
    referenced: &Reference,
) -> Target<'a> {
    if referenced.external() {
        return Target::External;
    }
    if let Some(existing) = lookup_table(schemas, referenced.qualified_name()) {
        if let Some((_, draft_table)) = draft
            && existing.id() == draft_table.id()
        {
            return Target::Present(draft_table);
        }
        return Target::Present(existing);
    }
    if let Some((schema, table)) = draft
        && table_matches_qualified(schema, table, referenced.qualified_name())
    {
        return Target::Present(table);
    }
    Target::Missing
}

fn lookup_table<'a>(schemas: &'a [SchemaModel], qualified: &str) -> Option<&'a Table> {
    let (schema_name, table_name) = qualified.split_once('.')?;
    schemas
        .iter()
        .find(|schema| schema.name().as_str() == schema_name)?
        .tables()
        .iter()
        .find(|table| table.name().as_str() == table_name)
}

fn table_matches_qualified(schema: &ObjectName, table: &Table, qualified: &str) -> bool {
    let Some((schema_name, table_name)) = qualified.split_once('.') else {
        return false;
    };
    schema.as_str() == schema_name && table.name().as_str() == table_name
}

fn table_named<'a>(
    schemas: &'a [SchemaModel],
    schema: &ObjectName,
    table: &ObjectName,
) -> Option<&'a Table> {
    schemas
        .iter()
        .find(|candidate| candidate.name() == schema)?
        .tables()
        .iter()
        .find(|candidate| candidate.name() == table)
}

fn matview_named<'a>(
    schemas: &'a [SchemaModel],
    schema: &ObjectName,
    name: &ObjectName,
) -> Option<&'a MaterializedView> {
    schemas
        .iter()
        .find(|candidate| candidate.name() == schema)?
        .materialized_views()
        .iter()
        .find(|candidate| candidate.name() == name)
}

fn parent_column_names<'a>(
    schemas: &'a [SchemaModel],
    schema: &ObjectName,
    name: &ObjectName,
) -> Option<HashSet<&'a str>> {
    table_named(schemas, schema, name)
        .map(column_names)
        .or_else(|| matview_named(schemas, schema, name).map(matview_column_names))
}

fn column_names(table: &Table) -> HashSet<&str> {
    table
        .columns()
        .iter()
        .map(|column| column.name().as_str())
        .collect()
}

fn matview_column_names(view: &MaterializedView) -> HashSet<&str> {
    view.columns()
        .iter()
        .map(|column| column.name().as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::{EntityKind, EntityRef};
    use crate::model::{
        AccessMethod, CheckConstraintDetails, ColumnOrExpression, Deferrability, Definition,
        DeleteAction, IdentityGeneration, IdentitySequence, MatchType, ReferentialAction,
        RowSecurity, ViewColumn,
    };

    const SALES: &str = "sales";

    fn id(value: &str) -> crate::model::EntityId {
        crate::model::EntityId::new(value).unwrap()
    }

    fn obj(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> crate::model::DataType {
        crate::model::DataType::new(value).unwrap()
    }

    fn identity_sequence() -> IdentitySequence {
        IdentitySequence::new(
            data_type("integer"),
            false,
            1,
            1,
            1,
            2_147_483_647,
            1,
            false,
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

    fn serial_column(name: &str, rule: ColumnGenerationRule) -> Column {
        Column::new(
            id(&format!("col_{name}")),
            obj(name),
            data_type("serial"),
            None,
            true,
            rule,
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
    ) -> Table {
        Table::new(
            id(&format!("tbl_{name}")),
            obj(name),
            None,
            false,
            columns,
            constraints,
            indexes,
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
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

    fn empty_schema(name: &str) -> SchemaModel {
        schema_with_tables(name, vec![])
    }

    fn sales_orders() -> SchemaModel {
        schema_with_tables(SALES, vec![table("orders", vec![column("id")])])
    }

    fn fk(
        name: &str,
        columns: &[&str],
        referenced_table: &str,
        referenced_columns: &[&str],
        external: bool,
    ) -> Constraint {
        Constraint::new(
            id(&format!("con_{name}")),
            obj(name),
            ConstraintKind::ForeignKey {
                columns: columns.iter().map(|c| (*c).to_string()).collect(),
                referenced_table: Reference::new(referenced_table, external).unwrap(),
                referenced_columns: referenced_columns
                    .iter()
                    .map(|c| (*c).to_string())
                    .collect(),
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        )
    }

    fn pk(name: &str, columns: &[&str]) -> Constraint {
        pk_with_include(name, columns, &[])
    }

    fn pk_with_include(name: &str, columns: &[&str], include: &[&str]) -> Constraint {
        Constraint::new(
            id(&format!("con_{name}")),
            obj(name),
            ConstraintKind::PrimaryKey {
                columns: columns.iter().map(|c| (*c).to_string()).collect(),
                include: include.iter().map(|c| (*c).to_string()).collect(),
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn unique(name: &str, columns: &[&str]) -> Constraint {
        Constraint::new(
            id(&format!("con_{name}")),
            obj(name),
            ConstraintKind::Unique {
                columns: columns.iter().map(|c| (*c).to_string()).collect(),
                include: vec![],
                nulls_not_distinct: false,
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn index_on(name: &str, column: &str) -> Index {
        index_on_with_include(name, column, &[])
    }

    fn index_on_with_include(name: &str, column: &str, include: &[&str]) -> Index {
        Index::new(
            id(&format!("idx_{name}")),
            obj(name),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![crate::model::IndexColumn::new(
                ColumnOrExpression::Column(column.to_string()),
                None,
                None,
                None,
                None,
            )],
            include.iter().map(|c| (*c).to_string()).collect(),
            false,
            None,
        )
    }

    fn materialized_view(name: &str, columns: &[&str], indexes: Vec<Index>) -> MaterializedView {
        MaterializedView::new(
            id(&format!("mv_{name}")),
            obj(name),
            columns
                .iter()
                .map(|column| ViewColumn::new(obj(column), data_type("integer"), None))
                .collect(),
            Definition::new("SELECT 1").unwrap(),
            vec![],
            true,
            indexes,
            None,
        )
    }

    fn schema_with_matviews(name: &str, views: Vec<MaterializedView>) -> SchemaModel {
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
            views,
            vec![],
            vec![],
        )
    }

    fn index_on_expression(name: &str, expression: &str) -> Index {
        Index::new(
            id(&format!("idx_{name}")),
            obj(name),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![crate::model::IndexColumn::new(
                ColumnOrExpression::Expression(expression.to_string()),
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

    fn create_column(column: Column) -> EditOperation {
        EditOperation::Create(EntityDraft::Column {
            schema: obj(SALES),
            table: obj("orders"),
            column,
        })
    }

    fn create_constraint(constraint: Constraint) -> EditOperation {
        EditOperation::Create(EntityDraft::Constraint {
            schema: obj(SALES),
            table: obj("orders"),
            constraint,
        })
    }

    fn create_index(index: Index) -> EditOperation {
        EditOperation::Create(EntityDraft::Index {
            schema: obj(SALES),
            table: obj("orders"),
            index,
        })
    }

    fn assert_valid(report: &ValidationReport) {
        assert!(report.is_valid());
        assert!(report.diagnostics().is_empty());
    }

    fn assert_error_at(report: &ValidationReport, field: &str, kind: &DiagnosticKind) {
        assert!(!report.is_valid());
        assert_eq!(report.diagnostics().len(), 1);
        let diagnostic = &report.diagnostics()[0];
        assert_eq!(diagnostic.field(), Some(field));
        assert_eq!(diagnostic.severity(), super::super::Severity::Error);
        assert_eq!(diagnostic.kind(), kind);
    }

    #[test]
    fn delete_is_a_no_op() {
        let schemas = [sales_orders()];
        let operation = EditOperation::Delete(
            EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
        );
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn serial_plus_generated_expression_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_column(serial_column(
            "id",
            ColumnGenerationRule::GeneratedExpression("1".into()),
        ));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "generatedExpression",
            &DiagnosticKind::SerialAndGenerated {
                data_type: "serial".into(),
            },
        );
    }

    #[test]
    fn bigserial_plus_generated_expression_is_rejected() {
        let schemas = [sales_orders()];
        let column = Column::new(
            id("col_id"),
            obj("id"),
            data_type("bigserial"),
            None,
            true,
            ColumnGenerationRule::GeneratedExpression("1".into()),
            None,
        );
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &create_column(column)),
            "generatedExpression",
            &DiagnosticKind::SerialAndGenerated {
                data_type: "bigserial".into(),
            },
        );
    }

    #[test]
    fn smallserial_plus_identity_is_rejected() {
        let schemas = [sales_orders()];
        let column = Column::new(
            id("col_id"),
            obj("id"),
            data_type("smallserial"),
            None,
            true,
            ColumnGenerationRule::Identity(IdentityGeneration::Always, identity_sequence()),
            None,
        );
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &create_column(column)),
            "identityGeneration",
            &DiagnosticKind::SerialAndGenerated {
                data_type: "smallserial".into(),
            },
        );
    }

    #[test]
    fn serial_without_generated_or_identity_is_valid() {
        let schemas = [sales_orders()];
        let operation = create_column(serial_column("id", ColumnGenerationRule::None));
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn integer_plus_generated_expression_is_valid() {
        let schemas = [sales_orders()];
        let column = Column::new(
            id("col_full_name"),
            obj("full_name"),
            data_type("text"),
            None,
            false,
            ColumnGenerationRule::GeneratedExpression("first_name || ' ' || last_name".into()),
            None,
        );
        assert_valid(&validate_contradictory_definitions(
            &schemas,
            &create_column(column),
        ));
    }

    #[test]
    fn default_identity_and_generated_cannot_coexist_on_one_column() {
        // ColumnGenerationRule makes combining the three JSON fields
        // unrepresentable. Validation does not re-check that invariant;
        // this test documents that a generated column has no default and
        // no identity, and is accepted as a contradictory-definition.
        let column = Column::new(
            id("col_full_name"),
            obj("full_name"),
            data_type("text"),
            None,
            false,
            ColumnGenerationRule::GeneratedExpression("a || b".into()),
            None,
        );
        assert!(column.default_expression().is_none());
        assert!(column.identity_generation().is_none());
        assert!(column.generated_expression().is_some());
        let schemas = [sales_orders()];
        assert_valid(&validate_contradictory_definitions(
            &schemas,
            &create_column(column),
        ));
    }

    #[test]
    fn fk_to_missing_column_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_constraint(fk(
            "orders_customer_fk",
            &["id"],
            "sales.orders",
            &["missing"],
            false,
        ));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "referencedColumns[0]",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.orders".into(),
                column: "missing".into(),
            },
        );
    }

    #[test]
    fn fk_to_existing_column_is_valid() {
        let schemas = [
            sales_orders(),
            schema_with_tables("hr", vec![table("employees", vec![column("employee_id")])]),
        ];
        let operation = EditOperation::Create(EntityDraft::Constraint {
            schema: obj(SALES),
            table: obj("orders"),
            constraint: fk(
                "orders_employee_fk",
                &["id"],
                "hr.employees",
                &["employee_id"],
                false,
            ),
        });
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn fk_to_missing_non_external_table_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_constraint(fk(
            "orders_customer_fk",
            &["id"],
            "sales.customers",
            &["id"],
            false,
        ));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "referencedTable",
            &DiagnosticKind::MissingReferencedTable {
                qualified_name: "sales.customers".into(),
            },
        );
    }

    #[test]
    fn external_fk_to_absent_table_is_valid() {
        let schemas = [sales_orders()];
        let operation = create_constraint(fk(
            "orders_legacy_fk",
            &["id"],
            "other_app.legacy_orders",
            &["id"],
            true,
        ));
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn pk_column_not_on_parent_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_constraint(pk("orders_pkey", &["missing"]));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "columns[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "missing".into(),
            },
        );
    }

    #[test]
    fn unique_column_not_on_parent_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_constraint(unique("orders_email_key", &["email"]));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "columns[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "email".into(),
            },
        );
    }

    #[test]
    fn index_column_not_on_parent_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_index(index_on("orders_email_idx", "email"));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "columns[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "email".into(),
            },
        );
    }

    #[test]
    fn index_expression_is_not_parsed() {
        let schemas = [sales_orders()];
        let operation = create_index(index_on_expression(
            "orders_lower_idx",
            "lower(missing_column)",
        ));
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn fk_local_column_not_on_parent_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_constraint(fk(
            "orders_customer_fk",
            &["customer_id"],
            "sales.orders",
            &["id"],
            false,
        ));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "columns[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "customer_id".into(),
            },
        );
    }

    #[test]
    fn nested_serial_generated_on_a_table_draft_uses_the_nested_path() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table(
                "orders",
                vec![serial_column(
                    "id",
                    ColumnGenerationRule::GeneratedExpression("1".into()),
                )],
            ),
        });
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "columns[0].generatedExpression",
            &DiagnosticKind::SerialAndGenerated {
                data_type: "serial".into(),
            },
        );
    }

    #[test]
    fn nested_fk_to_missing_column_uses_the_nested_path() {
        let schemas = [sales_orders()];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table_with(
                "order_items",
                vec![column("id")],
                vec![fk(
                    "order_items_order_fk",
                    &["id"],
                    "sales.orders",
                    &["missing"],
                    false,
                )],
                vec![],
            ),
        });
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "constraints[0].referencedColumns[0]",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.orders".into(),
                column: "missing".into(),
            },
        );
    }

    #[test]
    fn self_referential_fk_on_a_table_create_resolves_against_the_draft() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table_with(
                "orders",
                vec![column("id"), column("parent_id")],
                vec![fk(
                    "orders_parent_fk",
                    &["parent_id"],
                    "sales.orders",
                    &["id"],
                    false,
                )],
                vec![],
            ),
        });
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn pk_include_column_not_on_parent_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_constraint(pk_with_include("orders_pkey", &["id"], &["email"]));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "include[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "email".into(),
            },
        );
    }

    #[test]
    fn index_include_column_not_on_parent_is_rejected() {
        let schemas = [sales_orders()];
        let operation = create_index(index_on_with_include("orders_id_idx", "id", &["email"]));
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "include[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "email".into(),
            },
        );
    }

    #[test]
    fn materialized_view_index_column_not_on_parent_is_rejected() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(EntityDraft::MaterializedView {
            schema: obj(SALES),
            materialized_view: materialized_view(
                "order_totals",
                &["id"],
                vec![index_on("order_totals_email_idx", "email")],
            ),
        });
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "indexes[0].columns[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "email".into(),
            },
        );
    }

    #[test]
    fn standalone_index_on_materialized_view_missing_column_is_rejected() {
        let schemas = [schema_with_matviews(
            SALES,
            vec![materialized_view("order_totals", &["id"], vec![])],
        )];
        let operation = EditOperation::Create(EntityDraft::Index {
            schema: obj(SALES),
            table: obj("order_totals"),
            index: index_on("order_totals_email_idx", "email"),
        });
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "columns[0]",
            &DiagnosticKind::MissingParentColumn {
                column: "email".into(),
            },
        );
    }

    #[test]
    fn self_referential_fk_on_a_table_update_resolves_against_the_draft() {
        let existing = table("orders", vec![column("id")]);
        let schemas = [schema_with_tables(SALES, vec![existing])];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table_with(
                    "orders",
                    vec![column("id"), column("parent_id")],
                    vec![fk(
                        "orders_parent_fk",
                        &["parent_id"],
                        "sales.orders",
                        &["parent_id"],
                        false,
                    )],
                    vec![],
                ),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn self_referential_fk_on_a_table_update_rejects_a_dropped_column() {
        let existing = table("orders", vec![column("id"), column("email")]);
        let schemas = [schema_with_tables(SALES, vec![existing])];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table_with(
                    "orders",
                    vec![column("id")],
                    vec![fk(
                        "orders_self_fk",
                        &["id"],
                        "sales.orders",
                        &["email"],
                        false,
                    )],
                    vec![],
                ),
            },
        };
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "constraints[0].referencedColumns[0]",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.orders".into(),
                column: "email".into(),
            },
        );
    }

    #[test]
    fn schema_create_has_no_contradictory_definition() {
        let schemas = [empty_schema(SALES)];
        let operation = EditOperation::Create(crate::editing::EntityDraft::Schema(
            crate::editing::SchemaDraft::new(id("sch_inventory"), obj("inventory"), None),
        ));
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn check_constraint_expression_is_not_parsed() {
        let schemas = [sales_orders()];
        let operation = create_constraint(Constraint::new(
            id("con_weird"),
            obj("weird"),
            ConstraintKind::Check(
                CheckConstraintDetails::new("not_a_column > 0", false, false).unwrap(),
            ),
        ));
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    #[test]
    fn field_path_grammar_is_what_diagnostics_emit() {
        let path = FieldPath::new("constraints")
            .at(0)
            .field("referencedColumns")
            .at(0);
        assert_eq!(path.to_string(), "constraints[0].referencedColumns[0]");
    }
}
