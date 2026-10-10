//! Shared harness of the ADR-009 test families (`specs/ddl-generation/
//! tasks.md` tasks 17 and 18): disposable PostgreSQL 14–17 containers, the
//! import of a database into a model through the real FR-002 pipeline, the
//! full generation of a model's script through the pure `ddl` engine, and
//! the model equality the families assert.
//!
//! A test file takes it with `mod ddl_harness;`. Cargo builds no test
//! target from a subdirectory of `tests/`, so this module is compiled only
//! into the files that name it.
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

use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{Extension, SchemaModel};
use pg_schema_core::project::{MANIFEST_FILE_NAME, ProjectWriteInput, write_project};
use serde_json::Value;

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
pub use self::docker::{Server, generate_full};

#[cfg(feature = "postgres-integration-tests")]
mod docker {
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Duration;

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

    /// Bound for opening a session against a started container.
    const SESSION_BOUND: Duration = Duration::from_secs(60);

    /// Bound for one import, generous for the ~200-table `large` fixture.
    const IMPORT_BOUND: Duration = Duration::from_secs(180);

    /// One disposable `postgres:<major>` container. Every database a family
    /// writes to lives in it and goes with it (docs/standards/TESTING.md,
    /// destructive scenarios only on disposable databases).
    pub struct Server {
        host: String,
        port: u16,
        _container: testcontainers::Container<Postgres>,
    }

    impl Server {
        pub fn start(major: &str) -> Self {
            let container = Postgres::default()
                .with_tag(major)
                .start()
                .expect("start the disposable postgres container");
            let host = container.get_host().unwrap().to_string();
            let port = container.get_host_port_ipv4(5432).unwrap();
            Self {
                host,
                port,
                _container: container,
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
                    .batch_execute(sql)
                    .await
                    .map_err(|error| match error.as_db_error() {
                        Some(db) => format!("{}: {}", db.code().code(), db.message()),
                        None => error.to_string(),
                    })
            })
        }

        /// The schemas the application's schema listing offers in
        /// `database`: every schema that is neither `pg_*` nor
        /// `information_schema`.
        fn selectable_schemas(&self, database: &str) -> Vec<ObjectName> {
            let runtime = runtime();
            runtime.block_on(async {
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

    /// The full generation of a model (`specs/ddl-generation/spec.md`, Diff
    /// computation: "full generation is the diff between an empty state and
    /// the model"): diff from the empty model, order, then assemble the
    /// script with its warnings. An unbreakable cycle fails the test, naming
    /// it.
    pub fn generate_full(schemas: &[SchemaModel], extensions: &[Extension]) -> GenerationResult {
        let changes = diff(&[], &[], schemas, extensions);
        let ordered = order(changes, &[], &[], schemas, extensions)
            .unwrap_or_else(|error| panic!("the full generation must order: {:?}", error.cycle()));
        assemble(&ordered, Vec::new(), &[], &[], schemas, extensions)
    }
}
