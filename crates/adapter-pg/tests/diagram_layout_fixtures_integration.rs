//! diagram-layout task 14's own regression protection for the two new
//! reference-schema-suite fixtures it adds
//! (`specs/diagram-layout/tasks.md`: "fixtures/: reference-schema suite --
//! small (`acme.sql`, existing), medium, large (the ~200-table database
//! from the reverse-engineering generator), and RLS-heavy -- committed per
//! the fixtures conventions in AGENTS.md"). `fixtures/medium.sql` and
//! `fixtures/rls_heavy.sql` are hand-authored (see each file's own module
//! doc for the hand-author-vs-generator rationale per fixture), so unlike
//! `fixtures/large.sql` there is no `generate()`/`tests/drift.rs` pair to
//! guard against silent rot -- this file is that guard instead, applying
//! both fixtures to a real, disposable `postgres:17` container the same
//! way every sibling integration file in this crate already does
//! (`triggers_sequences_rls_integration.rs`'s own `Control`/`batch_execute`
//! idiom, reused verbatim below) and asserting the exact structural counts
//! each fixture's own module-doc coverage map claims. A future edit that
//! silently drops a table, a policy, a role, or breaks the documented FK
//! topology fails this test, not just a one-off manual `docker exec` check.
//!
//! Gated behind the `postgres-integration-tests` feature, same as every
//! sibling integration file:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## Why here, not a new `fixtures/` crate
//!
//! `fixtures/generator`'s own tests (`coverage.rs`, `determinism.rs`,
//! `drift.rs`) never touch a live database -- they assert against
//! `generate()`'s in-memory string output, which a hand-authored `.sql`
//! file has no equivalent of. Proving a fixture *applies cleanly to real
//! PostgreSQL* is exactly what this crate's own Docker-gated integration
//! family already does for `fixtures/acme.sql` and `fixtures/large.sql`
//! (`tables_and_types_integration.rs`, `performance_integration.rs`,
//! `triggers_sequences_rls_integration.rs`) -- this file is the same
//! pattern, one file over, for the two fixtures this task adds. It never
//! touches the developer's own persistent `db` container, only a
//! `testcontainers`-managed disposable one.

#![cfg(feature = "postgres-integration-tests")]

use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// The unmodified fixture (AGENTS.md's `fixtures/` row; diagram-layout
/// task 14).
const MEDIUM_FIXTURE: &str = include_str!("../../../fixtures/medium.sql");

/// The unmodified fixture (AGENTS.md's `fixtures/` row; diagram-layout
/// task 14).
const RLS_HEAVY_FIXTURE: &str = include_str!("../../../fixtures/rls_heavy.sql");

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

    /// Runs a single-row, single-column `bigint`-castable count query.
    fn count(&self, sql: &str) -> i64 {
        let row = self
            .runtime
            .block_on(self.client.query_one(sql, &[]))
            .expect("count query must succeed");
        row.get(0)
    }
}

fn start_container_with(fixture: &str) -> (Control, testcontainers::Container<Postgres>) {
    let container = Postgres::default()
        .with_tag("17")
        .start()
        .expect("start the disposable postgres container");
    let host = container.get_host().unwrap().to_string();
    let port = container.get_host_port_ipv4(5432).unwrap();
    let control = Control::connect(&host, port);
    control.batch_execute(fixture);
    (control, container)
}

// -- fixtures/medium.sql --
// Expected counts below are the file's own module-doc "Coverage map" and
// "Topology map", confirmed live via `docker exec` against the `db`
// container as part of this task's own verification before this test was
// written.

#[test]
fn medium_fixture_applies_cleanly_with_its_documented_schema_and_table_counts() {
    let (control, _container) = start_container_with(MEDIUM_FIXTURE);

    let schema_count = control.count(
        "SELECT count(*) FROM information_schema.schemata \
         WHERE schema_name IN ('people', 'tracker', 'billing')",
    );
    assert_eq!(schema_count, 3, "all three schemas must be present");

    let table_count = control.count(
        "SELECT count(*) FROM information_schema.tables \
         WHERE table_schema IN ('people', 'tracker', 'billing') AND table_type = 'BASE TABLE'",
    );
    assert_eq!(
        table_count, 22,
        "22 tables total (people: 5, tracker: 12, billing: 5) per the fixture's own coverage map"
    );

    let people_tables = control.count(
        "SELECT count(*) FROM information_schema.tables \
         WHERE table_schema = 'people' AND table_type = 'BASE TABLE'",
    );
    let tracker_tables = control.count(
        "SELECT count(*) FROM information_schema.tables \
         WHERE table_schema = 'tracker' AND table_type = 'BASE TABLE'",
    );
    let billing_tables = control.count(
        "SELECT count(*) FROM information_schema.tables \
         WHERE table_schema = 'billing' AND table_type = 'BASE TABLE'",
    );
    assert_eq!((people_tables, tracker_tables, billing_tables), (5, 12, 5));
}

