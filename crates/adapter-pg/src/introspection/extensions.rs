//! Extension introspection (`specs/project-save-load/tasks.md` task 3):
//! reads every extension installed in the connected database
//! (`docs/reference/model-files.md`'s Extension section) — the gap
//! `introspection.rs`'s own module doc named as "deliberately **not**
//! built" by `specs/reverse-engineering/tasks.md` task 14, citing
//! model-files.md's own settled position (commit `2683d45`) that
//! extensions are database-scoped, manifest-owned facts, not a
//! per-schema reverse-engineering concern. This module is that gap's
//! actual query, landed here rather than there because it is the
//! manifest's own writer (`specs/project-save-load/tasks.md` task 4) that
//! needs a real `Vec<`[`Extension`]`>` to serialize.
//!
//! ## Not scoped to the import selection, on purpose
//!
//! Every other `discover` in this crate takes a `schemas: &[ObjectName]`
//! parameter and scopes its `WHERE` clause to it (ADR-008: "few set-based
//! queries" over exactly the selected schemas). This one deliberately does
//! not: model-files.md's own Manifest section fixes that the manifest's
//! `extensions` array records "every extension installed in the source
//! database at import time ... **excluding** any extension whose
//! `installSchema` is a system schema ... regardless of whether that
//! schema is one of the ones actually selected for import" — its own
//! worked example is exactly this, `fixtures/acme.sql`'s three extensions
//! all installed in `public`, a real schema outside the fixture's own four
//! imported schemas, all three still recorded with `installSchema.external:
//! true`. [`EXTENSIONS_QUERY`] therefore filters only on the identical
//! non-system-schema predicate `schemas.rs`'s own [`super::schemas::discover`]
//! already applies when listing schemas for selection — reused verbatim,
//! per model-files.md's own words ("the identical `nspname !~ '^pg_' AND
//! nspname <> 'information_schema'` rule") — applied here to
//! `pg_extension.extnamespace` (the schema the extension is *installed
//! into*) instead of to a schema being listed for the user to pick from.
//! This excludes `plpgsql` (`pg_catalog`, installed on every PostgreSQL
//! database by default, confirmed live) while keeping every real,
//! DBA-installed extension regardless of import selection.
//!
//! `install_schema`'s `external` flag is *not* resolved here — every
//! `Reference` this module builds carries the same `false` placeholder
//! every other adapter-pg query module uses (`sequences.rs`'s own
//! `ownedBy`, `constraints_and_indexes.rs`'s own `referencedTable`, …):
//! this module has no visibility into which schemas the whole import
//! selection actually assembled, only the schema an extension happens to
//! be installed into. Correcting it against the real selection is
//! `pg_schema_core::reverse_engineering::orchestrator`'s own assembly job
//! ("Extension resolution" in that module's own docs), the same division
//! of labor every other cross-entity reference in this crate already
//! follows.
//!
//! ## PG 14-17 catalog-surface check: no version-specific *query* variant
//! needed — but the *data* it returns genuinely varies by major
//!
//! `pg_extension` (`oid`, `extname`, `extowner`, `extnamespace`,
//! `extrelocatable`, `extversion`, `extconfig`, `extcondition`) and
//! `pg_namespace` are both long-stable catalogs, unchanged in shape across
//! every PostgreSQL major this app supports (14-17) — confirmed against
//! the PostgreSQL catalog documentation for each of those four releases,
//! and live against the `db` container's own PG 17.10 (module doc
//! evidence below). Unlike, for instance, model-files.md's own
//! `nullsNotDistinct`/`onDeleteSetColumns` fields (PG 15+ syntax,
//! `constraints_and_indexes.rs`'s own scope), no *catalog column* this
//! module reads was ever added, renamed, or changed within the PG 14-17
//! window — so, matching `schemas::discover`'s own precedent
//! (`schemas.rs`'s own module doc: "Needs no per-version query variant"),
//! [`EXTENSIONS_QUERY`] is one unbranched string, with no
//! `introspection::version` consultation and no `CatalogVersion`
//! parameter.
//!
//! The *data* the query returns is a different matter, and genuinely does
//! vary by major — a real finding, confirmed live rather than assumed:
//! `fixtures/acme.sql`'s own `btree_gist` installs at `extversion = "1.6"`
//! on a bare `postgres:14` container and `"1.7"` on `postgres:15`/`16`/`17`
//! alike (`citext`/`pgcrypto` are stable at `"1.6"`/`"1.3"` across all
//! four). This is not a query-shape defect this module needs to work
//! around — `pg_extension.extversion` is correctly, faithfully reporting
//! whichever version each major's own contrib tree actually installed —
//! but it does mean a byte-for-byte cross-major equivalence check over
//! this module's own output cannot hold unmodified. `pg_version_matrix_
//! integration.rs`'s own acme-fixture matrix test found this live when
//! this task wired `extensions::discover` into `PgIntrospector::extract`,
//! and its own `normalize` function now elides `ExtensionVersion`'s
//! quoted content the same way it already elided `EntityId`'s and
//! `Definition`'s (that file's own module doc has the full derivation).
//!
//! ## Live evidence
//!
//! Confirmed live against `fixtures/acme.sql` (the `db` container, PG
//! 17.10): `citext`/`pgcrypto`/`btree_gist`, all installed in `public`,
//! each carrying a non-null `COMMENT ON EXTENSION` PostgreSQL itself sets
//! from the extension's own control file at `CREATE EXTENSION` time; and
//! separately, that a comment can be legitimately absent —
//! `COMMENT ON EXTENSION ... IS NULL` on a throwaway `hstore` install
//! reads back as SQL `NULL` from `obj_description`, exercised by this
//! module's own Docker-backed integration test rather than assumed.
//! `plpgsql` (`pg_catalog`) is confirmed excluded by the same query.

