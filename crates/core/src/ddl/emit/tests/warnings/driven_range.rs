//! Deterministic worlds of independent slots, each one entity whose
//! warned state the generator draws: a full generation of the target, then
//! a diff from a base whose slots the generator alters. The generator
//! records the warning each draw implies; the assembled warnings must be
//! exactly those, nothing else.

use std::collections::BTreeMap;

use super::*;
use proptest::prelude::RngCore;
use proptest::test_runner::{RngAlgorithm, TestRng};

const CASES: usize = 2000;

/// The shapes a full-generation slot takes, each with the warning its
/// drawn state implies.
const CREATE_SHAPES: usize = 13;

/// The shapes a diff slot takes.
const ALTER_SHAPES: usize = 4;

struct Rng(TestRng);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        (self.0.next_u64() % bound as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.0.next_u64() % 100 < percent
    }
}

/// What the generator builds and expects.
#[derive(Default)]
struct World {
    contents: Contents,
    expected: Vec<String>,
}

impl World {
    fn expect(&mut self, kind: WarningKind, subject: &str) {
        self.expected.push(format!("{kind:?} {subject}"));
    }
}

fn simple_function(function_name: &str, language_name: &str, cost: f64) -> Function {
    routine(
        function_name,
        "integer",
        language_name,
        Volatility::Volatile,
        cost,
        "BEGIN RETURN 1; END",
        None,
    )
}

