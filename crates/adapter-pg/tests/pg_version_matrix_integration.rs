//! Task 16's Docker-backed integration family
//! (specs/reverse-engineering/tasks.md:25: "PG 14/15/16/17 matrix
//! equivalence test") -- the enforcement mechanism `docs/adr/
//! adr-008-introspection-pg-catalog.md`'s own "Follow-ups" section names
//! ("the integration test matrix (containerized PostgreSQL 14-17, per
//! the PRD) is the enforcement mechanism for the compatibility layer")
//! and spec.md's own acceptance criterion: "Given the same reference
//! database on PG 14, 15, 16, 17, then import results are equivalent
//! (ADR-008 version layer)."
//!
//! Every sibling per-entity-kind integration file in this crate
//! (`discover_schemas_integration.rs`, `constraints_and_indexes_
//! integration.rs`, `views_and_routines_integration.rs`,
//! `triggers_sequences_rls_integration.rs`) deliberately runs against
//! `postgres:17` only, each naming this task by number as the owner of
//! proving PG 14-17 equivalence across every entity kind once every kind
//! had landed. `extract_integration.rs` (task 14) is the closest
//! structural precedent: the first, and until now the only, place this
//! crate drives the whole `PgIntrospector::extract` pipeline through a
//! real `DbSession` rather than a raw `Client` -- this file reuses that
//! same shape, parametrized over all four supported majors.
//!
//! ## What "equivalent" can and cannot mean, established live before
//! writing a single assertion (both `ExtractedSchema`/`ExtractionOutcome`
//! themselves already derive `PartialEq` -- module doc,
//! `pg_schema_core::reverse_engineering::introspector`)
//!
//! A literal `assert_eq!` between two `ExtractionOutcome`s extracted from
//! two *separate* PostgreSQL server instances -- even loaded from the
//! byte-identical `fixtures/acme.sql` -- can never hold, for three
//! independent, confirmed-live reasons, none of which is a
//! version-layer defect:
//!
//! 1. **Every entity's own `id()` is `oid`-derived and therefore
//!    instance-specific, by design.** Every `EntityId::new(format!(
//!    "<prefix>_{}", row.oid))` call across this crate's introspection
//!    modules (`views.rs`, `tables.rs`, `constraints_and_indexes.rs`,
//!    `triggers.rs`, `sequences.rs`, `rls_policies.rs`, `routines.rs`,
//!    `enum_types.rs`, `domain_types.rs`, `composite_types.rs`) mints an
//!    id from the connected server's own raw catalog `oid` --
//!    confirmed live: applying the unmodified fixture fresh to a
//!    disposable PG14 container and a disposable PG17 container assigns
//!    `sales.customers` two different `pg_class.oid` values (`17271` vs
//!    `17297`), because each container's own catalog bootstrap history
//!    differs by major version. `EntityId`'s own module doc already
//!    scopes what this means: "the algorithm that mints and stabilizes
//!    an id across re-imports ... belongs to ... task 8, not here" --
//!    identity is meaningful across re-imports of the *same* database
//!    instance, never across two independent instances. Every
//!    cross-entity pointer this crate builds (`crate::model::Reference`,
//!    used for foreign keys, trigger targets, view dependencies,
//!    partition parents) is deliberately name-based instead
//!    (`Reference`'s own module doc: "`qualifiedName` plus `external`,
//!    deliberately not `id`"), so this instance-specific-identity
//!    concern is confirmed, live, to be exactly one field wide per
//!    entity -- never a value a comparison silently depends on.
//! 2. **`pg_get_viewdef`'s own deparser text is not stable across
//!    PostgreSQL majors -- confirmed live, not merely a risk.** Applying
//!    the unmodified fixture to disposable PG14/PG15/PG16/PG17
//!    containers and reading `pg_get_viewdef(oid, true)` for every view
//!    directly is identical PG14 vs PG15, but PG16 (and PG17) render
//!    `sales.v_order_totals`'s single-relation `FROM sales.orders o`
//!    query with its table alias dropped entirely (`o.order_id` becomes
//!    plain `order_id`) -- a genuine PostgreSQL-16 ruleutils
//!    readability change to the deparser, unrelated to ADR-008's own
//!    catalog-shape version layer. `views.rs`'s own module doc already
//!    establishes the project's standing policy for exactly this
//!    reason: "real deparser text is a correctness reference, not a
//!    golden string to reproduce verbatim across every PostgreSQL point
//!    release" -- `discover`'s own integration tests assert stable
//!    substrings, never exact byte content. This file follows that same
//!    established precedent instead of re-litigating it.
//!
//! Every other deparser-derived text this crate reads
//! (`pg_get_constraintdef` for table and domain `CHECK`/foreign-key/
//! exclusion-constraint definitions, `pg_get_expr` for index predicates/
//! expressions, column defaults including a `STORED` generated column,
//! partition bounds, and RLS `USING`/`WITH CHECK` clauses,
//! `pg_get_function_sqlbody`/`pg_get_expr(proargdefaults, ...)` for
//! function bodies and argument defaults) was independently confirmed
//! live, byte-for-byte identical across all four majors for every object
//! `fixtures/acme.sql` defines -- `pg_get_indexdef` is never called by
//! this crate at all (grep-confirmed). The view-alias case above is the
//! *only* live-confirmed textual divergence this fixture produces.
//! 3. **A contrib extension's own bundled `default_version` is not
//!    guaranteed identical across PostgreSQL majors -- confirmed live,
//!    not merely a risk, by `specs/project-save-load/tasks.md` task 3
//!    (the task that added `introspection::extensions` and, with it,
//!    `ExtractionOutcome::extensions` to the dump this file compares).**
//!    `fixtures/acme.sql`'s own `citext`/`pgcrypto` install at `1.6`/`1.3`
//!    on every one of PG 14/15/16/17 alike, but `btree_gist` installs at
//!    `1.6` on PG14 and `1.7` on PG15/16/17 -- a real PostgreSQL contrib
//!    packaging change (a new `btree_gist--1.6--1.7.sql` upgrade script
//!    shipped starting with PG15's own contrib tree), confirmed live
//!    against disposable `postgres:14`/`postgres:15` containers with a
//!    bare `CREATE EXTENSION btree_gist`, nothing else installed or
//!    configured. This has nothing to do with ADR-008's catalog-shape
//!    version layer (`introspection::extensions`'s own query is
//!    unchanged, unbranched, across all four majors -- that module's own
//!    doc: "no version-specific query variant"); it is `pg_extension.
//!    extversion` faithfully reporting a real difference in what each
//!    major's own contrib tree installs by default, exactly as this
//!    layer should.
//!
//! [`normalize`] therefore elides exactly the three fields above --
//! `EntityId`'s, `Definition`'s, and `ExtensionVersion`'s own quoted
//! content -- out of a `{:#?}` dump of the whole [`ExtractionOutcome`],
//! via [`elide_quoted`], before comparing; every other field (names,
//! types, nullability, defaults, constraint/index/trigger/RLS-policy
//! shape and definitions, sequence properties, comments, cross-reference
//! `qualifiedName`s, extension `relocatable`/`installSchema`/`comment`, …)
//! is compared for real, exact equality. [`elide_quoted`]'s own
//! hermetic unit tests (`normalization_tests`, below) prove it neither
//! under- nor over-elides on synthetic input, so the live matrix
//! assertions below rest on independently-verified normalization logic,
//! not on trusting the live containers alone to agree by coincidence.
//!
//! ## The open question this task was asked to settle live: is the
//! acme-fixture matrix alone enough, or does closing this task also need
//! a small, targeted PG15+-feature live check?
//!
//! `fixtures/acme.sql` carries no PG15+-exclusive syntax (confirmed:
//! zero matches for `NULLS NOT DISTINCT`, `security_invoker`, or an
//! `ON DELETE SET NULL/DEFAULT (column-list)`), so running it unmodified
//! across the matrix exercises only the *shared* pg_catalog surface --
//! every version-gated field resolves to the same absent/default value
//! on every major, which is a weaker claim than "the version layer is
//! correct" even though it *is* spec.md's literal acceptance criterion
//! ("the same reference database ... import results are equivalent").
//! This crate has exactly two independent version-gated query pairs
//! (task brief's own grounding, cross-checked here): [`constraints_and_
//! indexes`]'s `supports_pg15_catalog_additions`, gating
//! `INDEXES_QUERY_V15_PLUS`/`_V14` (a table index's own `nulls_not_
//! distinct`) and `CONSTRAINT_DELETE_SET_COLUMNS_QUERY` (a foreign key's
//! `on_delete` column list); and [`views`]'s own separate `select_
//! matview_indexes_query`, gating `MATVIEW_INDEXES_QUERY_V15_PLUS`/`_V14`
//! (a materialized view's own index `nulls_not_distinct`) -- a second,
//! independent query pair (module doc, "Materialized view indexes: a
//! fresh, matview-scoped query, not `super::constraints_and_indexes`
//! reused"), not a caller of the first predicate.
//!
//! Live-confirmed facts settle what else is actually needed, for each
//! pair in turn:
//!
//! - **This crate has never run any introspection query against a real
//!   PG14, PG15, or PG16 server before this file.** Every sibling
//!   integration file in this crate (grep-confirmed across
//!   `tests/*.rs`) uses `postgres:17` exclusively for anything beyond
//!   plain connection-level version reporting
//!   (`postgres_integration.rs`/`open_session_integration.rs`'s own
//!   `rstest` matrices, which never call any `introspection::*::discover`
//!   function). So [`extracting_the_acme_fixture_produces_equivalent_
//!   models_across_pg_14_through_17`] below is the first live proof that
//!   [`constraints_and_indexes::INDEXES_QUERY_V14`]'s literal-`false`
//!   substitution for `indnullsnotdistinct` and [`views::
//!   MATVIEW_INDEXES_QUERY_V14`]'s equivalent are valid SQL against a
//!   genuine PG14 catalog at all -- not merely that `select_indexes_
//!   query`/`select_matview_indexes_query` (both already unit-tested in
//!   isolation) *choose* that branch. This alone closes the literal gap
//!   the task brief raised, for the whole shared surface the fixture
//!   exercises.
//! - **Task 12's own `constraints_and_indexes_integration.rs` already
//!   proves the table-index/foreign-key half live** --
//!   `a_unique_constraint_with_nulls_not_distinct_round_trips`/
//!   `a_foreign_key_on_delete_set_null_with_a_column_list_round_trips`
//!   already exercise `INDEXES_QUERY_V15_PLUS`/`CONSTRAINT_DELETE_SET_
//!   COLUMNS_QUERY` end to end and assert a real non-default value,
//!   against a live `postgres:17` container. Since `supports_pg15_
//!   catalog_additions` is a single `catalog_version >= CatalogVersion::
//!   V15` predicate with exactly one query variant shared by
//!   V15/V16/V17 -- there is no separate V16 or V17 query text to prove
//!   differently -- re-running the identical probe against a PG16 or
//!   PG17 container again would exercise the exact same code path task
//!   12 already proved, not a new one. The one genuinely unverified
//!   point on that branch is its *introduction floor*: PG15 itself,
//!   never yet touched by any live query in this crate.
//! - **No existing test anywhere in this crate exercises the matview-
//!   index half at all** (grep-confirmed: `nulls_not_distinct` never
//!   appears with a `true` expectation in `views_and_routines_
//!   integration.rs`, and `fixtures/acme.sql` itself carries no matview
//!   index with the modifier). `select_matview_indexes_query`'s own
//!   pure-selector branch is unit-tested in isolation
//!   (`views.rs`'s own `select_matview_indexes_query_*` tests), the same
//!   shape task 12's own unit tests give `select_indexes_query` -- but
//!   until this file, nothing had ever sent `MATVIEW_INDEXES_QUERY_V15_
//!   PLUS` itself to a live server and read back a real, non-default
//!   `nulls_not_distinct`. Because this predicate is likewise a single
//!   `catalog_version >= CatalogVersion::V15` gate with one shared
//!   V15/V16/V17 variant, proving it once at PG15 -- the same
//!   introduction floor as the table-index case -- is a complete proof
//!   for the whole V15-plus range, mirroring the table-index case's own
//!   reasoning above exactly.
//!
//! [`nulls_not_distinct_and_on_delete_set_null_produce_real_values_on_
//! their_pg15_introduction_floor`] closes the residual gap on the first
//! (table-index/foreign-key) pair -- the same two probe cases task 12
//! already established, run once more against a PG15 container instead
//! of PG17, proving the shared V15-plus branch holds at the version
//! where PostgreSQL first introduced both catalog columns, not only at
//! the newest major task 12 happened to use.
//! [`a_matviews_own_unique_index_with_nulls_not_distinct_produces_a_
//! real_value_on_its_pg15_introduction_floor`] closes the second,
//! independent gap on the matview-index pair, at the same PG15
//! introduction floor. Together with the acme-fixture matrix, this
//! fully closes the task: the shared surface is proven equivalent end
//! to end across all four majors, live, for the first time; both
//! version-gated query pairs are proven correct live at both ends of
//! their PG15-plus range (introduction floor here for both, newest
//! major already covered by task 12 for the first).
//!
//! ## Hermetic vs. Docker-gated split, unlike every sibling file's own
//! whole-file `#![cfg(feature = "postgres-integration-tests")]`
//!
//! [`elide_quoted`] is pure string logic with no PostgreSQL dependency
//! at all -- unlike every other helper this crate's integration files
//! define, it is worth unit-testing on its own, hermetically
//! (docs/standards/TESTING.md: "Fast loop stays fast" -- container-
//! backed tests are gated so the default loop stays fast; a helper that
//! needs no container should not be swept behind that gate only because
//! it happens to live in the same file as helpers that do). So this file
//! gates only the container-dependent items, in their own `docker_gated`
//! module, rather than the whole file the way every sibling integration
//! file does.
//!
//! ## Deparsed text and the session's string setting
//!
//! [`backslash_terminated_literals_import_exactly_under_both_string_settings_on_pg_14_through_17`]
//! imports a schema whose CHECK, domain-check, partition-key, index-list
//! and trigger `WHEN` texts end a literal in a backslash and carry a later
//! `--`, on all four majors under `standard_conforming_strings = on` (the
//! default) and database-level `off`. `introspection::paren_text` reads
//! ordinary `'...'` strings in standard-conforming form only; that is
//! exact under either setting because PostgreSQL's deparser doubles every
//! `'` (and, under `off`, every `\`) in a rendered literal.
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests
//! ```

