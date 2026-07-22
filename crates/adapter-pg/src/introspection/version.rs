//! The PG 14-17 catalog version-compatibility layer (ADR-008;
//! `docs/c4/reverse-engineering-c3.puml`'s "Version Compatibility Layer":
//! "Selects catalog query variants by server_version_num across PG 14-17;
//! refuses unsupported versions") -- resolves a connected server's
//! `server_version_num` to the [`CatalogVersion`] variant whose
//! pg_catalog query set (tasks 10-16) applies, or refuses it when it
//! falls outside the range this layer has variants for.
//!
//! ## Relationship to the connection-level gate (`gateway::version`)
//!
//! `crate::gateway::version` (connection-management task 15) is a
//! different mechanism for a different purpose: it runs once, at
//! connect/test-connection time, parsing the `server_version`
//! connection-parameter *string* (e.g. `"17.10 (Debian ...)"`), and
//! refuses to let a below-PG-14 server's connection succeed at all -- see
//! that module's own doc for its full design rationale, including why it
//! deliberately fails open on an unparseable string. By the time
//! anything in this module runs, a session has already passed that gate,
//! so it is already known to report a major version of at least
//! `MIN_SUPPORTED_MAJOR_VERSION` (14). This module answers a *different*
//! question ADR-008 poses explicitly: which of the four PG 14-17
//! pg_catalog query variants applies, keyed on `server_version_num` --
//! the clean integer form (e.g. `170010`), distinct from the
//! `server_version` string the connection gate reads.
//!
//! This module is not a second connection-refusal mechanism: nothing
//! here aborts a connection or produces a
//! `pg_schema_core::connection::ConnectionFailure`. It only reports its
//! own local [`UnsupportedCatalogVersion`] to whichever future caller
//! (tasks 10-16's `Introspector` implementation) asks it which query
//! variant to use.
//!
//! ## Why this layer still refuses out-of-range versions, defensively
//!
//! ADR-008 scopes the version-compatibility layer to exactly "PostgreSQL
//! 14-17" -- unlike the connection gate's `MIN_SUPPORTED_MAJOR_VERSION`,
//! which deliberately carries no upper bound (that constant's own doc:
//! "a server reporting a newer major than this app has been tested
//! against is never rejected... only versions below it are"). Two shapes
//! can therefore reach this layer that the connection gate does not
//! block:
//!
//! - **Below 14** should never happen -- refusing a connection below the
//!   floor is the connection gate's whole job -- but this layer refuses
//!   it anyway rather than silently (mis)mapping it to PG 14's query
//!   variant. Defense in depth, not a duplicate of the connection gate:
//!   this layer has no connection to abort, only a variant-selection
//!   request to decline.
//! - **Above 17** genuinely can happen: the connection gate has no
//!   ceiling, so a server running a PostgreSQL major newer than this app
//!   has ever been extended for connects successfully and can still
//!   reach this layer. This layer has no query variant for such a
//!   server and must not guess one -- picking the wrong catalog shape
//!   could silently produce a wrong or incomplete model (the spec's
//!   100%-entity-coverage acceptance criterion), which is a strictly
//!   worse failure mode than refusing outright. This is the opposite
//!   trade-off from `gateway::version`'s deliberate "fails open, not
//!   closed": that gate is not a correctness boundary, but the query
//!   variant this layer selects *is* one -- introspection fidelity
//!   depends on it.
//!
//! ## Two entry points, composable
//!
//! [`resolve_catalog_version`] takes the already-parsed integer, since
//! its future callers (one per introspection query area, tasks 10-16)
//! each want to resolve it once per session and then dispatch
//! repeatedly -- unlike `gateway::version::reject_if_unsupported`, which
//! has exactly one call site and so takes the raw connection-parameter
//! string directly. [`parse_server_version_num`] is the separate,
//! reusable parsing step for whichever task first reads the raw
//! `current_setting('server_version_num')` / `SHOW server_version_num`
//! result -- a plain digit string (e.g. `"170010"`), with no packaging
//! suffix to strip, unlike `server_version` (ADR-008's own words call
//! `server_version_num` "the clean integer form"). Executing that query
//! at all is out of this task's scope (`crate::ports::DbSession` exposes
//! no query-execution method yet); both functions here are pure and
//! testable without one.

