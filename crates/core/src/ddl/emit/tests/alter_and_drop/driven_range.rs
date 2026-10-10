//! Deterministic worlds of independent alters and drops: each world holds
//! slots, one entity each, which a slot keeps, alters, or drops. The
//! generator spells each slot's statements from hand-written tables and
//! the values it drew; the script must be those blocks, each contiguous
//! and in its own order, and nothing else.

use std::collections::BTreeMap;

use super::*;
use proptest::prelude::RngCore;
use proptest::test_runner::{RngAlgorithm, TestRng};

const CASES: usize = 1500;

/// (stem, quoted): a name is its stem and a lowercase suffix, so the stem
/// decides whether `quote_ident()` quotes it.
const STEMS: [(&str, bool); 6] = [
    ("item", false),
    ("Item", true),
    ("two words", true),
    ("q\"t", true),
    ("ab_c", false),
    ("x1", false),
];

/// (stored, spelled) schema names.
const SCHEMAS: [(&str, &str); 2] = [("app", "app"), ("App", "\"App\"")];

/// (stored, literal) comments.
const COMMENTS: [(&str, &str); 3] = [
    ("Plain", "'Plain'"),
    ("it's", "'it''s'"),
    ("a\\b", "E'a\\\\b'"),
];

/// (stored, literal) enum labels.
const LABELS: [(&str, &str); 6] = [
    ("v0", "'v0'"),
    ("v1", "'v1'"),
    ("it's", "'it''s'"),
    ("V3", "'V3'"),
    ("n4", "'n4'"),
    ("n5", "'n5'"),
];

/// (name, expression) domain checks.
const CHECKS: [(&str, &str); 4] = [
    ("c_pos", "VALUE > 0"),
    ("c_small", "VALUE < 100"),
    ("c_odd", "VALUE <> 7"),
    ("c_big", "VALUE > -5"),
];

struct Rng(TestRng);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        (self.0.next_u64() % bound as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.0.next_u64() % 100 < percent
    }

    /// A stored name and its spelling: a stem, then `_`, `tag`, and `slot`.
    fn name(&mut self, tag: &str, slot: usize) -> (String, String) {
        let (stem, quoted) = STEMS[self.below(STEMS.len())];
        let stored = format!("{stem}_{tag}{slot}");
        let spelled = if quoted {
            format!("\"{}\"", stored.replace('"', "\"\""))
        } else {
            stored.clone()
        };
        (stored, spelled)
    }

    fn comment(&mut self) -> Option<&'static str> {
        if self.chance(40) {
            None
        } else {
            Some(COMMENTS[self.below(COMMENTS.len())].0)
        }
    }

    /// A base and a target comment.
    fn comments(&mut self) -> (Option<&'static str>, Option<&'static str>) {
        let before = self.comment();
        let after = if self.chance(50) {
            before
        } else {
            self.comment()
        };
        (before, after)
    }
}

fn literal(comment: Option<&str>) -> &'static str {
    match comment {
        None => "NULL",
        Some(stored) => {
            COMMENTS
                .iter()
                .find(|(text, _)| *text == stored)
                .expect("comments are drawn from COMMENTS")
                .1
        }
    }
}

fn comment_line(
    object_kind: &str,
    object: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> Option<String> {
    (before != after).then(|| format!("COMMENT ON {object_kind} {object} IS {}", literal(after)))
}

fn label_literal(label: &str) -> &'static str {
    LABELS
        .iter()
        .find(|(stored, _)| *stored == label)
        .expect("labels are drawn from LABELS")
        .1
}

/// One world: both models and each slot's expected statements.
#[derive(Default)]
struct World {
    base: Contents,
    target: Contents,
    blocks: Vec<Vec<String>>,
}

/// The slot kinds and what each one did, counted.
type Counts = BTreeMap<&'static str, usize>;

struct Slot<'w> {
    rng: &'w mut Rng,
    world: &'w mut World,
    counts: &'w mut Counts,
    index: usize,
    /// The schema's spelling.
    schema: &'static str,
    /// The schema's stored name.
    stored_schema: &'static str,
}

