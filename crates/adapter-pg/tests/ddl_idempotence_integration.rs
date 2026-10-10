//! The ADR-009 idempotence family (`specs/ddl-generation/tasks.md` task 18;
//! `docs/adr/adr-009-diff-ddl-engine-own.md`, Follow-ups: "the diff of a
//! just-synced pair must be empty"; `specs/ddl-generation/spec.md`,
//! Acceptance criteria 5 and 9; `specs/ddl-generation/plan.md`, Test
//! strategy: "apply diff → diff again → empty script", and the cross-cutting
//! "model never mutated; no DB writes ever (statement log inspection in
//! integration runs)").
//!
//! For each reference fixture (AGENTS.md, `fixtures/`) on each supported
//! major, in one disposable `postgres:<major>` container:
//!
//! 1. the fixture is applied to the database `source`, then the removals of
//!    its excluded states (`ddl_harness::EXCLUSIONS`), and `source` is
//!    imported through the real FR-002 pipeline: the model;
//! 2. the diff flow runs against the empty database `synced`: its import,
//!    then the diff script from that import to the model
//!    (`ddl_harness::generate_diff`). A warning whose state breaks the
//!    sync (`ddl_harness::verdict`) fails the test, naming the state; the
//!    script must apply to `synced` without error;
//! 3. the diff flow runs again against `synced`, now just synced: the change
//!    set, the script and its warnings must all be empty (criterion 5).
//!
//! Each diff flow is a generation run, and criterion 9 is asserted on each:
//! the model (and the base model it is diffed from) compares equal, field
//! for field, before and after the run, and the server's statement log,
//! which the harness container keeps at `log_statement = 'mod'`
//! (`Server::writes_during`), records no write while the run's read-only
//! introspection and pure generation execute. `a_write_during_a_segment_is_reported`
//! is the statement log's positive control: a write in either protocol is
//! reported, a read is not, so the empty result of a run is not vacuous.
//! The generation reads both models through shared borrows and core's model
//! has no interior mutability, so the model-equality checks are a tripwire
//! for interior mutability introduced in the future.
//!
//! A full generation (`ddl_harness::generate_full`) contacts no database,
//! and no container is needed to show it: it takes models only and holds no
//! database handle, and core's dependency set has no database client. The
//! pure-core guard (docs/standards/TESTING.md, Standing rules) is what keeps
//! tokio, and with it any Rust PostgreSQL client, out of core.
//!
//! The base of the first diff is the model of an empty database, which holds
//! only the server's stock objects: the diff creates every entity of the
//! model, as a full generation does, and alters what the stock objects hold
//! differently. The exclusions are the round-trip family's, for the same
//! reason: each breaks the script that creates the model.
//! `an_excluded_state_still_breaks_the_sync_where_it_is_kept` keeps each one,
//! every other exclusion applied, and asserts the first diff's script still
//! fails with the error the reason names, so an exclusion that is no longer
//! needed fails the family instead of hiding coverage. The deferrals no
//! fixture holds are listed in the round-trip family's module doc and raise
//! their warning here too.
//!
//! Gated behind the `postgres-integration-tests` feature like every sibling
//! integration file, except the hermetic tests of the shared harness. Select
//! the family by its binary:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests \
//!     -E 'binary(ddl_idempotence_integration)'
//! ```

#[allow(dead_code, unused_imports)] // each family binary uses its own part of the shared harness
mod ddl_harness;

#[cfg(feature = "postgres-integration-tests")]
mod docker_gated {
    use pg_schema_core::ddl::{GenerationResult, diff};
    use pg_schema_core::reverse_engineering::ImportOutcome;
    use rstest::rstest;

    use super::ddl_harness::{
        EXCLUSIONS, Fixture, Server, generate_diff, prepare_source, unexcluded,
    };

