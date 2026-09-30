//! Full-fixture import -> save -> load round trip on PostgreSQL 14-17
//! (`plans/plan-readiness-fixes-reverification.md` step 5; project-save-load
//! acceptance criterion 5 and task 7; `docs/standards/CI.md` gate 1).
//!
//! Before this file no tracked test paired a `fixtures/*.sql` schema with
//! `load_project`: the orchestrator tests stop at `ImportOutcome`, and the
//! loader tests build their models by hand. Every test below drives one
//! whole pipeline over a real container:
//!
//! 1. apply a fixture to a disposable `postgres:<major>` container;
//! 2. `ImportOrchestrator::import` of a schema selection over a real
//!    `PgIntrospector`;
//! 3. `write_project` (core's in-memory writer; `adapter_fs::load_project`
//!    delegates to the same reader functions used here, so no adapter-fs
//!    dependency is needed -- `crates/adapter-fs/src/load.rs`);
//! 4. `validate_project_file` per file, then `load_project`;
//! 5. the loaded project's schemas and extensions equal the imported ones,
//!    and re-writing the loaded project reproduces the file set byte for
//!    byte.
//!
//! ## The independent oracle
//!
//! Every written file is also read with `serde_json` (`from_str` over the
//! written text, never through `pg_schema_core::project::semantic`) and
//! walked by [`walk_project`], which shares no code with core's reader: it
//! is written from `docs/reference/model-files.md` (Identity; References
//! between entities; the field tables naming each reference). The walk
//! checks that ids are unique across every file, that every
//! `external: false` reference resolves in the namespace the reference
//! document assigns its field, and that every `external: true` reference
//! satisfies [`external_reference_accepted`]. `serde_json` is a
//! dev-dependency of this crate only for that read.
//!
//! ## The driven range
//!
//! Every non-empty schema selection a fixture admits -- acme 31, medium 15,
//! rls_heavy 3, synthetic 15; for large (13 schemas) the full selection, each
//! single schema, each all-but-one selection and 24 seeded random ones, 51 --
//! on PostgreSQL 14 and 17, and the full selection of every fixture on
//! PostgreSQL 15 and 16. `public` is one of the selectable schemas of each
//! fixture (it holds the extension objects), except in the synthetic schema,
//! which drops it.
//!
//! Gated behind the `postgres-integration-tests` feature like every sibling
//! integration file, so the default loop never needs Docker:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```

#![cfg(feature = "postgres-integration-tests")]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
};
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{Extension, ObjectName, SchemaModel};
use pg_schema_core::ports::{DbGateway, DbSession, Secret};
use pg_schema_core::project::{
    FileKind, MANIFEST_FILE_NAME, ProjectFileSet, ProjectWriteInput, load_project,
    validate_project_file, write_project,
};
use pg_schema_core::reverse_engineering::{
    ImportCallbacks, ImportOrchestrator, ImportOutcome, Introspector,
};
use rstest::rstest;
use serde_json::Value;
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");
const MEDIUM_FIXTURE: &str = include_str!("../../../fixtures/medium.sql");
const RLS_HEAVY_FIXTURE: &str = include_str!("../../../fixtures/rls_heavy.sql");
const LARGE_FIXTURE: &str = include_str!("../../../fixtures/large.sql");

/// Bound for opening a session against a freshly started container.
const SESSION_BOUND: Duration = Duration::from_secs(60);

/// Bound for one import, generous for the ~200-table `large` fixture.
const IMPORT_BOUND: Duration = Duration::from_secs(180);

/// Seed of the `large` fixture's random selections: committed, so the
/// driven range is identical on every run.
const LARGE_SELECTION_SEED: u64 = 0x5EED_0005_1A26_E001;

/// How many seeded random selections the `large` fixture adds to its full,
/// single-schema and all-but-one selections.
const LARGE_RANDOM_SELECTIONS: usize = 24;

/// Schemas at or below this count are driven exhaustively (every non-empty
/// subset); above it, by the full / single / all-but-one / seeded design.
const EXHAUSTIVE_SCHEMA_LIMIT: usize = 5;

/// The synthetic schema: the importer shapes that reached a refused load
/// before steps 2 and 3, plus cross-schema partitions, views over views over
/// materialized views, an external foreign key and two trigger shapes whose
/// function is an unmodeled extension function.
///
/// - Constraint triggers `FROM` a view, a materialized view and a sequence,
///   and one whose target lives in another schema (`s1`, `y`, `x`).
/// - `tcn`'s trigger function `x.triggered_change_notification()` beside a
///   user procedure of the same name (a procedure never binds a trigger).
/// - The `moddatetime` control: an extension function with no user procedure
///   of its name.
/// - Partitions of `s1.parted` in `s2` and in `x`.
/// - `s1.seq_owned` owned by a column of `s1.base`. PostgreSQL refuses an
///   owned sequence in another schema ("sequence must be in same schema as
///   table it is linked to"), so a cross-schema `ownedBy` cannot exist.
/// - A `CHECK` and a `WHEN` clause carrying the `'\'` literal. These only
///   have to import, save and load; nothing in this file asserts the
///   extracted text of either, so they do not guard the literal-reading
///   step.
///
/// `public` is dropped, so the discoverable schemas are the four created
/// here.
const SYNTHETIC_FIXTURE: &str = "
DROP SCHEMA public;
CREATE SCHEMA s1;
CREATE SCHEMA s2;
CREATE SCHEMA x;
CREATE SCHEMA y;
CREATE EXTENSION tcn WITH SCHEMA x;
CREATE EXTENSION moddatetime WITH SCHEMA y;
CREATE PROCEDURE x.triggered_change_notification(n integer) LANGUAGE sql AS 'SELECT 1';

