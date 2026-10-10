//! The ALTER and DROP forms of [`emit`] (`specs/ddl-generation/tasks.md`
//! task 14): each script is the diff of a base and a target model, ordered,
//! then emitted.

use super::*;

mod driven_range;

/// The members of a schema, all empty by default.
#[derive(Default)]
pub(super) struct Contents {
    pub(super) sequences: Vec<Sequence>,
    pub(super) enums: Vec<EnumType>,
    pub(super) domains: Vec<DomainType>,
    pub(super) composites: Vec<CompositeType>,
    pub(super) tables: Vec<Table>,
    pub(super) views: Vec<View>,
    pub(super) materialized_views: Vec<MaterializedView>,
    pub(super) functions: Vec<Function>,
    pub(super) procedures: Vec<Procedure>,
}

pub(super) fn schema_of(schema_name: &str, contents: Contents) -> SchemaModel {
    SchemaModel::new(
        id(&format!("sch_{schema_name}")),
        name(schema_name),
        None,
        contents.sequences,
        contents.enums,
        contents.domains,
        contents.composites,
        contents.tables,
        contents.views,
        contents.materialized_views,
        contents.functions,
        contents.procedures,
    )
}

pub(super) fn app(contents: Contents) -> Vec<SchemaModel> {
    vec![schema_of("app", contents)]
}

pub(super) fn tables(tables: Vec<Table>) -> Vec<SchemaModel> {
    app(Contents {
        tables,
        ..Contents::default()
    })
}

/// A table with the given id and name and every member list given.
pub(super) fn table_with(
    table_id: &str,
    table_name: &str,
    columns: Vec<Column>,
    constraints: Vec<Constraint>,
    indexes: Vec<Index>,
    triggers: Vec<Trigger>,
    policies: Vec<RlsPolicy>,
) -> Table {
    Table::new(
        id(table_id),
        name(table_name),
        None,
        false,
        columns,
        constraints,
        indexes,
        triggers,
        RowSecurity::new(false, false),
        policies,
        None,
        None,
    )
}

fn renamed_column(column_id: &str, column_name: &str, type_name: &str) -> Column {
    Column::new(
        id(column_id),
        name(column_name),
        data_type(type_name),
        None,
        false,
        ColumnGenerationRule::None,
        None,
    )
}

pub(super) fn full_column(
    column_name: &str,
    type_name: &str,
    collation: Option<&str>,
    not_null: bool,
    rule: ColumnGenerationRule,
    comment: Option<&str>,
) -> Column {
    Column::new(
        id(&format!("col_{column_name}")),
        name(column_name),
        data_type(type_name),
        collation.map(str::to_owned),
        not_null,
        rule,
        comment.map(str::to_owned),
    )
}

fn identity(mode: IdentityGeneration, start: i64) -> ColumnGenerationRule {
    ColumnGenerationRule::Identity(mode, sequence("integer", start, 1, (1, 2_147_483_647)))
}

fn named_constraint(
    constraint_id: &str,
    constraint_name: &str,
    kind: ConstraintKind,
) -> Constraint {
    Constraint::new(id(constraint_id), name(constraint_name), kind)
}

pub(super) fn enum_of(
    enum_id: &str,
    enum_name: &str,
    labels: &[&str],
    comment: Option<&str>,
) -> EnumType {
    EnumType::new(
        id(enum_id),
        name(enum_name),
        strings(labels),
        comment.map(str::to_owned),
    )
}

pub(super) fn domain_of(
    base_type: &str,
    not_null: bool,
    default: Option<&str>,
    checks: Vec<DomainCheckConstraint>,
) -> DomainType {
    DomainType::new(
        id("dom_d"),
        name("d"),
        data_type(base_type),
        None,
        not_null,
        default.map(str::to_owned),
        checks,
        None,
    )
}

fn domain_check(
    check_name: Option<&str>,
    expression: &str,
    not_valid: bool,
) -> DomainCheckConstraint {
    DomainCheckConstraint::new(check_name.map(name), expression, not_valid)
}

pub(super) fn composite_of(attributes: &[(&str, &str, Option<&str>)]) -> CompositeType {
    CompositeType::new(
        id("cmp_c"),
        name("c"),
        attributes
            .iter()
            .map(|(attribute, type_name, comment)| {
                CompositeAttribute::new(
                    name(attribute),
                    data_type(type_name),
                    None,
                    comment.map(str::to_owned),
                )
            })
            .collect(),
        None,
    )
}

pub(super) fn materialized(
    view_name: &str,
    query: &str,
    populated: bool,
    indexes: Vec<Index>,
    comment: Option<&str>,
) -> MaterializedView {
    MaterializedView::new(
        id(&format!("mv_{view_name}")),
        name(view_name),
        vec![view_column("id", "integer", None)],
        definition(query),
        vec![],
        populated,
        indexes,
        comment.map(str::to_owned),
    )
}

pub(super) fn policy(
    policy_id: &str,
    policy_name: &str,
    command: PolicyCommand,
    roles: &[&str],
    using: Option<&str>,
) -> RlsPolicy {
    RlsPolicy::new(
        id(policy_id),
        name(policy_name),
        true,
        command,
        strings(roles),
        using.map(str::to_owned),
        None,
        None,
    )
}

fn extension_of(version: &str, install_schema: &str, comment: Option<&str>) -> Extension {
    Extension::new(
        id("ext_hstore"),
        name("hstore"),
        ExtensionVersion::new(version).unwrap(),
        true,
        reference(install_schema),
        comment.map(str::to_owned),
    )
}

/// The script of the ordered change set between two models with
/// extensions.
fn script_of(
    base: &[SchemaModel],
    base_extensions: &[Extension],
    target: &[SchemaModel],
    target_extensions: &[Extension],
) -> String {
    let changes = diff(base, base_extensions, target, target_extensions);
    let ordered = order(changes, base, base_extensions, target, target_extensions).unwrap();
    emit(&ordered, base, base_extensions, target, target_extensions)
}

