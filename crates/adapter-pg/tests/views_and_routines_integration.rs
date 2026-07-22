//! Task 13's Docker-backed integration family for
//! `introspection::{views, routines}`
//! (specs/reverse-engineering/tasks.md:22: "views, materialized views,
//! functions and procedures introspection + integration tests"). Spins
//! up a disposable `postgres:17` container the same way
//! `tables_and_types_integration.rs`/`constraints_and_indexes_integration.rs`
//! already do -- see those files' own docs for the full rationale
//! (`testcontainers`, the unmodified `fixtures/acme.sql`, never the
//! developer's own persistent `db` container). `postgres:17` only, not
//! the full 14-17 matrix -- same rationale as those two files' own "why
//! postgres:17 only": task 16 owns proving PG 14-17 equivalence across
//! every entity kind once every kind has landed.
//!
//! Gated behind the `postgres-integration-tests` feature, same as its
//! sibling integration files:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```
//!
//! ## A raw `Client`, not `PgIntrospector`
//!
//! Neither `views::discover` nor `routines::discover` is wired into any
//! `PgIntrospector` method yet -- `introspection`'s own module doc
//! explains why (`extract` itself is not implemented as any method until
//! task 14 lands the last remaining phase's own queries). This file
//! drives both directly over the same kind of throwaway, directly-
//! connected client `tables_and_types_integration.rs`'s own `Control`
//! helper already uses.
//!
//! ## What each test proves
//!
//! - `imports_every_view_in_the_sales_schema_with_its_dependencies`:
//!   criterion 2 (100% entity coverage) for views, including the fixture's
//!   own deliberate "view depending on a view" case
//!   (`sales.v_customer_revenue` → `sales.v_order_totals` →
//!   `sales.orders`) and the live-verified exclusion of `v_order_totals`'s
//!   own function call (`sales.order_total(...)`) from its `dependencies`
//!   -- a function is not "a table or view" (`views.rs`'s own module
//!   doc).
//! - `imports_the_materialized_view_with_its_own_dependencies_and_index`:
//!   the materialized-view half of criterion 2 -- `populated: false`
//!   (`WITH NO DATA`), its two-table `dependencies`, and its own unique
//!   index (`Materialized view`'s "never constraints or triggers" own
//!   indexes, `docs/reference/model-files.md`).
//! - `imports_every_function_and_procedure_in_the_sales_and_audit_schemas`:
//!   criterion 2 for functions/procedures -- `sales.order_total` (SQL,
//!   `STABLE`, two `IN` arguments), `sales.touch_updated_at`/
//!   `audit.log_change` (`plpgsql` trigger functions, `returnType =
//!   "trigger"`), and `sales.archive_orders` (a genuine `Procedure`, not a
//!   `Function`).
//! - `a_views_dependency_outside_the_selected_schema_still_resolves`: the
//!   "cross-schema" half of `dependencies`' own field doc --
//!   `fixtures/acme.sql`'s own three views only ever read same-schema
//!   objects, so this proves, against a throwaway probe, that
//!   `VIEW_DEPENDENCIES_QUERY`'s own `$1` filter only scopes which *views*
//!   are considered, never which schema a resolved dependency may itself
//!   live in.
//! - `a_view_can_carry_check_option_and_security_flags`: the reloption-
//!   parsing gap `fixtures/acme.sql` itself does not exercise (none of its
//!   own views set any of the three) -- mirrors
//!   `tables_and_types_integration.rs`'s own
//!   `a_not_null_domain_propagates_onto_a_column_using_it` precedent for a
//!   gap the fixture does not carry, against a throwaway probe schema,
//!   never touching the fixture file itself.
//! - `a_function_with_mixed_argument_modes_resolves_defaults_onto_the_correct_trailing_argument`:
//!   the full `IN a, OUT total, INOUT tag DEFAULT 'y'` shape live-verified
//!   during this task's own design -- an `OUT` argument sitting *between*
//!   two defaultable ones must never receive the default meant for the
//!   trailing `INOUT` argument.
//! - `a_returns_table_function_carries_table_mode_arguments_pg_get_function_arguments_would_have_dropped`:
//!   the regression guard for the defect this task's own module doc
//!   records catching before it shipped -- `pg_get_function_arguments`
//!   silently omits `RETURNS TABLE`'s own output columns entirely.
//! - `an_atomic_sql_body_functions_source_code_resolves_from_prosqlbody`:
//!   the PostgreSQL 14+ `BEGIN ATOMIC ... END` body shape, where `prosrc`
//!   itself is blank.
//! - `a_security_definer_functions_pinned_search_path_round_trips`: the
//!   severe case `docs/reference/model-files.md` calls out by name -- a
//!   `SECURITY DEFINER` function's `configParameters` must preserve its
//!   pinned `search_path` verbatim.
//! - `excludes_aggregate_and_window_function_rows_from_routine_discovery`:
//!   the regression guard for the `prokind IN ('f', 'p')` exclusion
//!   `routines.rs`'s own module doc documents at length -- follows
//!   `tables_and_types_integration.rs`'s own
//!   `imports_a_composite_type_without_picking_up_table_or_view_row_types`
//!   precedent for a catalog-ambiguity guard. Creates a genuine aggregate
//!   (`CREATE AGGREGATE`) in a probe schema and asserts it is absent from
//!   `routines::discover()`'s output alongside ordinary functions/
//!   procedures that remain present. A hand-written *window* function is
//!   not practical to construct here -- confirmed live, PostgreSQL's
//!   windowing API is only reachable from `LANGUAGE c`, which needs a
//!   compiled shared library; every window function this server actually
//!   has (`row_number`, `lag`, `lead`, ...) is a `pg_catalog`-resident
//!   built-in. This test scopes discovery to include `pg_catalog` and
//!   asserts none of those genuine, live `prokind = 'w'` names (nor
//!   `pg_catalog`'s own `count`/`sum`/`avg` aggregates, confirmed live to
//!   carry zero `'f'`/`'p'`-kind overload) ever surface as a function or
//!   procedure -- exercising the real exclusion against real window-
//!   function and aggregate catalog rows, not merely the custom aggregate
//!   above.
//! - `discovers_overloaded_functions_and_procedures_as_distinct_rows_with_correctly_scoped_arguments`:
//!   the regression guard for routine overloading -- named explicitly
//!   because task 8's merge service (already committed) needed a
//!   signature-aware matching key specifically because of it. Creates
//!   `calc(integer)`/`calc(integer, integer)`/`calc(text)` and
//!   `do_thing(integer)`/`do_thing(integer, text)` in one probe schema
//!   and asserts `routines::discover()` returns every overload as its own
//!   distinct row, each with its own correctly-scoped argument list, not
//!   collapsed onto one another by name.

