//! The warnings channel ([`assemble`], `specs/ddl-generation/tasks.md` task
//! 16): each generation is a diff, ordered, then assembled; each warning is
//! labelled as its kind and its subject.

use super::alter_and_drop::{
    Contents, app, composite_of, domain_of, enum_of, full_column, materialized, partitioned,
    policy, reading_world, schema_of, table_with, tables,
};
use super::caveats::is_clone_name;
use super::*;
use crate::ddl::{
    EntityKind, GenerationResult, Scope, Warning, WarningKind, assemble, filter_selection,
};

mod driven_range;

/// `"<warning kind> <entity kind> <schema>.[<table>.]<name>"`.
fn label(warning: &Warning) -> String {
    let subject = warning.subject();
    let table = subject
        .parent_table()
        .map(|table| format!("{}.", table.as_str()))
        .unwrap_or_default();
    format!(
        "{:?} {:?} {}.{table}{}",
        warning.kind(),
        subject.kind(),
        subject.schema().as_str(),
        subject.name().as_str()
    )
}

/// The assembled generation from `base` to `target`, with extensions.
fn generation_with(
    base: &[SchemaModel],
    base_extensions: &[Extension],
    target: &[SchemaModel],
    target_extensions: &[Extension],
) -> GenerationResult {
    let changes = diff(base, base_extensions, target, target_extensions);
    let ordered = order(changes, base, base_extensions, target, target_extensions).unwrap();
    assemble(
        &ordered,
        vec![],
        base,
        base_extensions,
        target,
        target_extensions,
    )
}

/// The warning labels of the generation from `base` to `target`.
fn warnings_between(base: &[SchemaModel], target: &[SchemaModel]) -> Vec<String> {
    generation_with(base, &[], target, &[])
        .warnings()
        .iter()
        .map(label)
        .collect()
}

/// The same labels, sorted, where the change order is not the point.
fn sorted_between(base: &[SchemaModel], target: &[SchemaModel]) -> Vec<String> {
    let mut labels = warnings_between(base, target);
    labels.sort();
    labels
}

/// The warning labels of the full generation of `target`.
fn warnings_of(target: &[SchemaModel]) -> Vec<String> {
    warnings_between(&[], target)
}

fn sorted_of(target: &[SchemaModel]) -> Vec<String> {
    sorted_between(&[], target)
}

/// A `bigint` sequence starting at its minimum.
fn bounded_sequence(
    sequence_name: &str,
    unlogged: bool,
    bounds: (i64, i64),
    owned_by: Option<&str>,
) -> Sequence {
    Sequence::new(
        id(&format!("seq_{sequence_name}")),
        name(sequence_name),
        data_type("bigint"),
        unlogged,
        bounds.0,
        1,
        bounds.0,
        bounds.1,
        1,
        false,
        owned_by.map(reference),
        None,
    )
}

fn unique(columns: &[&str], nulls_not_distinct: bool) -> ConstraintKind {
    ConstraintKind::Unique {
        columns: strings(columns),
        include: vec![],
        nulls_not_distinct,
        deferrability: Deferrability::NotDeferrable,
    }
}

fn primary_key(columns: &[&str]) -> ConstraintKind {
    ConstraintKind::PrimaryKey {
        columns: strings(columns),
        include: vec![],
        deferrability: Deferrability::NotDeferrable,
    }
}

fn index_of(
    index_name: &str,
    access_method: &str,
    columns: Vec<IndexColumn>,
    nulls_not_distinct: bool,
    predicate: Option<&str>,
) -> Index {
    Index::new(
        id(&format!("idx_{index_name}")),
        name(index_name),
        false,
        method(access_method),
        columns,
        vec![],
        nulls_not_distinct,
        predicate.map(str::to_owned),
    )
}

/// A function's every attribute given.
fn routine(
    function_name: &str,
    returns: &str,
    language_name: &str,
    volatility: Volatility,
    cost: f64,
    source: &str,
    comment: Option<&str>,
) -> Function {
    Function::new(
        id(&format!("fn_{function_name}")),
        name(function_name),
        vec![],
        data_type(returns),
        false,
        language(language_name),
        volatility,
        RoutineSecurity::Invoker,
        vec![],
        false,
        ParallelSafety::Unsafe,
        false,
        cost,
        0.0,
        body(source),
        comment.map(str::to_owned),
    )
}

fn procedure_of(procedure_name: &str, arguments: Vec<Argument>, source: &str) -> Procedure {
    Procedure::new(
        id(&format!("pr_{procedure_name}")),
        name(procedure_name),
        arguments,
        language("plpgsql"),
        RoutineSecurity::Invoker,
        vec![],
        body(source),
        None,
    )
}

fn trigger_function() -> Function {
    function(
        "fn_audit",
        "audit",
        vec![],
        "trigger",
        "plpgsql",
        "BEGIN RETURN NEW; END",
    )
}

/// A trigger with its every attribute given that this module varies.
fn trigger_of(
    trigger_name: &str,
    timing: TriggerTiming,
    events: Vec<TriggerEvent>,
    level: TriggerLevel,
    columns: Option<&[&str]>,
    when: Option<&str>,
    state: (bool, Option<&str>),
) -> Trigger {
    Trigger::new(
        id(&format!("trg_{trigger_name}")),
        name(trigger_name),
        timing,
        events,
        level,
        reference("app.audit"),
        vec![],
        columns.map(strings),
        when.map(str::to_owned),
        None,
        None,
        state.0,
        None,
        state.1.map(str::to_owned),
    )
}

/// `app` holding `table` and the trigger function.
fn triggered(table: Table) -> Vec<SchemaModel> {
    app(Contents {
        tables: vec![table],
        functions: vec![trigger_function()],
        ..Contents::default()
    })
}

/// An `integer` column with the given id and name.
fn renamed_column(column_id: &str, column_name: &str) -> Column {
    Column::new(
        id(column_id),
        name(column_name),
        data_type("integer"),
        None,
        false,
        ColumnGenerationRule::None,
        None,
    )
}

fn not_null_column(column_name: &str, type_name: &str) -> Column {
    full_column(
        column_name,
        type_name,
        None,
        true,
        ColumnGenerationRule::None,
        None,
    )
}

fn generated(column_name: &str, expression: &str) -> Column {
    ruled_column(
        column_name,
        "integer",
        ColumnGenerationRule::GeneratedExpression(expression.to_owned()),
    )
}

/// A partitioned table `p` keyed by `k`, its every list given.
fn parent_of(columns: Vec<Column>, indexes: Vec<Index>, triggers: Vec<Trigger>) -> Table {
    Table::new(
        id("tbl_p"),
        name("p"),
        None,
        false,
        columns,
        vec![],
        indexes,
        triggers,
        RowSecurity::new(false, false),
        vec![],
        Some(Partitioning::new(PartitionStrategy::List, strings(&["k"]))),
        None,
    )
}

/// The partition `c` of `parent` for `(1)`, its every list given.
fn partition_of(
    parent: &str,
    columns: Vec<Column>,
    constraints: Vec<Constraint>,
    indexes: Vec<Index>,
    triggers: Vec<Trigger>,
) -> Table {
    Table::new(
        id("tbl_c"),
        name("c"),
        None,
        false,
        columns,
        constraints,
        indexes,
        triggers,
        RowSecurity::new(false, false),
        vec![],
        None,
        member_of(parent, "FOR VALUES IN (1)"),
    )
}

fn row_trigger(trigger_name: &str, state: (bool, Option<&str>)) -> Trigger {
    trigger_of(
        trigger_name,
        TriggerTiming::After,
        vec![TriggerEvent::Insert],
        TriggerLevel::Row,
        None,
        None,
        state,
    )
}

fn keyed_by(key: &[&str]) -> Table {
    Table::new(
        id("tbl_p"),
        name("p"),
        None,
        false,
        vec![column("k", "integer")],
        vec![],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        Some(Partitioning::new(PartitionStrategy::Range, strings(key))),
        None,
    )
}

