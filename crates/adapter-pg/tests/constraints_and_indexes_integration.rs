//! Task 12's Docker-backed integration family for
//! `introspection::constraints_and_indexes`
//! (specs/reverse-engineering/tasks.md:21: "constraints/indexes
//! introspection + integration tests"). Spins up a disposable
//! `postgres:17` container the same way
//! `tables_and_types_integration.rs`/`discover_schemas_integration.rs`
//! already do -- see those files' own docs for the full rationale
//! (`testcontainers`, the unmodified `fixtures/acme.sql`, never the
//! developer's own persistent `db` container). `postgres:17` only, not
//! the full 14-17 matrix -- same rationale as
//! `discover_schemas_integration.rs`'s own "Why `postgres:17` only": task
//! 16 owns proving PG 14-17 equivalence across every entity kind once
//! every kind has landed; this task's own module doc already names
//! exactly the two catalog columns (`indnullsnotdistinct`,
//! `confdelsetcols`) that differ pre/post PG 15, and both are exercised
//! here directly against a PG 17 server (the newer of the two shapes;
//! `discover`'s own `catalog_version` parameter selects between them via
//! `select_indexes_query`/`supports_pg15_catalog_additions`, each
//! independently unit-tested in `constraints_and_indexes.rs` itself for
//! both a PG 14 and a PG 15+ input).
//!
//! Gated behind the `postgres-integration-tests` feature, same as its
//! sibling integration files:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## A raw `Client`, plus the real `tables::discover` →
//! `constraints_and_indexes::discover` pipeline
//!
//! Like `tables_and_types_integration.rs`, this file drives
//! `constraints_and_indexes::discover` directly over a plain
//! `tokio_postgres::Client` (`introspection`'s own module doc: `extract`
//! itself is not implemented as any method until the task that lands the
//! last remaining phase's own queries). Unlike that file's four query
//! modules, `constraints_and_indexes::discover` takes
//! `tables::discover`'s own output as an input and returns it rebuilt
//! (module docs on `constraints_and_indexes.rs`: the shared whole-`Table`
//! rebuild pattern) -- every test here therefore runs both calls in
//! sequence, exactly as a real `extract` implementation eventually will.
//!
//! ## What each test proves
//!
//! - `imports_hr_departments_and_employees_constraints`: criterion 2 for
//!   `primaryKey`/`foreignKey`/`unique`/`check`, plus the FK cycle
//!   `fixtures/acme.sql` deliberately creates
//!   (`departments.head_id` → `employees`, added after `employees`
//!   itself references `departments`) and a self-referencing foreign key
//!   (`employees.manager_id` → `employees`).
//! - `imports_the_employees_operator_class_index`: an operator-class
//!   standalone index, and (via `standalone index excludes ...` below)
//!   the "One object, one place" split from a constraint's own backing
//!   index.
//! - `imports_sales_customers_not_valid_check_and_cross_schema_foreign_key`:
//!   the ADR-009 `NOT VALID` hard case on a `check` constraint added via
//!   `ALTER TABLE`, and a cross-schema, nullable foreign key with no
//!   `ON DELETE` clause (`noAction`).
//! - `imports_the_order_items_composite_primary_key_and_composite_foreign_key`:
//!   column order fidelity on a genuinely multi-column key on both sides
//!   of a foreign key, plus (module docs on `constraints_and_indexes.rs`,
//!   "Partition-clone constraint rows") the exact foreign-key *count* on
//!   `order_items` -- `order_items`' own composite foreign key targets
//!   `sales.orders`, a partitioned table, so PostgreSQL clones it once
//!   per partition (`orders_2024`/`orders_2025`/`orders_default`) purely
//!   for its own internal enforcement; only the two real, top-level
//!   declarations may ever surface as `Constraint`s.
//! - `a_partition_childs_own_inherited_constraints_are_not_duplicated`,
//!   `a_partition_childs_own_physical_backing_index_is_excluded_from_its_standalone_indexes`:
//!   the other half of the same root cause (module docs on
//!   `constraints_and_indexes.rs`) -- a partition child (`orders_2024`)
//!   independently carries `pg_constraint` clone rows of its *own*
//!   parent's constraints (its inherited primary key and its inherited
//!   foreign key to `customers`), and each clone's own physical backing
//!   index (e.g. `orders_2024_pkey`) is a real, distinct `pg_index` row
//!   that must still be excluded from that partition's own standalone
//!   `Index` list even once the clone `Constraint` itself is filtered
//!   out.
//! - `imports_the_stock_composite_primary_key_and_on_delete_cascade_foreign_keys`:
//!   `onDelete: cascade` round-tripped structurally (`confdeltype`), not
//!   parsed from any deparsed text.
//! - `imports_the_promotions_exclusion_constraint`: a real `EXCLUDE USING
//!   gist` constraint, its two elements' operators, and its own
//!   auto-generated name (no explicit `CONSTRAINT` clause in the
//!   fixture).
//! - `imports_the_products_expression_and_partial_standalone_indexes`:
//!   both remaining index shapes the fixture carries.
//! - `standalone_index_excludes_a_primary_keys_own_backing_index`: the
//!   "One object, one place" split holds against the live reference
//!   database itself, not only the hermetic `assemble` unit tests.
//! - `a_primary_key_include_column_and_deferrable_flag_round_trip`,
//!   `a_unique_constraint_with_nulls_not_distinct_round_trips`,
//!   `a_not_valid_foreign_key_added_via_alter_table_round_trips`,
//!   `a_foreign_key_on_delete_set_null_with_a_column_list_round_trips`,
//!   `an_index_collation_override_carries_through_even_without_an_explicit_collate_clause`:
//!   the five catalog-fidelity gaps `fixtures/acme.sql` does not itself
//!   exercise (this task's own module doc: "Coverage") plus the
//!   load-bearing collation finding, each proved against a throwaway
//!   probe schema created inside the same disposable container --
//!   mirroring `tables_and_types_integration.rs`'s own
//!   `a_not_null_domain_propagates_onto_a_column_using_it` precedent for
//!   a gap the fixture itself does not carry, never touching the fixture
//!   file itself.