#![cfg(feature = "postgres-integration-tests")]

use std::collections::HashSet;

use adapter_pg::introspection::version::CatalogVersion;
use adapter_pg::introspection::{routines, views};
use pg_schema_core::model::{ArgumentMode, ObjectName, RoutineSecurity};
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

#[test]
fn imports_every_view_in_the_sales_schema_with_its_dependencies() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("sales")];

    let result = control
        .runtime
        .block_on(views::discover(
            &control.client,
            &schemas,
            CatalogVersion::V17,
        ))
        .expect("view discovery must succeed against a healthy container");

    let mut names: Vec<&str> = result
        .views
        .iter()
        .map(|(_, v)| v.name().as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, vec!["v_customer_revenue", "v_order_totals"]);

    let v_order_totals = result
        .views
        .iter()
        .find(|(_, v)| v.name().as_str() == "v_order_totals")
        .map(|(_, v)| v)
        .unwrap();
    let dep_names: Vec<&str> = v_order_totals
        .dependencies()
        .iter()
        .map(|r| r.qualified_name())
        .collect();
    assert_eq!(
        dep_names,
        vec!["sales.orders"],
        "the function call sales.order_total(...) must not appear as a dependency"
    );
    assert!(v_order_totals.definition().as_str().contains("orders"));
    assert_eq!(v_order_totals.check_option(), None);
    assert!(!v_order_totals.security_barrier());
    assert!(!v_order_totals.security_invoker());

    let v_customer_revenue = result
        .views
        .iter()
        .find(|(_, v)| v.name().as_str() == "v_customer_revenue")
        .map(|(_, v)| v)
        .unwrap();
    let mut dep_names: Vec<&str> = v_customer_revenue
        .dependencies()
        .iter()
        .map(|r| r.qualified_name())
        .collect();
    dep_names.sort_unstable();
    assert_eq!(
        dep_names,
        vec!["sales.customers", "sales.v_order_totals"],
        "a view depending on a view must resolve both dependencies"
    );
    let column_names: Vec<&str> = v_customer_revenue
        .columns()
        .iter()
        .map(|c| c.name().as_str())
        .collect();
    assert_eq!(
        column_names,
        vec!["customer_id", "name", "orders", "revenue"]
    );
}

