//! PostgreSQL 14+ DDL text for an ordered [`ChangeSet`]
//! (`specs/ddl-generation/tasks.md` tasks 10 and 11: the CREATE forms of
//! schemas, tables, columns, constraints, and indexes).

use super::change::{Change, ChangeOp, ChangeSet};
use crate::editing::{EntityKind, is_bare_identifier};
use crate::model::{
    Column, ColumnGenerationRule, ColumnOrExpression, Constraint, ConstraintKind, Deferrability,
    IdentityGeneration, Index, MatchType, MaterializedView, NullsOrder, ObjectName, Reference,
    ReferentialAction, SchemaModel, SortOrder, Table,
};
use std::collections::BTreeMap;

/// The script of `changes`, the [`super::order`](fn@super::order)ed
/// change set from some base to `target_schemas`: each change's
/// statements in change order, each statement ended by `;` and a newline.
/// An empty change set is an empty script.
///
/// A change carries only an identity, so what it creates is read from
/// `target_schemas`, matched by name: a schema by its name, a table within
/// that schema, a column or constraint within that table, an index within
/// the table or materialized view holding it. Precondition, as for
/// [`super::order`](fn@super::order): every change is one the diff of
/// these models produced; a change whose entity the target does not hold
/// emits nothing.
///
/// Rendered so far: the [`ChangeOp::Create`] of a schema, a table, a
/// column, a constraint, and an index. Every other change emits nothing
/// yet: the other kinds' creates and the deferred closings of views and
/// sequences are tasks 12–13's, the alter and drop forms task 14's, and
/// the warnings for what a statement cannot express task 16's.
///
/// One change, its own statements, so that the order of the change set is
/// the order of the script; every column is its own change, ordered after
/// its table, the types and sequences it needs, and a created column after
/// the column before it, so that the columns keep the model's order:
/// - a schema: `CREATE SCHEMA IF NOT EXISTS`, then its comment. `IF NOT
///   EXISTS` because a fresh PostgreSQL 14–17 database already holds
///   `public`, so a full-generation script of a model holding `public`
///   still applies to an empty database; a diff script creates only a
///   schema its base lacks, where the clause changes nothing;
/// - a table: `CREATE [UNLOGGED] TABLE … ()`, then its comment, `ENABLE ROW
///   LEVEL SECURITY` and `FORCE ROW LEVEL SECURITY` for each flag set
///   (they are independent, [`crate::model::RowSecurity`]). Its
///   partitioning facets are task 13's (partitions);
/// - a column: `ALTER TABLE … ADD COLUMN` with its `dataType` verbatim
///   (`format_type()`'s spelling, `docs/reference/model-files.md`), its
///   collation, `NOT NULL`, and its generation rule, then its comment;
/// - a constraint: `ALTER TABLE … ADD CONSTRAINT name` with its definition,
///   ordered after every column of its table and, for a foreign key, after
///   every key of the table it references;
/// - an index: `CREATE [UNIQUE] INDEX name ON relation USING method (…)`.
///
/// Constraints: a definition reads as `pg_get_constraintdef` writes it, so
/// that the script shows what a DBA reads back: `PRIMARY KEY`, `UNIQUE
/// [NULLS NOT DISTINCT]`, `FOREIGN KEY … REFERENCES`, `CHECK (expression)
/// [NO INHERIT]`, or `EXCLUDE USING method (element WITH operator, …)`,
/// then `INCLUDE (…)`, an exclusion's `WHERE (predicate)`, `DEFERRABLE
/// [INITIALLY DEFERRED]`, and `NOT VALID` where the model states each. A
/// foreign key states `MATCH`, `ON UPDATE`, and `ON DELETE` only where
/// they differ from `MATCH SIMPLE` and `NO ACTION`, with `ON DELETE`'s
/// column list where set. `MATCH PARTIAL` is stated as stored, although
/// PostgreSQL 14–17 reject it (`not yet implemented`); introspection never
/// records it, and saying so is task 16's warnings channel. `ADD
/// CONSTRAINT` is the one form that keeps `NOT VALID`: written inline in
/// `CREATE TABLE`, PostgreSQL validates the constraint at once. The
/// referenced table is the target model's table whose schema and table
/// names, joined by a dot, are the reference's qualified name, so that a
/// name holding a dot is quoted whole; a table the model does not hold is
/// split at the name's first dot, as `crate::editing` splits one.
///
/// Indexes: a statement reads as `pg_get_indexdef` writes it, with the
/// relation always qualified: `USING method`, the key elements, `INCLUDE
/// (…)`, `NULLS NOT DISTINCT`, then `WHERE predicate`. A key element, of
/// an index or an exclusion constraint alike, is its column, or its
/// expression parenthesized, which every expression accepts; then
/// `COLLATE`, the operator class with its parameters as `(name=value, …)`
/// in name order, a value bare where `quote_ident()` leaves it so and a
/// literal otherwise, then `DESC` and `NULLS FIRST` or `NULLS LAST` only
/// where the nulls order differs from the direction's default (`NULLS
/// FIRST` for `DESC`, `NULLS LAST` otherwise); `ASC` is the default and
/// never stated. An operator class and an exclusion operator are stored
/// by bare name and resolve through the session's `search_path`, as a
/// collation does.
///
/// Generation rules: a default is `DEFAULT (expression)`, parenthesized
/// because a column constraint's `DEFAULT` takes only a restricted
/// expression (`b_expr`) and the stored `pg_get_expr` text of, say, `true
/// AND false` is not one; the server keeps the parse tree, so the
/// parentheses leave no trace on re-import. A generated column is
/// `GENERATED ALWAYS AS (expression) STORED`. An identity column states
/// its sequence's start, increment, bounds, cache, and cycle flag. The
/// sequence's data type cannot be stated there (PostgreSQL 14–17 reject
/// `AS` among identity options, the type being the column's), so a
/// sequence typed unlike its column — the two compared as stored — states
/// no option at all, since its bounds may not fit the column's type. Its
/// persistence is never stated: an identity sequence takes its table's on
/// PostgreSQL 15+ and is always logged on 14, which has no `UNLOGGED` or
/// `LOGGED` identity option.
///
/// Spelling: an identifier is bare where PostgreSQL's `quote_ident()`
/// leaves it so, else double-quoted with each `"` doubled; a comment is a
/// literal as `quote_literal()` writes one, with an `E` prefix and doubled
/// backslashes when it holds a backslash, so it reads the same whatever
/// `standard_conforming_strings` is. Expression text is
/// emitted as stored, already qualified (`docs/reference/model-files.md`,
/// `dataType` convention), so the script assumes no `search_path`; a
/// collation is stored by name alone and resolves through the session's.
///
/// What the column form cannot carry: a generated column whose expression
/// reads a column after it in the table's order, which a `CREATE TABLE`
/// listing every column accepts, fails as an `ADD COLUMN` before that
/// column exists. The dependency sits only in expression text, and no
/// order of `ADD COLUMN`s fixes it without changing the column order the
/// model records. The limit is recorded and deferred
/// (`docs/decisions.md`, `generated-column-forward-reference`).
pub fn emit(changes: &ChangeSet, target_schemas: &[SchemaModel]) -> String {
    let mut script = String::new();
    for change in changes.changes() {
        for statement in statements(change, target_schemas) {
            script.push_str(&statement);
            script.push_str(";\n");
        }
    }
    script
}