#![cfg(feature = "postgres-integration-tests")]

use adapter_pg::introspection::version::CatalogVersion;
use adapter_pg::introspection::{constraints_and_indexes, tables};
use pg_schema_core::model::{ConstraintKind, ObjectName, ReferentialAction, Table};
use testcontainers::ImageExt;
use testcontainers::runners::SyncRunner;
use testcontainers_modules::postgres::Postgres;

/// The unmodified fixture (AGENTS.md's `fixtures/` row).
const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

/// The same "control connection" idiom
/// `tables_and_types_integration.rs`/`discover_schemas_integration.rs`
/// already use.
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

/// Runs the real two-step pipeline: `tables::discover` then
/// `constraints_and_indexes::discover` over its own output -- module docs
/// above.
fn discover_tables(control: &Control, schemas: &[ObjectName]) -> Vec<(ObjectName, Table)> {
    let bare_tables = control
        .runtime
        .block_on(tables::discover(&control.client, schemas))
        .expect("table discovery must succeed");
    control
        .runtime
        .block_on(constraints_and_indexes::discover(
            &control.client,
            schemas,
            CatalogVersion::V17,
            bare_tables,
        ))
        .expect("constraint/index discovery must succeed")
}

fn find_table<'a>(tables: &'a [(ObjectName, Table)], name: &str) -> &'a Table {
    tables
        .iter()
        .find(|(_, table)| table.name().as_str() == name)
        .map(|(_, table)| table)
        .unwrap_or_else(|| panic!("table {name} was not found"))
}

