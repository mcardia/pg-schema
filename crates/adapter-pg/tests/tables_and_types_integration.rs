//! Task 11's Docker-backed integration family for
//! `introspection::{tables, enum_types, domain_types, composite_types}`
//! (specs/reverse-engineering/tasks.md:20: "tables/columns/types
//! introspection + integration tests vs the reference database"). Spins
//! up a disposable `postgres:17` container the same way
//! `discover_schemas_integration.rs` already does -- see that file's own
//! doc for the full rationale (`testcontainers`, the unmodified
//! `fixtures/acme.sql`, never the developer's own persistent `db`
//! container).
//!
//! ## A raw `Client`, not `PgIntrospector`
//!
//! None of the four query modules this task adds is wired into any
//! `PgIntrospector` method yet -- `introspection`'s own module doc
//! explains why (`extract` itself does not exist as any callable method,
//! inherent or trait, until the task that lands its last remaining
//! phase's own queries). Each module's own `pub async fn discover` takes
//! a plain `&tokio_postgres::Client`, exactly the level this task's own
//! deliverable operates at, so this file drives them directly over the
//! same kind of throwaway, directly-connected client
//! `discover_schemas_integration.rs`'s own `Control` helper already uses
//! for fixture setup -- no `TokioPostgresDbGateway`/`DbSession` plumbing
//! is needed to exercise a query module that does not yet sit behind
//! either.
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
//! - `imports_every_table_and_column_in_the_sales_schema`: criterion 2
//!   (100% entity coverage) for tables and columns, end to end against
//!   the PRD's own reference database -- every `sales` table (partitions
//!   included), `sales.customers`'s own row-security flags, its columns
//!   in `attnum` order, and the domain-qualified data type of its
//!   `email` column (`sales.email_address`).
//! - `imports_the_orders_identity_column_and_the_generated_employees_column`:
//!   an identity column (`sales.orders.order_id`, its
//!   `IdentityGeneration::Always` mode plus its backing sequence's own
//!   data type and max value) and the generated column
//!   (`hr.employees.full_name`, its comment, and that `not_null` reads
//!   `false` for it).
//! - `imports_a_partitioned_parent_and_its_partitions_including_the_default`:
//!   the partitioning half of criterion 2 -- `sales.orders`'s own
//!   `RANGE (order_date)` key, and all three of its partitions, including
//!   the `DEFAULT` one, with correct parent/bound/`isDefaultPartition`.
//! - `a_not_null_domain_propagates_onto_a_column_using_it`: the live
//!   finding `tables.rs`'s own module doc records (a domain-typed
//!   column's own `attnotnull` is `false` even when the domain itself is
//!   `NOT NULL`) -- proved against a throwaway domain/table this test
//!   creates in the same disposable container, since `fixtures/acme.sql`
//!   itself has no `NOT NULL` domain to exercise this with.
//! - `a_nested_domains_not_null_does_not_propagate_onto_a_column_using_the_outer_domain`:
//!   the documented, narrow gap the same finding leaves open -- a
//!   `NOT NULL` declared two domain levels down a chain is not reflected
//!   onto the column using the outer domain, pinning today's
//!   known-imperfect behavior as a regression guard, not a fix
//!   (`tables.rs`'s own module doc).
//! - `an_identity_columns_backing_sequence_carries_every_non_default_option`:
//!   the same live-verified finding `tables.rs`'s own doc records for a
//!   fully non-default identity sequence, round-tripped through the real
//!   query pipeline rather than only a hermetic unit test.
//! - `imports_every_enum_type`, `imports_every_domain_type_with_its_checks`:
//!   criterion 2 for the two simpler standalone type kinds, against the
//!   fixture's own `hr.employee_role`/`sales.order_status` and
//!   `sales.email_address`/`inventory.positive_money`.
//! - `imports_a_composite_type_without_picking_up_table_or_view_row_types`:
//!   the regression test for the cascade-worthy defect this task's own
//!   module doc records catching before it ever shipped (an early draft
//!   of the composite-attributes query lacked the `relkind = 'c'` join
//!   and picked up 56 rows spanning every table/view's own implicit row
//!   type, not just `sales.address`'s 5 genuine attributes).

