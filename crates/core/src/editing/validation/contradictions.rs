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
//! does not fail solely because an external FK target is absent, and it
//! never reads an external flag as a claim to verify. The flag is not
//! user input that outlives its target: `EditOperationService::apply`
//! reclassifies an external reference as internal in the same commit as
//! the create, rename or column edit that makes its target resolve
//! (`crate::editing::commit`, through the project reader's own lookup),
//! so a stored `external: true` names a target the model does not hold,
//! except where the operation's own draft carries the flag, which the
//! commit-time reader gate then refuses.
//! Delete is a no-op in this module: the impact/cascade task keeps dangling
//! references out, and the commit-time gate in
//! `EditOperationService::apply` (the project reader's pass 2 over the
//! candidate) covers Delete. View / function / trigger source is not parsed.
//!
//! ## Operator ruling D1: an `Update` also checks incoming references
//!
//! An `Update` of a table/partition draft can drop a column while
//! leaving another table's foreign key, or a sequence's `ownedBy`,
//! still naming it — a shape the project-save-load loader hard-fails
//! on. [`check_incoming_references`] walks exactly those two
//! structured-[`crate::model::Reference`] families — never SQL text,
//! for the same reason the rest of this module stays SQL-blind: the
//! predicate that matches a column inside an expression fails *open*,
//! so widening a commit refusal onto an unparseable check/index/
//! trigger/RLS expression would block every column removal on that
//! table with no way to un-block it from inside the app.
//!
//! Both families resolve the table being updated by [`crate::model::EntityId`]
//! against the *committed* table still sitting in `schemas` — never by the
//! draft's own (possibly just-renamed) name — because the other table's
//! foreign key, or the sequence's `ownedBy`, still spells whatever name was
//! current at their own last commit; only `apply`'s `Rename::table` rewrites
//! that spelling, and only once this validation has already let the commit
//! through. The same identity check also scopes each walk to references
//! that actually name this table: a foreign key dangling at, or targeting,
//! some other table entirely is that other table's own concern, not raised
//! here.
//!
//! Each referenced or owned column is then resolved by
//! [`column_identity_preserved`], which accepts either of two routes — not
//! identity alone: a column that kept its id but changed name (`apply`
//! rewrites the other side's spelling), or a column that lost its id but
//! whose name is still spelled by *some* column in the draft (a
//! drop-and-re-add under the same name; `apply` rewrites nothing here, but
//! the loader resolves references by name, not identity, so a same-named
//! replacement already satisfies it — stage-2 finding MISSED-1: identity
//! alone rejected this shape, and it is the only route the shipped
//! Remove-column button — last column only — leaves for removing a
//! non-last column of a table with an incoming reference). Only an outright
//! removal, where neither route holds, is "missing".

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
        EditOperation::Create(draft) => check_draft(schemas, draft, false),
        EditOperation::Update { draft, .. } => check_draft(schemas, draft, true),
    }
}