#[test]
fn imports_the_materialized_view_with_its_own_dependencies_and_index() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("inventory")];

    let result = control
        .runtime
        .block_on(views::discover(
            &control.client,
            &schemas,
            CatalogVersion::V17,
        ))
        .expect("view discovery must succeed");

    assert_eq!(result.materialized_views.len(), 1);
    let (mv_schema, mv) = &result.materialized_views[0];
    assert_eq!(mv_schema.as_str(), "inventory");
    assert_eq!(mv.name().as_str(), "mv_stock_summary");
    assert!(!mv.populated(), "created WITH NO DATA, never refreshed");

    let mut dep_names: Vec<&str> = mv
        .dependencies()
        .iter()
        .map(|r| r.qualified_name())
        .collect();
    dep_names.sort_unstable();
    assert_eq!(dep_names, vec!["inventory.products", "inventory.stock"]);

    assert_eq!(mv.indexes().len(), 1);
    let index = &mv.indexes()[0];
    assert_eq!(index.name().as_str(), "mv_stock_summary_pk");
    assert!(index.unique());
    assert_eq!(index.method().as_str(), "btree");
}

#[test]
fn imports_every_function_and_procedure_in_the_sales_and_audit_schemas() {
    let (control, _container) = start_acme_container();
    let schemas = vec![schema("sales"), schema("audit")];

    let result = control
        .runtime
        .block_on(routines::discover(&control.client, &schemas))
        .expect("routine discovery must succeed");

    let mut function_names: Vec<&str> = result
        .functions
        .iter()
        .map(|(_, f)| f.name().as_str())
        .collect();
    function_names.sort_unstable();
    assert_eq!(
        function_names,
        vec!["log_change", "order_total", "touch_updated_at"]
    );
    assert_eq!(result.procedures.len(), 1);
    assert_eq!(result.procedures[0].1.name().as_str(), "archive_orders");

    let order_total = result
        .functions
        .iter()
        .find(|(_, f)| f.name().as_str() == "order_total")
        .map(|(_, f)| f)
        .unwrap();
    assert_eq!(order_total.language().as_str(), "sql");
    assert_eq!(
        order_total.volatility(),
        pg_schema_core::model::Volatility::Stable
    );
    assert_eq!(order_total.arguments().len(), 2);
    assert_eq!(order_total.return_type().as_str(), "numeric");
    assert!(!order_total.returns_set());
    assert!(order_total.source_code().as_str().contains("SELECT"));

    let touch_updated_at = result
        .functions
        .iter()
        .find(|(_, f)| f.name().as_str() == "touch_updated_at")
        .map(|(_, f)| f)
        .unwrap();
    assert_eq!(touch_updated_at.return_type().as_str(), "trigger");
    assert_eq!(touch_updated_at.language().as_str(), "plpgsql");

    let archive_orders = &result.procedures[0].1;
    assert_eq!(archive_orders.language().as_str(), "plpgsql");
    assert_eq!(archive_orders.arguments().len(), 1);
    assert_eq!(
        archive_orders.arguments()[0].name().map(|n| n.as_str()),
        Some("p_before")
    );
    assert_eq!(archive_orders.arguments()[0].data_type().as_str(), "date");
    assert!(archive_orders.source_code().as_str().contains("UPDATE"));
}

