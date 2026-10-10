//! The ADR-009 round-trip family (`specs/ddl-generation/tasks.md` task 17;
//! `docs/adr/adr-009-diff-ddl-engine-own.md`, Follow-ups: "model → DDL →
//! real PostgreSQL 14–17 → re-introspect → must equal the model";
//! `specs/ddl-generation/spec.md`, Acceptance criteria 1 and 6).
//!
//! For each reference fixture (AGENTS.md, `fixtures/`) on each supported
//! major, in one disposable `postgres:<major>` container:
//!
//! 1. the fixture is applied to the database `source`, then the removals of
//!    its excluded states (`EXCLUSIONS`);
//! 2. `source` is imported through the real FR-002 pipeline: the source
//!    model;
//! 3. the full generation of that model (`ddl_harness::generate_full`) gives
//!    a script and its warnings; a warning whose state breaks the round trip
//!    ([`verdict`]) fails the test, naming the state;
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
//! form, so the PostgreSQL 14 matrix holds none either; [`verdict`] still
//! excludes [`WarningKind::RequiresPostgres15`] on 14.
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
//! it can arise there at all, and [`verdict`] fails the family on it.
//!
//! Gated behind the `postgres-integration-tests` feature like every sibling
//! integration file, except the hermetic tests of [`verdict`], of the gate
//! [`unexcluded`], and of the harness's model equality. The container test
//! names carry no family prefix, so select the family by its binary:
//!
//! ```sh
//! cargo nextest run -p adapter-pg --features postgres-integration-tests \
//!     -E 'binary(ddl_round_trip_integration)'
//! ```

mod ddl_harness;

use pg_schema_core::ddl::{Warning, WarningKind};

