//! Shared harness of the ADR-009 test families (`specs/ddl-generation/
//! tasks.md` tasks 17 and 18): disposable PostgreSQL 14–17 containers, the
//! import of a database into a model through the real FR-002 pipeline, the
//! full and diff generations of a script through the pure `ddl` engine, the
//! fixtures and the states the families exclude from them, the
//! fail-on-warning gate, the server's statement log, and the model equality
//! the round-trip family asserts.
//!
//! A test file takes it with `mod ddl_harness;`. Cargo builds no test
//! target from a subdirectory of `tests/`, so this module is compiled only
//! into the files that name it, and its own tests run in each of them.
//!
//! ## Exclusions and the fail-on-warning gate
//!
//! Both families apply a script that creates a fixture's whole model, so
//! both exclude the same states. A state whose warning names it is excluded
//! by [`verdict`], which fails a family on the warning ([`unexcluded`]); a
//! state no warning names is removed from the source database before the
//! import (`EXCLUSIONS`, each citing its `docs/decisions.md` entry), and
//! each family proves every removal still needed by keeping it once.
//!
//! ## The statement log
//!
//! Every container runs with `log_statement = 'mod'`: the server itself
//! logs each statement it classifies as a write — DDL, `INSERT`, `UPDATE`,
//! `DELETE`, `TRUNCATE`, `COPY FROM`, in either protocol — and no read.
//! `Server::writes_during` returns the writes logged while a closure runs,
//! between two marker statements ([`logged_statements`]). A function called
//! from a `SELECT` is logged as a read whatever it does: the server
//! classifies the statement, not the functions it calls.
//!
//! ## Model equality
//!
//! The round-trip criterion (`specs/ddl-generation/spec.md`, Acceptance
//! criteria: "the resulting model equals the source model"; ADR-009,
//! Follow-ups: "must equal the model") compares two models read from two
//! databases. [`canonical_project`] defines that equality as the equality
//! of the project files `write_project` writes for each model
//! (`docs/reference/model-files.md`, the model's persisted shape), with two
//! differences, each one a property the reference document gives the model
//! rather than a tolerance chosen here:
//!
//! - every entity's `id` is dropped. An id is assigned by the app and is
//!   stable for the entity's lifetime in one model (model-files.md,
//!   Identity), and nothing makes it equal across two databases:
//!   introspection mints the id of a relation, an extension and most other
//!   kinds from the catalog OID, which the same object created again in
//!   another database does not keep. No
//!   reference between entities uses an id (model-files.md, References
//!   between entities), so dropping the field drops nothing else.
//! - arrays whose order PostgreSQL gives no meaning compare as multisets:
//!   the entity arrays, whose order the reference document leaves
//!   unspecified ("entity-array ordering unspecified elsewhere for arrays
//!   with no PostgreSQL-inherent order", Manifest; "array order is itself
//!   meaningful where PostgreSQL order is meaningful", Canonical JSON), and
//!   the lists the diff compares as multisets (`pg_schema_core::ddl::diff`
//!   doc: trigger events and `UPDATE OF` columns, policy roles, domain
//!   checks, routine `SET` clauses, view dependencies, and a foreign key's
//!   `ON DELETE SET` columns). Introspection lists a table's constraints
//!   and indexes by OID, so their order is the order a script created
//!   them in. Every other array stays ordered: columns, enum labels,
//!   composite attributes, arguments, key and index elements, `INCLUDE`
//!   lists, trigger arguments, partition keys, view columns.
//!
//! Every remaining field is compared exactly, and a multiset keeps its
//! duplicates.

use std::collections::{BTreeMap, BTreeSet};

use pg_schema_core::ddl::{Warning, WarningKind};
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{Extension, SchemaModel};
use pg_schema_core::project::{MANIFEST_FILE_NAME, ProjectWriteInput, write_project};
use serde_json::Value;