fn check_draft(schemas: &[SchemaModel], draft: &EntityDraft, is_update: bool) -> ValidationReport {
    let mut report = ValidationReport::default();
    match draft {
        EntityDraft::Table { schema, table } => {
            check_table_like(&mut report, schemas, schema, table, is_update);
        }
        EntityDraft::Partition {
            schema, partition, ..
        } => {
            check_table_like(&mut report, schemas, schema, partition, is_update);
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
    is_update: bool,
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
    // Operator ruling D1: only an `Update` can drop a column another
    // entity still names — a `Create` draft is new, so nothing in the
    // model can already reference one of its columns.
    if is_update {
        check_incoming_references(report, schemas, schema, table);
    }
}

/// Operator ruling D1 ("refuse the column removals the loader would
/// reject"): an `Update` of a table/partition draft can drop a column a
/// foreign key elsewhere, or a sequence's `ownedBy`, still names — a
/// shape `docs/reference/model-files.md`'s loader hard-fails on and the
/// two families the panel verified are the *only* two the loader
/// hard-fails on (module docs: structured [`Reference`]s only, no SQL
/// text — the SQL-text families fail open by design and must stay
/// non-blocking).
///
/// `committed_table` resolves `table` — the draft — against the same
/// entity still sitting in `schemas`, by [`crate::model::EntityId`]; both
/// walks below require a foreign key's `referencedTable` (or a
/// sequence's `ownedBy` owner) to name *that* committed qualified name
/// exactly, so a foreign key naming some other table, or a dangling one,
/// is left alone — it is that other table's own concern, not this
/// `Update`'s (stage-2 finding M2: the previous walk ran
/// [`check_fk_target`] for every foreign key in the model, not only the
/// ones targeting this table, and so could flag an unrelated table's own
/// dangling reference against a byte-identical `Update`).
///
/// (a) walks every *other* table's foreign keys whose `referencedTable`
/// names `committed_table`'s qualified name; each `referencedColumns`
/// entry is resolved via [`column_identity_preserved`], not by a plain
/// name lookup against the draft's *committed* spelling — a column that
/// kept its id but changed name is not "missing" (stage-2 finding F1:
/// the previous name-only comparison rejected every legitimate rename of
/// a referenced column, since the other table's stored `referencedColumns`
/// entry still spells the *old* name until `apply`'s `Rename::table`
/// rewrites it, once this validation has already let the commit
/// through), and neither is a column dropped and re-added under the same
/// name (stage-2 finding MISSED-1: identity alone rejected this shape —
/// see [`column_identity_preserved`]'s doc for why both routes are
/// needed). The table being updated is excluded from this walk: its own
/// outgoing references are already checked above, against the draft's
/// own `constraints` array, and re-walking its *committed* array here
/// (about to be replaced by the draft) would flag a constraint the same
/// `Update` is also dropping — a false positive.
///
/// (b) walks every sequence's `ownedBy`, matched against
/// `committed_table`'s name rather than the draft's own (stage-2 finding
/// M1: matching the draft's possibly-just-renamed name let a table
/// rename plus its sequence-owned column's removal, in the same
/// `Update`, skip this check entirely). The owned column is the first
/// committed column whose joined `schema.table.column` name equals the
/// whole `ownedBy` string, as the loader resolves it, so a `.` inside a
/// schema, table or column name moves nothing; it is then resolved the
/// same way as (a).
fn check_incoming_references(
    report: &mut ValidationReport,
    schemas: &[SchemaModel],
    schema: &ObjectName,
    table: &Table,
) {
    // An `Update` always targets an entity already in `schemas`; absent
    // that there is nothing to resolve identity against, so the walk has
    // nothing safe to check.
    let Some(committed) = committed_table(schemas, schema, table) else {
        return;
    };
    let target_qualified = format!("{}.{}", schema.as_str(), committed.name().as_str());

    for candidate_schema in schemas {
        for other in candidate_schema.tables() {
            if other.id() == table.id() {
                continue;
            }
            for constraint in other.constraints() {
                let ConstraintKind::ForeignKey {
                    referenced_table,
                    referenced_columns,
                    ..
                } = constraint.kind()
                else {
                    continue;
                };
                if referenced_table.external()
                    || referenced_table.qualified_name() != target_qualified
                {
                    continue;
                }
                for (index, column) in referenced_columns.iter().enumerate() {
                    if !column_identity_preserved(committed, table, column) {
                        report.push(Diagnostic::at(
                            &indexed(None, "referencedColumns", index),
                            DiagnosticKind::MissingReferencedColumn {
                                qualified_name: target_qualified.clone(),
                                column: column.clone(),
                            },
                        ));
                    }
                }
            }
        }
        for sequence in candidate_schema.sequences() {
            let Some(owned_by) = sequence.owned_by() else {
                continue;
            };
            if owned_by.external() {
                continue;
            }
            // The loader resolves `ownedBy` by whole-string membership in
            // the joined `schema.table.column` names, so the guard does
            // too: the owned column is the committed column whose joined
            // name equals the whole string, never a split of it. A
            // string no committed column joins to belongs to some other
            // table (the M2 principle above).
            let Some(owned) = committed.columns().iter().find(|column| {
                owned_by.qualified_name()
                    == format!("{target_qualified}.{}", column.name().as_str())
            }) else {
                continue;
            };
            if !column_identity_preserved(committed, table, owned.name().as_str()) {
                report.push(Diagnostic::at(
                    &FieldPath::new("ownedBy"),
                    DiagnosticKind::MissingReferencedColumn {
                        qualified_name: target_qualified.clone(),
                        column: owned.name().as_str().to_string(),
                    },
                ));
            }
        }
    }
}

/// The currently committed counterpart of an `Update` draft, looked up
/// by [`crate::model::EntityId`] within the schema named `schema` — the
/// same lookup `apply_table`
/// (`crates/core/src/editing/apply.rs::apply_table`) performs before
/// replacing it, so identity here matches identity there.
fn committed_table<'a>(
    schemas: &'a [SchemaModel],
    schema: &ObjectName,
    table: &Table,
) -> Option<&'a Table> {
    schemas
        .iter()
        .find(|candidate| candidate.name() == schema)?
        .tables()
        .iter()
        .find(|candidate| candidate.id() == table.id())
}

