//! Task 14's Docker-backed integration family for
//! `introspection::{triggers, rls_policies, sequences}`
//! (specs/reverse-engineering/tasks.md:23: "triggers, sequences,
//! extensions, RLS-policies introspection + integration tests" --
//! `extensions` was skipped per `introspection.rs`'s own module doc and
//! `docs/reference/model-files.md`'s Extension section, the same
//! documentation-inconsistency handling task 4's own commit already
//! applied; `specs/project-save-load/tasks.md` task 3 later closes that
//! gap in its own dedicated `extensions_integration.rs`, not here, since
//! it is a database-scoped concern this file's own per-schema entity
//! kinds do not share). Spins up a disposable `postgres:17` container the same way
//! `constraints_and_indexes_integration.rs`/`views_and_routines_integration.rs`
//! already do -- see those files' own docs for the full rationale
//! (`testcontainers`, the unmodified `fixtures/acme.sql`, never the
//! developer's own persistent `db` container). `postgres:17` only, not
//! the full 14-17 matrix -- task 16 owns proving PG 14-17 equivalence
//! across every entity kind once every kind has landed.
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
//! - `imports_the_three_real_triggers_in_acme_excluding_internal_fk_triggers`:
//!   `triggers.rs`'s own headline finding -- `fixtures/acme.sql` carries
//!   55 `pg_trigger` rows across its non-system schemas, 52 of them
//!   PostgreSQL's own internal FK-enforcement machinery
//!   (`RI_ConstraintTrigger_*`, `tgisinternal = true`); only the 3 real
//!   ones may ever surface as `Trigger`s.
//! - `customers_audit_trigger_decodes_its_bitmask_in_ascending_order`,
//!   `stock_audit_and_customers_touch_updated_round_trip_their_own_shapes`:
//!   criterion 2 for triggers against the fixture's own three real rows.
//! - `a_constraint_trigger_a_when_clause_and_column_specific_triggers_round_trip`,
//!   `an_instead_of_view_trigger_and_a_disabled_trigger_round_trip`: the
//!   catalog-fidelity gaps `fixtures/acme.sql` does not itself exercise
//!   (`triggers.rs`'s own module doc's live probe), against a throwaway
//!   probe schema -- mirrors `constraints_and_indexes_integration.rs`'s
//!   own precedent for a gap the fixture does not carry, never touching
//!   the fixture file itself.
//! - `imports_all_four_acme_rls_policies`: criterion 2 for RLS policies --
//!   every `polcmd` code (`SELECT`/`UPDATE`/`ALL`) the fixture itself
//!   exercises, permissive and restrictive, explicit roles.
//! - `a_public_policy_and_every_remaining_polcmd_code_round_trip`: the
//!   `INSERT`/`DELETE`/`PUBLIC`-role gaps the fixture does not itself
//!   exercise, against a throwaway probe.
//! - `imports_the_standalone_invoice_number_sequence_and_excludes_every_identity_backed_one`:
//!   `sequences.rs`'s own headline finding -- all seven of the fixture's
//!   own identity-backed sequences are excluded; only
//!   `sales.invoice_number_seq` (no `pg_depend` row at all) surfaces.
//! - `a_serial_backed_sequence_carries_its_owned_by_reference_and_an_identity_backed_one_does_not`:
//!   the live `deptype` distinction (`'a'` vs `'i'`) this task's own
//!   brief asked to be confirmed live, against a throwaway probe with one
//!   identity column and one `SERIAL` column side by side.

#![cfg(feature = "postgres-integration-tests")]

use adapter_pg::introspection::version::CatalogVersion;
use adapter_pg::introspection::{
    constraints_and_indexes, rls_policies, sequences, tables, triggers,
};
use pg_schema_core::model::{
    ObjectName, PolicyCommand, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming,
};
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

fn schema(name: &str) -> ObjectName {
    ObjectName::new(name).unwrap()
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

/// Runs the real `tables::discover` -> `constraints_and_indexes::discover`
/// -> `triggers::discover` -> `rls_policies::discover` chain
/// (`introspection.rs`'s own `run_extraction`'s "Tables" phase, mirrored
/// here without going through `PgIntrospector::extract` itself, the same
/// "raw `Client`" idiom every sibling integration file in this crate
/// uses).
fn discover_tables(control: &Control, schemas: &[ObjectName]) -> Vec<(ObjectName, Table)> {
    let tables = control
        .runtime
        .block_on(tables::discover(&control.client, schemas))
        .expect("table discovery must succeed");
    let tables = control
        .runtime
        .block_on(constraints_and_indexes::discover(
            &control.client,
            schemas,
            CatalogVersion::V17,
            tables,
        ))
        .expect("constraint/index discovery must succeed");
    let tables = control
        .runtime
        .block_on(triggers::discover(&control.client, schemas, tables))
        .expect("trigger discovery must succeed");
    control
        .runtime
        .block_on(rls_policies::discover(&control.client, schemas, tables))
        .expect("RLS policy discovery must succeed")
}

fn find_table<'a>(tables: &'a [(ObjectName, Table)], name: &str) -> &'a Table {
    tables
        .iter()
        .find(|(_, table)| table.name().as_str() == name)
        .map(|(_, table)| table)
        .unwrap_or_else(|| panic!("table {name} was not found"))
}

