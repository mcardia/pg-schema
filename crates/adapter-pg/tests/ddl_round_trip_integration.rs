//! The ADR-009 round-trip family (`specs/ddl-generation/tasks.md` task 17;
//! `docs/adr/adr-009-diff-ddl-engine-own.md`, Follow-ups: "model → DDL →
//! real PostgreSQL 14–17 → re-introspect → must equal the model";
//! `specs/ddl-generation/spec.md`, Acceptance criteria 1 and 6).
//!
//! For each reference fixture (AGENTS.md, `fixtures/`) on each supported
//! major, in one disposable `postgres:<major>` container:
//!
//! 1. the fixture is applied to the database `source`, then the removals of
//!    its excluded states (`ddl_harness::EXCLUSIONS`);
//! 2. `source` is imported through the real FR-002 pipeline: the source
//!    model;
//! 3. the full generation of that model (`ddl_harness::generate_full`) gives
//!    a script and its warnings; a warning whose state breaks the round trip
//!    (`ddl_harness::verdict`) fails the test, naming the state;
//! 4. the script is applied to the empty database `scratch`, and must apply
//!    without error (criterion 1);
//! 5. `scratch` is imported, and the model must equal the source model under
//!    `ddl_harness::canonical_project` (criterion 6), whose module doc
//!    defines the equality: ids dropped, order-free arrays as multisets.
//!
//! The source model is read from the same major it is applied to. A model
//! read from one major does not round-trip through another, and the
//! difference is the server's, not the engine's: PostgreSQL 16 deparses a
//! view's query without the aliases 14 and 15 keep, and a contrib
//! extension's default version differs by major (btree_gist 1.6 on 14,
//! 1.7 on 15+), which the script states (`pg_version_matrix_integration.rs`
//! module doc). A source read from PostgreSQL 14 can hold no PostgreSQL 15
//! form, so the PostgreSQL 14 matrix holds none either; the verdict still
//! excludes `WarningKind::RequiresPostgres15` on 14.
//!
//! ## Exclusions
//!
//! An excluded state is removed from the source database before the import,
//! so the rest of its fixture still round-trips, and each exclusion names its
//! reason and the `docs/decisions.md` entry or warning kind it cites.
//! `an_excluded_state_still_breaks_the_script_where_it_is_kept` keeps each
//! one, every other exclusion applied, and asserts the script still fails
//! with the error the reason names, so an exclusion that is no longer needed
//! fails the family instead of hiding coverage.
//!
//! No fixture holds the other states the deferrals name: a generated column
//! added beside the column it reads (`generated-column-forward-reference`) and
//! a partitioning change (`partitioning-change-not-rebuilt`) arise in a diff
//! only, an edited expression (`edited-expression-text-compared-as-stored`)
//! only on the edit path, a view in a cycle (`deferred-view-column-collation`)
//! in no fixture, and a partition with its parent outside the model or a
//! renamed index clone (`partition-inherited-items-introspected`) in no full
//! selection of a fixture. Each raises its warning in a full generation where
//! it can arise there at all, and the verdict fails the family on it.
//!
//! Gated behind the `postgres-integration-tests` feature like every sibling
//! integration file, except the hermetic tests of the shared harness: the
//! verdict, the gate `ddl_harness::unexcluded`, the statement log reader and
//! the model equality. The container test names carry no family prefix, so
//! select the family by its binary:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests \
//!     -E 'binary(ddl_round_trip_integration)'
//! ```

#[allow(dead_code, unused_imports)] // each family binary uses its own part of the shared harness
mod ddl_harness;

#[cfg(feature = "postgres-integration-tests")]
mod docker_gated {
    use std::collections::BTreeMap;

    use rstest::rstest;
    use serde_json::Value;

    use super::ddl_harness::{
        EXCLUSIONS, Fixture, Server, canonical_project, differing_files, generate_full,
        prepare_source, unexcluded,
    };

    /// How many entities of each kind a canonical project holds, for the
    /// family's report line.
    fn entity_counts(project: &BTreeMap<String, Value>) -> BTreeMap<&'static str, usize> {
        fn count(counts: &mut BTreeMap<&'static str, usize>, owner: &Value, key: &'static str) {
            *counts.entry(key).or_insert(0) += owner[key].as_array().map_or(0, Vec::len);
        }
        let mut counts = BTreeMap::new();
        for model in project.values().filter(|file| file.get("tables").is_some()) {
            for key in [
                "sequences",
                "enumTypes",
                "domainTypes",
                "compositeTypes",
                "tables",
                "views",
                "materializedViews",
                "functions",
                "procedures",
            ] {
                count(&mut counts, model, key);
            }
            for table in model["tables"].as_array().into_iter().flatten() {
                for key in [
                    "columns",
                    "constraints",
                    "indexes",
                    "triggers",
                    "rlsPolicies",
                ] {
                    count(&mut counts, table, key);
                }
            }
        }
        counts
    }

    #[rstest]
    fn a_fixtures_full_script_applies_and_re_imports_equal(
        #[values(14, 15, 16, 17)] major: u32,
        #[values(Fixture::Acme, Fixture::Medium, Fixture::RlsHeavy, Fixture::Large)]
        fixture: Fixture,
    ) {
        let server = Server::start(&major.to_string());
        prepare_source(&server, "source", fixture, None);
        let source = server.import("source");
        let result = generate_full(source.schemas(), source.extensions());

        let unexcluded = unexcluded(result.warnings(), major);
        assert!(
            unexcluded.is_empty(),
            "PG {major} {fixture:?}: the script names states the round trip cannot hold; \
             exclude each explicitly: {unexcluded:#?}"
        );

        server.create_database("scratch");
        if let Err(error) = server.execute("scratch", result.script()) {
            panic!("PG {major} {fixture:?}: the full script fails on an empty database: {error}");
        }
        let back = server.import("scratch");

        let expected = canonical_project(source.schemas(), source.extensions());
        let actual = canonical_project(back.schemas(), back.extensions());
        let counts = entity_counts(&expected);
        assert!(
            counts["tables"] > 0,
            "PG {major} {fixture:?}: the source model must hold tables, not be vacuous"
        );
        for path in differing_files(&expected, &actual) {
            assert_eq!(
                expected.get(&path),
                actual.get(&path),
                "PG {major} {fixture:?}: {path} of the re-imported model differs from the \
                 source model"
            );
        }
        eprintln!(
            "PG {major} {fixture:?}: {} statements, {} warnings, {} extensions, {counts:?}",
            result.script().matches(";\n").count(),
            result.warnings().len(),
            source.extensions().len(),
        );
    }

    /// Every entry of [`EXCLUSIONS`], each kept in turn in a source database
    /// of its own, every other exclusion of its fixture applied.
    #[rstest]
    fn an_excluded_state_still_breaks_the_script_where_it_is_kept(
        #[values(14, 15, 16, 17)] major: u32,
    ) {
        let server = Server::start(&major.to_string());
        for (kept, exclusion) in EXCLUSIONS.iter().enumerate() {
            let source_database = format!("source_{kept}");
            let scratch_database = format!("scratch_{kept}");
            prepare_source(&server, &source_database, exclusion.fixture, Some(kept));
            let source = server.import(&source_database);
            let result = generate_full(source.schemas(), source.extensions());

            server.create_database(&scratch_database);
            let applied = server.execute(&scratch_database, result.script());
            assert_eq!(
                applied,
                Err(exclusion.failure_where_kept.to_string()),
                "PG {major} {:?}: kept, the excluded state must still break the script; \
                 once it no longer does, drop the exclusion ({})",
                exclusion.fixture,
                exclusion.reason
            );
        }
    }
}