#[test]
fn a_views_dependency_outside_the_selected_schema_still_resolves() {
    // fixtures/acme.sql's own three views only ever read same-schema
    // objects; this proves the query's own $1 filter scopes which views
    // are considered, never which schema a resolved dependency lives in.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe_a; \
         CREATE SCHEMA probe_b; \
         CREATE TABLE probe_b.t (id int, name text); \
         CREATE VIEW probe_a.v_cross AS SELECT id, name FROM probe_b.t;",
    );
    // Only probe_a is selected -- probe_b, where the dependency target
    // actually lives, is deliberately left out of the selection.
    let schemas = vec![schema("probe_a")];

    let result = control
        .runtime
        .block_on(views::discover(
            &control.client,
            &schemas,
            CatalogVersion::V17,
        ))
        .expect("view discovery must succeed");

    assert_eq!(result.views.len(), 1);
    let v_cross = &result.views[0].1;
    let dependencies = v_cross.dependencies();
    assert_eq!(dependencies.len(), 1);
    assert_eq!(dependencies[0].qualified_name(), "probe_b.t");
    assert!(
        !dependencies[0].external(),
        "external resolution is the import orchestrator's job (task 7), not this module's -- \
         every Reference this module builds carries external: false unconditionally"
    );
}

#[test]
fn a_view_can_carry_check_option_and_security_flags() {
    // fixtures/acme.sql's own views set none of the three -- this
    // exercises the reloption-parsing path against a throwaway probe
    // schema, never touching the fixture file itself.
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE TABLE probe.t (id int PRIMARY KEY, name text); \
         CREATE VIEW probe.v_checked AS SELECT id, name FROM probe.t WHERE id > 0 \
           WITH LOCAL CHECK OPTION; \
         CREATE VIEW probe.v_secure WITH (security_barrier = true, security_invoker = true) \
           AS SELECT id, name FROM probe.t;",
    );
    let schemas = vec![schema("probe")];

    let result = control
        .runtime
        .block_on(views::discover(
            &control.client,
            &schemas,
            CatalogVersion::V17,
        ))
        .expect("view discovery must succeed");

    let checked = result
        .views
        .iter()
        .find(|(_, v)| v.name().as_str() == "v_checked")
        .map(|(_, v)| v)
        .unwrap();
    assert_eq!(
        checked.check_option(),
        Some(pg_schema_core::model::CheckOption::Local)
    );

    let secure = result
        .views
        .iter()
        .find(|(_, v)| v.name().as_str() == "v_secure")
        .map(|(_, v)| v)
        .unwrap();
    assert!(secure.security_barrier());
    assert!(secure.security_invoker());
}

#[test]
fn a_function_with_mixed_argument_modes_resolves_defaults_onto_the_correct_trailing_argument() {
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE FUNCTION probe.f2(IN a integer, OUT total numeric, INOUT tag text DEFAULT 'y') \
         RETURNS record LANGUAGE plpgsql AS $$ BEGIN total := a; END; $$;",
    );
    let schemas = vec![schema("probe")];

    let result = control
        .runtime
        .block_on(routines::discover(&control.client, &schemas))
        .expect("routine discovery must succeed");

    let f2 = &result.functions[0].1;
    let arguments = f2.arguments();
    assert_eq!(arguments.len(), 3);
    assert_eq!(arguments[0].mode(), ArgumentMode::In);
    assert_eq!(arguments[0].default_expression(), None);
    assert_eq!(arguments[1].mode(), ArgumentMode::Out);
    assert_eq!(
        arguments[1].default_expression(),
        None,
        "an OUT argument sitting between two defaultable ones must never receive a default"
    );
    assert_eq!(arguments[2].mode(), ArgumentMode::InOut);
    assert_eq!(arguments[2].default_expression(), Some("'y'::text"));
}