#[test]
fn imports_hr_departments_and_employees_constraints() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("hr")]);

    let departments = find_table(&tables, "departments");
    let dept_pk = departments
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::PrimaryKey { .. }))
        .expect("departments must have a primary key");
    match dept_pk.kind() {
        ConstraintKind::PrimaryKey { columns, .. } => {
            assert_eq!(columns, &["department_id".to_string()]);
        }
        _ => unreachable!(),
    }
    let dept_check = departments
        .constraints()
        .iter()
        .find(|c| c.name().as_str() == "departments_cost_center_format")
        .expect("departments_cost_center_format must be present");
    match dept_check.kind() {
        ConstraintKind::Check(details) => {
            assert!(details.expression().contains("cost_center"));
            assert!(!details.not_valid());
        }
        _ => panic!("expected Check"),
    }
    // The FK cycle: departments.head_id -> employees, added after
    // employees itself references departments (fixture's own comment).
    let dept_fk = departments
        .constraints()
        .iter()
        .find(|c| c.name().as_str() == "departments_head_fk")
        .expect("departments_head_fk must be present");
    match dept_fk.kind() {
        ConstraintKind::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            on_delete,
            ..
        } => {
            assert_eq!(columns, &["head_id".to_string()]);
            assert_eq!(referenced_table.qualified_name(), "hr.employees");
            assert_eq!(referenced_columns, &["employee_id".to_string()]);
            assert_eq!(on_delete.action(), ReferentialAction::SetNull);
        }
        _ => panic!("expected ForeignKey"),
    }

    let employees = find_table(&tables, "employees");
    let dept_id_fk = employees
        .constraints()
        .iter()
        .find(|c| {
            matches!(
                c.kind(),
                ConstraintKind::ForeignKey { columns, .. } if columns == &["department_id".to_string()]
            )
        })
        .expect("employees.department_id's own foreign key must be present");
    match dept_id_fk.kind() {
        ConstraintKind::ForeignKey {
            referenced_table,
            on_delete,
            ..
        } => {
            assert_eq!(referenced_table.qualified_name(), "hr.departments");
            assert_eq!(on_delete.action(), ReferentialAction::Restrict);
        }
        _ => unreachable!(),
    }
    // manager_id -> employees: a genuine self-referencing foreign key.
    let self_fk = employees
        .constraints()
        .iter()
        .find(|c| {
            matches!(
                c.kind(),
                ConstraintKind::ForeignKey { columns, .. } if columns == &["manager_id".to_string()]
            )
        })
        .expect("employees.manager_id's own self-referencing foreign key must be present");
    match self_fk.kind() {
        ConstraintKind::ForeignKey {
            referenced_table, ..
        } => {
            assert_eq!(referenced_table.qualified_name(), "hr.employees");
        }
        _ => unreachable!(),
    }
    let email_unique = employees
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::Unique { columns, .. } if columns == &["email".to_string()]))
        .expect("employees.email's own unique constraint must be present");
    assert!(matches!(email_unique.kind(), ConstraintKind::Unique { .. }));
    let hired_check = employees
        .constraints()
        .iter()
        .find(|c| c.name().as_str() == "employees_hired_not_future")
        .expect("employees_hired_not_future must be present");
    assert!(matches!(hired_check.kind(), ConstraintKind::Check(_)));
}

#[test]
fn imports_the_employees_operator_class_index() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("hr")]);

    let employees = find_table(&tables, "employees");
    let index = employees
        .indexes()
        .iter()
        .find(|i| i.name().as_str() == "employees_last_name_pattern_idx")
        .expect("employees_last_name_pattern_idx must be a standalone index");
    assert!(!index.unique());
    assert_eq!(index.method().as_str(), "btree");
    assert_eq!(index.columns().len(), 1);
    assert_eq!(index.columns()[0].target().column(), Some("last_name"));
    assert_eq!(
        index.columns()[0].operator_class(),
        Some("text_pattern_ops"),
        "an explicit, non-default operator class must be reported"
    );
}

#[test]
fn imports_sales_customers_not_valid_check_and_cross_schema_foreign_key() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("sales"), schema("hr")]);

    let customers = find_table(&tables, "customers");
    let credit_check = customers
        .constraints()
        .iter()
        .find(|c| c.name().as_str() == "customers_credit_limit_cap")
        .expect("customers_credit_limit_cap must be present");
    match credit_check.kind() {
        ConstraintKind::Check(details) => {
            assert!(
                details.not_valid(),
                "ALTER TABLE ... NOT VALID must round-trip"
            );
            assert!(!details.no_inherit());
        }
        _ => panic!("expected Check"),
    }
    let manager_fk = customers
        .constraints()
        .iter()
        .find(|c| {
            matches!(
                c.kind(),
                ConstraintKind::ForeignKey { columns, .. } if columns == &["account_manager".to_string()]
            )
        })
        .expect("customers.account_manager's own cross-schema foreign key must be present");
    match manager_fk.kind() {
        ConstraintKind::ForeignKey {
            referenced_table,
            on_delete,
            ..
        } => {
            assert_eq!(referenced_table.qualified_name(), "hr.employees");
            // At this task's own introspection layer `external` is
            // always the `false` placeholder (module docs above: the
            // task 11 `Reference::new(qualified_name, false)`
            // precedent) -- real cross-schema resolution is task 7's
            // orchestrator, not this query. This only confirms the
            // placeholder itself is applied here too.
            assert!(!referenced_table.external());
            assert_eq!(on_delete.action(), ReferentialAction::NoAction);
        }
        _ => unreachable!(),
    }
}