CREATE TABLE s1.base (
    id serial PRIMARY KEY,
    name text NOT NULL CHECK (\"right\"(name, 1) <> '\\'::text AND name !~ '--'::text),
    ref integer,
    updated_at timestamp DEFAULT now()
);
CREATE VIEW s1.v_base AS SELECT id, name FROM s1.base;
CREATE MATERIALIZED VIEW s1.mv_base AS SELECT id, name FROM s1.v_base;
CREATE INDEX mv_base_id ON s1.mv_base (id);
CREATE SEQUENCE s1.seq_free;
CREATE SEQUENCE s1.seq_owned OWNED BY s1.base.ref;

CREATE FUNCTION s2.trg() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$;
CREATE FUNCTION x.local_trg() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$;

CREATE TABLE s2.child (
    id integer PRIMARY KEY,
    base_id integer REFERENCES s1.base (id),
    note text
);
CREATE TABLE x.leaf (
    id integer PRIMARY KEY,
    child_id integer REFERENCES s2.child (id)
);
CREATE TABLE y.tail (
    id integer PRIMARY KEY,
    base_id integer REFERENCES s1.base (id),
    updated_at timestamp DEFAULT now()
);

CREATE VIEW s2.v1 AS SELECT id FROM s1.mv_base;
CREATE VIEW x.v2 AS SELECT id FROM s2.v1;
CREATE MATERIALIZED VIEW y.mv2 AS SELECT id FROM x.v2;
CREATE VIEW y.v3 AS SELECT m.id FROM y.mv2 m JOIN s2.child c ON c.id = m.id;

CREATE CONSTRAINT TRIGGER ct_view AFTER INSERT ON s1.base FROM s1.v_base
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION s2.trg();
CREATE CONSTRAINT TRIGGER ct_matview AFTER INSERT ON s1.base FROM s1.mv_base
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION s2.trg();
CREATE CONSTRAINT TRIGGER ct_sequence AFTER INSERT ON s1.base FROM s1.seq_free
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION s2.trg();
CREATE CONSTRAINT TRIGGER ct_cross AFTER INSERT ON x.leaf FROM y.v3
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION x.local_trg();
CREATE TRIGGER tcn_base AFTER INSERT OR UPDATE ON s1.base
    FOR EACH ROW EXECUTE FUNCTION x.triggered_change_notification('chan');
CREATE TRIGGER mod_tail BEFORE UPDATE ON y.tail
    FOR EACH ROW EXECUTE FUNCTION y.moddatetime(updated_at);
CREATE TRIGGER when_base BEFORE INSERT ON s1.base
    FOR EACH ROW WHEN (new.name <> '\\' AND new.name !~ '--') EXECUTE FUNCTION s2.trg();

CREATE TABLE s1.parted (id integer, d date) PARTITION BY RANGE (d);
CREATE TABLE s2.parted_a PARTITION OF s1.parted FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');
CREATE TABLE x.parted_b PARTITION OF s1.parted DEFAULT;
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fixture {
    Acme,
    Medium,
    RlsHeavy,
    Large,
    Synthetic,
}

impl Fixture {
    fn sql(self) -> &'static str {
        match self {
            Fixture::Acme => ACME_FIXTURE,
            Fixture::Medium => MEDIUM_FIXTURE,
            Fixture::RlsHeavy => RLS_HEAVY_FIXTURE,
            Fixture::Large => LARGE_FIXTURE,
            Fixture::Synthetic => SYNTHETIC_FIXTURE,
        }
    }

    /// The selectable schemas the fixture leaves in its database.
    fn schema_count(self) -> usize {
        match self {
            Fixture::Acme => 5,
            Fixture::Medium => 4,
            Fixture::RlsHeavy => 2,
            Fixture::Large => 13,
            Fixture::Synthetic => 4,
        }
    }

    /// The number of selections the driven range holds.
    fn driven_selection_count(self) -> usize {
        match self {
            Fixture::Acme => 31,
            Fixture::Medium => 15,
            Fixture::RlsHeavy => 3,
            Fixture::Large => 51,
            Fixture::Synthetic => 15,
        }
    }
}

// ---------------------------------------------------------------------
// Container and session plumbing (the convention of the sibling
// integration files in this crate, duplicated as they do).
// ---------------------------------------------------------------------