fn find_trigger<'a>(table: &'a Table, name: &str) -> &'a Trigger {
    table
        .triggers()
        .iter()
        .find(|t| t.name().as_str() == name)
        .unwrap_or_else(|| panic!("trigger {name} was not found"))
}

// -- Triggers --

#[test]
fn imports_the_three_real_triggers_in_acme_excluding_internal_fk_triggers() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("hr"), schema("inventory"), schema("sales")];
    let tables = discover_tables(&control, &schemas);

    let total_triggers: usize = tables.iter().map(|(_, t)| t.triggers().len()).sum();
    assert_eq!(
        total_triggers, 3,
        "exactly the 3 real triggers must surface, none of the 52 internal \
         RI_ConstraintTrigger_* rows (module doc above)"
    );

    let stock = find_table(&tables, "stock");
    assert_eq!(stock.triggers().len(), 1);
    assert_eq!(stock.triggers()[0].name().as_str(), "stock_audit");

    let customers = find_table(&tables, "customers");
    let mut customer_trigger_names: Vec<&str> = customers
        .triggers()
        .iter()
        .map(|t| t.name().as_str())
        .collect();
    customer_trigger_names.sort_unstable();
    assert_eq!(
        customer_trigger_names,
        vec!["customers_audit", "customers_touch_updated"]
    );
}

#[test]
fn customers_audit_trigger_decodes_its_bitmask_in_ascending_order() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("sales")]);
    let customers = find_table(&tables, "customers");
    let trigger = find_trigger(customers, "customers_audit");

    assert_eq!(trigger.timing(), TriggerTiming::After);
    assert_eq!(trigger.level(), TriggerLevel::Row);
    // Declared "INSERT OR UPDATE OR DELETE"; PostgreSQL's own deparser
    // (and this module's own bitmask decode) reorders to ascending-bit
    // order -- confirmed live, triggers.rs's own module doc.
    assert_eq!(
        trigger.events(),
        &[
            TriggerEvent::Insert,
            TriggerEvent::Delete,
            TriggerEvent::Update
        ]
    );
    assert_eq!(trigger.function().qualified_name(), "audit.log_change");
    assert!(!trigger.function().external());
    assert!(trigger.enabled());
    assert!(!trigger.is_constraint_trigger());
}

#[test]
fn stock_audit_and_customers_touch_updated_round_trip_their_own_shapes() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("inventory"), schema("sales")]);

    let stock_audit = find_trigger(find_table(&tables, "stock"), "stock_audit");
    assert_eq!(stock_audit.timing(), TriggerTiming::After);
    assert_eq!(stock_audit.events(), &[TriggerEvent::Update]);
    assert_eq!(stock_audit.level(), TriggerLevel::Row);

    let touch_updated = find_trigger(find_table(&tables, "customers"), "customers_touch_updated");
    assert_eq!(touch_updated.timing(), TriggerTiming::Before);
    assert_eq!(touch_updated.events(), &[TriggerEvent::Update]);
    assert_eq!(
        touch_updated.function().qualified_name(),
        "sales.touch_updated_at"
    );
}

