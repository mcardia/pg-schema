//! The schema-discovery query (task 10, `specs/reverse-engineering/tasks.md:19`):
//! lists every non-system, privilege-visible schema of the connected
//! database (spec.md's Schema discovery and selection functional
//! requirement: "list all non-system schemas of the connected database,
//! all pre-selected").
//!
//! ## What "non-system" means, grounded against `psql`/pg_dump
//!
//! ADR-008 names pg_dump's published queries as the reference for
//! catalog query correctness. `psql`'s `\dn` (schema-listing
//! meta-command, from the same codebase, `\set ECHO_HIDDEN on` reveals
//! its literal query) is:
//!
//! ```text
//! SELECT n.nspname AS "Name", pg_catalog.pg_get_userbyid(n.nspowner) AS "Owner"
//! FROM pg_catalog.pg_namespace n
//! WHERE n.nspname !~ '^pg_' AND n.nspname <> 'information_schema'
//! ORDER BY 1;
//! ```
//!
//! [`DISCOVER_SCHEMAS_QUERY`] reuses that exact `WHERE` clause verbatim
//! (confirmed live against a PG 17 server carrying the PRD's `acme`
//! reference database): `nspname !~ '^pg_'` excludes `pg_catalog`,
//! `pg_toast`, and every session-scoped temporary schema pair
//! (`pg_temp_<backend>` / `pg_toast_temp_<backend>`, confirmed live by
//! creating a `TEMP TABLE` inside the probing session and observing both
//! appear in, then get excluded by, this exact predicate) in one
//! future-proof regex rather than an explicit, ever-growing name list --
//! any `pg_`-prefixed catalog PostgreSQL adds in a later release is
//! excluded automatically, with no maintenance burden on this query. The
//! separate `<> 'information_schema'` check is needed because that
//! schema does not itself start with `pg_`. `public` (and any other
//! ordinarily-named, non-`pg_`-prefixed schema) is not excluded by
//! either predicate, matching the spec's own default: it is a schema
//! like any other, pre-selected along with the rest.
//!
//! ## What "privilege-aware" adds on top of `\dn`'s own query
//!
//! `\dn` itself applies no privilege filter -- `SELECT` on
//! `pg_namespace` is granted to `PUBLIC` by default, so every role sees
//! every schema *row*, regardless of whether it can actually use what is
//! inside one. This task's own line ("privilege-aware") and spec.md's
//! "insufficient privileges: clear message, import blocked" exception
//! both require this query to reflect what the connected role can
//! actually *use*, not merely what it can see the existence of -- so
//! [`DISCOVER_SCHEMAS_QUERY`] adds one predicate `\dn` itself does not
//! have: `pg_catalog.has_schema_privilege(n.nspname, 'USAGE')`, checked
//! against `current_user` implicitly (the two-argument form). Confirmed
//! live: a role with `USAGE` revoked from `PUBLIC` on one schema, and
//! granted explicitly on the rest, sees exactly the granted subset
//! through this query -- and a role granted `USAGE` nowhere sees an
//! empty result, which is precisely spec.md's "zero visible schemas"
//! exception (`Introspector::discover_schemas`'s own doc: "An empty `Ok`
//! list is itself the ... exception ... this port surfaces the fact
//! plainly").
//!
//! Every entity kind this query could plausibly need `pg_catalog` for is
//! already covered by these two documented predicates plus `ORDER BY`;
//! nothing here reads `pg_namespace.nspowner` or `nspacl` directly (`\dn`
//! reads `nspowner` only to render an "Owner" display column this port
//! has no use for -- schema ownership plays no role in FR-002's model
//! shape, `docs/reference/model-files.md`'s per-schema fields are just
//! `name`/`comment`/the entity arrays).
//!
//! ## A returned `nspname` is not guaranteed non-blank once trimmed
//!
//! Neither predicate above (nor any other) excludes a schema whose name is
//! blank once trimmed -- a quoted, whitespace-only identifier (`CREATE
//! SCHEMA "   ";`) is standard, valid PostgreSQL, live-confirmed to be
//! returned as an ordinary row by this exact query to a role with implicit
//! `USAGE` (an owner or superuser). [`ObjectName::new`] rejects that shape
//! (`pg_schema_core::model`'s own non-blank-name rule). [`to_schema_names`] handles
//! it as a skip-with-warning rather than a whole-operation failure -- see
//! that function's own doc for the full reasoning grounded in this port's
//! callback shape.

use pg_schema_core::model::ObjectName;
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::query_retry;

/// See this module's own doc for the full derivation and live-verified
/// behavior of every predicate below.
const DISCOVER_SCHEMAS_QUERY: &str = "\
    SELECT n.nspname \
    FROM pg_catalog.pg_namespace n \
    WHERE n.nspname !~ '^pg_' \
      AND n.nspname <> 'information_schema' \
      AND pg_catalog.has_schema_privilege(n.nspname, 'USAGE') \
    ORDER BY n.nspname";