use pg_schema_core::model::{EntityId, Extension, ExtensionVersion, ObjectName, Reference};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::query_retry;

/// See this module's own doc for the full derivation of every predicate.
const EXTENSIONS_QUERY: &str = "\
    SELECT e.oid, e.extname, e.extversion, e.extrelocatable, n.nspname, \
           pg_catalog.obj_description(e.oid, 'pg_extension') \
    FROM pg_catalog.pg_extension e \
    JOIN pg_catalog.pg_namespace n ON n.oid = e.extnamespace \
    WHERE n.nspname !~ '^pg_' \
      AND n.nspname <> 'information_schema' \
    ORDER BY e.extname";

struct ExtensionRow {
    oid: u32,
    name: String,
    version: String,
    relocatable: bool,
    install_schema_name: String,
    comment: Option<String>,
}

/// Runs [`EXTENSIONS_QUERY`] against `client` (through
/// [`query_retry::query_with_retry`], this crate's shared single-retry
/// wrapper) and maps every row to an [`Extension`] via [`to_extensions`].
/// Not scoped to any schema selection (module doc above); connection
/// failures are reported uniformly as
/// [`IntrospectionFailure::ConnectionLost`], mirroring every other
/// `discover` in this crate.
pub async fn discover(client: &Client) -> Result<Vec<Extension>, IntrospectionFailure> {
    match query_retry::query_with_retry(client, EXTENSIONS_QUERY, &[]).await {
        Ok(rows) => {
            let rows: Vec<ExtensionRow> = rows
                .into_iter()
                .map(|row| ExtensionRow {
                    oid: row.get(0),
                    name: row.get(1),
                    version: row.get(2),
                    relocatable: row.get(3),
                    install_schema_name: row.get(4),
                    comment: row.get(5),
                })
                .collect();
            let extensions = to_extensions(rows);
            tracing::info!(
                extension_count = extensions.len(),
                "extension discovery succeeded"
            );
            Ok(extensions)
        }
        Err(source) => {
            tracing::warn!(%source, "extension discovery query failed");
            Err(IntrospectionFailure::ConnectionLost)
        }
    }
}