/// The statements of one change, without their terminators ([`emit`]).
fn statements(change: &Change, target_schemas: &[SchemaModel]) -> Vec<String> {
    let identity = change.identity();
    if change.op() != ChangeOp::Create {
        return Vec::new();
    }
    let Some(schema) = target_schemas
        .iter()
        .find(|schema| schema.name() == identity.schema())
    else {
        return Vec::new();
    };
    let table = |name| schema.tables().iter().find(|table| table.name() == name);
    match identity.kind() {
        EntityKind::Schema => create_schema(schema),
        EntityKind::Table => table(identity.name())
            .map(|table| create_table(schema, table))
            .unwrap_or_default(),
        EntityKind::Column => identity
            .parent_table()
            .and_then(table)
            .and_then(|table| {
                let column = table
                    .columns()
                    .iter()
                    .find(|c| c.name() == identity.name())?;
                Some(add_column(schema, table, column))
            })
            .unwrap_or_default(),
        EntityKind::Constraint => identity
            .parent_table()
            .and_then(table)
            .and_then(|table| {
                let constraint = table
                    .constraints()
                    .iter()
                    .find(|c| c.name() == identity.name())?;
                Some(vec![add_constraint(
                    target_schemas,
                    schema,
                    table,
                    constraint,
                )])
            })
            .unwrap_or_default(),
        EntityKind::Index => identity
            .parent_table()
            .and_then(|owner| {
                let indexes = table(owner).map(Table::indexes).or_else(|| {
                    schema
                        .materialized_views()
                        .iter()
                        .find(|view| view.name() == owner)
                        .map(MaterializedView::indexes)
                })?;
                let index = indexes.iter().find(|i| i.name() == identity.name())?;
                Some(vec![create_index(schema, owner, index)])
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn create_schema(schema: &SchemaModel) -> Vec<String> {
    let name = quote_identifier(schema.name().as_str());
    let mut statements = vec![format!("CREATE SCHEMA IF NOT EXISTS {name}")];
    statements.extend(comment_on("SCHEMA", &name, schema.comment()));
    statements
}

fn create_table(schema: &SchemaModel, table: &Table) -> Vec<String> {
    let name = qualified(schema, table.name());
    let persistence = if table.unlogged() { "UNLOGGED " } else { "" };
    let mut statements = vec![format!("CREATE {persistence}TABLE {name} ()")];
    statements.extend(comment_on("TABLE", &name, table.comment()));
    let row_security = table.row_security();
    if row_security.enabled() {
        statements.push(format!("ALTER TABLE {name} ENABLE ROW LEVEL SECURITY"));
    }
    if row_security.forced() {
        statements.push(format!("ALTER TABLE {name} FORCE ROW LEVEL SECURITY"));
    }
    statements
}

fn add_column(schema: &SchemaModel, table: &Table, column: &Column) -> Vec<String> {
    let table_name = qualified(schema, table.name());
    let column_name = quote_identifier(column.name().as_str());
    let mut definition = format!("{column_name} {}", column.data_type().as_str());
    if let Some(collation) = column.collation() {
        definition.push_str(&format!(" COLLATE {}", quote_identifier(collation)));
    }
    if column.not_null() {
        definition.push_str(" NOT NULL");
    }
    definition.push_str(&generation(column));
    let mut statements = vec![format!("ALTER TABLE {table_name} ADD COLUMN {definition}")];
    let commented = format!("{table_name}.{column_name}");
    statements.extend(comment_on("COLUMN", &commented, column.comment()));
    statements
}

/// The column's generation clause with its leading space, or nothing
/// ([`emit`], Generation rules).
fn generation(column: &Column) -> String {
    match column.generation_rule() {
        ColumnGenerationRule::None => String::new(),
        ColumnGenerationRule::DefaultExpression(expression) => format!(" DEFAULT ({expression})"),
        ColumnGenerationRule::GeneratedExpression(expression) => {
            format!(" GENERATED ALWAYS AS ({expression}) STORED")
        }
        ColumnGenerationRule::Identity(mode, sequence) => {
            let mode = match mode {
                IdentityGeneration::Always => "ALWAYS",
                IdentityGeneration::ByDefault => "BY DEFAULT",
            };
            let options = if sequence.data_type() == column.data_type() {
                let cycle = if sequence.cycle() {
                    "CYCLE"
                } else {
                    "NO CYCLE"
                };
                format!(
                    " (START WITH {} INCREMENT BY {} MINVALUE {} MAXVALUE {} CACHE {} {cycle})",
                    sequence.start_value(),
                    sequence.increment_by(),
                    sequence.min_value(),
                    sequence.max_value(),
                    sequence.cache_size(),
                )
            } else {
                String::new()
            };
            format!(" GENERATED {mode} AS IDENTITY{options}")
        }
    }
}

fn add_constraint(
    target_schemas: &[SchemaModel],
    schema: &SchemaModel,
    table: &Table,
    constraint: &Constraint,
) -> String {
    format!(
        "ALTER TABLE {} ADD CONSTRAINT {} {}",
        qualified(schema, table.name()),
        quote_identifier(constraint.name().as_str()),
        constraint_definition(target_schemas, constraint.kind())
    )
}

/// The constraint as `pg_get_constraintdef` writes it ([`emit`],
/// Constraints).
fn constraint_definition(target_schemas: &[SchemaModel], kind: &ConstraintKind) -> String {
    match kind {
        ConstraintKind::PrimaryKey {
            columns,
            include,
            deferrability,
        } => format!(
            "PRIMARY KEY ({}){}{}",
            identifier_list(columns),
            include_clause(include),
            deferrable(*deferrability)
        ),
        ConstraintKind::Unique {
            columns,
            include,
            nulls_not_distinct,
            deferrability,
        } => format!(
            "UNIQUE {}({}){}{}",
            if *nulls_not_distinct {
                "NULLS NOT DISTINCT "
            } else {
                ""
            },
            identifier_list(columns),
            include_clause(include),
            deferrable(*deferrability)
        ),
        ConstraintKind::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            on_delete,
            on_update,
            match_type,
            deferrability,
            not_valid,
        } => {
            let mut definition = format!(
                "FOREIGN KEY ({}) REFERENCES {}({})",
                identifier_list(columns),
                referenced_relation(target_schemas, referenced_table),
                identifier_list(referenced_columns)
            );
            definition.push_str(match match_type {
                MatchType::Simple => "",
                MatchType::Full => " MATCH FULL",
                MatchType::Partial => " MATCH PARTIAL",
            });
            if *on_update != ReferentialAction::NoAction {
                definition.push_str(&format!(" ON UPDATE {}", action(*on_update)));
            }
            if on_delete.action() != ReferentialAction::NoAction {
                definition.push_str(&format!(" ON DELETE {}", action(on_delete.action())));
                if let Some(set_columns) = on_delete.set_columns() {
                    definition.push_str(&format!(" ({})", identifier_list(set_columns)));
                }
            }
            definition.push_str(deferrable(*deferrability));
            definition.push_str(not_valid_clause(*not_valid));
            definition
        }
        ConstraintKind::Check(details) => format!(
            "CHECK ({}){}{}",
            details.expression(),
            if details.no_inherit() {
                " NO INHERIT"
            } else {
                ""
            },
            not_valid_clause(details.not_valid())
        ),
        ConstraintKind::Exclusion {
            using,
            elements,
            predicate,
            include,
            deferrability,
        } => {
            let elements: Vec<String> = elements
                .iter()
                .map(|element| {
                    format!(
                        "{} WITH {}",
                        index_element(
                            element.target(),
                            element.collation(),
                            element.operator_class(),
                            element.operator_class_parameters(),
                            element.sort_order(),
                            element.nulls_order(),
                        ),
                        element.operator()
                    )
                })
                .collect();
            let predicate = predicate
                .as_deref()
                .map(|predicate| format!(" WHERE ({predicate})"))
                .unwrap_or_default();
            format!(
                "EXCLUDE USING {} ({}){}{predicate}{}",
                quote_identifier(using.as_str()),
                elements.join(", "),
                include_clause(include),
                deferrable(*deferrability)
            )
        }
    }
}

/// The referenced table of a foreign key: the schema and table of the
/// target model whose names, joined by a dot, are the reference's
/// qualified name; for a table the model does not hold, the name split at
/// its first dot, as `crate::editing` splits one ([`emit`], Constraints).
fn referenced_relation(target_schemas: &[SchemaModel], reference: &Reference) -> String {
    let qualified_name = reference.qualified_name();
    let modeled = target_schemas.iter().find_map(|schema| {
        let table_name = qualified_name
            .strip_prefix(schema.name().as_str())?
            .strip_prefix('.')?;
        let table = schema
            .tables()
            .iter()
            .find(|table| table.name().as_str() == table_name)?;
        Some(qualified(schema, table.name()))
    });
    modeled.unwrap_or_else(|| match qualified_name.split_once('.') {
        Some((schema, table)) => {
            format!("{}.{}", quote_identifier(schema), quote_identifier(table))
        }
        None => quote_identifier(qualified_name),
    })
}

fn action(action: ReferentialAction) -> &'static str {
    match action {
        ReferentialAction::NoAction => "NO ACTION",
        ReferentialAction::Restrict => "RESTRICT",
        ReferentialAction::Cascade => "CASCADE",
        ReferentialAction::SetNull => "SET NULL",
        ReferentialAction::SetDefault => "SET DEFAULT",
    }
}

fn deferrable(deferrability: Deferrability) -> &'static str {
    match deferrability {
        Deferrability::NotDeferrable => "",
        Deferrability::Deferrable {
            initially_deferred: false,
        } => " DEFERRABLE",
        Deferrability::Deferrable {
            initially_deferred: true,
        } => " DEFERRABLE INITIALLY DEFERRED",
    }
}

fn not_valid_clause(not_valid: bool) -> &'static str {
    if not_valid { " NOT VALID" } else { "" }
}

/// The index as `pg_get_indexdef` writes it, on the table or materialized
/// view `owner` ([`emit`], Indexes).
fn create_index(schema: &SchemaModel, owner: &ObjectName, index: &Index) -> String {
    let columns: Vec<String> = index
        .columns()
        .iter()
        .map(|column| {
            index_element(
                column.target(),
                column.collation(),
                column.operator_class(),
                column.operator_class_parameters(),
                column.sort_order(),
                column.nulls_order(),
            )
        })
        .collect();
    let mut statement = format!(
        "CREATE {}INDEX {} ON {} USING {} ({})",
        if index.unique() { "UNIQUE " } else { "" },
        quote_identifier(index.name().as_str()),
        qualified(schema, owner),
        quote_identifier(index.method().as_str()),
        columns.join(", ")
    );
    statement.push_str(&include_clause(index.include()));
    if index.nulls_not_distinct() {
        statement.push_str(" NULLS NOT DISTINCT");
    }
    if let Some(predicate) = index.predicate() {
        statement.push_str(&format!(" WHERE {predicate}"));
    }
    statement
}

/// One key element of an index or an exclusion constraint ([`emit`],
/// Indexes).
fn index_element(
    target: &ColumnOrExpression,
    collation: Option<&str>,
    operator_class: Option<&str>,
    parameters: Option<&BTreeMap<String, String>>,
    sort_order: Option<SortOrder>,
    nulls_order: Option<NullsOrder>,
) -> String {
    let mut element = match target {
        ColumnOrExpression::Column(column) => quote_identifier(column),
        ColumnOrExpression::Expression(expression) => format!("({expression})"),
    };
    if let Some(collation) = collation {
        element.push_str(&format!(" COLLATE {}", quote_identifier(collation)));
    }
    if let Some(operator_class) = operator_class {
        element.push_str(&format!(" {}", quote_identifier(operator_class)));
    }
    if let Some(parameters) = parameters {
        let parameters: Vec<String> = parameters
            .iter()
            .map(|(key, value)| {
                let value = if is_bare_identifier(value) {
                    value.clone()
                } else {
                    quote_literal(value)
                };
                format!("{}={value}", quote_identifier(key))
            })
            .collect();
        element.push_str(&format!(" ({})", parameters.join(", ")));
    }
    let descending = sort_order == Some(SortOrder::Desc);
    if descending {
        element.push_str(" DESC");
    }
    let default_nulls = if descending {
        NullsOrder::First
    } else {
        NullsOrder::Last
    };
    match nulls_order {
        Some(nulls) if nulls == default_nulls => {}
        Some(NullsOrder::First) => element.push_str(" NULLS FIRST"),
        Some(NullsOrder::Last) => element.push_str(" NULLS LAST"),
        None => {}
    }
    element
}

/// `INCLUDE (…)` with its leading space, or nothing for no column.
fn include_clause(include: &[String]) -> String {
    if include.is_empty() {
        String::new()
    } else {
        format!(" INCLUDE ({})", identifier_list(include))
    }
}