/// Replaces every `TypeName("...")` occurrence of `type_name` in `dump`
/// (the shape `#[derive(Debug)]` renders a single-field tuple struct
/// wrapping a `String`, e.g. `EntityId("vw_16412")` or
/// `Definition("SELECT ...")`) with `TypeName(<elided>)`, walking the
/// quoted content byte-by-byte so a backslash-escaped quote inside it
/// (`derive(Debug)`'s own escaping of a `"` or `\` a raw SQL string may
/// itself contain) never terminates the scan early -- module doc above,
/// "What 'equivalent' can and cannot mean".
///
/// The `marker` match itself is a plain, non-word-boundary-anchored
/// substring search: a future single-field tuple-struct wrapper type
/// whose own name happens to end in `type_name` (e.g. a hypothetical
/// `TableDefinition` ending in `Definition`) would be over-elided too,
/// since `"TableDefinition(\""` contains `"Definition(\""` as a
/// substring. Not a live bug today -- confirmed: `EntityId`, `Definition`,
/// and `ExtensionVersion` (added by `specs/project-save-load/tasks.md`
/// task 3) are the only single-field-tuple-struct wrapper types this
/// file's dumps ever contain, and none of their names is a suffix of
/// another's -- but a future caller adding a colliding type name should
/// anchor the match instead of assuming this function already does.
fn elide_quoted(dump: &str, type_name: &str) -> String {
    let marker = format!("{type_name}(\"");
    let mut result = String::with_capacity(dump.len());
    let mut rest = dump;

    while let Some(start) = rest.find(marker.as_str()) {
        result.push_str(&rest[..start]);
        result.push_str(type_name);
        result.push_str("(<elided>)");

        let after_marker = &rest[start + marker.len()..];
        let mut escaped = false;
        let mut closing_quote_at = None;
        for (idx, ch) in after_marker.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '"' => {
                    closing_quote_at = Some(idx);
                    break;
                }
                _ => {}
            }
        }
        let closing_quote_at = closing_quote_at.unwrap_or_else(|| {
            panic!(
                "unterminated {type_name}(\"...\") in a derive(Debug) dump -- this is always \
                 well-formed, so an unterminated match means elide_quoted itself is broken"
            )
        });
        let after_closing_quote = &after_marker[closing_quote_at + 1..];
        debug_assert!(
            after_closing_quote.starts_with(')'),
            "derive(Debug) always closes a tuple struct with ')' immediately after its closing \
             quote"
        );
        rest = &after_closing_quote[1..];
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod normalization_tests {
    use super::elide_quoted;

    #[test]
    fn elides_a_single_occurrence() {
        let dump = r#"EntityId("vw_16412")"#;
        assert_eq!(elide_quoted(dump, "EntityId"), "EntityId(<elided>)");
    }

    #[test]
    fn elides_every_occurrence_and_leaves_surrounding_content_intact() {
        let dump =
            r#"Table { id: EntityId("tbl_1"), columns: [Column { id: EntityId("col_1_1") }] }"#;
        assert_eq!(
            elide_quoted(dump, "EntityId"),
            "Table { id: EntityId(<elided>), columns: [Column { id: EntityId(<elided>) }] }"
        );
    }

    #[test]
    fn leaves_a_different_type_name_untouched() {
        let dump = r#"Definition("SELECT 1"), EntityId("tbl_1")"#;
        assert_eq!(
            elide_quoted(dump, "EntityId"),
            r#"Definition("SELECT 1"), EntityId(<elided>)"#
        );
    }

    #[test]
    fn tolerates_an_escaped_quote_inside_the_content_without_terminating_early() {
        // derive(Debug) escapes a literal `"` inside the wrapped String as
        // `\"` -- the exact shape a deparsed SQL string containing a
        // double-quoted identifier would produce.
        let dump = r#"Definition("SELECT \"weird col\" FROM t"), EntityId("tbl_1")"#;
        assert_eq!(
            elide_quoted(dump, "Definition"),
            r#"Definition(<elided>), EntityId("tbl_1")"#
        );
    }

    #[test]
    fn tolerates_embedded_newlines_and_backslashes_in_the_content() {
        let dump = "Definition(\"SELECT a,\\n    b\\nFROM t\")";
        assert_eq!(elide_quoted(dump, "Definition"), "Definition(<elided>)");
    }

    #[test]
    fn two_dumps_that_differ_only_in_elided_content_normalize_identically() {
        let pg_a =
            r#"View { id: EntityId("vw_16412"), definition: Definition("SELECT o.x FROM t o") }"#;
        let pg_b = r#"View { id: EntityId("vw_9001"), definition: Definition("SELECT x FROM t") }"#;
        let normalize = |dump: &str| elide_quoted(&elide_quoted(dump, "EntityId"), "Definition");
        assert_eq!(normalize(pg_a), normalize(pg_b));
    }

    #[test]
    fn two_dumps_differing_only_in_a_contrib_extensions_own_default_version_normalize_identically()
    {
        // The real, live-confirmed finding this task added (module doc
        // above): btree_gist installs at 1.6 on PG14 and 1.7 on
        // PG15/16/17 -- a permanent regression guard so this specific
        // case, once it broke `extracting_the_acme_fixture_produces_
        // equivalent_models_across_pg_14_through_17` live, never breaks
        // it again silently.
        let pg14 = r#"Extension { id: EntityId("ext_1"), name: ObjectName("btree_gist"), version: ExtensionVersion("1.6") }"#;
        let pg15 = r#"Extension { id: EntityId("ext_2"), name: ObjectName("btree_gist"), version: ExtensionVersion("1.7") }"#;
        let normalize = |dump: &str| {
            let dump = elide_quoted(dump, "EntityId");
            elide_quoted(&dump, "ExtensionVersion")
        };
        assert_eq!(normalize(pg14), normalize(pg15));
    }

    #[test]
    fn two_dumps_that_differ_in_a_real_field_stay_different() {
        let pg_a = r#"Column { id: EntityId("col_1"), nullable: true }"#;
        let pg_b = r#"Column { id: EntityId("col_2"), nullable: false }"#;
        let normalize = |dump: &str| elide_quoted(dump, "EntityId");
        assert_ne!(normalize(pg_a), normalize(pg_b));
    }

    #[test]
    fn a_dump_with_no_occurrence_is_returned_unchanged() {
        let dump = "Sequence { increment: 1 }";
        assert_eq!(elide_quoted(dump, "EntityId"), dump);
    }
}