/// Whether the round trip holds for a model whose full script carries a
/// warning of some kind: the state each kind names either still applies and
/// re-imports equal, or breaks the round trip and must be excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// The round trip holds; the reason says why.
    Holds(&'static str),
    /// The state breaks the round trip; the reason cites what names it.
    Excludes(&'static str),
}

/// The [`Verdict`] for a warning of `kind` in a full script applied to
/// PostgreSQL `major`. The match is exhaustive, so a new warning kind must
/// be classified here before the family compiles.
fn verdict(kind: WarningKind, major: u32) -> Verdict {
    use Verdict::{Excludes, Holds};
    use WarningKind::*;
    match kind {
        RequiresPostgres15 if major >= 15 => {
            Holds("the PostgreSQL 15 form applies on the 15+ major the source was read from")
        }
        RequiresPostgres15 => {
            Excludes("RequiresPostgres15: PostgreSQL 14 rejects the form (version gate)")
        }
        ResolvedThroughSearchPath => Holds(
            "the scratch database resolves a bare name through the default search_path the \
             source was introspected under; the apply and the equality check it",
        ),
        ExtensionOrderUnmodeled => {
            Holds("the extensions of a fixture require none of one another; the apply checks it")
        }
        AssumedToExist
        | DropAddAmbiguity
        | IdentityReconciled
        | IdentityMoved
        | Rebuild
        | ColumnRetyped
        | ColumnRetypedUnderView
        | NotNullOnExistingRows
        | SequenceBoundsAgainstCurrentValue
        | EnumValueAdded
        | TypeInUse
        | PartitionNotNullDropped
        | ColumnOrderDiffers => Excludes(
            "a caveat of a scoped or diff script, which a full generation from the empty model \
             never raises",
        ),
        GeneratedColumnBeforeAddedColumn => Excludes(
            "GeneratedColumnBeforeAddedColumn: docs/decisions.md \
             generated-column-forward-reference",
        ),
        PartitioningChanged => {
            Excludes("PartitioningChanged: docs/decisions.md partitioning-change-not-rebuilt")
        }
        DeferredViewCollation => {
            Excludes("DeferredViewCollation: docs/decisions.md deferred-view-column-collation")
        }
        PartitionParentOutsideModel | PartitionIndexRenamed => Excludes(
            "PartitionParentOutsideModel / PartitionIndexRenamed: docs/decisions.md \
             partition-inherited-items-introspected",
        ),
        MatchPartial
        | NotValidForeignKeyOnPartitionedTable
        | OwnedByAcrossSchemas
        | RoutineWithoutLibrary
        | ProcedureTableArgumentDropped
        | TriggerColumnsWithoutUpdate
        | InsteadOfTriggerOnTable
        | SqlBodySpelling
        | TextEndsInLineComment
        | InvalidRoutineCost
        | PartitionKeyInvalid => Excludes("the warning names a statement PostgreSQL refuses"),
        IdentityOptionsUnstated | IdentityPersistenceUnstated | ClonedTriggerStateLost => {
            Excludes("the warning names model state the script does not state")
        }
    }
}

/// The round trip's fail-on-warning gate: each warning of `warnings` whose
/// state breaks the round trip on PostgreSQL `major` ([`verdict`]), as its
/// kind, its subject, and the reason it cites. A warning whose state holds is
/// left out.
fn unexcluded(warnings: &[Warning], major: u32) -> Vec<String> {
    warnings
        .iter()
        .filter_map(|warning| match verdict(warning.kind(), major) {
            Verdict::Holds(_) => None,
            Verdict::Excludes(reason) => Some(format!(
                "{:?} on {}.{}: {reason}",
                warning.kind(),
                warning.subject().schema().as_str(),
                warning.subject().name().as_str()
            )),
        })
        .collect()
}

#[cfg(test)]
mod verdict_tests {
    use pg_schema_core::ddl::WarningKind::{self, *};
    use pg_schema_core::ddl::{EntityIdentity, EntityKind, Warning};
    use pg_schema_core::model::{EntityId, ObjectName};

    use super::{Verdict, unexcluded, verdict};

    fn warning(kind: WarningKind, schema: &str, name: &str) -> Warning {
        let subject = EntityIdentity::new(
            EntityId::new(format!("id_{name}")).unwrap(),
            ObjectName::new(schema).unwrap(),
            ObjectName::new(name).unwrap(),
            EntityKind::Table,
        )
        .unwrap();
        Warning::new(kind, subject)
    }

    #[test]
    fn the_gate_reports_an_excluding_warning_with_its_reason_and_subject() {
        let warnings = [
            warning(ResolvedThroughSearchPath, "app", "kept"),
            warning(PartitioningChanged, "app", "orders"),
            warning(RequiresPostgres15, "app", "seq_like"),
        ];
        let Verdict::Excludes(partitioning) = verdict(PartitioningChanged, 14) else {
            panic!("PartitioningChanged must exclude");
        };
        let Verdict::Excludes(version_gate) = verdict(RequiresPostgres15, 14) else {
            panic!("RequiresPostgres15 must exclude on PostgreSQL 14");
        };
        assert_eq!(
            unexcluded(&warnings, 14),
            vec![
                format!("PartitioningChanged on app.orders: {partitioning}"),
                format!("RequiresPostgres15 on app.seq_like: {version_gate}"),
            ]
        );
        assert_eq!(
            unexcluded(&warnings, 17),
            vec![format!("PartitioningChanged on app.orders: {partitioning}")],
            "on PostgreSQL 17 the PostgreSQL 15 form holds and is left out"
        );
    }

    #[test]
    fn the_gate_leaves_out_every_holding_warning() {
        let warnings = [
            warning(ResolvedThroughSearchPath, "app", "a"),
            warning(ExtensionOrderUnmodeled, "public", "citext"),
            warning(RequiresPostgres15, "app", "b"),
        ];
        assert!(unexcluded(&warnings, 15).is_empty());
    }

    const MAJORS: [u32; 4] = [14, 15, 16, 17];

    /// Every kind whose state breaks the round trip on every major.
    const EXCLUDED_EVERYWHERE: [WarningKind; 32] = [
        AssumedToExist,
        DropAddAmbiguity,
        IdentityReconciled,
        IdentityMoved,
        MatchPartial,
        NotValidForeignKeyOnPartitionedTable,
        OwnedByAcrossSchemas,
        RoutineWithoutLibrary,
        ProcedureTableArgumentDropped,
        TriggerColumnsWithoutUpdate,
        InsteadOfTriggerOnTable,
        SqlBodySpelling,
        TextEndsInLineComment,
        InvalidRoutineCost,
        Rebuild,
        ColumnRetyped,
        ColumnRetypedUnderView,
        NotNullOnExistingRows,
        SequenceBoundsAgainstCurrentValue,
        EnumValueAdded,
        TypeInUse,
        PartitionNotNullDropped,
        PartitioningChanged,
        ColumnOrderDiffers,
        GeneratedColumnBeforeAddedColumn,
        IdentityOptionsUnstated,
        IdentityPersistenceUnstated,
        DeferredViewCollation,
        PartitionParentOutsideModel,
        PartitionIndexRenamed,
        ClonedTriggerStateLost,
        PartitionKeyInvalid,
    ];

    fn holds(kind: WarningKind, major: u32) -> bool {
        matches!(verdict(kind, major), Verdict::Holds(_))
    }

    #[test]
    fn a_postgres_15_form_is_version_gated_off_postgres_14_only() {
        assert!(!holds(RequiresPostgres15, 14));
        for major in [15, 16, 17] {
            assert!(holds(RequiresPostgres15, major), "PostgreSQL {major}");
        }
    }

    #[test]
    fn a_bare_name_and_the_extension_order_hold_on_every_major() {
        for major in MAJORS {
            assert!(
                holds(ResolvedThroughSearchPath, major),
                "PostgreSQL {major}"
            );
            assert!(holds(ExtensionOrderUnmodeled, major), "PostgreSQL {major}");
        }
    }

    #[test]
    fn every_verdict_gives_its_reason() {
        for kind in EXCLUDED_EVERYWHERE.into_iter().chain([
            RequiresPostgres15,
            ResolvedThroughSearchPath,
            ExtensionOrderUnmodeled,
        ]) {
            for major in MAJORS {
                let (Verdict::Holds(reason) | Verdict::Excludes(reason)) = verdict(kind, major);
                assert!(!reason.trim().is_empty(), "{kind:?} on PostgreSQL {major}");
            }
        }
    }

    #[test]
    fn every_other_kind_excludes_on_every_major() {
        for kind in EXCLUDED_EVERYWHERE {
            for major in MAJORS {
                assert!(!holds(kind, major), "{kind:?} on PostgreSQL {major}");
            }
        }
    }

    #[test]
    fn a_deferral_is_cited_by_its_entry() {
        for (kind, entry) in [
            (
                GeneratedColumnBeforeAddedColumn,
                "generated-column-forward-reference",
            ),
            (PartitioningChanged, "partitioning-change-not-rebuilt"),
            (DeferredViewCollation, "deferred-view-column-collation"),
            (
                PartitionParentOutsideModel,
                "partition-inherited-items-introspected",
            ),
            (
                PartitionIndexRenamed,
                "partition-inherited-items-introspected",
            ),
        ] {
            match verdict(kind, 17) {
                Verdict::Excludes(reason) => {
                    assert!(reason.contains(entry), "{kind:?}: {reason}")
                }
                other => panic!("{kind:?} must exclude, found {other:?}"),
            }
        }
    }
}

#[cfg(feature = "postgres-integration-tests")]
mod docker_gated {
    use std::collections::BTreeMap;

    use rstest::rstest;
    use serde_json::Value;

    use super::ddl_harness::{Server, canonical_project, differing_files, generate_full};
    use super::unexcluded;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fixture {
        Acme,
        Medium,
        RlsHeavy,
        Large,
    }

    impl Fixture {
        fn sql(self) -> &'static str {
            match self {
                Fixture::Acme => include_str!("../../../fixtures/acme.sql"),
                Fixture::Medium => include_str!("../../../fixtures/medium.sql"),
                Fixture::RlsHeavy => include_str!("../../../fixtures/rls_heavy.sql"),
                Fixture::Large => include_str!("../../../fixtures/large.sql"),
            }
        }
    }

    /// A state of a fixture the round trip excludes, by removing it from the
    /// source database after the fixture is applied.
    struct Exclusion {
        fixture: Fixture,
        /// The statements that remove the state from the source database.
        removal: &'static str,
        /// Why the state breaks the round trip, citing the entry.
        reason: &'static str,
        /// The error the script fails with where the state is kept.
        failure_where_kept: &'static str,
    }

    /// Every excluded state. Each is a dependency held only in expression or
    /// view text, which the ordering does not see (`docs/decisions.md`,
    /// `routine-text-dependencies-unordered`): the diff creates a schema's
    /// routines after its relations, so the user is created before the
    /// function it calls and the script fails. No warning names this state.
    const EXCLUSIONS: [Exclusion; 4] = [
        Exclusion {
            fixture: Fixture::Acme,
            removal: "DROP VIEW sales.v_customer_revenue; DROP VIEW sales.v_order_totals;",
            reason: "the view sales.v_order_totals calls the function sales.order_total \
                     (docs/decisions.md, routine-text-dependencies-unordered); the view \
                     sales.v_customer_revenue reads it and goes with it",
            failure_where_kept: "42883: function sales.order_total(bigint, date) does not exist",
        },
        Exclusion {
            fixture: Fixture::Large,
            removal: "DROP INDEX analytics.session_search_headline_norm_idx;",
            reason: "the expression index analytics.session_search_headline_norm_idx calls the \
                     function core.normalize_code, and the diff creates the schema analytics \
                     before core (docs/decisions.md, routine-text-dependencies-unordered)",
            failure_where_kept: "42883: function core.normalize_code(text) does not exist",
        },
        Exclusion {
            fixture: Fixture::Large,
            removal: "DROP INDEX billing.invoice_search_headline_norm_idx;",
            reason: "the expression index billing.invoice_search_headline_norm_idx calls the \
                     function core.normalize_code, and the diff creates the schema billing \
                     before core (docs/decisions.md, routine-text-dependencies-unordered)",
            failure_where_kept: "42883: function core.normalize_code(text) does not exist",
        },
        Exclusion {
            fixture: Fixture::Large,
            removal: "DROP INDEX catalog.listing_search_headline_norm_idx;",
            reason: "the expression index catalog.listing_search_headline_norm_idx calls the \
                     function core.normalize_code, and the diff creates the schema catalog \
                     before core (docs/decisions.md, routine-text-dependencies-unordered)",
            failure_where_kept: "42883: function core.normalize_code(text) does not exist",
        },
    ];

    /// Applies `fixture` to the new database `database`, then the removal of
    /// every exclusion of the fixture except the one at `kept`.
    fn prepare_source(server: &Server, database: &str, fixture: Fixture, kept: Option<usize>) {
        server.create_database(database);
        server
            .execute(database, fixture.sql())
            .expect("the fixture applies to an empty database");
        for (index, exclusion) in EXCLUSIONS.iter().enumerate() {
            if exclusion.fixture == fixture && Some(index) != kept {
                server
                    .execute(database, exclusion.removal)
                    .unwrap_or_else(|error| {
                        panic!("{fixture:?}: removing an excluded state fails: {error}")
                    });
            }
        }
    }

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