#[test]
fn medium_fixture_carries_its_documented_fk_topology() {
    let (control, _container) = start_container_with(MEDIUM_FIXTURE);

    // Self-references: people.team.parent_team_id, tracker.issue.parent_issue_id.
    let self_referencing_fks = control
        .count("SELECT count(*) FROM pg_constraint WHERE contype = 'f' AND conrelid = confrelid");
    assert_eq!(
        self_referencing_fks, 2,
        "exactly the two documented self-references (team hierarchy, sub-issues)"
    );

    // tracker.issue's self-reference is already anchored by name via the
    // issue_incoming == 6 assertion below; people.team's is not otherwise
    // pinned by name, so anchor it explicitly here too, mirroring the
    // chain-link assertion's own name-anchoring style.
    let team_hierarchy_fk = control
        .count("SELECT count(*) FROM pg_constraint WHERE conname = 'team_parent_team_id_fkey'");
    assert_eq!(
        team_hierarchy_fk, 1,
        "the team-hierarchy self-reference (people.team.parent_team_id) by exact name"
    );

    // Cross-schema FKs: tracker/billing tables referencing people.*, per
    // the module doc's "Cross-schema references (many)" list.
    let cross_schema_fks = control.count(
        "SELECT count(*) FROM pg_constraint c \
         JOIN pg_class rel ON rel.oid = c.conrelid \
         JOIN pg_class frel ON frel.oid = c.confrelid \
         WHERE c.contype = 'f' AND rel.relnamespace <> frel.relnamespace",
    );
    assert_eq!(
        cross_schema_fks, 10,
        "the ten documented cross-schema references"
    );

    // Fan-out: tracker.project is referenced by 5 child tables (milestone,
    // label, project_member, issue, webhook).
    let project_children = control.count(
        "SELECT count(*) FROM pg_constraint c \
         JOIN pg_class p ON p.oid = c.confrelid \
         JOIN pg_namespace n ON n.oid = p.relnamespace \
         WHERE c.contype = 'f' AND p.relname = 'project' AND n.nspname = 'tracker'",
    );
    assert_eq!(project_children, 5, "project's five fan-out children");

    // Fan-in to tracker.issue: its 5 children (issue_label, issue_comment,
    // issue_event, attachment, issue_watcher) plus its own self-reference
    // (parent_issue_id), which also targets issue -- 6 total incoming FKs.
    let issue_incoming = control.count(
        "SELECT count(*) FROM pg_constraint c \
         JOIN pg_class p ON p.oid = c.confrelid \
         JOIN pg_namespace n ON n.oid = p.relnamespace \
         WHERE c.contype = 'f' AND p.relname = 'issue' AND n.nspname = 'tracker'",
    );
    assert_eq!(
        issue_incoming, 6,
        "issue's five fan-out children plus its own self-referencing parent_issue_id"
    );

    // Chain: workspace -> project -> issue -> issue_comment (4 tables / 3
    // links, named by PostgreSQL's own default <table>_<column>_fkey
    // convention).
    let chain_links = control.count(
        "SELECT count(*) FROM pg_constraint \
         WHERE conname IN ('project_workspace_id_fkey', 'issue_project_id_fkey', \
                            'issue_comment_issue_id_fkey')",
    );
    assert_eq!(
        chain_links, 3,
        "all three links of the documented chain (4 tables / 3 links)"
    );
}

// -- fixtures/rls_heavy.sql --
// Expected counts below are the file's own module-doc "RLS coverage map",
// confirmed live via `docker exec` against the `db` container as part of
// this task's own verification before this test was written.

#[test]
fn rls_heavy_fixture_applies_cleanly_with_its_documented_table_count() {
    let (control, _container) = start_container_with(RLS_HEAVY_FIXTURE);

    let table_count = control.count(
        "SELECT count(*) FROM information_schema.tables \
         WHERE table_schema = 'clinic' AND table_type = 'BASE TABLE'",
    );
    assert_eq!(table_count, 12, "the documented 12 clinic tables");
}

#[test]
fn rls_heavy_fixture_matches_its_documented_rls_density() {
    let (control, _container) = start_container_with(RLS_HEAVY_FIXTURE);

    let rls_enabled = control.count(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = 'clinic' AND c.relkind = 'r' AND c.relrowsecurity",
    );
    assert_eq!(
        rls_enabled, 10,
        "10 of the 12 tables carry RLS (tenant and staff deliberately do not)"
    );

    let force_enabled = control.count(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = 'clinic' AND c.relkind = 'r' AND c.relforcerowsecurity",
    );
    assert_eq!(
        force_enabled, 6,
        "6 of the 10 RLS-enabled tables also FORCE it"
    );

    let policy_count =
        control.count("SELECT count(*) FROM pg_policies WHERE schemaname = 'clinic'");
    assert_eq!(
        policy_count, 27,
        "the documented 27 CREATE POLICY statements"
    );

    let restrictive_count = control.count(
        "SELECT count(*) FROM pg_policy p \
         JOIN pg_class c ON c.oid = p.polrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = 'clinic' AND NOT p.polpermissive",
    );
    assert_eq!(
        restrictive_count, 3,
        "the documented 3 restrictive policies (patient, clinical_note, insurance_claim)"
    );

    let role_count = control.count("SELECT count(*) FROM pg_roles WHERE rolname LIKE 'clinic\\_%'");
    assert_eq!(role_count, 4, "the documented 4 distinct roles");
}
