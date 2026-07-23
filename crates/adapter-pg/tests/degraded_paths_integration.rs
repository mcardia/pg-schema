//! Task 15's Docker-backed integration family for `PgIntrospector::extract`'s
//! degraded paths (`specs/reverse-engineering/tasks.md:24`: "privilege
//! skips as warnings, single retry on transient errors, connection-loss
//! abort"). Spins up a disposable `postgres:17` container the same way
//! `extract_integration.rs`/`discover_schemas_integration.rs` already do
//! -- see those files' own docs for the full rationale (`testcontainers`,
//! the unmodified `fixtures/acme.sql`, never the developer's own
//! persistent `db` container).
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
//! - `transient_query_cancellation_is_retried_once_then_treated_as_connection_lost_when_exhausted`:
//!   spec.md's Degraded-path handling exception ("Transient errors on
//!   individual catalog queries: retried once before being treated as a
//!   skip or abort") -- `ALTER ROLE postgres SET statement_timeout =
//!   '1ms'` before opening the introspecting session reproduces
//!   `query_retry`'s own live-verified `57014 query_canceled` case (that
//!   module's own doc: 15/15 reliable against the real
//!   `CONSTRAINTS_QUERY`), proving the *observable*, port-level outcome
//!   of a transient error surviving its single retry: `extract` reports
//!   `IntrospectionFailure::ConnectionLost` (this crate's own chosen
//!   "abort" branch of spec's "skip or abort" exception -- `query_retry`'s
//!   own module doc has the reasoning), not a hang, not a panic, and
//!   never a spurious `Ok`.
//! - `privilege_denied_on_a_whole_catalog_table_aborts_rather_than_silently_omitting_data`:
//!   `introspection.rs`'s own module doc, "Degraded paths" -- the one
//!   privilege-denial mode this task found genuinely reachable in this
//!   crate's query set (a whole-relation `REVOKE SELECT ... FROM PUBLIC`
//!   on a `pg_catalog` table, never a single object) aborts cleanly via
//!   the same `ConnectionLost` path, rather than silently producing an
//!   incomplete model. This is the permanent regression anchor for that
//!   task's own live-verified finding.
//! - `extract_reports_connection_lost_when_the_backend_is_terminated_before_it_can_query`:
//!   spec.md's "a connection lost mid-import ... aborts with a clear
//!   message and no corrupt/half-populated model" -- against a *real*,
//!   then-severed `tokio-postgres` connection (`pg_terminate_backend`,
//!   which the target backend observes as `57P01 ADMIN_SHUTDOWN`, itself
//!   confirming that SQLSTATE's own non-transient classification live),
//!   not the purely hermetic `NotAPgSession` case
//!   `introspection.rs`'s own inline unit tests already cover.

#![cfg(feature = "postgres-integration-tests")]

use std::sync::mpsc;
use std::time::Duration;

use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
};
use pg_schema_core::model::ObjectName;
use pg_schema_core::ports::{DbGateway, DbSession, Secret};
use pg_schema_core::reverse_engineering::{
    ExtractionCallbacks, ExtractionOutcome, IntrospectionFailure,
};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// Generous bound for a real (if local) Docker container -- mirrors
/// `extract_integration.rs`'s own `TEST_BOUND`.
const TEST_BOUND: Duration = Duration::from_secs(60);

/// The unmodified fixture (AGENTS.md's `fixtures/` row).
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

fn definition(host: &str, port: u16, username: &str) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("degraded-paths-integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new(username).unwrap(),
        TlsMode::Disable,
    )
}

/// Drives one `open_session` call to completion -- mirrors
/// `extract_integration.rs`'s own helper of the same shape.
fn open_session(
    gateway: &TokioPostgresDbGateway,
    connection_definition: &ConnectionDefinition,
    credential: &str,
) -> Box<dyn DbSession> {
    let (tx, rx) = mpsc::channel();
    let _handle = gateway.open_session(
        connection_definition,
        Some(Secret::new(credential)),
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );

    rx.recv_timeout(TEST_BOUND)
        .expect("open_session must report an outcome within the test bound")
        .expect("the control setup below always uses a real, connectable role")
}

/// The same "control connection" idiom every sibling integration file in
/// this crate uses.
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