#[test]
fn imports_the_order_items_composite_primary_key_and_composite_foreign_key() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("sales"), schema("inventory")]);

    let order_items = find_table(&tables, "order_items");
    let pk = order_items
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::PrimaryKey { .. }))
        .expect("order_items must have a primary key");
    match pk.kind() {
        ConstraintKind::PrimaryKey { columns, .. } => {
            assert_eq!(
                columns,
                &[
                    "order_id".to_string(),
                    "order_date".to_string(),
                    "line_no".to_string(),
                ],
                "composite primary key column order must be preserved exactly"
            );
        }
        _ => unreachable!(),
    }
    let composite_fk = order_items
        .constraints()
        .iter()
        .find(|c| {
            matches!(
                c.kind(),
                ConstraintKind::ForeignKey { columns, .. }
                    if columns == &["order_id".to_string(), "order_date".to_string()]
            )
        })
        .expect("order_items' own composite foreign key to sales.orders must be present");
    match composite_fk.kind() {
        ConstraintKind::ForeignKey {
            referenced_table,
            referenced_columns,
            on_delete,
            ..
        } => {
            assert_eq!(referenced_table.qualified_name(), "sales.orders");
            assert_eq!(
                referenced_columns,
                &["order_id".to_string(), "order_date".to_string()],
                "referenced column order must match the referencing column order"
            );
            assert_eq!(on_delete.action(), ReferentialAction::Cascade);
        }
        _ => unreachable!(),
    }
    let fk_count = order_items
        .constraints()
        .iter()
        .filter(|c| matches!(c.kind(), ConstraintKind::ForeignKey { .. }))
        .count();
    assert_eq!(
        fk_count, 2,
        "order_items must carry exactly its own two real foreign keys (to sales.orders and to \
         inventory.products) -- not the partition-clone duplicates PostgreSQL internally \
         creates, one per sales.orders partition, for a foreign key that targets a partitioned \
         table"
    );
}

#[test]
fn a_partition_childs_own_inherited_constraints_are_not_duplicated() {
    // sales.orders_2024 (a partition of the partitioned sales.orders)
    // carries no top-level constraint declaration of its own -- every
    // pg_constraint row with conrelid = orders_2024 is PostgreSQL's own
    // internal per-partition clone of a constraint actually declared on
    // the parent (its inherited primary key, its inherited foreign key
    // to sales.customers). None of those clones may surface as this
    // table's own independent Constraint.
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("sales")]);

    let orders_2024 = find_table(&tables, "orders_2024");
    assert!(
        orders_2024.constraints().is_empty(),
        "a partition child must carry no independent Constraint copies of its parent's own \
         inherited constraints -- got: {:?}",
        orders_2024
            .constraints()
            .iter()
            .map(|c| c.name().as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_partition_childs_own_physical_backing_index_is_excluded_from_its_standalone_indexes() {
    // orders_2024_pkey is a real, distinct pg_index row -- orders_2024's
    // own physical backing index for its parent's inherited primary key
    // (module docs above: the fix-coupling caveat). Filtering the
    // partition-clone Constraint row out of materialization must not
    // cause this index to be misclassified as a standalone Index.
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("sales")]);

    let orders_2024 = find_table(&tables, "orders_2024");
    assert!(
        orders_2024
            .indexes()
            .iter()
            .all(|i| i.name().as_str() != "orders_2024_pkey"),
        "orders_2024's own physical backing index for its parent's inherited primary key must \
         not surface as a spurious standalone Index"
    );
}

