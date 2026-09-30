//! Domain type introspection (task 11,
//! `specs/reverse-engineering/tasks.md:20`): reads every standalone
//! domain type (`docs/reference/model-files.md`'s Domain type shape,
//! including its `CHECK` constraints) across a selection of schemas, in
//! two set-based queries (ADR-008) -- one per `pg_catalog` relation
//! (`pg_type`, `pg_constraint`) a domain's own shape spans, joined
//! client-side by `contypid`/`t.oid` rather than aggregated server-side,
//! mirroring [`super::tables`]'s own tables/columns split for the same
//! reason (a `Vec`-valued nested field is simplest to build from a
//! second flat query grouped in Rust, not a single row with an
//! aggregated sub-array).
//!
//! ## The domain row itself, grounded against `psql`'s own `\dD+`
//!
//! `psql`'s `\dD+ <pattern>` (`ECHO_HIDDEN`-captured, confirmed live)
//! reads a domain's `baseType`/`collation` with exactly the two
//! expressions [`DOMAIN_TYPES_QUERY`] reuses verbatim:
//! `pg_catalog.format_type(t.typbasetype, t.typtypmod)` for `baseType`,
//! and the same collation-override subquery
//! `docs/reference/model-files.md`'s Collation convention names
//! (`c.oid = t.typcollation AND bt.oid = t.typbasetype AND t.typcollation
//! <> bt.typcollation` -- `null` unless the domain overrides its base
//! type's own default collation). `defaultExpression` reads `t.typdefault`
//! directly (the same column `\dD+`'s own "Default" display column
//! reads), not `pg_get_expr(t.typdefaultbin, ...)` -- `psql` itself
//! prefers the pre-deparsed `typdefault` text column for this display,
//! and this query follows the same precedent (ADR-008: `psql`/`pg_dump`'s
//! own queries are the correctness reference).
//!
//! ## `notNull`: a live-verified correction lives in the column query, not here
//!
//! Reading `t.typnotnull` directly is *correct* for the domain row
//! itself: [`DOMAIN_TYPES_QUERY`]'s own `not_null` is a plain,
//! uncorrected `t.typnotnull` read, and needs no correction at this
//! level. It is the *column* query in [`super::tables`] that needed a
//! live-verified correction because of this same field: a domain-typed
//! column's own `pg_attribute.attnotnull` is `false` even when its
//! domain is `NOT NULL` -- see [`super::tables`]'s own module doc
//! ("`COLUMNS_QUERY`'s `not_null` correction") for the full finding, the
//! `(a.attnotnull OR t.typnotnull)` fix, and the documented, narrow gap
//! it leaves for a domain built on top of *another* domain.
//!
//! ## `CHECK` constraints: unwrapping `pg_get_constraintdef`'s own wrapper
//!
//! [`DOMAIN_CHECKS_QUERY`] reads `con.convalidated` directly for
//! `notValid` (`false` in the row means `NOT VALID` -- confirmed live,
//! `ALTER DOMAIN ... ADD CONSTRAINT ... CHECK (...) NOT VALID` leaves
//! `convalidated = false` and is readable back as ordinary catalog
//! state), and `pg_catalog.pg_get_constraintdef(con.oid, true)` for the
//! expression -- but model-files.md's `checkConstraints[].expression` is
//! the bare `CHECK` predicate (`docs/reference/model-files.md`'s own
//! worked example, under the empty-`search_path` posture ADR-008 requires:
//! `"VALUE OPERATOR(public.~) '^[^@\\s]+@[^@\\s]+\\.[^@\\s]+$'::public.citext"`,
//! no `CHECK (...)`
//! wrapper), while `pg_get_constraintdef` always returns the full clause
//! (`CHECK (VALUE > 0::numeric)`, confirmed live), plus a trailing
//! ` NOT VALID` when `convalidated` is `false` (confirmed live:
//! `CHECK (VALUE > 0) NOT VALID` -- a shape that does *not* end in `)` at
//! all). [`super::paren_text::unwrap_after_prefix`] strips the `CHECK (`
//! prefix and locates the matching close paren itself, rather than a
//! naive `strip_prefix`/`strip_suffix` pair that would silently fail to
//! match the `NOT VALID` shape (that module's own doc has the full
//! derivation and both live-verified cases as regression tests).
//!
//! [`DOMAIN_CHECKS_QUERY`] also repeats [`DOMAIN_TYPES_QUERY`]'s own
//! `pg_depend`/`deptype = 'e'` extension-ownership exclusion, joined on
//! the same `contypid`-matched `t.oid` -- without its own copy, an
//! extension-owned domain's own `CHECK` rows would still be fetched (and
//! immediately discarded client-side by [`to_domain_types`]'s own
//! oid-matching) on every import.
//!
//! ## A domain `CHECK`'s own name is never actually blank
//!
//! model-files.md's `checkConstraints[].name` is `string or null`,
//! `"null` for an anonymous check." `pg_constraint.conname` is a `NOT
//! NULL` catalog column, and PostgreSQL auto-assigns a name
//! (`<domain>_check`, confirmed live against `fixtures/acme.sql`'s own
//! `inventory.positive_money`, whose `CHECK (VALUE > 0)` carries no
//! explicit `CONSTRAINT` clause yet reads back as `conname =
//! "positive_money_check"`) whether or not the user wrote one
//! explicitly. `pg_catalog` therefore offers no signal to distinguish "the
//! user wrote `CONSTRAINT foo`" from "PostgreSQL auto-named it" -- both
//! are indistinguishable, already-named rows. [`to_domain_types`] always
//! reads `conname` as `Some(name)`; the `None`/anonymous case the model
//! shape allows is never produced by this introspector, a deliberate,
//! documented reading (mirroring `pg_dump`'s own behavior of always
//! emitting an explicit `CONSTRAINT <name>` regardless of how the name
//! came to exist), not an oversight.