#![cfg(feature = "postgres-integration-tests")]

use adapter_pg::introspection::{composite_types, domain_types, enum_types, tables};
use pg_schema_core::model::{IdentityGeneration, ObjectName, PartitionStrategy};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// The unmodified fixture (AGENTS.md's `fixtures/` row).
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

/// A throwaway tokio runtime plus a raw `tokio_postgres::Client`,
/// connected directly -- the same "control connection" idiom
/// `discover_schemas_integration.rs`'s own `Control` uses, reused here as
/// this file's *only* connection (module docs above: no
/// `TokioPostgresDbGateway`/`DbSession` needed at this task's own level).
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
    // Empty search_path from here on, mirroring `gateway::config::build`'s
    // own production posture (ADR-008): the fixture itself still loads
    // under the connection's default search_path (`CREATE EXTENSION
    // citext` above has no `SCHEMA` clause and needs one to resolve), but
    // every `discover()` call below -- and every test's own supplementary
    // `batch_execute`, always schema-qualified -- runs the way production
    // introspection actually connects, so `format_type()` schema-qualifies
    // a non-built-in type here exactly as it will against a real database.
    control.batch_execute("SET search_path = '';");
    (control, container)
}

#[test]
fn imports_every_table_and_column_in_the_sales_schema() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("sales")];

    let mapped = control
        .runtime
        .block_on(tables::discover(&control.client, &schemas))
        .expect("table discovery must succeed against a healthy container");

    let mut names: Vec<&str> = mapped
        .iter()
        .map(|(_, table)| table.name().as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "customers",
            "order_items",
            "orders",
            "orders_2024",
            "orders_2025",
            "orders_default",
            "promotions",
        ],
        "every sales table must be imported, partitions included"
    );

    let customers = mapped
        .iter()
        .find(|(_, table)| table.name().as_str() == "customers")
        .map(|(_, table)| table)
        .unwrap();
    assert!(customers.row_security().enabled());
    assert!(customers.row_security().forced());
    let column_names: Vec<&str> = customers
        .columns()
        .iter()
        .map(|c| c.name().as_str())
        .collect();
    assert_eq!(
        column_names,
        [
            "customer_id",
            "account_manager",
            "name",
            "email",
            "billing_address",
            "credit_limit",
            "created_at",
            "updated_at",
        ],
        "column order must match PostgreSQL's own attnum order"
    );
    // sales.email_address is a domain over citext, schema-qualified per
    // the dataType convention.
    let email_column = customers
        .columns()
        .iter()
        .find(|c| c.name().as_str() == "email")
        .unwrap();
    assert_eq!(email_column.data_type().as_str(), "sales.email_address");
}

#[test]
fn imports_the_orders_identity_column_and_the_generated_employees_column() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("sales"), schema("hr")];

    let mapped = control
        .runtime
        .block_on(tables::discover(&control.client, &schemas))
        .expect("table discovery must succeed");

    let orders = mapped
        .iter()
        .find(|(_, table)| table.name().as_str() == "orders")
        .map(|(_, table)| table)
        .unwrap();
    let order_id = orders
        .columns()
        .iter()
        .find(|c| c.name().as_str() == "order_id")
        .unwrap();
    assert_eq!(
        order_id.identity_generation(),
        Some(IdentityGeneration::Always)
    );
    let sequence = order_id.identity_sequence().unwrap();
    assert_eq!(sequence.data_type().as_str(), "bigint");
    assert_eq!(sequence.max_value(), 9_223_372_036_854_775_807);

    let employees = mapped
        .iter()
        .find(|(_, table)| table.name().as_str() == "employees")
        .map(|(_, table)| table)
        .unwrap();
    let full_name = employees
        .columns()
        .iter()
        .find(|c| c.name().as_str() == "full_name")
        .unwrap();
    assert!(full_name.generated_expression().is_some());
    assert_eq!(full_name.comment(), Some("Stored generated column"));
    assert!(!full_name.not_null());
}