    /// One diff flow (`specs/ddl-generation/spec.md`, Diff computation):
    /// `database` is imported read-only, then the diff script from that
    /// import to `model` is generated. Asserts criterion 9 over the run: no
    /// write is logged while it executes, and neither model it reads
    /// changes.
    fn diff_flow(
        server: &Server,
        database: &str,
        model: &ImportOutcome,
        context: &str,
    ) -> (ImportOutcome, GenerationResult) {
        let model_before = model.clone();
        let ((base, base_before, result), writes) = server.writes_during(|| {
            let base = server.import(database);
            let base_before = base.clone();
            let result = generate_diff(
                base.schemas(),
                base.extensions(),
                model.schemas(),
                model.extensions(),
            );
            (base, base_before, result)
        });
        assert!(
            writes.is_empty(),
            "{context}: the diff flow wrote to the database: {writes:#?}"
        );
        assert!(
            *model == model_before,
            "{context}: the generation mutated the model"
        );
        assert!(
            base == base_before,
            "{context}: the generation mutated the base model"
        );
        (base, result)
    }

    #[rstest]
    fn a_just_synced_databases_diff_against_its_model_is_empty(
        #[values(14, 15, 16, 17)] major: u32,
        #[values(Fixture::Acme, Fixture::Medium, Fixture::RlsHeavy, Fixture::Large)]
        fixture: Fixture,
    ) {
        let server = Server::start(&major.to_string());
        prepare_source(&server, "source", fixture, None);
        let model = server.import("source");
        assert!(
            model
                .schemas()
                .iter()
                .any(|schema| !schema.tables().is_empty()),
            "PG {major} {fixture:?}: the model must hold tables, not be vacuous"
        );

        server.create_database("synced");
        let (_, sync) = diff_flow(
            &server,
            "synced",
            &model,
            &format!("PG {major} {fixture:?}, first diff"),
        );
        let unexcluded = unexcluded(sync.warnings(), major);
        assert!(
            unexcluded.is_empty(),
            "PG {major} {fixture:?}: the script names states the sync cannot hold; \
             exclude each explicitly: {unexcluded:#?}"
        );
        assert!(
            !sync.is_empty(),
            "PG {major} {fixture:?}: the first diff must create the model"
        );
        if let Err(error) = server.execute("synced", sync.script()) {
            panic!("PG {major} {fixture:?}: the diff script fails on its database: {error}");
        }

        let (synced, again) = diff_flow(
            &server,
            "synced",
            &model,
            &format!("PG {major} {fixture:?}, second diff"),
        );
        let changes = diff(
            synced.schemas(),
            synced.extensions(),
            model.schemas(),
            model.extensions(),
        );
        assert!(
            changes.is_empty(),
            "PG {major} {fixture:?}: the just-synced pair must diff empty: {:#?}",
            changes.changes()
        );
        assert_eq!(
            again.script(),
            "",
            "PG {major} {fixture:?}: the just-synced pair's script must be empty"
        );
        assert_eq!(
            again.warnings(),
            &[],
            "PG {major} {fixture:?}: the just-synced pair's script must carry no warning"
        );
        eprintln!(
            "PG {major} {fixture:?}: first diff {} statements, {} warnings; second diff empty",
            sync.script().matches(";\n").count(),
            sync.warnings().len(),
        );
    }

    /// Where a renamed model's ids come from: the database it is imported
    /// from is a copy (`CREATE DATABASE … TEMPLATE`, which copies the
    /// catalog with its OIDs) of `synced` or of `source`, in which
    /// PostgreSQL itself renames the table. PostgreSQL's rename is the oracle
    /// of what a rename carries: the key keeps its name, and the foreign keys
    /// follow the table.
    #[derive(Debug, Clone, Copy)]
    enum Renamed {
        /// A copy of `synced`: every id is `synced`'s, so the rename is
        /// reconciled, and PostgreSQL's rename alone carries the key and
        /// its referrers.
        FromSynced,
        /// A copy of `source`, the model's own database: the ids are the
        /// model's, which `synced`, built by a script, does not hold, so the
        /// rename is a drop and a create of the table, and the foreign keys
        /// that referenced it are rebuilt around its key, re-created under
        /// the same name.
        FromSource,
    }