/// Each identifier quoted as needed, separated by `, `.
fn identifier_list(identifiers: &[String]) -> String {
    identifiers
        .iter()
        .map(|identifier| quote_identifier(identifier))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `COMMENT ON` an object for a set comment; nothing for none.
fn comment_on(object_kind: &str, object: &str, comment: Option<&str>) -> Option<String> {
    comment.map(|text| {
        format!(
            "COMMENT ON {object_kind} {object} IS {}",
            quote_literal(text)
        )
    })
}

/// `schema.relation`, each identifier quoted as needed.
fn qualified(schema: &SchemaModel, relation: &ObjectName) -> String {
    format!(
        "{}.{}",
        quote_identifier(schema.name().as_str()),
        quote_identifier(relation.as_str())
    )
}

/// `identifier` as PostgreSQL's `quote_ident()` writes it: bare when
/// [`is_bare_identifier`], else double-quoted with each `"` doubled.
pub(super) fn quote_identifier(identifier: &str) -> String {
    if is_bare_identifier(identifier) {
        identifier.to_owned()
    } else {
        format!("\"{}\"", identifier.replace('"', "\"\""))
    }
}

/// `text` as PostgreSQL's `quote_literal()` writes it: single-quoted with
/// each `'` doubled, and, when it holds a backslash, each backslash doubled
/// behind an `E` prefix, so it reads the same whatever
/// `standard_conforming_strings` is.
fn quote_literal(text: &str) -> String {
    let quoted = text.replace('\'', "''");
    if text.contains('\\') {
        format!("E'{}'", quoted.replace('\\', "\\\\"))
    } else {
        format!("'{quoted}'")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddl::{EntityIdentity, diff, order};
    use crate::model::{
        AccessMethod, CheckConstraintDetails, Column, ColumnGenerationRule, ColumnOrExpression,
        Constraint, ConstraintKind, DataType, Deferrability, Definition, DeleteAction, EntityId,
        ExclusionElement, IdentityGeneration, IdentitySequence, Index, IndexColumn, MatchType,
        MaterializedView, NullsOrder, ObjectName, OperatorClass, Reference, ReferentialAction,
        RowSecurity, SortOrder, Table,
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

    fn schema(schema_name: &str, comment: Option<&str>, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{schema_name}")),
            name(schema_name),
            comment.map(str::to_owned),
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

    fn table(table_name: &str, columns: Vec<Column>) -> Table {
        secured_table(
            table_name,
            None,
            false,
            RowSecurity::new(false, false),
            columns,
        )
    }

    fn secured_table(
        table_name: &str,
        comment: Option<&str>,
        unlogged: bool,
        row_security: RowSecurity,
        columns: Vec<Column>,
    ) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            comment.map(str::to_owned),
            unlogged,
            columns,
            vec![],
            vec![],
            vec![],
            row_security,
            vec![],
            None,
            None,
        )
    }

    fn column(column_name: &str, type_name: &str) -> Column {
        ruled_column(column_name, type_name, ColumnGenerationRule::None)
    }

    fn ruled_column(column_name: &str, type_name: &str, rule: ColumnGenerationRule) -> Column {
        Column::new(
            id(&format!("col_{column_name}")),
            name(column_name),
            data_type(type_name),
            None,
            false,
            rule,
            None,
        )
    }

    fn sequence(
        type_name: &str,
        start: i64,
        increment: i64,
        bounds: (i64, i64),
    ) -> IdentitySequence {
        IdentitySequence::new(
            data_type(type_name),
            false,
            start,
            increment,
            bounds.0,
            bounds.1,
            1,
            false,
        )
    }

    /// A table with its columns, constraints, and indexes, none of the
    /// rest.
    fn keyed_table(
        table_name: &str,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
        indexes: Vec<Index>,
    ) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            columns,
            constraints,
            indexes,
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn constraint(constraint_name: &str, kind: ConstraintKind) -> Constraint {
        Constraint::new(
            id(&format!("con_{constraint_name}")),
            name(constraint_name),
            kind,
        )
    }

    fn reference(qualified_name: &str) -> Reference {
        Reference::new(qualified_name, false).unwrap()
    }

    fn foreign_key(
        columns: &[&str],
        referenced: &str,
        referenced_columns: &[&str],
        on_delete: DeleteAction,
        on_update: ReferentialAction,
        match_type: MatchType,
    ) -> ConstraintKind {
        ConstraintKind::ForeignKey {
            columns: strings(columns),
            referenced_table: reference(referenced),
            referenced_columns: strings(referenced_columns),
            on_delete,
            on_update,
            match_type,
            deferrability: Deferrability::NotDeferrable,
            not_valid: false,
        }
    }

    fn check(expression: &str, not_valid: bool, no_inherit: bool) -> ConstraintKind {
        ConstraintKind::Check(
            CheckConstraintDetails::new(expression, not_valid, no_inherit).unwrap(),
        )
    }

    fn method(value: &str) -> AccessMethod {
        AccessMethod::new(value).unwrap()
    }

    fn operator_class(class_name: &str, parameters: &[(&str, &str)]) -> Option<OperatorClass> {
        let parameters = parameters
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        Some(OperatorClass::new(class_name, parameters))
    }

    fn on(column_name: &str) -> IndexColumn {
        IndexColumn::new(
            ColumnOrExpression::Column(column_name.to_owned()),
            None,
            None,
            None,
            None,
        )
    }

    fn index(
        index_name: &str,
        unique: bool,
        access_method: &str,
        columns: Vec<IndexColumn>,
    ) -> Index {
        Index::new(
            id(&format!("idx_{index_name}")),
            name(index_name),
            unique,
            method(access_method),
            columns,
            vec![],
            false,
            None,
        )
    }

    /// The script of the ordered change set from `base` to `target`.
    fn script_between(base: &[SchemaModel], target: &[SchemaModel]) -> String {
        let ordered = order(diff(base, &[], target, &[]), base, &[], target, &[]).unwrap();
        emit(&ordered, target)
    }

    /// The full-generation script of `target`.
    fn script(target: &[SchemaModel]) -> String {
        script_between(&[], target)
    }

    #[test]
    fn an_empty_change_set_emits_nothing() {
        assert_eq!(script(&[]), "");
    }

    #[test]
    fn a_schema_is_created_unless_it_exists_then_commented() {
        let schemas = [
            schema("hr", Some("Human resources"), vec![]),
            schema("Sales", None, vec![]),
        ];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS hr;
        COMMENT ON SCHEMA hr IS 'Human resources';
        CREATE SCHEMA IF NOT EXISTS "Sales";
        "#);
    }

    #[test]
    fn a_table_is_created_without_columns_then_commented_and_secured() {
        let tables = vec![
            table("plain", vec![]),
            secured_table(
                "scratch",
                Some("Rebuilt nightly"),
                true,
                RowSecurity::new(false, false),
                vec![],
            ),
            secured_table("guarded", None, false, RowSecurity::new(true, true), vec![]),
            secured_table(
                "forced_only",
                None,
                false,
                RowSecurity::new(false, true),
                vec![],
            ),
            secured_table(
                "enabled_only",
                None,
                false,
                RowSecurity::new(true, false),
                vec![],
            ),
        ];
        insta::assert_snapshot!(script(&[schema("app", None, tables)]), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.plain ();
        CREATE UNLOGGED TABLE app.scratch ();
        COMMENT ON TABLE app.scratch IS 'Rebuilt nightly';
        CREATE TABLE app.guarded ();
        ALTER TABLE app.guarded ENABLE ROW LEVEL SECURITY;
        ALTER TABLE app.guarded FORCE ROW LEVEL SECURITY;
        CREATE TABLE app.forced_only ();
        ALTER TABLE app.forced_only FORCE ROW LEVEL SECURITY;
        CREATE TABLE app.enabled_only ();
        ALTER TABLE app.enabled_only ENABLE ROW LEVEL SECURITY;
        ");
    }

    #[test]
    fn columns_are_added_in_model_order_with_type_collation_not_null_and_comment() {
        let columns = vec![
            column("id", "integer"),
            Column::new(
                id("col_code"),
                name("code"),
                data_type("character varying(20)"),
                Some("C".to_owned()),
                true,
                ColumnGenerationRule::None,
                Some("Natural key".to_owned()),
            ),
            Column::new(
                id("col_label"),
                name("label"),
                data_type("text"),
                Some("ucs_basic".to_owned()),
                false,
                ColumnGenerationRule::None,
                None,
            ),
            column("tags", "public.\"Tag\"[]"),
            column("at", "timestamp(3) with time zone"),
        ];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item ();
        ALTER TABLE app.item ADD COLUMN id integer;
        ALTER TABLE app.item ADD COLUMN code character varying(20) COLLATE "C" NOT NULL;
        COMMENT ON COLUMN app.item.code IS 'Natural key';
        ALTER TABLE app.item ADD COLUMN label text COLLATE ucs_basic;
        ALTER TABLE app.item ADD COLUMN tags public."Tag"[];
        ALTER TABLE app.item ADD COLUMN at timestamp(3) with time zone;
        "#);
    }

    #[test]
    fn a_default_is_parenthesized_and_a_generated_column_stored() {
        let columns = vec![
            ruled_column(
                "flag",
                "boolean",
                ColumnGenerationRule::DefaultExpression("true AND false".to_owned()),
            ),
            ruled_column(
                "created",
                "timestamp with time zone",
                ColumnGenerationRule::DefaultExpression("now()".to_owned()),
            ),
            column("price", "numeric(12,2)"),
            ruled_column(
                "gross",
                "numeric(14,2)",
                ColumnGenerationRule::GeneratedExpression("price * 1.2".to_owned()),
            ),
        ];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item ();
        ALTER TABLE app.item ADD COLUMN flag boolean DEFAULT (true AND false);
        ALTER TABLE app.item ADD COLUMN created timestamp with time zone DEFAULT (now());
        ALTER TABLE app.item ADD COLUMN price numeric(12,2);
        ALTER TABLE app.item ADD COLUMN gross numeric(14,2) GENERATED ALWAYS AS (price * 1.2) STORED;
        ");
    }

    /// Pins a recorded limit, not a wanted script: the `ADD COLUMN` of
    /// `gross` reads `net` before `net` exists, so PostgreSQL 14–17 reject
    /// it (`docs/decisions.md`, `generated-column-forward-reference`).
    /// The round-trip family of `specs/ddl-generation/tasks.md` task 17
    /// excludes such a model explicitly, citing that entry.
    #[test]
    fn a_generated_column_reading_a_later_column_is_added_before_it() {
        let columns = vec![
            column("id", "integer"),
            ruled_column(
                "gross",
                "numeric",
                ColumnGenerationRule::GeneratedExpression("net * 1.2".to_owned()),
            ),
            column("net", "numeric"),
        ];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item ();
        ALTER TABLE app.item ADD COLUMN id integer;
        ALTER TABLE app.item ADD COLUMN gross numeric GENERATED ALWAYS AS (net * 1.2) STORED;
        ALTER TABLE app.item ADD COLUMN net numeric;
        ");
    }

    #[test]
    fn an_identity_column_states_every_sequence_option() {
        let cycling =
            IdentitySequence::new(data_type("bigint"), false, -5, -1, i64::MIN, -1, 20, true);
        let columns = vec![
            ruled_column(
                "id",
                "integer",
                ColumnGenerationRule::Identity(
                    IdentityGeneration::Always,
                    sequence("integer", 1, 1, (1, 2_147_483_647)),
                ),
            ),
            ruled_column(
                "countdown",
                "bigint",
                ColumnGenerationRule::Identity(IdentityGeneration::ByDefault, cycling),
            ),
        ];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item ();
        ALTER TABLE app.item ADD COLUMN id integer GENERATED ALWAYS AS IDENTITY (START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 2147483647 CACHE 1 NO CYCLE);
        ALTER TABLE app.item ADD COLUMN countdown bigint GENERATED BY DEFAULT AS IDENTITY (START WITH -5 INCREMENT BY -1 MINVALUE -9223372036854775808 MAXVALUE -1 CACHE 20 CYCLE);
        ");
    }

    #[test]
    fn an_identity_sequence_typed_unlike_its_column_states_no_option() {
        let columns = vec![ruled_column(
            "id",
            "integer",
            ColumnGenerationRule::Identity(
                IdentityGeneration::Always,
                sequence("bigint", 1, 1, (1, i64::MAX)),
            ),
        )];
        let schemas = [schema("app", None, vec![table("item", columns)])];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item ();
        ALTER TABLE app.item ADD COLUMN id integer GENERATED ALWAYS AS IDENTITY;
        ");
    }

    #[test]
    fn identifiers_are_quoted_as_quote_ident_quotes_them() {
        let columns = vec![
            column("select", "integer"),
            column("Mixed", "integer"),
            column("a\"b", "integer"),
            column("cost$", "integer"),
            column("_ok1", "integer"),
            column("1st", "integer"),
        ];
        let schemas = [schema("Ord ers", None, vec![table("user", columns)])];
        insta::assert_snapshot!(script(&schemas), @r#"
        CREATE SCHEMA IF NOT EXISTS "Ord ers";
        CREATE TABLE "Ord ers"."user" ();
        ALTER TABLE "Ord ers"."user" ADD COLUMN "select" integer;
        ALTER TABLE "Ord ers"."user" ADD COLUMN "Mixed" integer;
        ALTER TABLE "Ord ers"."user" ADD COLUMN "a""b" integer;
        ALTER TABLE "Ord ers"."user" ADD COLUMN "cost$" integer;
        ALTER TABLE "Ord ers"."user" ADD COLUMN _ok1 integer;
        ALTER TABLE "Ord ers"."user" ADD COLUMN "1st" integer;
        "#);
    }

    #[test]
    fn comments_are_quoted_as_quote_literal_quotes_them() {
        let schemas = [
            schema("a", Some("it's"), vec![]),
            schema("b", Some(r"C:\temp"), vec![]),
            schema("c", Some(r"it's C:\temp"), vec![]),
            schema("d", Some("two\nlines"), vec![]),
        ];
        insta::assert_snapshot!(script(&schemas), @r"
        CREATE SCHEMA IF NOT EXISTS a;
        COMMENT ON SCHEMA a IS 'it''s';
        CREATE SCHEMA IF NOT EXISTS b;
        COMMENT ON SCHEMA b IS E'C:\\temp';
        CREATE SCHEMA IF NOT EXISTS c;
        COMMENT ON SCHEMA c IS E'it''s C:\\temp';
        CREATE SCHEMA IF NOT EXISTS d;
        COMMENT ON SCHEMA d IS 'two
        lines';
        ");
    }

    #[test]
    fn a_member_created_under_an_existing_owner_is_created_alone() {
        let base = [schema(
            "app",
            None,
            vec![table("item", vec![column("id", "integer")])],
        )];
        let target = [schema(
            "app",
            None,
            vec![
                table(
                    "item",
                    vec![column("id", "integer"), column("note", "text")],
                ),
                table("extra", vec![]),
            ],
        )];
        insta::assert_snapshot!(script_between(&base, &target), @r"
        ALTER TABLE app.item ADD COLUMN note text;
        CREATE TABLE app.extra ();
        ");
    }

    #[test]
    fn keys_are_added_with_include_nulls_not_distinct_and_deferrability() {
        let item = keyed_table(
            "item",
            vec![
                column("id", "integer"),
                column("code", "text"),
                column("note", "text"),
            ],
            vec![
                constraint(
                    "item_pkey",
                    ConstraintKind::PrimaryKey {
                        columns: strings(&["id"]),
                        include: vec![],
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
                constraint(
                    "item_code_key",
                    ConstraintKind::Unique {
                        columns: strings(&["code"]),
                        include: strings(&["note"]),
                        nulls_not_distinct: true,
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: false,
                        },
                    },
                ),
                constraint(
                    "item_pair_key",
                    ConstraintKind::Unique {
                        columns: strings(&["code", "note"]),
                        include: vec![],
                        nulls_not_distinct: false,
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: true,
                        },
                    },
                ),
            ],
            vec![],
        );
        let order = keyed_table(
            "Order",
            vec![column("Key", "integer"), column("select", "text")],
            vec![constraint(
                "Order_pkey",
                ConstraintKind::PrimaryKey {
                    columns: strings(&["Key"]),
                    include: strings(&["select"]),
                    deferrability: Deferrability::Deferrable {
                        initially_deferred: true,
                    },
                },
            )],
            vec![],
        );
        insta::assert_snapshot!(script(&[schema("app", None, vec![item, order])]), @r#"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item ();
        ALTER TABLE app.item ADD COLUMN id integer;
        ALTER TABLE app.item ADD COLUMN code text;
        ALTER TABLE app.item ADD COLUMN note text;
        ALTER TABLE app.item ADD CONSTRAINT item_pkey PRIMARY KEY (id);
        ALTER TABLE app.item ADD CONSTRAINT item_code_key UNIQUE NULLS NOT DISTINCT (code) INCLUDE (note) DEFERRABLE;
        ALTER TABLE app.item ADD CONSTRAINT item_pair_key UNIQUE (code, note) DEFERRABLE INITIALLY DEFERRED;
        CREATE TABLE app."Order" ();
        ALTER TABLE app."Order" ADD COLUMN "Key" integer;
        ALTER TABLE app."Order" ADD COLUMN "select" text;
        ALTER TABLE app."Order" ADD CONSTRAINT "Order_pkey" PRIMARY KEY ("Key") INCLUDE ("select") DEFERRABLE INITIALLY DEFERRED;
        "#);
    }

    #[test]
    fn a_foreign_key_states_only_what_differs_from_the_defaults() {
        let parent = keyed_table(
            "parent",
            vec![column("id", "integer"), column("code", "text")],
            vec![
                constraint(
                    "parent_pkey",
                    ConstraintKind::PrimaryKey {
                        columns: strings(&["id"]),
                        include: vec![],
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
                constraint(
                    "parent_pair_key",
                    ConstraintKind::Unique {
                        columns: strings(&["id", "code"]),
                        include: vec![],
                        nulls_not_distinct: false,
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
            ],
            vec![],
        );
        let deferred = ConstraintKind::ForeignKey {
            columns: strings(&["parent_id", "code"]),
            referenced_table: reference("app.parent"),
            referenced_columns: strings(&["id", "code"]),
            on_delete: DeleteAction::Restrict,
            on_update: ReferentialAction::Cascade,
            match_type: MatchType::Full,
            deferrability: Deferrability::Deferrable {
                initially_deferred: true,
            },
            not_valid: true,
        };
        let child = keyed_table(
            "child",
            vec![
                column("parent_id", "integer"),
                column("code", "text"),
                column("Other", "text"),
            ],
            vec![
                constraint(
                    "child_plain_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::NoAction,
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                ),
                constraint("child_deferred_fk", deferred),
                constraint(
                    "child_set_null_fk",
                    foreign_key(
                        &["parent_id", "Other"],
                        "app.parent",
                        &["id", "code"],
                        DeleteAction::SetNull {
                            columns: Some(strings(&["Other"])),
                        },
                        ReferentialAction::SetDefault,
                        MatchType::Simple,
                    ),
                ),
                constraint(
                    "child_set_default_fk",
                    foreign_key(
                        &["parent_id", "code"],
                        "app.parent",
                        &["id", "code"],
                        DeleteAction::SetDefault {
                            columns: Some(strings(&["parent_id", "code"])),
                        },
                        ReferentialAction::SetNull,
                        MatchType::Simple,
                    ),
                ),
                constraint(
                    "child_whole_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::SetNull { columns: None },
                        ReferentialAction::Restrict,
                        MatchType::Partial,
                    ),
                ),
                constraint(
                    "child_cascade_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::Cascade,
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                ),
                constraint(
                    "child_default_fk",
                    foreign_key(
                        &["parent_id"],
                        "app.parent",
                        &["id"],
                        DeleteAction::SetDefault { columns: None },
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                ),
            ],
            vec![],
        );
        let script = script(&[schema("app", None, vec![parent, child])]);
        let foreign_keys: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("FOREIGN KEY"))
            .collect();
        insta::assert_snapshot!(foreign_keys.join("\n"), @r#"
        ALTER TABLE app.child ADD CONSTRAINT child_plain_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id);
        ALTER TABLE app.child ADD CONSTRAINT child_deferred_fk FOREIGN KEY (parent_id, code) REFERENCES app.parent(id, code) MATCH FULL ON UPDATE CASCADE ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED NOT VALID;
        ALTER TABLE app.child ADD CONSTRAINT child_set_null_fk FOREIGN KEY (parent_id, "Other") REFERENCES app.parent(id, code) ON UPDATE SET DEFAULT ON DELETE SET NULL ("Other");
        ALTER TABLE app.child ADD CONSTRAINT child_set_default_fk FOREIGN KEY (parent_id, code) REFERENCES app.parent(id, code) ON UPDATE SET NULL ON DELETE SET DEFAULT (parent_id, code);
        ALTER TABLE app.child ADD CONSTRAINT child_whole_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id) MATCH PARTIAL ON UPDATE RESTRICT ON DELETE SET NULL;
        ALTER TABLE app.child ADD CONSTRAINT child_cascade_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id) ON DELETE CASCADE;
        ALTER TABLE app.child ADD CONSTRAINT child_default_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id) ON DELETE SET DEFAULT;
        "#);
    }

    #[test]
    fn a_referenced_table_is_spelled_by_the_names_the_model_splits_it_into() {
        let target_table = keyed_table(
            "c.d",
            vec![column("id", "integer")],
            vec![constraint(
                "cd_pkey",
                ConstraintKind::PrimaryKey {
                    columns: strings(&["id"]),
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![],
        );
        let referencing = |constraint_name: &str, referenced: &str| {
            constraint(
                constraint_name,
                foreign_key(
                    &["id"],
                    referenced,
                    &["id"],
                    DeleteAction::NoAction,
                    ReferentialAction::NoAction,
                    MatchType::Simple,
                ),
            )
        };
        let user = keyed_table(
            "user",
            vec![column("id", "integer")],
            vec![
                referencing("to_dotted", "a.b.c.d"),
                referencing("to_external", "Ext.Some Table"),
                referencing("to_external_dotted", "ext.x.y"),
                referencing("to_unqualified", "Lonely"),
            ],
            vec![],
        );
        let schemas = [
            schema("a.b", None, vec![target_table]),
            schema("app", None, vec![user]),
        ];
        let script = script(&schemas);
        let foreign_keys: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("FOREIGN KEY"))
            .collect();
        insta::assert_snapshot!(foreign_keys.join("\n"), @r#"
        ALTER TABLE app."user" ADD CONSTRAINT to_dotted FOREIGN KEY (id) REFERENCES "a.b"."c.d"(id);
        ALTER TABLE app."user" ADD CONSTRAINT to_external FOREIGN KEY (id) REFERENCES "Ext"."Some Table"(id);
        ALTER TABLE app."user" ADD CONSTRAINT to_external_dotted FOREIGN KEY (id) REFERENCES ext."x.y"(id);
        ALTER TABLE app."user" ADD CONSTRAINT to_unqualified FOREIGN KEY (id) REFERENCES "Lonely"(id);
        "#);
    }

    #[test]
    fn a_check_states_no_inherit_then_not_valid() {
        let item = keyed_table(
            "item",
            vec![column("qty", "integer")],
            vec![
                constraint("qty_positive", check("qty > 0", false, false)),
                constraint("qty_local", check("qty < 100", false, true)),
                constraint("qty_later", check("(qty <> 13)", true, false)),
                constraint("qty_both", check("qty <> 7 AND qty <> 9", true, true)),
            ],
            vec![],
        );
        insta::assert_snapshot!(script(&[schema("app", None, vec![item])]), @r"
        CREATE SCHEMA IF NOT EXISTS app;
        CREATE TABLE app.item ();
        ALTER TABLE app.item ADD COLUMN qty integer;
        ALTER TABLE app.item ADD CONSTRAINT qty_positive CHECK (qty > 0);
        ALTER TABLE app.item ADD CONSTRAINT qty_local CHECK (qty < 100) NO INHERIT;
        ALTER TABLE app.item ADD CONSTRAINT qty_later CHECK ((qty <> 13)) NOT VALID;
        ALTER TABLE app.item ADD CONSTRAINT qty_both CHECK (qty <> 7 AND qty <> 9) NO INHERIT NOT VALID;
        ");
    }

    #[test]
    fn an_exclusion_states_each_element_its_operator_include_and_predicate() {
        let element = |target, class, sort, nulls, collation: Option<&str>, operator| {
            ExclusionElement::new(
                target,
                class,
                sort,
                nulls,
                collation.map(str::to_owned),
                operator,
            )
        };
        let column_target = |value: &str| ColumnOrExpression::Column(value.to_owned());
        let booking = keyed_table(
            "booking",
            vec![
                column("room", "integer"),
                column("during", "tstzrange"),
                column("code", "text"),
                column("note", "text"),
            ],
            vec![
                constraint(
                    "booking_overlap",
                    ConstraintKind::Exclusion {
                        using: method("gist"),
                        elements: vec![
                            element(column_target("room"), None, None, None, None, "="),
                            element(column_target("during"), None, None, None, None, "&&"),
                        ],
                        predicate: None,
                        include: vec![],
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
                constraint(
                    "booking_code",
                    ConstraintKind::Exclusion {
                        using: method("btree"),
                        elements: vec![
                            element(
                                column_target("code"),
                                operator_class("text_pattern_ops", &[]),
                                Some(SortOrder::Desc),
                                Some(NullsOrder::Last),
                                Some("C"),
                                "=",
                            ),
                            element(
                                ColumnOrExpression::Expression("lower(note)".to_owned()),
                                None,
                                Some(SortOrder::Asc),
                                Some(NullsOrder::Last),
                                None,
                                "=",
                            ),
                        ],
                        predicate: Some("note IS NOT NULL".to_owned()),
                        include: strings(&["room"]),
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: true,
                        },
                    },
                ),
                constraint(
                    "booking_trgm",
                    ConstraintKind::Exclusion {
                        using: method("gist"),
                        elements: vec![element(
                            column_target("note"),
                            operator_class("gist_trgm_ops", &[("siglen", "32")]),
                            None,
                            None,
                            None,
                            "=",
                        )],
                        predicate: None,
                        include: vec![],
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: false,
                        },
                    },
                ),
            ],
            vec![],
        );
        let script = script(&[schema("app", None, vec![booking])]);
        let exclusions: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("EXCLUDE"))
            .collect();
        insta::assert_snapshot!(exclusions.join("\n"), @r#"
        ALTER TABLE app.booking ADD CONSTRAINT booking_overlap EXCLUDE USING gist (room WITH =, during WITH &&);
        ALTER TABLE app.booking ADD CONSTRAINT booking_code EXCLUDE USING btree (code COLLATE "C" text_pattern_ops DESC NULLS LAST WITH =, (lower(note)) WITH =) INCLUDE (room) WHERE (note IS NOT NULL) DEFERRABLE INITIALLY DEFERRED;
        ALTER TABLE app.booking ADD CONSTRAINT booking_trgm EXCLUDE USING gist (note gist_trgm_ops (siglen='32') WITH =) DEFERRABLE;
        "#);
    }

    #[test]
    fn an_index_is_created_with_its_method_columns_include_and_predicate() {
        let index_column = |target, class, sort, nulls, collation: Option<&str>| {
            IndexColumn::new(target, class, sort, nulls, collation.map(str::to_owned))
        };
        let covering = Index::new(
            id("idx_item_code"),
            name("item_code_idx"),
            true,
            method("btree"),
            vec![index_column(
                ColumnOrExpression::Column("code".to_owned()),
                operator_class("text_pattern_ops", &[]),
                Some(SortOrder::Desc),
                Some(NullsOrder::First),
                Some("C"),
            )],
            strings(&["note", "Extra"]),
            true,
            Some("note IS NOT NULL AND code <> ''::text".to_owned()),
        );
        let trigram = index(
            "Item Trgm",
            false,
            "gist",
            vec![index_column(
                ColumnOrExpression::Column("note".to_owned()),
                operator_class(
                    "gist_trgm_ops",
                    &[("siglen", "32"), ("Mode", "a b"), ("kind", "fast")],
                ),
                None,
                None,
                None,
            )],
        );
        let item = keyed_table(
            "item",
            vec![
                column("code", "text"),
                column("note", "text"),
                column("Extra", "text"),
            ],
            vec![],
            vec![
                index("item_note_idx", false, "btree", vec![on("note")]),
                covering,
                index(
                    "item_lower_idx",
                    false,
                    "btree",
                    vec![
                        index_column(
                            ColumnOrExpression::Expression("lower(code)".to_owned()),
                            None,
                            Some(SortOrder::Asc),
                            Some(NullsOrder::Last),
                            None,
                        ),
                        index_column(
                            ColumnOrExpression::Expression("(note || code)".to_owned()),
                            None,
                            None,
                            None,
                            None,
                        ),
                    ],
                ),
                trigram,
                index("item_hash_idx", false, "hash", vec![on("Extra")]),
            ],
        );
        let script = script(&[schema("app", None, vec![item])]);
        let indexes: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("INDEX"))
            .collect();
        insta::assert_snapshot!(indexes.join("\n"), @r#"
        CREATE INDEX item_note_idx ON app.item USING btree (note);
        CREATE UNIQUE INDEX item_code_idx ON app.item USING btree (code COLLATE "C" text_pattern_ops DESC) INCLUDE (note, "Extra") NULLS NOT DISTINCT WHERE note IS NOT NULL AND code <> ''::text;
        CREATE INDEX item_lower_idx ON app.item USING btree ((lower(code)), ((note || code)));
        CREATE INDEX "Item Trgm" ON app.item USING gist (note gist_trgm_ops ("Mode"='a b', kind=fast, siglen='32'));
        CREATE INDEX item_hash_idx ON app.item USING hash ("Extra");
        "#);
    }

    /// `DESC` exactly when descending; `NULLS FIRST` or `NULLS LAST` only
    /// where it differs from the direction's default, `NULLS FIRST` for
    /// `DESC` and `NULLS LAST` otherwise, as `pg_get_indexdef` writes it.
    #[test]
    fn an_index_column_states_its_direction_and_only_a_non_default_nulls_order() {
        let orders = [
            (None, None),
            (None, Some(NullsOrder::First)),
            (None, Some(NullsOrder::Last)),
            (Some(SortOrder::Asc), None),
            (Some(SortOrder::Asc), Some(NullsOrder::First)),
            (Some(SortOrder::Asc), Some(NullsOrder::Last)),
            (Some(SortOrder::Desc), None),
            (Some(SortOrder::Desc), Some(NullsOrder::First)),
            (Some(SortOrder::Desc), Some(NullsOrder::Last)),
        ];
        let columns = orders
            .into_iter()
            .map(|(sort, nulls)| {
                IndexColumn::new(
                    ColumnOrExpression::Column("v".to_owned()),
                    None,
                    sort,
                    nulls,
                    None,
                )
            })
            .collect();
        let item = keyed_table(
            "item",
            vec![column("v", "integer")],
            vec![],
            vec![index("item_v_idx", false, "btree", columns)],
        );
        let script = script(&[schema("app", None, vec![item])]);
        let indexes: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("INDEX"))
            .collect();
        insta::assert_snapshot!(indexes.join("\n"), @"CREATE INDEX item_v_idx ON app.item USING btree (v, v NULLS FIRST, v, v, v NULLS FIRST, v, v DESC, v DESC, v DESC NULLS LAST);");
    }

    #[test]
    fn an_index_of_a_materialized_view_is_created_on_it() {
        let totals = MaterializedView::new(
            id("mv_totals"),
            name("Totals"),
            vec![],
            Definition::new("SELECT 1 AS id").unwrap(),
            vec![],
            true,
            vec![index("totals_id_idx", true, "btree", vec![on("id")])],
            None,
        );
        let schemas = [SchemaModel::new(
            id("sch_app"),
            name("app"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![totals],
            vec![],
            vec![],
        )];
        let script = script(&schemas);
        let indexes: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("INDEX"))
            .collect();
        insta::assert_snapshot!(indexes.join("\n"), @r#"CREATE UNIQUE INDEX totals_id_idx ON app."Totals" USING btree (id);"#);
    }

    #[test]
    fn a_key_and_an_index_added_to_an_existing_table_are_created_alone() {
        let columns = || vec![column("id", "integer"), column("code", "text")];
        let base = [schema(
            "app",
            None,
            vec![keyed_table("item", columns(), vec![], vec![])],
        )];
        let target = [schema(
            "app",
            None,
            vec![keyed_table(
                "item",
                columns(),
                vec![constraint(
                    "item_code_check",
                    check("code <> ''", false, false),
                )],
                vec![index("item_code_idx", false, "btree", vec![on("code")])],
            )],
        )];
        insta::assert_snapshot!(script_between(&base, &target), @r"
        ALTER TABLE app.item ADD CONSTRAINT item_code_check CHECK (code <> '');
        CREATE INDEX item_code_idx ON app.item USING btree (code);
        ");
    }

    #[test]
    fn alters_and_drops_emit_nothing_until_their_forms_land() {
        let base = [
            schema(
                "app",
                None,
                vec![table("item", vec![column("id", "integer")])],
            ),
            schema("gone", None, vec![table("old", vec![column("x", "text")])]),
        ];
        let target = [schema(
            "app",
            Some("now commented"),
            vec![table("item", vec![column("id", "bigint")])],
        )];
        let changes = diff(&base, &[], &target, &[]);
        assert!(changes.changes().iter().any(|c| c.op() == ChangeOp::Alter));
        assert!(changes.changes().iter().any(|c| c.op() == ChangeOp::Drop));
        assert_eq!(script_between(&base, &target), "");
    }

    #[test]
    fn a_change_the_target_does_not_hold_emits_nothing() {
        let item = keyed_table(
            "item",
            vec![],
            vec![constraint("item_pkey", check("true", false, false))],
            vec![index("item_idx", false, "btree", vec![on("x")])],
        );
        let target = [schema("app", None, vec![item])];
        let missing = |identity| Change::new(identity, ChangeOp::Create);
        let changes = ChangeSet::new(vec![
            missing(EntityIdentity::for_schema(id("sch_other"), name("other"))),
            missing(
                EntityIdentity::new(id("tbl_x"), name("app"), name("absent"), EntityKind::Table)
                    .unwrap(),
            ),
            missing(
                EntityIdentity::new(id("tbl_y"), name("other"), name("item"), EntityKind::Table)
                    .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("col_z"),
                    name("app"),
                    name("item"),
                    name("absent"),
                    EntityKind::Column,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("col_w"),
                    name("app"),
                    name("absent"),
                    name("id"),
                    EntityKind::Column,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("con_a"),
                    name("app"),
                    name("item"),
                    name("absent"),
                    EntityKind::Constraint,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("con_b"),
                    name("app"),
                    name("absent"),
                    name("item_pkey"),
                    EntityKind::Constraint,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("idx_a"),
                    name("app"),
                    name("item"),
                    name("absent"),
                    EntityKind::Index,
                )
                .unwrap(),
            ),
            missing(
                EntityIdentity::with_parent_table(
                    id("idx_b"),
                    name("app"),
                    name("absent"),
                    name("item_idx"),
                    EntityKind::Index,
                )
                .unwrap(),
            ),
        ]);
        assert_eq!(emit(&changes, &target), "");
    }

    /// Deterministic worlds of schemas, tables, and columns whose every
    /// spelling the generator draws from hand-written tables: each script
    /// must equal the statements the generator assembles from them.
    mod driven_range {
        use super::*;
        use proptest::prelude::RngCore;
        use proptest::test_runner::{RngAlgorithm, TestRng};

        const CASES: usize = 2000;

        /// (stored name, spelling in DDL).
        const NAMES: [(&str, &str); 10] = [
            ("hr", "hr"),
            ("sales_2", "sales_2"),
            ("_x", "_x"),
            ("Sales", "\"Sales\""),
            ("user", "\"user\""),
            ("between", "\"between\""),
            ("a\"b", "\"a\"\"b\""),
            ("two words", "\"two words\""),
            ("cost$", "\"cost$\""),
            ("9lives", "\"9lives\""),
        ];
        /// (stored comment, literal in DDL).
        const COMMENTS: [Option<(&str, &str)>; 5] = [
            None,
            Some(("plain", "'plain'")),
            Some(("it's", "'it''s'")),
            Some((r"C:\dir", r"E'C:\\dir'")),
            Some((r"it's \n", r"E'it''s \\n'")),
        ];
        const TYPES: [&str; 6] = [
            "integer",
            "text",
            "character varying(20)",
            "numeric(12,2)",
            "text[]",
            "timestamp with time zone",
        ];
        /// (stored collation, clause in DDL).
        const COLLATIONS: [Option<(&str, &str)>; 4] = [
            None,
            Some(("C", " COLLATE \"C\"")),
            Some(("ucs_basic", " COLLATE ucs_basic")),
            Some(("en_US.utf8", " COLLATE \"en_US.utf8\"")),
        ];
        const EXPRESSIONS: [&str; 3] = ["0", "true AND false", "'a'::text"];
        /// Identity column types, each with its sequence's default bounds.
        const IDENTITY_TYPES: [(&str, i64); 3] = [
            ("smallint", 32_767),
            ("integer", 2_147_483_647),
            ("bigint", i64::MAX),
        ];
        /// (stored name, spelling in DDL) of constraints and indexes,
        /// drawn distinct within a schema, where indexes and keys share
        /// `pg_class` with each other but never with [`NAMES`].
        const MEMBER_NAMES: [(&str, &str); 16] = [
            ("k_a", "k_a"),
            ("K b", "\"K b\""),
            ("primary", "\"primary\""),
            ("idx$", "\"idx$\""),
            ("_i1", "_i1"),
            ("2nd", "\"2nd\""),
            ("q\"t", "\"q\"\"t\""),
            ("ck", "ck"),
            ("fk_x", "fk_x"),
            ("Ux", "\"Ux\""),
            ("check", "\"check\""),
            ("ix_y", "ix_y"),
            ("uq", "uq"),
            ("ex", "ex"),
            ("only", "\"only\""),
            ("m.n", "\"m.n\""),
        ];
        const DEFERRABILITIES: [(Deferrability, &str); 3] = [
            (Deferrability::NotDeferrable, ""),
            (
                Deferrability::Deferrable {
                    initially_deferred: false,
                },
                " DEFERRABLE",
            ),
            (
                Deferrability::Deferrable {
                    initially_deferred: true,
                },
                " DEFERRABLE INITIALLY DEFERRED",
            ),
        ];
        const MATCH_TYPES: [(MatchType, &str); 3] = [
            (MatchType::Simple, ""),
            (MatchType::Full, " MATCH FULL"),
            (MatchType::Partial, " MATCH PARTIAL"),
        ];
        /// (action, its spelling after `ON UPDATE` or `ON DELETE`; empty
        /// for the default).
        const ACTIONS: [(ReferentialAction, &str); 5] = [
            (ReferentialAction::NoAction, ""),
            (ReferentialAction::Restrict, "RESTRICT"),
            (ReferentialAction::Cascade, "CASCADE"),
            (ReferentialAction::SetNull, "SET NULL"),
            (ReferentialAction::SetDefault, "SET DEFAULT"),
        ];
        /// (stored qualified name, spelling in DDL) of tables the model
        /// does not hold.
        const EXTERNAL_TABLES: [(&str, &str); 3] = [
            ("ext.t", "ext.t"),
            ("Ext.Some Table", "\"Ext\".\"Some Table\""),
            ("x.y.z", "x.\"y.z\""),
        ];
        const CHECKS: [&str; 3] = ["qty > 0", "(a <> b)", "x IS NOT NULL AND y"];
        const PREDICATES: [&str; 2] = ["note IS NOT NULL", "(a > 0)"];
        const METHODS: [&str; 4] = ["btree", "hash", "gist", "gin"];
        const OPERATORS: [&str; 3] = ["=", "&&", "<>"];
        /// (stored expression, spelling as a key element).
        const EXPRESSION_TARGETS: [(&str, &str); 2] =
            [("lower(code)", "(lower(code))"), ("(a + b)", "((a + b))")];
        /// (operator class and its parameters, spelling after the target
        /// and collation).
        type ClassSpelling = (
            Option<(&'static str, &'static [(&'static str, &'static str)])>,
            &'static str,
        );
        const CLASSES: [ClassSpelling; 6] = [
            (None, ""),
            (Some(("text_pattern_ops", &[])), " text_pattern_ops"),
            (
                Some(("gist_trgm_ops", &[("siglen", "32")])),
                " gist_trgm_ops (siglen='32')",
            ),
            (
                Some(("My Ops", &[("kind", "fast"), ("Mode", "a b")])),
                " \"My Ops\" (\"Mode\"='a b', kind=fast)",
            ),
            (Some(("ops", &[("x", "it's")])), " ops (x='it''s')"),
            (Some(("ops", &[("p", r"C:\d")])), r" ops (p=E'C:\\d')"),
        ];
        /// (direction, nulls order, their spelling).
        const ORDERS: [(Option<SortOrder>, Option<NullsOrder>, &str); 9] = [
            (None, None, ""),
            (None, Some(NullsOrder::First), " NULLS FIRST"),
            (None, Some(NullsOrder::Last), ""),
            (Some(SortOrder::Asc), None, ""),
            (
                Some(SortOrder::Asc),
                Some(NullsOrder::First),
                " NULLS FIRST",
            ),
            (Some(SortOrder::Asc), Some(NullsOrder::Last), ""),
            (Some(SortOrder::Desc), None, " DESC"),
            (Some(SortOrder::Desc), Some(NullsOrder::First), " DESC"),
            (
                Some(SortOrder::Desc),
                Some(NullsOrder::Last),
                " DESC NULLS LAST",
            ),
        ];

        struct Rng(TestRng);

        impl Rng {
            fn below(&mut self, bound: usize) -> usize {
                (self.0.next_u64() % bound as u64) as usize
            }

            fn chance(&mut self, percent: u64) -> bool {
                self.0.next_u64() % 100 < percent
            }

            fn pick<T: Copy>(&mut self, from: &[T]) -> T {
                from[self.below(from.len())]
            }

            /// `count` distinct indexes into [`NAMES`], in drawn order.
            fn names(&mut self, count: usize) -> Vec<usize> {
                let indexes: Vec<usize> = (0..NAMES.len()).collect();
                self.subset(&indexes, count)
            }

            /// Up to `count` distinct items of `from`, in drawn order.
            fn subset<T: Copy>(&mut self, from: &[T], count: usize) -> Vec<T> {
                let mut drawn = from.to_vec();
                for last in (1..drawn.len()).rev() {
                    drawn.swap(last, self.below(last + 1));
                }
                drawn.truncate(count);
                drawn
            }

            /// At least `least` and fewer than `least + spread` distinct
            /// items of `from`, as many as it holds.
            fn draw<T: Copy>(&mut self, from: &[T], least: usize, spread: usize) -> Vec<T> {
                let count = least + self.below(spread);
                self.subset(from, count)
            }
        }

        /// (stored name, spelling in DDL).
        type Named = (&'static str, &'static str);

        /// A table a foreign key may reference: its stored qualified
        /// name, its spelling, and its primary key's columns.
        struct KeyTarget {
            qualified_name: String,
            spelled: String,
            key: Vec<Named>,
        }

        fn spelled_list(names: &[Named]) -> String {
            names
                .iter()
                .map(|(_, spelled)| *spelled)
                .collect::<Vec<_>>()
                .join(", ")
        }

        fn stored_list(names: &[Named]) -> Vec<String> {
            names
                .iter()
                .map(|(stored, _)| (*stored).to_owned())
                .collect()
        }

        fn include_spelled(include: &[Named]) -> String {
            if include.is_empty() {
                String::new()
            } else {
                format!(" INCLUDE ({})", spelled_list(include))
            }
        }

        /// One key element of an index or exclusion: its parts and its
        /// spelling.
        struct GeneratedElement {
            target: ColumnOrExpression,
            class: Option<OperatorClass>,
            sort: Option<SortOrder>,
            nulls: Option<NullsOrder>,
            collation: Option<String>,
            spelled: String,
        }

        fn generate_element(
            rng: &mut Rng,
            columns: &[Named],
            counts: &mut Counts,
        ) -> GeneratedElement {
            let (target, target_spelled) = if columns.is_empty() || rng.chance(30) {
                let (stored, spelled) = rng.pick(&EXPRESSION_TARGETS);
                (ColumnOrExpression::Expression(stored.to_owned()), spelled)
            } else {
                let (stored, spelled) = rng.pick(columns);
                (ColumnOrExpression::Column(stored.to_owned()), spelled)
            };
            let collation = rng.pick(&COLLATIONS);
            let (class, class_spelled) = rng.pick(&CLASSES);
            let (sort, nulls, order_spelled) = rng.pick(&ORDERS);
            counts.elements += 1;
            GeneratedElement {
                target,
                class: class.map(|(class_name, parameters)| {
                    OperatorClass::new(
                        class_name,
                        parameters
                            .iter()
                            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                            .collect(),
                    )
                }),
                sort,
                nulls,
                collation: collation.map(|(stored, _)| stored.to_owned()),
                spelled: format!(
                    "{target_spelled}{}{class_spelled}{order_spelled}",
                    collation.map_or("", |(_, clause)| clause)
                ),
            }
        }

        /// The constraints of a table whose columns are `columns`, named
        /// from `pool`, referencing the tables of `keys`.
        fn generate_constraints(
            rng: &mut Rng,
            table: &str,
            columns: &[Named],
            pool: &mut Vec<Named>,
            keys: &[KeyTarget],
            counts: &mut Counts,
        ) -> (Vec<Generated<Constraint>>, Vec<Named>) {
            let mut constraints = Vec::new();
            let mut primary_key = Vec::new();
            // Adds the constraint while `pool` lasts, counting it in
            // `count`; whether it was added.
            let mut add =
                |rng: &mut Rng, kind: ConstraintKind, definition: String, count: &mut usize| {
                    let Some((stored, spelled)) = pool.pop() else {
                        return false;
                    };
                    *count += 1;
                    constraints.push(Generated {
                        entity: Constraint::new(
                            id(&format!("con_{table}_{stored}")),
                            name(stored),
                            kind,
                        ),
                        statements: vec![format!(
                            "ALTER TABLE {table} ADD CONSTRAINT {spelled} {definition};\n"
                        )],
                        in_base: rng.chance(30),
                    });
                    true
                };
            if !columns.is_empty() && rng.chance(50) {
                let key = rng.draw(columns, 1, 2);
                let include = rng.draw(columns, 0, 2);
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let definition = format!(
                    "PRIMARY KEY ({}){}{deferrable}",
                    spelled_list(&key),
                    include_spelled(&include)
                );
                let kind = ConstraintKind::PrimaryKey {
                    columns: stored_list(&key),
                    include: stored_list(&include),
                    deferrability,
                };
                if add(rng, kind, definition, &mut counts.primary_keys) {
                    primary_key = key;
                }
            }
            if !columns.is_empty() && rng.chance(40) {
                let key = rng.draw(columns, 1, 2);
                let include = rng.draw(columns, 0, 2);
                let nulls_not_distinct = rng.chance(40);
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let definition = format!(
                    "UNIQUE {}({}){}{deferrable}",
                    if nulls_not_distinct {
                        "NULLS NOT DISTINCT "
                    } else {
                        ""
                    },
                    spelled_list(&key),
                    include_spelled(&include)
                );
                let kind = ConstraintKind::Unique {
                    columns: stored_list(&key),
                    include: stored_list(&include),
                    nulls_not_distinct,
                    deferrability,
                };
                add(rng, kind, definition, &mut counts.uniques);
            }
            for _ in 0..rng.below(3) {
                let modeled = !keys.is_empty() && rng.chance(70);
                let (referenced_name, referenced_spelled, key) = if modeled {
                    let target = &keys[rng.below(keys.len())];
                    (
                        target.qualified_name.clone(),
                        target.spelled.clone(),
                        target.key.clone(),
                    )
                } else {
                    let (stored, spelled) = rng.pick(&EXTERNAL_TABLES);
                    (stored.to_owned(), spelled.to_owned(), vec![("id", "id")])
                };
                if columns.len() < key.len() {
                    continue;
                }
                let local = rng.subset(columns, key.len());
                let (on_update, update_spelled) = rng.pick(&ACTIONS);
                let (deleting, delete_spelled) = rng.pick(&ACTIONS);
                let set = (matches!(
                    deleting,
                    ReferentialAction::SetNull | ReferentialAction::SetDefault
                ) && rng.chance(50))
                .then(|| rng.draw(&local, 1, local.len()));
                let on_delete = match deleting {
                    ReferentialAction::NoAction => DeleteAction::NoAction,
                    ReferentialAction::Restrict => DeleteAction::Restrict,
                    ReferentialAction::Cascade => DeleteAction::Cascade,
                    ReferentialAction::SetNull => DeleteAction::SetNull {
                        columns: set.as_deref().map(stored_list),
                    },
                    ReferentialAction::SetDefault => DeleteAction::SetDefault {
                        columns: set.as_deref().map(stored_list),
                    },
                };
                let (match_type, match_spelled) = rng.pick(&MATCH_TYPES);
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let not_valid = rng.chance(30);
                let mut definition = format!(
                    "FOREIGN KEY ({}) REFERENCES {referenced_spelled}({}){match_spelled}",
                    spelled_list(&local),
                    spelled_list(&key)
                );
                if !update_spelled.is_empty() {
                    definition.push_str(&format!(" ON UPDATE {update_spelled}"));
                }
                if !delete_spelled.is_empty() {
                    definition.push_str(&format!(" ON DELETE {delete_spelled}"));
                }
                if let Some(set) = &set {
                    definition.push_str(&format!(" ({})", spelled_list(set)));
                }
                definition.push_str(deferrable);
                if not_valid {
                    definition.push_str(" NOT VALID");
                }
                let kind = ConstraintKind::ForeignKey {
                    columns: stored_list(&local),
                    referenced_table: Reference::new(referenced_name, rng.chance(50)).unwrap(),
                    referenced_columns: stored_list(&key),
                    on_delete,
                    on_update,
                    match_type,
                    deferrability,
                    not_valid,
                };
                let has_set = set.is_some();
                if add(rng, kind, definition, &mut counts.foreign_keys) {
                    if modeled {
                        counts.modeled_references += 1;
                    } else {
                        counts.external_references += 1;
                    }
                    counts.set_columns += usize::from(has_set);
                }
            }
            for _ in 0..rng.below(3) {
                let expression = rng.pick(&CHECKS);
                let not_valid = rng.chance(40);
                let no_inherit = rng.chance(40);
                let definition = format!(
                    "CHECK ({expression}){}{}",
                    if no_inherit { " NO INHERIT" } else { "" },
                    if not_valid { " NOT VALID" } else { "" }
                );
                let kind = ConstraintKind::Check(
                    CheckConstraintDetails::new(expression, not_valid, no_inherit).unwrap(),
                );
                add(rng, kind, definition, &mut counts.checks);
            }
            if rng.chance(30) {
                let using = rng.pick(&["gist", "btree"]);
                let mut parts = Vec::new();
                let mut elements = Vec::new();
                for _ in 0..1 + rng.below(2) {
                    let element = generate_element(rng, columns, counts);
                    let operator = rng.pick(&OPERATORS);
                    parts.push(format!("{} WITH {operator}", element.spelled));
                    elements.push(ExclusionElement::new(
                        element.target,
                        element.class,
                        element.sort,
                        element.nulls,
                        element.collation,
                        operator,
                    ));
                }
                let include = rng.draw(columns, 0, 2);
                let predicate = rng.chance(50).then(|| rng.pick(&PREDICATES));
                let (deferrability, deferrable) = rng.pick(&DEFERRABILITIES);
                let definition = format!(
                    "EXCLUDE USING {using} ({}){}{}{deferrable}",
                    parts.join(", "),
                    include_spelled(&include),
                    predicate.map_or(String::new(), |p| format!(" WHERE ({p})"))
                );
                let kind = ConstraintKind::Exclusion {
                    using: AccessMethod::new(using).unwrap(),
                    elements,
                    predicate: predicate.map(str::to_owned),
                    include: stored_list(&include),
                    deferrability,
                };
                add(rng, kind, definition, &mut counts.exclusions);
            }
            (constraints, primary_key)
        }

        /// The indexes of a table whose columns are `columns`, named from
        /// `pool`.
        fn generate_indexes(
            rng: &mut Rng,
            table: &str,
            columns: &[Named],
            pool: &mut Vec<Named>,
            counts: &mut Counts,
        ) -> Vec<Generated<Index>> {
            let mut indexes = Vec::new();
            for _ in 0..rng.below(3) {
                let Some((stored, spelled)) = pool.pop() else {
                    break;
                };
                let unique = rng.chance(40);
                let method = rng.pick(&METHODS);
                let elements: Vec<GeneratedElement> = (0..1 + rng.below(3))
                    .map(|_| generate_element(rng, columns, counts))
                    .collect();
                let include = rng.draw(columns, 0, 3);
                let nulls_not_distinct = rng.chance(30);
                let predicate = rng.chance(40).then(|| rng.pick(&PREDICATES));
                let spelled_elements: Vec<&str> =
                    elements.iter().map(|e| e.spelled.as_str()).collect();
                let statement = format!(
                    "CREATE {}INDEX {spelled} ON {table} USING {method} ({}){}{}{};\n",
                    if unique { "UNIQUE " } else { "" },
                    spelled_elements.join(", "),
                    include_spelled(&include),
                    if nulls_not_distinct {
                        " NULLS NOT DISTINCT"
                    } else {
                        ""
                    },
                    predicate.map_or(String::new(), |p| format!(" WHERE {p}"))
                );
                let columns = elements
                    .into_iter()
                    .map(|e| IndexColumn::new(e.target, e.class, e.sort, e.nulls, e.collation))
                    .collect();
                counts.indexes += 1;
                indexes.push(Generated {
                    entity: Index::new(
                        id(&format!("idx_{table}_{stored}")),
                        name(stored),
                        unique,
                        AccessMethod::new(method).unwrap(),
                        columns,
                        stored_list(&include),
                        nulls_not_distinct,
                        predicate.map(str::to_owned),
                    ),
                    statements: vec![statement],
                    in_base: rng.chance(30),
                });
            }
            indexes
        }

        /// One generated entity: what the model holds, the statements its
        /// create emits, and whether the base model holds it already.
        struct Generated<T> {
            entity: T,
            statements: Vec<String>,
            in_base: bool,
        }

        struct GeneratedTable {
            table: Generated<Table>,
            columns: Vec<Generated<Column>>,
            constraints: Vec<Generated<Constraint>>,
            indexes: Vec<Generated<Index>>,
        }

        struct GeneratedSchema {
            schema: Generated<SchemaModel>,
            tables: Vec<GeneratedTable>,
        }

        #[derive(Default)]
        struct Counts {
            schemas: usize,
            tables: usize,
            columns: usize,
            statements: usize,
            in_base: usize,
            identities_with_options: usize,
            identities_without_options: usize,
            primary_keys: usize,
            uniques: usize,
            foreign_keys: usize,
            modeled_references: usize,
            external_references: usize,
            set_columns: usize,
            checks: usize,
            exclusions: usize,
            indexes: usize,
            elements: usize,
        }

        fn comment(rng: &mut Rng) -> Option<(&'static str, &'static str)> {
            rng.pick(&COMMENTS)
        }

        fn comment_statement(
            object: &str,
            comment: Option<(&str, &str)>,
            statements: &mut Vec<String>,
        ) {
            if let Some((_, literal)) = comment {
                statements.push(format!("COMMENT ON {object} IS {literal};\n"));
            }
        }

        fn generate_column(
            rng: &mut Rng,
            index: usize,
            table: &str,
            position: usize,
            counts: &mut Counts,
        ) -> Generated<Column> {
            let (stored, spelled) = NAMES[index];
            let collation = rng.pick(&COLLATIONS);
            let not_null = rng.chance(40);
            let comment = comment(rng);
            let mut type_name = rng.pick(&TYPES);
            let (rule, clause) = match rng.below(4) {
                0 => (ColumnGenerationRule::None, String::new()),
                1 => {
                    let expression = rng.pick(&EXPRESSIONS);
                    (
                        ColumnGenerationRule::DefaultExpression(expression.to_owned()),
                        format!(" DEFAULT ({expression})"),
                    )
                }
                2 => {
                    let expression = rng.pick(&EXPRESSIONS);
                    (
                        ColumnGenerationRule::GeneratedExpression(expression.to_owned()),
                        format!(" GENERATED ALWAYS AS ({expression}) STORED"),
                    )
                }
                _ => {
                    let (column_type, max) = rng.pick(&IDENTITY_TYPES);
                    type_name = column_type;
                    let same_type = rng.chance(80);
                    let (sequence_type, max) = if same_type {
                        (column_type, max)
                    } else {
                        ("bigint", i64::MAX)
                    };
                    let start = 1 + rng.below(100) as i64;
                    let increment = 1 + rng.below(5) as i64;
                    let cache = 1 + rng.below(20) as i64;
                    let cycle = rng.chance(30);
                    let always = rng.chance(50);
                    let sequence = IdentitySequence::new(
                        data_type(sequence_type),
                        rng.chance(20),
                        start,
                        increment,
                        1,
                        max,
                        cache,
                        cycle,
                    );
                    let mode = if always {
                        IdentityGeneration::Always
                    } else {
                        IdentityGeneration::ByDefault
                    };
                    let options = if sequence_type == column_type {
                        counts.identities_with_options += 1;
                        format!(
                            " (START WITH {start} INCREMENT BY {increment} MINVALUE 1 MAXVALUE {max} CACHE {cache} {})",
                            if cycle { "CYCLE" } else { "NO CYCLE" }
                        )
                    } else {
                        counts.identities_without_options += 1;
                        String::new()
                    };
                    let mode_text = if always { "ALWAYS" } else { "BY DEFAULT" };
                    (
                        ColumnGenerationRule::Identity(mode, sequence),
                        format!(" GENERATED {mode_text} AS IDENTITY{options}"),
                    )
                }
            };
            let column = Column::new(
                id(&format!("col_{table}_{position}")),
                name(stored),
                data_type(type_name),
                collation.map(|(stored, _)| stored.to_owned()),
                not_null,
                rule,
                comment.map(|(stored, _)| stored.to_owned()),
            );
            let collate = collation.map_or("", |(_, clause)| clause);
            let null = if not_null { " NOT NULL" } else { "" };
            let mut statements = vec![format!(
                "ALTER TABLE {table} ADD COLUMN {spelled} {type_name}{collate}{null}{clause};\n"
            )];
            comment_statement(
                &format!("COLUMN {table}.{spelled}"),
                comment,
                &mut statements,
            );
            Generated {
                entity: column,
                statements,
                in_base: rng.chance(30),
            }
        }

        /// A table of `schema`, its constraints and indexes named from
        /// `pool`; a table given a primary key joins `keys`, the tables
        /// later foreign keys may reference.
        fn generate_table(
            rng: &mut Rng,
            index: usize,
            schema: Named,
            pool: &mut Vec<Named>,
            keys: &mut Vec<KeyTarget>,
            counts: &mut Counts,
        ) -> GeneratedTable {
            let (stored, spelled) = NAMES[index];
            let qualified = format!("{}.{spelled}", schema.1);
            let unlogged = rng.chance(20);
            let enabled = rng.chance(30);
            let forced = rng.chance(20);
            let comment = comment(rng);
            let column_count = rng.below(5);
            let column_names = rng.names(column_count);
            let columns: Vec<Generated<Column>> = column_names
                .iter()
                .enumerate()
                .map(|(position, &column)| {
                    generate_column(rng, column, &qualified, position, counts)
                })
                .collect();
            let column_names: Vec<Named> = column_names.iter().map(|&i| NAMES[i]).collect();
            let (constraints, primary_key) =
                generate_constraints(rng, &qualified, &column_names, pool, keys, counts);
            let indexes = generate_indexes(rng, &qualified, &column_names, pool, counts);
            if !primary_key.is_empty() {
                keys.push(KeyTarget {
                    qualified_name: format!("{}.{stored}", schema.0),
                    spelled: qualified.clone(),
                    key: primary_key,
                });
            }
            let table = Table::new(
                id(&format!("tbl_{qualified}")),
                name(stored),
                comment.map(|(stored, _)| stored.to_owned()),
                unlogged,
                columns.iter().map(|c| c.entity.clone()).collect(),
                constraints.iter().map(|c| c.entity.clone()).collect(),
                indexes.iter().map(|i| i.entity.clone()).collect(),
                vec![],
                RowSecurity::new(enabled, forced),
                vec![],
                None,
                None,
            );
            let persistence = if unlogged { "UNLOGGED " } else { "" };
            let mut statements = vec![format!("CREATE {persistence}TABLE {qualified} ();\n")];
            comment_statement(&format!("TABLE {qualified}"), comment, &mut statements);
            if enabled {
                statements.push(format!(
                    "ALTER TABLE {qualified} ENABLE ROW LEVEL SECURITY;\n"
                ));
            }
            if forced {
                statements.push(format!(
                    "ALTER TABLE {qualified} FORCE ROW LEVEL SECURITY;\n"
                ));
            }
            GeneratedTable {
                table: Generated {
                    entity: table,
                    statements,
                    in_base: rng.chance(50),
                },
                columns,
                constraints,
                indexes,
            }
        }

        fn generate(rng: &mut Rng, counts: &mut Counts) -> Vec<GeneratedSchema> {
            let schema_count = 1 + rng.below(3);
            let mut keys = Vec::new();
            rng.names(schema_count)
                .into_iter()
                .map(|index| {
                    let (stored, spelled) = NAMES[index];
                    let comment = comment(rng);
                    let table_count = rng.below(4);
                    let mut pool = rng.subset(&MEMBER_NAMES, MEMBER_NAMES.len());
                    let tables: Vec<GeneratedTable> = rng
                        .names(table_count)
                        .into_iter()
                        .map(|table| {
                            generate_table(rng, table, NAMES[index], &mut pool, &mut keys, counts)
                        })
                        .collect();
                    let schema = SchemaModel::new(
                        id(&format!("sch_{index}")),
                        name(stored),
                        comment.map(|(stored, _)| stored.to_owned()),
                        vec![],
                        vec![],
                        vec![],
                        vec![],
                        tables.iter().map(|t| t.table.entity.clone()).collect(),
                        vec![],
                        vec![],
                        vec![],
                        vec![],
                    );
                    let mut statements = vec![format!("CREATE SCHEMA IF NOT EXISTS {spelled};\n")];
                    comment_statement(&format!("SCHEMA {spelled}"), comment, &mut statements);
                    GeneratedSchema {
                        schema: Generated {
                            entity: schema,
                            statements,
                            in_base: rng.chance(50),
                        },
                        tables,
                    }
                })
                .collect()
        }

        /// The base model: every schema, table, column, constraint, and
        /// index it holds, each only inside a held owner; a held table
        /// keeps the target's attributes, so it differs only by the
        /// members it lacks.
        fn base_model(world: &[GeneratedSchema]) -> Vec<SchemaModel> {
            world
                .iter()
                .filter(|schema| schema.schema.in_base)
                .map(|schema| {
                    let target = &schema.schema.entity;
                    let tables = schema
                        .tables
                        .iter()
                        .filter(|table| table.table.in_base)
                        .map(|table| {
                            let t = &table.table.entity;
                            fn held<T: Clone>(members: &[Generated<T>]) -> Vec<T> {
                                members
                                    .iter()
                                    .filter(|member| member.in_base)
                                    .map(|member| member.entity.clone())
                                    .collect()
                            }
                            Table::new(
                                t.id().clone(),
                                t.name().clone(),
                                t.comment().map(str::to_owned),
                                t.unlogged(),
                                held(&table.columns),
                                held(&table.constraints),
                                held(&table.indexes),
                                vec![],
                                t.row_security(),
                                vec![],
                                None,
                                None,
                            )
                        })
                        .collect();
                    SchemaModel::new(
                        target.id().clone(),
                        target.name().clone(),
                        target.comment().map(str::to_owned),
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
                })
                .collect()
        }

        /// The generator's script: every entity's statements in model
        /// order, an owner's before its members'; with `from_base`, only
        /// those of the entities [`base_model`] lacks.
        fn expected(world: &[GeneratedSchema], from_base: bool, counts: &mut Counts) -> String {
            let mut script = String::new();
            let mut take = |statements: &[String], held: bool| {
                if !held {
                    counts.statements += statements.len();
                    script.extend(statements.iter().cloned());
                }
            };
            for schema in world {
                let schema_held = from_base && schema.schema.in_base;
                take(&schema.schema.statements, schema_held);
                for table in &schema.tables {
                    let table_held = schema_held && table.table.in_base;
                    take(&table.table.statements, table_held);
                    for column in &table.columns {
                        take(&column.statements, table_held && column.in_base);
                    }
                    for constraint in &table.constraints {
                        take(&constraint.statements, table_held && constraint.in_base);
                    }
                    for index in &table.indexes {
                        take(&index.statements, table_held && index.in_base);
                    }
                }
            }
            script
        }

        #[test]
        fn every_script_is_the_statements_the_generator_spelled() {
            let mut rng = Rng(TestRng::deterministic_rng(RngAlgorithm::ChaCha));
            let mut counts = Counts::default();
            for _ in 0..CASES {
                let world = generate(&mut rng, &mut counts);
                let target: Vec<SchemaModel> =
                    world.iter().map(|s| s.schema.entity.clone()).collect();
                for schema in &world {
                    counts.schemas += 1;
                    counts.in_base += usize::from(schema.schema.in_base);
                    for table in &schema.tables {
                        counts.tables += 1;
                        counts.columns += table.columns.len();
                    }
                }
                let full = expected(&world, false, &mut counts);
                assert_eq!(script(&target), full);
                let base = base_model(&world);
                let partial = expected(&world, true, &mut counts);
                assert_eq!(script_between(&base, &target), partial);
            }
            println!(
                "cases {CASES}: {} schemas ({} held by the base), {} tables, {} columns, \
                 {} identities with options and {} without; {} primary keys, {} unique, \
                 {} foreign keys ({} to modeled tables, {} to external ones, {} with SET \
                 columns), {} checks, {} exclusions, {} indexes, {} key elements drawn; \
                 {} statements checked",
                counts.schemas,
                counts.in_base,
                counts.tables,
                counts.columns,
                counts.identities_with_options,
                counts.identities_without_options,
                counts.primary_keys,
                counts.uniques,
                counts.foreign_keys,
                counts.modeled_references,
                counts.external_references,
                counts.set_columns,
                counts.checks,
                counts.exclusions,
                counts.indexes,
                counts.elements,
                counts.statements,
            );
            assert!(counts.identities_with_options > 0 && counts.identities_without_options > 0);
            for count in [
                counts.primary_keys,
                counts.uniques,
                counts.modeled_references,
                counts.external_references,
                counts.set_columns,
                counts.checks,
                counts.exclusions,
                counts.indexes,
            ] {
                assert!(count > 0);
            }
        }
    }
}