#[test]
fn a_returns_table_function_carries_table_mode_arguments_pg_get_function_arguments_would_have_dropped()
 {
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE FUNCTION probe.tbl_fn() RETURNS TABLE(x integer, y text) \
         LANGUAGE sql AS $$ SELECT 1, 'a' $$;",
    );
    let schemas = vec![schema("probe")];

    let result = control
        .runtime
        .block_on(routines::discover(&control.client, &schemas))
        .expect("routine discovery must succeed");

    let tbl_fn = &result.functions[0].1;
    assert!(tbl_fn.returns_set());
    assert_eq!(tbl_fn.return_type().as_str(), "record");
    let arguments = tbl_fn.arguments();
    assert_eq!(
        arguments.len(),
        2,
        "pg_get_function_arguments silently drops RETURNS TABLE's own output columns; this \
         module must not"
    );
    assert_eq!(arguments[0].mode(), ArgumentMode::Table);
    assert_eq!(arguments[0].name().map(|n| n.as_str()), Some("x"));
    assert_eq!(arguments[1].mode(), ArgumentMode::Table);
    assert_eq!(arguments[1].name().map(|n| n.as_str()), Some("y"));
}

#[test]
fn an_atomic_sql_body_functions_source_code_resolves_from_prosqlbody() {
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE FUNCTION probe.atomic_fn(x integer) RETURNS integer \
         LANGUAGE sql \
         BEGIN ATOMIC \
           SELECT x + 1; \
         END;",
    );
    let schemas = vec![schema("probe")];

    let result = control
        .runtime
        .block_on(routines::discover(&control.client, &schemas))
        .expect("routine discovery must succeed");

    let atomic_fn = &result.functions[0].1;
    assert!(
        atomic_fn.source_code().as_str().contains("BEGIN ATOMIC"),
        "prosrc is blank for a BEGIN ATOMIC body; source code must resolve from \
         pg_get_function_sqlbody instead, got: {:?}",
        atomic_fn.source_code().as_str()
    );
}

#[test]
fn a_security_definer_functions_pinned_search_path_round_trips() {
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE FUNCTION probe.secdef_fn() RETURNS void \
         LANGUAGE plpgsql SECURITY DEFINER \
         SET search_path = pg_catalog, pg_temp \
         AS $$ BEGIN END; $$;",
    );
    let schemas = vec![schema("probe")];

    let result = control
        .runtime
        .block_on(routines::discover(&control.client, &schemas))
        .expect("routine discovery must succeed");

    let secdef_fn = &result.functions[0].1;
    assert_eq!(secdef_fn.security(), RoutineSecurity::Definer);
    assert_eq!(
        secdef_fn.config_parameters(),
        &["search_path=pg_catalog, pg_temp".to_string()],
        "the exact pinned search_path string must survive verbatim -- a SECURITY DEFINER \
         function regenerated without it is a privilege-escalation regression"
    );
}

#[test]
fn excludes_aggregate_and_window_function_rows_from_routine_discovery() {
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE AGGREGATE probe.my_agg(integer) \
           (SFUNC = int4pl, STYPE = integer, INITCOND = '0'); \
         CREATE FUNCTION probe.ordinary_fn(a integer) RETURNS integer LANGUAGE sql \
           AS $$ SELECT a + 1 $$; \
         CREATE PROCEDURE probe.ordinary_proc(a integer) LANGUAGE plpgsql \
           AS $$ BEGIN NULL; END; $$;",
    );
    // pg_catalog is included alongside probe so this also exercises real,
    // live prokind = 'w' (window function) rows -- a hand-written window
    // function is not practical to construct here (module doc above:
    // PostgreSQL's windowing API is only reachable from LANGUAGE c, which
    // needs a compiled shared library); every window function this server
    // actually has is a pg_catalog-resident built-in.
    let schemas = vec![schema("probe"), schema("pg_catalog")];

    let result = control
        .runtime
        .block_on(routines::discover(&control.client, &schemas))
        .expect("routine discovery must succeed");

    let function_names: HashSet<&str> = result
        .functions
        .iter()
        .map(|(_, f)| f.name().as_str())
        .collect();
    let procedure_names: HashSet<&str> = result
        .procedures
        .iter()
        .map(|(_, p)| p.name().as_str())
        .collect();

    assert!(
        function_names.contains("ordinary_fn"),
        "an ordinary function alongside an aggregate must still be discovered"
    );
    assert!(
        procedure_names.contains("ordinary_proc"),
        "an ordinary procedure alongside an aggregate must still be discovered"
    );
    assert!(
        !function_names.contains("my_agg") && !procedure_names.contains("my_agg"),
        "a genuine CREATE AGGREGATE row must never surface as a Function or Procedure"
    );

    // Confirmed live: none of these pg_catalog names carry any prokind =
    // 'f'/'p' overload at all -- count/sum/avg are 'a' only, the rest are
    // 'w' only (dense_rank/rank additionally have an 'a' ordered-set-
    // aggregate overload), so their absence here is entirely attributable
    // to the prokind filter, not coincidence.
    for aggregate_or_window_name in [
        "count",
        "sum",
        "avg",
        "row_number",
        "rank",
        "dense_rank",
        "lag",
        "lead",
    ] {
        assert!(
            !function_names.contains(aggregate_or_window_name)
                && !procedure_names.contains(aggregate_or_window_name),
            "pg_catalog's own built-in aggregate/window function {aggregate_or_window_name} \
             must never surface as a Function or Procedure"
        );
    }
}