#[test]
fn imports_a_partitioned_parent_and_its_partitions_including_the_default() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("sales")];

    let mapped = control
        .runtime
        .block_on(tables::discover(&control.client, &schemas))
        .expect("table discovery must succeed");

    let orders = mapped
        .iter()
        .find(|(_, table)| table.name().as_str() == "orders")
        .map(|(_, table)| table)
        .unwrap();
    assert_eq!(orders.partition_strategy(), Some(PartitionStrategy::Range));
    assert_eq!(
        orders.partition_key(),
        Some(&["order_date".to_string()][..])
    );

    let default_partition = mapped
        .iter()
        .find(|(_, table)| table.name().as_str() == "orders_default")
        .map(|(_, table)| table)
        .unwrap();
    assert!(default_partition.is_default_partition());
    assert_eq!(
        default_partition.partition_of().map(|r| r.qualified_name()),
        Some("sales.orders")
    );

    let partition_2024 = mapped
        .iter()
        .find(|(_, table)| table.name().as_str() == "orders_2024")
        .map(|(_, table)| table)
        .unwrap();
    assert!(!partition_2024.is_default_partition());
    assert_eq!(
        partition_2024.partition_bound(),
        Some("FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')")
    );
}

#[test]
fn a_not_null_domain_propagates_onto_a_column_using_it() {
    // The acme fixture's own two domains carry no NOT NULL at all
    // (tables.rs's own module doc), so this test creates its own,
    // supplementary throwaway domain/table in the same disposable
    // container -- never touching the fixture file itself.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE DOMAIN probe.nn_int AS integer NOT NULL; \
         CREATE TABLE probe.t (a probe.nn_int);",
    );
    let schemas = vec![schema("probe")];

    let mapped = control
        .runtime
        .block_on(tables::discover(&control.client, &schemas))
        .expect("table discovery must succeed");

    let table = &mapped[0].1;
    let column = table
        .columns()
        .iter()
        .find(|c| c.name().as_str() == "a")
        .unwrap();
    assert!(
        column.not_null(),
        "a domain's own NOT NULL must be reflected onto the column using it, even though \
         pg_attribute.attnotnull alone is false for it"
    );
}

#[test]
fn a_nested_domains_not_null_does_not_propagate_onto_a_column_using_the_outer_domain() {
    // Documented, narrow gap (tables.rs's own module doc, "COLUMNS_QUERY's
    // not_null correction"): COLUMNS_QUERY joins only the column's own
    // immediate type, one hop, never the whole domain chain. Confirmed
    // live: a column typed on an outer domain built on top of another,
    // inner NOT NULL domain reads not_null = false here, even though
    // PostgreSQL still refuses a NULL insert at runtime, enforcing the
    // inner domain's constraint transitively. This test pins today's
    // known-imperfect behavior as a regression guard -- it is not a fix
    // for the gap, which stays out of this task's scope.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE DOMAIN probe.d1 AS integer NOT NULL; \
         CREATE DOMAIN probe.d2 AS probe.d1; \
         CREATE TABLE probe.t (a probe.d2);",
    );
    let schemas = vec![schema("probe")];

    let mapped = control
        .runtime
        .block_on(tables::discover(&control.client, &schemas))
        .expect("table discovery must succeed");

    let column = &mapped[0].1.columns()[0];
    assert!(
        !column.not_null(),
        "documented gap: a NOT NULL declared two domain levels down is not reflected onto the \
         column, since COLUMNS_QUERY only inspects the column's own immediate type"
    );
}