struct Control {
    runtime: tokio::runtime::Runtime,
    client: tokio_postgres::Client,
}

impl Control {
    fn connect(host: &str, port: u16) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build the control connection's own throwaway runtime");
        let client = runtime.block_on(async {
            let (client, connection) = tokio_postgres::Config::new()
                .host(host)
                .port(port)
                .user("postgres")
                .password("postgres")
                .dbname("postgres")
                .connect(tokio_postgres::NoTls)
                .await
                .expect("connect the control connection");
            tokio::spawn(connection);
            client
        });
        Self { runtime, client }
    }

    fn batch_execute(&self, sql: &str) {
        self.runtime
            .block_on(self.client.batch_execute(sql))
            .expect("apply fixture SQL over the control connection");
    }

    /// The schemas the application's own schema listing offers: every
    /// `pg_namespace` row that is neither `pg_*` nor `information_schema`.
    fn selectable_schemas(&self) -> Vec<String> {
        let rows = self
            .runtime
            .block_on(self.client.query(
                "SELECT nspname FROM pg_namespace \
                 WHERE nspname !~ '^pg_' AND nspname <> 'information_schema' \
                 ORDER BY nspname",
                &[],
            ))
            .expect("list the selectable schemas");
        rows.iter().map(|row| row.get::<_, String>(0)).collect()
    }
}

fn definition(host: &str, port: u16) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("project-fixture-round-trip-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new("postgres").unwrap(),
        TlsMode::Disable,
    )
}

fn open_session(
    gateway: &TokioPostgresDbGateway,
    connection_definition: &ConnectionDefinition,
) -> Box<dyn DbSession> {
    let (tx, rx) = mpsc::channel();
    let _handle = gateway.open_session(
        connection_definition,
        Some(Secret::new("postgres")),
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );
    rx.recv_timeout(SESSION_BOUND)
        .expect("open_session must report an outcome within the bound")
        .expect("the control setup always uses a real, connectable role")
}

fn import_selection(
    orchestrator: &ImportOrchestrator,
    session: &dyn DbSession,
    selection: &[String],
) -> Result<ImportOutcome, String> {
    let names: Vec<ObjectName> = selection
        .iter()
        .map(|name| ObjectName::new(name).unwrap())
        .collect();
    let (tx, rx) = mpsc::channel();
    let _handle = orchestrator.import(
        session,
        &names,
        ImportCallbacks {
            on_progress: Box::new(|_event| {}),
            on_warning: Box::new(|_warning| {}),
            on_complete: Box::new(move |result| {
                let _ = tx.send(result);
            }),
        },
    );
    rx.recv_timeout(IMPORT_BOUND)
        .map_err(|error| format!("no import outcome within the bound: {error}"))?
        .map_err(|failure| format!("import failed: {failure:?}"))
}

// ---------------------------------------------------------------------
// The driven range.
// ---------------------------------------------------------------------

/// Deterministic xorshift64 generator for the `large` fixture's random
/// selections.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

fn subset(schemas: &[String], mask: u64) -> Vec<String> {
    schemas
        .iter()
        .enumerate()
        .filter(|(index, _)| mask & (1 << index) != 0)
        .map(|(_, name)| name.clone())
        .collect()
}

/// Every non-empty selection of the driven range, each a sorted subset of
/// `schemas`: all subsets when there are few schemas; otherwise the full
/// selection, each single schema, each all-but-one selection, and
/// [`LARGE_RANDOM_SELECTIONS`] distinct seeded random ones.
fn driven_selections(schemas: &[String]) -> Vec<Vec<String>> {
    let count = schemas.len();
    let full_mask = (1u64 << count) - 1;
    let mut masks: BTreeSet<u64> = BTreeSet::new();
    if count <= EXHAUSTIVE_SCHEMA_LIMIT {
        masks.extend(1..=full_mask);
    } else {
        masks.insert(full_mask);
        for index in 0..count {
            masks.insert(1 << index);
            masks.insert(full_mask & !(1 << index));
        }
        let structured = masks.len();
        let mut generator = Xorshift(LARGE_SELECTION_SEED);
        while masks.len() < structured + LARGE_RANDOM_SELECTIONS {
            let mask = generator.next() & full_mask;
            if mask != 0 {
                masks.insert(mask);
            }
        }
    }
    masks
        .into_iter()
        .map(|mask| subset(schemas, mask))
        .collect()
}

// ---------------------------------------------------------------------
// The independent oracle: a reference walk over `serde_json` values, written
// from docs/reference/model-files.md, sharing no code with `pg_schema_core`.
// ---------------------------------------------------------------------

/// The standing rule for an `external: true` reference
/// (`docs/reference/model-files.md`, References between entities): accepted
/// exactly when its target has no entry anywhere in the project.
fn external_reference_accepted(target_present: bool) -> bool {
    !target_present
}

/// The reference fields the walk checks, named as the reference document
/// names them.
const REFERENCE_FIELDS: [&str; 8] = [
    "installSchema",
    "ownedBy",
    "partitionOf",
    "referencedTable",
    "function",
    "constraintTable",
    "views.dependencies",
    "materializedViews.dependencies",
];