#[test]
fn discovers_overloaded_functions_and_procedures_as_distinct_rows_with_correctly_scoped_arguments()
{
    let (control, _container) = start_acme_container();
    control.batch_execute(
        "CREATE SCHEMA probe; \
         CREATE FUNCTION probe.calc(a integer) RETURNS integer LANGUAGE sql \
           AS $$ SELECT a $$; \
         CREATE FUNCTION probe.calc(a integer, b integer) RETURNS integer LANGUAGE sql \
           AS $$ SELECT a + b $$; \
         CREATE FUNCTION probe.calc(a text) RETURNS text LANGUAGE sql \
           AS $$ SELECT a $$; \
         CREATE PROCEDURE probe.do_thing(a integer) LANGUAGE plpgsql \
           AS $$ BEGIN NULL; END; $$; \
         CREATE PROCEDURE probe.do_thing(a integer, b text) LANGUAGE plpgsql \
           AS $$ BEGIN NULL; END; $$;",
    );
    let schemas = vec![schema("probe")];

    let result = control
        .runtime
        .block_on(routines::discover(&control.client, &schemas))
        .expect("routine discovery must succeed");

    let calc_overloads: Vec<_> = result
        .functions
        .iter()
        .filter(|(_, f)| f.name().as_str() == "calc")
        .map(|(_, f)| f)
        .collect();
    assert_eq!(
        calc_overloads.len(),
        3,
        "three overloads of calc must be discovered as three distinct rows, not collapsed by \
         name"
    );
    let mut calc_signatures: Vec<Vec<&str>> = calc_overloads
        .iter()
        .map(|f| {
            f.arguments()
                .iter()
                .map(|a| a.data_type().as_str())
                .collect()
        })
        .collect();
    calc_signatures.sort_unstable();
    assert_eq!(
        calc_signatures,
        vec![vec!["integer"], vec!["integer", "integer"], vec!["text"]],
        "each overload must keep its own, correctly-scoped argument list"
    );

    let do_thing_overloads: Vec<_> = result
        .procedures
        .iter()
        .filter(|(_, p)| p.name().as_str() == "do_thing")
        .map(|(_, p)| p)
        .collect();
    assert_eq!(
        do_thing_overloads.len(),
        2,
        "two overloads of do_thing must be discovered as two distinct rows, not collapsed by \
         name"
    );
    let mut do_thing_signatures: Vec<Vec<&str>> = do_thing_overloads
        .iter()
        .map(|p| {
            p.arguments()
                .iter()
                .map(|a| a.data_type().as_str())
                .collect()
        })
        .collect();
    do_thing_signatures.sort_unstable();
    assert_eq!(
        do_thing_signatures,
        vec![vec!["integer"], vec!["integer", "text"]],
        "each overload must keep its own, correctly-scoped argument list"
    );
}