#[test]
fn expressible_states_carry_no_warning() {
    let target = app(Contents {
        tables: vec![
            keyed_table(
                "customer",
                vec![not_null_column("id", "integer"), column("name", "text")],
                vec![constraint("customer_pkey", primary_key(&["id"]))],
                vec![index("customer_name_idx", false, "btree", vec![on("name")])],
            ),
            keyed_table(
                "orders",
                vec![column("id", "integer"), column("customer_id", "integer")],
                vec![constraint(
                    "orders_customer_fk",
                    foreign_key(
                        &["customer_id"],
                        "app.customer",
                        &["id"],
                        DeleteAction::NoAction,
                        ReferentialAction::NoAction,
                        MatchType::Simple,
                    ),
                )],
                vec![],
            ),
        ],
        views: vec![view(
            "open_orders",
            vec![view_column("id", "integer", None)],
            " SELECT orders.id\n   FROM app.orders;",
            &["app.orders"],
            (None, false, false),
            None,
        )],
        functions: vec![function("fn_f", "f", vec![], "integer", "sql", "RETURN 1")],
        ..Contents::default()
    });
    let result = generation_with(&[], &[], &target, &[]);
    assert!(!result.is_empty());
    assert_eq!(result.warnings(), &[]);
}

#[test]
fn the_diffs_warnings_come_first_then_the_notices_then_the_scripts_own() {
    let base = tables(vec![table("t", vec![column("c", "integer")])]);
    let target = app(Contents {
        sequences: vec![bounded_sequence("s", true, (1, 100), None)],
        tables: vec![table(
            "t",
            vec![Column::new(
                id("col_c"),
                name("c2"),
                data_type("integer"),
                None,
                false,
                ColumnGenerationRule::None,
                None,
            )],
        )],
        ..Contents::default()
    });
    let notice = Warning::new(
        WarningKind::AssumedToExist,
        EntityIdentity::for_schema(id("sch_x"), name("x")),
    );
    let ordered = order(diff(&base, &[], &target, &[]), &base, &[], &target, &[]).unwrap();
    let result = assemble(&ordered, vec![notice], &base, &[], &target, &[]);
    assert_eq!(
        result.warnings().iter().map(label).collect::<Vec<_>>(),
        [
            "IdentityReconciled Column app.t.c2",
            "AssumedToExist Schema x.x",
            "RequiresPostgres15 Sequence app.s",
        ]
    );
}

#[test]
fn the_saved_file_is_the_script_under_a_comment_header() {
    let message = |warning: &Warning| match warning.kind() {
        WarningKind::RequiresPostgres15 => "Needs 15.\nSee the\r\nnotes\r\rbelow.".to_owned(),
        _ => format!("{:?}", warning.kind()),
    };
    let silent = generation_with(&[], &[], &tables(vec![table("t", vec![])]), &[]);
    assert!(!silent.is_empty());
    assert_eq!(silent.saved_file("Empty.", message), silent.script());

    let target = app(Contents {
        sequences: vec![bounded_sequence("s", true, (1, 100), None)],
        ..Contents::default()
    });
    let warned = generation_with(&[], &[], &target, &[]);
    assert_eq!(
        warned.saved_file("Empty.", message),
        format!(
            "-- Needs 15.\n-- See the\n-- notes\n--\n-- below.\n\n{}",
            warned.script()
        )
    );

    let empty = generation_with(&target, &[], &target, &[]);
    assert!(empty.is_empty());
    assert_eq!(
        empty.saved_file("No statement.", message),
        "-- No statement.\n"
    );
}

#[test]
fn an_empty_script_keeps_its_warnings_and_is_labelled_first() {
    let target = tables(vec![
        parent_of(vec![column("k", "integer")], vec![], vec![]),
        partition_of(
            "app.p",
            vec![column("k", "integer")],
            vec![],
            vec![],
            vec![],
        ),
    ]);
    let full = diff(&[], &[], &target, &[]);
    let selected = full
        .changes()
        .iter()
        .map(Change::identity)
        .find(|identity| {
            identity.kind() == EntityKind::Column
                && identity.parent_table().is_some_and(|t| t.as_str() == "c")
        })
        .unwrap()
        .clone();
    let (kept, notices) =
        filter_selection(full, &Scope::Selection(vec![selected]), &target, &[]).unwrap();
    assert!(!notices.is_empty());
    let ordered = order(kept, &[], &[], &target, &[]).unwrap();
    let result = assemble(&ordered, notices.clone(), &[], &[], &target, &[]);
    assert!(result.is_empty());
    assert_eq!(result.warnings(), notices.as_slice());
    let header: String = notices
        .iter()
        .map(|notice| format!("-- {}\n", label(notice)))
        .collect();
    assert_eq!(
        result.saved_file("Nothing to run.", label),
        format!("-- Nothing to run.\n{header}")
    );
}