/// How many references of each field the walks so far decided, by
/// `external` flag.
#[derive(Debug, Default, Clone)]
struct WalkStats {
    internal: BTreeMap<&'static str, usize>,
    external: BTreeMap<&'static str, usize>,
}

impl WalkStats {
    fn internal_count(&self, field: &str) -> usize {
        self.internal.get(field).copied().unwrap_or(0)
    }

    fn external_count(&self, field: &str) -> usize {
        self.external.get(field).copied().unwrap_or(0)
    }

    fn absorb(&mut self, other: &WalkStats) {
        for (field, count) in &other.internal {
            *self.internal.entry(field).or_insert(0) += count;
        }
        for (field, count) in &other.external {
            *self.external.entry(field).or_insert(0) += count;
        }
    }
}

/// The names each reference field resolves in, read off the written files.
#[derive(Default)]
struct Namespaces {
    /// Schema names: `manifest.json`'s `schemas[].name`.
    schemas: BTreeSet<String>,
    /// `schema.table` -> that table's column names.
    tables: BTreeMap<String, BTreeSet<String>>,
    /// Relations: tables, views, materialized views and sequences, as
    /// `schema.object`.
    relations: BTreeSet<String>,
    /// Functions only, as `schema.name`; a procedure never binds a trigger.
    functions: BTreeSet<String>,
    /// `schema.table.column`.
    columns: BTreeSet<String>,
}

fn field<'a>(value: &'a Value, key: &str, location: &str) -> Result<&'a Value, String> {
    value
        .get(key)
        .ok_or_else(|| format!("{location}: missing field `{key}`"))
}

fn text<'a>(value: &'a Value, key: &str, location: &str) -> Result<&'a str, String> {
    field(value, key, location)?
        .as_str()
        .ok_or_else(|| format!("{location}: `{key}` is not a string"))
}

fn items<'a>(value: &'a Value, key: &str, location: &str) -> Result<&'a [Value], String> {
    field(value, key, location)?
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{location}: `{key}` is not an array"))
}

fn build_namespaces(manifest: &Value, files: &[(String, Value)]) -> Result<Namespaces, String> {
    let mut namespaces = Namespaces::default();
    for entry in items(manifest, "schemas", MANIFEST_FILE_NAME)? {
        namespaces
            .schemas
            .insert(text(entry, "name", MANIFEST_FILE_NAME)?.to_string());
    }
    for (path, file) in files {
        let schema = text(file, "name", path)?;
        for table in items(file, "tables", path)? {
            let table_name = format!("{schema}.{}", text(table, "name", path)?);
            let mut column_names = BTreeSet::new();
            for column in items(table, "columns", path)? {
                let column_name = text(column, "name", path)?;
                namespaces
                    .columns
                    .insert(format!("{table_name}.{column_name}"));
                column_names.insert(column_name.to_string());
            }
            namespaces.relations.insert(table_name.clone());
            namespaces.tables.insert(table_name, column_names);
        }
        for family in ["views", "materializedViews", "sequences"] {
            for entry in items(file, family, path)? {
                namespaces
                    .relations
                    .insert(format!("{schema}.{}", text(entry, "name", path)?));
            }
        }
        for function in items(file, "functions", path)? {
            namespaces
                .functions
                .insert(format!("{schema}.{}", text(function, "name", path)?));
        }
    }
    Ok(namespaces)
}

fn record_id(
    seen: &mut BTreeMap<String, String>,
    holder: &Value,
    location: String,
) -> Result<(), String> {
    let id = text(holder, "id", &location)?.to_string();
    if id.trim().is_empty() {
        return Err(format!("{location}: blank id"));
    }
    if let Some(first) = seen.insert(id.clone(), location.clone()) {
        return Err(format!("duplicate id `{id}`: {first} and {location}"));
    }
    Ok(())
}

fn record_family(
    seen: &mut BTreeMap<String, String>,
    parent: &Value,
    family: &str,
    location: &str,
) -> Result<(), String> {
    for (index, entry) in items(parent, family, location)?.iter().enumerate() {
        record_id(seen, entry, format!("{location}/{family}/{index}/id"))?;
    }
    Ok(())
}

/// Every id of every entity across the manifest's extensions and every
/// schema file, unique project-wide (`docs/reference/model-files.md`,
/// Identity).
fn check_identities(manifest: &Value, files: &[(String, Value)]) -> Result<(), String> {
    let mut seen = BTreeMap::new();
    record_family(&mut seen, manifest, "extensions", MANIFEST_FILE_NAME)?;
    for (path, file) in files {
        record_id(&mut seen, file, format!("{path}/id"))?;
        for family in [
            "sequences",
            "enumTypes",
            "domainTypes",
            "compositeTypes",
            "views",
            "functions",
            "procedures",
        ] {
            record_family(&mut seen, file, family, path)?;
        }
        for (table_index, table) in items(file, "tables", path)?.iter().enumerate() {
            let table_location = format!("{path}/tables/{table_index}");
            record_id(&mut seen, table, format!("{table_location}/id"))?;
            for family in [
                "columns",
                "constraints",
                "indexes",
                "triggers",
                "rlsPolicies",
            ] {
                record_family(&mut seen, table, family, &table_location)?;
            }
        }
        for (view_index, view) in items(file, "materializedViews", path)?.iter().enumerate() {
            let view_location = format!("{path}/materializedViews/{view_index}");
            record_id(&mut seen, view, format!("{view_location}/id"))?;
            record_family(&mut seen, view, "indexes", &view_location)?;
        }
    }
    Ok(())
}