/// Drives one `extract` call to completion -- mirrors
/// `extract_integration.rs`'s own `run_extract`, minus the progress-event
/// capture this file's tests do not need.
fn run_extract(
    introspector: &PgIntrospector,
    session: &dyn DbSession,
    schemas: &[ObjectName],
) -> Result<ExtractionOutcome, IntrospectionFailure> {
    let (tx, rx) = mpsc::channel();

    let _handle = introspector.extract(
        session,
        schemas,
        ExtractionCallbacks {
            on_progress: Box::new(|_event| {}),
            on_warning: Box::new(|_warning| {}),
            on_complete: Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        },
    );

    rx.recv_timeout(TEST_BOUND)
        .expect("extract must report an outcome within the test bound")
}

#[test]
fn transient_query_cancellation_is_retried_once_then_treated_as_connection_lost_when_exhausted() {
    let (host, port, _container) = start_acme_container();
    let control = Control::connect(&host, port);
    // Applies to sessions opened *after* this commits (session-level GUC
    // defaults are read at connect time) -- `query_retry`'s own module
    // doc has the live-verified reliability of this exact technique
    // (15/15 runs) against this crate's own `CONSTRAINTS_QUERY`.
    control.batch_execute("ALTER ROLE postgres SET statement_timeout = '1ms';");

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(&gateway, &definition(&host, port, "postgres"), "postgres");

    let schemas = vec![
        schema("audit"),
        schema("hr"),
        schema("inventory"),
        schema("sales"),
    ];
    let outcome = run_extract(&introspector, session.as_ref(), &schemas);

    assert_eq!(
        outcome,
        Err(IntrospectionFailure::ConnectionLost),
        "a transient error that survives its single retry (every query keeps exceeding the \
         1ms statement_timeout) must abort the whole operation cleanly, never hang and never \
         report a spurious Ok"
    );

    gateway.disconnect(session);
}

#[test]
fn privilege_denied_on_a_whole_catalog_table_aborts_rather_than_silently_omitting_data() {
    let (host, port, _container) = start_acme_container();
    let control = Control::connect(&host, port);
    // This task's own live finding (`introspection.rs`'s own module doc,
    // "Degraded paths"): no `pg_get_*` deparser this crate calls performs
    // its own per-object privilege check, so the *only* reachable
    // privilege-denial mode is revoking a whole `pg_catalog` relation's
    // default `PUBLIC` `SELECT` grant -- which fails every row of every
    // query touching it at once, not a single object.
    control.batch_execute(
        "CREATE ROLE probe_priv_lockdown LOGIN PASSWORD 'probe-pw'; \
         GRANT USAGE ON SCHEMA sales TO probe_priv_lockdown; \
         REVOKE SELECT ON pg_catalog.pg_class FROM PUBLIC;",
    );

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(
        &gateway,
        &definition(&host, port, "probe_priv_lockdown"),
        "probe-pw",
    );

    let outcome = run_extract(&introspector, session.as_ref(), &[schema("sales")]);

    assert_eq!(
        outcome,
        Err(IntrospectionFailure::ConnectionLost),
        "a whole-relation privilege lockdown must abort the import (this crate's own \
         established whole-query-failure mapping), never silently produce a model missing \
         the objects that relation would have described"
    );

    gateway.disconnect(session);
}

#[test]
fn extract_reports_connection_lost_when_the_backend_is_terminated_before_it_can_query() {
    let (host, port, _container) = start_acme_container();
    let control = Control::connect(&host, port);

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(&gateway, &definition(&host, port, "postgres"), "postgres");

    // Severs the introspecting session's own real, live connection --
    // the target backend observes this as `57P01 ADMIN_SHUTDOWN`
    // ("terminating connection due to administrator command"), itself a
    // live confirmation of that SQLSTATE's own non-transient
    // classification (`query_retry`'s own module doc). `pid <>
    // pg_backend_pid()` is unambiguous here: this disposable container
    // carries exactly Control's own connection plus the one under test.
    control.batch_execute(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE pid <> pg_backend_pid() AND datname = 'postgres';",
    );

    let outcome = run_extract(&introspector, session.as_ref(), &[schema("hr")]);

    assert_eq!(
        outcome,
        Err(IntrospectionFailure::ConnectionLost),
        "a real, severed connection must be reported as ConnectionLost -- no hang, no panic, \
         and (by construction: on_complete's own Box<dyn FnOnce> contract, and run_extraction \
         never building an ExtractionOutcome before every phase succeeds) no partial outcome \
         ever delivered"
    );

    gateway.disconnect(session);
}