#[test]
fn imports_the_stock_composite_primary_key_and_on_delete_cascade_foreign_keys() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("inventory")]);

    let stock = find_table(&tables, "stock");
    let pk = stock
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::PrimaryKey { .. }))
        .expect("stock must have a composite primary key");
    match pk.kind() {
        ConstraintKind::PrimaryKey { columns, .. } => {
            assert_eq!(
                columns,
                &["product_id".to_string(), "warehouse_id".to_string()]
            );
        }
        _ => unreachable!(),
    }
    let cascade_count = stock
        .constraints()
        .iter()
        .filter(|c| {
            matches!(
                c.kind(),
                ConstraintKind::ForeignKey { on_delete, .. }
                    if on_delete.action() == ReferentialAction::Cascade
            )
        })
        .count();
    assert_eq!(
        cascade_count, 2,
        "both stock.product_id and stock.warehouse_id declare ON DELETE CASCADE"
    );
    let quantity_check = stock
        .constraints()
        .iter()
        .find(|c| c.name().as_str() == "stock_quantity_non_negative")
        .expect("stock_quantity_non_negative must be present");
    assert!(matches!(quantity_check.kind(), ConstraintKind::Check(_)));
}

#[test]
fn imports_the_promotions_exclusion_constraint() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("sales")]);

    let promotions = find_table(&tables, "promotions");
    let exclusion = promotions
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::Exclusion { .. }))
        .expect("promotions must have an exclusion constraint");
    assert_eq!(
        exclusion.name().as_str(),
        "promotions_product_id_during_excl"
    );
    match exclusion.kind() {
        ConstraintKind::Exclusion {
            using,
            elements,
            predicate,
            include,
            deferrability,
        } => {
            assert_eq!(using.as_str(), "gist");
            assert_eq!(elements.len(), 2);
            assert_eq!(elements[0].target().column(), Some("product_id"));
            assert_eq!(elements[0].operator(), "=");
            assert_eq!(elements[1].target().column(), Some("during"));
            assert_eq!(elements[1].operator(), "&&");
            assert_eq!(predicate, &None);
            assert!(include.is_empty());
            assert!(!deferrability.deferrable());
        }
        _ => unreachable!(),
    }
}

#[test]
fn imports_the_products_expression_and_partial_standalone_indexes() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("inventory")]);

    let products = find_table(&tables, "products");
    let expr_index = products
        .indexes()
        .iter()
        .find(|i| i.name().as_str() == "products_name_lower_idx")
        .expect("products_name_lower_idx must be a standalone index");
    assert_eq!(
        expr_index.columns()[0].target().expression(),
        Some("lower(name)")
    );

    let partial_index = products
        .indexes()
        .iter()
        .find(|i| i.name().as_str() == "products_active_idx")
        .expect("products_active_idx must be a standalone index");
    assert_eq!(partial_index.columns()[0].target().column(), Some("sku"));
    assert_eq!(partial_index.predicate(), Some("active"));
}

#[test]
fn standalone_index_excludes_a_primary_keys_own_backing_index() {
    let (control, _container) = start_acme_container();
    let tables = discover_tables(&control, &[schema("inventory")]);

    let products = find_table(&tables, "products");
    assert!(
        products
            .indexes()
            .iter()
            .all(|i| i.name().as_str() != "products_pkey"),
        "a primary key's own auto-created backing index must not also appear as a standalone \
         Index (One object, one place)"
    );
    assert!(
        products
            .constraints()
            .iter()
            .any(|c| matches!(c.kind(), ConstraintKind::PrimaryKey { .. })),
        "the primary key itself must still be present, just not duplicated as an Index"
    );
}

#[test]
fn a_primary_key_include_column_and_deferrable_flag_round_trip() {
    // INCLUDE columns and DEFERRABLE on a primary key: neither is
    // exercised by fixtures/acme.sql itself (this task's own module
    // doc, "Coverage").
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE TABLE probe.t ( \
           id integer, extra integer, more integer, \
           CONSTRAINT t_pk PRIMARY KEY (id) INCLUDE (extra, more) \
             DEFERRABLE INITIALLY DEFERRED \
         );",
    );
    let tables = discover_tables(&control, &[schema("probe")]);

    let table = find_table(&tables, "t");
    let pk = table
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::PrimaryKey { .. }))
        .unwrap();
    match pk.kind() {
        ConstraintKind::PrimaryKey {
            columns,
            include,
            deferrability,
        } => {
            assert_eq!(columns, &["id".to_string()]);
            assert_eq!(
                include,
                &["extra".to_string(), "more".to_string()],
                "INCLUDE column order must be preserved exactly"
            );
            assert!(deferrability.deferrable());
            assert!(deferrability.initially_deferred());
        }
        _ => unreachable!(),
    }
}