#[test]
fn a_constraint_trigger_a_when_clause_and_column_specific_triggers_round_trip() {
    let (control, _container) = start_bare_container();
    control.batch_execute(
        "CREATE SCHEMA probe;
         CREATE TABLE probe.t1 (id int primary key, name text, val int);
         CREATE TABLE probe.t2 (id int primary key);
         CREATE FUNCTION probe.audit_fn() RETURNS trigger AS $$ BEGIN RETURN NEW; END; $$ \
           LANGUAGE plpgsql;
         CREATE TRIGGER trg_update_of AFTER UPDATE OF name, val ON probe.t1 \
           FOR EACH ROW WHEN (NEW.val IS DISTINCT FROM OLD.val) \
           EXECUTE FUNCTION probe.audit_fn('arg_one', 'arg two');
         COMMENT ON TRIGGER trg_update_of ON probe.t1 IS 'Audit trail';
         CREATE CONSTRAINT TRIGGER trg_constraint AFTER INSERT ON probe.t2 \
           DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION probe.audit_fn();",
    );

    let tables = discover_tables(&control, &[schema("probe")]);

    let update_of = find_trigger(find_table(&tables, "t1"), "trg_update_of");
    assert_eq!(
        update_of.columns(),
        Some(&["name".to_string(), "val".to_string()][..])
    );
    assert_eq!(
        update_of.when_expression(),
        Some("new.val IS DISTINCT FROM old.val")
    );
    assert_eq!(
        update_of.arguments(),
        &["arg_one".to_string(), "arg two".to_string()]
    );
    assert_eq!(update_of.comment(), Some("Audit trail"));
    assert!(!update_of.is_constraint_trigger());

    let constraint_trigger = find_trigger(find_table(&tables, "t2"), "trg_constraint");
    assert!(constraint_trigger.is_constraint_trigger());
    assert!(constraint_trigger.deferrable());
    assert!(constraint_trigger.initially_deferred());
}

#[test]
fn an_instead_of_view_trigger_and_a_disabled_trigger_round_trip() {
    let (control, _container) = start_bare_container();
    control.batch_execute(
        "CREATE SCHEMA probe;
         CREATE TABLE probe.t1 (id int primary key);
         CREATE VIEW probe.v1 AS SELECT * FROM probe.t1;
         CREATE FUNCTION probe.iof_fn() RETURNS trigger AS $$ BEGIN RETURN NEW; END; $$ \
           LANGUAGE plpgsql;
         CREATE FUNCTION probe.audit_fn() RETURNS trigger AS $$ BEGIN RETURN NEW; END; $$ \
           LANGUAGE plpgsql;
         CREATE TRIGGER trg_iof INSTEAD OF INSERT ON probe.v1 \
           FOR EACH ROW EXECUTE FUNCTION probe.iof_fn();
         CREATE TRIGGER trg_disabled AFTER INSERT ON probe.t1 \
           FOR EACH ROW EXECUTE FUNCTION probe.audit_fn();
         ALTER TABLE probe.t1 DISABLE TRIGGER trg_disabled;
         CREATE TRIGGER trg_stmt AFTER TRUNCATE ON probe.t1 \
           FOR EACH STATEMENT EXECUTE FUNCTION probe.audit_fn();",
    );

    // INSTEAD OF triggers attach to views: `tables::discover` (and
    // therefore this whole chain) only ever reads `relkind IN ('r',
    // 'p')`, so trg_iof itself does not surface via this pipeline --
    // proven absent, not present, since `probe.v1` is never a `Table`.
    let tables = discover_tables(&control, &[schema("probe")]);
    assert!(
        !tables.iter().any(|(_, t)| t.name().as_str() == "v1"),
        "a view must never surface as a Table"
    );

    let t1 = find_table(&tables, "t1");
    let disabled = find_trigger(t1, "trg_disabled");
    assert!(!disabled.enabled());

    let stmt = find_trigger(t1, "trg_stmt");
    assert_eq!(stmt.level(), TriggerLevel::Statement);
    assert_eq!(stmt.events(), &[TriggerEvent::Truncate]);
}

// -- RLS policies --

#[test]
fn imports_all_four_acme_rls_policies() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("sales")]);
    let customers = find_table(&tables, "customers");
    let orders = find_table(&tables, "orders");

    assert_eq!(customers.rls_policies().len(), 3);
    assert_eq!(orders.rls_policies().len(), 1);

    let sales_read = customers
        .rls_policies()
        .iter()
        .find(|p| p.name().as_str() == "customers_sales_read")
        .expect("customers_sales_read must be present");
    assert!(sales_read.permissive());
    assert_eq!(sales_read.command(), PolicyCommand::Select);
    assert_eq!(sales_read.roles(), &["acme_sales".to_string()]);
    assert_eq!(
        // pg_get_expr(polqual, polrelid) parenthesizes this one --
        // confirmed live; RlsPolicy::using_expression passes the
        // deparser's own raw output through unmodified, the same
        // convention Constraint's own CHECK expression() field follows.
        sales_read.using_expression(),
        Some("(account_manager IS NOT NULL)")
    );

    let credit_guard = customers
        .rls_policies()
        .iter()
        .find(|p| p.name().as_str() == "customers_credit_guard")
        .expect("customers_credit_guard must be present");
    assert!(!credit_guard.permissive());
    assert_eq!(credit_guard.command(), PolicyCommand::Update);

    let admin_all = customers
        .rls_policies()
        .iter()
        .find(|p| p.name().as_str() == "customers_admin_all")
        .expect("customers_admin_all must be present");
    assert_eq!(admin_all.command(), PolicyCommand::All);
    assert_eq!(admin_all.using_expression(), Some("true"));
    assert_eq!(admin_all.with_check_expression(), Some("true"));

    assert_eq!(
        orders.rls_policies()[0].name().as_str(),
        "orders_sales_read"
    );
}