use pg_schema_core::connection::MIN_SUPPORTED_MAJOR_VERSION;
use thiserror::Error;

/// The four PostgreSQL major-version pg_catalog query variants ADR-008's
/// version-compatibility layer covers, declared in ascending order so the
/// derived `Ord` mirrors pg_dump's own `>=`-threshold style of version
/// checks (its published queries are ADR-008's stated reference for
/// version handling): future per-entity introspection code (tasks 10-16)
/// can write `catalog_version >= CatalogVersion::V15` for a feature added
/// in 15 and still present in every later major, instead of re-listing
/// every later variant by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CatalogVersion {
    V14,
    V15,
    V16,
    V17,
}

/// The version-compatibility layer's own refusal -- distinct from
/// `pg_schema_core::connection::ConnectionFailure::UnsupportedVersion`
/// (the connection-level gate's refusal type): this layer never aborts a
/// connection, it only reports that it has no query variant for the
/// `server_version_num` it was asked to resolve (module doc: "Why this
/// layer still refuses out-of-range versions, defensively").
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UnsupportedCatalogVersion {
    /// The raw `server_version_num` text could not be parsed as an
    /// integer at all -- never observed against a real PostgreSQL server
    /// (module doc: "the clean integer form"), but this layer fails
    /// closed on it regardless, unlike `gateway::version`'s deliberate
    /// fail-open, since guessing a query variant risks silently wrong
    /// introspection results.
    #[error("server_version_num {0:?} is not a valid integer")]
    Unparseable(String),
    /// Below [`MIN_SUPPORTED_MAJOR_VERSION`] (14) -- should already be
    /// unreachable behind the connection gate; refused here anyway
    /// (defense in depth, module doc).
    #[error(
        "server_version_num {0} reports a major version below the minimum this app supports (14)"
    )]
    BelowSupportedRange(u32),
    /// Above 17 -- the connection gate has no ceiling (its own doc), so
    /// this can genuinely reach this layer for a PostgreSQL major newer
    /// than any query variant it has been extended for.
    #[error(
        "server_version_num {0} reports a major version this catalog version layer has no query variant for (highest supported: 17)"
    )]
    AboveSupportedRange(u32),
}

/// Parses `raw` (a `server_version_num` value as reported by
/// `current_setting('server_version_num')` / `SHOW server_version_num` --
/// a plain digit string) into the integer [`resolve_catalog_version`]
/// takes. `None` if `raw` is not a valid, non-negative integer once
/// surrounding whitespace is trimmed.
pub fn parse_server_version_num(raw: &str) -> Option<u32> {
    raw.trim().parse().ok()
}

