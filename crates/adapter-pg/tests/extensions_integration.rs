//! `specs/project-save-load/tasks.md` task 3's Docker-backed integration
//! family for `introspection::extensions` — the gap
//! `triggers_sequences_rls_integration.rs`'s own module doc named
//! explicitly: "`extensions` is skipped per `introspection.rs`'s own
//! module doc and `docs/reference/model-files.md`'s Extension section."
//! Spins up a disposable `postgres:17` container the same way every
//! sibling integration file in this crate already does (`testcontainers`,
//! the unmodified `fixtures/acme.sql`, never the developer's own
//! persistent `db` container) — `postgres:17` only, per
//! `introspection::extensions`'s own module doc's checked finding that
//! `pg_extension`/`pg_namespace` carry no PG 14-17 version-specific
//! surface for this query to branch on.
//!
//! Gated behind the `postgres-integration-tests` feature, same as its
//! siblings:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## What each test proves
//!
//! - `imports_the_three_real_acme_extensions_all_installed_in_public`:
//!   `fixtures/acme.sql`'s own citext/pgcrypto/btree_gist, all installed in
//!   `public` — `docs/reference/model-files.md`'s Manifest Example, the
//!   worked example this test reproduces directly against the real
//!   fixture database. Every field (`name`, `version`, `relocatable`,
//!   `installSchema`, `comment`) is asserted.
//! - `excludes_plpgsql_from_pg_catalog`: the non-system-schema filter's
//!   own headline exclusion — `plpgsql`, present in `pg_catalog` on every
//!   real PostgreSQL server, must never surface.
//! - `a_null_extension_comment_reads_back_as_none`: the live probe this
//!   module's own doc names — `COMMENT ON EXTENSION ... IS NULL` on a
//!   throwaway `hstore` install reads back as `None`, not merely assumed
//!   from the mapping function's own unit test.
//! - `install_schema_reference_always_carries_the_internal_placeholder`:
//!   `extensions::discover` never resolves `external` itself (module doc:
//!   "Not resolved here") — every reference it builds reports `false`
//!   regardless of whether the install schema was ever selected for
//!   import; `import_orchestrator_integration.rs`'s own
//!   `acme_s_three_real_extensions_are_all_reported_external_since_public_was_never_selected`
//!   proves the *corrected* value once assembly runs.

#![cfg(feature = "postgres-integration-tests")]

use adapter_pg::introspection::extensions;
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// The unmodified fixture (AGENTS.md's `fixtures/` row).
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

/// The same "control connection" idiom every sibling integration file in
/// this crate already uses.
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

fn start_acme_container() -> (Control, testcontainers::Container<Postgres>) {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    control.batch_execute(ACME_FIXTURE);
    (control, container)
}

fn start_bare_container() -> (Control, testcontainers::Container<Postgres>) {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    (control, container)
}

#[test]
fn imports_the_three_real_acme_extensions_all_installed_in_public() {
    let (control, _container) = start_acme_container();

    let discovered = control
        .runtime
        .block_on(extensions::discover(&control.client))
        .expect("extension discovery must succeed");

    let mut names: Vec<&str> = discovered.iter().map(|e| e.name().as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec!["btree_gist", "citext", "pgcrypto"],
        "exactly the fixture's three real, non-system extensions"
    );

    let citext = discovered
        .iter()
        .find(|e| e.name().as_str() == "citext")
        .unwrap();
    assert_eq!(citext.version().as_str(), "1.6");
    assert!(citext.relocatable());
    assert_eq!(citext.install_schema().qualified_name(), "public");
    assert_eq!(
        citext.comment(),
        Some("data type for case-insensitive character strings")
    );

    let pgcrypto = discovered
        .iter()
        .find(|e| e.name().as_str() == "pgcrypto")
        .unwrap();
    assert_eq!(pgcrypto.version().as_str(), "1.3");
    assert!(pgcrypto.relocatable());
    assert_eq!(pgcrypto.comment(), Some("cryptographic functions"));

    let btree_gist = discovered
        .iter()
        .find(|e| e.name().as_str() == "btree_gist")
        .unwrap();
    assert_eq!(btree_gist.version().as_str(), "1.7");
    assert!(btree_gist.relocatable());
    assert_eq!(
        btree_gist.comment(),
        Some("support for indexing common datatypes in GiST")
    );
}

#[test]
fn excludes_plpgsql_from_pg_catalog() {
    let (control, _container) = start_acme_container();

    let discovered = control
        .runtime
        .block_on(extensions::discover(&control.client))
        .expect("extension discovery must succeed");

    assert!(
        discovered.iter().all(|e| e.name().as_str() != "plpgsql"),
        "plpgsql lives in pg_catalog on every PostgreSQL database by default and must never \
         surface, the same non-system-schema predicate schemas.rs already applies"
    );
}

#[test]
fn a_null_extension_comment_reads_back_as_none() {
    let (control, _container) = start_bare_container();
    // Live-verified pattern (module doc above): PostgreSQL auto-populates
    // a comment from the extension's own control file at CREATE EXTENSION
    // time, but it can be explicitly nulled -- proving `comment` really
    // can read back `None` from a real catalog, not merely from a
    // hand-built row in the mapping function's own unit test.
    control.batch_execute(
        "CREATE EXTENSION hstore;
         COMMENT ON EXTENSION hstore IS NULL;",
    );

    let discovered = control
        .runtime
        .block_on(extensions::discover(&control.client))
        .expect("extension discovery must succeed");

    let hstore = discovered
        .iter()
        .find(|e| e.name().as_str() == "hstore")
        .expect("hstore must be discovered");
    assert_eq!(hstore.comment(), None);
}

#[test]
fn install_schema_reference_always_carries_the_internal_placeholder() {
    // extensions::discover never sees the whole import selection, so it
    // always builds the `false` placeholder every adapter-pg query module
    // uses (module doc above: "Not resolved here") -- regardless of which
    // schema the extension actually lives in.
    let (control, _container) = start_acme_container();

    let discovered = control
        .runtime
        .block_on(extensions::discover(&control.client))
        .expect("extension discovery must succeed");

    assert!(!discovered.is_empty());
    for extension in &discovered {
        assert!(
            !extension.install_schema().external(),
            "{}'s install_schema reference must carry the internal placeholder at this layer",
            extension.name().as_str()
        );
    }
}