#[cfg(feature = "postgres-integration-tests")]
mod docker_gated {
    use std::sync::mpsc;
    use std::time::Duration;

    use adapter_pg::introspection::version::CatalogVersion;
    use adapter_pg::introspection::{constraints_and_indexes, tables, views};
    use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
    use pg_schema_core::connection::{
        ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
    };
    use pg_schema_core::model::{
        ColumnOrExpression, ConstraintKind, MaterializedView, ObjectName, PartitionStrategy,
        ReferentialAction, Table,
    };
    use pg_schema_core::ports::{DbGateway, DbSession, Secret};
    use pg_schema_core::reverse_engineering::{ExtractionCallbacks, ExtractionOutcome};
    use testcontainers::ImageExt;
    use testcontainers::runners::SyncRunner;
    use testcontainers_modules::postgres::Postgres;

    use super::elide_quoted;

    /// Generous bound for a real (if local) Docker container -- mirrors
    /// `extract_integration.rs`'s own `TEST_BOUND`.
    const TEST_BOUND: Duration = Duration::from_secs(60);

    /// The unmodified fixture (AGENTS.md's `fixtures/` row).
    const ACME_FIXTURE: &str = include_str!("../../../fixtures/acme.sql");

    fn definition(host: &str, port: u16) -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new("pg-version-matrix-integration-test").unwrap(),
            Host::new(host).unwrap(),
            Port::new(port).unwrap(),
            DatabaseName::new("postgres").unwrap(),
            Username::new("postgres").unwrap(),
            TlsMode::Disable,
        )
    }

    /// Drives one `open_session` call to completion -- mirrors
    /// `extract_integration.rs`'s own helper of the same shape.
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

    /// The same "control connection" idiom every sibling integration file
    /// in this crate uses, here only to apply the fixture (or a throwaway
    /// probe schema) before a real session is opened.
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

    /// Starts a disposable `postgres:<tag>` container and applies the
    /// unmodified fixture -- the same shape `extract_integration.rs`'s own
    /// `start_acme_container` uses, parametrized over the major version
    /// this task owns proving equivalence across.
    fn start_acme_container(tag: &str) -> (String, u16, testcontainers::Container<Postgres>) {
        let container = Postgres::default()
            .with_tag(tag)
            .start()
            .expect("start the disposable postgres container");
        let host = container.get_host().unwrap().to_string();
        let port = container.get_host_port_ipv4(5432).unwrap();
        Control::connect(&host, port).batch_execute(ACME_FIXTURE);
        (host, port, container)
    }

    /// Starts a disposable `postgres:<tag>` container without applying the
    /// fixture -- same shape as [`start_acme_container`], minus the
    /// `Control::connect(...).batch_execute(ACME_FIXTURE)` step, for the
    /// two PG15-floor probe tests below that create and discover only
    /// their own throwaway `probe` schema and never read acme fixture
    /// content. `triggers_sequences_rls_integration.rs`'s own
    /// `start_acme_container`/`start_bare_container` pair is this crate's
    /// existing precedent for the same split.
    fn start_bare_container(tag: &str) -> (String, u16, testcontainers::Container<Postgres>) {
        let container = Postgres::default()
            .with_tag(tag)
            .start()
            .expect("start the disposable postgres container");
        let host = container.get_host().unwrap().to_string();
        let port = container.get_host_port_ipv4(5432).unwrap();
        (host, port, container)
    }

    /// Drives one `extract` call to completion -- mirrors
    /// `extract_integration.rs`'s own `run_extract`, minus progress-event
    /// capture (module doc above: this file's assertions concern the
    /// final outcome only).
    fn run_extract(
        introspector: &PgIntrospector,
        session: &dyn DbSession,
        schemas: &[ObjectName],
    ) -> ExtractionOutcome {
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
            .expect("extract must succeed against a healthy container")
    }

    /// Every fixture schema, in a fixed order every container is queried
    /// with identically -- `extract`'s own contract assembles schemas "in
    /// the order the selection was given" (`extract_integration.rs`'s own
    /// test of that contract), so a fixed order here is what makes the
    /// four containers' own outcomes comparable at all.
    fn acme_schemas() -> Vec<ObjectName> {
        vec![
            schema("audit"),
            schema("hr"),
            schema("inventory"),
            schema("sales"),
        ]
    }

    /// Extracts the unmodified fixture from a fresh `postgres:<tag>`
    /// container through the real `PgIntrospector::extract` pipeline
    /// (module doc above: the first live exercise of every version-gated
    /// query branch this task owns proving).
    fn extract_from(tag: &str) -> ExtractionOutcome {
        let (host, port, _container) = start_acme_container(tag);
        let gateway = TokioPostgresDbGateway::new().unwrap();
        let introspector = PgIntrospector::new().unwrap();
        let session = open_session(&gateway, &definition(&host, port));

        let outcome = run_extract(&introspector, session.as_ref(), &acme_schemas());

        gateway.disconnect(session);
        outcome
    }

    /// [`elide_quoted`], applied for all three fields this module's own
    /// doc names -- module doc above, "What 'equivalent' can and cannot
    /// mean". Uses `{:?}` (compact), not `{:#?}` (pretty): the pretty form
    /// spreads a tuple struct's own field onto its own indented line
    /// (`EntityId(\n    "tbl_1",\n)`), which [`elide_quoted`]'s own
    /// `TypeName("` marker does not match -- the compact form's
    /// `EntityId("tbl_1")` is exactly the shape [`elide_quoted`]'s own
    /// hermetic tests fix. `assert_eq!`'s own failure output prints a
    /// `String`'s `Debug` form regardless (escaped to one line either
    /// way), so compact costs nothing in practice.
    fn normalize(outcome: &ExtractionOutcome) -> String {
        let dump = format!("{outcome:?}");
        let dump = elide_quoted(&dump, "EntityId");
        let dump = elide_quoted(&dump, "Definition");
        elide_quoted(&dump, "ExtensionVersion")
    }

    #[test]
    fn extracting_the_acme_fixture_produces_equivalent_models_across_pg_14_through_17() {
        let pg14 = normalize(&extract_from("14"));
        let pg15 = normalize(&extract_from("15"));
        let pg16 = normalize(&extract_from("16"));
        let pg17 = normalize(&extract_from("17"));

        assert!(
            !pg14.is_empty() && pg14.contains("customers") && pg14.contains("orders"),
            "sanity check: the normalized dump must still carry real structural content, not \
             have been emptied by normalization itself"
        );

        assert_eq!(
            pg14, pg15,
            "PG14 and PG15 extraction of the unmodified acme fixture must be structurally \
             equivalent, once each entity's own instance-specific EntityId and each view's own \
             pg_get_viewdef text are elided (module doc: \"What 'equivalent' can and cannot \
             mean\")"
        );
        assert_eq!(
            pg14, pg16,
            "PG14 and PG16 extraction of the unmodified acme fixture must be structurally \
             equivalent (same elision rationale as the PG14/PG15 assertion above)"
        );
        assert_eq!(
            pg14, pg17,
            "PG14 and PG17 extraction of the unmodified acme fixture must be structurally \
             equivalent (same elision rationale as the PG14/PG15 assertion above)"
        );
    }

    fn discover_tables_on(
        control: &Control,
        catalog_version: CatalogVersion,
        schemas: &[ObjectName],
    ) -> Vec<(ObjectName, Table)> {
        let bare_tables = control
            .runtime
            .block_on(tables::discover(&control.client, schemas))
            .expect("table discovery must succeed");
        control
            .runtime
            .block_on(constraints_and_indexes::discover(
                &control.client,
                schemas,
                catalog_version,
                bare_tables,
            ))
            .expect("constraint/index discovery must succeed")
    }

    #[test]
    fn nulls_not_distinct_and_on_delete_set_null_produce_real_values_on_their_pg15_introduction_floor()
     {
        // Module doc above, "The open question this task was asked to
        // settle live": `constraints_and_indexes_integration.rs` (task
        // 12) already proves this same pair of PG15+-only cases live
        // against postgres:17; this test closes the one residual gap --
        // the identical shared-query-variant branch, proven once more at
        // PG15 itself, the version PostgreSQL introduced both
        // `indnullsnotdistinct` and `confdelsetcols` in.
        let (host, port, _container) = start_bare_container("15");
        let control = Control::connect(&host, port);
        control.batch_execute(
            "CREATE SCHEMA probe; \
             CREATE TABLE probe.parent (a integer, b integer, PRIMARY KEY (a, b)); \
             CREATE TABLE probe.child ( \
               a integer, b integer, \
               FOREIGN KEY (a, b) REFERENCES probe.parent (a, b) ON DELETE SET NULL (a) \
             ); \
             CREATE TABLE probe.t (val integer, CONSTRAINT t_uniq UNIQUE NULLS NOT DISTINCT (val));",
        );

        let tables = discover_tables_on(&control, CatalogVersion::V15, &[schema("probe")]);

        let t = tables
            .iter()
            .find(|(_, table)| table.name().as_str() == "t")
            .map(|(_, table)| table)
            .expect("probe.t must be present");
        let unique = t
            .constraints()
            .iter()
            .find(|c| matches!(c.kind(), ConstraintKind::Unique { .. }))
            .expect("probe.t must carry its own unique constraint");
        match unique.kind() {
            ConstraintKind::Unique {
                nulls_not_distinct, ..
            } => assert!(
                *nulls_not_distinct,
                "NULLS NOT DISTINCT must round-trip as true on a PG15 server, not only on PG17"
            ),
            other => panic!("expected a Unique constraint, found {other:?}"),
        }

        let child = tables
            .iter()
            .find(|(_, table)| table.name().as_str() == "child")
            .map(|(_, table)| table)
            .expect("probe.child must be present");
        let fk = child
            .constraints()
            .iter()
            .find(|c| matches!(c.kind(), ConstraintKind::ForeignKey { .. }))
            .expect("probe.child must carry its own foreign key");
        match fk.kind() {
            ConstraintKind::ForeignKey { on_delete, .. } => {
                assert_eq!(on_delete.action(), ReferentialAction::SetNull);
                assert_eq!(
                    on_delete.set_columns(),
                    Some(&["a".to_string()][..]),
                    "the column-list refinement must round-trip on a PG15 server, not only on \
                     PG17"
                );
            }
            other => panic!("expected a ForeignKey constraint, found {other:?}"),
        }
    }

    /// Mirrors [`discover_tables_on`], for [`views::discover`]'s own
    /// materialized-view half -- module doc above, "No existing test
    /// anywhere in this crate exercises the matview-index half at all".
    fn discover_matviews_on(
        control: &Control,
        catalog_version: CatalogVersion,
        schemas: &[ObjectName],
    ) -> Vec<(ObjectName, MaterializedView)> {
        control
            .runtime
            .block_on(views::discover(&control.client, schemas, catalog_version))
            .expect("view/materialized-view discovery must succeed")
            .materialized_views
    }

    #[test]
    fn a_matviews_own_unique_index_with_nulls_not_distinct_produces_a_real_value_on_its_pg15_introduction_floor()
     {
        // Module doc above, "The open question this task was asked to
        // settle live": `views.rs` defines its own, separate
        // `select_matview_indexes_query` version gate -- not a caller of
        // `constraints_and_indexes::supports_pg15_catalog_additions` --
        // so the residual gap closed above for ordinary-table indexes
        // does not, by itself, prove this second, independent V15-plus
        // query text. This test is that missing proof, at the same PG15
        // introduction floor.
        let (host, port, _container) = start_bare_container("15");
        let control = Control::connect(&host, port);
        control.batch_execute(
            "CREATE SCHEMA probe; \
             CREATE TABLE probe.t (val integer); \
             CREATE MATERIALIZED VIEW probe.mv AS SELECT val FROM probe.t; \
             CREATE UNIQUE INDEX mv_val_idx ON probe.mv (val) NULLS NOT DISTINCT;",
        );

        let matviews = discover_matviews_on(&control, CatalogVersion::V15, &[schema("probe")]);
        let mv = matviews
            .iter()
            .find(|(_, mv)| mv.name().as_str() == "mv")
            .map(|(_, mv)| mv)
            .expect("probe.mv must be present");
        let index = mv
            .indexes()
            .iter()
            .find(|i| i.name().as_str() == "mv_val_idx")
            .expect("probe.mv must carry its own unique index");
        assert!(
            index.nulls_not_distinct(),
            "NULLS NOT DISTINCT on a materialized view's own index must round-trip as true on \
             a PG15 server, proving views.rs's own separate V15-plus query text, not only \
             constraints_and_indexes.rs's"
        );
    }
    /// Query helper for the oracle reads below: every column is cast to
    /// `text` by the caller.
    impl Control {
        fn texts(&self, sql: &str) -> Vec<Vec<String>> {
            self.runtime
                .block_on(self.client.query(sql, &[]))
                .expect("oracle query must succeed")
                .iter()
                .map(|row| {
                    (0..row.len())
                        .map(|i| row.get::<_, Option<String>>(i).unwrap_or_default())
                        .collect()
                })
                .collect()
        }

        fn text(&self, sql: &str) -> String {
            self.texts(sql)
                .into_iter()
                .next()
                .and_then(|row| row.into_iter().next())
                .unwrap_or_else(|| panic!("oracle query returned no row: {sql}"))
        }
    }

    /// Literals that end in a backslash, carry a `--`, or hold a delimiter
    /// (`)`, `(`, `,`) inside a quote, in CHECK, domain, partition-key,
    /// index-list and trigger `WHEN` texts, plus a balanced `ARRAY[...]`
    /// inside a CHECK. The objects are created under the default
    /// `standard_conforming_strings = on`, so their literals below are
    /// standard-form SQL.
    const BACKSLASH_LITERAL_SCHEMA: &str = r#"
        CREATE SCHEMA rv;
        CREATE FUNCTION rv.audit() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$;
        CREATE TABLE rv.t ("a,b" text, "c)d" text, name text, path text, note text);
        ALTER TABLE rv.t ADD CONSTRAINT c_valid
            CHECK (position('\' in name) = 0 AND name NOT LIKE '%--%');
        ALTER TABLE rv.t ADD CONSTRAINT c_not_valid
            CHECK (position('\' in name) = 0 AND name NOT LIKE '%--%') NOT VALID;
        ALTER TABLE rv.t ADD CONSTRAINT c_no_inherit
            CHECK (position('\' in name) = 0 AND name NOT LIKE '%--%') NO INHERIT;
        ALTER TABLE rv.t ADD CONSTRAINT c_path
            CHECK (path LIKE '%\' AND note NOT LIKE '%--%');
        ALTER TABLE rv.t ADD CONSTRAINT c_delims
            CHECK (name <> ')' AND path <> ',' AND "a,b" <> '(' AND "c)d" <> '\');
        ALTER TABLE rv.t ADD CONSTRAINT c_array
            CHECK (name = ANY (ARRAY['\', '--', 'x)']));
        CREATE DOMAIN rv.d AS text CHECK (strpos(VALUE, '\') = 0 AND VALUE <> '--');
        ALTER DOMAIN rv.d ADD CONSTRAINT d_not_valid
            CHECK (VALUE <> '\' AND VALUE <> '--x') NOT VALID;
        CREATE TABLE rv.p_range1 (a text, b text)
            PARTITION BY RANGE (replace(a, '\', '/'), ((b || '--')));
        CREATE TABLE rv.p_range2 (a text, b text)
            PARTITION BY RANGE (((a || '\')), b, ((b || '-- x')));
        CREATE TABLE rv.p_range3 (a text, b text)
            PARTITION BY RANGE (((a || '\')), ((b || '--')), a);
        CREATE TABLE rv.p_hash (a text, b text)
            PARTITION BY HASH (((a <> '\')), ((b <> '--')));
        CREATE TABLE rv.p_list (a text, b text) PARTITION BY LIST (((a || '\')));
        CREATE TABLE rv.p_quoted ("a,b" text, "c)d" text)
            PARTITION BY RANGE ("a,b", "c)d");
        CREATE TABLE rv.p_delims (a text, b text)
            PARTITION BY RANGE (((a || ')')), ((b || ',')), a);
        CREATE INDEX ix_two ON rv.t ((name || '\'), (note || '--'), lower(name), note);
        CREATE INDEX ix_delims ON rv.t ((name || ')'), (note || ','));
        CREATE MATERIALIZED VIEW rv.mv AS SELECT name, note FROM rv.t;
        CREATE INDEX mv_ix ON rv.mv ((name || '\'), (note || '--'));
        CREATE TRIGGER t_position BEFORE INSERT ON rv.t FOR EACH ROW
            WHEN (position('\' in new.name) > 0) EXECUTE FUNCTION rv.audit('--strict');
        CREATE TRIGGER t_compare BEFORE INSERT ON rv.t FOR EACH ROW
            WHEN (new.name <> '\' AND new.name !~ '--') EXECUTE FUNCTION rv.audit();
        CREATE TRIGGER t_delims BEFORE INSERT ON rv.t FOR EACH ROW
            WHEN (new.name <> ')' AND new.note <> ',') EXECUTE FUNCTION rv.audit(',)');
    "#;

    /// Partition parents, with the column list a clone needs and the
    /// element count the schema above constructs.
    const PARTITION_PARENTS: [(&str, &str, usize); 7] = [
        ("p_range1", "a text, b text", 2),
        ("p_range2", "a text, b text", 3),
        ("p_range3", "a text, b text", 3),
        ("p_hash", "a text, b text", 2),
        ("p_list", "a text, b text", 1),
        ("p_quoted", r#""a,b" text, "c)d" text"#, 2),
        ("p_delims", "a text, b text", 3),
    ];

    /// `(trigger name, arguments the schema above passes it)`; the `WHEN`
    /// clause text comes from the extracted model.
    const TRIGGERS: [(&str, &[&str]); 3] = [
        ("t_position", &["--strict"]),
        ("t_compare", &[]),
        ("t_delims", &[",)"]),
    ];

    fn literal(text: &str) -> String {
        format!("'{}'", text.replace('\'', "''"))
    }

    fn assert_backslash_literals_import_exactly(tag: &str, host: &str, port: u16, setting: &str) {
        let context = format!("postgres:{tag}, standard_conforming_strings = {setting}");
        let control = Control::connect(host, port);
        assert_eq!(
            control.text("SHOW standard_conforming_strings"),
            setting,
            "{context}: the leg's session setting"
        );

        let gateway = TokioPostgresDbGateway::new().unwrap();
        let introspector = PgIntrospector::new().unwrap();
        let session = open_session(&gateway, &definition(host, port));
        let outcome = run_extract(&introspector, session.as_ref(), &[schema("rv")]);
        gateway.disconnect(session);

        let extracted = outcome
            .schemas()
            .iter()
            .find(|extracted| extracted.name().as_str() == "rv")
            .expect("schema rv must be extracted");
        let table = |name: &str| {
            extracted
                .tables()
                .iter()
                .find(|table| table.name().as_str() == name)
                .unwrap_or_else(|| panic!("{context}: table {name} must be extracted"))
        };

        // Table CHECKs: the expression equals `pg_get_expr(conbin, conrelid, true)`.
        let t = table("t");
        let mut checks = 0;
        for constraint in t.constraints() {
            let ConstraintKind::Check(details) = constraint.kind() else {
                continue;
            };
            let name = constraint.name().as_str();
            let expected = control.text(&format!(
                "SELECT pg_get_expr(conbin, conrelid, true) FROM pg_constraint \
                 WHERE conrelid = 'rv.t'::regclass AND conname = {}",
                literal(name)
            ));
            assert_eq!(details.expression(), expected, "{context}: check {name}");
            assert_eq!(
                details.not_valid(),
                name == "c_not_valid",
                "{context}: check {name} notValid"
            );
            assert_eq!(
                details.no_inherit(),
                name == "c_no_inherit",
                "{context}: check {name} noInherit"
            );
            checks += 1;
        }
        assert_eq!(checks, 6, "{context}: table check count");

        // Domain CHECKs.
        let domain = extracted
            .domain_types()
            .iter()
            .find(|domain| domain.name().as_str() == "d")
            .expect("domain rv.d must be extracted");
        assert_eq!(
            domain.check_constraints().len(),
            2,
            "{context}: domain checks"
        );
        for check in domain.check_constraints() {
            let name = check.name().expect("every domain check is named").as_str();
            let expected = control.text(&format!(
                "SELECT pg_get_expr(conbin, 0, true) FROM pg_constraint \
                 WHERE contypid = 'rv.d'::regtype AND conname = {}",
                literal(name)
            ));
            assert_eq!(
                check.expression(),
                expected,
                "{context}: domain check {name}"
            );
            assert_eq!(
                check.not_valid(),
                name == "d_not_valid",
                "{context}: {name}"
            );
        }

        // Partition keys: constructed element count, and a byte-identical recreate.
        for (name, columns, elements) in PARTITION_PARENTS {
            let partitioning = table(name)
                .partitioning()
                .unwrap_or_else(|| panic!("{context}: {name} must be partitioned"));
            assert_eq!(
                partitioning.key().len(),
                elements,
                "{context}: {name} key: {:?}",
                partitioning.key()
            );
            let strategy = match partitioning.strategy() {
                PartitionStrategy::Range => "RANGE",
                PartitionStrategy::List => "LIST",
                PartitionStrategy::Hash => "HASH",
            };
            let clone = format!("{name}_clone");
            control.batch_execute(&format!(
                "CREATE TABLE rv.{clone} ({columns}) PARTITION BY {strategy} ({})",
                partitioning.key().join(", ")
            ));
            let original =
                control.text(&format!("SELECT pg_get_partkeydef('rv.{name}'::regclass)"));
            let recreated =
                control.text(&format!("SELECT pg_get_partkeydef('rv.{clone}'::regclass)"));
            assert_eq!(recreated, original, "{context}: {name} key recreate");
        }

        // Index expression lists, table and materialized view: per-column recreate.
        let matview = extracted
            .materialized_views()
            .iter()
            .find(|matview| matview.name().as_str() == "mv")
            .expect("rv.mv must be extracted");
        let index_cases = [
            ("ix_two", "t", t.indexes(), 4usize),
            ("ix_delims", "t", t.indexes(), 2),
            ("mv_ix", "mv", matview.indexes(), 2),
        ];
        for (index_name, relation, indexes, columns) in index_cases {
            let index = indexes
                .iter()
                .find(|index| index.name().as_str() == index_name)
                .unwrap_or_else(|| panic!("{context}: index {index_name} must be extracted"));
            assert_eq!(
                index.columns().len(),
                columns,
                "{context}: {index_name} columns"
            );
            let targets: Vec<String> = index
                .columns()
                .iter()
                .map(|column| match column.target() {
                    ColumnOrExpression::Column(name) => format!(r#""{name}""#),
                    ColumnOrExpression::Expression(text) => format!("({text})"),
                })
                .collect();
            let clone = format!("{index_name}_clone");
            control.batch_execute(&format!(
                "CREATE INDEX {clone} ON rv.{relation} ({})",
                targets.join(", ")
            ));
            for n in 1..=columns {
                let original = control.text(&format!(
                    "SELECT pg_get_indexdef('rv.{index_name}'::regclass, {n}, false)"
                ));
                let recreated = control.text(&format!(
                    "SELECT pg_get_indexdef('rv.{clone}'::regclass, {n}, false)"
                ));
                assert_eq!(recreated, original, "{context}: {index_name} column {n}");
            }
        }

        // Trigger WHEN clauses: present, and a clone built from them deparses alike.
        control.batch_execute(
            "CREATE TABLE rv.tc (\"a,b\" text, \"c)d\" text, name text, path text, note text)",
        );
        for (name, arguments) in TRIGGERS {
            let trigger = t
                .triggers()
                .iter()
                .find(|trigger| trigger.name().as_str() == name)
                .unwrap_or_else(|| panic!("{context}: trigger {name} must be extracted"));
            assert_eq!(
                trigger.arguments(),
                arguments,
                "{context}: {name} arguments"
            );
            let when = trigger
                .when_expression()
                .unwrap_or_else(|| panic!("{context}: trigger {name} must carry its WHEN clause"));
            let rendered: Vec<String> =
                arguments.iter().map(|argument| literal(argument)).collect();
            control.batch_execute(&format!(
                "CREATE TRIGGER {name}_clone BEFORE INSERT ON rv.tc FOR EACH ROW \
                 WHEN ({when}) EXECUTE FUNCTION rv.audit({})",
                rendered.join(", ")
            ));
            let original = control.text(&format!(
                "SELECT pg_get_triggerdef(oid, true) FROM pg_trigger \
                 WHERE tgrelid = 'rv.t'::regclass AND tgname = {}",
                literal(name)
            ));
            let recreated = control.text(&format!(
                "SELECT pg_get_triggerdef(oid, true) FROM pg_trigger \
                 WHERE tgrelid = 'rv.tc'::regclass AND tgname = {}",
                literal(&format!("{name}_clone"))
            ));
            assert_eq!(
                recreated,
                original
                    .replace(
                        &format!("TRIGGER {name} "),
                        &format!("TRIGGER {name}_clone ")
                    )
                    .replace(" ON rv.t ", " ON rv.tc "),
                "{context}: trigger {name} recreate"
            );
        }
    }

    #[test]
    fn backslash_terminated_literals_import_exactly_under_both_string_settings_on_pg_14_through_17()
    {
        for tag in ["14", "15", "16", "17"] {
            let (host, port, _container) = start_bare_container(tag);
            Control::connect(&host, port).batch_execute(BACKSLASH_LITERAL_SCHEMA);

            assert_backslash_literals_import_exactly(tag, &host, port, "on");

            // Database-level `off`: applies to every session opened after
            // the statement, control and extraction alike.
            let control = Control::connect(&host, port);
            control.batch_execute("ALTER DATABASE postgres SET standard_conforming_strings = off");
            control.batch_execute(
                "DROP TABLE rv.p_range1_clone, rv.p_range2_clone, rv.p_range3_clone, \
                 rv.p_hash_clone, rv.p_list_clone, rv.p_quoted_clone, rv.p_delims_clone, rv.tc; \
                 DROP INDEX rv.ix_two_clone, rv.ix_delims_clone, rv.mv_ix_clone",
            );
            assert_backslash_literals_import_exactly(tag, &host, port, "off");
        }
    }
}