use pg_schema_core::model::{DataType, DomainCheckConstraint, DomainType, EntityId, ObjectName};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::paren_text::unwrap_after_prefix;
use super::query_retry;

/// The prefix every `pg_get_constraintdef(oid, true)` result for a
/// `contype = 'c'` row begins with -- confirmed live, stable across every
/// case this task probed (`module docs above`).
const CHECK_PREFIX: &str = "CHECK (";

/// See this module's own doc for the full derivation.
const DOMAIN_TYPES_QUERY: &str = "\
    SELECT n.nspname, t.oid, t.typname, \
           pg_catalog.format_type(t.typbasetype, t.typtypmod) AS base_type, \
           (SELECT c.collname FROM pg_catalog.pg_collation c, pg_catalog.pg_type bt \
            WHERE c.oid = t.typcollation AND bt.oid = t.typbasetype \
              AND t.typcollation <> bt.typcollation) AS collation, \
           t.typnotnull, t.typdefault, \
           pg_catalog.obj_description(t.oid, 'pg_type') AS comment \
    FROM pg_catalog.pg_type t \
    JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
    WHERE t.typtype = 'd' \
      AND n.nspname = ANY($1) \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_type'::regclass \
          AND d.objid = t.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, t.typname";

/// One row per domain `CHECK`, across every domain in the selection --
/// `con.oid` order is the closest stable declaration-order proxy
/// `pg_catalog` offers for constraints (no explicit ordinal column
/// exists), matching creation order. Carries the same
/// `pg_depend`/`deptype = 'e'` extension-ownership exclusion
/// [`DOMAIN_TYPES_QUERY`] applies to its own row -- see this module's own
/// doc for why.
const DOMAIN_CHECKS_QUERY: &str = "\
    SELECT con.contypid, con.conname, \
           pg_catalog.pg_get_constraintdef(con.oid, true) AS definition, \
           con.convalidated \
    FROM pg_catalog.pg_constraint con \
    JOIN pg_catalog.pg_type t ON t.oid = con.contypid \
    JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
    WHERE con.contype = 'c' AND t.typtype = 'd' AND n.nspname = ANY($1) \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_type'::regclass \
          AND d.objid = t.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY con.contypid, con.oid";

