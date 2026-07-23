//! Task 19's Docker-backed timed integration test
//! (`specs/reverse-engineering/tasks.md:28`: "Performance test: the
//! generated ~200-table database, import < 30 s") -- proves spec.md's own
//! Criterion 3 ("Given a ~200-table database, when the import runs, then
//! it completes in under 30 s (PRD target) with visible progress
//! throughout", `specs/reverse-engineering/spec.md:43`) and plan.md's
//! matching test-strategy row ("Performance | Timed integration run on a
//! ~200-table generated database | Criterion 3 (< 30 s)",
//! `specs/reverse-engineering/plan.md:50`).
//!
//! Structural precedent: `import_orchestrator_integration.rs` (task 17) is
//! the closest sibling -- the first place in this crate driving the real
//! `ImportOrchestrator::import` (not `PgIntrospector::extract` directly)
//! against a real container, rather than `FakeIntrospector`'s synchronous
//! simulation. This file reuses that same layer -- the orchestrator is the
//! actual product-facing import operation spec.md:43's criterion
//! describes -- and its `start_*_container`/`open_session`/`Control`
//! idiom (duplicated here rather than shared, the established convention
//! every sibling integration file in this crate already follows), applied
//! to `fixtures/large.sql` (task 18) instead of `fixtures/acme.sql`.
//!
//! Gated behind the `postgres-integration-tests` feature, same as every
//! sibling integration file:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## Live decision: select the fixture's own 12 schemas, not `public`
//!
//! Task 18's own executor flagged a scope caveat worth resolving live
//! rather than copying blindly: `fixtures/large.sql`'s `CREATE EXTENSION`
//! statements (`pgcrypto`, `citext`, `btree_gist`, `pg_trgm`) carry no
//! `SCHEMA` clause -- matching `fixtures/acme.sql`'s own precedent -- so
//! PostgreSQL installs their support objects (confirmed live against the
//! running container below: on the order of 300 functions/operators/types
//! across the four extensions) into the `public` schema by default.
//!
//! `fixtures/large.sql` itself never declares a `public` schema and never
//! places any of its own designed coverage (the 201 tables, views,
//! functions, etc. the generator's own module doc maps out) there -- its
//! twelve schemas are exactly `sales`, `inventory`, `hr`, `finance`,
//! `logistics`, `marketing`, `support`, `catalog`, `billing`, `analytics`,
//! `core`, `ops` (`fixtures/generator/src/lib.rs`'s own "Coverage map").
//! Selecting `public` alongside those twelve would pull in roughly 300
//! extension-support functions this fixture's own coverage map never
//! intended as import volume, which would both invalidate this test's own
//! "the delivered outcome actually reflects the full fixture" sanity check
//! (a `public` schema in the outcome with ~300 functions and zero tables
//! is not "the fixture," it is fixture-plus-noise) and skew the timing
//! measurement upward for no reason connected to spec.md's own target.
//! `import_orchestrator_integration.rs`'s own `acme_selection` already
//! established this same precedent one fixture over -- `fixtures/acme.sql`
//! also installs its extensions unqualified into `public`, and that file's
//! own selection (`hr`, `sales`) never includes it either.
//!
//! Decision: this file's own selection is exactly the fixture's twelve
//! named schemas, never `public`. `large_selection` below is the single
//! source of truth for that list.
//!
//! ## Live decision: report the measured elapsed time, not just pass/fail
//!
//! This crate has no prior convention for a timed performance test --
//! `docs/standards/TESTING.md`'s own stack table reserves `criterion` for
//! "layout fluidity and diff performance targets," a different feature
//! (`diagram-layout`/`ddl-generation`) not yet built, and this task's own
//! plan.md row asks for a plain "timed integration run" instead. With no
//! established convention to follow, this file adopts one: `eprintln!` the
//! measured wall-clock duration on success, so a future developer reading
//! `cargo nextest run`'s captured output (nextest captures stdout/stderr
//! per test and shows it on demand, `--no-capture` or on failure) can see
//! how much margin exists under the 30 s target without re-running the
//! suite themselves.
//!
//! ## Live decision: a generous `recv_timeout`, distinct from the 30 s
//! performance assertion
//!
//! The channel receive below waits up to `RECV_BOUND` (well above 30 s) --
//! deliberately looser than the actual performance assertion -- so that a
//! genuine performance regression (say, 40 s) is reported as a clear,
//! actionable assertion-failure message with the measured duration, not
//! misreported as a `recv_timeout` panic that reads like a hang.
//!
//! ## `docs/standards/TESTING.md`'s "never depend on wall-clock time" rule
//!
//! That standing rule targets test *correctness/determinism* (no sleeping
//! to synchronize state, no flakiness from real-time races) -- it is not
//! in tension with this file's purpose, which plan.md's own test-strategy
//! table names explicitly ("Timed integration run ... Criterion 3 (< 30
//! s)"); `docs/standards/TESTING.md`'s own closing line gives plan.md's
//! table authority over what proves what. This file is the one place in
//! the suite wall-clock time is the thing under test, by design.

#![cfg(feature = "postgres-integration-tests")]

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
};
use pg_schema_core::model::ObjectName;
use pg_schema_core::ports::{DbGateway, DbSession, Secret};
use pg_schema_core::reverse_engineering::{ImportCallbacks, ImportOrchestrator, Introspector};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// spec.md:43's own target, verbatim.
const PERFORMANCE_TARGET: Duration = Duration::from_secs(30);

