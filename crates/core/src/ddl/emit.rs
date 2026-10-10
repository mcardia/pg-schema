//! PostgreSQL 14+ DDL text for an ordered [`ChangeSet`]
//! (`specs/ddl-generation/tasks.md` task 10: the CREATE forms of schemas,
//! tables, and columns).

use super::change::{Change, ChangeOp, ChangeSet};
use crate::editing::{EntityKind, is_bare_identifier};
use crate::model::{Column, ColumnGenerationRule, IdentityGeneration, SchemaModel, Table};

/// The script of `changes`, the [`super::order`](fn@super::order)ed
/// change set from some base to `target_schemas`: each change's
/// statements in change order, each statement ended by `;` and a newline.
/// An empty change set is an empty script.
///
/// A change carries only an identity, so what it creates is read from
/// `target_schemas`, matched by name: a schema by its name, a table within
/// that schema, a column within that table. Precondition, as for
/// [`super::order`](fn@super::order): every change is one the diff of
/// these models produced; a change whose entity the target does not hold
/// emits nothing.
///
/// Rendered so far: the [`ChangeOp::Create`] of a schema, a table, and a
/// column. Every other change emits nothing yet: the other kinds' creates
/// and the deferred closings of views and sequences are tasks 11–13's, the
/// alter and drop forms task 14's, and the warnings for what a statement
/// cannot express task 16's.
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
///   collation, `NOT NULL`, and its generation rule, then its comment.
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
    let name = qualified(schema, table);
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
    let table_name = qualified(schema, table);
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

/// `COMMENT ON` an object for a set comment; nothing for none.
fn comment_on(object_kind: &str, object: &str, comment: Option<&str>) -> Option<String> {
    comment.map(|text| {
        format!(
            "COMMENT ON {object_kind} {object} IS {}",
            quote_literal(text)
        )
    })
}

/// `schema.table`, each identifier quoted as needed.
fn qualified(schema: &SchemaModel, table: &Table) -> String {
    format!(
        "{}.{}",
        quote_identifier(schema.name().as_str()),
        quote_identifier(table.name().as_str())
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
        Column, ColumnGenerationRule, DataType, EntityId, IdentityGeneration, IdentitySequence,
        ObjectName, RowSecurity, Table,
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
        let target = [schema("app", None, vec![table("item", vec![])])];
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
                let mut drawn: Vec<usize> = (0..NAMES.len()).collect();
                for last in (1..drawn.len()).rev() {
                    drawn.swap(last, self.below(last + 1));
                }
                drawn.truncate(count);
                drawn
            }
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

        fn generate_table(
            rng: &mut Rng,
            index: usize,
            schema: &str,
            counts: &mut Counts,
        ) -> GeneratedTable {
            let (stored, spelled) = NAMES[index];
            let qualified = format!("{schema}.{spelled}");
            let unlogged = rng.chance(20);
            let enabled = rng.chance(30);
            let forced = rng.chance(20);
            let comment = comment(rng);
            let column_count = rng.below(5);
            let columns: Vec<Generated<Column>> = rng
                .names(column_count)
                .into_iter()
                .enumerate()
                .map(|(position, column)| {
                    generate_column(rng, column, &qualified, position, counts)
                })
                .collect();
            let table = Table::new(
                id(&format!("tbl_{qualified}")),
                name(stored),
                comment.map(|(stored, _)| stored.to_owned()),
                unlogged,
                columns.iter().map(|c| c.entity.clone()).collect(),
                vec![],
                vec![],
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
            }
        }

        fn generate(rng: &mut Rng, counts: &mut Counts) -> Vec<GeneratedSchema> {
            let schema_count = 1 + rng.below(3);
            rng.names(schema_count)
                .into_iter()
                .map(|index| {
                    let (stored, spelled) = NAMES[index];
                    let comment = comment(rng);
                    let table_count = rng.below(4);
                    let tables: Vec<GeneratedTable> = rng
                        .names(table_count)
                        .into_iter()
                        .map(|table| generate_table(rng, table, spelled, counts))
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

        /// The base model: every schema, table, and column it holds, each
        /// only inside a held owner; a held table keeps the target's
        /// attributes, so it differs only by the columns it lacks.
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
                            let columns = table
                                .columns
                                .iter()
                                .filter(|column| column.in_base)
                                .map(|column| column.entity.clone())
                                .collect();
                            Table::new(
                                t.id().clone(),
                                t.name().clone(),
                                t.comment().map(str::to_owned),
                                t.unlogged(),
                                columns,
                                vec![],
                                vec![],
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
                 {} identities with options and {} without, {} statements checked",
                counts.schemas,
                counts.in_base,
                counts.tables,
                counts.columns,
                counts.identities_with_options,
                counts.identities_without_options,
                counts.statements,
            );
            assert!(counts.identities_with_options > 0 && counts.identities_without_options > 0);
        }
    }
}