/// Runs [`DISCOVER_SCHEMAS_QUERY`] against `client` (through
/// [`query_retry::query_with_retry`], task 15's own shared single-retry
/// wrapper) and maps its rows to [`ObjectName`]s, in the query's own
/// `ORDER BY n.nspname` order. Any query failure that survives the
/// single retry -- including a genuine connection loss -- is reported
/// uniformly as [`IntrospectionFailure::ConnectionLost`]: this port's
/// contract fixes exactly that one failure variant for a whole-operation
/// failure (`IntrospectionFailure`'s own doc; `query_retry`'s own module
/// doc has the full reasoning for why this crate's actual query shape
/// makes "abort" the only honest outcome here, rather than a per-object
/// skip).
pub(crate) async fn discover(client: &Client) -> Result<Vec<ObjectName>, IntrospectionFailure> {
    match query_retry::query_with_retry(client, DISCOVER_SCHEMAS_QUERY, &[]).await {
        Ok(rows) => {
            let names: Vec<String> = rows.into_iter().map(|row| row.get(0)).collect();
            let schemas = to_schema_names(names);
            tracing::info!(schema_count = schemas.len(), "discover_schemas succeeded");
            Ok(schemas)
        }
        Err(source) => {
            tracing::warn!(%source, "discover_schemas query failed");
            Err(IntrospectionFailure::ConnectionLost)
        }
    }
}

/// Maps raw `nspname` values (already in the query's own `ORDER BY
/// n.nspname` order) to [`ObjectName`]s, skipping any that
/// [`ObjectName::new`] rejects rather than panicking.
///
/// `nspname` is PostgreSQL's `name` catalog type: a `NOT NULL` column, but
/// *not* guaranteed non-blank once trimmed -- a quoted, whitespace-only
/// identifier (`CREATE SCHEMA "   ";`) is standard, valid PostgreSQL, is
/// not excluded by any of [`DISCOVER_SCHEMAS_QUERY`]'s own predicates
/// (none of them test for blankness), and *is* returned as an ordinary row
/// to a role with implicit `USAGE` (an owner or superuser) -- confirmed
/// live against a disposable PG 17 container. An earlier revision of this
/// function treated "non-blank" as a true invariant of the data source and
/// used `.expect()` on [`ObjectName::new`]'s `Result`, which panicked on
/// exactly this live-reachable value (cascade finding F1) --
/// `docs/standards/logging-errors.md`'s "expect is permitted only for true
/// invariants" rule.
///
/// A blank name is handled as a skip-with-warning, not a whole-operation
/// failure: [`SchemaDiscoveryCallback`](pg_schema_core::reverse_engineering::SchemaDiscoveryCallback)
/// carries only `Result<Vec<ObjectName>, IntrospectionFailure>` -- no
/// per-item warning channel the way `extract`'s `ImportWarning` has -- and
/// [`IntrospectionFailure`] fixes exactly one whole-operation variant,
/// [`IntrospectionFailure::ConnectionLost`], which would misrepresent a
/// name-parsing problem as a connection failure. Failing the *entire*
/// discovery over one pathological schema would also make every other,
/// well-formed schema unselectable too -- a worse outcome than excluding
/// only the one schema nothing downstream could represent (or let the user
/// select) in the first place.
fn to_schema_names(names: Vec<String>) -> Vec<ObjectName> {
    names
        .into_iter()
        .filter_map(|name| match ObjectName::new(name.clone()) {
            Ok(name) => Some(name),
            Err(_) => {
                tracing::warn!(
                    nspname = %name,
                    "discover_schemas skipped a schema whose name is blank once trimmed -- it \
                     cannot be represented as an ObjectName"
                );
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::to_schema_names;

    #[test]
    fn keeps_every_well_formed_name_in_query_order() {
        let names = vec![
            "audit".to_string(),
            "public".to_string(),
            "sales".to_string(),
        ];

        let schemas = to_schema_names(names);

        let as_str: Vec<&str> = schemas.iter().map(|name| name.as_str()).collect();
        assert_eq!(as_str, vec!["audit", "public", "sales"]);
    }

    #[test]
    fn skips_a_whitespace_only_name_without_panicking_and_keeps_the_rest() {
        let names = vec!["audit".to_string(), "   ".to_string(), "sales".to_string()];

        let schemas = to_schema_names(names);

        let as_str: Vec<&str> = schemas.iter().map(|name| name.as_str()).collect();
        assert_eq!(
            as_str,
            vec!["audit", "sales"],
            "the blank-once-trimmed name must be skipped, every well-formed name kept"
        );
    }

    #[test]
    fn an_all_blank_input_yields_an_empty_list_without_panicking() {
        let schemas = to_schema_names(vec!["".to_string(), "   ".to_string()]);
        assert!(schemas.is_empty());
    }
}
