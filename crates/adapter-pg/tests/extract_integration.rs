//! Task 14's Docker-backed integration family for
//! `PgIntrospector::extract` (specs/reverse-engineering/tasks.md:23) --
//! the first end-to-end proof of `impl Introspector for PgIntrospector`
//! (`introspection.rs`'s own module doc) driven through a real
//! `DbSession` (`TokioPostgresDbGateway::open_session`), not the raw
//! `Client` every sibling per-entity-kind integration file in this crate
//! uses. Spins up a disposable `postgres:17` container the same way
//! `discover_schemas_integration.rs` already does -- see that file's own
//! doc for the full rationale (`testcontainers`, the unmodified
//! `fixtures/acme.sql`, never the developer's own persistent `db`
//! container).
//!
//! Gated behind the `postgres-integration-tests` feature, same as its
//! sibling integration files:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## What each test proves
//!
//! - `extract_two_schemas_from_acme_assembles_both_extracted_schemas_in_order`:
//!   the whole pipeline end to end -- both selected schemas' own `name`/
//!   `comment` (`COMMENT ON SCHEMA`, `fetch_schema_comments`'s own new
//!   query, exercised nowhere else in this crate), `sales`'s own
//!   standalone sequence, and `sales.customers`'s own fully-folded
//!   `Table` (constraints, triggers, RLS policies all present on the
//!   *same* object -- proof the four-step `Tables`-phase chain
//!   (`tables` -> `constraints_and_indexes` -> `triggers` ->
//!   `rls_policies`) actually threads one `Table` through all four, not
//!   four independent, disconnected results).
//! - `fires_phase_started_and_completed_for_all_nine_phases_with_correct_object_counts`:
//!   spec.md's "granular progress (per phase and object type)" acceptance
//!   criterion, against every one of the nine
//!   `pg_schema_core::reverse_engineering::ExtractionPhase` variants, plus
//!   the `Tables` phase's own reported `object_count` matching the
//!   assembled schema's own table count exactly (proving the count is
//!   read after every fold, not after the bare `tables::discover` call
//!   alone).
//! - `on_complete_fires_exactly_once`: the port's own contract
//!   (`ExtractionOutcomeCallback`'s own doc: "invokes exactly once").

#![cfg(feature = "postgres-integration-tests")]

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
};
use pg_schema_core::model::ObjectName;
use pg_schema_core::ports::{DbGateway, DbSession, Secret};
use pg_schema_core::reverse_engineering::{
    ExtractionCallbacks, ExtractionOutcome, ExtractionPhase, ExtractionProgress,
    IntrospectionFailure,
};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// Generous bound for a real (if local) Docker container -- mirrors
/// `discover_schemas_integration.rs`'s own `TEST_BOUND`.
const TEST_BOUND: Duration = Duration::from_secs(60);

/// The unmodified fixture (AGENTS.md's `fixtures/` row).
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

fn definition(host: &str, port: u16) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("extract-integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new("postgres").unwrap(),
        TlsMode::Disable,
    )
}

/// Drives one `open_session` call to completion -- mirrors
/// `discover_schemas_integration.rs`'s own helper of the same shape.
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

    rx.recv_timeout(TEST_BOUND)
        .expect("open_session must report an outcome within the test bound")
        .expect("the control setup below always uses a real, connectable role")
}

/// The same "control connection" idiom every sibling integration file in
/// this crate uses, here only to apply the fixture before a real session
/// (the thing actually under test) is opened.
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

fn start_acme_container() -> (String, u16, testcontainers::Container<Postgres>) {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    Control::connect(&host, port).batch_execute(ACME_FIXTURE);
    (host, port, container)
}

/// Drives one `extract` call to completion, capturing every progress
/// event it fires along the way (module doc above).
fn run_extract(
    introspector: &PgIntrospector,
    session: &dyn DbSession,
    schemas: &[ObjectName],
) -> (
    Result<ExtractionOutcome, IntrospectionFailure>,
    Vec<ExtractionProgress>,
) {
    let progress: Arc<Mutex<Vec<ExtractionProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let progress_for_callback = Arc::clone(&progress);
    let (tx, rx) = mpsc::channel();

    let _handle = introspector.extract(
        session,
        schemas,
        ExtractionCallbacks {
            on_progress: Box::new(move |event| {
                progress_for_callback.lock().unwrap().push(event);
            }),
            on_warning: Box::new(|_warning| {}),
            on_complete: Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        },
    );

    let outcome = rx
        .recv_timeout(TEST_BOUND)
        .expect("extract must report an outcome within the test bound");
    let events = progress.lock().unwrap().clone();
    (outcome, events)
}