/// Whether a family holds for a model whose script that creates it from an
/// empty state (a full script, or a diff from an empty database's model)
/// carries a warning of some kind: the state each kind names either still
/// applies and re-imports equal, or breaks the family and must be excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The family holds; the reason says why.
    Holds(&'static str),
    /// The state breaks the family; the reason cites what names it.
    Excludes(&'static str),
}

/// The [`Verdict`] for a warning of `kind` in a script that creates the
/// model from an empty state (a full script, or a diff from an empty
/// database's model) applied to PostgreSQL `major`. The match is exhaustive, so a new warning kind must
/// be classified here before the families compile.
pub fn verdict(kind: WarningKind, major: u32) -> Verdict {
    use Verdict::{Excludes, Holds};
    use WarningKind::*;
    match kind {
        RequiresPostgres15 if major >= 15 => {
            Holds("the PostgreSQL 15 form applies on the 15+ major the source was read from")
        }
        RequiresPostgres15 => {
            Excludes("RequiresPostgres15: PostgreSQL 14 rejects the form (version gate)")
        }
        ResolvedThroughSearchPath => Holds(
            "the scratch database resolves a bare name through the default search_path the \
             source was introspected under; the apply and the equality check it",
        ),
        ExtensionOrderUnmodeled => {
            Holds("the extensions of a fixture require none of one another; the apply checks it")
        }
        AssumedToExist
        | DropAddAmbiguity
        | IdentityReconciled
        | IdentityMoved
        | Rebuild
        | ColumnRetyped
        | ColumnRetypedUnderView
        | NotNullOnExistingRows
        | SequenceBoundsAgainstCurrentValue
        | EnumValueAdded
        | TypeInUse
        | PartitionNotNullDropped
        | ColumnOrderDiffers => Excludes(
            "a caveat of a script that changes existing state, which a script that creates the \
             model from an empty state (a full script, or a diff from an empty database's model) \
             never raises",
        ),
        GeneratedColumnBeforeAddedColumn => Excludes(
            "GeneratedColumnBeforeAddedColumn: docs/decisions.md \
             generated-column-forward-reference",
        ),
        PartitioningChanged => {
            Excludes("PartitioningChanged: docs/decisions.md partitioning-change-not-rebuilt")
        }
        DeferredViewCollation => {
            Excludes("DeferredViewCollation: docs/decisions.md deferred-view-column-collation")
        }
        PartitionParentOutsideModel | PartitionIndexRenamed => Excludes(
            "PartitionParentOutsideModel / PartitionIndexRenamed: docs/decisions.md \
             partition-inherited-items-introspected",
        ),
        MatchPartial
        | NotValidForeignKeyOnPartitionedTable
        | OwnedByAcrossSchemas
        | RoutineWithoutLibrary
        | ProcedureTableArgumentDropped
        | TriggerColumnsWithoutUpdate
        | InsteadOfTriggerOnTable
        | SqlBodySpelling
        | TextEndsInLineComment
        | InvalidRoutineCost
        | PartitionKeyInvalid => Excludes("the warning names a statement PostgreSQL refuses"),
        IdentityOptionsUnstated | IdentityPersistenceUnstated | ClonedTriggerStateLost => {
            Excludes("the warning names model state the script does not state")
        }
    }
}

/// The families' fail-on-warning gate: each warning of `warnings` whose
/// state breaks a family on PostgreSQL `major` ([`verdict`]), as its kind,
/// its subject, and the reason it cites. A warning whose state holds is
/// left out.
pub fn unexcluded(warnings: &[Warning], major: u32) -> Vec<String> {
    warnings
        .iter()
        .filter_map(|warning| match verdict(warning.kind(), major) {
            Verdict::Holds(_) => None,
            Verdict::Excludes(reason) => Some(format!(
                "{:?} on {}.{}: {reason}",
                warning.kind(),
                warning.subject().schema().as_str(),
                warning.subject().name().as_str()
            )),
        })
        .collect()
}

/// The statements a server log records after the line that logs the
/// statement `begin` and before the line that logs `end`, each as the line
/// that logs it: `statement: <text>` for the simple query protocol,
/// `execute <name>: <text>` for the extended one. A statement's
/// continuation lines and every other message are left out. Panics when
/// either marker is not logged, `end` after `begin`.
pub fn logged_statements(log: &str, begin: &str, end: &str) -> Vec<String> {
    let lines: Vec<&str> = log.lines().collect();
    let logs = |line: &str, statement: &str| {
        statement_text(line).is_some_and(|text| text.contains(statement))
    };
    let first = lines
        .iter()
        .position(|line| logs(line, begin))
        .unwrap_or_else(|| panic!("the server log holds no begin marker {begin:?}"));
    let last = lines[first..]
        .iter()
        .position(|line| logs(line, end))
        .map(|offset| first + offset)
        .unwrap_or_else(|| panic!("the server log holds no end marker {end:?} after {begin:?}"));
    lines[first + 1..last]
        .iter()
        .filter(|line| statement_text(line).is_some())
        .map(|line| line.to_string())
        .collect()
}

/// The statement text of a line that logs a statement, `None` for any
/// other line.
fn statement_text(line: &str) -> Option<&str> {
    let (_, message) = line.split_once("LOG:  ")?;
    if let Some(text) = message.strip_prefix("statement: ") {
        return Some(text);
    }
    let (name, text) = message.strip_prefix("execute ")?.split_once(": ")?;
    (!name.contains(' ')).then_some(text)
}

/// The entity arrays of a per-schema model file (model-files.md,
/// Per-schema model file).
const SCHEMA_ENTITY_ARRAYS: [&str; 9] = [
    "sequences",
    "enumTypes",
    "domainTypes",
    "compositeTypes",
    "tables",
    "views",
    "materializedViews",
    "functions",
    "procedures",
];

/// The entity arrays of a table (model-files.md, Table).
const TABLE_ENTITY_ARRAYS: [&str; 4] = ["constraints", "indexes", "triggers", "rlsPolicies"];

/// The model of `schemas` and `extensions` in the form the families
/// compare: each project file `write_project` writes, keyed by its path,
/// with ids dropped and order-free arrays sorted (module doc, Model
/// equality). The layout file is left out: it holds diagram positions, not
/// the model.
pub fn canonical_project(
    schemas: &[SchemaModel],
    extensions: &[Extension],
) -> BTreeMap<String, Value> {
    let parse = |contents: &str| -> Value {
        serde_json::from_str(contents).expect("write_project writes JSON")
    };
    let layout = LayoutSnapshot::new();
    let files = write_project(&ProjectWriteInput::new(schemas, extensions, &layout))
        .expect("an introspected model has safe schema names");
    let mut canonical = BTreeMap::new();
    let mut manifest = parse(files.manifest());
    drop_ids(&mut manifest);
    canonical.insert(MANIFEST_FILE_NAME.to_string(), manifest);
    for file in files.schemas() {
        let mut model = parse(file.contents());
        canonicalize_schema_file(&mut model);
        canonical.insert(file.path().to_string(), model);
    }
    canonical
}

/// The path of every file in which two canonical projects differ — a file
/// one of them lacks included — in path order. Empty exactly when the two
/// models are equal.
pub fn differing_files(
    expected: &BTreeMap<String, Value>,
    actual: &BTreeMap<String, Value>,
) -> Vec<String> {
    let paths: BTreeSet<&String> = expected.keys().chain(actual.keys()).collect();
    paths
        .into_iter()
        .filter(|path| expected.get(*path) != actual.get(*path))
        .cloned()
        .collect()
}

/// Drops every `id` field, at every depth, of one project file.
pub fn drop_ids(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("id");
            fields.values_mut().for_each(drop_ids);
        }
        Value::Array(items) => items.iter_mut().for_each(drop_ids),
        _ => {}
    }
}