/// Maps [`ExtensionRow`]s (already in the query's own `ORDER BY extname`
/// order) to [`Extension`]s, minting each [`EntityId`] as `ext_<oid>` --
/// the same live `pg_extension.oid`-anchored convention every other entity
/// kind in this crate uses (`sequences.rs`'s own precedent). A row whose
/// `name`/`version`/`install_schema_name` fails validation is skipped with
/// a warning, not a whole-operation failure -- `schemas::to_schema_names`'s
/// own precedent applies verbatim.
fn to_extensions(rows: Vec<ExtensionRow>) -> Vec<Extension> {
    rows.into_iter()
        .filter_map(|row| {
            let name = match ObjectName::new(row.name.clone()) {
                Ok(name) => name,
                Err(_) => {
                    tracing::warn!(
                        extname = %row.name,
                        oid = row.oid,
                        "extension discovery skipped a row whose name is blank once trimmed"
                    );
                    return None;
                }
            };
            let version = match ExtensionVersion::new(row.version.clone()) {
                Ok(version) => version,
                Err(_) => {
                    tracing::warn!(
                        extversion = %row.version,
                        oid = row.oid,
                        "extension discovery skipped a row whose version is blank once trimmed"
                    );
                    return None;
                }
            };
            // `false`: the established adapter-pg placeholder every
            // `Reference` this crate builds carries (module doc above) --
            // corrected against the real import selection during
            // assembly, not here.
            let install_schema = match Reference::new(row.install_schema_name.clone(), false) {
                Ok(reference) => reference,
                Err(_) => {
                    tracing::warn!(
                        nspname = %row.install_schema_name,
                        oid = row.oid,
                        "extension discovery skipped a row whose install schema name is blank \
                         once trimmed"
                    );
                    return None;
                }
            };
            let id = EntityId::new(format!("ext_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");

            Some(Extension::new(
                id,
                name,
                version,
                row.relocatable,
                install_schema,
                row.comment,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(oid: u32, name: &str, version: &str, schema: &str) -> ExtensionRow {
        ExtensionRow {
            oid,
            name: name.to_string(),
            version: version.to_string(),
            relocatable: true,
            install_schema_name: schema.to_string(),
            comment: None,
        }
    }

    #[test]
    fn maps_citext_from_fixtures_acme_sql() {
        // fixtures/acme.sql's own citext, installed in `public`
        // (model-files.md's Manifest Example).
        let mapped = to_extensions(vec![ExtensionRow {
            comment: Some("data type for case-insensitive character strings".to_string()),
            ..row(16412, "citext", "1.6", "public")
        }]);

        assert_eq!(mapped.len(), 1);
        let extension = &mapped[0];
        assert_eq!(extension.id().as_str(), "ext_16412");
        assert_eq!(extension.name().as_str(), "citext");
        assert_eq!(extension.version().as_str(), "1.6");
        assert!(extension.relocatable());
        assert_eq!(extension.install_schema().qualified_name(), "public");
        assert!(
            !extension.install_schema().external(),
            "adapter-pg always builds the false placeholder; assembly corrects it"
        );
        assert_eq!(
            extension.comment(),
            Some("data type for case-insensitive character strings")
        );
    }

    #[test]
    fn a_non_relocatable_extension_round_trips() {
        let mapped = to_extensions(vec![ExtensionRow {
            relocatable: false,
            ..row(1, "plpython3u", "1.0", "public")
        }]);
        assert!(!mapped[0].relocatable());
    }

    #[test]
    fn a_row_with_no_comment_maps_to_none() {
        let mapped = to_extensions(vec![row(1, "hstore", "1.8", "public")]);
        assert_eq!(mapped[0].comment(), None);
    }

    #[test]
    fn skips_a_row_whose_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_extensions(vec![
            row(1, "   ", "1.0", "public"),
            row(2, "pgcrypto", "1.3", "public"),
        ]);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].name().as_str(), "pgcrypto");
    }

    #[test]
    fn skips_a_row_whose_version_is_blank_once_trimmed() {
        let mapped = to_extensions(vec![row(1, "pgcrypto", "   ", "public")]);
        assert!(mapped.is_empty());
    }

    #[test]
    fn skips_a_row_whose_install_schema_name_is_blank_once_trimmed() {
        let mapped = to_extensions(vec![row(1, "pgcrypto", "1.3", "   ")]);
        assert!(mapped.is_empty());
    }

    #[test]
    fn mints_a_distinct_id_per_oid() {
        let mapped = to_extensions(vec![
            row(10, "citext", "1.6", "public"),
            row(20, "pgcrypto", "1.3", "public"),
        ]);
        assert_ne!(mapped[0].id().as_str(), mapped[1].id().as_str());
    }

    #[test]
    fn preserves_the_query_s_own_order_by_extname() {
        let mapped = to_extensions(vec![
            row(1, "btree_gist", "1.7", "public"),
            row(2, "citext", "1.6", "public"),
            row(3, "pgcrypto", "1.3", "public"),
        ]);
        let names: Vec<&str> = mapped.iter().map(|e| e.name().as_str()).collect();
        assert_eq!(names, vec!["btree_gist", "citext", "pgcrypto"]);
    }
}