/// Whether the column named `name` on `committed` — the table's state
/// before this `Update` — still has a place in `draft`, by either of two
/// independent routes, matching the two ways `apply`/the loader make a
/// stale-looking reference resolve again:
///
/// - **identity preserved**: `committed`'s column kept its
///   [`crate::model::EntityId`] but was renamed in `draft`. This is not a
///   "missing" reference because `apply`'s `Rename::table` rewrites the
///   other table's `referencedColumns` entry, or the sequence's `ownedBy`
///   spelling, to the new name in the same apply.
/// - **name survives**: some column in `draft` — carrying any id, not
///   necessarily `committed`'s — still spells `name`. This covers a
///   drop-and-re-add of the same name (stage-2 finding MISSED-1: today's
///   only route to removing a non-last column, since the shipped
///   Remove-column button only ever removes the last one — the user
///   removes columns down to the target, then re-adds everything after
///   it, minting a fresh id for each). `apply` does not rewrite anything
///   in this case, but it does not need to: the loader
///   (`crates/core/src/project/semantic.rs`) resolves a foreign key's
///   `referencedColumns` / a sequence's `ownedBy` purely by name against
///   the table's *final* column set — never by identity — so a
///   same-named replacement column already satisfies it.
///
/// A genuine removal (the id gone from `draft` *and* no draft column
/// spells `name`) is the only "no"; `name` not existing on `committed` at
/// all is treated the same way, defensively, though the model's own
/// load-time invariants mean every committed structured reference already
/// resolves.
fn column_identity_preserved(committed: &Table, draft: &Table, name: &str) -> bool {
    let identity_preserved = committed
        .columns()
        .iter()
        .find(|column| column.name().as_str() == name)
        .is_some_and(|column| {
            let id = column.id();
            draft.columns().iter().any(|column| column.id() == id)
        });
    identity_preserved
        || draft
            .columns()
            .iter()
            .any(|column| column.name().as_str() == name)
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
        RowSecurity, Sequence, ViewColumn,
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

    /// Same [`crate::model::EntityId`] `column(old_name)` would produce,
    /// but a different [`ObjectName`] — simulates a rename that keeps
    /// identity, the shape stage-2 findings F1/M1 cover.
    fn renamed_column(old_name: &str, new_name: &str) -> Column {
        Column::new(
            id(&format!("col_{old_name}")),
            obj(new_name),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    /// Same [`ObjectName`] as `column(name)`, but a different
    /// [`crate::model::EntityId`] — simulates a drop-and-re-add of the
    /// same column name (a fresh id, mirroring the shipped UI's
    /// `col_draft_{seq}`), the shape stage-2 finding MISSED-1 covers.
    fn readded_column(name: &str) -> Column {
        Column::new(
            id(&format!("col_{name}_readded")),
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

    /// Same [`crate::model::EntityId`] `table(old_name, ..)` would
    /// produce, but a different [`ObjectName`] — simulates a table
    /// rename that keeps identity, for the stage-2 finding M1 regression
    /// test.
    fn renamed_table(old_name: &str, new_name: &str, columns: Vec<Column>) -> Table {
        Table::new(
            id(&format!("tbl_{old_name}")),
            obj(new_name),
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

    fn schema_with_tables_and_sequences(
        name: &str,
        tables: Vec<Table>,
        sequences: Vec<Sequence>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{name}")),
            obj(name),
            None,
            sequences,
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

    fn sequence_owned_by(name: &str, owned_by_qualified: &str) -> Sequence {
        Sequence::new(
            id(&format!("seq_{name}")),
            obj(name),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
            Some(Reference::new(owned_by_qualified, false).unwrap()),
            None,
        )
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

    /// Operator ruling D1(a): the table editor's Remove-column button
    /// issues a plain `Update`, which never touched the delete cascade
    /// before this ruling — so a column another table's foreign key
    /// still names could be dropped silently, writing a project file
    /// `docs/reference/model-files.md`'s loader then refuses to reopen.
    /// `order_items.order_items_order_fk` names `sales.orders.id`; the
    /// `orders` draft redefines the table with no columns at all.
    #[test]
    fn update_of_a_table_that_drops_a_column_a_foreign_key_elsewhere_still_names_is_rejected() {
        let orders = table("orders", vec![column("id")]);
        let order_items = table_with(
            "order_items",
            vec![column("id")],
            vec![fk(
                "order_items_order_fk",
                &["id"],
                "sales.orders",
                &["id"],
                false,
            )],
            vec![],
        );
        let schemas = [schema_with_tables(SALES, vec![orders, order_items])];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![]),
            },
        };
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "referencedColumns[0]",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.orders".into(),
                column: "id".into(),
            },
        );
    }

    /// Operator ruling D1(b): the same silent-bad-save shape, for a
    /// standalone sequence's `OWNED BY` instead of a foreign key —
    /// `docs/reference/model-file.schema.json` and the loader both treat
    /// a dangling `ownedBy` the same way a dangling FK target is
    /// treated.
    #[test]
    fn update_of_a_table_that_drops_a_column_a_sequence_ownership_still_names_is_rejected() {
        let orders = table("orders", vec![column("id")]);
        let seq = sequence_owned_by("orders_id_seq", "sales.orders.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![orders],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![]),
            },
        };
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "ownedBy",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.orders".into(),
                column: "id".into(),
            },
        );
    }

    /// Stage-2 finding F1 repair: renaming a column that an incoming
    /// foreign key elsewhere still names by its old spelling must
    /// commit. `EntityId` is preserved (only `ObjectName` changes) —
    /// `apply`'s `Rename::table` rewrites `order_items_order_fk`'s
    /// `referencedColumns` entry once the commit lands. Before the
    /// repair, this was indistinguishable from an outright removal and
    /// was rejected.
    #[test]
    fn update_of_a_table_that_renames_a_column_a_foreign_key_elsewhere_still_names_is_valid() {
        let orders = table("orders", vec![column("id")]);
        let order_items = table_with(
            "order_items",
            vec![column("id")],
            vec![fk(
                "order_items_order_fk",
                &["id"],
                "sales.orders",
                &["id"],
                false,
            )],
            vec![],
        );
        let schemas = [schema_with_tables(SALES, vec![orders, order_items])];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![renamed_column("id", "order_id")]),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    /// Stage-2 finding F1 repair, sequence half: the same rename, now
    /// with a sequence `OWNED BY` the renamed column instead of a
    /// foreign key — must also commit.
    #[test]
    fn update_of_a_table_that_renames_a_column_a_sequence_ownership_still_names_is_valid() {
        let orders = table("orders", vec![column("id")]);
        let seq = sequence_owned_by("orders_id_seq", "sales.orders.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![orders],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![renamed_column("id", "order_id")]),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    /// Stage-2 finding M1 repair: matching `ownedBy`'s owner table
    /// against the draft's own (possibly just-renamed) name let a table
    /// rename plus a removal of its sequence-owned column, in the same
    /// `Update`, skip this check entirely — writing exactly the
    /// unloadable-file shape ruling D1 exists to prevent. `ownedBy`
    /// still spells the table's *committed* name ("orders") until
    /// `apply` rewrites it, so the match must use that name, not the
    /// draft's new one ("orders_v2").
    #[test]
    fn update_of_a_table_that_renames_itself_and_drops_the_sequence_owned_column_is_rejected() {
        let orders = table("orders", vec![column("id")]);
        let seq = sequence_owned_by("orders_id_seq", "sales.orders.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![orders],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: renamed_table("orders", "orders_v2", vec![]),
            },
        };
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "ownedBy",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.orders".into(),
                column: "id".into(),
            },
        );
    }

    /// Stage-2 finding MISSED-1 repair: identity-only matching refused a
    /// column dropped and re-added under the same name, even though the
    /// loader (`crates/core/src/project/semantic.rs`'s
    /// `validate_foreign_key_reference`) resolves `referencedColumns`
    /// purely by name against the table's final column set — never by
    /// identity — so this commit is not a shape the loader would reject.
    /// Reachability is not theoretical: the shipped Remove-column button
    /// (`TableEditor.qml`'s `removeColumn(columnCount - 1)`,
    /// `ColumnEditor.qml` with no per-row remove or reorder) only ever
    /// removes the *last* column, so removing a non-last column of a
    /// table with an incoming reference means removing columns down to
    /// the target and re-adding everything after it — minting a fresh
    /// [`crate::model::EntityId`] for the re-added column.
    #[test]
    fn update_of_a_table_that_drops_and_readds_a_column_a_foreign_key_elsewhere_still_names_is_valid()
     {
        let orders = table("orders", vec![column("id")]);
        let order_items = table_with(
            "order_items",
            vec![column("id")],
            vec![fk(
                "order_items_order_fk",
                &["id"],
                "sales.orders",
                &["id"],
                false,
            )],
            vec![],
        );
        let schemas = [schema_with_tables(SALES, vec![orders, order_items])];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![readded_column("id")]),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    /// Stage-2 finding MISSED-1 repair, sequence half: the same
    /// drop-and-re-add, now against a sequence's `OWNED BY` instead of a
    /// foreign key — must also commit.
    #[test]
    fn update_of_a_table_that_drops_and_readds_a_column_a_sequence_ownership_still_names_is_valid()
    {
        let orders = table("orders", vec![column("id")]);
        let seq = sequence_owned_by("orders_id_seq", "sales.orders.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![orders],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![readded_column("id")]),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    /// A create can never trigger D1's incoming-reference walk: a brand
    /// new table cannot yet be the target of any existing foreign key or
    /// sequence ownership, so the same check running on `Create` would
    /// be dead code exercised by nothing. Pinned so a future refactor
    /// that merges the `Create`/`Update` arms does not silently widen
    /// this walk onto `Create` without a reason.
    #[test]
    fn create_of_a_table_does_not_run_the_incoming_reference_walk() {
        let orders = table("orders", vec![column("id")]);
        let order_items = table_with(
            "order_items",
            vec![column("ref_id")],
            vec![fk(
                "order_items_order_fk",
                &["ref_id"],
                "sales.orders",
                &["id"],
                false,
            )],
            vec![],
        );
        let schemas = [schema_with_tables(SALES, vec![orders, order_items])];
        // A brand-new "invoices" table, unrelated to the fixture above —
        // proves the walk does not spuriously fire on every table in
        // the model on a `Create`.
        let operation = EditOperation::Create(EntityDraft::Table {
            schema: obj(SALES),
            table: table("invoices", vec![column("id")]),
        });
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    /// Regression coverage for [`check_incoming_references`]'s scoping
    /// guard, foreign-key half
    /// (`referenced_table.qualified_name() != target_qualified`), on
    /// the only path that can reach it: the test above proves `Create`
    /// never runs the walk at all, so a scoping regression in this
    /// guard can only be caught by an `Update`. `order_items_invoice_fk`
    /// targets `sales.invoices`, not `orders` — the table this `Update`
    /// targets — even though it happens to name the same column ("id")
    /// `orders` is about to drop. A regression that dropped the
    /// qualified-name filter would flag this drop anyway; the guard
    /// must keep it out.
    #[test]
    fn update_of_an_unrelated_table_is_valid_when_a_foreign_key_elsewhere_names_a_different_table()
    {
        let orders = table("orders", vec![column("id")]);
        let order_items = table_with(
            "order_items",
            vec![column("id")],
            vec![fk(
                "order_items_invoice_fk",
                &["id"],
                "sales.invoices",
                &["id"],
                false,
            )],
            vec![],
        );
        let schemas = [schema_with_tables(SALES, vec![orders, order_items])];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![]),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    /// Regression coverage for [`check_incoming_references`]'s scoping
    /// guard, sequence half (no committed column's joined name equals
    /// the sequence's `ownedBy` string): same reasoning
    /// as the foreign-key half above — only an `Update` reaches this
    /// guard. `invoices_id_seq` owns `sales.invoices.id`, not a column
    /// of `orders` — the table this `Update` targets — even though it
    /// names the same column ("id") `orders` is about to drop.
    #[test]
    fn update_of_an_unrelated_table_is_valid_when_a_sequence_ownership_names_a_different_table() {
        let orders = table("orders", vec![column("id")]);
        let seq = sequence_owned_by("invoices_id_seq", "sales.invoices.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![orders],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("orders", vec![]),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
    }

    /// The guard compares the whole `ownedBy` string with each committed
    /// column's joined name, as the loader does, so a dot inside a schema
    /// name does not move the owner split: `a.b.orders.id` names column
    /// `id` of `orders` in schema `a.b`.
    #[test]
    fn update_of_a_table_in_a_dotted_schema_that_drops_a_sequence_owned_column_is_rejected() {
        let orders = table("orders", vec![column("id")]);
        let seq = sequence_owned_by("orders_id_seq", "a.b.orders.id");
        let schemas = [schema_with_tables_and_sequences(
            "a.b",
            vec![orders],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj("a.b"), obj("orders"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj("a.b"),
                table: table("orders", vec![]),
            },
        };
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "ownedBy",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "a.b.orders".into(),
                column: "id".into(),
            },
        );
    }

    /// Dotted-table half: `sales.t.x.id` names column `id` of table
    /// `t.x`.
    #[test]
    fn update_of_a_dotted_table_that_drops_a_sequence_owned_column_is_rejected() {
        let dotted = table("t.x", vec![column("id")]);
        let seq = sequence_owned_by("t_x_id_seq", "sales.t.x.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![dotted],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("t.x"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("t.x", vec![]),
            },
        };
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "ownedBy",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.t.x".into(),
                column: "id".into(),
            },
        );
    }

    /// The ownership is matched against the committed spelling of a
    /// dotted table, so renaming it in the same `Update` does not skip
    /// the check.
    #[test]
    fn update_of_a_dotted_table_that_renames_itself_and_drops_the_sequence_owned_column_is_rejected()
     {
        let dotted = table("t.x", vec![column("id")]);
        let seq = sequence_owned_by("t_x_id_seq", "sales.t.x.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![dotted],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("t.x"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: renamed_table("t.x", "t_y", vec![]),
            },
        };
        assert_error_at(
            &validate_contradictory_definitions(&schemas, &operation),
            "ownedBy",
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "sales.t.x".into(),
                column: "id".into(),
            },
        );
    }

    /// Tables `t` and `t.x` coexist and the sequence is owned by a
    /// column of `t.x`: updating `t` removes nothing the sequence names.
    #[test]
    fn update_of_a_table_is_valid_when_a_sequence_is_owned_by_a_column_of_a_dotted_namesake() {
        let plain = table("t", vec![column("id")]);
        let dotted = table("t.x", vec![column("id")]);
        let seq = sequence_owned_by("t_x_id_seq", "sales.t.x.id");
        let schemas = [schema_with_tables_and_sequences(
            SALES,
            vec![plain, dotted],
            vec![seq],
        )];
        let operation = EditOperation::Update {
            target: EntityRef::new(obj(SALES), obj("t"), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: obj(SALES),
                table: table("t", vec![]),
            },
        };
        assert_valid(&validate_contradictory_definitions(&schemas, &operation));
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