#[test]
fn postgresql_15_forms_are_named_where_a_statement_introduces_them() {
    let referencing = keyed_table(
        "t",
        vec![column("id", "integer"), column("r", "integer")],
        vec![
            constraint("t_u", unique(&["id"], true)),
            constraint(
                "t_fk",
                foreign_key(
                    &["r"],
                    "app.t",
                    &["id"],
                    DeleteAction::SetNull {
                        columns: Some(strings(&["r"])),
                    },
                    ReferentialAction::NoAction,
                    MatchType::Simple,
                ),
            ),
        ],
        vec![index_of("t_i", "btree", vec![on("r")], true, None)],
    );
    let target = app(Contents {
        sequences: vec![bounded_sequence("s", true, (1, 100), None)],
        tables: vec![referencing],
        views: vec![view(
            "v",
            vec![view_column("id", "integer", None)],
            "SELECT 1 AS id",
            &[],
            (None, false, true),
            None,
        )],
        ..Contents::default()
    });
    assert_eq!(
        sorted_of(&target),
        [
            "RequiresPostgres15 Constraint app.t.t_fk",
            "RequiresPostgres15 Constraint app.t.t_u",
            "RequiresPostgres15 Index app.t.t_i",
            "RequiresPostgres15 Sequence app.s",
            "RequiresPostgres15 View app.v",
        ]
    );

    let sequences = |unlogged| {
        app(Contents {
            sequences: vec![bounded_sequence("s", unlogged, (1, 100), None)],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(&sequences(false), &sequences(true)),
        ["RequiresPostgres15 Sequence app.s"]
    );
    assert_eq!(
        warnings_between(&sequences(true), &sequences(false)),
        ["RequiresPostgres15 Sequence app.s"]
    );

    let indexed = |nulls_not_distinct, predicate| {
        tables(vec![keyed_table(
            "t",
            vec![column("r", "integer")],
            vec![],
            vec![index_of(
                "t_i",
                "btree",
                vec![on("r")],
                nulls_not_distinct,
                Some(predicate),
            )],
        )])
    };
    assert_eq!(
        sorted_between(&indexed(false, "r > 0"), &indexed(true, "r > 0")),
        [
            "Rebuild Index app.t.t_i",
            "RequiresPostgres15 Index app.t.t_i"
        ]
    );
    assert_eq!(
        warnings_between(&indexed(true, "r > 0"), &indexed(true, "r > 1")),
        ["Rebuild Index app.t.t_i"]
    );
}

#[test]
fn foreign_keys_postgresql_rejects_are_named() {
    let partial = keyed_table(
        "t",
        vec![column("id", "integer"), column("r", "integer")],
        vec![
            constraint("t_pkey", primary_key(&["id"])),
            constraint(
                "t_fk",
                foreign_key(
                    &["r"],
                    "app.t",
                    &["id"],
                    DeleteAction::NoAction,
                    ReferentialAction::NoAction,
                    MatchType::Partial,
                ),
            ),
        ],
        vec![],
    );
    assert_eq!(
        warnings_of(&tables(vec![partial])),
        ["MatchPartial Constraint app.t.t_fk"]
    );

    let not_valid = |partitioning: Option<Partitioning>| {
        Table::new(
            id("tbl_p"),
            name("p"),
            None,
            false,
            vec![column("k", "integer"), column("rid", "integer")],
            vec![constraint(
                "p_fk",
                ConstraintKind::ForeignKey {
                    columns: strings(&["rid"]),
                    referenced_table: reference("app.r"),
                    referenced_columns: strings(&["id"]),
                    on_delete: DeleteAction::NoAction,
                    on_update: ReferentialAction::NoAction,
                    match_type: MatchType::Simple,
                    deferrability: Deferrability::NotDeferrable,
                    not_valid: true,
                },
            )],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            partitioning,
            None,
        )
    };
    let referenced = keyed_table(
        "r",
        vec![column("id", "integer")],
        vec![constraint("r_pkey", primary_key(&["id"]))],
        vec![],
    );
    let partitioned_table = Some(Partitioning::new(PartitionStrategy::List, strings(&["k"])));
    assert_eq!(
        warnings_of(&tables(vec![
            referenced.clone(),
            not_valid(partitioned_table)
        ])),
        ["NotValidForeignKeyOnPartitionedTable Constraint app.p.p_fk"]
    );
    assert_eq!(
        warnings_of(&tables(vec![referenced, not_valid(None)])),
        Vec::<String>::new()
    );
}

#[test]
fn a_sequence_owned_from_another_schema_is_named() {
    let world_bounded = |owner: &str, bounds: (i64, i64)| {
        vec![
            schema_of(
                "a",
                Contents {
                    sequences: vec![bounded_sequence("s", false, bounds, Some(owner))],
                    tables: vec![table("t", vec![column("id", "bigint")])],
                    ..Contents::default()
                },
            ),
            schema_of(
                "b",
                Contents {
                    tables: vec![table("t", vec![column("id", "bigint")])],
                    ..Contents::default()
                },
            ),
        ]
    };
    let world = |owner: &str| world_bounded(owner, (1, 100));
    assert_eq!(
        warnings_of(&world("b.t.id")),
        ["OwnedByAcrossSchemas Sequence a.s"]
    );
    assert_eq!(
        warnings_between(&world("b.t.id"), &world_bounded("b.t.id", (1, 200))),
        Vec::<String>::new()
    );
    assert_eq!(warnings_of(&world("a.t.id")), Vec::<String>::new());
    assert_eq!(
        warnings_between(&world("a.t.id"), &world("b.t.id")),
        ["OwnedByAcrossSchemas Sequence a.s"]
    );
}

#[test]
fn a_c_routine_is_named_wherever_it_is_stated_again() {
    let world = |volatility, comment| {
        app(Contents {
            functions: vec![routine(
                "f", "integer", "c", volatility, 1.0, "f_symbol", comment,
            )],
            ..Contents::default()
        })
    };
    let stated = world(Volatility::Volatile, None);
    assert_eq!(
        warnings_of(&stated),
        ["RoutineWithoutLibrary Function app.f"]
    );
    assert_eq!(
        warnings_between(&stated, &world(Volatility::Stable, None)),
        ["RoutineWithoutLibrary Function app.f"]
    );
    assert_eq!(
        warnings_between(&stated, &world(Volatility::Volatile, Some("Linked"))),
        Vec::<String>::new()
    );
    let procedures = |source: &str| {
        app(Contents {
            procedures: vec![Procedure::new(
                id("pr_p"),
                name("p"),
                vec![],
                language("c"),
                RoutineSecurity::Invoker,
                vec![],
                body(source),
                None,
            )],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_of(&procedures("p_symbol")),
        ["RoutineWithoutLibrary Procedure app.p"]
    );
    assert_eq!(
        warnings_between(&procedures("p_symbol"), &procedures("p_other")),
        ["RoutineWithoutLibrary Procedure app.p"]
    );
}

#[test]
fn routine_states_no_statement_can_express_are_named() {
    let table_argument = argument(Some("r"), "integer", ArgumentMode::Table, None);
    let target = app(Contents {
        functions: vec![
            routine(
                "lower_return",
                "integer",
                "sql",
                Volatility::Volatile,
                100.0,
                "return 1",
                None,
            ),
            routine(
                "upper_return",
                "integer",
                "sql",
                Volatility::Volatile,
                100.0,
                "RETURN 1",
                None,
            ),
            routine(
                "lower_atomic",
                "integer",
                "sql",
                Volatility::Volatile,
                100.0,
                "begin atomic select 1; end",
                None,
            ),
            routine(
                "plain_sql",
                "integer",
                "sql",
                Volatility::Volatile,
                100.0,
                "SELECT 1",
                None,
            ),
            routine(
                "free",
                "integer",
                "plpgsql",
                Volatility::Volatile,
                0.0,
                "BEGIN RETURN 1; END",
                None,
            ),
            routine(
                "unknown",
                "integer",
                "plpgsql",
                Volatility::Volatile,
                f64::NAN,
                "BEGIN RETURN 1; END",
                None,
            ),
            routine(
                "endless",
                "integer",
                "plpgsql",
                Volatility::Volatile,
                f64::INFINITY,
                "BEGIN RETURN 1; END",
                None,
            ),
            routine(
                "costly",
                "integer",
                "plpgsql",
                Volatility::Volatile,
                50.0,
                "BEGIN RETURN 1; END",
                None,
            ),
        ],
        procedures: vec![
            procedure_of("p", vec![table_argument], "BEGIN END"),
            procedure_of(
                "q",
                vec![argument(Some("r"), "integer", ArgumentMode::In, None)],
                "BEGIN END",
            ),
        ],
        ..Contents::default()
    });
    assert_eq!(
        sorted_of(&target),
        [
            "InvalidRoutineCost Function app.endless",
            "InvalidRoutineCost Function app.free",
            "InvalidRoutineCost Function app.unknown",
            "ProcedureTableArgumentDropped Procedure app.p",
            "SqlBodySpelling Function app.lower_atomic",
            "SqlBodySpelling Function app.lower_return",
        ]
    );
}

#[test]
fn trigger_states_no_statement_can_express_are_named() {
    let statement = |trigger_name, timing, events, columns| {
        trigger_of(
            trigger_name,
            timing,
            events,
            TriggerLevel::Row,
            columns,
            None,
            (true, None),
        )
    };
    let target = triggered(triggered_table(
        "t",
        vec![column("id", "integer")],
        vec![
            statement(
                "insert_of",
                TriggerTiming::After,
                vec![TriggerEvent::Insert],
                Some(&["id"][..]),
            ),
            statement(
                "update_of_none",
                TriggerTiming::After,
                vec![TriggerEvent::Update],
                Some(&[][..]),
            ),
            statement(
                "update_of",
                TriggerTiming::After,
                vec![TriggerEvent::Insert, TriggerEvent::Update],
                Some(&["id"][..]),
            ),
            statement(
                "instead",
                TriggerTiming::InsteadOf,
                vec![TriggerEvent::Insert],
                None,
            ),
        ],
    ));
    assert_eq!(
        sorted_of(&target),
        [
            "InsteadOfTriggerOnTable Trigger app.t.instead",
            "TriggerColumnsWithoutUpdate Trigger app.t.insert_of",
            "TriggerColumnsWithoutUpdate Trigger app.t.update_of_none",
        ]
    );
}

#[test]
fn text_whose_last_line_holds_a_line_comment_is_named() {
    let commented = |text: &str| format!("{text} -- note");
    let target = app(Contents {
        tables: vec![table_with(
            "tbl_t",
            "t",
            vec![ruled_column(
                "id",
                "integer",
                ColumnGenerationRule::DefaultExpression(commented("0")),
            )],
            vec![
                constraint("t_check", check(&commented("id > 0"), false, false)),
                constraint("t_split", check("id > 0 -- a\n AND id < 9", false, false)),
                constraint("t_cr_comment", check("id > 0\r-- c", false, false)),
                constraint("t_cr_split", check("id > 0 -- c\rAND id < 9", false, false)),
            ],
            vec![],
            vec![trigger_of(
                "t_when",
                TriggerTiming::After,
                vec![TriggerEvent::Insert],
                TriggerLevel::Row,
                None,
                Some(&commented("new.id > 0")),
                (true, None),
            )],
            vec![],
        )],
        views: vec![view(
            "v",
            vec![view_column("id", "integer", None)],
            &commented("SELECT 1 AS id"),
            &[],
            (None, false, false),
            None,
        )],
        functions: vec![
            trigger_function(),
            routine(
                "f",
                "integer",
                "sql",
                Volatility::Volatile,
                100.0,
                "RETURN 1 -- one",
                None,
            ),
        ],
        ..Contents::default()
    });
    assert_eq!(
        sorted_of(&target),
        [
            "TextEndsInLineComment Column app.t.id",
            "TextEndsInLineComment Constraint app.t.t_check",
            "TextEndsInLineComment Constraint app.t.t_cr_comment",
            "TextEndsInLineComment Function app.f",
            "TextEndsInLineComment Trigger app.t.t_when",
            "TextEndsInLineComment View app.v",
        ]
    );
}

#[test]
fn every_rebuild_is_named() {
    let pair = |base: Contents, target: Contents| warnings_between(&app(base), &app(target));
    let enums = |labels: &[&str]| Contents {
        enums: vec![enum_of("enum_e", "e", labels, None)],
        ..Contents::default()
    };
    assert_eq!(
        pair(enums(&["a", "b"]), enums(&["b", "a"])),
        ["Rebuild Enum app.e"]
    );
    let domains = |base_type| Contents {
        domains: vec![domain_of(base_type, false, None, vec![])],
        ..Contents::default()
    };
    assert_eq!(
        pair(domains("integer"), domains("bigint")),
        ["Rebuild Domain app.d"]
    );
    let composites = |attributes: &[(&str, &str, Option<&str>)]| Contents {
        composites: vec![composite_of(attributes)],
        ..Contents::default()
    };
    assert_eq!(
        pair(
            composites(&[("x", "integer", None), ("y", "integer", None)]),
            composites(&[("y", "integer", None), ("x", "integer", None)])
        ),
        ["Rebuild Composite app.c"]
    );
    let columns = |c| Contents {
        tables: vec![table("t", vec![c])],
        ..Contents::default()
    };
    assert_eq!(
        pair(
            columns(column("c", "integer")),
            columns(generated("c", "1"))
        ),
        ["Rebuild Column app.t.c"]
    );
    let checked = |expression| Contents {
        tables: vec![keyed_table(
            "t",
            vec![column("id", "integer")],
            vec![constraint("t_check", check(expression, false, false))],
            vec![],
        )],
        ..Contents::default()
    };
    assert_eq!(
        pair(checked("id > 0"), checked("id > 1")),
        ["Rebuild Constraint app.t.t_check"]
    );
    let indexed = |access_method| Contents {
        tables: vec![keyed_table(
            "t",
            vec![column("id", "integer")],
            vec![],
            vec![index("t_i", false, access_method, vec![on("id")])],
        )],
        ..Contents::default()
    };
    assert_eq!(
        pair(indexed("btree"), indexed("hash")),
        ["Rebuild Index app.t.t_i"]
    );
    let timed = |timing| Contents {
        tables: vec![triggered_table(
            "t",
            vec![column("id", "integer")],
            vec![trigger_of(
                "t_audit",
                timing,
                vec![TriggerEvent::Insert],
                TriggerLevel::Row,
                None,
                None,
                (true, None),
            )],
        )],
        functions: vec![trigger_function()],
        ..Contents::default()
    };
    assert_eq!(
        pair(timed(TriggerTiming::Before), timed(TriggerTiming::After)),
        ["Rebuild Trigger app.t.t_audit"]
    );
    let policed = |command| Contents {
        tables: vec![table_with(
            "tbl_t",
            "t",
            vec![column("id", "integer")],
            vec![],
            vec![],
            vec![],
            vec![policy("pol_p", "p", command, &[], Some("true"))],
        )],
        ..Contents::default()
    };
    assert_eq!(
        pair(policed(PolicyCommand::All), policed(PolicyCommand::Select)),
        ["Rebuild RlsPolicy app.t.p"]
    );
    let viewed = |type_name| Contents {
        views: vec![view(
            "v",
            vec![view_column("id", type_name, None)],
            "SELECT 1 AS id",
            &[],
            (None, false, false),
            None,
        )],
        ..Contents::default()
    };
    assert_eq!(
        pair(viewed("integer"), viewed("bigint")),
        ["Rebuild View app.v"]
    );
    let materialized_views = |query| Contents {
        materialized_views: vec![materialized("m", query, true, vec![], None)],
        ..Contents::default()
    };
    assert_eq!(
        pair(
            materialized_views("SELECT 1 AS id"),
            materialized_views("SELECT 2 AS id")
        ),
        ["Rebuild MaterializedView app.m"]
    );
    let returning = |returns| Contents {
        functions: vec![routine(
            "f",
            returns,
            "sql",
            Volatility::Volatile,
            100.0,
            "RETURN 1",
            None,
        )],
        ..Contents::default()
    };
    assert_eq!(
        pair(returning("integer"), returning("bigint")),
        ["Rebuild Function app.f"]
    );
    let named_argument = |argument_name| Contents {
        procedures: vec![procedure_of(
            "p",
            vec![argument(
                Some(argument_name),
                "integer",
                ArgumentMode::In,
                None,
            )],
            "BEGIN END",
        )],
        ..Contents::default()
    };
    assert_eq!(
        pair(named_argument("a"), named_argument("b")),
        ["Rebuild Procedure app.p"]
    );
    let retyped_generated = ruled_column(
        "c",
        "bigint",
        ColumnGenerationRule::GeneratedExpression("1".to_owned()),
    );
    assert_eq!(
        pair(columns(column("c", "integer")), columns(retyped_generated)),
        ["Rebuild Column app.t.c"]
    );
    let indexed_view = |query, access_method| Contents {
        materialized_views: vec![materialized(
            "m",
            query,
            true,
            vec![index("m_i", false, access_method, vec![on("id")])],
            None,
        )],
        ..Contents::default()
    };
    assert_eq!(
        pair(
            indexed_view("SELECT 1 AS id", "btree"),
            indexed_view("SELECT 2 AS id", "hash")
        ),
        ["Rebuild MaterializedView app.m"]
    );
}

#[test]
fn every_state_an_alter_introduces_is_named() {
    let world = |introduced: bool| {
        let pick = |plain: &str, warned: &str| {
            if introduced {
                warned.to_owned()
            } else {
                plain.to_owned()
            }
        };
        let trigger_columns = introduced.then_some(&["c"][..]);
        app(Contents {
            domains: vec![domain_of(
                "integer",
                false,
                Some(&pick("0", "0 -- z")),
                vec![],
            )],
            tables: vec![table_with(
                "tbl_t",
                "t",
                vec![ruled_column(
                    "c",
                    "integer",
                    ColumnGenerationRule::DefaultExpression(pick("0", "0 -- z")),
                )],
                vec![constraint(
                    "t_chk",
                    check(&pick("c > 0", "c > 0 -- z"), false, false),
                )],
                vec![index_of("t_i", "btree", vec![on("c")], introduced, None)],
                vec![trigger_of(
                    "t_tr",
                    TriggerTiming::After,
                    vec![TriggerEvent::Insert],
                    TriggerLevel::Row,
                    trigger_columns,
                    None,
                    (true, None),
                )],
                vec![policy(
                    "pol_t_p",
                    "t_p",
                    PolicyCommand::All,
                    &[],
                    Some(&pick("true", "true -- z")),
                )],
            )],
            views: vec![view(
                "v",
                vec![view_column("id", "integer", None)],
                "SELECT 1 AS id",
                &[],
                (None, false, introduced),
                None,
            )],
            materialized_views: vec![materialized(
                "m",
                &pick("SELECT 1 AS id", "SELECT 1 AS id -- z"),
                true,
                vec![],
                None,
            )],
            functions: vec![
                trigger_function(),
                routine(
                    "f",
                    "integer",
                    "plpgsql",
                    Volatility::Volatile,
                    if introduced { 0.0 } else { 100.0 },
                    "BEGIN RETURN 1; END",
                    None,
                ),
            ],
            procedures: vec![Procedure::new(
                id("pr_q"),
                name("q"),
                vec![],
                language(if introduced { "sql" } else { "plpgsql" }),
                RoutineSecurity::Invoker,
                vec![],
                body(&pick("BEGIN END", "begin atomic select 1; end")),
                None,
            )],
            ..Contents::default()
        })
    };
    assert_eq!(
        sorted_between(&world(false), &world(true)),
        [
            "InvalidRoutineCost Function app.f",
            "Rebuild Constraint app.t.t_chk",
            "Rebuild Index app.t.t_i",
            "Rebuild MaterializedView app.m",
            "Rebuild Trigger app.t.t_tr",
            "RequiresPostgres15 Index app.t.t_i",
            "RequiresPostgres15 View app.v",
            "SqlBodySpelling Procedure app.q",
            "TextEndsInLineComment Column app.t.c",
            "TextEndsInLineComment Constraint app.t.t_chk",
            "TextEndsInLineComment Domain app.d",
            "TextEndsInLineComment MaterializedView app.m",
            "TextEndsInLineComment RlsPolicy app.t.t_p",
            "TriggerColumnsWithoutUpdate Trigger app.t.t_tr",
        ]
    );
    assert_eq!(
        sorted_between(&world(true), &world(true)),
        Vec::<String>::new()
    );
}

#[test]
fn every_other_text_written_inline_is_read_for_a_line_comment() {
    let commented = |text: &str| format!("{text} -- note");
    let partitioned_by = |table_name: &str, key: &str| {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![column("k", "integer")],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(PartitionStrategy::Range, strings(&[key]))),
            None,
        )
    };
    let bounded = Table::new(
        id("tbl_c"),
        name("c"),
        None,
        false,
        vec![column("k", "integer")],
        vec![],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        None,
        member_of("app.p", &commented("FOR VALUES FROM (1) TO (2)")),
    );
    let expression = IndexColumn::new(
        ColumnOrExpression::Expression(commented("k + 1")),
        None,
        None,
        None,
        None,
    );
    let excluded = ConstraintKind::Exclusion {
        using: method("gist"),
        elements: vec![ExclusionElement::new(
            ColumnOrExpression::Column("k".to_owned()),
            None,
            None,
            None,
            None,
            "=",
        )],
        predicate: Some(commented("k > 0")),
        include: vec![],
        deferrability: Deferrability::NotDeferrable,
    };
    let checked_policy = RlsPolicy::new(
        id("pol_check"),
        name("p_check"),
        true,
        PolicyCommand::All,
        vec![],
        None,
        Some(commented("true")),
        None,
    );
    let target = app(Contents {
        domains: vec![
            DomainType::new(
                id("dom_d"),
                name("d"),
                data_type("integer"),
                None,
                false,
                Some(commented("0")),
                vec![],
                None,
            ),
            DomainType::new(
                id("dom_e"),
                name("e"),
                data_type("integer"),
                None,
                false,
                None,
                vec![DomainCheckConstraint::new(
                    None,
                    commented("VALUE > 0"),
                    false,
                )],
                None,
            ),
        ],
        tables: vec![
            table_with(
                "tbl_t",
                "t",
                vec![column("k", "integer")],
                vec![constraint("t_excl", excluded)],
                vec![
                    index_of("t_expr", "btree", vec![expression], false, None),
                    index_of(
                        "t_partial",
                        "btree",
                        vec![on("k")],
                        false,
                        Some(&commented("k > 0")),
                    ),
                ],
                vec![],
                vec![
                    policy(
                        "pol_using",
                        "p_using",
                        PolicyCommand::All,
                        &[],
                        Some(&commented("true")),
                    ),
                    checked_policy,
                ],
            ),
            partitioned_by("p", "k"),
            bounded,
            partitioned_by("pk", &commented("k")),
        ],
        materialized_views: vec![materialized(
            "m",
            &commented("SELECT 1 AS id"),
            true,
            vec![],
            None,
        )],
        functions: vec![function(
            "fn_g",
            "g",
            vec![argument(
                Some("a"),
                "integer",
                ArgumentMode::In,
                Some(&commented("1")),
            )],
            "integer",
            "plpgsql",
            "BEGIN RETURN a; END",
        )],
        procedures: vec![Procedure::new(
            id("pr_q"),
            name("q"),
            vec![],
            language("sql"),
            RoutineSecurity::Invoker,
            vec![],
            body("BEGIN ATOMIC SELECT 1; END -- done"),
            None,
        )],
        ..Contents::default()
    });
    assert_eq!(
        sorted_of(&target),
        [
            "ResolvedThroughSearchPath Constraint app.t.t_excl",
            "TextEndsInLineComment Constraint app.t.t_excl",
            "TextEndsInLineComment Domain app.d",
            "TextEndsInLineComment Domain app.e",
            "TextEndsInLineComment Function app.g",
            "TextEndsInLineComment Index app.t.t_expr",
            "TextEndsInLineComment Index app.t.t_partial",
            "TextEndsInLineComment MaterializedView app.m",
            "TextEndsInLineComment Procedure app.q",
            "TextEndsInLineComment RlsPolicy app.t.p_check",
            "TextEndsInLineComment RlsPolicy app.t.p_using",
            "TextEndsInLineComment Table app.c",
            "TextEndsInLineComment Table app.pk",
        ]
    );
}

#[test]
fn what_a_partition_takes_from_its_parent_is_warned_on_the_parent_alone() {
    let world = |check_text: &str| {
        let collated = || {
            full_column(
                "k",
                "text",
                Some("C"),
                false,
                ColumnGenerationRule::None,
                None,
            )
        };
        let inherited = || constraint("p_chk", check(check_text, false, false));
        tables(vec![
            Table::new(
                id("tbl_p"),
                name("p"),
                None,
                false,
                vec![collated()],
                vec![inherited()],
                vec![],
                vec![],
                RowSecurity::new(false, false),
                vec![],
                Some(Partitioning::new(PartitionStrategy::List, strings(&["k"]))),
                None,
            ),
            partition_of("app.p", vec![collated()], vec![inherited()], vec![], vec![]),
        ])
    };
    assert_eq!(
        sorted_of(&world("k <> '' -- c")),
        [
            "ResolvedThroughSearchPath Column app.p.k",
            "TextEndsInLineComment Constraint app.p.p_chk",
        ]
    );
    assert_eq!(
        sorted_between(&world("k <> ''"), &world("k <> 'x' -- c")),
        [
            "Rebuild Constraint app.p.p_chk",
            "TextEndsInLineComment Constraint app.p.p_chk",
        ]
    );
}

#[test]
fn an_index_of_a_materialized_view_is_warned_like_a_tables() {
    let target = app(Contents {
        materialized_views: vec![materialized(
            "m",
            "SELECT 1 AS id",
            true,
            vec![index_of("m_i", "btree", vec![on("id")], true, None)],
            None,
        )],
        ..Contents::default()
    });
    assert_eq!(warnings_of(&target), ["RequiresPostgres15 Index app.m.m_i"]);
}

#[test]
fn a_column_retyped_in_place_is_named_and_so_is_a_view_standing_over_it() {
    let world = |type_name, with_view| {
        app(Contents {
            tables: vec![table("t", vec![column("c", type_name)])],
            views: if with_view {
                vec![view(
                    "v",
                    vec![view_column("c", "integer", None)],
                    " SELECT t.c\n   FROM app.t;",
                    &["app.t"],
                    (None, false, false),
                    None,
                )]
            } else {
                vec![]
            },
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(&world("integer", false), &world("bigint", false)),
        ["ColumnRetyped Column app.t.c"]
    );
    assert_eq!(
        warnings_between(&world("integer", true), &world("bigint", true)),
        [
            "ColumnRetyped Column app.t.c",
            "ColumnRetypedUnderView Column app.t.c"
        ]
    );
    assert_eq!(
        warnings_between(&world("integer", true), &world("bigint", false)),
        ["ColumnRetyped Column app.t.c"]
    );
    let materialized_world = |type_name| {
        app(Contents {
            tables: vec![table("t", vec![column("c", type_name)])],
            materialized_views: vec![MaterializedView::new(
                id("mv_m"),
                name("m"),
                vec![view_column("c", "integer", None)],
                definition(" SELECT t.c\n   FROM app.t;"),
                vec![reference("app.t")],
                true,
                vec![],
                None,
            )],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(
            &materialized_world("integer"),
            &materialized_world("bigint")
        ),
        [
            "ColumnRetyped Column app.t.c",
            "ColumnRetypedUnderView Column app.t.c"
        ]
    );
}

#[test]
fn not_null_on_rows_that_may_exist_is_named() {
    let base = tables(vec![table("t", vec![column("c", "integer")])]);
    assert_eq!(
        warnings_between(
            &base,
            &tables(vec![table("t", vec![not_null_column("c", "integer")])])
        ),
        ["NotNullOnExistingRows Column app.t.c"]
    );
    let added = |rule| {
        tables(vec![table(
            "t",
            vec![
                column("c", "integer"),
                full_column("d", "integer", None, true, rule, None),
            ],
        )])
    };
    assert_eq!(
        warnings_between(&base, &added(ColumnGenerationRule::None)),
        ["NotNullOnExistingRows Column app.t.d"]
    );
    assert_eq!(
        warnings_between(
            &base,
            &added(ColumnGenerationRule::DefaultExpression("0".to_owned()))
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        warnings_of(&added(ColumnGenerationRule::None)),
        Vec::<String>::new()
    );
    let partitions = |not_null| {
        let k = full_column(
            "k",
            "integer",
            None,
            not_null,
            ColumnGenerationRule::None,
            None,
        );
        tables(vec![
            parent_of(vec![column("k", "integer")], vec![], vec![]),
            partition_of("app.p", vec![k], vec![], vec![], vec![]),
        ])
    };
    assert_eq!(
        warnings_between(&partitions(false), &partitions(true)),
        ["NotNullOnExistingRows Column app.c.k"]
    );
}

#[test]
fn bounds_tightened_against_the_current_value_are_named() {
    let sequences = |bounds| {
        app(Contents {
            sequences: vec![bounded_sequence("s", false, bounds, None)],
            ..Contents::default()
        })
    };
    let wide = sequences((1, 100));
    assert_eq!(
        warnings_between(&wide, &sequences((5, 100))),
        ["SequenceBoundsAgainstCurrentValue Sequence app.s"]
    );
    assert_eq!(
        warnings_between(&wide, &sequences((1, 50))),
        ["SequenceBoundsAgainstCurrentValue Sequence app.s"]
    );
    assert_eq!(
        warnings_between(&sequences((5, 50)), &wide),
        Vec::<String>::new()
    );
    let identities = |maximum| {
        tables(vec![table(
            "t",
            vec![ruled_column(
                "c",
                "integer",
                ColumnGenerationRule::Identity(
                    IdentityGeneration::ByDefault,
                    sequence("integer", 1, 1, (1, maximum)),
                ),
            )],
        )])
    };
    assert_eq!(
        warnings_between(&identities(2_147_483_647), &identities(1000)),
        ["SequenceBoundsAgainstCurrentValue Column app.t.c"]
    );
    assert_eq!(
        warnings_between(&identities(1000), &identities(2_147_483_647)),
        Vec::<String>::new()
    );
    let unstated = |maximum| {
        tables(vec![table(
            "t",
            vec![ruled_column(
                "c",
                "integer",
                ColumnGenerationRule::Identity(
                    IdentityGeneration::ByDefault,
                    sequence("bigint", 1, 1, (1, maximum)),
                ),
            )],
        )])
    };
    assert_eq!(
        warnings_between(&unstated(2_147_483_647), &unstated(1000)),
        Vec::<String>::new()
    );
}

#[test]
fn an_enum_label_added_in_place_is_named() {
    let enums = |labels: &[&str]| {
        app(Contents {
            enums: vec![enum_of("enum_e", "e", labels, None)],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(&enums(&["a"]), &enums(&["a", "b"])),
        ["EnumValueAdded Enum app.e"]
    );
    assert_eq!(
        warnings_between(&enums(&["a"]), &enums(&["z"])),
        Vec::<String>::new()
    );
}

#[test]
fn a_type_reshaped_while_a_kept_column_uses_it_is_named() {
    let enums = |labels: &[&str], with_column: bool| {
        let mut columns = vec![column("id", "integer")];
        if with_column {
            columns.push(column("mood", "app.e"));
        }
        app(Contents {
            enums: vec![enum_of("enum_e", "e", labels, None)],
            tables: vec![table("t", columns)],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(&enums(&["a", "b"], true), &enums(&["b", "a"], true)),
        ["Rebuild Enum app.e", "TypeInUse Enum app.e"]
    );
    assert_eq!(
        warnings_between(&enums(&["a", "b"], true), &enums(&["b", "a"], false)),
        ["Rebuild Enum app.e"]
    );
    let arrays = |labels: &[&str]| {
        app(Contents {
            enums: vec![enum_of("enum_e", "e", labels, None)],
            tables: vec![table("t", vec![column("moods", "app.e[]")])],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(&arrays(&["a", "b"]), &arrays(&["b", "a"])),
        ["Rebuild Enum app.e", "TypeInUse Enum app.e"]
    );
    let tableless = app(Contents {
        enums: vec![enum_of("enum_e", "e", &["b", "a"], None)],
        ..Contents::default()
    });
    assert_eq!(
        warnings_between(&arrays(&["a", "b"]), &tableless),
        ["Rebuild Enum app.e"]
    );
    let domains = |base_type| {
        app(Contents {
            domains: vec![domain_of(base_type, false, None, vec![])],
            tables: vec![table("t", vec![column("amount", "app.d")])],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(&domains("integer"), &domains("bigint")),
        ["Rebuild Domain app.d", "TypeInUse Domain app.d"]
    );
    let composites = |attribute_type| {
        app(Contents {
            composites: vec![composite_of(&[("x", attribute_type, None)])],
            tables: vec![table("t", vec![column("pair", "app.c")])],
            ..Contents::default()
        })
    };
    assert_eq!(
        warnings_between(&composites("integer"), &composites("bigint")),
        ["TypeInUse Composite app.c"]
    );
}

#[test]
fn a_parents_dropped_not_null_reaching_a_partition_is_named() {
    let world = |parent_not_null, partition_not_null, parent: &str| {
        let parent_k = full_column(
            "k",
            "integer",
            None,
            parent_not_null,
            ColumnGenerationRule::None,
            None,
        );
        let partition_k = full_column(
            "k",
            "integer",
            None,
            partition_not_null,
            ColumnGenerationRule::None,
            None,
        );
        let other = Table::new(
            id("tbl_q"),
            name("q"),
            None,
            false,
            vec![not_null_column("k", "integer")],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(PartitionStrategy::List, strings(&["k"]))),
            None,
        );
        tables(vec![
            parent_of(vec![parent_k], vec![], vec![]),
            other,
            partition_of(parent, vec![partition_k], vec![], vec![], vec![]),
        ])
    };
    assert_eq!(
        warnings_between(&world(true, true, "app.p"), &world(false, true, "app.p")),
        ["PartitionNotNullDropped Column app.p.k"]
    );
    assert_eq!(
        warnings_between(&world(true, false, "app.p"), &world(false, false, "app.p")),
        Vec::<String>::new()
    );
    assert_eq!(
        warnings_between(&world(true, true, "app.q"), &world(false, true, "app.q")),
        Vec::<String>::new()
    );
}

#[test]
fn a_partitioning_change_is_named() {
    let base = tables(vec![partitioned("tbl_p", "p", PartitionStrategy::Range)]);
    let target = tables(vec![partitioned("tbl_p", "p", PartitionStrategy::List)]);
    assert_eq!(
        warnings_between(&base, &target),
        ["PartitioningChanged Table app.p"]
    );
}

#[test]
fn a_renamed_partition_key_column_is_no_partitioning_change() {
    let keyed = |column: Column, key: &[&str]| {
        tables(vec![Table::new(
            id("tbl_p"),
            name("p"),
            None,
            false,
            vec![column],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(PartitionStrategy::List, strings(key))),
            None,
        )])
    };
    let base = keyed(column("k", "integer"), &["k"]);
    assert_eq!(
        warnings_between(&base, &keyed(renamed_column("col_k", "z"), &["z"])),
        ["IdentityReconciled Column app.p.z"]
    );
    assert_eq!(
        warnings_between(&base, &keyed(renamed_column("col_k", "Z"), &["\"Z\""])),
        ["IdentityReconciled Column app.p.Z"]
    );
    let expression = keyed(column("k", "integer"), &["(k + 1)"]);
    assert_eq!(
        warnings_between(
            &expression,
            &keyed(renamed_column("col_k", "z"), &["(z + 1)"])
        ),
        [
            "IdentityReconciled Column app.p.z",
            "PartitioningChanged Table app.p"
        ]
    );
}

#[test]
fn columns_ending_in_another_order_than_the_models_are_named() {
    let ordered = |names: &[&str]| {
        tables(vec![table(
            "t",
            names.iter().map(|n| column(n, "integer")).collect(),
        )])
    };
    let base = ordered(&["a", "b"]);
    assert_eq!(
        warnings_between(&base, &ordered(&["a", "x", "b"])),
        ["ColumnOrderDiffers Table app.t"]
    );
    assert_eq!(
        warnings_between(&base, &ordered(&["a", "b", "x"])),
        Vec::<String>::new()
    );
    let reordered = generation_with(&base, &[], &ordered(&["b", "a"]), &[]);
    assert!(reordered.is_empty());
    assert_eq!(
        reordered.warnings().iter().map(label).collect::<Vec<_>>(),
        ["ColumnOrderDiffers Table app.t"]
    );
    assert_eq!(
        warnings_between(&ordered(&["a", "b", "c"]), &ordered(&["a", "c"])),
        Vec::<String>::new()
    );
    let renamed = tables(vec![table(
        "t",
        vec![column("a", "integer"), renamed_column("col_b", "b2")],
    )]);
    assert_eq!(
        warnings_between(&base, &renamed),
        ["IdentityReconciled Column app.t.b2"]
    );
    let with_g = |g| {
        tables(vec![table(
            "t",
            vec![column("a", "integer"), g, column("b", "integer")],
        )])
    };
    assert_eq!(
        warnings_between(
            &with_g(column("g", "integer")),
            &with_g(generated("g", "a * 2"))
        ),
        ["Rebuild Column app.t.g", "ColumnOrderDiffers Table app.t"]
    );
}

#[test]
fn a_generated_column_added_before_another_added_column_is_named() {
    let base = tables(vec![table("t", vec![column("a", "integer")])]);
    let target = |columns: Vec<Column>| {
        let mut all = vec![column("a", "integer")];
        all.extend(columns);
        tables(vec![table("t", all)])
    };
    assert_eq!(
        warnings_between(
            &base,
            &target(vec![generated("g", "b * 2"), column("b", "integer")])
        ),
        ["GeneratedColumnBeforeAddedColumn Column app.t.g"]
    );
    assert_eq!(
        warnings_between(
            &base,
            &target(vec![column("b", "integer"), generated("g", "b * 2")])
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        warnings_of(&target(vec![
            generated("g", "b * 2"),
            column("b", "integer")
        ])),
        Vec::<String>::new()
    );
}

#[test]
fn an_identity_sequence_the_column_cannot_state_is_named() {
    let identity_of = |sequence| {
        tables(vec![table(
            "t",
            vec![ruled_column(
                "c",
                "integer",
                ColumnGenerationRule::Identity(IdentityGeneration::Always, sequence),
            )],
        )])
    };
    assert_eq!(
        warnings_of(&identity_of(sequence("bigint", 1, 1, (1, 100)))),
        ["IdentityOptionsUnstated Column app.t.c"]
    );
    let unlogged = IdentitySequence::new(data_type("integer"), true, 1, 1, 1, 100, 1, false);
    assert_eq!(
        warnings_of(&identity_of(unlogged)),
        ["IdentityPersistenceUnstated Column app.t.c"]
    );
    assert_eq!(
        warnings_of(&identity_of(sequence("integer", 1, 1, (1, 100)))),
        Vec::<String>::new()
    );
}

#[test]
fn names_resolved_through_the_search_path_are_named() {
    let collated = |collation: &str, type_name: &str| {
        full_column(
            "c",
            type_name,
            Some(collation),
            false,
            ColumnGenerationRule::None,
            None,
        )
    };
    let classed = IndexColumn::new(
        ColumnOrExpression::Column("d".to_owned()),
        operator_class("text_pattern_ops", &[]),
        None,
        None,
        None,
    );
    let excluded = ConstraintKind::Exclusion {
        using: method("gist"),
        elements: vec![ExclusionElement::new(
            ColumnOrExpression::Column("d".to_owned()),
            None,
            None,
            None,
            None,
            "=",
        )],
        predicate: None,
        include: vec![],
        deferrability: Deferrability::NotDeferrable,
    };
    let target = tables(vec![keyed_table(
        "t",
        vec![collated("C", "text"), column("d", "text")],
        vec![constraint("t_excl", excluded)],
        vec![index("t_d_idx", false, "btree", vec![classed])],
    )]);
    assert_eq!(
        sorted_of(&target),
        [
            "ResolvedThroughSearchPath Column app.t.c",
            "ResolvedThroughSearchPath Constraint app.t.t_excl",
            "ResolvedThroughSearchPath Index app.t.t_d_idx",
        ]
    );
    let world = |c: Column| tables(vec![table("t", vec![c])]);
    assert_eq!(
        warnings_between(
            &world(collated("C", "text")),
            &world(collated("POSIX", "text"))
        ),
        ["ResolvedThroughSearchPath Column app.t.c"]
    );
    assert_eq!(
        warnings_between(&world(collated("C", "text")), &world(column("c", "text"))),
        Vec::<String>::new()
    );
    let typed = |collation: Option<&str>| {
        app(Contents {
            domains: vec![DomainType::new(
                id("dom_d"),
                name("d"),
                data_type("text"),
                collation.map(str::to_owned),
                false,
                None,
                vec![],
                None,
            )],
            composites: vec![CompositeType::new(
                id("cmp_c"),
                name("c"),
                vec![CompositeAttribute::new(
                    name("x"),
                    data_type("text"),
                    collation.map(str::to_owned),
                    None,
                )],
                None,
            )],
            ..Contents::default()
        })
    };
    assert_eq!(
        sorted_of(&typed(Some("C"))),
        [
            "ResolvedThroughSearchPath Composite app.c",
            "ResolvedThroughSearchPath Domain app.d",
        ]
    );
    assert_eq!(
        sorted_between(&typed(None), &typed(Some("C"))),
        [
            "Rebuild Domain app.d",
            "ResolvedThroughSearchPath Composite app.c",
            "ResolvedThroughSearchPath Domain app.d",
        ]
    );
    let classed_unique = |class: Option<&str>, unique: bool| {
        tables(vec![keyed_table(
            "t",
            vec![column("d", "text")],
            vec![],
            vec![index(
                "t_d_idx",
                unique,
                "btree",
                vec![IndexColumn::new(
                    ColumnOrExpression::Column("d".to_owned()),
                    class.and_then(|class| operator_class(class, &[])),
                    None,
                    None,
                    None,
                )],
            )],
        )])
    };
    let classed_index = |class: Option<&str>| classed_unique(class, false);
    assert_eq!(
        sorted_between(
            &classed_index(None),
            &classed_index(Some("text_pattern_ops"))
        ),
        [
            "Rebuild Index app.t.t_d_idx",
            "ResolvedThroughSearchPath Index app.t.t_d_idx",
        ]
    );
    assert_eq!(
        sorted_between(
            &classed_unique(Some("text_pattern_ops"), false),
            &classed_unique(Some("text_pattern_ops"), true)
        ),
        ["Rebuild Index app.t.t_d_idx"]
    );
    let operated = |operator: &str| {
        tables(vec![keyed_table(
            "t",
            vec![column("d", "text")],
            vec![constraint(
                "t_excl",
                ConstraintKind::Exclusion {
                    using: method("gist"),
                    elements: vec![ExclusionElement::new(
                        ColumnOrExpression::Column("d".to_owned()),
                        None,
                        None,
                        None,
                        None,
                        operator,
                    )],
                    predicate: None,
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![],
        )])
    };
    assert_eq!(
        sorted_between(&operated("="), &operated("<>")),
        [
            "Rebuild Constraint app.t.t_excl",
            "ResolvedThroughSearchPath Constraint app.t.t_excl",
        ]
    );
    assert_eq!(
        warnings_between(&operated("="), &operated("=")),
        Vec::<String>::new()
    );
    assert_eq!(
        warnings_between(
            &world(collated("C", "character varying(10)")),
            &world(collated("C", "text"))
        ),
        ["ColumnRetyped Column app.t.c"]
    );
}

#[test]
fn extensions_created_together_are_named() {
    let extension = |extension_name: &str| {
        Extension::new(
            id(&format!("ext_{extension_name}")),
            name(extension_name),
            ExtensionVersion::new("1.0").unwrap(),
            true,
            reference("app"),
            None,
        )
    };
    let schemas = app(Contents::default());
    let mut together: Vec<String> = generation_with(
        &[],
        &[],
        &schemas,
        &[extension("hstore"), extension("plperl")],
    )
    .warnings()
    .iter()
    .map(label)
    .collect();
    together.sort();
    assert_eq!(
        together,
        [
            "ExtensionOrderUnmodeled Extension app.hstore",
            "ExtensionOrderUnmodeled Extension app.plperl",
        ]
    );
    assert_eq!(
        generation_with(&[], &[], &schemas, &[extension("hstore")]).warnings(),
        &[]
    );
}

#[test]
fn a_deferred_view_with_columns_is_named() {
    let id_column = || vec![view_column("id", "integer", None)];
    let query = " SELECT item.id\n   FROM app.item;";
    let standing = reading_world(id_column(), query, false, true);
    let cyclic = reading_world(id_column(), query, true, true);
    assert_eq!(warnings_of(&cyclic), ["DeferredViewCollation View app.v"]);
    assert_eq!(warnings_of(&standing), Vec::<String>::new());
    let columnless = reading_world(vec![], " SELECT\n   FROM app.item;", true, true);
    let ordered = order(diff(&[], &[], &columnless, &[]), &[], &[], &columnless, &[]).unwrap();
    assert_eq!(ordered.deferred_closings().len(), 1);
    assert_eq!(warnings_of(&columnless), Vec::<String>::new());
    let widened = reading_world(
        vec![
            view_column("id", "integer", None),
            view_column("n", "bigint", None),
        ],
        " SELECT item.id,\n    1::bigint AS n\n   FROM app.item;",
        true,
        true,
    );
    assert_eq!(
        warnings_between(&standing, &widened),
        ["DeferredViewCollation View app.v"]
    );
    let gone = reading_world(vec![], "", false, false);
    assert_eq!(
        warnings_between(&cyclic, &gone),
        ["DeferredViewCollation View app.v"]
    );
}

#[test]
fn members_of_a_partition_whose_parent_is_not_modelled_are_named() {
    let members = |parent: &str| {
        partition_of(
            parent,
            vec![column("k", "integer")],
            vec![constraint("c_chk", check("k > 0", false, false))],
            vec![index("c_idx", false, "btree", vec![on("k")])],
            vec![
                row_trigger("c_row", (true, None)),
                trigger_of(
                    "c_statement",
                    TriggerTiming::After,
                    vec![TriggerEvent::Insert],
                    TriggerLevel::Statement,
                    None,
                    None,
                    (true, None),
                ),
            ],
        )
    };
    let orphan = app(Contents {
        tables: vec![members("app.missing")],
        functions: vec![trigger_function()],
        ..Contents::default()
    });
    assert_eq!(
        sorted_of(&orphan),
        [
            "PartitionParentOutsideModel Constraint app.c.c_chk",
            "PartitionParentOutsideModel Index app.c.c_idx",
            "PartitionParentOutsideModel Trigger app.c.c_row",
        ]
    );
    let adopted = app(Contents {
        tables: vec![
            parent_of(vec![column("k", "integer")], vec![], vec![]),
            members("app.p"),
        ],
        functions: vec![trigger_function()],
        ..Contents::default()
    });
    assert_eq!(warnings_of(&adopted), Vec::<String>::new());
}

#[test]
fn a_partition_index_clone_under_its_own_name_is_named() {
    let world = |clone_name: &str| {
        let clone = Index::new(
            id("idx_clone"),
            name(clone_name),
            false,
            method("btree"),
            vec![on("k")],
            vec![],
            false,
            None,
        );
        tables(vec![
            parent_of(
                vec![column("k", "integer")],
                vec![index("p_k_idx", false, "btree", vec![on("k")])],
                vec![],
            ),
            partition_of(
                "app.p",
                vec![column("k", "integer")],
                vec![],
                vec![clone],
                vec![],
            ),
        ])
    };
    assert_eq!(warnings_of(&world("c_k_idx")), Vec::<String>::new());
    assert_eq!(warnings_of(&world("c_k_idx1")), Vec::<String>::new());
    assert_eq!(warnings_of(&world("c_a_idx")), Vec::<String>::new());
    assert_eq!(
        warnings_of(&world("own_k")),
        ["PartitionIndexRenamed Index app.c.own_k"]
    );
    assert_eq!(
        warnings_between(&world("c_k_idx"), &world("own_k")),
        [
            "IdentityReconciled Index app.c.own_k",
            "PartitionIndexRenamed Index app.c.own_k"
        ]
    );
    let distinct = |index_name: &str| index_of(index_name, "btree", vec![on("k")], true, None);
    let both_distinct = tables(vec![
        parent_of(
            vec![column("k", "integer")],
            vec![distinct("p_k_idx")],
            vec![],
        ),
        partition_of(
            "app.p",
            vec![column("k", "integer")],
            vec![],
            vec![distinct("c_k_idx")],
            vec![],
        ),
    ]);
    assert_eq!(
        warnings_of(&both_distinct),
        ["RequiresPostgres15 Index app.p.p_k_idx"]
    );
}

#[test]
fn an_expression_index_clone_under_a_generated_name_is_not_named() {
    let lower_k = || {
        IndexColumn::new(
            ColumnOrExpression::Expression("lower(k)".to_owned()),
            None,
            None,
            None,
            None,
        )
    };
    let world = |clone_name: &str| {
        tables(vec![
            parent_of(
                vec![column("k", "text")],
                vec![index("p_lower_idx", false, "btree", vec![lower_k()])],
                vec![],
            ),
            partition_of(
                "app.p",
                vec![column("k", "text")],
                vec![],
                vec![index(clone_name, false, "btree", vec![lower_k()])],
                vec![],
            ),
        ])
    };
    assert_eq!(warnings_of(&world("c_lower_idx")), Vec::<String>::new());
    assert_eq!(warnings_of(&world("c_expr_idx")), Vec::<String>::new());
    assert_eq!(
        warnings_of(&world("c_lower")),
        ["PartitionIndexRenamed Index app.c.c_lower"]
    );
}

#[test]
fn index_clone_names_follow_make_object_name() {
    let relation = "orders_2024";
    for clone in [
        "orders_2024_customer_id_idx",
        "orders_2024_lower_idx",
        "orders_2024_a_b_idx2",
        "orders_2024_expr_idx10",
    ] {
        assert!(is_clone_name(relation, clone), "{clone}");
    }
    for own in [
        "own_k",
        "orders_2024_idx",
        "orders_2024__idx",
        "orders_2024_k_index",
        "orders_2024_k_idx1a",
        "orders_k_idx",
        "orders_20244_k_idx",
    ] {
        assert!(!is_clone_name(relation, own), "{own}");
    }
    let long = "t".repeat(40);
    let truncated = format!("{}_{}_idx", "t".repeat(29), "c".repeat(29));
    assert_eq!(truncated.len(), 63);
    assert!(is_clone_name(&long, &truncated));
    let clipped = format!("{}_{}_idx", "t".repeat(29), "é".repeat(14));
    assert_eq!(clipped.len(), 62);
    assert!(is_clone_name(&long, &clipped));
    assert!(!is_clone_name(&long, &format!("{}_c_idx", "t".repeat(29))));
    let foreign = format!("{}_{}_idx", "u".repeat(29), "c".repeat(29));
    assert!(!is_clone_name(&long, &foreign));
    let unprefixed = format!("_{}_idx", "c".repeat(58));
    assert_eq!(unprefixed.len(), 63);
    assert!(!is_clone_name(&long, &unprefixed));
}

#[test]
fn a_cloned_triggers_own_comment_and_disabled_state_are_named_as_lost() {
    let world = |state: (bool, Option<&str>)| {
        app(Contents {
            tables: vec![
                parent_of(
                    vec![column("k", "integer")],
                    vec![],
                    vec![row_trigger("audit", (true, None))],
                ),
                partition_of(
                    "app.p",
                    vec![column("k", "integer")],
                    vec![],
                    vec![],
                    vec![row_trigger("audit", state)],
                ),
            ],
            functions: vec![trigger_function()],
            ..Contents::default()
        })
    };
    assert_eq!(warnings_of(&world((true, None))), Vec::<String>::new());
    assert_eq!(
        warnings_of(&world((true, Some("Own")))),
        ["ClonedTriggerStateLost Trigger app.c.audit"]
    );
    assert_eq!(
        warnings_of(&world((false, None))),
        ["ClonedTriggerStateLost Trigger app.c.audit"]
    );
    assert_eq!(
        warnings_between(&world((true, None)), &world((false, None))),
        ["ClonedTriggerStateLost Trigger app.c.audit"]
    );
    assert_eq!(
        warnings_between(&world((true, None)), &world((true, Some("Own")))),
        ["ClonedTriggerStateLost Trigger app.c.audit"]
    );
    let conditional = || {
        trigger_of(
            "audit",
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            None,
            Some("true -- always"),
            (true, None),
        )
    };
    let conditioned = app(Contents {
        tables: vec![
            parent_of(vec![column("k", "integer")], vec![], vec![conditional()]),
            partition_of(
                "app.p",
                vec![column("k", "integer")],
                vec![],
                vec![],
                vec![conditional()],
            ),
        ],
        functions: vec![trigger_function()],
        ..Contents::default()
    });
    assert_eq!(
        warnings_of(&conditioned),
        ["TextEndsInLineComment Trigger app.p.audit"]
    );
}

#[test]
fn a_partition_key_postgresql_rejects_is_named() {
    let invalid = "PartitionKeyInvalid Table app.p";
    assert_eq!(warnings_of(&tables(vec![keyed_by(&[])])), [invalid]);
    assert_eq!(
        warnings_of(&tables(vec![keyed_by(&["k", "  "])])),
        [invalid]
    );
    assert_eq!(
        warnings_of(&tables(vec![keyed_by(&["missing"])])),
        [invalid]
    );
    assert_eq!(warnings_of(&tables(vec![keyed_by(&["\"K\""])])), [invalid]);
    for valid in [
        &["k"][..],
        &["K"][..],
        &["\"k\""][..],
        &["(k + 1)"][..],
        &["lower((k)::text)"][..],
    ] {
        assert_eq!(
            warnings_of(&tables(vec![keyed_by(valid)])),
            Vec::<String>::new()
        );
    }
}