/// Resolves `server_version_num` (the integer form, e.g. `170010` for
/// PostgreSQL 17.10) to the [`CatalogVersion`] variant whose query set
/// applies, or the reason it refuses -- see the module doc for exactly
/// which out-of-range shapes reach this layer and why both are refused
/// rather than guessed.
pub fn resolve_catalog_version(
    server_version_num: u32,
) -> Result<CatalogVersion, UnsupportedCatalogVersion> {
    let major = server_version_num / 10_000;

    match major {
        _ if major < MIN_SUPPORTED_MAJOR_VERSION => Err(
            UnsupportedCatalogVersion::BelowSupportedRange(server_version_num),
        ),
        14 => Ok(CatalogVersion::V14),
        15 => Ok(CatalogVersion::V15),
        16 => Ok(CatalogVersion::V16),
        17 => Ok(CatalogVersion::V17),
        _ => Err(UnsupportedCatalogVersion::AboveSupportedRange(
            server_version_num,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CatalogVersion, UnsupportedCatalogVersion, parse_server_version_num,
        resolve_catalog_version,
    };

    #[test]
    fn parses_a_plain_server_version_num() {
        assert_eq!(parse_server_version_num("170010"), Some(170_010));
    }

    #[test]
    fn parses_a_server_version_num_with_surrounding_whitespace() {
        assert_eq!(parse_server_version_num(" 140005 \n"), Some(140_005));
    }

    #[test]
    fn returns_none_for_a_non_numeric_string() {
        assert_eq!(parse_server_version_num("unknown"), None);
    }

    #[test]
    fn returns_none_for_an_empty_string() {
        assert_eq!(parse_server_version_num(""), None);
    }

    #[test]
    fn returns_none_for_a_negative_number() {
        assert_eq!(parse_server_version_num("-1"), None);
    }

    #[test]
    fn resolves_the_minimum_pg14_server_version_num() {
        assert_eq!(resolve_catalog_version(140_000), Ok(CatalogVersion::V14));
    }

    #[test]
    fn resolves_the_maximum_pg14_server_version_num() {
        assert_eq!(resolve_catalog_version(149_999), Ok(CatalogVersion::V14));
    }

    #[test]
    fn resolves_a_pg15_server_version_num() {
        assert_eq!(resolve_catalog_version(150_003), Ok(CatalogVersion::V15));
    }

    #[test]
    fn resolves_a_pg16_server_version_num() {
        assert_eq!(resolve_catalog_version(160_004), Ok(CatalogVersion::V16));
    }

    #[test]
    fn resolves_a_pg17_server_version_num_with_a_minor_release() {
        assert_eq!(resolve_catalog_version(170_010), Ok(CatalogVersion::V17));
    }

    #[test]
    fn resolves_the_maximum_pg17_server_version_num() {
        assert_eq!(resolve_catalog_version(179_999), Ok(CatalogVersion::V17));
    }

    #[test]
    fn refuses_a_server_version_num_below_the_minimum() {
        assert_eq!(
            resolve_catalog_version(130_004),
            Err(UnsupportedCatalogVersion::BelowSupportedRange(130_004))
        );
    }

    #[test]
    fn refuses_a_zero_server_version_num() {
        assert_eq!(
            resolve_catalog_version(0),
            Err(UnsupportedCatalogVersion::BelowSupportedRange(0))
        );
    }

    #[test]
    fn refuses_a_server_version_num_above_the_maximum() {
        assert_eq!(
            resolve_catalog_version(180_000),
            Err(UnsupportedCatalogVersion::AboveSupportedRange(180_000))
        );
    }

    #[test]
    fn refuses_a_far_future_server_version_num() {
        assert_eq!(
            resolve_catalog_version(990_000),
            Err(UnsupportedCatalogVersion::AboveSupportedRange(990_000))
        );
    }

    #[test]
    fn catalog_versions_are_ordered_ascending_by_major() {
        assert!(CatalogVersion::V14 < CatalogVersion::V15);
        assert!(CatalogVersion::V15 < CatalogVersion::V16);
        assert!(CatalogVersion::V16 < CatalogVersion::V17);
        assert!(CatalogVersion::V17 >= CatalogVersion::V15);
    }

    #[test]
    fn below_and_above_supported_range_are_distinguishable() {
        assert_ne!(
            UnsupportedCatalogVersion::BelowSupportedRange(130_000),
            UnsupportedCatalogVersion::AboveSupportedRange(130_000)
        );
    }

    #[test]
    fn unparseable_display_includes_the_offending_raw_text() {
        let failure = UnsupportedCatalogVersion::Unparseable("banana".to_string());
        assert!(failure.to_string().contains("banana"));
    }

    #[test]
    fn below_supported_range_display_includes_the_offending_number() {
        let failure = UnsupportedCatalogVersion::BelowSupportedRange(130_004);
        assert!(failure.to_string().contains("130004"));
    }

    #[test]
    fn above_supported_range_display_includes_the_offending_number() {
        let failure = UnsupportedCatalogVersion::AboveSupportedRange(180_000);
        assert!(failure.to_string().contains("180000"));
    }
}