#[test]
fn a_unique_constraint_with_nulls_not_distinct_round_trips() {
    // PostgreSQL 15+ only -- not exercised by fixtures/acme.sql.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE TABLE probe.t ( \
           val integer, \
           CONSTRAINT t_uniq UNIQUE NULLS NOT DISTINCT (val) \
         );",
    );
    let tables = discover_tables(&control, &[schema("probe")]);

    let table = find_table(&tables, "t");
    let unique = table
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::Unique { .. }))
        .unwrap();
    match unique.kind() {
        ConstraintKind::Unique {
            nulls_not_distinct, ..
        } => assert!(*nulls_not_distinct),
        _ => unreachable!(),
    }
}

#[test]
fn a_not_valid_foreign_key_added_via_alter_table_round_trips() {
    // Module docs above: NOT VALID only takes effect via ALTER TABLE ...
    // ADD CONSTRAINT, confirmed live during this task's own design
    // (an inline CREATE TABLE ... NOT VALID is silently upgraded to
    // validated by PostgreSQL) -- not exercised by fixtures/acme.sql,
    // whose own NOT VALID case is a check constraint, not a foreign key.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE TABLE probe.parent (id integer PRIMARY KEY); \
         CREATE TABLE probe.child (id integer); \
         ALTER TABLE probe.child ADD CONSTRAINT child_fk \
           FOREIGN KEY (id) REFERENCES probe.parent (id) NOT VALID;",
    );
    let tables = discover_tables(&control, &[schema("probe")]);

    let child = find_table(&tables, "child");
    let fk = child
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::ForeignKey { .. }))
        .unwrap();
    match fk.kind() {
        ConstraintKind::ForeignKey { not_valid, .. } => assert!(*not_valid),
        _ => unreachable!(),
    }
}

#[test]
fn a_foreign_key_on_delete_set_null_with_a_column_list_round_trips() {
    // PostgreSQL 15+'s ON DELETE SET NULL (col, ...) refinement -- not
    // exercised by fixtures/acme.sql, whose own SET NULL foreign key
    // (departments_head_fk) is the bare, pre-15-compatible form.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE TABLE probe.parent (a integer, b integer, PRIMARY KEY (a, b)); \
         CREATE TABLE probe.child ( \
           a integer, b integer, \
           FOREIGN KEY (a, b) REFERENCES probe.parent (a, b) ON DELETE SET NULL (a) \
         );",
    );
    let tables = discover_tables(&control, &[schema("probe")]);

    let child = find_table(&tables, "child");
    let fk = child
        .constraints()
        .iter()
        .find(|c| matches!(c.kind(), ConstraintKind::ForeignKey { .. }))
        .unwrap();
    match fk.kind() {
        ConstraintKind::ForeignKey { on_delete, .. } => {
            assert_eq!(on_delete.action(), ReferentialAction::SetNull);
            assert_eq!(
                on_delete.set_columns(),
                Some(&["a".to_string()][..]),
                "the column-list refinement must be narrower than the full FK column set"
            );
        }
        _ => unreachable!(),
    }
}

#[test]
fn an_index_collation_override_carries_through_even_without_an_explicit_collate_clause() {
    // The load-bearing finding this task's own module doc records: a
    // column declared with its own non-default collation, indexed with
    // NO explicit COLLATE clause in the CREATE INDEX statement itself,
    // still reports a collation override -- confirmed live during this
    // task's own design, re-proved here against the real query pipeline.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE TABLE probe.t (b text COLLATE \"C\"); \
         CREATE INDEX t_b_idx ON probe.t (b);",
    );
    let tables = discover_tables(&control, &[schema("probe")]);

    let table = find_table(&tables, "t");
    let index = table
        .indexes()
        .iter()
        .find(|i| i.name().as_str() == "t_b_idx")
        .unwrap();
    assert_eq!(
        index.columns()[0].collation(),
        Some("C"),
        "the index column's own collation must be reported even though CREATE INDEX itself \
         carried no explicit COLLATE clause"
    );
}