struct DomainTypeRow {
    schema_name: String,
    oid: u32,
    type_name: String,
    base_type: String,
    collation: Option<String>,
    not_null: bool,
    default_expression: Option<String>,
    comment: Option<String>,
}

struct DomainCheckRow {
    domain_oid: u32,
    name: String,
    definition: String,
    validated: bool,
}

/// Runs both [`DOMAIN_TYPES_QUERY`] and [`DOMAIN_CHECKS_QUERY`] against
/// `client`, scoped to `schemas`, and assembles the result via
/// [`to_domain_types`]. Connection failures on either query are reported
/// uniformly as [`IntrospectionFailure::ConnectionLost`], mirroring
/// `schemas::discover`'s own contract.
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
) -> Result<Vec<(ObjectName, DomainType)>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let domain_rows =
        match query_retry::query_with_retry(client, DOMAIN_TYPES_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| DomainTypeRow {
                    schema_name: row.get(0),
                    oid: row.get(1),
                    type_name: row.get(2),
                    base_type: row.get(3),
                    collation: row.get(4),
                    not_null: row.get(5),
                    default_expression: row.get(6),
                    comment: row.get(7),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "domain type discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let check_rows =
        match query_retry::query_with_retry(client, DOMAIN_CHECKS_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| DomainCheckRow {
                    domain_oid: row.get(0),
                    name: row.get(1),
                    definition: row.get(2),
                    validated: row.get(3),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "domain check constraint discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let domain_types = to_domain_types(domain_rows, check_rows);
    tracing::info!(
        domain_type_count = domain_types.len(),
        "domain type discovery succeeded"
    );
    Ok(domain_types)
}

/// Turns one [`DomainCheckRow`]'s raw `pg_get_constraintdef` text into a
/// [`DomainCheckConstraint`], stripping the `CHECK (...)` wrapper (module
/// docs above). Falls back to the full, unwrapped definition text on the
/// never-observed-live case that [`unwrap_after_prefix`] cannot locate
/// the expected shape -- a documented, defensive fallback (safer than
/// panicking on an unverified assumption, `schemas::to_schema_names`'s
/// own discipline), not a silently-lossy default: the constraint is still
/// carried, just with its `CHECK (...)` wrapper intact instead of
/// stripped.
fn to_check_constraint(row: DomainCheckRow) -> DomainCheckConstraint {
    let expression = unwrap_after_prefix(&row.definition, CHECK_PREFIX).unwrap_or_else(|| {
        tracing::warn!(
            definition = %row.definition,
            "domain check discovery could not find the expected CHECK (...) wrapper; keeping \
             the full definition text unstripped"
        );
        row.definition.clone()
    });
    // Module docs above: pg_constraint.conname is NOT NULL, so this is
    // always Some -- the model's own None/anonymous case is never
    // produced by this introspector.
    let name = ObjectName::new(row.name).ok();
    DomainCheckConstraint::new(name, expression, !row.validated)
}

/// Maps [`DomainTypeRow`]s (query order) plus their [`DomainCheckRow`]s
/// (grouped by `domain_oid`, in `con.oid` order -- module docs above) to
/// `(schema, DomainType)` pairs, minting each [`EntityId`] as `dom_<oid>`
/// (the same `pg_type.oid`-anchored convention [`super::enum_types`]'s
/// own doc explains, applied to the `dom_` mnemonic prefix). A row whose
/// `schema_name`/`type_name`/`base_type` fails its value type's own
/// validation is skipped with a warning, not a whole-operation failure --
/// `schemas::to_schema_names`'s own precedent applies verbatim.
fn to_domain_types(
    domain_rows: Vec<DomainTypeRow>,
    check_rows: Vec<DomainCheckRow>,
) -> Vec<(ObjectName, DomainType)> {
    domain_rows
        .into_iter()
        .filter_map(|row| {
            let schema = match ObjectName::new(row.schema_name.clone()) {
                Ok(schema) => schema,
                Err(_) => {
                    tracing::warn!(
                        nspname = %row.schema_name,
                        oid = row.oid,
                        "domain type discovery skipped a row whose schema name is blank once \
                         trimmed"
                    );
                    return None;
                }
            };
            let name = match ObjectName::new(row.type_name.clone()) {
                Ok(name) => name,
                Err(_) => {
                    tracing::warn!(
                        typname = %row.type_name,
                        oid = row.oid,
                        "domain type discovery skipped a row whose type name is blank once \
                         trimmed"
                    );
                    return None;
                }
            };
            let base_type = match DataType::new(row.base_type.clone()) {
                Ok(base_type) => base_type,
                Err(_) => {
                    tracing::warn!(
                        base_type = %row.base_type,
                        oid = row.oid,
                        "domain type discovery skipped a row whose base type is blank once \
                         trimmed"
                    );
                    return None;
                }
            };
            let id = EntityId::new(format!("dom_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            let checks: Vec<DomainCheckConstraint> = check_rows
                .iter()
                .filter(|check| check.domain_oid == row.oid)
                .map(|check| {
                    to_check_constraint(DomainCheckRow {
                        domain_oid: check.domain_oid,
                        name: check.name.clone(),
                        definition: check.definition.clone(),
                        validated: check.validated,
                    })
                })
                .collect();
            Some((
                schema,
                DomainType::new(
                    id,
                    name,
                    base_type,
                    row.collation,
                    row.not_null,
                    row.default_expression,
                    checks,
                    row.comment,
                ),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn domain_row(
        schema: &str,
        oid: u32,
        name: &str,
        base_type: &str,
        not_null: bool,
    ) -> DomainTypeRow {
        DomainTypeRow {
            schema_name: schema.to_string(),
            oid,
            type_name: name.to_string(),
            base_type: base_type.to_string(),
            collation: None,
            not_null,
            default_expression: None,
            comment: None,
        }
    }

    fn check_row(domain_oid: u32, name: &str, definition: &str, validated: bool) -> DomainCheckRow {
        DomainCheckRow {
            domain_oid,
            name: name.to_string(),
            definition: definition.to_string(),
            validated,
        }
    }

    #[test]
    fn maps_a_domain_with_no_checks() {
        let mapped = to_domain_types(
            vec![domain_row("sales", 1, "email_address", "citext", false)],
            vec![],
        );
        assert_eq!(mapped.len(), 1);
        let (schema, domain) = &mapped[0];
        assert_eq!(schema.as_str(), "sales");
        assert_eq!(domain.id().as_str(), "dom_1");
        assert_eq!(domain.name().as_str(), "email_address");
        assert_eq!(domain.base_type().as_str(), "citext");
        assert!(!domain.not_null());
        assert!(domain.check_constraints().is_empty());
    }

    #[test]
    fn unwraps_standard_conforming_deparser_output_exactly() {
        // Captured from disposable postgres:14 and postgres:17 containers
        // under the default `standard_conforming_strings = on`:
        // `SELECT pg_get_constraintdef(oid, true) FROM pg_constraint
        // WHERE contypid = 'rv.d'::regtype`.
        let expression = r"strpos(VALUE, '\'::text) = 0 AND VALUE <> '--'::text";
        for (suffix, validated) in [("", true), (" NOT VALID", false)] {
            let mapped = to_domain_types(
                vec![domain_row("rv", 7, "d", "text", false)],
                vec![check_row(
                    7,
                    "d_check",
                    &format!("CHECK ({expression}){suffix}"),
                    validated,
                )],
            );
            let checks = mapped[0].1.check_constraints();
            assert_eq!(checks.len(), 1);
            assert_eq!(checks[0].expression(), expression, "suffix: {suffix:?}");
            assert_eq!(checks[0].not_valid(), !validated);
        }
    }

    #[test]
    fn attaches_a_valid_check_and_unwraps_its_expression() {
        let mapped = to_domain_types(
            vec![domain_row(
                "inventory",
                7,
                "positive_money",
                "numeric(12,2)",
                false,
            )],
            vec![check_row(
                7,
                "positive_money_check",
                "CHECK (VALUE > 0::numeric)",
                true,
            )],
        );
        let checks = mapped[0].1.check_constraints();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].expression(), "VALUE > 0::numeric");
        assert_eq!(
            checks[0].name().map(ObjectName::as_str),
            Some("positive_money_check")
        );
        assert!(!checks[0].not_valid());
    }

    #[test]
    fn a_not_valid_check_is_unwrapped_despite_its_trailing_suffix() {
        // Confirmed live: pg_get_constraintdef(oid, true) on a NOT VALID
        // domain check returns "CHECK (VALUE > 0) NOT VALID" -- does not
        // end in ')' at all (this module's own doc has the finding).
        let mapped = to_domain_types(
            vec![domain_row("probe", 9, "nv_dom", "integer", false)],
            vec![check_row(9, "nv_chk", "CHECK (VALUE > 0) NOT VALID", false)],
        );
        let checks = mapped[0].1.check_constraints();
        assert_eq!(checks[0].expression(), "VALUE > 0");
        assert!(checks[0].not_valid());
    }

    #[test]
    fn only_attaches_checks_belonging_to_the_matching_domain_oid() {
        let mapped = to_domain_types(
            vec![
                domain_row("sales", 1, "a", "text", false),
                domain_row("sales", 2, "b", "text", false),
            ],
            vec![
                check_row(1, "a_check", "CHECK (VALUE <> '')", true),
                check_row(2, "b_check", "CHECK (length(VALUE) > 0)", true),
            ],
        );
        assert_eq!(
            mapped[0].1.check_constraints()[0].expression(),
            "VALUE <> ''"
        );
        assert_eq!(
            mapped[1].1.check_constraints()[0].expression(),
            "length(VALUE) > 0"
        );
    }

    #[test]
    fn preserves_check_declaration_order() {
        let mapped = to_domain_types(
            vec![domain_row("sales", 1, "a", "text", false)],
            vec![
                check_row(1, "chk1", "CHECK (VALUE <> '')", true),
                check_row(1, "chk2", "CHECK (length(VALUE) < 100)", true),
            ],
        );
        let checks = mapped[0].1.check_constraints();
        assert_eq!(checks[0].expression(), "VALUE <> ''");
        assert_eq!(checks[1].expression(), "length(VALUE) < 100");
    }

    #[test]
    fn reflects_domain_level_not_null_and_default() {
        let mut row = domain_row("inventory", 3, "nn_dom", "integer", true);
        row.default_expression = Some("0".to_string());
        let mapped = to_domain_types(vec![row], vec![]);
        assert!(mapped[0].1.not_null());
        assert_eq!(mapped[0].1.default_expression(), Some("0"));
    }

    #[test]
    fn preserves_a_collation_override() {
        let mut row = domain_row("sales", 4, "x", "text", false);
        row.collation = Some("en_US.utf8".to_string());
        let mapped = to_domain_types(vec![row], vec![]);
        assert_eq!(mapped[0].1.collation(), Some("en_US.utf8"));
    }

    #[test]
    fn skips_a_row_whose_schema_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mapped = to_domain_types(
            vec![
                domain_row("   ", 1, "bogus", "text", false),
                domain_row("sales", 2, "email_address", "citext", false),
            ],
            vec![],
        );
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].1.name().as_str(), "email_address");
    }

    #[test]
    fn a_check_constraint_name_is_always_some_never_none() {
        // Module docs above: pg_constraint.conname is NOT NULL, so this
        // introspector never produces the model's own theoretical
        // anonymous-check (None) case.
        let mapped = to_domain_types(
            vec![domain_row("sales", 1, "a", "text", false)],
            vec![check_row(
                1,
                "auto_generated_name",
                "CHECK (VALUE <> '')",
                true,
            )],
        );
        assert!(mapped[0].1.check_constraints()[0].name().is_some());
    }
}