/// Puts one per-schema model file in its canonical form: ids dropped and
/// each order-free array sorted, inner arrays before the arrays holding
/// them, so that an element sorts by its own canonical text.
pub fn canonicalize_schema_file(model: &mut Value) {
    drop_ids(model);
    for_each_item(model, "domainTypes", |domain| {
        sort_array(domain, "checkConstraints");
    });
    for_each_item(model, "tables", |table| {
        for_each_item(table, "constraints", |constraint| {
            sort_array(constraint, "onDeleteSetColumns");
        });
        for_each_item(table, "triggers", |trigger| {
            sort_array(trigger, "events");
            sort_array(trigger, "columns");
        });
        for_each_item(table, "rlsPolicies", |policy| sort_array(policy, "roles"));
        for key in TABLE_ENTITY_ARRAYS {
            sort_array(table, key);
        }
    });
    for family in ["views", "materializedViews"] {
        for_each_item(model, family, |view| {
            sort_array(view, "dependencies");
            sort_array(view, "indexes");
        });
    }
    for family in ["functions", "procedures"] {
        for_each_item(model, family, |routine| {
            sort_array(routine, "configParameters");
        });
    }
    for key in SCHEMA_ENTITY_ARRAYS {
        sort_array(model, key);
    }
}

fn for_each_item(owner: &mut Value, key: &str, mut visit: impl FnMut(&mut Value)) {
    if let Some(Value::Array(items)) = owner.get_mut(key) {
        items.iter_mut().for_each(&mut visit);
    }
}

