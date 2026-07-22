//! Task 10's Docker-backed integration family for
//! `PgIntrospector::discover_schemas`
//! (specs/reverse-engineering/tasks.md:19: "schema discovery query
//! (non-system, privilege-aware) + Docker integration test"). Spins up a
//! disposable `postgres:17` container via `testcontainers` +
//! `testcontainers-modules` (docs/standards/TESTING.md's sanctioned tool
//! for a "containerized PostgreSQL" integration family; "Destructive/
//! integration tests run only against disposable containers spawned by
//! the harness -- never against a developer's own databases" --
//! `docs/development-environment.md`), the same precedent
//! `postgres_integration.rs`/`open_session_integration.rs` already
//! established -- never touching the developer's own persistent `db`
//! container. That container's own `acme` database (AGENTS.md's
//! `fixtures/` row) was instead used read-only, via `docker exec`, only
//! to *probe* live `pg_catalog` behavior while designing
//! `introspection::schemas`'s own query (that module's own doc records
//! what was confirmed); this file applies the exact same, unmodified
//! `fixtures/acme.sql` script fresh to its own disposable container,
//! never the developer's copy, per the fixtures convention ("never edit
//! a live copy in place, edit the fixture").
//!
//! Gated behind the `postgres-integration-tests` feature, same as its
//! sibling integration files:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## Why `postgres:17` only, not the full 14-17 matrix
//!
//! `introspection::schemas`'s own module doc: `pg_namespace` and
//! `has_schema_privilege` are stable across every ADR-008-supported
//! major, so this query has no version-dependent behavior for a matrix
//! to exercise -- task 16 ("PG 14/15/16/17 matrix equivalence test") owns
//! proving *that claim itself* holds across every entity kind once every
//! kind has landed. 17 is the newest supported major and the same
//! default this crate's other single-version tests already use
//! (`open_session_integration.rs`'s own `disconnect_closes_the_server_side_connection`,
//! for one).
//!
//! ## What each test proves
//!
//! - `lists_every_non_system_schema_as_a_privileged_role`: criterion 1
//!   (schema discovery) end to end against the PRD's own reference
//!   database -- the connected role (`postgres`, the container's
//!   superuser) sees exactly the `acme` fixture's four fixture schemas
//!   plus `public`, in `nspname` order, with `pg_catalog`,
//!   `information_schema`, and `pg_toast` excluded -- confirming the
//!   query's non-system predicate against real catalog rows, not just
//!   the live probe this module's sibling doc recorded.
//! - `excludes_a_schema_the_connected_role_lacks_usage_privilege_on`:
//!   this task's own "privilege-aware" requirement -- a login role
//!   granted `USAGE` on every fixture schema except one sees every
//!   granted schema and excludes exactly the ungranted one. Confirmed
//!   live, against this exact container image, that an ordinary
//!   `CREATE SCHEMA`'d schema carries **no** default `PUBLIC USAGE`
//!   grant at all -- unlike the special, built-in `public` schema
//!   (inherited from `template1`, and the reason it alone still appears
//!   for a role granted nothing) -- so this test grants `USAGE`
//!   explicitly on the schemas it expects visible rather than relying on
//!   (or revoking) a default that does not exist for `sales`/
//!   `inventory`/`hr`/`audit`.
//! - `returns_an_empty_list_rather_than_an_error_when_no_schema_is_usable`:
//!   spec.md's "Zero visible schemas (insufficient privileges)"
//!   exception, at this port's own level (`Introspector::discover_schemas`'s
//!   own doc: "An empty `Ok` list is itself the ... exception").
//! - `skips_a_schema_whose_name_is_blank_once_trimmed_without_panicking`:
//!   cascade findings F1/F4 -- a quoted, whitespace-only schema name
//!   (`CREATE SCHEMA "   ";`) is valid PostgreSQL, is not excluded by
//!   `DISCOVER_SCHEMAS_QUERY`'s own predicates, and is returned as an
//!   ordinary row to the superuser role this test connects as. Proves the
//!   real query-plus-row-mapping pipeline, against a genuine PostgreSQL
//!   server, no longer panics on that row and instead excludes exactly
//!   that one schema while every well-formed schema is still returned
//!   normally (`introspection::schemas`'s own module doc has the full
//!   derivation of this behavior).