impl Slot<'_> {
    fn count(&mut self, what: &'static str) {
        *self.counts.entry(what).or_default() += 1;
    }

    fn block(&mut self, statements: Vec<String>) {
        self.world.blocks.push(statements);
    }

    /// The target name: the base one, or a renamed one when `renamed`.
    fn renamed(&mut self, base: &(String, String), tag: &str) -> ((String, String), bool) {
        if self.rng.chance(35) {
            let renamed = self.rng.name(tag, self.index);
            self.count("renamed");
            (renamed, true)
        } else {
            (base.clone(), false)
        }
    }

    fn sequence(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("s", index);
        let start = 1 + self.rng.below(50) as i64;
        let increment = 1 + self.rng.below(3) as i64;
        let cache = 1 + self.rng.below(5) as i64;
        let cycle = self.rng.chance(50);
        let (before, after) = self.rng.comments();
        let make = |sequence_name: &str,
                    values: (i64, i64, i64, i64, i64, bool),
                    comment: Option<&str>| {
            Sequence::new(
                id(&format!("seq_{index}")),
                name(sequence_name),
                data_type("bigint"),
                false,
                values.0,
                values.1,
                values.2,
                values.3,
                values.4,
                values.5,
                None,
                comment.map(str::to_owned),
            )
        };
        let old = (start, increment, 1, i64::MAX, cache, cycle);
        self.world
            .base
            .sequences
            .push(make(&base_name.0, old, before));
        if self.rng.chance(20) {
            self.count("sequence dropped");
            self.block(vec![format!("DROP SEQUENCE {s}.{}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "sr");
        let new = (
            if self.rng.chance(50) {
                start + 1 + self.rng.below(9) as i64
            } else {
                start
            },
            if self.rng.chance(40) {
                increment + 1
            } else {
                increment
            },
            if self.rng.chance(30) { 0 } else { 1 },
            if self.rng.chance(30) {
                1_000_000
            } else {
                i64::MAX
            },
            if self.rng.chance(40) {
                cache + 1
            } else {
                cache
            },
            if self.rng.chance(40) { !cycle } else { cycle },
        );
        self.world
            .target
            .sequences
            .push(make(&target_name.0, new, after));
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER SEQUENCE {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        let mut options = Vec::new();
        for (option, was, is) in [
            ("START WITH", old.0, new.0),
            ("INCREMENT BY", old.1, new.1),
            ("MINVALUE", old.2, new.2),
            ("MAXVALUE", old.3, new.3),
            ("CACHE", old.4, new.4),
        ] {
            if was != is {
                options.push(format!("{option} {is}"));
            }
        }
        if old.5 != new.5 {
            options.push(if new.5 { "CYCLE" } else { "NO CYCLE" }.to_owned());
        }
        let qualified = format!("{s}.{}", target_name.1);
        if !options.is_empty() {
            self.count("sequence options");
            lines.push(format!("ALTER SEQUENCE {qualified} {}", options.join(" ")));
        }
        lines.extend(comment_line("SEQUENCE", &qualified, before, after));
        self.block(lines);
    }

    fn enum_type(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("e", index);
        let count = 2 + self.rng.below(3);
        let labels: Vec<&str> = LABELS[..4]
            .iter()
            .map(|(stored, _)| *stored)
            .take(count)
            .collect();
        let (before, after) = self.rng.comments();
        let make = |enum_name: &str, labels: &[&str], comment: Option<&str>| {
            enum_of(&format!("enm_{index}"), enum_name, labels, comment)
        };
        self.world
            .base
            .enums
            .push(make(&base_name.0, &labels, before));
        let variant = self.rng.below(4);
        if variant == 0 {
            self.count("enum dropped");
            self.block(vec![format!("DROP TYPE {s}.{}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "er");
        let qualified = format!("{s}.{}", target_name.1);
        let mut lines = Vec::new();
        let mut target = labels.clone();
        let mut label_lines = Vec::new();
        match variant {
            1 => {
                self.count("enum labels added");
                for added in ["n4", "n5"].into_iter().take(1 + self.rng.below(2)) {
                    let at = self.rng.below(target.len() + 1);
                    target.insert(at, added);
                }
                for (position, label) in target.iter().enumerate() {
                    if labels.contains(label) {
                        continue;
                    }
                    let neighbour = if position > 0 {
                        format!(" AFTER {}", label_literal(target[position - 1]))
                    } else {
                        format!(" BEFORE {}", label_literal(labels[0]))
                    };
                    label_lines.push(format!(
                        "ALTER TYPE {qualified} ADD VALUE {}{neighbour}",
                        label_literal(label)
                    ));
                }
            }
            2 => {
                self.count("enum label renamed");
                let at = self.rng.below(target.len());
                target[at] = "n4";
                label_lines.push(format!(
                    "ALTER TYPE {qualified} RENAME VALUE {} TO 'n4'",
                    label_literal(labels[at])
                ));
            }
            _ => {
                self.count("enum rebuilt");
                target.swap(0, 1);
                let listed: Vec<&str> = target.iter().map(|label| label_literal(label)).collect();
                lines.push(format!("DROP TYPE {s}.{}", base_name.1));
                lines.push(format!(
                    "CREATE TYPE {qualified} AS ENUM ({})",
                    listed.join(", ")
                ));
                if let Some(comment) = after {
                    lines.push(format!(
                        "COMMENT ON TYPE {qualified} IS {}",
                        literal(Some(comment))
                    ));
                }
                self.world
                    .target
                    .enums
                    .push(make(&target_name.0, &target, after));
                self.block(lines);
                return;
            }
        }
        self.world
            .target
            .enums
            .push(make(&target_name.0, &target, after));
        if renamed {
            lines.push(format!(
                "ALTER TYPE {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        lines.extend(label_lines);
        lines.extend(comment_line("TYPE", &qualified, before, after));
        self.block(lines);
    }

    fn domain(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("d", index);
        let default = if self.rng.chance(50) { Some("0") } else { None };
        let not_null = self.rng.chance(50);
        let held = 1 + self.rng.below(2);
        let checks: Vec<(&str, &str, bool)> = CHECKS[..held]
            .iter()
            .map(|(check, expression)| (*check, *expression, self.rng.chance(40)))
            .collect();
        let (before, after) = self.rng.comments();
        let make = |domain_name: &str,
                    base_type: &str,
                    default: Option<&str>,
                    not_null: bool,
                    checks: &[(&str, &str, bool)],
                    comment: Option<&str>| {
            DomainType::new(
                id(&format!("dom_{index}")),
                name(domain_name),
                data_type(base_type),
                None,
                not_null,
                default.map(str::to_owned),
                checks
                    .iter()
                    .map(|(check, expression, pending)| {
                        domain_check(Some(check), expression, *pending)
                    })
                    .collect(),
                comment.map(str::to_owned),
            )
        };
        self.world.base.domains.push(make(
            &base_name.0,
            "integer",
            default,
            not_null,
            &checks,
            before,
        ));
        if self.rng.chance(15) {
            self.count("domain dropped");
            self.block(vec![format!("DROP DOMAIN {s}.{}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "dr");
        let qualified = format!("{s}.{}", target_name.1);
        let new_default = match self.rng.below(3) {
            0 => default,
            1 => None,
            _ => Some("1"),
        };
        let new_not_null = if self.rng.chance(40) {
            !not_null
        } else {
            not_null
        };
        if self.rng.chance(20) {
            self.count("domain rebuilt");
            self.world.target.domains.push(make(
                &target_name.0,
                "bigint",
                new_default,
                new_not_null,
                &checks,
                after,
            ));
            let mut created = format!("CREATE DOMAIN {qualified} AS bigint");
            if let Some(default) = new_default {
                created.push_str(&format!(" DEFAULT ({default})"));
            }
            if new_not_null {
                created.push_str(" NOT NULL");
            }
            for (check, expression, _) in checks.iter().filter(|c| !c.2) {
                created.push_str(&format!(" CONSTRAINT {check} CHECK ({expression})"));
            }
            let mut lines = vec![format!("DROP DOMAIN {s}.{}", base_name.1), created];
            for (check, expression, _) in checks.iter().filter(|c| c.2) {
                lines.push(format!(
                    "ALTER DOMAIN {qualified} ADD CONSTRAINT {check} CHECK ({expression}) NOT VALID"
                ));
            }
            if let Some(comment) = after {
                lines.push(format!(
                    "COMMENT ON DOMAIN {qualified} IS {}",
                    literal(Some(comment))
                ));
            }
            self.block(lines);
            return;
        }
        let mut kept = Vec::new();
        let mut dropped = Vec::new();
        let mut validated = Vec::new();
        for &(check, expression, pending) in &checks {
            if self.rng.chance(25) {
                dropped.push(check);
            } else if pending && self.rng.chance(50) {
                validated.push(check);
                kept.push((check, expression, false));
            } else {
                kept.push((check, expression, pending));
            }
        }
        let mut added = Vec::new();
        if self.rng.chance(50) {
            let (check, expression) = CHECKS[2 + self.rng.below(2)];
            let pending = self.rng.chance(50);
            kept.push((check, expression, pending));
            added.push((check, expression, pending));
        }
        self.world.target.domains.push(make(
            &target_name.0,
            "integer",
            new_default,
            new_not_null,
            &kept,
            after,
        ));
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER DOMAIN {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        if new_default != default {
            lines.push(match new_default {
                Some(value) => format!("ALTER DOMAIN {qualified} SET DEFAULT ({value})"),
                None => format!("ALTER DOMAIN {qualified} DROP DEFAULT"),
            });
        }
        if new_not_null != not_null {
            let verb = if new_not_null { "SET" } else { "DROP" };
            lines.push(format!("ALTER DOMAIN {qualified} {verb} NOT NULL"));
        }
        for check in &dropped {
            self.count("domain check dropped");
            lines.push(format!("ALTER DOMAIN {qualified} DROP CONSTRAINT {check}"));
        }
        for check in &validated {
            self.count("domain check validated");
            lines.push(format!(
                "ALTER DOMAIN {qualified} VALIDATE CONSTRAINT {check}"
            ));
        }
        for (check, expression, pending) in &added {
            self.count("domain check added");
            let not_valid = if *pending { " NOT VALID" } else { "" };
            lines.push(format!(
                "ALTER DOMAIN {qualified} ADD CONSTRAINT {check} CHECK ({expression}){not_valid}"
            ));
        }
        lines.extend(comment_line("DOMAIN", &qualified, before, after));
        self.block(lines);
    }

    fn composite(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("c", index);
        let held: Vec<(&str, &str, Option<&str>)> =
            [("a0", "integer"), ("a1", "text"), ("a2", "date")]
                .into_iter()
                .take(2 + self.rng.below(2))
                .map(|(attribute, type_name)| (attribute, type_name, self.rng.comment()))
                .collect();
        let (before, after) = self.rng.comments();
        let make = |composite_name: &str,
                    attributes: &[(&str, &str, Option<&str>)],
                    comment: Option<&str>| {
            CompositeType::new(
                id(&format!("cmp_{index}")),
                name(composite_name),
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
                comment.map(str::to_owned),
            )
        };
        self.world
            .base
            .composites
            .push(make(&base_name.0, &held, before));
        if self.rng.chance(15) {
            self.count("composite dropped");
            self.block(vec![format!("DROP TYPE {s}.{}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "cr");
        let qualified = format!("{s}.{}", target_name.1);
        if self.rng.chance(20) {
            self.count("composite rebuilt");
            let mut moved = held.clone();
            moved.swap(0, 1);
            self.world
                .target
                .composites
                .push(make(&target_name.0, &moved, after));
            let listed: Vec<String> = moved.iter().map(|(a, t, _)| format!("{a} {t}")).collect();
            let mut lines = vec![
                format!("DROP TYPE {s}.{}", base_name.1),
                format!("CREATE TYPE {qualified} AS ({})", listed.join(", ")),
            ];
            if let Some(comment) = after {
                lines.push(format!(
                    "COMMENT ON TYPE {qualified} IS {}",
                    literal(Some(comment))
                ));
            }
            for (attribute, _, comment) in &moved {
                if let Some(comment) = comment {
                    lines.push(format!(
                        "COMMENT ON COLUMN {qualified}.{attribute} IS {}",
                        literal(Some(comment))
                    ));
                }
            }
            self.block(lines);
            return;
        }
        let mut target: Vec<(&str, &str, Option<&str>)> = Vec::new();
        let mut dropped = Vec::new();
        let mut retyped = Vec::new();
        for &(attribute, type_name, comment) in &held {
            if self.rng.chance(20) {
                dropped.push(attribute);
                continue;
            }
            let new_type = if type_name == "integer" && self.rng.chance(50) {
                retyped.push(attribute);
                "bigint"
            } else {
                type_name
            };
            let new_comment = if self.rng.chance(30) {
                self.rng.comment()
            } else {
                comment
            };
            target.push((attribute, new_type, new_comment));
        }
        let appended = self
            .rng
            .chance(40)
            .then(|| ("z9", "date", self.rng.comment()));
        target.extend(appended);
        self.world
            .target
            .composites
            .push(make(&target_name.0, &target, after));
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER TYPE {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        for attribute in &dropped {
            self.count("composite attribute dropped");
            lines.push(format!("ALTER TYPE {qualified} DROP ATTRIBUTE {attribute}"));
        }
        for attribute in &retyped {
            self.count("composite attribute retyped");
            lines.push(format!(
                "ALTER TYPE {qualified} ALTER ATTRIBUTE {attribute} TYPE bigint"
            ));
        }
        if appended.is_some() {
            self.count("composite attribute added");
            lines.push(format!("ALTER TYPE {qualified} ADD ATTRIBUTE z9 date"));
        }
        lines.extend(comment_line("TYPE", &qualified, before, after));
        for (attribute, _, comment) in &target {
            let old = held
                .iter()
                .find(|held| held.0 == *attribute)
                .and_then(|held| held.2);
            lines.extend(comment_line(
                "COLUMN",
                &format!("{qualified}.{attribute}"),
                old,
                *comment,
            ));
        }
        self.block(lines);
    }

    fn table(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("t", index);
        let unlogged = self.rng.chance(30);
        let (enabled, forced) = (self.rng.chance(50), self.rng.chance(50));
        let (before, after) = self.rng.comments();
        let indexed = self.rng.chance(30);
        let make =
            |table_name: &str, unlogged: bool, security: (bool, bool), comment: Option<&str>| {
                Table::new(
                    id(&format!("tbl_{index}")),
                    name(table_name),
                    comment.map(str::to_owned),
                    unlogged,
                    vec![column("id", "integer")],
                    vec![],
                    if indexed {
                        vec![index_named(
                            &format!("idx_{index}"),
                            &format!("tix{index}"),
                            "id",
                        )]
                    } else {
                        vec![]
                    },
                    vec![],
                    RowSecurity::new(security.0, security.1),
                    vec![],
                    None,
                    None,
                )
            };
        self.world
            .base
            .tables
            .push(make(&base_name.0, unlogged, (enabled, forced), before));
        if self.rng.chance(20) {
            self.count("table dropped");
            let mut lines = Vec::new();
            if indexed {
                lines.push(format!("DROP INDEX {s}.tix{index}"));
            }
            lines.push(format!("DROP TABLE {s}.{}", base_name.1));
            self.block(lines);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "tr");
        let new_unlogged = if self.rng.chance(40) {
            !unlogged
        } else {
            unlogged
        };
        let new_enabled = if self.rng.chance(40) {
            !enabled
        } else {
            enabled
        };
        let new_forced = if self.rng.chance(40) { !forced } else { forced };
        self.world.target.tables.push(make(
            &target_name.0,
            new_unlogged,
            (new_enabled, new_forced),
            after,
        ));
        let qualified = format!("{s}.{}", target_name.1);
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER TABLE {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        if new_unlogged != unlogged {
            self.count("table persistence");
            let persistence = if new_unlogged { "UNLOGGED" } else { "LOGGED" };
            lines.push(format!("ALTER TABLE {qualified} SET {persistence}"));
        }
        if new_enabled != enabled {
            let verb = if new_enabled { "ENABLE" } else { "DISABLE" };
            lines.push(format!("ALTER TABLE {qualified} {verb} ROW LEVEL SECURITY"));
        }
        if new_forced != forced {
            let verb = if new_forced { "FORCE" } else { "NO FORCE" };
            lines.push(format!("ALTER TABLE {qualified} {verb} ROW LEVEL SECURITY"));
        }
        lines.extend(comment_line("TABLE", &qualified, before, after));
        self.block(lines);
    }

    /// A table `m<index>` with the given base and target members, in both
    /// models; its spelling. The slot's subject is one of its members.
    fn member_table(
        &mut self,
        columns: (Vec<Column>, Vec<Column>),
        constraints: (Vec<Constraint>, Vec<Constraint>),
        indexes: (Vec<Index>, Vec<Index>),
        triggers: (Vec<Trigger>, Vec<Trigger>),
        policies: (Vec<RlsPolicy>, Vec<RlsPolicy>),
    ) -> String {
        let index = self.index;
        let table_name = format!("m{index}");
        let make = |columns, constraints, indexes, triggers, policies| {
            table_with(
                &format!("tbl_m{index}"),
                &table_name,
                columns,
                constraints,
                indexes,
                triggers,
                policies,
            )
        };
        self.world.base.tables.push(make(
            columns.0,
            constraints.0,
            indexes.0,
            triggers.0,
            policies.0,
        ));
        self.world.target.tables.push(make(
            columns.1,
            constraints.1,
            indexes.1,
            triggers.1,
            policies.1,
        ));
        format!("{}.{table_name}", self.schema)
    }

    fn column(&mut self) {
        let index = self.index;
        let base_name = self.rng.name("k", index);
        let not_null = self.rng.chance(50);
        let default = if self.rng.chance(50) { Some("0") } else { None };
        let (before, after) = self.rng.comments();
        let make = |column_name: &str,
                    type_name: &str,
                    not_null: bool,
                    default: Option<&str>,
                    comment: Option<&str>| {
            Column::new(
                id(&format!("col_k{index}")),
                name(column_name),
                data_type(type_name),
                None,
                not_null,
                default.map_or(ColumnGenerationRule::None, |d| {
                    ColumnGenerationRule::DefaultExpression(d.to_owned())
                }),
                comment.map(str::to_owned),
            )
        };
        let subject = make(&base_name.0, "integer", not_null, default, before);
        if self.rng.chance(20) {
            self.count("column dropped");
            let table = self.member_table(
                (
                    vec![column("id", "integer"), subject],
                    vec![column("id", "integer")],
                ),
                (vec![], vec![]),
                (vec![], vec![]),
                (vec![], vec![]),
                (vec![], vec![]),
            );
            self.block(vec![format!(
                "ALTER TABLE {table} DROP COLUMN {}",
                base_name.1
            )]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "kr");
        let retyped = self.rng.chance(40);
        let new_not_null = if self.rng.chance(40) {
            !not_null
        } else {
            not_null
        };
        let new_default = match self.rng.below(3) {
            0 => default,
            1 => None,
            _ => Some("1"),
        };
        let changed = make(
            &target_name.0,
            if retyped { "bigint" } else { "integer" },
            new_not_null,
            new_default,
            after,
        );
        let table = self.member_table(
            (
                vec![column("id", "integer"), subject],
                vec![column("id", "integer"), changed],
            ),
            (vec![], vec![]),
            (vec![], vec![]),
            (vec![], vec![]),
            (vec![], vec![]),
        );
        let alter = |action: String| {
            format!(
                "ALTER TABLE {table} ALTER COLUMN {} {action}",
                target_name.1
            )
        };
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER TABLE {table} RENAME COLUMN {} TO {}",
                base_name.1, target_name.1
            ));
        }
        if default.is_some() && new_default.is_none() {
            lines.push(alter("DROP DEFAULT".to_owned()));
        }
        if not_null && !new_not_null {
            lines.push(alter("DROP NOT NULL".to_owned()));
        }
        if retyped {
            self.count("column retyped");
            lines.push(alter("TYPE bigint".to_owned()));
        }
        if !not_null && new_not_null {
            lines.push(alter("SET NOT NULL".to_owned()));
        }
        if let Some(value) = new_default.filter(|_| new_default != default) {
            self.count("column default set");
            lines.push(alter(format!("SET DEFAULT ({value})")));
        }
        lines.extend(comment_line(
            "COLUMN",
            &format!("{table}.{}", target_name.1),
            before,
            after,
        ));
        self.block(lines);
    }

    fn check_constraint(&mut self) {
        let index = self.index;
        let base_name = self.rng.name("ck", index);
        let pending = self.rng.chance(50);
        let make = |constraint_name: &str, expression: &str, pending: bool| {
            named_constraint(
                &format!("con_{index}"),
                constraint_name,
                check(expression, pending, false),
            )
        };
        let columns = || vec![column("a", "integer"), column("b", "integer")];
        let subject = make(&base_name.0, "a > 0", pending);
        if self.rng.chance(20) {
            self.count("constraint dropped");
            let table = self.member_table(
                (columns(), columns()),
                (vec![subject], vec![]),
                (vec![], vec![]),
                (vec![], vec![]),
                (vec![], vec![]),
            );
            self.block(vec![format!(
                "ALTER TABLE {table} DROP CONSTRAINT {}",
                base_name.1
            )]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "ckr");
        let variant = self.rng.below(3);
        let (expression, new_pending) = match variant {
            0 => ("a > 0", pending),
            1 => ("a > 0", false),
            _ => ("a > 1", self.rng.chance(50)),
        };
        let changed = make(&target_name.0, expression, new_pending);
        let table = self.member_table(
            (columns(), columns()),
            (vec![subject], vec![changed]),
            (vec![], vec![]),
            (vec![], vec![]),
            (vec![], vec![]),
        );
        let mut lines = Vec::new();
        if variant == 2 {
            self.count("constraint rebuilt");
            let not_valid = if new_pending { " NOT VALID" } else { "" };
            lines.push(format!(
                "ALTER TABLE {table} DROP CONSTRAINT {}",
                base_name.1
            ));
            lines.push(format!(
                "ALTER TABLE {table} ADD CONSTRAINT {} CHECK (a > 1){not_valid}",
                target_name.1
            ));
        } else {
            if renamed {
                lines.push(format!(
                    "ALTER TABLE {table} RENAME CONSTRAINT {} TO {}",
                    base_name.1, target_name.1
                ));
            }
            if variant == 1 && pending {
                self.count("constraint validated");
                lines.push(format!(
                    "ALTER TABLE {table} VALIDATE CONSTRAINT {}",
                    target_name.1
                ));
            }
        }
        self.block(lines);
    }

    fn index(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("i", index);
        let unique = self.rng.chance(30);
        let make = |index_name: &str, column_name: &str| {
            Index::new(
                id(&format!("idx_{index}")),
                name(index_name),
                unique,
                method("btree"),
                vec![on(column_name)],
                vec![],
                false,
                None,
            )
        };
        let columns = || vec![column("a", "integer"), column("b", "integer")];
        let subject = make(&base_name.0, "a");
        if self.rng.chance(20) {
            self.count("index dropped");
            self.member_table(
                (columns(), columns()),
                (vec![], vec![]),
                (vec![subject], vec![]),
                (vec![], vec![]),
                (vec![], vec![]),
            );
            self.block(vec![format!("DROP INDEX {s}.{}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "ir");
        let moved = self.rng.chance(50);
        let changed = make(&target_name.0, if moved { "b" } else { "a" });
        let table = self.member_table(
            (columns(), columns()),
            (vec![], vec![]),
            (vec![subject], vec![changed]),
            (vec![], vec![]),
            (vec![], vec![]),
        );
        let lines = if moved {
            self.count("index rebuilt");
            let unique = if unique { "UNIQUE " } else { "" };
            vec![
                format!("DROP INDEX {s}.{}", base_name.1),
                format!(
                    "CREATE {unique}INDEX {} ON {table} USING btree (b)",
                    target_name.1
                ),
            ]
        } else if renamed {
            vec![format!(
                "ALTER INDEX {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            )]
        } else {
            vec![]
        };
        self.block(lines);
    }

    fn trigger(&mut self) {
        let index = self.index;
        let base_name = self.rng.name("g", index);
        let stored_schema = self.stored_schema;
        let enabled = self.rng.chance(70);
        let (before, after) = self.rng.comments();
        let make = |trigger_name: &str,
                    events: Vec<TriggerEvent>,
                    enabled: bool,
                    comment: Option<&str>| {
            Trigger::new(
                id(&format!("trg_{index}")),
                name(trigger_name),
                TriggerTiming::After,
                events,
                TriggerLevel::Row,
                reference(&format!("{stored_schema}.zfn")),
                vec![],
                None,
                None,
                None,
                None,
                enabled,
                None,
                comment.map(str::to_owned),
            )
        };
        let columns = || vec![column("a", "integer")];
        let subject = make(&base_name.0, vec![TriggerEvent::Insert], enabled, before);
        if self.rng.chance(20) {
            self.count("trigger dropped");
            let table = self.member_table(
                (columns(), columns()),
                (vec![], vec![]),
                (vec![], vec![]),
                (vec![subject], vec![]),
                (vec![], vec![]),
            );
            self.block(vec![format!("DROP TRIGGER {} ON {table}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "gr");
        let rebuilt = self.rng.chance(30);
        let events = if rebuilt {
            vec![TriggerEvent::Insert, TriggerEvent::Delete]
        } else {
            vec![TriggerEvent::Insert]
        };
        let new_enabled = if self.rng.chance(40) {
            !enabled
        } else {
            enabled
        };
        let changed = make(&target_name.0, events, new_enabled, after);
        let table = self.member_table(
            (columns(), columns()),
            (vec![], vec![]),
            (vec![], vec![]),
            (vec![subject], vec![changed]),
            (vec![], vec![]),
        );
        let function = format!("{}.zfn", self.schema);
        let mut lines = Vec::new();
        if rebuilt {
            self.count("trigger rebuilt");
            lines.push(format!("DROP TRIGGER {} ON {table}", base_name.1));
            lines.push(format!(
                "CREATE TRIGGER {} AFTER INSERT OR DELETE ON {table} FOR EACH ROW EXECUTE FUNCTION {function}()",
                target_name.1
            ));
            if !new_enabled {
                lines.push(format!(
                    "ALTER TABLE {table} DISABLE TRIGGER {}",
                    target_name.1
                ));
            }
            if let Some(comment) = after {
                lines.push(format!(
                    "COMMENT ON TRIGGER {} ON {table} IS {}",
                    target_name.1,
                    literal(Some(comment))
                ));
            }
        } else {
            if renamed {
                lines.push(format!(
                    "ALTER TRIGGER {} ON {table} RENAME TO {}",
                    base_name.1, target_name.1
                ));
            }
            if new_enabled != enabled {
                self.count("trigger enabled changed");
                let verb = if new_enabled { "ENABLE" } else { "DISABLE" };
                lines.push(format!(
                    "ALTER TABLE {table} {verb} TRIGGER {}",
                    target_name.1
                ));
            }
            lines.extend(comment_line(
                "TRIGGER",
                &format!("{} ON {table}", target_name.1),
                before,
                after,
            ));
        }
        self.block(lines);
    }

    fn policy(&mut self) {
        let index = self.index;
        let base_name = self.rng.name("p", index);
        let staff = self.rng.chance(50);
        let select = self.rng.chance(30);
        let make = |policy_name: &str, select: bool, staff: bool, using: &str| {
            policy(
                &format!("pol_{index}"),
                policy_name,
                if select {
                    PolicyCommand::Select
                } else {
                    PolicyCommand::All
                },
                if staff { &["staff"] } else { &[] },
                Some(using),
            )
        };
        let columns = || vec![column("a", "integer")];
        let subject = make(&base_name.0, select, staff, "(a > 0)");
        if self.rng.chance(20) {
            self.count("policy dropped");
            let table = self.member_table(
                (columns(), columns()),
                (vec![], vec![]),
                (vec![], vec![]),
                (vec![], vec![]),
                (vec![subject], vec![]),
            );
            self.block(vec![format!("DROP POLICY {} ON {table}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "pr");
        let rebuilt = self.rng.chance(25);
        let new_select = if rebuilt { !select } else { select };
        let new_staff = if self.rng.chance(40) { !staff } else { staff };
        let using = if self.rng.chance(40) {
            "(a > 1)"
        } else {
            "(a > 0)"
        };
        let changed = make(&target_name.0, new_select, new_staff, using);
        let table = self.member_table(
            (columns(), columns()),
            (vec![], vec![]),
            (vec![], vec![]),
            (vec![], vec![]),
            (vec![subject], vec![changed]),
        );
        let mut lines = Vec::new();
        if rebuilt {
            self.count("policy rebuilt");
            lines.push(format!("DROP POLICY {} ON {table}", base_name.1));
            let command = if new_select { " FOR SELECT" } else { "" };
            let roles = if new_staff { " TO staff" } else { "" };
            lines.push(format!(
                "CREATE POLICY {} ON {table}{command}{roles} USING ({using})",
                target_name.1
            ));
        } else {
            if renamed {
                lines.push(format!(
                    "ALTER POLICY {} ON {table} RENAME TO {}",
                    base_name.1, target_name.1
                ));
            }
            let mut clauses = String::new();
            if new_staff != staff {
                clauses.push_str(if new_staff { " TO staff" } else { " TO PUBLIC" });
            }
            if using != "(a > 0)" {
                clauses.push_str(&format!(" USING ({using})"));
            }
            if !clauses.is_empty() {
                self.count("policy altered");
                lines.push(format!(
                    "ALTER POLICY {} ON {table}{clauses}",
                    target_name.1
                ));
            }
        }
        self.block(lines);
    }

    fn view(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("v", index);
        let (before, after) = self.rng.comments();
        let (column_before, column_after) = self.rng.comments();
        let make = |view_name: &str,
                    type_name: &str,
                    query: &str,
                    comment: Option<&str>,
                    column_comment: Option<&str>| {
            View::new(
                id(&format!("vw_{index}")),
                name(view_name),
                vec![view_column("id", type_name, column_comment)],
                definition(query),
                vec![],
                None,
                false,
                false,
                comment.map(str::to_owned),
            )
        };
        self.world.base.views.push(make(
            &base_name.0,
            "integer",
            " SELECT 1 AS id;",
            before,
            column_before,
        ));
        if self.rng.chance(20) {
            self.count("view dropped");
            self.block(vec![format!("DROP VIEW {s}.{}", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "vr");
        let qualified = format!("{s}.{}", target_name.1);
        if self.rng.chance(25) {
            self.count("view rebuilt");
            self.world.target.views.push(make(
                &target_name.0,
                "bigint",
                " SELECT 1::bigint AS id;",
                after,
                column_after,
            ));
            let mut lines = vec![
                format!("DROP VIEW {s}.{}", base_name.1),
                format!("CREATE VIEW {qualified} AS\n SELECT 1::bigint AS id"),
            ];
            if let Some(comment) = after {
                lines.push(format!(
                    "COMMENT ON VIEW {qualified} IS {}",
                    literal(Some(comment))
                ));
            }
            if let Some(comment) = column_after {
                lines.push(format!(
                    "COMMENT ON COLUMN {qualified}.id IS {}",
                    literal(Some(comment))
                ));
            }
            self.block(lines);
            return;
        }
        let replaced = self.rng.chance(50);
        let query = if replaced {
            " SELECT 2 AS id;"
        } else {
            " SELECT 1 AS id;"
        };
        self.world
            .target
            .views
            .push(make(&target_name.0, "integer", query, after, column_after));
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER VIEW {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        if replaced {
            self.count("view replaced");
            lines.push(format!(
                "CREATE OR REPLACE VIEW {qualified} AS\n SELECT 2 AS id"
            ));
        }
        lines.extend(comment_line("VIEW", &qualified, before, after));
        lines.extend(comment_line(
            "COLUMN",
            &format!("{qualified}.id"),
            column_before,
            column_after,
        ));
        self.block(lines);
    }

    fn materialized_view(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("mv", index);
        let populated = self.rng.chance(60);
        let indexed = self.rng.chance(40);
        let (before, after) = self.rng.comments();
        let make = |view_name: &str, query: &str, populated: bool, comment: Option<&str>| {
            MaterializedView::new(
                id(&format!("mv_{index}")),
                name(view_name),
                vec![view_column("id", "integer", None)],
                definition(query),
                vec![],
                populated,
                if indexed {
                    vec![index_named(
                        &format!("idx_mv{index}"),
                        &format!("mix{index}"),
                        "id",
                    )]
                } else {
                    vec![]
                },
                comment.map(str::to_owned),
            )
        };
        self.world.base.materialized_views.push(make(
            &base_name.0,
            " SELECT 1 AS id;",
            populated,
            before,
        ));
        if self.rng.chance(20) {
            self.count("materialized view dropped");
            let mut lines = Vec::new();
            if indexed {
                lines.push(format!("DROP INDEX {s}.mix{index}"));
            }
            lines.push(format!("DROP MATERIALIZED VIEW {s}.{}", base_name.1));
            self.block(lines);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "mvr");
        let qualified = format!("{s}.{}", target_name.1);
        let new_populated = if self.rng.chance(40) {
            !populated
        } else {
            populated
        };
        if self.rng.chance(30) {
            self.count("materialized view rebuilt");
            self.world.target.materialized_views.push(make(
                &target_name.0,
                " SELECT 2 AS id;",
                new_populated,
                after,
            ));
            let data = if new_populated { "" } else { " WITH NO DATA" };
            let mut lines = vec![
                format!("DROP MATERIALIZED VIEW {s}.{}", base_name.1),
                format!("CREATE MATERIALIZED VIEW {qualified} AS\n SELECT 2 AS id{data}"),
            ];
            if let Some(comment) = after {
                lines.push(format!(
                    "COMMENT ON MATERIALIZED VIEW {qualified} IS {}",
                    literal(Some(comment))
                ));
            }
            if indexed {
                lines.push(format!(
                    "CREATE INDEX mix{index} ON {qualified} USING btree (id)"
                ));
            }
            self.block(lines);
            return;
        }
        self.world.target.materialized_views.push(make(
            &target_name.0,
            " SELECT 1 AS id;",
            new_populated,
            after,
        ));
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER MATERIALIZED VIEW {s}.{} RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        if new_populated != populated {
            self.count("materialized view refreshed");
            let data = if new_populated { "" } else { " WITH NO DATA" };
            lines.push(format!("REFRESH MATERIALIZED VIEW {qualified}{data}"));
        }
        lines.extend(comment_line("MATERIALIZED VIEW", &qualified, before, after));
        self.block(lines);
    }

    fn function(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("f", index);
        let (before, after) = self.rng.comments();
        let make = |function_name: &str, returns: &str, source: &str, comment: Option<&str>| {
            Function::new(
                id(&format!("fn_{index}")),
                name(function_name),
                vec![argument(Some("n"), "integer", ArgumentMode::In, None)],
                data_type(returns),
                false,
                language("sql"),
                Volatility::Volatile,
                RoutineSecurity::Invoker,
                vec![],
                false,
                ParallelSafety::Unsafe,
                false,
                100.0,
                0.0,
                body(source),
                comment.map(str::to_owned),
            )
        };
        self.world
            .base
            .functions
            .push(make(&base_name.0, "integer", "SELECT n", before));
        if self.rng.chance(20) {
            self.count("function dropped");
            self.block(vec![format!("DROP FUNCTION {s}.{}(integer)", base_name.1)]);
            return;
        }
        let (target_name, renamed) = self.renamed(&base_name, "fr");
        let qualified = format!("{s}.{}", target_name.1);
        if self.rng.chance(25) {
            self.count("function rebuilt");
            self.world.target.functions.push(make(
                &target_name.0,
                "bigint",
                "SELECT n::bigint",
                after,
            ));
            let mut lines = vec![
                format!("DROP FUNCTION {s}.{}(integer)", base_name.1),
                format!(
                    "CREATE FUNCTION {qualified}(n integer) RETURNS bigint LANGUAGE sql AS $function$SELECT n::bigint$function$"
                ),
            ];
            if let Some(comment) = after {
                lines.push(format!(
                    "COMMENT ON FUNCTION {qualified}(integer) IS {}",
                    literal(Some(comment))
                ));
            }
            self.block(lines);
            return;
        }
        let replaced = self.rng.chance(50);
        let source = if replaced { "SELECT n + 1" } else { "SELECT n" };
        self.world
            .target
            .functions
            .push(make(&target_name.0, "integer", source, after));
        let mut lines = Vec::new();
        if renamed {
            lines.push(format!(
                "ALTER FUNCTION {s}.{}(integer) RENAME TO {}",
                base_name.1, target_name.1
            ));
        }
        if replaced {
            self.count("function replaced");
            lines.push(format!("CREATE OR REPLACE FUNCTION {qualified}(n integer) RETURNS integer LANGUAGE sql AS $function$SELECT n + 1$function$"));
        }
        lines.extend(comment_line(
            "FUNCTION",
            &format!("{qualified}(integer)"),
            before,
            after,
        ));
        self.block(lines);
    }

    fn procedure(&mut self) {
        let index = self.index;
        let s = self.schema;
        let base_name = self.rng.name("q", index);
        let make = |procedure_name: &str, source: &str| {
            Procedure::new(
                id(&format!("prc_{index}")),
                name(procedure_name),
                vec![argument(None, "integer", ArgumentMode::In, None)],
                language("sql"),
                RoutineSecurity::Invoker,
                vec![],
                body(source),
                None,
            )
        };
        self.world
            .base
            .procedures
            .push(make(&base_name.0, "SELECT 1"));
        if self.rng.chance(30) {
            self.count("procedure dropped");
            self.block(vec![format!("DROP PROCEDURE {s}.{}(integer)", base_name.1)]);
            return;
        }
        self.count("procedure replaced");
        self.world
            .target
            .procedures
            .push(make(&base_name.0, "SELECT 2"));
        self.block(vec![format!(
            "CREATE OR REPLACE PROCEDURE {s}.{}(integer) LANGUAGE sql AS $procedure$SELECT 2$procedure$",
            base_name.1
        )]);
    }
}

fn index_named(index_id: &str, index_name: &str, column_name: &str) -> Index {
    Index::new(
        id(index_id),
        name(index_name),
        false,
        method("btree"),
        vec![on(column_name)],
        vec![],
        false,
        None,
    )
}

fn generate(rng: &mut Rng, counts: &mut Counts) -> (World, &'static str) {
    let (stored_schema, schema) = SCHEMAS[rng.below(SCHEMAS.len())];
    let mut world = World::default();
    for index in 0..3 + rng.below(8) {
        let kind = rng.below(14);
        let mut slot = Slot {
            rng: &mut *rng,
            world: &mut world,
            counts: &mut *counts,
            index,
            schema,
            stored_schema,
        };
        match kind {
            0 => slot.sequence(),
            1 => slot.enum_type(),
            2 => slot.domain(),
            3 => slot.composite(),
            4 => slot.table(),
            5 => slot.column(),
            6 => slot.check_constraint(),
            7 => slot.index(),
            8 => slot.trigger(),
            9 => slot.policy(),
            10 => slot.view(),
            11 => slot.materialized_view(),
            12 => slot.function(),
            _ => slot.procedure(),
        }
    }
    (world, stored_schema)
}

/// Whether `script` is exactly the `blocks`, each contiguous and in its
/// own order, in any order of the blocks.
fn is_the_blocks(script: &str, blocks: &[Vec<String>]) -> Result<(), String> {
    let statements: Vec<&str> = script.split_terminator(";\n").collect();
    let mut used = vec![false; statements.len()];
    for block in blocks.iter().filter(|block| !block.is_empty()) {
        let found = (0..=statements.len().saturating_sub(block.len())).find(|&start| {
            block.iter().enumerate().all(|(offset, line)| {
                start + offset < statements.len()
                    && !used[start + offset]
                    && statements[start + offset] == line
            })
        });
        match found {
            Some(start) => used[start..start + block.len()].fill(true),
            None => return Err(format!("block not found contiguously: {block:#?}")),
        }
    }
    match used.iter().position(|used| !used) {
        Some(position) => Err(format!("unexpected statement: {}", statements[position])),
        None => Ok(()),
    }
}

#[test]
fn every_alter_and_drop_script_is_the_blocks_the_generator_spelled() {
    let mut rng = Rng(TestRng::deterministic_rng(RngAlgorithm::ChaCha));
    let mut counts = Counts::new();
    let mut statements = 0;
    for case in 0..CASES {
        let (world, stored_schema) = generate(&mut rng, &mut counts);
        let base = [schema_of(stored_schema, world.base)];
        let target = [schema_of(stored_schema, world.target)];
        let script = script_of(&base, &[], &target, &[]);
        statements += world.blocks.iter().map(Vec::len).sum::<usize>();
        if let Err(problem) = is_the_blocks(&script, &world.blocks) {
            panic!("case {case}: {problem}\nscript:\n{script}");
        }
    }
    println!("cases {CASES}: {statements} statements compared; {counts:?}");
    for what in [
        "renamed",
        "sequence dropped",
        "sequence options",
        "enum dropped",
        "enum labels added",
        "enum label renamed",
        "enum rebuilt",
        "domain dropped",
        "domain rebuilt",
        "domain check dropped",
        "domain check validated",
        "domain check added",
        "composite dropped",
        "composite rebuilt",
        "composite attribute dropped",
        "composite attribute retyped",
        "composite attribute added",
        "table dropped",
        "table persistence",
        "column dropped",
        "column retyped",
        "column default set",
        "constraint dropped",
        "constraint rebuilt",
        "constraint validated",
        "index dropped",
        "index rebuilt",
        "trigger dropped",
        "trigger rebuilt",
        "trigger enabled changed",
        "policy dropped",
        "policy rebuilt",
        "policy altered",
        "view dropped",
        "view rebuilt",
        "view replaced",
        "materialized view dropped",
        "materialized view rebuilt",
        "materialized view refreshed",
        "function dropped",
        "function rebuilt",
        "function replaced",
        "procedure dropped",
        "procedure replaced",
    ] {
        assert!(
            counts.get(what).copied().unwrap_or(0) > 0,
            "never drawn: {what}"
        );
    }
}