/// One full-generation slot of `shape`, warned or not.
fn create_slot(world: &mut World, shape: usize, slot: usize, warned: bool) {
    let contents = &mut world.contents;
    let subject: String;
    let kind = match shape {
        0 => {
            let sequence_name = format!("s{slot}");
            contents
                .sequences
                .push(bounded_sequence(&sequence_name, warned, (1, 100), None));
            subject = format!("Sequence app.{sequence_name}");
            WarningKind::RequiresPostgres15
        }
        1 => {
            let table_name = format!("u{slot}");
            contents.tables.push(keyed_table(
                &table_name,
                vec![column("id", "integer")],
                vec![constraint(
                    &format!("{table_name}_key"),
                    unique(&["id"], warned),
                )],
                vec![],
            ));
            subject = format!("Constraint app.{table_name}.{table_name}_key");
            WarningKind::RequiresPostgres15
        }
        2 => {
            let table_name = format!("x{slot}");
            let match_type = if warned {
                MatchType::Partial
            } else {
                MatchType::Simple
            };
            contents.tables.push(keyed_table(
                &table_name,
                vec![column("id", "integer"), column("r", "integer")],
                vec![
                    constraint(&format!("{table_name}_pkey"), primary_key(&["id"])),
                    constraint(
                        &format!("{table_name}_fk"),
                        foreign_key(
                            &["r"],
                            &format!("app.{table_name}"),
                            &["id"],
                            DeleteAction::NoAction,
                            ReferentialAction::NoAction,
                            match_type,
                        ),
                    ),
                ],
                vec![],
            ));
            subject = format!("Constraint app.{table_name}.{table_name}_fk");
            WarningKind::MatchPartial
        }
        3 => {
            let table_name = format!("n{slot}");
            contents.tables.push(keyed_table(
                &table_name,
                vec![column("r", "integer")],
                vec![],
                vec![index_of(
                    &format!("{table_name}_idx"),
                    "btree",
                    vec![on("r")],
                    warned,
                    None,
                )],
            ));
            subject = format!("Index app.{table_name}.{table_name}_idx");
            WarningKind::RequiresPostgres15
        }
        4 => {
            let view_name = format!("v{slot}");
            contents.views.push(view(
                &view_name,
                vec![view_column("id", "integer", None)],
                "SELECT 1 AS id",
                &[],
                (None, false, warned),
                None,
            ));
            subject = format!("View app.{view_name}");
            WarningKind::RequiresPostgres15
        }
        5 => {
            let function_name = format!("f{slot}");
            let (language_name, cost) = if warned {
                ("c", 1.0)
            } else {
                ("plpgsql", 100.0)
            };
            contents
                .functions
                .push(simple_function(&function_name, language_name, cost));
            subject = format!("Function app.{function_name}");
            WarningKind::RoutineWithoutLibrary
        }
        6 => {
            let function_name = format!("g{slot}");
            let cost = if warned { 0.0 } else { 100.0 };
            contents
                .functions
                .push(simple_function(&function_name, "plpgsql", cost));
            subject = format!("Function app.{function_name}");
            WarningKind::InvalidRoutineCost
        }
        7 => {
            let procedure_name = format!("p{slot}");
            let mode = if warned {
                ArgumentMode::Table
            } else {
                ArgumentMode::In
            };
            contents.procedures.push(procedure_of(
                &procedure_name,
                vec![argument(Some("r"), "integer", mode, None)],
                "BEGIN END",
            ));
            subject = format!("Procedure app.{procedure_name}");
            WarningKind::ProcedureTableArgumentDropped
        }
        8 => {
            let table_name = format!("tr{slot}");
            let timing = if warned {
                TriggerTiming::InsteadOf
            } else {
                TriggerTiming::After
            };
            contents.tables.push(triggered_table(
                &table_name,
                vec![column("id", "integer")],
                vec![trigger_of(
                    &format!("{table_name}_t"),
                    timing,
                    vec![TriggerEvent::Insert],
                    TriggerLevel::Row,
                    None,
                    None,
                    (true, None),
                )],
            ));
            subject = format!("Trigger app.{table_name}.{table_name}_t");
            WarningKind::InsteadOfTriggerOnTable
        }
        9 => {
            let table_name = format!("cm{slot}");
            let default = if warned { "0 -- zero" } else { "0" };
            contents.tables.push(table(
                &table_name,
                vec![ruled_column(
                    "c",
                    "integer",
                    ColumnGenerationRule::DefaultExpression(default.to_owned()),
                )],
            ));
            subject = format!("Column app.{table_name}.c");
            WarningKind::TextEndsInLineComment
        }
        10 => {
            let table_name = format!("id{slot}");
            let sequence_type = if warned { "bigint" } else { "integer" };
            contents.tables.push(table(
                &table_name,
                vec![ruled_column(
                    "c",
                    "integer",
                    ColumnGenerationRule::Identity(
                        IdentityGeneration::Always,
                        sequence(sequence_type, 1, 1, (1, 100)),
                    ),
                )],
            ));
            subject = format!("Column app.{table_name}.c");
            WarningKind::IdentityOptionsUnstated
        }
        11 => {
            let table_name = format!("pk{slot}");
            let key = if warned { "missing" } else { "k" };
            contents.tables.push(Table::new(
                id(&format!("tbl_{table_name}")),
                name(&table_name),
                None,
                false,
                vec![column("k", "integer")],
                vec![],
                vec![],
                vec![],
                RowSecurity::new(false, false),
                vec![],
                Some(Partitioning::new(PartitionStrategy::Hash, strings(&[key]))),
                None,
            ));
            subject = format!("Table app.{table_name}");
            WarningKind::PartitionKeyInvalid
        }
        _ => {
            let table_name = format!("co{slot}");
            let collation = warned.then_some("C");
            contents.tables.push(table(
                &table_name,
                vec![full_column(
                    "c",
                    "text",
                    collation,
                    false,
                    ColumnGenerationRule::None,
                    None,
                )],
            ));
            subject = format!("Column app.{table_name}.c");
            WarningKind::ResolvedThroughSearchPath
        }
    };
    if warned {
        world.expect(kind, &subject);
    }
}