#![cfg(feature = "postgres-integration-tests")]

use std::sync::mpsc;
use std::time::Duration;

use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
};
use pg_schema_core::ports::{DbGateway, DbSession, Secret};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// Generous bound for a real (if local) Docker container -- mirrors
/// `postgres_integration.rs`'s/`open_session_integration.rs`'s own
/// `TEST_BOUND`.
const TEST_BOUND: Duration = Duration::from_secs(60);

/// The unmodified fixture (AGENTS.md's `fixtures/` row): schema-only,
/// designed to "apply to an empty database" -- read once at compile time
/// so this file always exercises exactly the committed fixture, never a
/// runtime-resolved path.
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

fn definition(host: &str, port: u16, username: &str) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new("discover-schemas-integration-test").unwrap(),
        Host::new(host).unwrap(),
        Port::new(port).unwrap(),
        DatabaseName::new("postgres").unwrap(),
        Username::new(username).unwrap(),
        TlsMode::Disable,
    )
}

/// Drives one `open_session` call to completion -- mirrors
/// `open_session_integration.rs`'s own helper of the same shape.
fn open_session(
    gateway: &TokioPostgresDbGateway,
    connection_definition: &ConnectionDefinition,
    credential: Secret,
) -> Box<dyn DbSession> {
    let (tx, rx) = mpsc::channel();
    let _handle = gateway.open_session(
        connection_definition,
        Some(credential),
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );

    rx.recv_timeout(TEST_BOUND)
        .expect("open_session must report an outcome within the test bound")
        .expect("the control setup below always uses a real, connectable role")
}

/// Drives one `discover_schemas` call to completion, mapping a successful
/// outcome down to plain schema-name strings for easy assertion.
fn discover_schemas(
    introspector: &PgIntrospector,
    session: &dyn DbSession,
) -> Result<Vec<String>, IntrospectionFailure> {
    let (tx, rx) = mpsc::channel();
    let _handle = introspector.discover_schemas(
        session,
        Box::new(move |outcome| {
            let _ = tx.send(outcome);
        }),
    );

    rx.recv_timeout(TEST_BOUND)
        .expect("discover_schemas must report an outcome within the test bound")
        .map(|names| names.iter().map(|name| name.as_str().to_string()).collect())
}

/// A small, throwaway tokio runtime plus a raw `tokio_postgres::Client`
/// connected directly (not through the port under test) -- used only to
/// apply the fixture and to script the privilege scenarios below, the
/// same "control connection" idiom `open_session_integration.rs`'s own
/// `Control` uses for a different purpose.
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

    /// Runs `sql` as a single batch -- used both to apply the fixture
    /// (which is itself a multi-statement, `BEGIN`/`COMMIT`-wrapped
    /// script) and to script each test's own privilege setup.
    fn batch_execute(&self, sql: &str) {
        self.runtime
            .block_on(self.client.batch_execute(sql))
            .expect("apply setup SQL over the control connection");
    }
}

#[test]
fn lists_every_non_system_schema_as_a_privileged_role() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    control.batch_execute(ACME_FIXTURE);

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(
        &gateway,
        &definition(&host, port, "postgres"),
        Secret::new("postgres"),
    );

    let schemas = discover_schemas(&introspector, session.as_ref())
        .expect("a superuser role must see every non-system schema");

    assert_eq!(
        schemas,
        vec!["audit", "hr", "inventory", "public", "sales"],
        "must list exactly the acme fixture's four schemas plus public, alphabetically, with \
         pg_catalog/information_schema/pg_toast excluded"
    );

    gateway.disconnect(session);
}