/// Sorts `owner[key]` by each element's JSON text; a missing key or a
/// `null` (a nullable list) is left as it is.
fn sort_array(owner: &mut Value, key: &str) {
    if let Some(Value::Array(items)) = owner.get_mut(key) {
        items.sort_by_cached_key(|item| item.to_string());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::canonicalize_schema_file;

    fn canonical(mut model: Value) -> Value {
        canonicalize_schema_file(&mut model);
        model
    }

    /// A per-schema model file holding one of each array the canonical form
    /// treats, each with two elements in a first order.
    fn model() -> Value {
        json!({
            "id": "sch_1",
            "name": "s",
            "sequences": [{"id": "seq_1", "name": "a"}, {"id": "seq_2", "name": "b"}],
            "enumTypes": [
                {"id": "enm_1", "name": "a", "values": ["x", "y"]},
                {"id": "enm_2", "name": "b", "values": ["x", "y"]}
            ],
            "domainTypes": [
                {"id": "dom_1", "name": "a", "checkConstraints": [
                    {"name": "c1", "expression": "VALUE > 0"},
                    {"name": "c2", "expression": "VALUE < 9"}
                ]},
                {"id": "dom_2", "name": "b", "checkConstraints": []}
            ],
            "compositeTypes": [
                {"id": "cmp_1", "name": "a", "attributes": [{"name": "p"}, {"name": "q"}]},
                {"id": "cmp_2", "name": "b", "attributes": []}
            ],
            "tables": [
                {
                    "id": "tbl_1",
                    "name": "t",
                    "columns": [{"id": "col_1", "name": "p"}, {"id": "col_2", "name": "q"}],
                    "partitionKey": ["p", "q"],
                    "constraints": [
                        {"id": "con_1", "name": "k1", "kind": "foreignKey",
                         "columns": ["p", "q"], "onDeleteSetColumns": ["p", "q"]},
                        {"id": "con_2", "name": "k2", "kind": "check", "expression": "p > 0"}
                    ],
                    "indexes": [
                        {"id": "idx_1", "name": "i1",
                         "columns": [{"column": "p"}, {"column": "q"}], "include": ["p", "q"]},
                        {"id": "idx_2", "name": "i2", "columns": [], "include": []}
                    ],
                    "triggers": [
                        {"id": "trg_1", "name": "g1", "events": ["insert", "update"],
                         "columns": ["p", "q"], "arguments": ["x", "y"]},
                        {"id": "trg_2", "name": "g2", "events": ["delete"], "columns": null,
                         "arguments": []}
                    ],
                    "rlsPolicies": [
                        {"id": "pol_1", "name": "r1", "roles": ["a", "b"]},
                        {"id": "pol_2", "name": "r2", "roles": []}
                    ]
                },
                {"id": "tbl_2", "name": "u", "columns": [], "constraints": [], "indexes": [],
                 "triggers": [], "rlsPolicies": []}
            ],
            "views": [
                {"id": "vw_1", "name": "a", "columns": [{"name": "p"}, {"name": "q"}],
                 "dependencies": [{"qualifiedName": "s.t"}, {"qualifiedName": "s.u"}]},
                {"id": "vw_2", "name": "b", "columns": [], "dependencies": []}
            ],
            "materializedViews": [
                {"id": "mv_1", "name": "a", "columns": [],
                 "dependencies": [{"qualifiedName": "s.t"}, {"qualifiedName": "s.u"}],
                 "indexes": [{"id": "idx_3", "name": "m1"}, {"id": "idx_4", "name": "m2"}]},
                {"id": "mv_2", "name": "b", "columns": [], "dependencies": [], "indexes": []}
            ],
            "functions": [
                {"id": "fn_1", "name": "f", "arguments": [{"name": "p"}, {"name": "q"}],
                 "configParameters": ["a=1", "b=2"]},
                {"id": "fn_2", "name": "g", "arguments": [], "configParameters": []}
            ],
            "procedures": [
                {"id": "prc_1", "name": "p", "arguments": [], "configParameters": ["a=1", "b=2"]},
                {"id": "prc_2", "name": "q", "arguments": [], "configParameters": []}
            ]
        })
    }

    /// The JSON pointer of each array the canonical form compares as a
    /// multiset (module doc, Model equality).
    const ORDER_FREE: [&str; 23] = [
        "/sequences",
        "/enumTypes",
        "/domainTypes",
        "/domainTypes/0/checkConstraints",
        "/compositeTypes",
        "/tables",
        "/tables/0/constraints",
        "/tables/0/constraints/0/onDeleteSetColumns",
        "/tables/0/indexes",
        "/tables/0/triggers",
        "/tables/0/triggers/0/events",
        "/tables/0/triggers/0/columns",
        "/tables/0/rlsPolicies",
        "/tables/0/rlsPolicies/0/roles",
        "/views",
        "/views/0/dependencies",
        "/materializedViews",
        "/materializedViews/0/dependencies",
        "/materializedViews/0/indexes",
        "/functions",
        "/functions/0/configParameters",
        "/procedures",
        "/procedures/0/configParameters",
    ];

    /// The JSON pointer of each array whose order PostgreSQL gives a
    /// meaning, which the canonical form keeps.
    const ORDERED: [&str; 10] = [
        "/enumTypes/0/values",
        "/compositeTypes/0/attributes",
        "/tables/0/columns",
        "/tables/0/partitionKey",
        "/tables/0/constraints/0/columns",
        "/tables/0/indexes/0/columns",
        "/tables/0/indexes/0/include",
        "/tables/0/triggers/0/arguments",
        "/views/0/columns",
        "/functions/0/arguments",
    ];

    fn reversed_at(pointer: &str) -> Value {
        let mut model = model();
        match model.pointer_mut(pointer) {
            Some(Value::Array(items)) => items.reverse(),
            other => panic!("{pointer} must name a two-element array, found {other:?}"),
        }
        model
    }

    #[test]
    fn every_order_free_array_compares_as_a_multiset() {
        for pointer in ORDER_FREE {
            assert_eq!(
                canonical(model()),
                canonical(reversed_at(pointer)),
                "reordering {pointer} must leave the model equal"
            );
        }
    }

    #[test]
    fn every_ordered_array_keeps_its_order() {
        for pointer in ORDERED {
            assert_ne!(
                canonical(model()),
                canonical(reversed_at(pointer)),
                "reordering {pointer} must make the model differ"
            );
        }
    }

    #[test]
    fn ids_are_dropped_at_every_depth() {
        let mut renumbered = model().to_string();
        for (from, to) in [
            ("\"sch_1\"", "\"sch_9\""),
            ("_1\"", "_7\""),
            ("_2\"", "_8\""),
        ] {
            renumbered = renumbered.replace(from, to);
        }
        let renumbered: Value = serde_json::from_str(&renumbered).unwrap();
        assert_ne!(model(), renumbered, "the probe must change ids");
        let canonical_model = canonical(model());
        assert_eq!(canonical_model, canonical(renumbered));
        assert!(
            !canonical_model.to_string().contains("\"id\""),
            "no id may survive: {canonical_model}"
        );
    }

    #[test]
    fn a_multiset_keeps_its_duplicates_and_its_fields() {
        let mut duplicated = model();
        let roles = duplicated
            .pointer_mut("/tables/0/rlsPolicies/0/roles")
            .unwrap();
        *roles = json!(["a", "a"]);
        assert_ne!(canonical(model()), canonical(duplicated));

        let mut edited = model();
        *edited
            .pointer_mut("/tables/0/constraints/1/expression")
            .unwrap() = json!("p > 1");
        assert_ne!(canonical(model()), canonical(edited));
    }

    mod project_equality {
        use pg_schema_core::model::{
            Column, ColumnGenerationRule, DataType, EntityId, Extension, ExtensionVersion,
            ObjectName, Reference, RowSecurity, SchemaModel, Table,
        };
        use pg_schema_core::project::MANIFEST_FILE_NAME;

        use super::super::{canonical_project, differing_files};

        /// One schema `app` holding a table `t (a integer, b <b_type>)`, and
        /// the extension citext at `version`; every id carries `id_suffix`.
        fn project(b_type: &str, version: &str, id_suffix: &str) -> (SchemaModel, Extension) {
            let id = |stem: &str| EntityId::new(format!("{stem}_{id_suffix}")).unwrap();
            let name = |value: &str| ObjectName::new(value).unwrap();
            let column = |stem: &str, data_type: &str| {
                Column::new(
                    id(stem),
                    name(stem),
                    DataType::new(data_type).unwrap(),
                    None,
                    false,
                    ColumnGenerationRule::None,
                    None,
                )
            };
            let table = Table::new(
                id("tbl"),
                name("t"),
                None,
                false,
                vec![column("a", "integer"), column("b", b_type)],
                vec![],
                vec![],
                vec![],
                RowSecurity::new(false, false),
                vec![],
                None,
                None,
            );
            let schema = SchemaModel::new(
                id("sch"),
                name("app"),
                None,
                vec![],
                vec![],
                vec![],
                vec![],
                vec![table],
                vec![],
                vec![],
                vec![],
                vec![],
            );
            let extension = Extension::new(
                id("ext"),
                name("citext"),
                ExtensionVersion::new(version).unwrap(),
                true,
                Reference::new("public", true).unwrap(),
                None,
            );
            (schema, extension)
        }

        fn differing(
            left: (SchemaModel, Extension),
            right: (SchemaModel, Extension),
        ) -> Vec<String> {
            differing_files(
                &canonical_project(&[left.0], &[left.1]),
                &canonical_project(&[right.0], &[right.1]),
            )
        }

        fn schema_file_path() -> String {
            let (schema, extension) = project("text", "1.6", "1");
            let canonical = canonical_project(&[schema], &[extension]);
            let paths: Vec<&String> = canonical
                .keys()
                .filter(|path| path.as_str() != MANIFEST_FILE_NAME)
                .collect();
            assert_eq!(paths.len(), 1, "one schema file: {paths:?}");
            paths[0].clone()
        }

        #[test]
        fn models_differing_only_in_ids_are_equal() {
            assert_eq!(
                differing(project("text", "1.6", "1"), project("text", "1.6", "2")),
                Vec::<String>::new()
            );
        }

        #[test]
        fn a_column_type_mismatch_is_caught_in_its_schema_file() {
            assert_eq!(
                differing(project("text", "1.6", "1"), project("varchar", "1.6", "2")),
                vec![schema_file_path()]
            );
        }

        #[test]
        fn an_extension_mismatch_is_caught_in_the_manifest() {
            assert_eq!(
                differing(project("text", "1.6", "1"), project("text", "1.7", "2")),
                vec![MANIFEST_FILE_NAME.to_string()]
            );
        }

        #[test]
        fn a_file_one_side_lacks_is_reported() {
            let (schema, extension) = project("text", "1.6", "1");
            let full = canonical_project(&[schema], std::slice::from_ref(&extension));
            let without_schema = canonical_project(&[], &[extension]);
            let differing = differing_files(&full, &without_schema);
            assert!(
                differing.contains(&schema_file_path()),
                "the missing schema file must be reported: {differing:?}"
            );
        }
    }

    mod verdicts {
        use pg_schema_core::ddl::WarningKind::{self, *};
        use pg_schema_core::ddl::{EntityIdentity, EntityKind, Warning};
        use pg_schema_core::model::{EntityId, ObjectName};

        use super::super::{Verdict, unexcluded, verdict};

        fn warning(kind: WarningKind, schema: &str, name: &str) -> Warning {
            let subject = EntityIdentity::new(
                EntityId::new(format!("id_{name}")).unwrap(),
                ObjectName::new(schema).unwrap(),
                ObjectName::new(name).unwrap(),
                EntityKind::Table,
            )
            .unwrap();
            Warning::new(kind, subject)
        }

        #[test]
        fn the_gate_reports_an_excluding_warning_with_its_reason_and_subject() {
            let warnings = [
                warning(ResolvedThroughSearchPath, "app", "kept"),
                warning(PartitioningChanged, "app", "orders"),
                warning(RequiresPostgres15, "app", "seq_like"),
            ];
            let Verdict::Excludes(partitioning) = verdict(PartitioningChanged, 14) else {
                panic!("PartitioningChanged must exclude");
            };
            let Verdict::Excludes(version_gate) = verdict(RequiresPostgres15, 14) else {
                panic!("RequiresPostgres15 must exclude on PostgreSQL 14");
            };
            assert_eq!(
                unexcluded(&warnings, 14),
                vec![
                    format!("PartitioningChanged on app.orders: {partitioning}"),
                    format!("RequiresPostgres15 on app.seq_like: {version_gate}"),
                ]
            );
            assert_eq!(
                unexcluded(&warnings, 17),
                vec![format!("PartitioningChanged on app.orders: {partitioning}")],
                "on PostgreSQL 17 the PostgreSQL 15 form holds and is left out"
            );
        }

        #[test]
        fn the_gate_leaves_out_every_holding_warning() {
            let warnings = [
                warning(ResolvedThroughSearchPath, "app", "a"),
                warning(ExtensionOrderUnmodeled, "public", "citext"),
                warning(RequiresPostgres15, "app", "b"),
            ];
            assert!(unexcluded(&warnings, 15).is_empty());
        }

        const MAJORS: [u32; 4] = [14, 15, 16, 17];

        /// Every kind whose state breaks a family on every major.
        const EXCLUDED_EVERYWHERE: [WarningKind; 32] = [
            AssumedToExist,
            DropAddAmbiguity,
            IdentityReconciled,
            IdentityMoved,
            MatchPartial,
            NotValidForeignKeyOnPartitionedTable,
            OwnedByAcrossSchemas,
            RoutineWithoutLibrary,
            ProcedureTableArgumentDropped,
            TriggerColumnsWithoutUpdate,
            InsteadOfTriggerOnTable,
            SqlBodySpelling,
            TextEndsInLineComment,
            InvalidRoutineCost,
            Rebuild,
            ColumnRetyped,
            ColumnRetypedUnderView,
            NotNullOnExistingRows,
            SequenceBoundsAgainstCurrentValue,
            EnumValueAdded,
            TypeInUse,
            PartitionNotNullDropped,
            PartitioningChanged,
            ColumnOrderDiffers,
            GeneratedColumnBeforeAddedColumn,
            IdentityOptionsUnstated,
            IdentityPersistenceUnstated,
            DeferredViewCollation,
            PartitionParentOutsideModel,
            PartitionIndexRenamed,
            ClonedTriggerStateLost,
            PartitionKeyInvalid,
        ];

        fn holds(kind: WarningKind, major: u32) -> bool {
            matches!(verdict(kind, major), Verdict::Holds(_))
        }

        #[test]
        fn a_postgres_15_form_is_version_gated_off_postgres_14_only() {
            assert!(!holds(RequiresPostgres15, 14));
            for major in [15, 16, 17] {
                assert!(holds(RequiresPostgres15, major), "PostgreSQL {major}");
            }
        }

        #[test]
        fn a_bare_name_and_the_extension_order_hold_on_every_major() {
            for major in MAJORS {
                assert!(
                    holds(ResolvedThroughSearchPath, major),
                    "PostgreSQL {major}"
                );
                assert!(holds(ExtensionOrderUnmodeled, major), "PostgreSQL {major}");
            }
        }

        #[test]
        fn every_verdict_gives_its_reason() {
            for kind in EXCLUDED_EVERYWHERE.into_iter().chain([
                RequiresPostgres15,
                ResolvedThroughSearchPath,
                ExtensionOrderUnmodeled,
            ]) {
                for major in MAJORS {
                    let (Verdict::Holds(reason) | Verdict::Excludes(reason)) = verdict(kind, major);
                    assert!(!reason.trim().is_empty(), "{kind:?} on PostgreSQL {major}");
                }
            }
        }

        #[test]
        fn every_other_kind_excludes_on_every_major() {
            for kind in EXCLUDED_EVERYWHERE {
                for major in MAJORS {
                    assert!(!holds(kind, major), "{kind:?} on PostgreSQL {major}");
                }
            }
        }

        #[test]
        fn a_deferral_is_cited_by_its_entry() {
            for (kind, entry) in [
                (
                    GeneratedColumnBeforeAddedColumn,
                    "generated-column-forward-reference",
                ),
                (PartitioningChanged, "partitioning-change-not-rebuilt"),
                (DeferredViewCollation, "deferred-view-column-collation"),
                (
                    PartitionParentOutsideModel,
                    "partition-inherited-items-introspected",
                ),
                (
                    PartitionIndexRenamed,
                    "partition-inherited-items-introspected",
                ),
            ] {
                match verdict(kind, 17) {
                    Verdict::Excludes(reason) => {
                        assert!(reason.contains(entry), "{kind:?}: {reason}")
                    }
                    other => panic!("{kind:?} must exclude, found {other:?}"),
                }
            }
        }
    }

    mod statement_log {
        use super::super::logged_statements;

        /// A server log as `log_statement = 'mod'` writes it: a marker
        /// before and after, two writes in between (one per protocol, the
        /// first spanning two lines, the second with its parameters), and
        /// messages that log no statement.
        const LOG: &str = "\
2026-01-01 00:00:00.000 UTC [10] LOG:  statement: CREATE TABLE early ()
2026-01-01 00:00:00.001 UTC [11] LOG:  statement: COMMENT ON DATABASE postgres IS 'segment 1 begins'
2026-01-01 00:00:00.002 UTC [12] LOG:  statement: CREATE TABLE t (
\ta integer)
2026-01-01 00:00:00.003 UTC [12] LOG:  checkpoint starting: time
2026-01-01 00:00:00.004 UTC [13] LOG:  execute s0: UPDATE t SET a = $1
2026-01-01 00:00:00.004 UTC [13] DETAIL:  parameters: $1 = '2'
2026-01-01 00:00:00.005 UTC [14] LOG:  statement: COMMENT ON DATABASE postgres IS 'segment 1 ends'
2026-01-01 00:00:00.006 UTC [15] LOG:  execute <unnamed>: DELETE FROM t
";

        #[test]
        fn the_statements_between_the_markers_are_returned_one_line_each() {
            assert_eq!(
                logged_statements(LOG, "'segment 1 begins'", "'segment 1 ends'"),
                vec![
                    "2026-01-01 00:00:00.002 UTC [12] LOG:  statement: CREATE TABLE t (",
                    "2026-01-01 00:00:00.004 UTC [13] LOG:  execute s0: UPDATE t SET a = $1",
                ]
            );
        }

        #[test]
        fn an_extended_protocol_statement_is_returned() {
            let log = LOG.replace("'segment 1 ends'", "'later'")
                + "2026-01-01 00:00:00.007 UTC [16] LOG:  statement: \
                   COMMENT ON DATABASE postgres IS 'segment 1 ends'\n";
            let statements = logged_statements(&log, "'segment 1 begins'", "'segment 1 ends'");
            assert_eq!(
                statements.last().map(String::as_str),
                Some("2026-01-01 00:00:00.006 UTC [15] LOG:  execute <unnamed>: DELETE FROM t")
            );
        }

        #[test]
        fn an_empty_segment_returns_no_statement() {
            let log = "\
x LOG:  statement: COMMENT ON DATABASE postgres IS 'segment 2 begins'
x LOG:  checkpoint complete: wrote 3 buffers
x LOG:  statement: COMMENT ON DATABASE postgres IS 'segment 2 ends'
";
            assert_eq!(
                logged_statements(log, "'segment 2 begins'", "'segment 2 ends'"),
                Vec::<String>::new()
            );
        }

        #[test]
        #[should_panic(expected = "no end marker")]
        fn a_missing_end_marker_panics() {
            logged_statements(LOG, "'segment 1 begins'", "'segment 9 ends'");
        }

        #[test]
        #[should_panic(expected = "no begin marker")]
        fn a_missing_begin_marker_panics() {
            logged_statements(LOG, "'segment 9 begins'", "'segment 1 ends'");
        }

        #[test]
        #[should_panic(expected = "no end marker")]
        fn an_end_marker_before_the_begin_marker_is_not_taken() {
            let log = "\
x LOG:  statement: COMMENT ON DATABASE postgres IS 'segment 3 ends'
x LOG:  statement: COMMENT ON DATABASE postgres IS 'segment 3 begins'
";
            logged_statements(log, "'segment 3 begins'", "'segment 3 ends'");
        }
    }

    #[test]
    fn a_nullable_list_left_null_stays_null() {
        let canonical_model = canonical(model());
        let columns = canonical_model["tables"]
            .as_array()
            .and_then(|tables| tables.iter().find(|table| table["name"] == "t"))
            .and_then(|table| table["triggers"].as_array())
            .and_then(|triggers| triggers.iter().find(|trigger| trigger["name"] == "g2"))
            .map(|trigger| &trigger["columns"]);
        assert_eq!(columns, Some(&Value::Null));
    }
}

#[cfg(feature = "postgres-integration-tests")]
pub use self::docker::{EXCLUSIONS, Fixture, Server, generate_diff, generate_full, prepare_source};

#[cfg(feature = "postgres-integration-tests")]
mod docker {
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
    use pg_schema_core::connection::{
        ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
    };
    use pg_schema_core::ddl::{GenerationResult, assemble, diff, order};
    use pg_schema_core::model::{Extension, ObjectName, SchemaModel};
    use pg_schema_core::ports::{DbGateway, DbSession, Secret};
    use pg_schema_core::reverse_engineering::{
        ImportCallbacks, ImportOrchestrator, ImportOutcome, Introspector,
    };
    use testcontainers::ImageExt;
    use testcontainers::runners::SyncRunner;
    use testcontainers_modules::postgres::Postgres;

    use super::logged_statements;

    /// Bound for opening a session against a started container.
    const SESSION_BOUND: Duration = Duration::from_secs(60);

    /// Bound for one import, generous for the ~200-table `large` fixture.
    const IMPORT_BOUND: Duration = Duration::from_secs(180);

    /// Bound for a logged statement to reach the container's log.
    const LOG_BOUND: Duration = Duration::from_secs(30);

    /// A reference fixture (AGENTS.md, `fixtures/`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Fixture {
        Acme,
        Medium,
        RlsHeavy,
        Large,
    }

    impl Fixture {
        fn sql(self) -> &'static str {
            match self {
                Fixture::Acme => include_str!("../../../../fixtures/acme.sql"),
                Fixture::Medium => include_str!("../../../../fixtures/medium.sql"),
                Fixture::RlsHeavy => include_str!("../../../../fixtures/rls_heavy.sql"),
                Fixture::Large => include_str!("../../../../fixtures/large.sql"),
            }
        }
    }

    /// A state of a fixture the families exclude, by removing it from the
    /// source database after the fixture is applied.
    pub struct Exclusion {
        pub fixture: Fixture,
        /// The statements that remove the state from the source database.
        pub removal: &'static str,
        /// Why the state breaks the families, citing the entry.
        pub reason: &'static str,
        /// The error the script fails with where the state is kept.
        pub failure_where_kept: &'static str,
    }

    /// Every excluded state. Each is a dependency held only in expression or
    /// view text, which the ordering does not see (`docs/decisions.md`,
    /// `routine-text-dependencies-unordered`): the diff creates a schema's
    /// routines after its relations, so the user is created before the
    /// function it calls and the script fails. No warning names this state.
    pub const EXCLUSIONS: [Exclusion; 4] = [
        Exclusion {
            fixture: Fixture::Acme,
            removal: "DROP VIEW sales.v_customer_revenue; DROP VIEW sales.v_order_totals;",
            reason: "the view sales.v_order_totals calls the function sales.order_total \
                     (docs/decisions.md, routine-text-dependencies-unordered); the view \
                     sales.v_customer_revenue reads it and goes with it",
            failure_where_kept: "42883: function sales.order_total(bigint, date) does not exist",
        },
        Exclusion {
            fixture: Fixture::Large,
            removal: "DROP INDEX analytics.session_search_headline_norm_idx;",
            reason: "the expression index analytics.session_search_headline_norm_idx calls the \
                     function core.normalize_code, and the diff creates the schema analytics \
                     before core (docs/decisions.md, routine-text-dependencies-unordered)",
            failure_where_kept: "42883: function core.normalize_code(text) does not exist",
        },
        Exclusion {
            fixture: Fixture::Large,
            removal: "DROP INDEX billing.invoice_search_headline_norm_idx;",
            reason: "the expression index billing.invoice_search_headline_norm_idx calls the \
                     function core.normalize_code, and the diff creates the schema billing \
                     before core (docs/decisions.md, routine-text-dependencies-unordered)",
            failure_where_kept: "42883: function core.normalize_code(text) does not exist",
        },
        Exclusion {
            fixture: Fixture::Large,
            removal: "DROP INDEX catalog.listing_search_headline_norm_idx;",
            reason: "the expression index catalog.listing_search_headline_norm_idx calls the \
                     function core.normalize_code, and the diff creates the schema catalog \
                     before core (docs/decisions.md, routine-text-dependencies-unordered)",
            failure_where_kept: "42883: function core.normalize_code(text) does not exist",
        },
    ];

    /// Applies `fixture` to the new database `database`, then the removal of
    /// every exclusion of the fixture except the one at `kept`.
    pub fn prepare_source(server: &Server, database: &str, fixture: Fixture, kept: Option<usize>) {
        server.create_database(database);
        server
            .execute(database, fixture.sql())
            .expect("the fixture applies to an empty database");
        for (index, exclusion) in EXCLUSIONS.iter().enumerate() {
            if exclusion.fixture == fixture && Some(index) != kept {
                server
                    .execute(database, exclusion.removal)
                    .unwrap_or_else(|error| {
                        panic!("{fixture:?}: removing an excluded state fails: {error}")
                    });
            }
        }
    }

    /// One disposable `postgres:<major>` container. Every database a family
    /// writes to lives in it and goes with it (docs/standards/TESTING.md,
    /// destructive scenarios only on disposable databases). Its server logs
    /// every write (module doc, The statement log).
    pub struct Server {
        host: String,
        port: u16,
        container: testcontainers::Container<Postgres>,
        /// The number of the next [`Server::writes_during`] segment.
        segments: Cell<u32>,
    }

    impl Server {
        pub fn start(major: &str) -> Self {
            let container = Postgres::default()
                .with_tag(major)
                .with_cmd(["-c", "fsync=off", "-c", "log_statement=mod"])
                .start()
                .expect("start the disposable postgres container");
            let host = container.get_host().unwrap().to_string();
            let port = container.get_host_port_ipv4(5432).unwrap();
            Self {
                host,
                port,
                container,
                segments: Cell::new(0),
            }
        }

        /// Creates the empty database `name`, a copy of `template1`.
        pub fn create_database(&self, name: &str) {
            self.execute("postgres", &format!("CREATE DATABASE {name}"))
                .expect("create a database in the disposable container");
        }

        /// Runs `sql` as one simple-query batch on `database`, which
        /// PostgreSQL runs as one implicit transaction. The error carries the
        /// SQLSTATE and the server's message.
        pub fn execute(&self, database: &str, sql: &str) -> Result<(), String> {
            let runtime = runtime();
            runtime.block_on(async {
                self.connect(database)
                    .await
                    .batch_execute(sql)
                    .await
                    .map_err(server_error)
            })
        }

        /// Runs the one statement `statement` on `database` through the
        /// extended query protocol, the protocol the introspection queries
        /// use. The error carries the SQLSTATE and the server's message.
        pub fn execute_extended(&self, database: &str, statement: &str) -> Result<(), String> {
            let runtime = runtime();
            runtime.block_on(async {
                self.connect(database)
                    .await
                    .execute(statement, &[])
                    .await
                    .map(drop)
                    .map_err(server_error)
            })
        }

        /// Runs `body`, then returns the line that logs each write the
        /// server logged while it ran, in log order. The segment is bounded
        /// by two marker statements on the database `postgres`, each a
        /// comment on that database, which the server logs as writes of its
        /// own; neither is returned.
        pub fn writes_during<T>(&self, body: impl FnOnce() -> T) -> (T, Vec<String>) {
            let segment = self.segments.get();
            self.segments.set(segment + 1);
            let begin = format!("'ddl-harness segment {segment} begins'");
            let end = format!("'ddl-harness segment {segment} ends'");
            self.mark(&begin);
            let value = body();
            self.mark(&end);
            let log = self.log_through(&end);
            (value, logged_statements(&log, &begin, &end))
        }

        fn mark(&self, marker: &str) {
            self.execute(
                "postgres",
                &format!("COMMENT ON DATABASE postgres IS {marker}"),
            )
            .expect("log a segment marker");
        }

        /// The container's log once it holds `marker`: a statement's log
        /// line is written by the time the statement completes, but reaches
        /// the container's log stream asynchronously.
        fn log_through(&self, marker: &str) -> String {
            let started = Instant::now();
            loop {
                let log = String::from_utf8(
                    self.container
                        .stderr_to_vec()
                        .expect("read the container's log"),
                )
                .expect("the server logs UTF-8");
                if log.contains(marker) {
                    return log;
                }
                assert!(
                    started.elapsed() < LOG_BOUND,
                    "the server log never recorded the marker {marker}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        async fn connect(&self, database: &str) -> tokio_postgres::Client {
            let (client, connection) = tokio_postgres::Config::new()
                .host(&self.host)
                .port(self.port)
                .user("postgres")
                .password("postgres")
                .dbname(database)
                .connect(tokio_postgres::NoTls)
                .await
                .expect("connect to the disposable container");
            tokio::spawn(connection);
            client
        }

        /// The schemas the application's schema listing offers in
        /// `database`: every schema that is neither `pg_*` nor
        /// `information_schema`.
        fn selectable_schemas(&self, database: &str) -> Vec<ObjectName> {
            let runtime = runtime();
            runtime.block_on(async {
                self.connect(database)
                    .await
                    .query(
                        "SELECT nspname FROM pg_namespace \
                         WHERE nspname !~ '^pg_' AND nspname <> 'information_schema' \
                         ORDER BY nspname",
                        &[],
                    )
                    .await
                    .expect("list the selectable schemas")
                    .iter()
                    .map(|row| ObjectName::new(row.get::<_, String>(0)).unwrap())
                    .collect()
            })
        }

        /// The model of every selectable schema of `database`, imported
        /// through the real FR-002 pipeline (`ImportOrchestrator` over
        /// `PgIntrospector`).
        pub fn import(&self, database: &str) -> ImportOutcome {
            let selection = self.selectable_schemas(database);
            let gateway = TokioPostgresDbGateway::new().unwrap();
            let introspector: Arc<dyn Introspector> = Arc::new(PgIntrospector::new().unwrap());
            let orchestrator = ImportOrchestrator::new(introspector);
            let definition = ConnectionDefinition::new(
                ConnectionName::new("ddl-families").unwrap(),
                Host::new(&self.host).unwrap(),
                Port::new(self.port).unwrap(),
                DatabaseName::new(database).unwrap(),
                Username::new("postgres").unwrap(),
                TlsMode::Disable,
            );
            let (tx, rx) = mpsc::channel();
            let _handle = gateway.open_session(
                &definition,
                Some(Secret::new("postgres")),
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );
            let session: Box<dyn DbSession> = rx
                .recv_timeout(SESSION_BOUND)
                .expect("open_session reports an outcome within the bound")
                .expect("the container's own role connects");
            let (tx, rx) = mpsc::channel();
            let _handle = orchestrator.import(
                session.as_ref(),
                &selection,
                ImportCallbacks {
                    on_progress: Box::new(|_event| {}),
                    on_warning: Box::new(|_warning| {}),
                    on_complete: Box::new(move |result| {
                        let _ = tx.send(result);
                    }),
                },
            );
            let outcome = rx
                .recv_timeout(IMPORT_BOUND)
                .expect("import reports an outcome within the bound")
                .expect("import succeeds against a healthy container");
            gateway.disconnect(session);
            outcome
        }
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build a throwaway runtime for one control statement")
    }

    fn server_error(error: tokio_postgres::Error) -> String {
        match error.as_db_error() {
            Some(db) => format!("{}: {}", db.code().code(), db.message()),
            None => error.to_string(),
        }
    }

    /// The full generation of a model (`specs/ddl-generation/spec.md`, Diff
    /// computation: "full generation is the diff between an empty state and
    /// the model").
    pub fn generate_full(schemas: &[SchemaModel], extensions: &[Extension]) -> GenerationResult {
        generate_diff(&[], &[], schemas, extensions)
    }

    /// The generation from the base model to the target model
    /// (`specs/ddl-generation/spec.md`, Diff computation: "the diff script
    /// is the diff between the introspected database model … and the
    /// loaded model"): diff, order, then assemble the script with its
    /// warnings. An unbreakable cycle fails the test, naming it.
    pub fn generate_diff(
        base_schemas: &[SchemaModel],
        base_extensions: &[Extension],
        target_schemas: &[SchemaModel],
        target_extensions: &[Extension],
    ) -> GenerationResult {
        let changes = diff(
            base_schemas,
            base_extensions,
            target_schemas,
            target_extensions,
        );
        let ordered = order(
            changes,
            base_schemas,
            base_extensions,
            target_schemas,
            target_extensions,
        )
        .unwrap_or_else(|error| panic!("the generation must order: {:?}", error.cycle()));
        assemble(
            &ordered,
            Vec::new(),
            base_schemas,
            base_extensions,
            target_schemas,
            target_extensions,
        )
    }
}