/// One diff slot of `shape`: its base entity goes to `base`, its target
/// one to `target`, and its expected warnings to `target`.
fn alter_slot(rng: &mut Rng, base: &mut World, target: &mut World, shape: usize, slot: usize) {
    match shape {
        0 => {
            let sequence_name = format!("sa{slot}");
            let bounds = [(1, 100), (5, 100), (1, 50), (5, 50)];
            let before = bounds[rng.below(bounds.len())];
            let after = bounds[rng.below(bounds.len())];
            let (logged_before, logged_after) = (rng.chance(50), rng.chance(50));
            base.contents.sequences.push(bounded_sequence(
                &sequence_name,
                logged_before,
                before,
                None,
            ));
            target.contents.sequences.push(bounded_sequence(
                &sequence_name,
                logged_after,
                after,
                None,
            ));
            let subject = format!("Sequence app.{sequence_name}");
            if logged_before != logged_after {
                target.expect(WarningKind::RequiresPostgres15, &subject);
            }
            if after.0 > before.0 || after.1 < before.1 {
                target.expect(WarningKind::SequenceBoundsAgainstCurrentValue, &subject);
            }
        }
        1 => {
            let enum_name = format!("e{slot}");
            let mut labels = vec!["a".to_owned(), "b".to_owned()];
            base.contents.enums.push(EnumType::new(
                id(&format!("enum_{enum_name}")),
                name(&enum_name),
                labels.clone(),
                None,
            ));
            let reordered = rng.chance(30);
            if reordered {
                labels.swap(0, 1);
            }
            let added = rng.below(3);
            labels.extend((0..added).map(|n| format!("n{n}")));
            target.contents.enums.push(EnumType::new(
                id(&format!("enum_{enum_name}")),
                name(&enum_name),
                labels,
                None,
            ));
            let subject = format!("Enum app.{enum_name}");
            if reordered {
                target.expect(WarningKind::Rebuild, &subject);
            } else if added > 0 {
                target.expect(WarningKind::EnumValueAdded, &subject);
            }
        }
        2 => {
            let table_name = format!("nn{slot}");
            let (before, after) = (rng.chance(50), rng.chance(50));
            let nullable = |not_null| {
                full_column(
                    "c",
                    "integer",
                    None,
                    not_null,
                    ColumnGenerationRule::None,
                    None,
                )
            };
            base.contents
                .tables
                .push(table(&table_name, vec![nullable(before)]));
            target
                .contents
                .tables
                .push(table(&table_name, vec![nullable(after)]));
            if !before && after {
                target.expect(
                    WarningKind::NotNullOnExistingRows,
                    &format!("Column app.{table_name}.c"),
                );
            }
        }
        _ => {
            let table_name = format!("rt{slot}");
            let retyped = rng.chance(50);
            base.contents
                .tables
                .push(table(&table_name, vec![column("c", "integer")]));
            let type_name = if retyped { "bigint" } else { "integer" };
            target
                .contents
                .tables
                .push(table(&table_name, vec![column("c", type_name)]));
            if retyped {
                target.expect(
                    WarningKind::ColumnRetyped,
                    &format!("Column app.{table_name}.c"),
                );
            }
        }
    }
}

/// `"<warning kind> <entity kind> <schema>.[<table>.]<name>"`, sorted.
fn assembled(base: &[SchemaModel], target: &[SchemaModel]) -> Vec<String> {
    let mut labels = warnings_between(base, target);
    labels.sort();
    labels
}

#[test]
fn every_drawn_state_is_warned_exactly_over_the_driven_range() {
    let mut rng = Rng(TestRng::deterministic_rng(RngAlgorithm::ChaCha));
    let mut per_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut slots = 0;
    for case in 0..CASES {
        let mut created = World::default();
        created.contents.functions.push(trigger_function());
        for slot in 0..1 + rng.below(6) {
            let shape = rng.below(CREATE_SHAPES);
            let warned = rng.chance(50);
            create_slot(&mut created, shape, slot, warned);
            slots += 1;
        }
        let mut expected = std::mem::take(&mut created.expected);
        expected.sort();
        let target = app(created.contents);
        let actual = assembled(&[], &target);
        assert_eq!(actual, expected, "full generation, case {case}");

        let (mut base, mut altered) = (World::default(), World::default());
        for slot in 0..1 + rng.below(6) {
            let shape = rng.below(ALTER_SHAPES);
            alter_slot(&mut rng, &mut base, &mut altered, shape, slot);
            slots += 1;
        }
        let mut expected_alters = std::mem::take(&mut altered.expected);
        expected_alters.sort();
        let actual_alters = assembled(&app(base.contents), &app(altered.contents));
        assert_eq!(actual_alters, expected_alters, "diff, case {case}");

        for label in actual.iter().chain(&actual_alters) {
            let kind = label.split(' ').next().unwrap_or_default().to_owned();
            *per_kind.entry(kind).or_default() += 1;
        }
    }
    let total: usize = per_kind.values().sum();
    eprintln!("driven range: {CASES} cases, {slots} slots, {total} warnings: {per_kind:?}");
    // Ten kinds from the full generation's shapes (four of them share
    // RequiresPostgres15), five more from the diff's.
    assert_eq!(per_kind.len(), 15, "every drawn kind occurs: {per_kind:?}");
}