/// Bound for the channel receive -- deliberately looser than
/// [`PERFORMANCE_TARGET`] (module doc above, "a generous `recv_timeout`,
/// distinct from the 30 s performance assertion"): a real regression still
/// reports a clear assertion failure with the measured duration instead of
/// a bare timeout panic, on a machine slow enough to need the extra
/// margin.
const RECV_BOUND: Duration = Duration::from_secs(120);

/// The unmodified fixture (AGENTS.md's `fixtures/` row; task 18).
const LARGE_FIXTURE: &str = include_str!("../../../fixtures/large.sql");

/// The fixture's own twelve schemas, in the order `fixtures/large.sql`
/// declares them (module doc above, "select the fixture's own 12
/// schemas, not `public`").
const LARGE_FIXTURE_SCHEMA_NAMES: [&str; 12] = [
    "sales",
    "inventory",
    "hr",
    "finance",
    "logistics",
    "marketing",
    "support",
    "catalog",
    "billing",
    "analytics",
    "core",
    "ops",
];

/// The generator's own documented total table count across all twelve
/// schemas (`fixtures/generator/src/lib.rs`'s "Coverage map": 10 business
/// schemas x 18 tables + `core`'s 6 + `ops`'s 15 partitioned/partition
/// entries) -- `SchemaModel::tables()` "includes partitioned tables and
/// their partitions as ordinary entries" (`schema_model.rs`), so this
/// total counts every `CREATE TABLE` statement in the fixture, partitions
/// included, matching the ~200-table PRD target this task's own name
/// cites.
const EXPECTED_TOTAL_TABLE_COUNT: usize = 201;

fn definition(host: &str, port: u16) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("performance-integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new("postgres").unwrap(),
        TlsMode::Disable,
    )
}

/// Drives one `open_session` call to completion -- mirrors
/// `import_orchestrator_integration.rs`'s own helper of the same shape.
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

    rx.recv_timeout(RECV_BOUND)
        .expect("open_session must report an outcome within the test bound")
        .expect("the control setup below always uses a real, connectable role")
}

/// The same "control connection" idiom every sibling integration file in
/// this crate uses, here only to apply the fixture before the timed
/// import runs.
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
            .expect("apply setup SQL over the control connection");
    }
}

fn schema(name: &str) -> ObjectName {
    ObjectName::new(name).unwrap()
}

fn large_selection() -> Vec<ObjectName> {
    LARGE_FIXTURE_SCHEMA_NAMES
        .iter()
        .map(|name| schema(name))
        .collect()
}

fn start_large_container() -> (String, u16, testcontainers::Container<Postgres>) {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    Control::connect(&host, port).batch_execute(LARGE_FIXTURE);
    (host, port, container)
}

fn real_orchestrator() -> ImportOrchestrator {
    let introspector: Arc<dyn Introspector> = Arc::new(PgIntrospector::new().unwrap());
    ImportOrchestrator::new(introspector)
}

#[test]
fn importing_the_large_fixture_through_the_orchestrator_completes_under_the_30s_target_with_the_full_selection()
 {
    let (host, port, _container) = start_large_container();
    let gateway = TokioPostgresDbGateway::new().unwrap();
    let orchestrator = real_orchestrator();
    let session = open_session(&gateway, &definition(&host, port));

    let (tx, rx) = mpsc::channel();

    let started = Instant::now();
    let _handle = orchestrator.import(
        session.as_ref(),
        &large_selection(),
        ImportCallbacks {
            on_progress: Box::new(|_event| {}),
            on_warning: Box::new(|_warning| {}),
            on_complete: Box::new(move |result| {
                let _ = tx.send(result);
            }),
        },
    );

    let result = rx
        .recv_timeout(RECV_BOUND)
        .expect("import must report an outcome within the generous receive bound");
    let elapsed = started.elapsed();

    let outcome = result.expect("import must succeed against a healthy container");

    // Purely informational (module doc above, "report the measured
    // elapsed time, not just pass/fail"): visible via
    // `cargo nextest run --no-capture` or on failure output, so a future
    // developer can see the actual margin under the 30 s target.
    eprintln!(
        "performance_integration: importing fixtures/large.sql ({} schemas, {} tables) took \
         {:.3}s (target: {:.0}s)",
        LARGE_FIXTURE_SCHEMA_NAMES.len(),
        EXPECTED_TOTAL_TABLE_COUNT,
        elapsed.as_secs_f64(),
        PERFORMANCE_TARGET.as_secs_f64(),
    );

    // Sanity check first: a pathologically fast-but-wrong result (e.g. an
    // early abort mistaken for success, or a selection that silently
    // dropped schemas) must not be able to pass the timing assertion
    // alone -- the outcome must actually reflect the full fixture.
    let schema_names: Vec<&str> = outcome
        .schemas()
        .iter()
        .map(|s| s.name().as_str())
        .collect();
    assert_eq!(
        schema_names,
        LARGE_FIXTURE_SCHEMA_NAMES.to_vec(),
        "the delivered outcome must carry exactly the fixture's twelve schemas, in selection \
         order, never a subset"
    );
    let total_tables: usize = outcome.schemas().iter().map(|s| s.tables().len()).sum();
    assert_eq!(
        total_tables, EXPECTED_TOTAL_TABLE_COUNT,
        "the delivered outcome must carry every one of the fixture's 201 tables (partitions \
         included) across its twelve schemas"
    );

    assert!(
        elapsed < PERFORMANCE_TARGET,
        "importing the ~200-table fixture took {:.3}s, exceeding spec.md:43's 30s target \
         (measured against a real, disposable postgres:17 container)",
        elapsed.as_secs_f64(),
    );

    gateway.disconnect(session);
}