    /// A table referenced by foreign keys, renamed after a sync, syncs and
    /// then diffs empty, whether its rename is reconciled or not.
    #[rstest]
    fn a_referenced_table_renamed_after_a_sync_syncs_and_then_diffs_empty(
        #[values(14, 15, 16, 17)] major: u32,
        #[values(Renamed::FromSynced, Renamed::FromSource)] renamed_from: Renamed,
    ) {
        let server = Server::start(&major.to_string());
        prepare_source(&server, "source", Fixture::Medium, None);
        let model = server.import("source");
        server.create_database("synced");
        let (_, sync) = diff_flow(
            &server,
            "synced",
            &model,
            &format!("PG {major} Medium, first diff"),
        );
        server
            .execute("synced", sync.script())
            .unwrap_or_else(|error| panic!("PG {major} Medium: the sync fails: {error}"));
        let template = match renamed_from {
            Renamed::FromSynced => "synced",
            Renamed::FromSource => "source",
        };
        server
            .execute(
                "postgres",
                &format!("CREATE DATABASE renamed TEMPLATE {template}"),
            )
            .expect("copy a database");
        server
            .execute(
                "renamed",
                "ALTER TABLE billing.invoice RENAME TO probe_renamed",
            )
            .expect("rename the referenced table");
        let renamed = server.import("renamed");

        let context = format!("PG {major} Medium, renamed {renamed_from:?}");
        let (_, rename) = diff_flow(&server, "synced", &renamed, &context);
        match renamed_from {
            Renamed::FromSynced => assert_eq!(
                rename.script(),
                "ALTER TABLE billing.invoice RENAME TO probe_renamed;\n",
                "{context}: a reconciled rename carries its key and its referrers"
            ),
            Renamed::FromSource => {
                let lines: Vec<&str> = rename.script().lines().collect();
                let at = |statement: &str| {
                    lines
                        .iter()
                        .position(|line| line.starts_with(statement))
                        .unwrap_or_else(|| {
                            panic!("{context}: no {statement:?} in\n{}", rename.script())
                        })
                };
                assert!(
                    !rename.script().contains("RENAME TO probe_renamed"),
                    "{context}: the ids differ, so the table is dropped and created, not renamed"
                );
                let old_key = at("ALTER TABLE billing.invoice DROP CONSTRAINT invoice_pkey;");
                let new_key =
                    at("ALTER TABLE billing.probe_renamed ADD CONSTRAINT invoice_pkey PRIMARY KEY");
                assert!(old_key < new_key, "{context}: {}", rename.script());
                for (table, foreign_key) in [
                    ("invoice_line", "invoice_line_invoice_id_fkey"),
                    ("payment", "payment_invoice_id_fkey"),
                ] {
                    let dropped = at(&format!(
                        "ALTER TABLE billing.{table} DROP CONSTRAINT {foreign_key};"
                    ));
                    let added = at(&format!(
                        "ALTER TABLE billing.{table} ADD CONSTRAINT {foreign_key} FOREIGN KEY"
                    ));
                    assert!(
                        dropped < old_key && new_key < added,
                        "{context}: {foreign_key} must drop before the old key and be added \
                         after the new one:\n{}",
                        rename.script()
                    );
                }
            }
        }
        server
            .execute("synced", rename.script())
            .unwrap_or_else(|error| {
                panic!("{context}: the script fails: {error}\n{}", rename.script())
            });
        let (_, again) = diff_flow(&server, "synced", &renamed, &format!("{context}, again"));
        assert_eq!(
            again.script(),
            "",
            "{context}: the renamed pair must diff empty"
        );
        assert_eq!(again.warnings(), &[], "{context}: no warning once synced");
    }

    /// What backs the foreign key `app.child.child_fk` to `app.parent (id)`
    /// in `a_key_rebuilt_under_a_foreign_key_syncs_and_then_diffs_empty`.
    #[derive(Debug, Clone, Copy)]
    enum Backing {
        PrimaryKey,
        Unique,
        UniqueIndex,
    }

    impl Backing {
        /// The key `app.parent.parent_key` on `id`, with `include`.
        fn create(self, include: &str) -> String {
            match self {
                Self::PrimaryKey => format!(
                    "ALTER TABLE app.parent ADD CONSTRAINT parent_key PRIMARY KEY (id){include};"
                ),
                Self::Unique => {
                    format!(
                        "ALTER TABLE app.parent ADD CONSTRAINT parent_key UNIQUE (id){include};"
                    )
                }
                Self::UniqueIndex => {
                    format!("CREATE UNIQUE INDEX parent_key ON app.parent (id){include};")
                }
            }
        }