#[test]
fn a_public_policy_and_every_remaining_polcmd_code_round_trip() {
    let (control, _container) = start_bare_container();
    control.batch_execute(
        "CREATE SCHEMA probe;
         CREATE TABLE probe.t1 (id int primary key, name text);
         ALTER TABLE probe.t1 ENABLE ROW LEVEL SECURITY;
         CREATE POLICY pol_insert ON probe.t1 FOR INSERT WITH CHECK (true);
         CREATE POLICY pol_delete ON probe.t1 FOR DELETE USING (true);
         CREATE POLICY pol_public ON probe.t1 FOR SELECT USING (true);",
    );

    let tables = discover_tables(&control, &[schema("probe")]);
    let t1 = find_table(&tables, "t1");
    assert_eq!(t1.rls_policies().len(), 3);
    assert!(t1.row_security().enabled());

    let insert_policy = t1
        .rls_policies()
        .iter()
        .find(|p| p.name().as_str() == "pol_insert")
        .unwrap();
    assert_eq!(insert_policy.command(), PolicyCommand::Insert);
    assert_eq!(insert_policy.with_check_expression(), Some("true"));

    let delete_policy = t1
        .rls_policies()
        .iter()
        .find(|p| p.name().as_str() == "pol_delete")
        .unwrap();
    assert_eq!(delete_policy.command(), PolicyCommand::Delete);

    let public_policy = t1
        .rls_policies()
        .iter()
        .find(|p| p.name().as_str() == "pol_public")
        .unwrap();
    assert!(
        public_policy.roles().is_empty(),
        "omitting TO means PUBLIC -- polroles = {{0}}, no pg_roles row to resolve"
    );
}

// -- Sequences --

#[test]
fn imports_the_standalone_invoice_number_sequence_and_excludes_every_identity_backed_one() {
    let (control, _container) = start_acme_container();
    let schemas = vec![
        schema("audit"),
        schema("hr"),
        schema("inventory"),
        schema("sales"),
    ];

    let discovered = control
        .runtime
        .block_on(sequences::discover(&control.client, &schemas))
        .expect("sequence discovery must succeed");

    let names: Vec<&str> = discovered.iter().map(|(_, s)| s.name().as_str()).collect();
    assert_eq!(
        names,
        vec!["invoice_number_seq"],
        "every identity-backed sequence (deptype = 'i') must be excluded; only the \
         standalone sales.invoice_number_seq (no pg_depend row at all) may surface"
    );

    let (owning_schema, sequence) = &discovered[0];
    assert_eq!(owning_schema.as_str(), "sales");
    assert_eq!(sequence.data_type().as_str(), "bigint");
    assert_eq!(sequence.start_value(), 10_000);
    assert_eq!(sequence.cache_size(), 20);
    assert_eq!(sequence.owned_by(), None);
}

#[test]
fn a_serial_backed_sequence_carries_its_owned_by_reference_and_an_identity_backed_one_does_not() {
    let (control, _container) = start_bare_container();
    control.batch_execute(
        "CREATE SCHEMA probe;
         CREATE TABLE probe.t_ident (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY);
         CREATE TABLE probe.t_serial (id serial PRIMARY KEY);
         CREATE SEQUENCE probe.standalone_seq;",
    );

    let discovered = control
        .runtime
        .block_on(sequences::discover(&control.client, &[schema("probe")]))
        .expect("sequence discovery must succeed");

    let mut names: Vec<&str> = discovered.iter().map(|(_, s)| s.name().as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec!["standalone_seq", "t_serial_id_seq"],
        "t_ident_id_seq (deptype = 'i') must be excluded"
    );

    let serial_seq = discovered
        .iter()
        .find(|(_, s)| s.name().as_str() == "t_serial_id_seq")
        .unwrap();
    assert_eq!(
        serial_seq.1.owned_by().map(|r| r.qualified_name()),
        Some("probe.t_serial.id")
    );

    let standalone_seq = discovered
        .iter()
        .find(|(_, s)| s.name().as_str() == "standalone_seq")
        .unwrap();
    assert_eq!(standalone_seq.1.owned_by(), None);
}