#[test]
fn a_schema_is_renamed_and_its_comment_cleared() {
    let base = [SchemaModel::new(
        id("sch_x"),
        name("old"),
        Some("was here".to_owned()),
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
    )];
    let target = [SchemaModel::new(
        id("sch_x"),
        name("New"),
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
    )];
    insta::assert_snapshot!(script_between(&base, &target), @r#"
    ALTER SCHEMA old RENAME TO "New";
    COMMENT ON SCHEMA "New" IS NULL;
    "#);
}

#[test]
fn an_extension_moves_updates_and_is_commented_and_another_is_dropped() {
    let schemas = [schema("public", None, vec![]), schema("app", None, vec![])];
    let pgcrypto = Extension::new(
        id("ext_pgcrypto"),
        name("pgcrypto"),
        ExtensionVersion::new("1.3").unwrap(),
        true,
        reference("public"),
        None,
    );
    let base = [extension_of("1.4", "public", None), pgcrypto];
    let target = [extension_of("1.8", "app", Some("Pairs"))];
    insta::assert_snapshot!(script_of(&schemas, &base, &schemas, &target), @r"
    ALTER EXTENSION hstore SET SCHEMA app;
    ALTER EXTENSION hstore UPDATE TO '1.8';
    COMMENT ON EXTENSION hstore IS 'Pairs';
    DROP EXTENSION pgcrypto;
    ");
}

#[test]
fn an_extension_whose_install_schema_is_only_renamed_is_not_moved() {
    let base = [schema("public", None, vec![])];
    let target = [SchemaModel::new(
        id("sch_public"),
        name("pub"),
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
    )];
    let script = script_of(
        &base,
        &[extension_of("1.8", "public", None)],
        &target,
        &[extension_of("1.8", "pub", None)],
    );
    insta::assert_snapshot!(script, @"ALTER SCHEMA public RENAME TO pub;");
}

#[test]
fn a_sequence_is_renamed_then_states_only_the_options_that_changed() {
    let base = app(Contents {
        sequences: vec![standalone_sequence("s", None, None)],
        ..Contents::default()
    });
    let target = app(Contents {
        sequences: vec![Sequence::new(
            id("seq_s"),
            name("s2"),
            data_type("integer"),
            true,
            10,
            2,
            1,
            2_147_483_647,
            1,
            true,
            None,
            Some("Counter".to_owned()),
        )],
        ..Contents::default()
    });
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER SEQUENCE app.s RENAME TO s2;
    ALTER SEQUENCE app.s2 AS integer START WITH 10 INCREMENT BY 2 MAXVALUE 2147483647 CYCLE;
    ALTER SEQUENCE app.s2 SET UNLOGGED;
    COMMENT ON SEQUENCE app.s2 IS 'Counter';
    ");
    let logged = script_between(
        &target,
        &app(Contents {
            sequences: vec![Sequence::new(
                id("seq_s"),
                name("s2"),
                data_type("integer"),
                false,
                10,
                2,
                1,
                2_147_483_647,
                1,
                false,
                None,
                Some("Counter".to_owned()),
            )],
            ..Contents::default()
        }),
    );
    insta::assert_snapshot!(logged, @r"
    ALTER SEQUENCE app.s2 NO CYCLE;
    ALTER SEQUENCE app.s2 SET LOGGED;
    ");
}

#[test]
fn a_sequence_changes_owner_and_an_owner_only_renamed_is_not_restated() {
    let item = || {
        table(
            "item",
            vec![column("id", "bigint"), column("alt", "bigint")],
        )
    };
    let with_sequence = |owner: Option<&str>| {
        app(Contents {
            sequences: vec![standalone_sequence("s", owner, None)],
            tables: vec![item()],
            ..Contents::default()
        })
    };
    let moved = script_between(
        &with_sequence(Some("app.item.id")),
        &with_sequence(Some("app.item.alt")),
    );
    insta::assert_snapshot!(moved, @"ALTER SEQUENCE app.s OWNED BY app.item.alt;");
    let released = script_between(&with_sequence(Some("app.item.id")), &with_sequence(None));
    insta::assert_snapshot!(released, @"ALTER SEQUENCE app.s OWNED BY NONE;");
    let renamed = app(Contents {
        sequences: vec![standalone_sequence("s", Some("app.goods.key"), None)],
        tables: vec![table_with(
            "tbl_item",
            "goods",
            vec![
                renamed_column("col_id", "key", "bigint"),
                column("alt", "bigint"),
            ],
            vec![],
            vec![],
            vec![],
            vec![],
        )],
        ..Contents::default()
    });
    insta::assert_snapshot!(script_between(&with_sequence(Some("app.item.id")), &renamed), @r"
    ALTER TABLE app.item RENAME TO goods;
    ALTER TABLE app.goods RENAME COLUMN id TO key;
    ");
}

#[test]
fn a_deferred_sequence_alter_opens_without_its_new_owner_and_closes_with_it() {
    let world = |columns: Vec<Column>, owner: &str, comment: Option<&str>| {
        app(Contents {
            sequences: vec![standalone_sequence("s", Some(owner), comment)],
            tables: vec![table("t", columns)],
            ..Contents::default()
        })
    };
    let base = world(vec![column("a", "bigint")], "app.t.a", None);
    let target = world(
        vec![column("a", "bigint"), column("b", "bigint")],
        "app.t.b",
        Some("Ids"),
    );
    let ordered = order(diff(&base, &[], &target, &[]), &base, &[], &target, &[]).unwrap();
    assert_eq!(ordered.deferred_closings().len(), 1);
    insta::assert_snapshot!(emit(&ordered, &base, &[], &target, &[]), @r"
    COMMENT ON SEQUENCE app.s IS 'Ids';
    ALTER TABLE app.t ADD COLUMN b bigint;
    ALTER SEQUENCE app.s OWNED BY app.t.b;
    ");
}

#[test]
fn enum_labels_are_added_in_place_before_or_after_a_neighbour() {
    let of = |labels: &[&str]| {
        app(Contents {
            enums: vec![enum_of("enm_e", "e", labels, None)],
            ..Contents::default()
        })
    };
    insta::assert_snapshot!(script_between(&of(&["a", "c"]), &of(&["x", "a", "b", "c", "d"])), @r"
    ALTER TYPE app.e ADD VALUE 'x' BEFORE 'a';
    ALTER TYPE app.e ADD VALUE 'b' AFTER 'a';
    ALTER TYPE app.e ADD VALUE 'd' AFTER 'c';
    ");
    insta::assert_snapshot!(script_between(&of(&[]), &of(&["a", "b"])), @r"
    ALTER TYPE app.e ADD VALUE 'a';
    ALTER TYPE app.e ADD VALUE 'b' AFTER 'a';
    ");
}

#[test]
fn enum_labels_are_renamed_in_place_and_otherwise_the_enum_is_rebuilt() {
    let of = |enum_name: &str, labels: &[&str], comment: Option<&str>| {
        app(Contents {
            enums: vec![enum_of("enm_e", enum_name, labels, comment)],
            ..Contents::default()
        })
    };
    insta::assert_snapshot!(
        script_between(&of("e", &["a", "b", "c"], None), &of("f", &["a", "B", "c"], Some("Kinds"))),
        @r"
    ALTER TYPE app.e RENAME TO f;
    ALTER TYPE app.f RENAME VALUE 'b' TO 'B';
    COMMENT ON TYPE app.f IS 'Kinds';
    "
    );
    insta::assert_snapshot!(script_between(&of("e", &["a", "b"], None), &of("e", &["b", "a"], None)), @r"
    DROP TYPE app.e;
    CREATE TYPE app.e AS ENUM ('b', 'a');
    ");
    insta::assert_snapshot!(script_between(&of("e", &["a", "b"], None), &of("e", &["a"], None)), @r"
    DROP TYPE app.e;
    CREATE TYPE app.e AS ENUM ('a');
    ");
}

#[test]
fn a_domain_changes_default_not_null_and_checks_in_place() {
    let of = |domain| {
        app(Contents {
            domains: vec![domain],
            ..Contents::default()
        })
    };
    let base = of(domain_of(
        "integer",
        false,
        Some("0"),
        vec![
            domain_check(Some("positive"), "VALUE > 0", false),
            domain_check(Some("small"), "VALUE < 10", true),
            domain_check(Some("not_five"), "VALUE <> 5", false),
        ],
    ));
    let target = of(domain_of(
        "integer",
        true,
        None,
        vec![
            domain_check(Some("small"), "VALUE < 10", false),
            domain_check(Some("positive"), "VALUE > 0", false),
            domain_check(Some("not_six"), "VALUE <> 6", true),
        ],
    ));
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER DOMAIN app.d DROP DEFAULT;
    ALTER DOMAIN app.d SET NOT NULL;
    ALTER DOMAIN app.d DROP CONSTRAINT not_five;
    ALTER DOMAIN app.d VALIDATE CONSTRAINT small;
    ALTER DOMAIN app.d ADD CONSTRAINT not_six CHECK (VALUE <> 6) NOT VALID;
    ");
    let reverse = script_between(&target, &of(domain_of("integer", false, Some("1"), vec![])));
    insta::assert_snapshot!(reverse, @r"
    ALTER DOMAIN app.d SET DEFAULT (1);
    ALTER DOMAIN app.d DROP NOT NULL;
    ALTER DOMAIN app.d DROP CONSTRAINT small;
    ALTER DOMAIN app.d DROP CONSTRAINT positive;
    ALTER DOMAIN app.d DROP CONSTRAINT not_six;
    ");
}

#[test]
fn a_domain_is_rebuilt_for_a_new_base_type_or_an_unnamed_check_dropped() {
    let of = |domain| {
        app(Contents {
            domains: vec![domain],
            ..Contents::default()
        })
    };
    let retyped = script_between(
        &of(domain_of("integer", false, None, vec![])),
        &of(domain_of("bigint", false, None, vec![])),
    );
    insta::assert_snapshot!(retyped, @r"
    DROP DOMAIN app.d;
    CREATE DOMAIN app.d AS bigint;
    ");
    let unnamed = script_between(
        &of(domain_of(
            "integer",
            false,
            None,
            vec![domain_check(None, "VALUE > 0", false)],
        )),
        &of(domain_of("integer", false, None, vec![])),
    );
    insta::assert_snapshot!(unnamed, @r"
    DROP DOMAIN app.d;
    CREATE DOMAIN app.d AS integer;
    ");
}

#[test]
fn a_composite_alters_its_attributes_in_place_while_their_order_allows() {
    let of = |attributes: &[(&str, &str, Option<&str>)]| {
        app(Contents {
            composites: vec![composite_of(attributes)],
            ..Contents::default()
        })
    };
    let base = of(&[
        ("a", "integer", None),
        ("b", "text", Some("Bee")),
        ("z", "text", None),
    ]);
    let target = of(&[
        ("a", "bigint", None),
        ("b", "text", None),
        ("c", "date", Some("See")),
    ]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TYPE app.c DROP ATTRIBUTE z;
    ALTER TYPE app.c ALTER ATTRIBUTE a TYPE bigint;
    ALTER TYPE app.c ADD ATTRIBUTE c date;
    COMMENT ON COLUMN app.c.b IS NULL;
    COMMENT ON COLUMN app.c.c IS 'See';
    ");
    let reordered = script_between(
        &of(&[("a", "integer", None), ("b", "text", None)]),
        &of(&[("b", "text", None), ("a", "integer", None)]),
    );
    insta::assert_snapshot!(reordered, @r"
    DROP TYPE app.c;
    CREATE TYPE app.c AS (b text, a integer);
    ");
}

#[test]
fn a_dropped_reader_goes_before_its_type_is_rebuilt_or_an_attribute_retyped() {
    // The table `t`, with a column `r` of type `app.<read>` when `read` is
    // given: the reader the target drops.
    let world = |mut contents: Contents, read: Option<&str>| {
        let mut columns = vec![column("id", "integer")];
        if let Some(type_name) = read {
            columns.push(column("r", &format!("app.{type_name}")));
        }
        contents.tables = vec![table("t", columns)];
        app(contents)
    };
    let enums = |labels: &[&str], read| {
        let enums = vec![enum_of("enm_e", "e", labels, None)];
        let contents = Contents {
            enums,
            ..Contents::default()
        };
        world(contents, read)
    };
    insta::assert_snapshot!(script_between(&enums(&["a", "b"], Some("e")), &enums(&["b", "a"], None)), @r"
    ALTER TABLE app.t DROP COLUMN r;
    DROP TYPE app.e;
    CREATE TYPE app.e AS ENUM ('b', 'a');
    ");
    let domains = |base_type: &str, read| {
        let contents = Contents {
            domains: vec![domain_of(base_type, false, None, vec![])],
            ..Contents::default()
        };
        world(contents, read)
    };
    insta::assert_snapshot!(script_between(&domains("integer", Some("d")), &domains("bigint", None)), @r"
    ALTER TABLE app.t DROP COLUMN r;
    DROP DOMAIN app.d;
    CREATE DOMAIN app.d AS bigint;
    ");
    let composites = |attribute_type: &str, read| {
        let contents = Contents {
            composites: vec![composite_of(&[("a", attribute_type, None)])],
            ..Contents::default()
        };
        world(contents, read)
    };
    insta::assert_snapshot!(script_between(&composites("integer", Some("c")), &composites("bigint", None)), @r"
    ALTER TABLE app.t DROP COLUMN r;
    ALTER TYPE app.c ALTER ATTRIBUTE a TYPE bigint;
    ");
    // An attribute added or dropped, which PostgreSQL makes while a column
    // uses the composite, and an enum label added, orders no reader first.
    let added = script_between(
        &app(Contents {
            enums: vec![enum_of("enm_e", "e", &["a"], None)],
            composites: vec![composite_of(&[("a", "integer", None)])],
            tables: vec![table(
                "t",
                vec![
                    column("id", "integer"),
                    column("r", "app.e"),
                    column("s", "app.c"),
                ],
            )],
            ..Contents::default()
        }),
        &app(Contents {
            enums: vec![enum_of("enm_e", "e", &["a", "b"], None)],
            composites: vec![composite_of(&[("a", "integer", None), ("b", "text", None)])],
            tables: vec![table("t", vec![column("id", "integer")])],
            ..Contents::default()
        }),
    );
    insta::assert_snapshot!(added, @r"
    ALTER TYPE app.e ADD VALUE 'b' AFTER 'a';
    ALTER TYPE app.c ADD ATTRIBUTE b text;
    ALTER TABLE app.t DROP COLUMN r;
    ALTER TABLE app.t DROP COLUMN s;
    ");
}

#[test]
fn a_table_is_renamed_made_unlogged_secured_and_its_comment_cleared() {
    let base = tables(vec![secured_table(
        "t",
        Some("Things"),
        false,
        RowSecurity::new(false, true),
        vec![],
    )]);
    let target = tables(vec![Table::new(
        id("tbl_t"),
        name("t2"),
        None,
        true,
        vec![],
        vec![],
        vec![],
        vec![],
        RowSecurity::new(true, false),
        vec![],
        None,
        None,
    )]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t RENAME TO t2;
    ALTER TABLE app.t2 SET UNLOGGED;
    ALTER TABLE app.t2 ENABLE ROW LEVEL SECURITY;
    ALTER TABLE app.t2 NO FORCE ROW LEVEL SECURITY;
    COMMENT ON TABLE app.t2 IS NULL;
    ");
    insta::assert_snapshot!(script_between(&target, &base), @r"
    ALTER TABLE app.t2 RENAME TO t;
    ALTER TABLE app.t SET LOGGED;
    ALTER TABLE app.t DISABLE ROW LEVEL SECURITY;
    ALTER TABLE app.t FORCE ROW LEVEL SECURITY;
    COMMENT ON TABLE app.t IS 'Things';
    ");
}

pub(super) fn partitioned(
    parent_id: &str,
    parent_name: &str,
    strategy: PartitionStrategy,
) -> Table {
    Table::new(
        id(parent_id),
        name(parent_name),
        None,
        false,
        vec![column("k", "integer")],
        vec![],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        Some(Partitioning::new(strategy, strings(&["k"]))),
        None,
    )
}

fn child(membership: Option<PartitionMembership>) -> Table {
    faceted_table(
        "c",
        Facets {
            membership,
            ..Facets::of(vec![column("k", "integer")])
        },
    )
}

#[test]
fn a_partition_is_attached_detached_and_rebound() {
    let parent = || partitioned("tbl_p", "p", PartitionStrategy::Range);
    let world = |membership| tables(vec![parent(), child(membership)]);
    let bound = "FOR VALUES FROM (1) TO (10)";
    insta::assert_snapshot!(
        script_between(&world(None), &world(member_of("app.p", bound))),
        @"ALTER TABLE app.p ATTACH PARTITION app.c FOR VALUES FROM (1) TO (10);"
    );
    insta::assert_snapshot!(
        script_between(&world(member_of("app.p", bound)), &world(None)),
        @"ALTER TABLE app.p DETACH PARTITION app.c;"
    );
    insta::assert_snapshot!(
        script_between(&world(member_of("app.p", bound)), &world(member_of("app.p", "DEFAULT"))),
        @r"
    ALTER TABLE app.p DETACH PARTITION app.c;
    ALTER TABLE app.p ATTACH PARTITION app.c DEFAULT;
    "
    );
}

#[test]
fn a_partition_whose_parent_is_only_renamed_stays_attached() {
    let base = tables(vec![
        partitioned("tbl_p", "p", PartitionStrategy::Range),
        child(member_of("app.p", "DEFAULT")),
    ]);
    let target = tables(vec![
        partitioned("tbl_p", "q", PartitionStrategy::Range),
        child(member_of("app.q", "DEFAULT")),
    ]);
    insta::assert_snapshot!(script_between(&base, &target), @"ALTER TABLE app.p RENAME TO q;");
}

#[test]
fn a_changed_partition_strategy_has_no_statement() {
    let base = tables(vec![partitioned("tbl_p", "p", PartitionStrategy::Range)]);
    let target = tables(vec![partitioned("tbl_p", "p", PartitionStrategy::List)]);
    assert_eq!(diff(&base, &[], &target, &[]).changes().len(), 1);
    assert_eq!(script_between(&base, &target), "");
}

#[test]
fn a_column_is_renamed_retyped_and_given_not_null_and_a_default() {
    let base = tables(vec![table("t", vec![column("c", "integer")])]);
    let target = tables(vec![table(
        "t",
        vec![Column::new(
            id("col_c"),
            name("c2"),
            data_type("bigint"),
            None,
            true,
            ColumnGenerationRule::DefaultExpression("0".to_owned()),
            Some("Count".to_owned()),
        )],
    )]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t RENAME COLUMN c TO c2;
    ALTER TABLE app.t ALTER COLUMN c2 TYPE bigint;
    ALTER TABLE app.t ALTER COLUMN c2 SET NOT NULL;
    ALTER TABLE app.t ALTER COLUMN c2 SET DEFAULT (0);
    COMMENT ON COLUMN app.t.c2 IS 'Count';
    ");
}

#[test]
fn a_column_drops_its_default_not_null_and_collation() {
    let of = |collation, not_null, rule| {
        tables(vec![table(
            "t",
            vec![full_column("c", "text", collation, not_null, rule, None)],
        )])
    };
    let base = of(
        Some("C"),
        true,
        ColumnGenerationRule::DefaultExpression("'x'::text".to_owned()),
    );
    let target = of(None, false, ColumnGenerationRule::None);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t ALTER COLUMN c DROP DEFAULT;
    ALTER TABLE app.t ALTER COLUMN c DROP NOT NULL;
    ALTER TABLE app.t ALTER COLUMN c TYPE text;
    ");
    insta::assert_snapshot!(script_between(&target, &base), @r#"
    ALTER TABLE app.t ALTER COLUMN c TYPE text COLLATE "C";
    ALTER TABLE app.t ALTER COLUMN c SET NOT NULL;
    ALTER TABLE app.t ALTER COLUMN c SET DEFAULT ('x'::text);
    "#);
}

#[test]
fn an_identity_is_added_altered_and_dropped() {
    let of = |rule| {
        tables(vec![table(
            "t",
            vec![full_column("c", "integer", None, true, rule, None)],
        )])
    };
    let plain = of(ColumnGenerationRule::DefaultExpression("1".to_owned()));
    let always = of(identity(IdentityGeneration::Always, 1));
    let by_default = of(identity(IdentityGeneration::ByDefault, 5));
    insta::assert_snapshot!(script_between(&plain, &always), @r"
    ALTER TABLE app.t ALTER COLUMN c DROP DEFAULT;
    ALTER TABLE app.t ALTER COLUMN c ADD GENERATED ALWAYS AS IDENTITY (START WITH 1 INCREMENT BY 1 MINVALUE 1 MAXVALUE 2147483647 CACHE 1 NO CYCLE);
    ");
    insta::assert_snapshot!(
        script_between(&always, &by_default),
        @"ALTER TABLE app.t ALTER COLUMN c SET GENERATED BY DEFAULT SET START WITH 5;"
    );
    let cycling = of(ColumnGenerationRule::Identity(
        IdentityGeneration::Always,
        IdentitySequence::new(data_type("integer"), false, 1, 1, 1, 2_147_483_647, 1, true),
    ));
    insta::assert_snapshot!(
        script_between(&always, &cycling),
        @"ALTER TABLE app.t ALTER COLUMN c SET CYCLE;"
    );
    insta::assert_snapshot!(
        script_between(&cycling, &always),
        @"ALTER TABLE app.t ALTER COLUMN c SET NO CYCLE;"
    );
    insta::assert_snapshot!(script_between(&by_default, &plain), @r"
    ALTER TABLE app.t ALTER COLUMN c DROP IDENTITY;
    ALTER TABLE app.t ALTER COLUMN c SET DEFAULT (1);
    ");
}

#[test]
fn an_identity_sets_each_sequence_option_that_changes_alone() {
    let of = |increment, (min, max), cache| {
        tables(vec![table(
            "t",
            vec![full_column(
                "c",
                "integer",
                None,
                true,
                ColumnGenerationRule::Identity(
                    IdentityGeneration::Always,
                    IdentitySequence::new(
                        data_type("integer"),
                        false,
                        1,
                        increment,
                        min,
                        max,
                        cache,
                        false,
                    ),
                ),
                None,
            )],
        )])
    };
    let base = of(1, (1, 2_147_483_647), 1);
    insta::assert_snapshot!(
        script_between(&base, &of(2, (1, 2_147_483_647), 1)),
        @"ALTER TABLE app.t ALTER COLUMN c SET INCREMENT BY 2;"
    );
    insta::assert_snapshot!(
        script_between(&base, &of(1, (0, 2_147_483_647), 1)),
        @"ALTER TABLE app.t ALTER COLUMN c SET MINVALUE 0;"
    );
    insta::assert_snapshot!(
        script_between(&base, &of(1, (1, 1000), 1)),
        @"ALTER TABLE app.t ALTER COLUMN c SET MAXVALUE 1000;"
    );
    insta::assert_snapshot!(
        script_between(&base, &of(1, (1, 2_147_483_647), 20)),
        @"ALTER TABLE app.t ALTER COLUMN c SET CACHE 20;"
    );
}

#[test]
fn a_generated_column_drops_its_expression_or_is_rebuilt_for_a_new_one() {
    let of = |rule| {
        tables(vec![table(
            "t",
            vec![
                column("a", "integer"),
                full_column("g", "integer", None, false, rule, Some("Triple")),
            ],
        )])
    };
    let doubled = of(ColumnGenerationRule::GeneratedExpression(
        "a * 2".to_owned(),
    ));
    let tripled = of(ColumnGenerationRule::GeneratedExpression(
        "a * 3".to_owned(),
    ));
    let plain = of(ColumnGenerationRule::None);
    insta::assert_snapshot!(
        script_between(&doubled, &plain),
        @"ALTER TABLE app.t ALTER COLUMN g DROP EXPRESSION;"
    );
    insta::assert_snapshot!(script_between(&doubled, &tripled), @r"
    ALTER TABLE app.t DROP COLUMN g;
    ALTER TABLE app.t ADD COLUMN g integer GENERATED ALWAYS AS (a * 3) STORED;
    COMMENT ON COLUMN app.t.g IS 'Triple';
    ");
}

#[test]
fn a_column_typed_by_a_renamed_type_follows_the_rename_alone() {
    let world = |enum_name: &str| {
        app(Contents {
            enums: vec![enum_of("enm_e", enum_name, &["a"], None)],
            tables: vec![table("t", vec![column("c", &format!("app.{enum_name}"))])],
            ..Contents::default()
        })
    };
    insta::assert_snapshot!(script_between(&world("e"), &world("f")), @"ALTER TYPE app.e RENAME TO f;");
}

#[test]
fn a_partition_column_states_only_its_comment() {
    let of = |type_name: &str, comment: Option<&str>| {
        let columns = vec![
            column("k", "integer"),
            full_column(
                "v",
                type_name,
                None,
                false,
                ColumnGenerationRule::None,
                comment,
            ),
        ];
        tables(vec![
            Table::new(
                id("tbl_p"),
                name("p"),
                None,
                false,
                columns.clone(),
                vec![],
                vec![],
                vec![],
                RowSecurity::new(false, false),
                vec![],
                Some(Partitioning::new(PartitionStrategy::List, strings(&["k"]))),
                None,
            ),
            faceted_table(
                "c",
                Facets {
                    membership: member_of("app.p", "DEFAULT"),
                    ..Facets::of(columns)
                },
            ),
        ])
    };
    insta::assert_snapshot!(script_between(&of("integer", None), &of("bigint", Some("Value"))), @r"
    ALTER TABLE app.p ALTER COLUMN v TYPE bigint;
    COMMENT ON COLUMN app.p.v IS 'Value';
    COMMENT ON COLUMN app.c.v IS 'Value';
    ");
}

/// A partitioned table `p` and its partition `c`, each with a column `v`
/// of the given default and `NOT NULL`.
fn defaulted_partition(
    parent: (Option<&str>, bool),
    partition: (Option<&str>, bool),
) -> Vec<SchemaModel> {
    let columns = |(default, not_null): (Option<&str>, bool)| {
        let rule = default.map_or(ColumnGenerationRule::None, |expression| {
            ColumnGenerationRule::DefaultExpression(expression.to_owned())
        });
        vec![
            column("k", "integer"),
            full_column("v", "integer", None, not_null, rule, None),
        ]
    };
    tables(vec![
        Table::new(
            id("tbl_p"),
            name("p"),
            None,
            false,
            columns(parent),
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(PartitionStrategy::List, strings(&["k"]))),
            None,
        ),
        faceted_table(
            "c",
            Facets {
                membership: member_of("app.p", "DEFAULT"),
                ..Facets::of(columns(partition))
            },
        ),
    ])
}

#[test]
fn a_partition_column_states_its_own_default_and_not_null() {
    let base = defaulted_partition((Some("1"), false), (Some("5"), false));
    let own = script_between(
        &base,
        &defaulted_partition((Some("1"), false), (Some("7"), true)),
    );
    insta::assert_snapshot!(own, @r"
    ALTER TABLE app.c ALTER COLUMN v SET NOT NULL;
    ALTER TABLE app.c ALTER COLUMN v SET DEFAULT (7);
    ");
    let cleared = script_between(
        &defaulted_partition((Some("1"), false), (None, true)),
        &defaulted_partition((Some("1"), false), (Some("1"), false)),
    );
    insta::assert_snapshot!(cleared, @r"
    ALTER TABLE app.c ALTER COLUMN v DROP NOT NULL;
    ALTER TABLE app.c ALTER COLUMN v SET DEFAULT (1);
    ");
    let dropped = script_between(
        &base,
        &defaulted_partition((Some("1"), false), (None, false)),
    );
    insta::assert_snapshot!(dropped, @"ALTER TABLE app.c ALTER COLUMN v DROP DEFAULT;");
    // A `NOT NULL` the partition took from its parent goes with the
    // parent's own: PostgreSQL refuses it on the partition.
    let inherited = script_between(
        &defaulted_partition((None, true), (None, true)),
        &defaulted_partition((None, false), (None, false)),
    );
    insta::assert_snapshot!(inherited, @"ALTER TABLE app.p ALTER COLUMN v DROP NOT NULL;");
}

#[test]
fn a_partitioned_tables_default_leaves_its_partitions_own() {
    let base = defaulted_partition((Some("1"), false), (Some("5"), false));
    let set = script_between(
        &base,
        &defaulted_partition((Some("2"), false), (Some("5"), false)),
    );
    insta::assert_snapshot!(set, @"ALTER TABLE ONLY app.p ALTER COLUMN v SET DEFAULT (2);");
    let dropped = script_between(
        &base,
        &defaulted_partition((None, false), (Some("5"), false)),
    );
    insta::assert_snapshot!(dropped, @"ALTER TABLE ONLY app.p ALTER COLUMN v DROP DEFAULT;");
    let both = script_between(
        &base,
        &defaulted_partition((Some("2"), false), (Some("2"), false)),
    );
    insta::assert_snapshot!(both, @r"
    ALTER TABLE ONLY app.p ALTER COLUMN v SET DEFAULT (2);
    ALTER TABLE app.c ALTER COLUMN v SET DEFAULT (2);
    ");
}

/// A table `t` of columns `a` and `b`, `b` unique, with `constraints`.
fn keyed(constraints: Vec<Constraint>) -> Vec<SchemaModel> {
    let unique = ConstraintKind::Unique {
        columns: strings(&["b"]),
        include: vec![],
        nulls_not_distinct: false,
        deferrability: Deferrability::NotDeferrable,
    };
    let mut all = vec![constraint("t_b_key", unique)];
    all.extend(constraints);
    tables(vec![keyed_table(
        "t",
        vec![column("a", "integer"), column("b", "integer")],
        all,
        vec![],
    )])
}

#[test]
fn a_constraint_is_renamed_validated_or_made_deferrable_in_place() {
    let fk = |not_valid, deferrability| ConstraintKind::ForeignKey {
        columns: strings(&["a"]),
        referenced_table: reference("app.t"),
        referenced_columns: strings(&["b"]),
        on_delete: DeleteAction::NoAction,
        on_update: ReferentialAction::NoAction,
        match_type: MatchType::Simple,
        deferrability,
        not_valid,
    };
    let base = keyed(vec![
        named_constraint("con_k", "k", check("a > 0", false, false)),
        named_constraint("con_v", "v", check("b > 0", true, false)),
        named_constraint("con_f", "f", fk(true, Deferrability::NotDeferrable)),
        named_constraint("con_d", "d", fk(false, Deferrability::NotDeferrable)),
    ]);
    let target = keyed(vec![
        named_constraint("con_k", "k2", check("a > 0", false, false)),
        named_constraint("con_v", "v", check("b > 0", false, false)),
        named_constraint("con_f", "f", fk(false, Deferrability::NotDeferrable)),
        named_constraint(
            "con_d",
            "d",
            fk(
                false,
                Deferrability::Deferrable {
                    initially_deferred: true,
                },
            ),
        ),
    ]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t RENAME CONSTRAINT k TO k2;
    ALTER TABLE app.t VALIDATE CONSTRAINT v;
    ALTER TABLE app.t VALIDATE CONSTRAINT f;
    ALTER TABLE app.t ALTER CONSTRAINT d DEFERRABLE INITIALLY DEFERRED;
    ");
    let undeferred = keyed(vec![
        named_constraint("con_k", "k2", check("a > 0", false, false)),
        named_constraint("con_v", "v", check("b > 0", false, false)),
        named_constraint("con_f", "f", fk(false, Deferrability::NotDeferrable)),
        named_constraint(
            "con_d",
            "d",
            fk(
                false,
                Deferrability::Deferrable {
                    initially_deferred: false,
                },
            ),
        ),
    ]);
    insta::assert_snapshot!(
        script_between(&target, &undeferred),
        @"ALTER TABLE app.t ALTER CONSTRAINT d DEFERRABLE INITIALLY IMMEDIATE;"
    );
    let not_deferrable = keyed(vec![
        named_constraint("con_k", "k2", check("a > 0", false, false)),
        named_constraint("con_v", "v", check("b > 0", false, false)),
        named_constraint("con_f", "f", fk(false, Deferrability::NotDeferrable)),
        named_constraint("con_d", "d", fk(false, Deferrability::NotDeferrable)),
    ]);
    insta::assert_snapshot!(
        script_between(&undeferred, &not_deferrable),
        @"ALTER TABLE app.t ALTER CONSTRAINT d NOT DEFERRABLE;"
    );
}

#[test]
fn a_constraint_whose_definition_changes_is_dropped_and_added_again() {
    let base = keyed(vec![named_constraint(
        "con_k",
        "k",
        check("a > 0", false, false),
    )]);
    let target = keyed(vec![named_constraint(
        "con_k",
        "k2",
        check("a > 1", false, false),
    )]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t DROP CONSTRAINT k;
    ALTER TABLE app.t ADD CONSTRAINT k2 CHECK (a > 1);
    ");
}

#[test]
fn a_foreign_key_to_a_renamed_table_and_column_is_not_rebuilt() {
    let world = |parent_name: &str, key_name: &str| {
        let parent = keyed_table(
            "parent",
            vec![renamed_column("col_pid", key_name, "integer")],
            vec![constraint(
                "parent_pkey",
                ConstraintKind::PrimaryKey {
                    columns: strings(&[key_name]),
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![index("parent_idx", false, "btree", vec![on(key_name)])],
        );
        let parent = Table::new(
            id("tbl_parent"),
            name(parent_name),
            None,
            false,
            parent.columns().to_vec(),
            parent.constraints().to_vec(),
            parent.indexes().to_vec(),
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let child = keyed_table(
            "child",
            vec![column("pid", "integer")],
            vec![constraint(
                "child_fk",
                foreign_key(
                    &["pid"],
                    &format!("app.{parent_name}"),
                    &[key_name],
                    DeleteAction::NoAction,
                    ReferentialAction::NoAction,
                    MatchType::Simple,
                ),
            )],
            vec![],
        );
        tables(vec![parent, child])
    };
    insta::assert_snapshot!(script_between(&world("parent", "id"), &world("guardian", "gid")), @r"
    ALTER TABLE app.parent RENAME TO guardian;
    ALTER TABLE app.guardian RENAME COLUMN id TO gid;
    ");
}

// A referenced table renamed under a new id is dropped and created, its key
// re-created under the name the dropped key frees; the foreign key rebuilt
// onto it is deferred: it drops before the old key and is added after the
// new one.
#[test]
fn a_foreign_key_rebuilt_around_a_key_recreated_under_its_name_drops_first_and_adds_last() {
    let world = |parent_name: &str| {
        let parent = Table::new(
            id(&format!("tbl_{parent_name}")),
            name(parent_name),
            None,
            false,
            vec![column("id", "integer")],
            vec![constraint(
                "parent_pkey",
                ConstraintKind::PrimaryKey {
                    columns: strings(&["id"]),
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let child = keyed_table(
            "child",
            vec![column("pid", "integer")],
            vec![constraint(
                "child_fk",
                foreign_key(
                    &["pid"],
                    &format!("app.{parent_name}"),
                    &["id"],
                    DeleteAction::NoAction,
                    ReferentialAction::NoAction,
                    MatchType::Simple,
                ),
            )],
            vec![],
        );
        tables(vec![parent, child])
    };
    insta::assert_snapshot!(script_between(&world("parent"), &world("guardian")), @r"
    CREATE TABLE app.guardian (id integer);
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    ALTER TABLE app.guardian ADD CONSTRAINT parent_pkey PRIMARY KEY (id);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.guardian(id);
    DROP TABLE app.parent;
    ");
}

/// What backs a foreign key to `app.parent (id)` in [`referenced_key`].
#[derive(Clone, Copy)]
enum Backing {
    PrimaryKey,
    Unique,
    UniqueIndex,
}

/// `app.parent (id, a)` keyed on `id` by `parent_key`, a `backing` holding
/// `include`, and `app.child (pid)`, its table and column named `child`
/// under the ids `tbl_child` and `col_pid`, whose `child_fk` references it,
/// deleting as `on_delete`.
fn referenced_key(
    backing: Backing,
    include: &[&str],
    child: [&str; 2],
    on_delete: DeleteAction,
) -> Vec<SchemaModel> {
    let [child_name, child_column] = child;
    let (constraints, indexes) = match backing {
        Backing::PrimaryKey => (
            vec![constraint(
                "parent_key",
                ConstraintKind::PrimaryKey {
                    columns: strings(&["id"]),
                    include: strings(include),
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![],
        ),
        Backing::Unique => (
            vec![constraint(
                "parent_key",
                ConstraintKind::Unique {
                    columns: strings(&["id"]),
                    include: strings(include),
                    nulls_not_distinct: false,
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![],
        ),
        Backing::UniqueIndex => (
            vec![],
            vec![Index::new(
                id("idx_parent_key"),
                name("parent_key"),
                true,
                method("btree"),
                vec![on("id")],
                strings(include),
                false,
                None,
            )],
        ),
    };
    let parent = keyed_table(
        "parent",
        vec![column("id", "integer"), column("a", "integer")],
        constraints,
        indexes,
    );
    let child = table_with(
        "tbl_child",
        child_name,
        vec![renamed_column("col_pid", child_column, "integer")],
        vec![constraint(
            "child_fk",
            foreign_key(
                &[child_column],
                "app.parent",
                &["id"],
                on_delete,
                ReferentialAction::NoAction,
                MatchType::Simple,
            ),
        )],
        vec![],
        vec![],
        vec![],
    );
    tables(vec![parent, child])
}

// A key rebuilt while a foreign key it backs stands unchanged: PostgreSQL
// refuses to drop the key under it ("cannot drop constraint ... because
// other objects depend on it"), so the key's rebuild drops the foreign key
// first and adds it back last, never with CASCADE.
#[test]
fn a_key_rebuilt_under_a_standing_foreign_key_drops_it_first_and_adds_it_back_last() {
    let rebuilt = |backing: Backing| {
        script_between(
            &referenced_key(backing, &[], ["child", "pid"], DeleteAction::NoAction),
            &referenced_key(backing, &["a"], ["child", "pid"], DeleteAction::NoAction),
        )
    };
    insta::assert_snapshot!(rebuilt(Backing::PrimaryKey), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
    insta::assert_snapshot!(rebuilt(Backing::Unique), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key UNIQUE (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
    insta::assert_snapshot!(rebuilt(Backing::UniqueIndex), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    DROP INDEX app.parent_key;
    CREATE UNIQUE INDEX parent_key ON app.parent USING btree (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// A key rebuilt while the foreign key it backs is rebuilt too: the foreign
// key's rebuild is deferred around the key's, dropping before it and added
// after it.
#[test]
fn a_key_rebuilt_under_a_rebuilt_foreign_key_follows_its_drop_and_precedes_its_add() {
    let rebuilt = |backing: Backing| {
        script_between(
            &referenced_key(backing, &[], ["child", "pid"], DeleteAction::NoAction),
            &referenced_key(backing, &["a"], ["child", "pid"], DeleteAction::Cascade),
        )
    };
    insta::assert_snapshot!(rebuilt(Backing::PrimaryKey), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id) ON DELETE CASCADE;
    ");
    insta::assert_snapshot!(rebuilt(Backing::UniqueIndex), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    DROP INDEX app.parent_key;
    CREATE UNIQUE INDEX parent_key ON app.parent USING btree (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id) ON DELETE CASCADE;
    ");
}

// A foreign key altered in place follows the key it references, so the
// key's rebuild finds it as the base model holds it: it is dropped and
// added back under its old name, then renamed. A foreign key that no
// rebuilt key may back is left standing: one referencing other columns,
// or the same columns of another table; and a rebuilt index that is not
// unique backs none.
#[test]
fn a_key_rebuilt_under_a_foreign_key_altered_in_place_re_adds_it_as_it_stands() {
    let world = |include: &[&str], index_columns: &[&str], fk_name: &str| {
        let parent = keyed_table(
            "parent",
            vec![column("id", "integer"), column("a", "integer")],
            vec![
                constraint(
                    "parent_key",
                    ConstraintKind::PrimaryKey {
                        columns: strings(&["id"]),
                        include: strings(include),
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
                constraint(
                    "parent_a_key",
                    ConstraintKind::Unique {
                        columns: strings(&["a"]),
                        include: vec![],
                        nulls_not_distinct: false,
                        deferrability: Deferrability::NotDeferrable,
                    },
                ),
            ],
            vec![index(
                "parent_id_idx",
                false,
                "btree",
                index_columns.iter().map(|c| on(c)).collect(),
            )],
        );
        let other = keyed_table(
            "other",
            vec![column("id", "integer")],
            vec![constraint(
                "other_key",
                ConstraintKind::PrimaryKey {
                    columns: strings(&["id"]),
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![],
        );
        let reference_to =
            |constraint_name: &str, referenced: &str, column_name: &str, id_value: &str| {
                named_constraint(
                    id_value,
                    constraint_name,
                    foreign_key(
                        &["pid"],
                        referenced,
                        &[column_name],
                        DeleteAction::NoAction,
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                )
            };
        let child = keyed_table(
            "child",
            vec![column("pid", "integer")],
            vec![
                reference_to(fk_name, "app.parent", "id", "con_child_fk"),
                reference_to("child_a_fk", "app.parent", "a", "con_child_a_fk"),
                reference_to("child_other_fk", "app.other", "id", "con_child_other_fk"),
            ],
            vec![],
        );
        tables(vec![parent, other, child])
    };
    insta::assert_snapshot!(script_between(
        &world(&[], &["id"], "child_fk"),
        &world(&["a"], &["id", "a"], "child_fk2"),
    ), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    DROP INDEX app.parent_id_idx;
    CREATE INDEX parent_id_idx ON app.parent USING btree (id, a);
    ALTER TABLE app.child RENAME CONSTRAINT child_fk TO child_fk2;
    ");
}

// A foreign key the change set drops goes before the key's rebuild, which
// then finds it gone and drops it no second time.
#[test]
fn a_key_rebuilt_under_a_dropped_foreign_key_leaves_it_to_its_drop() {
    let base = referenced_key(
        Backing::PrimaryKey,
        &[],
        ["child", "pid"],
        DeleteAction::NoAction,
    );
    let rebuilt = referenced_key(
        Backing::PrimaryKey,
        &["a"],
        ["child", "pid"],
        DeleteAction::NoAction,
    );
    let without_foreign_key = tables(
        rebuilt[0]
            .tables()
            .iter()
            .map(|table| {
                table_with(
                    table.id().as_str(),
                    table.name().as_str(),
                    table.columns().to_vec(),
                    table
                        .constraints()
                        .iter()
                        .filter(|c| c.name().as_str() != "child_fk")
                        .cloned()
                        .collect(),
                    table.indexes().to_vec(),
                    vec![],
                    vec![],
                )
            })
            .collect(),
    );
    insta::assert_snapshot!(script_between(&base, &without_foreign_key), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ");
}

// A foreign key rebuilt beside a key altered in place, renamed, keeps the
// change set's order: only a key's rebuild waits on the foreign key's drop.
#[test]
fn a_foreign_key_rebuilt_beside_a_key_renamed_in_place_is_not_deferred() {
    let world = |backing: Backing, key_name: &str, on_delete: DeleteAction| {
        let model = referenced_key(backing, &[], ["child", "pid"], on_delete);
        let renamed = model[0]
            .tables()
            .iter()
            .map(|table| {
                let constraints = table
                    .constraints()
                    .iter()
                    .map(|c| match c.name().as_str() {
                        "parent_key" => {
                            Constraint::new(c.id().clone(), name(key_name), c.kind().clone())
                        }
                        _ => c.clone(),
                    })
                    .collect();
                let indexes = table
                    .indexes()
                    .iter()
                    .map(|i| {
                        Index::new(
                            i.id().clone(),
                            name(key_name),
                            i.unique(),
                            i.method().clone(),
                            i.columns().to_vec(),
                            i.include().to_vec(),
                            i.nulls_not_distinct(),
                            None,
                        )
                    })
                    .collect();
                table_with(
                    table.id().as_str(),
                    table.name().as_str(),
                    table.columns().to_vec(),
                    constraints,
                    indexes,
                    vec![],
                    vec![],
                )
            })
            .collect();
        tables(renamed)
    };
    let renamed = |backing: Backing| {
        script_between(
            &world(backing, "parent_key", DeleteAction::NoAction),
            &world(backing, "parent_key2", DeleteAction::Cascade),
        )
    };
    insta::assert_snapshot!(renamed(Backing::PrimaryKey), @r"
    ALTER TABLE app.parent RENAME CONSTRAINT parent_key TO parent_key2;
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id) ON DELETE CASCADE;
    ");
    insta::assert_snapshot!(renamed(Backing::UniqueIndex), @r"
    ALTER INDEX app.parent_key RENAME TO parent_key2;
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id) ON DELETE CASCADE;
    ");
}

// The standing foreign key is spelled as it reads where the key's rebuild
// runs: under its table's and column's old names before their renames,
// under the new ones after them.
#[test]
fn a_standing_foreign_key_is_spelled_as_it_reads_at_the_keys_rebuild() {
    let (base, target) = (
        referenced_key(
            Backing::PrimaryKey,
            &[],
            ["child", "pid"],
            DeleteAction::NoAction,
        ),
        referenced_key(
            Backing::PrimaryKey,
            &["a"],
            ["kid", "parent_id"],
            DeleteAction::NoAction,
        ),
    );
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ALTER TABLE app.child RENAME TO kid;
    ALTER TABLE app.kid RENAME COLUMN pid TO parent_id;
    ");
    let child_first =
        |model: &[SchemaModel]| tables(model[0].tables().iter().rev().cloned().collect());
    insta::assert_snapshot!(script_between(&child_first(&base), &child_first(&target)), @r"
    ALTER TABLE app.child RENAME TO kid;
    ALTER TABLE app.kid RENAME COLUMN pid TO parent_id;
    ALTER TABLE app.kid DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.kid ADD CONSTRAINT child_fk FOREIGN KEY (parent_id) REFERENCES app.parent(id);
    ");
}

/// A primary key `constraint_name` on `columns` holding `include`.
fn primary_key_on(constraint_name: &str, columns: &[&str], include: &[&str]) -> Constraint {
    constraint(
        constraint_name,
        ConstraintKind::PrimaryKey {
            columns: strings(columns),
            include: strings(include),
            deferrability: Deferrability::NotDeferrable,
        },
    )
}

/// A foreign key `constraint_name` from `columns` to `referenced`'s
/// `referenced_columns`, with every other part at its default.
fn reference_on(
    constraint_name: &str,
    columns: &[&str],
    referenced: &str,
    referenced_columns: &[&str],
) -> Constraint {
    constraint(
        constraint_name,
        foreign_key(
            columns,
            referenced,
            referenced_columns,
            DeleteAction::NoAction,
            ReferentialAction::NoAction,
            MatchType::Simple,
        ),
    )
}

// A key is matched by schema and table: a foreign key to the table of the
// same name in another schema stands, while a foreign key from another
// schema to the rebuilt key is dropped and added back.
#[test]
fn a_key_rebuilt_under_foreign_keys_across_schemas_drops_only_its_own() {
    let world = |include: &[&str]| {
        let id_columns = || vec![column("id", "integer"), column("a", "integer")];
        let app_tables = vec![
            table_with(
                "tbl_app_parent",
                "parent",
                id_columns(),
                vec![primary_key_on("app_parent_key", &["id"], include)],
                vec![],
                vec![],
                vec![],
            ),
            table_with(
                "tbl_app_child",
                "child",
                vec![column("pid", "integer")],
                vec![reference_on(
                    "app_child_fk",
                    &["pid"],
                    "other.parent",
                    &["id"],
                )],
                vec![],
                vec![],
                vec![],
            ),
        ];
        let other_tables = vec![
            table_with(
                "tbl_other_parent",
                "parent",
                id_columns(),
                vec![primary_key_on("other_parent_key", &["id"], &[])],
                vec![],
                vec![],
                vec![],
            ),
            table_with(
                "tbl_other_child",
                "child",
                vec![column("pid", "integer")],
                vec![reference_on(
                    "other_child_fk",
                    &["pid"],
                    "app.parent",
                    &["id"],
                )],
                vec![],
                vec![],
                vec![],
            ),
        ];
        vec![
            schema_of(
                "app",
                Contents {
                    tables: app_tables,
                    ..Contents::default()
                },
            ),
            schema_of(
                "other",
                Contents {
                    tables: other_tables,
                    ..Contents::default()
                },
            ),
        ]
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["a"])), @r"
    ALTER TABLE other.child DROP CONSTRAINT other_child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT app_parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT app_parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE other.child ADD CONSTRAINT other_child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// A foreign key of the key's own table referencing it is dropped and added
// back around the rebuild like any other.
#[test]
fn a_key_rebuilt_under_a_self_referencing_foreign_key_drops_and_re_adds_it() {
    let world = |include: &[&str]| {
        tables(vec![keyed_table(
            "node",
            vec![column("id", "integer"), column("parent_id", "integer")],
            vec![
                primary_key_on("node_key", &["id"], include),
                reference_on("node_parent_fk", &["parent_id"], "app.node", &["id"]),
            ],
            vec![],
        )])
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["parent_id"])), @r"
    ALTER TABLE app.node DROP CONSTRAINT node_parent_fk;
    ALTER TABLE app.node DROP CONSTRAINT node_key;
    ALTER TABLE app.node ADD CONSTRAINT node_key PRIMARY KEY (id) INCLUDE (parent_id);
    ALTER TABLE app.node ADD CONSTRAINT node_parent_fk FOREIGN KEY (parent_id) REFERENCES app.node(id);
    ");
}

// Two foreign keys stand on one key: both drop before it, in the base
// model's order, and both are added back after it, in the same order.
#[test]
fn a_key_rebuilt_under_two_standing_foreign_keys_drops_and_re_adds_both_in_order() {
    let world = |include: &[&str]| {
        tables(vec![
            keyed_table(
                "parent",
                vec![column("id", "integer"), column("a", "integer")],
                vec![primary_key_on("parent_key", &["id"], include)],
                vec![],
            ),
            keyed_table(
                "child",
                vec![column("pid", "integer")],
                vec![reference_on("child_fk", &["pid"], "app.parent", &["id"])],
                vec![],
            ),
            keyed_table(
                "grandchild",
                vec![column("pid", "integer")],
                vec![reference_on(
                    "grandchild_fk",
                    &["pid"],
                    "app.parent",
                    &["id"],
                )],
                vec![],
            ),
        ])
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["a"])), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.grandchild DROP CONSTRAINT grandchild_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ALTER TABLE app.grandchild ADD CONSTRAINT grandchild_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// A compound key is matched by its columns as a set: a foreign key naming
// them in another order stands on it.
#[test]
fn a_compound_key_rebuilt_drops_a_foreign_key_naming_its_columns_in_any_order() {
    let world = |include: &[&str]| {
        tables(vec![
            keyed_table(
                "parent",
                vec![
                    column("id", "integer"),
                    column("a", "integer"),
                    column("b", "integer"),
                ],
                vec![primary_key_on("parent_key", &["id", "a"], include)],
                vec![],
            ),
            keyed_table(
                "child",
                vec![column("pa", "integer"), column("pid", "integer")],
                vec![reference_on(
                    "child_fk",
                    &["pa", "pid"],
                    "app.parent",
                    &["a", "id"],
                )],
                vec![],
            ),
        ])
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["b"])), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id, a) INCLUDE (b);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pa, pid) REFERENCES app.parent(a, id);
    ");
}

// A standing foreign key not yet valid and deferrable is added back as it
// stood: still NOT VALID, still DEFERRABLE INITIALLY DEFERRED.
#[test]
fn a_standing_foreign_key_is_added_back_not_valid_and_deferrable_as_it_stood() {
    let world = |include: &[&str]| {
        tables(vec![
            keyed_table(
                "parent",
                vec![column("id", "integer"), column("a", "integer")],
                vec![primary_key_on("parent_key", &["id"], include)],
                vec![],
            ),
            keyed_table(
                "child",
                vec![column("pid", "integer")],
                vec![constraint(
                    "child_fk",
                    ConstraintKind::ForeignKey {
                        columns: strings(&["pid"]),
                        referenced_table: reference("app.parent"),
                        referenced_columns: strings(&["id"]),
                        on_delete: DeleteAction::NoAction,
                        on_update: ReferentialAction::NoAction,
                        match_type: MatchType::Simple,
                        deferrability: Deferrability::Deferrable {
                            initially_deferred: true,
                        },
                        not_valid: true,
                    },
                )],
                vec![],
            ),
        ])
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["a"])), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id) DEFERRABLE INITIALLY DEFERRED NOT VALID;
    ");
}

// A table dropped while the key its foreign key referenced is rebuilt:
// the foreign key's own drop goes first, and the rebuild drops it no
// second time.
#[test]
fn a_key_rebuilt_while_its_referencing_table_is_dropped_leaves_the_foreign_key_to_its_drop() {
    let base = referenced_key(
        Backing::PrimaryKey,
        &[],
        ["child", "pid"],
        DeleteAction::NoAction,
    );
    let rebuilt = referenced_key(
        Backing::PrimaryKey,
        &["a"],
        ["child", "pid"],
        DeleteAction::NoAction,
    );
    let without_child = tables(
        rebuilt[0]
            .tables()
            .iter()
            .filter(|table| table.name().as_str() != "child")
            .cloned()
            .collect(),
    );
    insta::assert_snapshot!(script_between(&base, &without_child), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id) INCLUDE (a);
    DROP TABLE app.child;
    ");
}

// A unique index holding an expression backs no foreign key, even one
// naming its column entries: its rebuild leaves the foreign key standing.
#[test]
fn a_unique_expression_index_rebuilt_leaves_a_foreign_key_on_its_columns_standing() {
    let world = |include: &[&str]| {
        tables(vec![
            keyed_table(
                "parent",
                vec![column("id", "integer"), column("a", "integer")],
                vec![primary_key_on("parent_key", &["id"], &[])],
                vec![Index::new(
                    id("idx_parent_expr_key"),
                    name("parent_expr_key"),
                    true,
                    method("btree"),
                    vec![
                        on("id"),
                        IndexColumn::new(
                            ColumnOrExpression::Expression("a + 1".to_owned()),
                            None,
                            None,
                            None,
                            None,
                        ),
                    ],
                    strings(include),
                    false,
                    None,
                )],
            ),
            keyed_table(
                "child",
                vec![column("pid", "integer")],
                vec![reference_on("child_fk", &["pid"], "app.parent", &["id"])],
                vec![],
            ),
        ])
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["a"])), @r"
    DROP INDEX app.parent_expr_key;
    CREATE UNIQUE INDEX parent_expr_key ON app.parent USING btree (id, (a + 1)) INCLUDE (a);
    ");
}

/// `app.parent (id, a)` keyed by `constraints` and `indexes`, and
/// `app.child (pid)`, whose `child_fk` references `app.parent (id)`.
fn keys_under_a_standing_foreign_key(
    constraints: Vec<Constraint>,
    indexes: Vec<Index>,
) -> Vec<SchemaModel> {
    tables(vec![
        keyed_table(
            "parent",
            vec![column("id", "integer"), column("a", "integer")],
            constraints,
            indexes,
        ),
        keyed_table(
            "child",
            vec![column("pid", "integer")],
            vec![reference_on("child_fk", &["pid"], "app.parent", &["id"])],
            vec![],
        ),
    ])
}

/// A unique constraint `constraint_name` on `columns`.
fn unique_on(constraint_name: &str, columns: &[&str]) -> Constraint {
    constraint(
        constraint_name,
        ConstraintKind::Unique {
            columns: strings(columns),
            include: vec![],
            nulls_not_distinct: false,
            deferrability: Deferrability::NotDeferrable,
        },
    )
}

// A primary key demoted to a unique constraint under PostgreSQL's default
// names is a drop and a create: the foreign key standing on the dropped key
// drops before it and is added back once the new key and the drop have both
// run.
#[test]
fn a_key_dropped_under_a_standing_foreign_key_for_a_new_unique_constraint_re_adds_it() {
    insta::assert_snapshot!(script_between(
        &keys_under_a_standing_foreign_key(vec![primary_key_on("parent_pkey", &["id"], &[])], vec![]),
        &keys_under_a_standing_foreign_key(vec![unique_on("parent_id_key", &["id"])], vec![]),
    ), @r"
    ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// A primary key turned into a unique index of the same name is a drop and
// a create, the drop first since the name is the index's: the foreign key
// standing on the dropped key drops before it and is added back after the
// index is created.
#[test]
fn a_key_dropped_under_a_standing_foreign_key_for_a_unique_index_of_its_name_re_adds_it() {
    insta::assert_snapshot!(script_between(
        &keys_under_a_standing_foreign_key(vec![primary_key_on("parent_pkey", &["id"], &[])], vec![]),
        &keys_under_a_standing_foreign_key(
            vec![],
            vec![index("parent_pkey", true, "btree", vec![on("id")])],
        ),
    ), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    CREATE UNIQUE INDEX parent_pkey ON app.parent USING btree (id);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
    insta::assert_snapshot!(script_between(
        &keys_under_a_standing_foreign_key(
            vec![],
            vec![index("parent_pkey", true, "btree", vec![on("id")])],
        ),
        &keys_under_a_standing_foreign_key(vec![primary_key_on("parent_pkey", &["id"], &[])], vec![]),
    ), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    DROP INDEX app.parent_pkey;
    ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// A foreign key altered in place goes before the drop of the key it stood
// on, so the drop finds it, and adds it back, as its alter left it: under
// its new name, validated, or made deferrable.
#[test]
fn a_key_dropped_under_a_foreign_key_altered_in_place_re_adds_it_as_its_alter_left_it() {
    let world_deferred =
        |key: Constraint, fk_name: &str, not_valid: bool, deferrability: Deferrability| {
            tables(vec![
                keyed_table(
                    "parent",
                    vec![column("id", "integer"), column("a", "integer")],
                    vec![key],
                    vec![],
                ),
                keyed_table(
                    "child",
                    vec![column("pid", "integer")],
                    vec![named_constraint(
                        "con_child_fk",
                        fk_name,
                        ConstraintKind::ForeignKey {
                            columns: strings(&["pid"]),
                            referenced_table: reference("app.parent"),
                            referenced_columns: strings(&["id"]),
                            on_delete: DeleteAction::NoAction,
                            on_update: ReferentialAction::NoAction,
                            match_type: MatchType::Simple,
                            deferrability,
                            not_valid,
                        },
                    )],
                    vec![],
                ),
            ])
        };
    let world = |key: Constraint, fk_name: &str, not_valid: bool| {
        world_deferred(key, fk_name, not_valid, Deferrability::NotDeferrable)
    };
    insta::assert_snapshot!(script_between(
        &world_deferred(
            primary_key_on("parent_pkey", &["id"], &[]),
            "child_fk",
            false,
            Deferrability::NotDeferrable,
        ),
        &world_deferred(
            unique_on("parent_id_key", &["id"]),
            "child_fk",
            false,
            Deferrability::Deferrable {
                initially_deferred: true,
            },
        ),
    ), @r"
    ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);
    ALTER TABLE app.child ALTER CONSTRAINT child_fk DEFERRABLE INITIALLY DEFERRED;
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id) DEFERRABLE INITIALLY DEFERRED;
    ");
    insta::assert_snapshot!(script_between(
        &world(primary_key_on("parent_pkey", &["id"], &[]), "child_fk", true),
        &world(unique_on("parent_id_key", &["id"]), "child_fk2", false),
    ), @r"
    ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);
    ALTER TABLE app.child RENAME CONSTRAINT child_fk TO child_fk2;
    ALTER TABLE app.child VALIDATE CONSTRAINT child_fk2;
    ALTER TABLE app.child DROP CONSTRAINT child_fk2;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    ALTER TABLE app.child ADD CONSTRAINT child_fk2 FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// A key dropped while another key the change set keeps backs the same
// columns: the standing foreign key is added back right after the drop.
#[test]
fn a_key_dropped_beside_a_kept_key_on_its_columns_re_adds_the_foreign_key_at_once() {
    insta::assert_snapshot!(script_between(
        &keys_under_a_standing_foreign_key(
            vec![primary_key_on("parent_pkey", &["id"], &[]), unique_on("parent_id_key", &["id"])],
            vec![],
        ),
        &keys_under_a_standing_foreign_key(vec![unique_on("parent_id_key", &["id"])], vec![]),
    ), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// Several keys on one table's columns dropped, rebuilt, and created in one
// change set: each foreign key standing on those columns drops once, before
// the first of them, and is added back once, after the last.
#[test]
fn keys_replaced_together_on_one_column_set_drop_and_re_add_the_foreign_key_once() {
    let unique_index = || index("parent_pkey", true, "btree", vec![on("id")]);
    let unique_include = |include: &[&str]| {
        constraint(
            "parent_id_key",
            ConstraintKind::Unique {
                columns: strings(&["id"]),
                include: strings(include),
                nulls_not_distinct: false,
                deferrability: Deferrability::NotDeferrable,
            },
        )
    };
    let both = || {
        keys_under_a_standing_foreign_key(
            vec![
                primary_key_on("parent_pkey", &["id"], &[]),
                unique_on("parent_id_key", &["id"]),
            ],
            vec![],
        )
    };
    insta::assert_snapshot!(script_between(
        &both(),
        &keys_under_a_standing_foreign_key(vec![], vec![unique_index()]),
    ), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    ALTER TABLE app.parent DROP CONSTRAINT parent_id_key;
    CREATE UNIQUE INDEX parent_pkey ON app.parent USING btree (id);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
    insta::assert_snapshot!(script_between(
        &both(),
        &keys_under_a_standing_foreign_key(vec![unique_include(&["a"])], vec![unique_index()]),
    ), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_id_key;
    ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id) INCLUDE (a);
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    CREATE UNIQUE INDEX parent_pkey ON app.parent USING btree (id);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ");
}

// A key rebuilt and a new key on the same columns created after it: the
// rebuild leaves a key standing, so the foreign key is added back right
// after it, not after the create.
#[test]
fn a_key_rebuilt_before_a_new_key_on_its_columns_re_adds_the_foreign_key_after_the_rebuild() {
    insta::assert_snapshot!(script_between(
        &keys_under_a_standing_foreign_key(vec![primary_key_on("parent_pkey", &["id"], &[])], vec![]),
        &keys_under_a_standing_foreign_key(
            vec![
                primary_key_on("parent_pkey", &["id"], &["a"]),
                unique_on("parent_id_key", &["id"]),
            ],
            vec![],
        ),
    ), @r"
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
    ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id) INCLUDE (a);
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.parent(id);
    ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);
    ");
}

// A primary key turned into a unique index of its name while the foreign
// key standing on it is renamed in place has no order: the rename follows
// the index, which follows the key's drop for its name, and precedes that
// drop, which PostgreSQL refuses while the foreign key stands. The
// foreign key's alter is not deferrable, so the cycle stands.
#[test]
fn a_key_turned_into_an_index_of_its_name_under_a_renamed_foreign_key_does_not_order() {
    let world = |constraints: Vec<Constraint>, indexes: Vec<Index>, fk_name: &str| {
        tables(vec![
            keyed_table(
                "parent",
                vec![column("id", "integer"), column("a", "integer")],
                constraints,
                indexes,
            ),
            keyed_table(
                "child",
                vec![column("pid", "integer")],
                vec![named_constraint(
                    "con_child_fk",
                    fk_name,
                    foreign_key(
                        &["pid"],
                        "app.parent",
                        &["id"],
                        DeleteAction::NoAction,
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                )],
                vec![],
            ),
        ])
    };
    let base = world(
        vec![primary_key_on("parent_pkey", &["id"], &[])],
        vec![],
        "child_fk",
    );
    let target = world(
        vec![],
        vec![index("parent_pkey", true, "btree", vec![on("id")])],
        "child_fk2",
    );
    let error = order(diff(&base, &[], &target, &[]), &base, &[], &target, &[]).expect_err(
        "the foreign key's rename, the key's drop, and the index's create form a cycle",
    );
    let named: Vec<&str> = error.cycle().iter().map(|i| i.name().as_str()).collect();
    assert_eq!(named, ["parent_pkey", "parent_pkey", "child_fk2"]);
}

// A partial unique index backs no foreign key: its rebuild leaves the
// foreign key on its columns standing.
#[test]
fn a_partial_unique_index_rebuilt_leaves_a_foreign_key_on_its_columns_standing() {
    let world = |include: &[&str]| {
        keys_under_a_standing_foreign_key(
            vec![primary_key_on("parent_pkey", &["id"], &[])],
            vec![Index::new(
                id("idx_parent_positive_key"),
                name("parent_positive_key"),
                true,
                method("btree"),
                vec![on("id")],
                strings(include),
                false,
                Some("a > 0".to_owned()),
            )],
        )
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["a"])), @r"
    DROP INDEX app.parent_positive_key;
    CREATE UNIQUE INDEX parent_positive_key ON app.parent USING btree (id) INCLUDE (a) WHERE a > 0;
    ");
}

// A partition's clone of its parent's unique index emits nothing when the
// parent's is rebuilt, and drops and adds back no foreign key: what stands
// on the clone is left as it is (PostgreSQL then refuses the parent's
// `DROP INDEX`, an unhandled dependency across the partition tree).
#[test]
fn a_cloned_unique_index_rebuilt_emits_no_foreign_key_statement() {
    let world = |include: &[&str]| {
        let key = |index_name: &str| {
            Index::new(
                id(&format!("idx_{index_name}")),
                name(index_name),
                true,
                method("btree"),
                vec![on("id")],
                strings(include),
                false,
                None,
            )
        };
        let columns = || vec![column("id", "integer"), column("a", "integer")];
        let parent = Table::new(
            id("tbl_p"),
            name("p"),
            None,
            false,
            columns(),
            vec![],
            vec![key("p_id_key")],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                strings(&["id"]),
            )),
            None,
        );
        let partition = Table::new(
            id("tbl_p1"),
            name("p1"),
            None,
            false,
            columns(),
            vec![],
            vec![key("p1_id_idx")],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            Some(PartitionMembership::new(
                reference("app.p"),
                "FOR VALUES FROM (1) TO (10)",
                false,
            )),
        );
        let child = keyed_table(
            "child",
            vec![column("pid", "integer")],
            vec![reference_on("child_fk", &["pid"], "app.p1", &["id"])],
            vec![],
        );
        tables(vec![parent, partition, child])
    };
    insta::assert_snapshot!(script_between(&world(&[]), &world(&["a"])), @r"
    DROP INDEX app.p_id_key;
    CREATE UNIQUE INDEX p_id_key ON app.p USING btree (id) INCLUDE (a);
    ");
}

// A partition's own key replaced by its clone of a new unique index of its
// parent, which the parent's create makes: the foreign key standing on the
// partition's key drops before it and is added back after it, once the
// parent's index stands.
#[test]
fn a_partition_key_replaced_by_a_cloned_index_re_adds_the_foreign_key_after_its_drop() {
    let world = |own_key: bool| {
        let columns = || vec![column("id", "integer"), column("a", "integer")];
        let key = |index_name: &str| index(index_name, true, "btree", vec![on("id")]);
        let parent = Table::new(
            id("tbl_p"),
            name("p"),
            None,
            false,
            columns(),
            vec![],
            if own_key {
                vec![]
            } else {
                vec![key("p_id_key")]
            },
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                strings(&["id"]),
            )),
            None,
        );
        let partition = Table::new(
            id("tbl_p1"),
            name("p1"),
            None,
            false,
            columns(),
            if own_key {
                vec![unique_on("p1_own_key", &["id"])]
            } else {
                vec![]
            },
            if own_key {
                vec![]
            } else {
                vec![key("p1_id_idx")]
            },
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            Some(PartitionMembership::new(
                reference("app.p"),
                "FOR VALUES FROM (1) TO (10)",
                false,
            )),
        );
        let child = keyed_table(
            "child",
            vec![column("pid", "integer")],
            vec![reference_on("child_fk", &["pid"], "app.p1", &["id"])],
            vec![],
        );
        tables(vec![parent, partition, child])
    };
    insta::assert_snapshot!(script_between(&world(true), &world(false)), @r"
    CREATE UNIQUE INDEX p_id_key ON app.p USING btree (id);
    ALTER TABLE app.child DROP CONSTRAINT child_fk;
    ALTER TABLE app.p1 DROP CONSTRAINT p1_own_key;
    ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY (pid) REFERENCES app.p1(id);
    ");
}

#[test]
fn an_index_is_renamed_in_place_or_rebuilt_for_a_new_definition() {
    let of = |index_name: &str, column_name: &str| {
        tables(vec![keyed_table(
            "t",
            vec![column("a", "integer"), column("b", "integer")],
            vec![],
            vec![Index::new(
                id("idx_i"),
                name(index_name),
                false,
                method("btree"),
                vec![on(column_name)],
                vec![],
                false,
                None,
            )],
        )])
    };
    insta::assert_snapshot!(script_between(&of("i", "a"), &of("j", "a")), @"ALTER INDEX app.i RENAME TO j;");
    insta::assert_snapshot!(script_between(&of("i", "a"), &of("j", "b")), @r"
    DROP INDEX app.i;
    CREATE INDEX j ON app.t USING btree (b);
    ");
}

#[test]
fn a_trigger_is_renamed_disabled_and_commented_in_place_or_rebuilt() {
    let of =
        |trigger_name: &str, events: Vec<TriggerEvent>, enabled: bool, comment: Option<&str>| {
            let fired = Trigger::new(
                id("trg_a"),
                name(trigger_name),
                TriggerTiming::After,
                events,
                TriggerLevel::Row,
                reference("app.audit"),
                vec![],
                None,
                None,
                None,
                None,
                enabled,
                None,
                comment.map(str::to_owned),
            );
            tables(vec![triggered_table(
                "t",
                vec![column("a", "integer")],
                vec![fired],
            )])
        };
    insta::assert_snapshot!(
        script_between(
            &of("a", vec![TriggerEvent::Insert], true, None),
            &of("b", vec![TriggerEvent::Insert], false, Some("Audit")),
        ),
        @r"
    ALTER TRIGGER a ON app.t RENAME TO b;
    ALTER TABLE app.t DISABLE TRIGGER b;
    COMMENT ON TRIGGER b ON app.t IS 'Audit';
    "
    );
    insta::assert_snapshot!(
        script_between(
            &of("b", vec![TriggerEvent::Insert], false, None),
            &of("b", vec![TriggerEvent::Insert], true, None),
        ),
        @"ALTER TABLE app.t ENABLE TRIGGER b;"
    );
    insta::assert_snapshot!(
        script_between(
            &of("a", vec![TriggerEvent::Insert], true, None),
            &of("a", vec![TriggerEvent::Insert, TriggerEvent::Update], true, None),
        ),
        @r"
    DROP TRIGGER a ON app.t;
    CREATE TRIGGER a AFTER INSERT OR UPDATE ON app.t FOR EACH ROW EXECUTE FUNCTION app.audit();
    "
    );
}

#[test]
fn a_trigger_whose_function_is_only_renamed_is_not_rebuilt() {
    let world = |function_name: &str| {
        let fired = trigger(
            "a",
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            &format!("app.{function_name}"),
        );
        app(Contents {
            tables: vec![triggered_table(
                "t",
                vec![column("a", "integer")],
                vec![fired],
            )],
            functions: vec![function(
                "fn_audit",
                function_name,
                vec![],
                "trigger",
                "plpgsql",
                "BEGIN RETURN NEW; END",
            )],
            ..Contents::default()
        })
    };
    insta::assert_snapshot!(
        script_between(&world("audit"), &world("log")),
        @"ALTER FUNCTION app.audit() RENAME TO log;"
    );
}

#[test]
fn a_policy_alters_its_clauses_in_place_or_is_rebuilt_for_a_new_command() {
    let of = |policy_name: &str, command, roles: &[&str], using: Option<&str>| {
        tables(vec![faceted_table(
            "t",
            Facets {
                policies: vec![policy("pol_p", policy_name, command, roles, using)],
                ..Facets::of(vec![column("a", "integer")])
            },
        )])
    };
    insta::assert_snapshot!(
        script_between(
            &of("p", PolicyCommand::All, &["staff"], Some("(a > 0)")),
            &of("q", PolicyCommand::All, &[], Some("true")),
        ),
        @r"
    ALTER POLICY p ON app.t RENAME TO q;
    ALTER POLICY q ON app.t TO PUBLIC USING (true);
    "
    );
    insta::assert_snapshot!(
        script_between(
            &of("p", PolicyCommand::All, &[], Some("true")),
            &of("p", PolicyCommand::Select, &[], Some("true")),
        ),
        @r"
    DROP POLICY p ON app.t;
    CREATE POLICY p ON app.t FOR SELECT USING (true);
    "
    );
    insta::assert_snapshot!(
        script_between(
            &of("p", PolicyCommand::All, &[], Some("true")),
            &of("p", PolicyCommand::All, &[], None),
        ),
        @r"
    DROP POLICY p ON app.t;
    CREATE POLICY p ON app.t;
    "
    );
}

#[test]
fn a_policy_alters_its_check_in_place_or_is_rebuilt_when_it_loses_it() {
    let of = |with_check: Option<&str>| {
        tables(vec![faceted_table(
            "t",
            Facets {
                policies: vec![RlsPolicy::new(
                    id("pol_p"),
                    name("p"),
                    true,
                    PolicyCommand::All,
                    vec![],
                    Some("true".to_owned()),
                    with_check.map(str::to_owned),
                    None,
                )],
                ..Facets::of(vec![column("a", "integer")])
            },
        )])
    };
    insta::assert_snapshot!(
        script_between(&of(Some("(a > 0)")), &of(Some("(a > 1)"))),
        @"ALTER POLICY p ON app.t WITH CHECK ((a > 1));"
    );
    insta::assert_snapshot!(
        script_between(&of(Some("(a > 0)")), &of(None)),
        @r"
    DROP POLICY p ON app.t;
    CREATE POLICY p ON app.t USING (true);
    "
    );
}

#[test]
fn a_view_is_replaced_in_place_or_rebuilt_when_its_columns_change() {
    let of = |view_name: &str, columns: Vec<ViewColumn>, query: &str, comment: Option<&str>| {
        app(Contents {
            views: vec![View::new(
                id("vw_v"),
                name(view_name),
                columns,
                definition(query),
                vec![],
                None,
                false,
                false,
                comment.map(str::to_owned),
            )],
            ..Contents::default()
        })
    };
    let base = of(
        "v",
        vec![view_column("id", "integer", Some("Id"))],
        " SELECT 1 AS id;",
        None,
    );
    let widened = of(
        "w",
        vec![
            view_column("id", "integer", None),
            view_column("label", "text", Some("Label")),
        ],
        " SELECT 1 AS id,\n    'x'::text AS label;",
        Some("Widened"),
    );
    insta::assert_snapshot!(script_between(&base, &widened), @r"
    ALTER VIEW app.v RENAME TO w;
    CREATE OR REPLACE VIEW app.w AS
     SELECT 1 AS id,
        'x'::text AS label;
    COMMENT ON VIEW app.w IS 'Widened';
    COMMENT ON COLUMN app.w.id IS NULL;
    COMMENT ON COLUMN app.w.label IS 'Label';
    ");
    let retyped = of(
        "v",
        vec![view_column("id", "bigint", Some("Id"))],
        " SELECT 1::bigint AS id;",
        None,
    );
    insta::assert_snapshot!(script_between(&base, &retyped), @r"
    DROP VIEW app.v;
    CREATE VIEW app.v AS
     SELECT 1::bigint AS id;
    COMMENT ON COLUMN app.v.id IS 'Id';
    ");
}

#[test]
fn a_view_is_replaced_for_each_option_alone() {
    let of = |options| {
        app(Contents {
            views: vec![view(
                "v",
                vec![view_column("id", "integer", None)],
                " SELECT 1 AS id;",
                &[],
                options,
                None,
            )],
            ..Contents::default()
        })
    };
    let base = of((None, false, false));
    insta::assert_snapshot!(script_between(&base, &of((None, true, false))), @r"
    CREATE OR REPLACE VIEW app.v WITH (security_barrier=true) AS
     SELECT 1 AS id;
    ");
    insta::assert_snapshot!(script_between(&base, &of((None, false, true))), @r"
    CREATE OR REPLACE VIEW app.v WITH (security_invoker=true) AS
     SELECT 1 AS id;
    ");
    insta::assert_snapshot!(script_between(&base, &of((Some(CheckOption::Local), false, false))), @r"
    CREATE OR REPLACE VIEW app.v AS
     SELECT 1 AS id WITH LOCAL CHECK OPTION;
    ");
}

/// A table `item` holding `id` and, when `snapshot`, a column typed by the
/// view `v`, which reads `item`.
pub(super) fn reading_world(
    view_columns: Vec<ViewColumn>,
    query: &str,
    snapshot: bool,
    with_view: bool,
) -> Vec<SchemaModel> {
    let mut columns = vec![column("id", "integer")];
    if snapshot {
        columns.push(column("snap", "app.v"));
    }
    let views = if with_view {
        vec![view(
            "v",
            view_columns,
            query,
            &["app.item"],
            (None, false, false),
            None,
        )]
    } else {
        vec![]
    };
    app(Contents {
        tables: vec![table("item", columns)],
        views,
        ..Contents::default()
    })
}

#[test]
fn a_deferred_view_alter_opens_with_its_target_columns_as_placeholders() {
    let base = reading_world(
        vec![view_column("id", "integer", None)],
        " SELECT item.id\n   FROM app.item;",
        false,
        true,
    );
    let target = reading_world(
        vec![
            view_column("id", "integer", None),
            view_column("n", "bigint", None),
        ],
        " SELECT item.id,\n    1::bigint AS n\n   FROM app.item;",
        true,
        true,
    );
    let ordered = order(diff(&base, &[], &target, &[]), &base, &[], &target, &[]).unwrap();
    assert_eq!(ordered.deferred_closings().len(), 1);
    insta::assert_snapshot!(emit(&ordered, &base, &[], &target, &[]), @r"
    CREATE OR REPLACE VIEW app.v AS SELECT NULL::integer AS id, NULL::bigint AS n;
    ALTER TABLE app.item ADD COLUMN snap app.v;
    CREATE OR REPLACE VIEW app.v AS
     SELECT item.id,
        1::bigint AS n
       FROM app.item;
    ");
    let retyped = reading_world(
        vec![view_column("id", "bigint", None)],
        " SELECT item.id::bigint AS id\n   FROM app.item;",
        true,
        true,
    );
    let ordered = order(diff(&base, &[], &retyped, &[]), &base, &[], &retyped, &[]).unwrap();
    assert_eq!(ordered.deferred_closings().len(), 1);
    insta::assert_snapshot!(emit(&ordered, &base, &[], &retyped, &[]), @r"
    DROP VIEW app.v;
    CREATE VIEW app.v AS SELECT NULL::bigint AS id;
    ALTER TABLE app.item ADD COLUMN snap app.v;
    CREATE OR REPLACE VIEW app.v AS
     SELECT item.id::bigint AS id
       FROM app.item;
    ");
}

#[test]
fn a_deferred_view_drop_opens_by_reading_nothing_and_closes_by_dropping() {
    let base = reading_world(
        vec![view_column("id", "integer", None)],
        " SELECT item.id\n   FROM app.item;",
        true,
        true,
    );
    let target = reading_world(vec![], "", false, false);
    let ordered = order(diff(&base, &[], &target, &[]), &base, &[], &target, &[]).unwrap();
    assert_eq!(ordered.deferred_closings().len(), 1);
    insta::assert_snapshot!(emit(&ordered, &base, &[], &target, &[]), @r"
    CREATE OR REPLACE VIEW app.v AS SELECT NULL::integer AS id;
    ALTER TABLE app.item DROP COLUMN snap;
    DROP VIEW app.v;
    ");
}

#[test]
fn a_materialized_view_is_refreshed_renamed_or_rebuilt_with_its_indexes() {
    let of = |view_name: &str, query: &str, populated: bool, indexes: Vec<Index>| {
        app(Contents {
            materialized_views: vec![MaterializedView::new(
                id("mv_m"),
                name(view_name),
                vec![view_column("id", "integer", None)],
                definition(query),
                vec![],
                populated,
                indexes,
                None,
            )],
            ..Contents::default()
        })
    };
    let kept = || index("m_idx", false, "btree", vec![on("id")]);
    let base = of("m", " SELECT 1 AS id;", true, vec![kept()]);
    insta::assert_snapshot!(script_between(&base, &of("n", " SELECT 1 AS id;", false, vec![kept()])), @r"
    ALTER MATERIALIZED VIEW app.m RENAME TO n;
    REFRESH MATERIALIZED VIEW app.n WITH NO DATA;
    ");
    let rebuilt = of(
        "m",
        " SELECT 2 AS id;",
        true,
        vec![kept(), index("m_new", true, "btree", vec![on("id")])],
    );
    insta::assert_snapshot!(script_between(&base, &rebuilt), @r"
    DROP MATERIALIZED VIEW app.m;
    CREATE MATERIALIZED VIEW app.m AS
     SELECT 2 AS id;
    CREATE INDEX m_idx ON app.m USING btree (id);
    CREATE UNIQUE INDEX m_new ON app.m USING btree (id);
    ");
}

fn routine_world(functions: Vec<Function>) -> Vec<SchemaModel> {
    app(Contents {
        functions,
        ..Contents::default()
    })
}

#[test]
fn a_function_is_renamed_replaced_or_commented_in_place() {
    let base = routine_world(vec![function(
        "fn_f",
        "f",
        vec![argument(Some("n"), "integer", ArgumentMode::In, None)],
        "integer",
        "sql",
        "SELECT n",
    )]);
    let target = routine_world(vec![Function::new(
        id("fn_f"),
        name("g"),
        vec![argument(Some("n"), "integer", ArgumentMode::In, Some("1"))],
        data_type("integer"),
        false,
        language("sql"),
        Volatility::Immutable,
        RoutineSecurity::Invoker,
        vec![],
        false,
        ParallelSafety::Unsafe,
        false,
        100.0,
        0.0,
        body("SELECT n + 1"),
        Some("Next".to_owned()),
    )]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER FUNCTION app.f(integer) RENAME TO g;
    CREATE OR REPLACE FUNCTION app.g(n integer DEFAULT 1) RETURNS integer LANGUAGE sql IMMUTABLE AS $function$SELECT n + 1$function$;
    COMMENT ON FUNCTION app.g(integer) IS 'Next';
    ");
}

/// The attributes a replaceable function or procedure alter compares,
/// each set to PostgreSQL's default but where a test changes it.
#[derive(Clone)]
struct Attributes {
    default: Option<&'static str>,
    language: &'static str,
    volatility: Volatility,
    security: RoutineSecurity,
    config: Vec<String>,
    strict: bool,
    parallel: ParallelSafety,
    leakproof: bool,
    cost: f64,
    rows: f64,
    source: &'static str,
}

impl Attributes {
    fn plain() -> Self {
        Self {
            default: None,
            language: "sql",
            volatility: Volatility::Volatile,
            security: RoutineSecurity::Invoker,
            config: vec![],
            strict: false,
            parallel: ParallelSafety::Unsafe,
            leakproof: false,
            cost: 100.0,
            rows: 1000.0,
            source: "SELECT 1",
        }
    }

    /// A set-returning function `f(n integer)` with these attributes.
    fn function(&self) -> Vec<SchemaModel> {
        routine_world(vec![Function::new(
            id("fn_f"),
            name("f"),
            vec![argument(
                Some("n"),
                "integer",
                ArgumentMode::In,
                self.default,
            )],
            data_type("integer"),
            true,
            language(self.language),
            self.volatility,
            self.security,
            self.config.clone(),
            self.strict,
            self.parallel,
            self.leakproof,
            self.cost,
            self.rows,
            body(self.source),
            None,
        )])
    }

    /// A procedure `p(n integer)` with these attributes.
    fn procedure(&self) -> Vec<SchemaModel> {
        app(Contents {
            procedures: vec![Procedure::new(
                id("prc_p"),
                name("p"),
                vec![argument(
                    Some("n"),
                    "integer",
                    ArgumentMode::In,
                    self.default,
                )],
                language(self.language),
                self.security,
                self.config.clone(),
                body(self.source),
                None,
            )],
            ..Contents::default()
        })
    }
}

#[test]
fn a_function_is_replaced_for_each_attribute_alone() {
    let base = Attributes::plain();
    let changed = |change: fn(&mut Attributes)| {
        let mut attributes = Attributes::plain();
        change(&mut attributes);
        script_between(&base.function(), &attributes.function())
    };
    insta::assert_snapshot!(changed(|a| a.default = Some("1")), @"CREATE OR REPLACE FUNCTION app.f(n integer DEFAULT 1) RETURNS SETOF integer LANGUAGE sql AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.language = "plpgsql"), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE plpgsql AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.volatility = Volatility::Stable), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql STABLE AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.security = RoutineSecurity::Definer), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql SECURITY DEFINER AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.config = vec!["work_mem=64MB".to_owned()]), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql SET work_mem TO '64MB' AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.strict = true), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql STRICT AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.parallel = ParallelSafety::Safe), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql PARALLEL SAFE AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.leakproof = true), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql LEAKPROOF AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.cost = 5.0), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql COST 5 AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.rows = 10.0), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql ROWS 10 AS $function$SELECT 1$function$;");
    insta::assert_snapshot!(changed(|a| a.source = "SELECT 2"), @"CREATE OR REPLACE FUNCTION app.f(n integer) RETURNS SETOF integer LANGUAGE sql AS $function$SELECT 2$function$;");
}

#[test]
fn a_procedure_is_renamed_or_replaced_for_each_attribute_alone() {
    let base = Attributes::plain();
    let changed = |change: fn(&mut Attributes)| {
        let mut attributes = Attributes::plain();
        change(&mut attributes);
        script_between(&base.procedure(), &attributes.procedure())
    };
    insta::assert_snapshot!(changed(|a| a.default = Some("1")), @"CREATE OR REPLACE PROCEDURE app.p(n integer DEFAULT 1) LANGUAGE sql AS $procedure$SELECT 1$procedure$;");
    insta::assert_snapshot!(changed(|a| a.language = "plpgsql"), @"CREATE OR REPLACE PROCEDURE app.p(n integer) LANGUAGE plpgsql AS $procedure$SELECT 1$procedure$;");
    insta::assert_snapshot!(changed(|a| a.security = RoutineSecurity::Definer), @"CREATE OR REPLACE PROCEDURE app.p(n integer) LANGUAGE sql SECURITY DEFINER AS $procedure$SELECT 1$procedure$;");
    insta::assert_snapshot!(changed(|a| a.config = vec!["work_mem=64MB".to_owned()]), @"CREATE OR REPLACE PROCEDURE app.p(n integer) LANGUAGE sql SET work_mem TO '64MB' AS $procedure$SELECT 1$procedure$;");
    insta::assert_snapshot!(changed(|a| a.source = "SELECT 2"), @"CREATE OR REPLACE PROCEDURE app.p(n integer) LANGUAGE sql AS $procedure$SELECT 2$procedure$;");
    let renamed = app(Contents {
        procedures: vec![Procedure::new(
            id("prc_p"),
            name("q"),
            vec![argument(Some("n"), "integer", ArgumentMode::In, None)],
            language("sql"),
            RoutineSecurity::Invoker,
            vec![],
            body("SELECT 1"),
            None,
        )],
        ..Contents::default()
    });
    insta::assert_snapshot!(
        script_between(&base.procedure(), &renamed),
        @"ALTER PROCEDURE app.p(integer) RENAME TO q;"
    );
}

#[test]
fn a_function_whose_signature_or_result_changes_is_dropped_and_created() {
    let of = |argument_type: &str, returns: &str| {
        routine_world(vec![function(
            "fn_f",
            "f",
            vec![argument(Some("n"), argument_type, ArgumentMode::In, None)],
            returns,
            "sql",
            "SELECT 1",
        )])
    };
    insta::assert_snapshot!(script_between(&of("integer", "integer"), &of("integer", "bigint")), @r"
    DROP FUNCTION app.f(integer);
    CREATE FUNCTION app.f(n integer) RETURNS bigint LANGUAGE sql AS $function$SELECT 1$function$;
    ");
    insta::assert_snapshot!(script_between(&of("integer", "integer"), &of("bigint", "integer")), @r"
    DROP FUNCTION app.f(integer);
    CREATE FUNCTION app.f(n bigint) RETURNS integer LANGUAGE sql AS $function$SELECT 1$function$;
    ");
}

#[test]
fn an_overloaded_function_is_replaced_by_its_own_signature() {
    let of = |text_body: &str| {
        routine_world(vec![
            function(
                "fn_a",
                "f",
                vec![argument(None, "integer", ArgumentMode::In, None)],
                "integer",
                "sql",
                "SELECT 1",
            ),
            function(
                "fn_b",
                "f",
                vec![argument(None, "text", ArgumentMode::In, None)],
                "integer",
                "sql",
                text_body,
            ),
        ])
    };
    insta::assert_snapshot!(
        script_between(&of("SELECT 2"), &of("SELECT 3")),
        @"CREATE OR REPLACE FUNCTION app.f(text) RETURNS integer LANGUAGE sql AS $function$SELECT 3$function$;"
    );
}

#[test]
fn a_procedure_is_replaced_and_another_dropped() {
    let procedure = |procedure_id: &str, procedure_name: &str, source: &str| {
        Procedure::new(
            id(procedure_id),
            name(procedure_name),
            vec![argument(None, "integer", ArgumentMode::In, None)],
            language("sql"),
            RoutineSecurity::Invoker,
            vec![],
            body(source),
            None,
        )
    };
    let base = app(Contents {
        procedures: vec![
            procedure("prc_p", "p", "SELECT 1"),
            procedure("prc_q", "q", "SELECT 1"),
        ],
        ..Contents::default()
    });
    let target = app(Contents {
        procedures: vec![procedure("prc_p", "p", "SELECT 2")],
        ..Contents::default()
    });
    insta::assert_snapshot!(script_between(&base, &target), @r"
    CREATE OR REPLACE PROCEDURE app.p(integer) LANGUAGE sql AS $procedure$SELECT 2$procedure$;
    DROP PROCEDURE app.q(integer);
    ");
}

#[test]
fn a_dropped_schema_drops_its_objects_and_their_members_but_their_columns() {
    let item = table_with(
        "tbl_t",
        "t",
        vec![column("id", "bigint"), column("a", "integer")],
        vec![constraint("t_check", check("a > 0", false, false))],
        vec![index("t_idx", false, "btree", vec![on("a")])],
        vec![trigger(
            "tr",
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            "gone.f",
        )],
        vec![policy("pol_p", "p", PolicyCommand::All, &[], Some("true"))],
    );
    let gone = SchemaModel::new(
        id("sch_gone"),
        name("gone"),
        None,
        vec![
            standalone_sequence("t_id_seq", Some("gone.t.id"), None),
            standalone_sequence("free", None, None),
        ],
        vec![enum_of("enm_e", "e", &["a"], None)],
        vec![domain_of("integer", false, None, vec![])],
        vec![composite_of(&[("a", "integer", None)])],
        vec![item],
        vec![view(
            "v",
            vec![view_column("x", "integer", None)],
            " SELECT 1 AS x;",
            &[],
            (None, false, false),
            None,
        )],
        vec![materialized(
            "m",
            " SELECT 1 AS id;",
            true,
            vec![index("m_idx", false, "btree", vec![on("id")])],
            None,
        )],
        vec![function(
            "fn_f",
            "f",
            vec![],
            "trigger",
            "plpgsql",
            "BEGIN RETURN NEW; END",
        )],
        vec![],
    );
    insta::assert_snapshot!(script_between(&[gone], &[]), @r"
    DROP INDEX gone.m_idx;
    DROP MATERIALIZED VIEW gone.m;
    DROP VIEW gone.v;
    DROP POLICY p ON gone.t;
    DROP TRIGGER tr ON gone.t;
    DROP FUNCTION gone.f();
    DROP INDEX gone.t_idx;
    ALTER TABLE gone.t DROP CONSTRAINT t_check;
    DROP TABLE gone.t;
    DROP TYPE gone.c;
    DROP DOMAIN gone.d;
    DROP TYPE gone.e;
    DROP SEQUENCE gone.free;
    DROP SCHEMA gone;
    ");
}

#[test]
fn a_dropped_tables_column_typed_by_a_type_dropped_with_it_is_dropped_first() {
    let enums = SchemaModel::new(
        id("sch_b"),
        name("b"),
        None,
        vec![],
        vec![enum_of("enm_e", "e", &["x"], None)],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
    );
    let users = schema(
        "a",
        None,
        vec![table(
            "t",
            vec![column("id", "integer"), column("c", "b.e")],
        )],
    );
    insta::assert_snapshot!(script_between(&[enums, users], &[]), @r"
    ALTER TABLE a.t DROP COLUMN c;
    DROP TYPE b.e;
    DROP SCHEMA b;
    DROP TABLE a.t;
    DROP SCHEMA a;
    ");
}

#[test]
fn members_dropped_from_a_table_that_stays_are_dropped_alone() {
    let base = tables(vec![table_with(
        "tbl_t",
        "t",
        vec![column("a", "integer"), column("c", "integer")],
        vec![constraint("ck", check("a > 0", false, false))],
        vec![index("i", false, "btree", vec![on("a")])],
        vec![trigger(
            "tr",
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            "app.f",
        )],
        vec![policy("pol_p", "p", PolicyCommand::All, &[], Some("true"))],
    )]);
    let target = tables(vec![table("t", vec![column("a", "integer")])]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t DROP CONSTRAINT ck;
    DROP INDEX app.i;
    DROP TRIGGER tr ON app.t;
    DROP POLICY p ON app.t;
    ALTER TABLE app.t DROP COLUMN c;
    ");
}

#[test]
fn a_sequence_owned_by_a_dropped_column_goes_with_it() {
    let base = app(Contents {
        sequences: vec![standalone_sequence("s", Some("app.t.c"), None)],
        tables: vec![table(
            "t",
            vec![column("a", "integer"), column("c", "bigint")],
        )],
        ..Contents::default()
    });
    let target = tables(vec![table("t", vec![column("a", "integer")])]);
    insta::assert_snapshot!(script_between(&base, &target), @"ALTER TABLE app.t DROP COLUMN c;");
}

#[test]
fn what_a_partition_takes_from_its_parent_is_dropped_with_the_parents() {
    let world = |held: bool| {
        let parent = Table::new(
            id("tbl_p"),
            name("p"),
            None,
            false,
            if held {
                vec![column("k", "integer"), column("x", "integer")]
            } else {
                vec![column("k", "integer")]
            },
            if held {
                vec![constraint("ck", check("k > 0", false, false))]
            } else {
                vec![]
            },
            if held {
                vec![index("p_k_idx", false, "btree", vec![on("k")])]
            } else {
                vec![]
            },
            if held {
                vec![trigger(
                    "tr",
                    TriggerTiming::After,
                    vec![TriggerEvent::Insert],
                    TriggerLevel::Row,
                    "app.f",
                )]
            } else {
                vec![]
            },
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(PartitionStrategy::List, strings(&["k"]))),
            None,
        );
        let partition = Table::new(
            id("tbl_c"),
            name("c"),
            None,
            false,
            if held {
                vec![column("k", "integer"), column("x", "integer")]
            } else {
                vec![column("k", "integer")]
            },
            if held {
                vec![named_constraint(
                    "con_cck",
                    "ck",
                    check("k > 0", false, false),
                )]
            } else {
                vec![]
            },
            if held {
                vec![index("c_k_idx", false, "btree", vec![on("k")])]
            } else {
                vec![]
            },
            if held {
                vec![named_trigger("trg_ctr", "tr")]
            } else {
                vec![]
            },
            RowSecurity::new(false, false),
            vec![],
            None,
            member_of("app.p", "DEFAULT"),
        );
        tables(vec![parent, partition])
    };
    insta::assert_snapshot!(script_between(&world(true), &world(false)), @r"
    ALTER TABLE app.p DROP CONSTRAINT ck;
    DROP INDEX app.p_k_idx;
    DROP TRIGGER tr ON app.p;
    ALTER TABLE app.p DROP COLUMN x;
    ");
}

fn named_trigger(trigger_id: &str, trigger_name: &str) -> Trigger {
    Trigger::new(
        id(trigger_id),
        name(trigger_name),
        TriggerTiming::After,
        vec![TriggerEvent::Insert],
        TriggerLevel::Row,
        reference("app.f"),
        vec![],
        None,
        None,
        None,
        None,
        true,
        None,
        None,
    )
}

#[test]
fn a_drop_ordered_before_its_owners_rename_spells_the_owner_by_its_old_name() {
    let base = app(Contents {
        tables: vec![table(
            "t",
            vec![column("id", "integer"), column("c", "integer")],
        )],
        views: vec![view(
            "x",
            vec![],
            " SELECT;",
            &[],
            (None, false, false),
            None,
        )],
        ..Contents::default()
    });
    let target = tables(vec![table_with(
        "tbl_t",
        "x",
        vec![column("id", "integer")],
        vec![],
        vec![],
        vec![],
        vec![],
    )]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t DROP COLUMN c;
    DROP VIEW app.x;
    ALTER TABLE app.t RENAME TO x;
    ");
}

#[test]
fn a_drop_ordered_after_its_owners_rename_spells_the_owner_by_its_new_name() {
    let base = tables(vec![table(
        "t",
        vec![column("id", "integer"), column("c", "integer")],
    )]);
    let target = tables(vec![table_with(
        "tbl_t",
        "u",
        vec![column("id", "integer")],
        vec![],
        vec![],
        vec![],
        vec![],
    )]);
    insta::assert_snapshot!(script_between(&base, &target), @r"
    ALTER TABLE app.t RENAME TO u;
    ALTER TABLE app.u DROP COLUMN c;
    ");
}