        fn drop(self) -> &'static str {
            match self {
                Self::PrimaryKey | Self::Unique => {
                    "ALTER TABLE app.parent DROP CONSTRAINT parent_key;"
                }
                Self::UniqueIndex => "DROP INDEX app.parent_key;",
            }
        }
    }

    /// A key that a foreign key stands on, rebuilt for a new `INCLUDE`
    /// list, while the foreign key stands unchanged or is rebuilt itself,
    /// syncs and then diffs empty. The model is a copy of the synced
    /// database (`CREATE DATABASE … TEMPLATE`) in which PostgreSQL itself
    /// rebuilds the key, in the one order it accepts: the foreign key
    /// dropped first and added back last. PostgreSQL is the oracle: the
    /// script must apply, so it never drops the key under the foreign key.
    #[rstest]
    fn a_key_rebuilt_under_a_foreign_key_syncs_and_then_diffs_empty(
        #[values(14, 15, 16, 17)] major: u32,
    ) {
        let server = Server::start(&major.to_string());
        let backings = [Backing::PrimaryKey, Backing::Unique, Backing::UniqueIndex];
        for (case, (backing, foreign_key_rebuilt)) in backings
            .into_iter()
            .flat_map(|backing| [(backing, false), (backing, true)])
            .enumerate()
        {
            let context = format!(
                "PG {major} {backing:?}, foreign key {}",
                if foreign_key_rebuilt {
                    "rebuilt"
                } else {
                    "unchanged"
                }
            );
            let (synced, model_database) = (format!("synced_{case}"), format!("model_{case}"));
            server.create_database(&synced);
            server
                .execute(
                    &synced,
                    &format!(
                        "CREATE SCHEMA app;
                         CREATE TABLE app.parent (id integer NOT NULL, a integer);
                         {}
                         CREATE TABLE app.child (pid integer);
                         ALTER TABLE app.child ADD CONSTRAINT child_fk
                             FOREIGN KEY (pid) REFERENCES app.parent (id);
                         INSERT INTO app.parent VALUES (1, 10);
                         INSERT INTO app.child VALUES (1);",
                        backing.create("")
                    ),
                )
                .unwrap_or_else(|error| panic!("{context}: the base fails: {error}"));
            server
                .execute(
                    "postgres",
                    &format!("CREATE DATABASE {model_database} TEMPLATE {synced}"),
                )
                .expect("copy a database");
            let on_delete = if foreign_key_rebuilt {
                " ON DELETE CASCADE"
            } else {
                ""
            };
            server
                .execute(
                    &model_database,
                    &format!(
                        "ALTER TABLE app.child DROP CONSTRAINT child_fk;
                         {}
                         {}
                         ALTER TABLE app.child ADD CONSTRAINT child_fk
                             FOREIGN KEY (pid) REFERENCES app.parent (id){on_delete};",
                        backing.drop(),
                        backing.create(" INCLUDE (a)")
                    ),
                )
                .unwrap_or_else(|error| panic!("{context}: the control order fails: {error}"));
            let model = server.import(&model_database);

            let (_, rebuild) = diff_flow(&server, &synced, &model, &context);
            server
                .execute(&synced, rebuild.script())
                .unwrap_or_else(|error| {
                    panic!("{context}: the script fails: {error}\n{}", rebuild.script())
                });
            let lines: Vec<&str> = rebuild.script().lines().collect();
            let at = |statement: &str| {
                lines
                    .iter()
                    .position(|line| line.starts_with(statement))
                    .unwrap_or_else(|| {
                        panic!("{context}: no {statement:?} in\n{}", rebuild.script())
                    })
            };
            let dropped = at("ALTER TABLE app.child DROP CONSTRAINT child_fk;");
            let key_dropped = at(backing.drop());
            let added = at("ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY");
            assert!(
                dropped < key_dropped && key_dropped < added,
                "{context}: the foreign key must drop before the key and be added after it:\n{}",
                rebuild.script()
            );
            assert!(
                lines
                    .iter()
                    .filter(|line| line.contains(" DROP "))
                    .all(|line| !line.contains("CASCADE")),
                "{context}: a rebuild states no CASCADE:\n{}",
                rebuild.script()
            );
            let (_, again) = diff_flow(&server, &synced, &model, &format!("{context}, again"));
            assert_eq!(
                again.script(),
                "",
                "{context}: the rebuilt pair must diff empty"
            );
            assert_eq!(again.warnings(), &[], "{context}: no warning once synced");
        }
    }

    /// The keys replaced by a drop and a create in
    /// `a_key_replaced_under_a_foreign_key_syncs_and_then_diffs_empty`: a
    /// name, the base's keys on `app.parent`, the statements PostgreSQL runs
    /// on the model's copy between the foreign key's drop and its re-add,
    /// and the drop the script must put after the foreign key's drop.
    const REPLACED_KEYS: [(&str, &str, &str, &str); 6] = [
        (
            "primary key demoted to unique",
            "ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
             ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;",
        ),
        (
            "primary key turned into a unique index of its name",
            "ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
             CREATE UNIQUE INDEX parent_pkey ON app.parent (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;",
        ),
        (
            "unique index turned into a primary key of its name",
            "CREATE UNIQUE INDEX parent_pkey ON app.parent (id);",
            "DROP INDEX app.parent_pkey;
             ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id);",
            "DROP INDEX app.parent_pkey;",
        ),
        (
            "primary key dropped beside a kept unique key",
            "ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id);
             ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;",
        ),
        (
            "two keys on one column set replaced by a unique index",
            "ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id);
             ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
             ALTER TABLE app.parent DROP CONSTRAINT parent_id_key;
             CREATE UNIQUE INDEX parent_pkey ON app.parent (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;",
        ),
        (
            "a key rebuilt and another replaced on one column set",
            "ALTER TABLE app.parent ADD CONSTRAINT parent_pkey PRIMARY KEY (id);
             ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;
             ALTER TABLE app.parent DROP CONSTRAINT parent_id_key;
             ALTER TABLE app.parent ADD CONSTRAINT parent_id_key UNIQUE (id) INCLUDE (a);
             CREATE UNIQUE INDEX parent_pkey ON app.parent (id);",
            "ALTER TABLE app.parent DROP CONSTRAINT parent_pkey;",
        ),
    ];

    /// A key that a foreign key stands on, replaced by a drop and a create
    /// (or dropped beside another key on its columns), syncs and then
    /// diffs empty. The model is a copy of the synced database (`CREATE
    /// DATABASE … TEMPLATE`) in which PostgreSQL itself replaces the key in
    /// the one order it accepts: the foreign key dropped first and added
    /// back last, so the key's ids differ while the foreign key keeps its
    /// name and definition. PostgreSQL is the oracle: the script must
    /// apply, so it never drops the key under the foreign key.
    #[rstest]
    fn a_key_replaced_under_a_foreign_key_syncs_and_then_diffs_empty(
        #[values(14, 15, 16, 17)] major: u32,
    ) {
        let server = Server::start(&major.to_string());
        for (case, (name, keys, replace, key_dropped)) in REPLACED_KEYS.into_iter().enumerate() {
            let context = format!("PG {major} {name}");
            let (synced, model_database) = (format!("synced_{case}"), format!("model_{case}"));
            server.create_database(&synced);
            server
                .execute(
                    &synced,
                    &format!(
                        "CREATE SCHEMA app;
                         CREATE TABLE app.parent (id integer NOT NULL, a integer);
                         {keys}
                         CREATE TABLE app.child (pid integer);
                         ALTER TABLE app.child ADD CONSTRAINT child_fk
                             FOREIGN KEY (pid) REFERENCES app.parent (id);
                         INSERT INTO app.parent VALUES (1, 10);
                         INSERT INTO app.child VALUES (1);"
                    ),
                )
                .unwrap_or_else(|error| panic!("{context}: the base fails: {error}"));
            server
                .execute(
                    "postgres",
                    &format!("CREATE DATABASE {model_database} TEMPLATE {synced}"),
                )
                .expect("copy a database");
            server
                .execute(
                    &model_database,
                    &format!(
                        "ALTER TABLE app.child DROP CONSTRAINT child_fk;
                         {replace}
                         ALTER TABLE app.child ADD CONSTRAINT child_fk
                             FOREIGN KEY (pid) REFERENCES app.parent (id);"
                    ),
                )
                .unwrap_or_else(|error| panic!("{context}: the control order fails: {error}"));
            let model = server.import(&model_database);

            let (_, replaced) = diff_flow(&server, &synced, &model, &context);
            server
                .execute(&synced, replaced.script())
                .unwrap_or_else(|error| {
                    panic!(
                        "{context}: the script fails: {error}\n{}",
                        replaced.script()
                    )
                });
            let lines: Vec<&str> = replaced.script().lines().collect();
            let at = |statement: &str| {
                lines
                    .iter()
                    .position(|line| line.starts_with(statement))
                    .unwrap_or_else(|| {
                        panic!("{context}: no {statement:?} in\n{}", replaced.script())
                    })
            };
            let dropped = at("ALTER TABLE app.child DROP CONSTRAINT child_fk;");
            let key = at(key_dropped);
            let added = at("ALTER TABLE app.child ADD CONSTRAINT child_fk FOREIGN KEY");
            assert!(
                dropped < key && key < added,
                "{context}: the foreign key must drop before the key and be added after it:\n{}",
                replaced.script()
            );
            let count = |statement: &str| {
                lines
                    .iter()
                    .filter(|line| line.starts_with(statement))
                    .count()
            };
            assert_eq!(
                (
                    count("ALTER TABLE app.child DROP CONSTRAINT child_fk;"),
                    count("ALTER TABLE app.child ADD CONSTRAINT child_fk ")
                ),
                (1, 1),
                "{context}: the foreign key drops and is added back once:\n{}",
                replaced.script()
            );
            assert!(
                lines
                    .iter()
                    .filter(|line| line.contains(" DROP "))
                    .all(|line| !line.contains("CASCADE")),
                "{context}: no CASCADE:\n{}",
                replaced.script()
            );
            let (_, again) = diff_flow(&server, &synced, &model, &format!("{context}, again"));
            assert_eq!(
                again.script(),
                "",
                "{context}: the replaced pair must diff empty"
            );
            assert_eq!(again.warnings(), &[], "{context}: no warning once synced");
        }
    }

    /// Every entry of `EXCLUSIONS`, each kept in turn in a source database
    /// of its own, every other exclusion of its fixture applied.
    #[rstest]
    fn an_excluded_state_still_breaks_the_sync_where_it_is_kept(
        #[values(14, 15, 16, 17)] major: u32,
    ) {
        let server = Server::start(&major.to_string());
        for (kept, exclusion) in EXCLUSIONS.iter().enumerate() {
            let source_database = format!("source_{kept}");
            let synced_database = format!("synced_{kept}");
            prepare_source(&server, &source_database, exclusion.fixture, Some(kept));
            let model = server.import(&source_database);
            server.create_database(&synced_database);
            let (_, sync) = diff_flow(
                &server,
                &synced_database,
                &model,
                &format!("PG {major} {:?}, exclusion {kept} kept", exclusion.fixture),
            );
            assert_eq!(
                server.execute(&synced_database, sync.script()),
                Err(exclusion.failure_where_kept.to_string()),
                "PG {major} {:?}: kept, the excluded state must still break the script; \
                 once it no longer does, drop the exclusion ({})",
                exclusion.fixture,
                exclusion.reason
            );
        }
    }

    #[rstest]
    fn a_write_during_a_segment_is_reported(#[values(14, 15, 16, 17)] major: u32) {
        let server = Server::start(&major.to_string());
        server.create_database("probe");

        let ((), writes) = server.writes_during(|| {
            server
                .execute("probe", "CREATE TABLE probe_rows (a integer)")
                .unwrap();
            server
                .execute("probe", "INSERT INTO probe_rows VALUES (1)")
                .unwrap();
            server
                .execute_extended("probe", "UPDATE probe_rows SET a = 2")
                .unwrap();
        });
        assert_eq!(writes.len(), 3, "PG {major}: {writes:#?}");
        for (write, statement) in writes.iter().zip([
            "CREATE TABLE probe_rows (a integer)",
            "INSERT INTO probe_rows VALUES (1)",
            "UPDATE probe_rows SET a = 2",
        ]) {
            assert!(write.contains(statement), "PG {major}: {write}");
        }

        let ((), reads) = server.writes_during(|| {
            server.execute("probe", "SELECT a FROM probe_rows").unwrap();
            server
                .execute_extended("probe", "SELECT a FROM probe_rows")
                .unwrap();
        });
        assert_eq!(
            reads,
            Vec::<String>::new(),
            "PG {major}: a read is no write"
        );
    }
}