#[test]
fn extract_two_schemas_from_acme_assembles_both_extracted_schemas_in_order() {
    let (host, port, _container) = start_acme_container();
    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(&gateway, &definition(&host, port));

    let schemas = vec![schema("hr"), schema("sales")];
    let (outcome, _events) = run_extract(&introspector, session.as_ref(), &schemas);
    let outcome = outcome.expect("extract must succeed against a healthy container");

    let names: Vec<&str> = outcome
        .schemas()
        .iter()
        .map(|s| s.name().as_str())
        .collect();
    assert_eq!(
        names,
        vec!["hr", "sales"],
        "schemas must be assembled in the order the selection was given"
    );

    let hr = &outcome.schemas()[0];
    assert_eq!(hr.comment(), Some("Employees and departments"));
    assert!(!hr.tables().is_empty(), "hr must carry its own tables");

    let sales = &outcome.schemas()[1];
    assert_eq!(sales.comment(), Some("Customer-facing sales flow"));
    assert_eq!(
        sales.sequences().len(),
        1,
        "sales must carry exactly its one standalone sequence, none of its \
         identity-backed ones"
    );
    assert_eq!(sales.sequences()[0].name().as_str(), "invoice_number_seq");

    let customers = sales
        .tables()
        .iter()
        .find(|t| t.name().as_str() == "customers")
        .expect("sales.customers must be present");
    assert!(
        !customers.constraints().is_empty(),
        "the Tables phase's own constraints_and_indexes step must have run"
    );
    assert_eq!(
        customers.triggers().len(),
        2,
        "the Tables phase's own triggers step must have run"
    );
    assert_eq!(
        customers.rls_policies().len(),
        3,
        "the Tables phase's own rls_policies step must have run"
    );

    gateway.disconnect(session);
}

#[test]
fn fires_phase_started_and_completed_for_all_nine_phases_with_correct_object_counts() {
    let (host, port, _container) = start_acme_container();
    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(&gateway, &definition(&host, port));

    let (outcome, events) = run_extract(&introspector, session.as_ref(), &[schema("sales")]);
    let outcome = outcome.expect("extract must succeed against a healthy container");
    let sales = &outcome.schemas()[0];

    let phases = [
        ExtractionPhase::Sequences,
        ExtractionPhase::EnumTypes,
        ExtractionPhase::DomainTypes,
        ExtractionPhase::CompositeTypes,
        ExtractionPhase::Tables,
        ExtractionPhase::Views,
        ExtractionPhase::MaterializedViews,
        ExtractionPhase::Functions,
        ExtractionPhase::Procedures,
    ];
    for phase in phases {
        assert!(
            events.contains(&ExtractionProgress::PhaseStarted(phase)),
            "missing PhaseStarted for {phase:?}"
        );
        assert!(
            events.iter().any(|event| matches!(
                event,
                ExtractionProgress::PhaseCompleted { phase: p, .. } if *p == phase
            )),
            "missing PhaseCompleted for {phase:?}"
        );
    }

    let tables_object_count = events
        .iter()
        .find_map(|event| match event {
            ExtractionProgress::PhaseCompleted {
                phase: ExtractionPhase::Tables,
                object_count,
            } => Some(*object_count),
            _ => None,
        })
        .expect("PhaseCompleted(Tables) must have fired");
    assert_eq!(
        tables_object_count,
        sales.tables().len(),
        "the reported Tables object_count must match the fully-folded schema's own count"
    );

    gateway.disconnect(session);
}

#[test]
fn on_complete_fires_exactly_once() {
    let (host, port, _container) = start_acme_container();
    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(&gateway, &definition(&host, port));

    let call_count = Arc::new(Mutex::new(0_usize));
    let call_count_for_callback = Arc::clone(&call_count);
    let (tx, rx) = mpsc::channel();

    let _handle = introspector.extract(
        session.as_ref(),
        &[schema("hr")],
        ExtractionCallbacks {
            on_progress: Box::new(|_event| {}),
            on_warning: Box::new(|_warning| {}),
            on_complete: Box::new(move |outcome| {
                *call_count_for_callback.lock().unwrap() += 1;
                let _ = tx.send(outcome);
            }),
        },
    );

    rx.recv_timeout(TEST_BOUND)
        .expect("extract must report an outcome within the test bound")
        .expect("extract must succeed against a healthy container");

    // `ExtractionOutcomeCallback` is a `Box<dyn FnOnce(...) + Send>` --
    // the type system already forbids a second call; this only guards
    // against `run_extraction`/`submit` accidentally routing a second,
    // independent callback into the same channel.
    assert_eq!(*call_count.lock().unwrap(), 1);

    gateway.disconnect(session);
}