/// Decides one reference: an internal one must resolve; an external one
/// must satisfy [`external_reference_accepted`].
fn decide_reference(
    reference: &Value,
    field_name: &'static str,
    location: &str,
    resolves: impl FnOnce(&str) -> bool,
    stats: &mut WalkStats,
) -> Result<(), String> {
    let qualified_name = text(reference, "qualifiedName", location)?;
    let external = field(reference, "external", location)?
        .as_bool()
        .ok_or_else(|| format!("{location}: `external` is not a boolean"))?;
    let present = resolves(qualified_name);
    if external {
        *stats.external.entry(field_name).or_insert(0) += 1;
        if !external_reference_accepted(present) {
            return Err(format!(
                "{location}: external reference `{qualified_name}` targets an entry of the project"
            ));
        }
    } else {
        *stats.internal.entry(field_name).or_insert(0) += 1;
        if !present {
            return Err(format!(
                "{location}: internal reference `{qualified_name}` resolves to nothing in its namespace"
            ));
        }
    }
    Ok(())
}

fn check_references(
    manifest: &Value,
    files: &[(String, Value)],
    namespaces: &Namespaces,
    stats: &mut WalkStats,
) -> Result<(), String> {
    for (index, extension) in items(manifest, "extensions", MANIFEST_FILE_NAME)?
        .iter()
        .enumerate()
    {
        decide_reference(
            field(extension, "installSchema", MANIFEST_FILE_NAME)?,
            "installSchema",
            &format!("{MANIFEST_FILE_NAME}/extensions/{index}/installSchema"),
            |name| namespaces.schemas.contains(name),
            stats,
        )?;
    }
    for (path, file) in files {
        for (index, sequence) in items(file, "sequences", path)?.iter().enumerate() {
            let owned_by = field(sequence, "ownedBy", path)?;
            if !owned_by.is_null() {
                decide_reference(
                    owned_by,
                    "ownedBy",
                    &format!("{path}/sequences/{index}/ownedBy"),
                    |name| namespaces.columns.contains(name),
                    stats,
                )?;
            }
        }
        for (table_index, table) in items(file, "tables", path)?.iter().enumerate() {
            let table_location = format!("{path}/tables/{table_index}");
            let partition_of = field(table, "partitionOf", path)?;
            if !partition_of.is_null() {
                decide_reference(
                    partition_of,
                    "partitionOf",
                    &format!("{table_location}/partitionOf"),
                    |name| namespaces.tables.contains_key(name),
                    stats,
                )?;
            }
            for (index, constraint) in items(table, "constraints", path)?.iter().enumerate() {
                if text(constraint, "kind", path)? != "foreignKey" {
                    continue;
                }
                let location = format!("{table_location}/constraints/{index}");
                let referenced_table = field(constraint, "referencedTable", &location)?;
                decide_reference(
                    referenced_table,
                    "referencedTable",
                    &format!("{location}/referencedTable"),
                    |name| namespaces.tables.contains_key(name),
                    stats,
                )?;
                if field(referenced_table, "external", &location)?.as_bool() == Some(false) {
                    let target = text(referenced_table, "qualifiedName", &location)?;
                    let columns = &namespaces.tables[target];
                    for (column_index, column) in items(constraint, "referencedColumns", &location)?
                        .iter()
                        .enumerate()
                    {
                        let column = column.as_str().ok_or_else(|| {
                            format!("{location}: referenced column is not a string")
                        })?;
                        if !columns.contains(column) {
                            return Err(format!(
                                "{location}/referencedColumns/{column_index}: `{column}` is not a column of `{target}`"
                            ));
                        }
                    }
                }
            }
            for (index, trigger) in items(table, "triggers", path)?.iter().enumerate() {
                let location = format!("{table_location}/triggers/{index}");
                decide_reference(
                    field(trigger, "function", &location)?,
                    "function",
                    &format!("{location}/function"),
                    |name| namespaces.functions.contains(name),
                    stats,
                )?;
                let constraint_table = field(trigger, "constraintTable", &location)?;
                if !constraint_table.is_null() {
                    decide_reference(
                        constraint_table,
                        "constraintTable",
                        &format!("{location}/constraintTable"),
                        |name| namespaces.relations.contains(name),
                        stats,
                    )?;
                }
            }
        }
        for (family, field_name) in [
            ("views", "views.dependencies"),
            ("materializedViews", "materializedViews.dependencies"),
        ] {
            for (index, view) in items(file, family, path)?.iter().enumerate() {
                let location = format!("{path}/{family}/{index}");
                for (dependency_index, dependency) in
                    items(view, "dependencies", &location)?.iter().enumerate()
                {
                    decide_reference(
                        dependency,
                        field_name,
                        &format!("{location}/dependencies/{dependency_index}"),
                        |name| namespaces.relations.contains(name),
                        stats,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Walks one written file set: ids unique across every file, every internal
/// reference resolved in its field's namespace, every external reference
/// accepted by [`external_reference_accepted`]. `schema_files` pairs each
/// schema file's path with its contents.
fn walk_project(manifest: &str, schema_files: &[(String, String)]) -> Result<WalkStats, String> {
    let manifest = serde_json::from_str::<Value>(manifest)
        .map_err(|e| format!("{MANIFEST_FILE_NAME}: {e}"))?;
    let files = schema_files
        .iter()
        .map(|(path, contents)| {
            serde_json::from_str::<Value>(contents)
                .map(|json| (path.clone(), json))
                .map_err(|e| format!("{path}: {e}"))
        })
        .collect::<Result<Vec<_>, String>>()?;
    check_identities(&manifest, &files)?;
    let namespaces = build_namespaces(&manifest, &files)?;
    let mut stats = WalkStats::default();
    check_references(&manifest, &files, &namespaces, &mut stats)?;
    Ok(stats)
}

fn walk_file_set(file_set: &ProjectFileSet) -> Result<WalkStats, String> {
    let schema_files: Vec<(String, String)> = file_set
        .schemas()
        .iter()
        .map(|file| (file.path().to_string(), file.contents().to_string()))
        .collect();
    walk_project(file_set.manifest(), &schema_files)
}

// ---------------------------------------------------------------------
// Model equality.
// ---------------------------------------------------------------------

/// Whether two schema sets hold the same models, compared whole (not by
/// name) after ordering both by schema name, the order `write_project`
/// writes them in.
fn same_schemas(left: &[SchemaModel], right: &[SchemaModel]) -> bool {
    let mut left = left.to_vec();
    let mut right = right.to_vec();
    left.sort_by(|a, b| a.name().as_str().cmp(b.name().as_str()));
    right.sort_by(|a, b| a.name().as_str().cmp(b.name().as_str()));
    left == right
}

/// Whether two extension sets are equal, compared whole after ordering both
/// by extension name.
fn same_extensions(left: &[Extension], right: &[Extension]) -> bool {
    let mut left = left.to_vec();
    let mut right = right.to_vec();
    left.sort_by(|a, b| a.name().as_str().cmp(b.name().as_str()));
    right.sort_by(|a, b| a.name().as_str().cmp(b.name().as_str()));
    left == right
}

// ---------------------------------------------------------------------
// The pipeline.
// ---------------------------------------------------------------------

/// Runs one selection's imported outcome through write -> walk -> validate
/// -> load -> equality -> byte-identical re-write, returning the walk's
/// statistics.
fn round_trip(outcome: &ImportOutcome) -> Result<WalkStats, String> {
    let layout = LayoutSnapshot::new();
    let input = ProjectWriteInput::new(outcome.schemas(), outcome.extensions(), &layout);
    let written = write_project(&input).map_err(|e| format!("write_project refused: {e:?}"))?;

    let stats = walk_file_set(&written)?;

    let manifest =
        validate_project_file(MANIFEST_FILE_NAME, FileKind::Manifest, written.manifest())
            .map_err(|e| format!("manifest failed validation: {e:?}"))?;
    let mut schema_files = std::collections::HashMap::new();
    for file in written.schemas() {
        let value = validate_project_file(file.path(), FileKind::ModelFile, file.contents())
            .map_err(|e| format!("{} failed validation: {e:?}", file.path()))?;
        schema_files.insert(file.path().to_string(), value);
    }
    let layout_value = validate_project_file("layout.json", FileKind::LayoutFile, written.layout())
        .map_err(|e| format!("layout failed validation: {e:?}"))?;

    let loaded = load_project(manifest, &schema_files, layout_value)
        .map_err(|e| format!("load_project refused: {e:?}"))?;

    if !same_schemas(outcome.schemas(), loaded.schemas()) {
        return Err("the loaded schemas differ from the imported schemas".to_string());
    }
    if !same_extensions(outcome.extensions(), loaded.extensions()) {
        return Err("the loaded extensions differ from the imported extensions".to_string());
    }

    let rewrite_input =
        ProjectWriteInput::new(loaded.schemas(), loaded.extensions(), loaded.layout())
            .with_unknown_fields(loaded.unknown_fields());
    let rewritten =
        write_project(&rewrite_input).map_err(|e| format!("re-write refused: {e:?}"))?;
    if rewritten != written {
        return Err("the re-written file set is not byte-identical".to_string());
    }
    Ok(stats)
}

fn start_container(
    major: &str,
    fixture: Fixture,
) -> (
    String,
    u16,
    Vec<String>,
    testcontainers::Container<Postgres>,
) {
    let container = Postgres::default()
        .with_tag(major)
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    control.batch_execute(fixture.sql());
    let schemas = control.selectable_schemas();
    (host, port, schemas, container)
}

#[rstest]
fn a_fixture_imports_saves_and_reloads_on_every_major(
    #[values("14", "15", "16", "17")] major: &str,
    #[values(
        Fixture::Acme,
        Fixture::Medium,
        Fixture::RlsHeavy,
        Fixture::Large,
        Fixture::Synthetic
    )]
    fixture: Fixture,
) {
    let (host, port, schemas, _container) = start_container(major, fixture);
    assert_eq!(
        schemas.len(),
        fixture.schema_count(),
        "{fixture:?}: the selectable schemas are {schemas:?}"
    );

    let selections = if major == "14" || major == "17" {
        driven_selections(&schemas)
    } else {
        vec![schemas.clone()]
    };
    if major == "14" || major == "17" {
        assert_eq!(selections.len(), fixture.driven_selection_count());
    }

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector: Arc<dyn Introspector> = Arc::new(PgIntrospector::new().unwrap());
    let orchestrator = ImportOrchestrator::new(introspector);
    let session = open_session(&gateway, &definition(&host, port));

    let mut total = WalkStats::default();
    let mut refusals = Vec::new();
    for selection in &selections {
        let result = import_selection(&orchestrator, session.as_ref(), selection)
            .and_then(|outcome| round_trip(&outcome));
        match result {
            Ok(stats) => total.absorb(&stats),
            Err(reason) => refusals.push(format!("PG {major} {fixture:?} {selection:?}: {reason}")),
        }
    }
    gateway.disconnect(session);

    // Printed so a run records how much of the range it drove (visible with
    // `--no-capture`).
    eprintln!(
        "PG {major} {fixture:?}: {} selections, references decided internal={:?} external={:?}",
        selections.len(),
        total.internal,
        total.external
    );

    assert!(
        refusals.is_empty(),
        "{} of {} selections were refused:\n{}",
        refusals.len(),
        selections.len(),
        refusals.join("\n")
    );

    if fixture == Fixture::Synthetic {
        for field_name in REFERENCE_FIELDS {
            assert!(
                total.internal_count(field_name) > 0,
                "the synthetic schema must exercise an internal `{field_name}` reference"
            );
            if field_name != "ownedBy" && (major == "14" || major == "17") {
                assert!(
                    total.external_count(field_name) > 0,
                    "the driven synthetic selections must exercise an external `{field_name}` reference"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------
// The oracle's own checks: it must refuse what it claims to refuse, so a
// green round trip is never a vacuous one. These need no container.
// ---------------------------------------------------------------------

const GOOD_MANIFEST: &str = r#"{
  "formatVersion": 1,
  "schemas": [ { "id": "sch_a", "name": "a", "path": "schemas/a.json" } ],
  "extensions": [
    { "id": "ext_one", "name": "one",
      "installSchema": { "qualifiedName": "a", "external": false } }
  ]
}"#;

fn schema_file(tables: &str, views: &str, sequences: &str) -> String {
    format!(
        r#"{{
  "id": "sch_a", "name": "a",
  "sequences": [{sequences}], "enumTypes": [], "domainTypes": [], "compositeTypes": [],
  "tables": [{tables}], "views": [{views}], "materializedViews": [],
  "functions": [ {{ "id": "fn_f", "name": "f" }} ], "procedures": []
}}"#
    )
}

fn table(id: &str, name: &str, column_id: &str, extras: &str) -> String {
    format!(
        r#"{{ "id": "{id}", "name": "{name}", "partitionOf": null,
  "columns": [ {{ "id": "{column_id}", "name": "c" }} ],
  "constraints": [], "indexes": [], "triggers": [], "rlsPolicies": []{extras} }}"#
    )
}

fn walk_one(manifest: &str, file: &str) -> Result<WalkStats, String> {
    walk_project(
        manifest,
        &[("schemas/a.json".to_string(), file.to_string())],
    )
}

#[test]
fn the_walk_accepts_a_consistent_file_set() {
    let file = schema_file(&table("tbl_a", "t", "col_a", ""), "", "");
    let stats = walk_one(GOOD_MANIFEST, &file).unwrap();
    assert_eq!(stats.internal_count("installSchema"), 1);
}

#[test]
fn the_walk_refuses_an_id_repeated_across_files_and_families() {
    // Same id on a table and on a column of it.
    let file = schema_file(&table("dup", "t", "dup", ""), "", "");
    let error = walk_one(GOOD_MANIFEST, &file).unwrap_err();
    assert!(error.contains("duplicate id `dup`"), "{error}");

    // The manifest extension's id repeated as the schema file's own id.
    let manifest = GOOD_MANIFEST.replace("ext_one", "sch_a");
    let file = schema_file(&table("tbl_a", "t", "col_a", ""), "", "");
    let error = walk_one(&manifest, &file).unwrap_err();
    assert!(error.contains("duplicate id `sch_a`"), "{error}");

    // Across two schema files.
    let manifest = GOOD_MANIFEST.to_string();
    let first = schema_file(&table("tbl_a", "t", "col_a", ""), "", "");
    let second = first.replace("\"name\": \"a\"", "\"name\": \"b\"");
    let error = walk_project(
        &manifest,
        &[
            ("schemas/a.json".to_string(), first),
            ("schemas/b.json".to_string(), second),
        ],
    )
    .unwrap_err();
    assert!(error.contains("duplicate id"), "{error}");
}

#[test]
fn the_walk_refuses_a_dangling_internal_reference_and_a_resolving_external_one() {
    let dangling = GOOD_MANIFEST.replace(
        r#"{ "qualifiedName": "a", "external": false }"#,
        r#"{ "qualifiedName": "gone", "external": false }"#,
    );
    let file = schema_file(&table("tbl_a", "t", "col_a", ""), "", "");
    let error = walk_one(&dangling, &file).unwrap_err();
    assert!(error.contains("resolves to nothing"), "{error}");

    let resolving_external = GOOD_MANIFEST.replace(
        r#"{ "qualifiedName": "a", "external": false }"#,
        r#"{ "qualifiedName": "a", "external": true }"#,
    );
    let error = walk_one(&resolving_external, &file).unwrap_err();
    assert!(error.contains("targets an entry of the project"), "{error}");

    let absent_external = GOOD_MANIFEST.replace(
        r#"{ "qualifiedName": "a", "external": false }"#,
        r#"{ "qualifiedName": "gone", "external": true }"#,
    );
    let stats = walk_one(&absent_external, &file).unwrap();
    assert_eq!(stats.external_count("installSchema"), 1);
}

#[test]
fn the_walk_resolves_a_trigger_function_against_functions_only() {
    let trigger = |function: &str| {
        table(
            "tbl_a",
            "t",
            "col_a",
            "",
        )
        .replace(
            r#""triggers": []"#,
            &format!(
                r#""triggers": [ {{ "id": "trg_a", "function": {{ "qualifiedName": "{function}", "external": false }}, "constraintTable": null }} ]"#
            ),
        )
    };
    let file = schema_file(&trigger("a.f"), "", "");
    assert!(walk_one(GOOD_MANIFEST, &file).is_ok());

    // `a.t` is a table, not a function.
    let file = schema_file(&trigger("a.t"), "", "");
    let error = walk_one(GOOD_MANIFEST, &file).unwrap_err();
    assert!(error.contains("resolves to nothing"), "{error}");
}

fn empty_schema(id: &str, name: &str) -> SchemaModel {
    SchemaModel::new(
        pg_schema_core::model::EntityId::new(id).unwrap(),
        ObjectName::new(name).unwrap(),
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
    )
}

#[test]
fn model_equality_compares_whole_models_not_names() {
    let left = vec![empty_schema("sch_1", "a"), empty_schema("sch_2", "b")];
    let reordered = vec![empty_schema("sch_2", "b"), empty_schema("sch_1", "a")];
    assert!(same_schemas(&left, &reordered));

    let other_id = vec![empty_schema("sch_1", "a"), empty_schema("sch_9", "b")];
    assert!(
        !same_schemas(&left, &other_id),
        "schemas with the same names and different contents must compare unequal"
    );
    assert!(!same_schemas(&left, &left[..1]));
}

fn extension(id: &str, name: &str, install_schema_external: bool) -> Extension {
    Extension::new(
        pg_schema_core::model::EntityId::new(id).unwrap(),
        ObjectName::new(name).unwrap(),
        pg_schema_core::model::ExtensionVersion::new("1.0").unwrap(),
        true,
        pg_schema_core::model::Reference::new("public", install_schema_external).unwrap(),
        None,
    )
}

#[test]
fn extension_equality_compares_whole_extensions_not_names() {
    let left = vec![extension("e1", "a", true), extension("e2", "b", true)];
    let reordered = vec![extension("e2", "b", true), extension("e1", "a", true)];
    assert!(same_extensions(&left, &reordered));

    let other_flag = vec![extension("e1", "a", true), extension("e2", "b", false)];
    assert!(
        !same_extensions(&left, &other_flag),
        "extensions with the same names and a different install-schema flag must compare unequal"
    );
    assert!(!same_extensions(&left, &left[..1]));
}

#[test]
fn the_driven_range_has_the_planned_size() {
    let names = |count: usize| (0..count).map(|i| format!("s{i}")).collect::<Vec<_>>();
    assert_eq!(driven_selections(&names(5)).len(), 31);
    assert_eq!(driven_selections(&names(4)).len(), 15);
    assert_eq!(driven_selections(&names(2)).len(), 3);
    let large = driven_selections(&names(13));
    assert_eq!(large.len(), 51);
    assert!(large.iter().all(|selection| !selection.is_empty()));
    let distinct: BTreeSet<_> = large.iter().collect();
    assert_eq!(distinct.len(), large.len());
}
