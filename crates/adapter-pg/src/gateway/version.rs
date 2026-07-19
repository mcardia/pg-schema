//! Server-version gate (connection-management task 15): rejects a
//! successfully-connected server reporting a major version below
//! `pg_schema_core::connection::MIN_SUPPORTED_MAJOR_VERSION` -- the single
//! source of truth for the threshold; PRD scope is PostgreSQL 14-17, and
//! no upper bound exists (task 5 cascade review explicitly rejected a
//! `MAX_SUPPORTED_MAJOR_VERSION` counterpart). A pure function, not a
//! method on `TokioPostgresDbGateway`, so both `test_connection` (this
//! task) and `open_session` (task 16) can reuse it without duplicating the
//! parsing/comparison logic.
//!
//! ## Version source: the `server_version` connection parameter
//!
//! [`reject_if_unsupported`]'s caller (`gateway.rs`'s `finish`) reads
//! `tokio_postgres::Connection::parameter("server_version")` -- sourced
//! straight from the `ParameterStatus` messages the server sends during
//! the startup handshake, before `test_connection` ever issues its own
//! `SELECT version()` query. Two alternatives were considered and
//! rejected:
//!
//! - `SELECT version()`'s own return value (what `TestOutcome` itself
//!   carries): reusing it here would mean gating only *after* running a
//!   query against a server this gate might reject anyway, and `finish`
//!   would need to reorder its own logic around a value it does not have
//!   until that query already ran. The `server_version` parameter is
//!   already sitting on the `Connection` the instant `pg_config.connect`
//!   resolves, at zero extra round trips -- simpler, and cheaper for
//!   exactly the connections this gate exists to reject (it never even
//!   needs to run `SELECT version()` for those).
//! - `server_version_num` (`SHOW server_version_num` /
//!   `current_setting('server_version_num')`): a clean integer with
//!   nothing to parse, but not part of the fixed set of parameters
//!   `ParameterStatus` sends at startup -- reading it would need its own
//!   extra query, for a robustness margin this gate does not need (see
//!   below). Not worth the round trip (KISS).
//!
//! `server_version` itself is not the clean `"14"`/`"17"` one might
//! expect: verified empirically against a real, disposable `postgres:17`
//! container, the official Debian-based image reports
//! `"17.10 (Debian 17.10-1.pgdg13+1)"` for *both* `SHOW server_version`
//! and `SELECT version()` -- the packaging suffix is not unique to the
//! `SELECT version()` banner, so switching source would not have avoided
//! it anyway. [`parse_major_version`] handles this by taking only the
//! leading run of ASCII digits, which is exactly the major version number
//! under every PostgreSQL version-string format this app can meet:
//! `"14.19"`, `"17.10 (Debian ...)"`, and the pre-PG10 `"9.6.24"`
//! three-part scheme alike (that scheme's own leading number is still the
//! value this gate needs to compare against 14, since every pre-10 major
//! is below the floor regardless of how its minor/patch parts are read).
//!
//! ## Failing open, not closed
//!
//! If `server_version` cannot be parsed at all (no leading digit -- never
//! observed against any real PostgreSQL release, past or present, all of
//! which send a numeric `server_version`) or is passed as an empty string,
//! [`reject_if_unsupported`] returns `None`: the connection is allowed to
//! proceed rather than rejected. This gate exists to give the user an
//! actionable message for a real, known-unsupported server, not as a
//! security boundary -- misreporting a perfectly good, supported server as
//! unsupported because of an unparseable string would be a strictly worse
//! failure mode than the purely theoretical risk of letting an
//! unparseable one slip through ungated (KISS: no defensive code for a
//! shape no real server has ever produced).

use pg_schema_core::connection::{ConnectionFailure, MIN_SUPPORTED_MAJOR_VERSION};

/// Parses the leading run of ASCII digits in `server_version` (the
/// `server_version` connection-parameter value) as the server's major
/// version number -- see this module's doc for why that leading run is
/// always the major version, regardless of what trails it. `None` when
/// `server_version` does not start with an ASCII digit at all (this
/// module's doc, "Failing open, not closed").
fn parse_major_version(server_version: &str) -> Option<u32> {
    let digits: String = server_version
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Returns the categorized rejection when `server_version`'s major version
/// is below [`MIN_SUPPORTED_MAJOR_VERSION`], carrying `server_version`
/// verbatim (`ConnectionFailure::UnsupportedVersion`'s own doc: "the UI
/// can state which version was found"). Returns `None` both when the
/// server is supported *and* when `server_version` could not be parsed at
/// all (this module's doc, "Failing open, not closed") -- either way, the
/// caller should proceed rather than reject.
pub(crate) fn reject_if_unsupported(server_version: &str) -> Option<ConnectionFailure> {
    let major = parse_major_version(server_version)?;
    (major < MIN_SUPPORTED_MAJOR_VERSION)
        .then(|| ConnectionFailure::UnsupportedVersion(server_version.to_string()))
}

#[cfg(test)]
mod tests {
    use pg_schema_core::connection::ConnectionFailure;

    use super::{parse_major_version, reject_if_unsupported};

    #[test]
    fn parses_the_leading_major_version_from_a_plain_two_part_version() {
        assert_eq!(parse_major_version("14.19"), Some(14));
    }

    #[test]
    fn parses_the_leading_major_version_from_a_debian_packaged_suffix() {
        // The exact shape empirically observed from a real, official
        // `postgres:17` Docker image's own `SHOW server_version` (this
        // module's own doc) -- not a guess.
        assert_eq!(
            parse_major_version("17.10 (Debian 17.10-1.pgdg13+1)"),
            Some(17)
        );
    }

    #[test]
    fn parses_the_leading_major_version_from_a_pre_pg10_three_part_version() {
        assert_eq!(parse_major_version("9.6.24"), Some(9));
    }

    #[test]
    fn parses_a_bare_major_version_with_no_trailing_text() {
        assert_eq!(parse_major_version("14"), Some(14));
    }

    #[test]
    fn returns_none_for_a_string_with_no_leading_digit() {
        assert_eq!(parse_major_version("unknown"), None);
    }

    #[test]
    fn returns_none_for_an_empty_string() {
        assert_eq!(parse_major_version(""), None);
    }

    #[test]
    fn rejects_a_version_below_the_minimum() {
        assert_eq!(
            reject_if_unsupported("13.4"),
            Some(ConnectionFailure::UnsupportedVersion("13.4".to_string()))
        );
    }

    #[test]
    fn rejects_a_version_below_the_minimum_with_a_debian_suffix() {
        assert_eq!(
            reject_if_unsupported("13.19 (Debian 13.19-1.pgdg120+1)"),
            Some(ConnectionFailure::UnsupportedVersion(
                "13.19 (Debian 13.19-1.pgdg120+1)".to_string()
            ))
        );
    }

    #[test]
    fn allows_the_minimum_supported_version_exactly() {
        assert_eq!(reject_if_unsupported("14.0"), None);
    }

    #[test]
    fn allows_versions_above_the_minimum() {
        for version in ["15.4", "16.2", "17.10 (Debian 17.10-1.pgdg13+1)"] {
            assert_eq!(reject_if_unsupported(version), None);
        }
    }

    #[test]
    fn allows_an_unparseable_version_string_through_rather_than_rejecting_it() {
        // "Failing open, not closed" (this module's own doc) -- no real
        // server produces this shape, but an ungated pass-through is the
        // documented, deliberate choice if one somehow did.
        assert_eq!(reject_if_unsupported("unknown"), None);
    }
}