#[test]
fn an_identity_columns_backing_sequence_carries_every_non_default_option() {
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE TABLE probe.seq_opts ( \
           id integer GENERATED ALWAYS AS IDENTITY \
             (START WITH 100 INCREMENT BY 5 MINVALUE 10 MAXVALUE 999 CACHE 7 CYCLE) \
         ); \
         ALTER SEQUENCE probe.seq_opts_id_seq SET UNLOGGED;",
    );
    let schemas = vec![schema("probe")];

    let mapped = control
        .runtime
        .block_on(tables::discover(&control.client, &schemas))
        .expect("table discovery must succeed");

    let column = &mapped[0].1.columns()[0];
    let sequence = column.identity_sequence().unwrap();
    assert!(sequence.unlogged());
    assert_eq!(sequence.start_value(), 100);
    assert_eq!(sequence.increment_by(), 5);
    assert_eq!(sequence.min_value(), 10);
    assert_eq!(sequence.max_value(), 999);
    assert_eq!(sequence.cache_size(), 7);
    assert!(sequence.cycle());
}

#[test]
fn imports_every_enum_type() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("hr"), schema("sales")];

    let mapped = control
        .runtime
        .block_on(enum_types::discover(&control.client, &schemas))
        .expect("enum type discovery must succeed");

    let mut names: Vec<&str> = mapped.iter().map(|(_, e)| e.name().as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["employee_role", "order_status"]);

    let order_status = mapped
        .iter()
        .find(|(_, e)| e.name().as_str() == "order_status")
        .map(|(_, e)| e)
        .unwrap();
    assert_eq!(
        order_status.values(),
        [
            "draft",
            "placed",
            "paid",
            "shipped",
            "delivered",
            "cancelled"
        ]
    );
}

#[test]
fn imports_every_domain_type_with_its_checks() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("sales"), schema("inventory")];

    let mapped = control
        .runtime
        .block_on(domain_types::discover(&control.client, &schemas))
        .expect("domain type discovery must succeed");

    let mut names: Vec<&str> = mapped.iter().map(|(_, d)| d.name().as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["email_address", "positive_money"]);

    let positive_money = mapped
        .iter()
        .find(|(_, d)| d.name().as_str() == "positive_money")
        .map(|(_, d)| d)
        .unwrap();
    assert_eq!(positive_money.base_type().as_str(), "numeric(12,2)");
    assert_eq!(positive_money.check_constraints().len(), 1);
    assert!(!positive_money.check_constraints()[0].not_valid());
    assert!(positive_money.check_constraints()[0].name().is_some());

    // sales.email_address's own base type is citext, an extension type
    // installed into `public` -- with the control connection's empty
    // search_path (matching `gateway::config::build`'s own posture, ADR-008),
    // `pg_catalog.format_type()` schema-qualifies it rather than printing
    // whatever the connecting role's default search path made visible
    // (`docs/reference/model-files.md:107-110`).
    let email_address = mapped
        .iter()
        .find(|(_, d)| d.name().as_str() == "email_address")
        .map(|(_, d)| d)
        .unwrap();
    assert_eq!(email_address.base_type().as_str(), "public.citext");
}

#[test]
fn imports_a_composite_type_without_picking_up_table_or_view_row_types() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("sales")];

    let mapped = control
        .runtime
        .block_on(composite_types::discover(&control.client, &schemas))
        .expect("composite type discovery must succeed");

    // Regression guard for the defect this task's own module doc
    // records: an early draft picked up every relation's own implicit
    // row type (56 rows across every sales table and view), not just the
    // one genuine standalone composite type.
    assert_eq!(
        mapped.len(),
        1,
        "only sales.address is a genuine standalone composite type; every table/view's own \
         implicit row type must be excluded"
    );
    let (schema_name, address) = &mapped[0];
    assert_eq!(schema_name.as_str(), "sales");
    assert_eq!(address.name().as_str(), "address");
    let attribute_names: Vec<&str> = address
        .attributes()
        .iter()
        .map(|a| a.name().as_str())
        .collect();
    assert_eq!(
        attribute_names,
        ["street", "city", "state", "postal_code", "country"]
    );
}