#[test]
fn excludes_a_schema_the_connected_role_lacks_usage_privilege_on() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    control.batch_execute(ACME_FIXTURE);
    // A plain `CREATE SCHEMA` grants no `USAGE` to `PUBLIC` by default
    // (confirmed live; this module's own doc has the finding) -- so
    // `probe_restricted` is granted `USAGE` explicitly on every fixture
    // schema except `hr`, and `public` needs no explicit grant at all
    // (it alone keeps its own default `PUBLIC USAGE`, inherited from
    // `template1`).
    control.batch_execute(
        "CREATE ROLE probe_restricted LOGIN PASSWORD 'probe-pw'; \
         GRANT USAGE ON SCHEMA sales, inventory, audit TO probe_restricted;",
    );

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(
        &gateway,
        &definition(&host, port, "probe_restricted"),
        Secret::new("probe-pw"),
    );

    let schemas = discover_schemas(&introspector, session.as_ref())
        .expect("a role with USAGE on the remaining schemas must still see them");

    assert_eq!(
        schemas,
        vec!["audit", "inventory", "public", "sales"],
        "hr must be excluded (never granted), while every explicitly granted schema plus the \
         always-usable public schema remain visible"
    );

    gateway.disconnect(session);
}

#[test]
fn returns_an_empty_list_rather_than_an_error_when_no_schema_is_usable() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    control.batch_execute(ACME_FIXTURE);
    // `probe_none` gets no grant on any fixture schema (a fresh
    // `CREATE SCHEMA` already carries no default `PUBLIC USAGE` --
    // `excludes_a_schema_the_connected_role_lacks_usage_privilege_on`'s
    // own doc comment has the confirmed finding); `public` is the one
    // schema that needs an explicit `REVOKE`, since it alone keeps a
    // default `PUBLIC USAGE` grant.
    control.batch_execute(
        "REVOKE USAGE ON SCHEMA public FROM PUBLIC; \
         CREATE ROLE probe_none LOGIN PASSWORD 'probe-pw';",
    );

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(
        &gateway,
        &definition(&host, port, "probe_none"),
        Secret::new("probe-pw"),
    );

    let schemas = discover_schemas(&introspector, session.as_ref());

    assert_eq!(
        schemas,
        Ok(Vec::<String>::new()),
        "zero visible schemas must surface as an empty Ok list, per spec.md's own exception -- \
         never ConnectionFailure/IntrospectionFailure"
    );

    gateway.disconnect(session);
}

#[test]
fn skips_a_schema_whose_name_is_blank_once_trimmed_without_panicking() {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    control.batch_execute(ACME_FIXTURE);
    // A quoted, whitespace-only identifier -- standard, valid PostgreSQL
    // (`introspection::schemas`'s own module doc has the live-confirmed
    // finding), not excluded by any of `DISCOVER_SCHEMAS_QUERY`'s own
    // predicates, and visible to `postgres` (the connecting superuser)
    // via `has_schema_privilege`'s own superuser bypass.
    control.batch_execute("CREATE SCHEMA \"   \";");

    let gateway = TokioPostgresDbGateway::new().unwrap();
    let introspector = PgIntrospector::new().unwrap();
    let session = open_session(
        &gateway,
        &definition(&host, port, "postgres"),
        Secret::new("postgres"),
    );

    let schemas = discover_schemas(&introspector, session.as_ref()).expect(
        "the pathological schema must be skipped, not turned into a whole-operation \
                 failure -- the call must not panic and must not hang",
    );

    assert_eq!(
        schemas,
        vec!["audit", "hr", "inventory", "public", "sales"],
        "the blank-once-trimmed schema must be excluded from the returned list while every \
         well-formed schema is still returned normally"
    );

    gateway.disconnect(session);
}
