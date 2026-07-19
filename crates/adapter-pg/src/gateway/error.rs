//! Maps a `tokio_postgres::Error` from a connect-plus-`SELECT version()`
//! attempt onto one of the four fixed
//! [`ConnectionFailure`](pg_schema_core::connection::ConnectionFailure)
//! categories (task 5) -- this task's central, and hardest, judgment call,
//! because `tokio_postgres::Error` exposes almost nothing publicly to
//! categorize on: its own `Kind` enum (Io/Connect/Tls/Authentication/Config/Db/...)
//! is private to that crate, and every one of its own constructors
//! (`Error::connect`, `Error::tls`, `Error::db`, `Error::config`, ...) is
//! `pub(crate)`, so no dependent crate can even fabricate a synthetic
//! `Error` value for a unit test. What remains publicly observable, and is
//! what this function relies on:
//!
//! - [`tokio_postgres::Error::as_db_error`] -- `Some` exactly when the
//!   server itself answered with a real `ErrorResponse` (a genuine
//!   Postgres-level rejection, carrying a `SqlState`); `None` for every
//!   connection-establishment failure below the protocol level (DNS,
//!   refused, timed out, TLS handshake, the client's own missing-password
//!   refusal, ...).
//! - [`tokio_postgres::Error`]'s `Display` text, which differs by the
//!   error's private `Kind` even though the `Kind` itself is not
//!   nameable: `"error connecting to server"` for a TCP-dial-phase
//!   failure (`Kind::Connect` -- DNS, refused, and a `connect_timeout`
//!   expiring all share this one message; the core doc for
//!   `NetworkUnreachable` already names "timeout" as part of this
//!   category), `"error performing TLS handshake"` for `Kind::Tls`
//!   (covers both a real rustls handshake failure and PostgreSQL's own
//!   "server does not support TLS" rejection -- `tokio_postgres` itself
//!   does not distinguish these two at the `Kind` level, so neither does
//!   this function), `"authentication error"` for `Kind::Authentication`
//!   (a SASL/MD5 *protocol*-level problem, distinct from the server simply
//!   rejecting the credentials it received -- see below). This is
//!   admittedly fragile against a future `tokio_postgres` major version
//!   changing this wording -- the least-bad option available given the
//!   crate's own public surface, and exactly why the dependency-currency
//!   policy's 30-day vetting window for minor/major bumps exists.
//! - [`tokio_postgres::Config::get_password`] -- public, and the *typed*
//!   signal this function prefers over another `Display` substring for
//!   the one remaining ambiguous case: see "The missing-password case"
//!   below.
//!
//! A genuine `SqlState::INVALID_PASSWORD` / `INVALID_AUTHORIZATION_SPECIFICATION`
//! `DbError` (wrong password, or no matching `pg_hba.conf` entry) is the
//! only reachable path this module can prove without a real server, and
//! the only one this task's Docker-gated integration family
//! (`tests/postgres_integration.rs`) actually exercises for `AuthFailed`.
//! Any *other* `DbError` (e.g. `SqlState::INVALID_CATALOG_NAME` for a
//! nonexistent database name, reachable only after role authentication
//! already succeeded) also maps to `AuthFailed` here -- a deliberate,
//! documented fallback, not a considered category: the fixed
//! four-variant `ConnectionFailure` enum (task 5, out of this task's scope
//! to extend) has no "connected fine, but this specific request was still
//! refused" variant, and `AuthFailed`'s "the server rejected this
//! connection attempt" framing is the closest of the four that exist. This
//! fallback has no dedicated test of its own (triggering a real, distinct
//! `DbError` shape beyond `INVALID_PASSWORD` is out of this task's scope),
//! but shares the exact same code path already proven by the
//! `INVALID_PASSWORD` case.
//!
//! ## The missing-password case
//!
//! `tokio_postgres::connect_raw`'s own `authenticate` function refuses,
//! client-side, to even attempt authentication when the server demands a
//! credential (`AuthenticationCleartextPassword`/`AuthenticationMd5Password`/
//! `AuthenticationSasl`) and `Config::password` is `None`: it returns
//! `Error::config("password missing".into())` -- a `Kind::Config` error,
//! `Display` text `"invalid configuration"` -- without ever sending
//! anything back to the server. This is squarely an authentication
//! problem (the port's own `Option<Secret>` "not-yet-prompted" case,
//! `db_gateway.rs`'s "Credential channel" section, exists precisely
//! because a real caller may not have a password yet), not a network one,
//! but nothing distinguishes it from a genuine `Kind::Connect`/`Kind::Io`
//! dial failure by `Display` text alone worth trusting: `Kind::Config`'s
//! own message, `"invalid configuration"`, is generic and shared with
//! unrelated config-validation failures (missing host, mismatched
//! host/port counts, ...) this adapter's own `config::build` never
//! produces in practice -- matching it directly would be exactly as
//! fragile as the two substring checks above, and no more precise.
//!
//! Two structural (non-`Display`) signals combine to make this
//! unambiguous instead:
//! - `Config::get_password().is_none()` (public,
//!   [`tokio_postgres::Config::get_password`]): the caller already knows
//!   whether it supplied a credential for this specific attempt.
//! - Whether the error's `source()` downcasts to a real `std::io::Error`:
//!   every genuine socket-level failure (`Kind::Connect`'s dial,
//!   `Kind::Io`'s post-connect read/write) is constructed from one
//!   (`Error::connect`/`Error::io`, both `pub(crate) fn(e: io::Error)`),
//!   while the missing-password `Kind::Config` error boxes a plain string
//!   (`"password missing".into()`) and never touches a socket at all.
//!
//! Checking `get_password().is_none()` *alone* would be wrong: a refused
//! or unreachable connection attempted with no credential (a legitimate,
//! tested case -- `error::tests::a_refused_connection_maps_to_network_unreachable`
//! passes `credential: None`) would then be misreported as `AuthFailed`
//! too. Requiring *both* -- no password supplied, *and* the failure did
//! not come from a real `io::Error` -- correctly isolates only the
//! client-side "you never gave me a password to try" refusal, without
//! disturbing the genuine network-failure case.
//!
//! ## TLS-shape completeness (connection-management task 15)
//!
//! The single `message.contains("TLS handshake")` check above is a
//! *complete* categorization of every TLS failure shape `tokio_postgres`'s
//! public API can produce, not merely the one shape (server refuses TLS
//! outright, the `'N'` reply under `SslMode::Require`) task 14's own test
//! happened to cover first. `tokio_postgres::Error::tls` -- the *only*
//! constructor of the `Kind::Tls` variant whose `Display` text is this
//! exact string (grepping this crate's own source confirms every one of
//! its call sites) -- is used for every failure `connect_tls` can produce:
//! the server declining TLS, a missing hostname, *and* the actual
//! `tls.connect(stream)` call that performs the real handshake and
//! certificate verification. A `rustls` certificate-verification failure
//! (untrusted/self-signed issuer, hostname/IP mismatch, or any other
//! verification error) surfaces from that same `tls.connect` call, gets
//! wrapped by the *same* `Error::tls(e.into())`, and therefore produces
//! the *same* `Kind::Tls`/`"error performing TLS handshake"` shape this
//! function already recognizes -- no separate branch was needed to make
//! this function correct for that shape; `test_support::spawn_self_signed_tls_server`
//! and this module's own
//! `a_self_signed_certificate_under_verify_full_maps_to_tls_failed` test
//! (plus `gateway.rs`'s equivalent end-to-end test through the real
//! `TokioPostgresDbGateway`) exist to *prove* that claim against a real
//! `rustls` handshake, not to add new categorization logic for it.

use pg_schema_core::connection::ConnectionFailure;
use tokio_postgres::error::SqlState;

/// See this module's doc for the categorization rules and their limits.
pub(crate) fn map_connect_error(
    error: &tokio_postgres::Error,
    config: &tokio_postgres::Config,
) -> ConnectionFailure {
    if let Some(db_error) = error.as_db_error() {
        let code = db_error.code();
        if *code != SqlState::INVALID_PASSWORD
            && *code != SqlState::INVALID_AUTHORIZATION_SPECIFICATION
        {
            tracing::debug!(
                sqlstate = code.code(),
                "Postgres rejected the connection attempt with an error code outside the \
                 recognized authentication-failure set; still mapped to AuthFailed as the \
                 closest of the four fixed categories (see this module's doc)"
            );
        }
        return ConnectionFailure::AuthFailed;
    }

    let message = error.to_string();
    if message.contains("TLS handshake") {
        return ConnectionFailure::TlsFailed;
    }
    if message.contains("authentication error") {
        return ConnectionFailure::AuthFailed;
    }

    // Neither a DbError nor one of the two message-distinguishable kinds
    // above. What remains reachable here is a genuine socket-level
    // failure (`Kind::Connect`/`Kind::Io`, always sourced from a real
    // `std::io::Error`) and the client-side missing-password refusal
    // (`Kind::Config`, never sourced from one) -- see this module's doc,
    // "The missing-password case", for why both signals below are needed
    // together.
    let is_raw_io_failure = std::error::Error::source(error)
        .is_some_and(|source| source.downcast_ref::<std::io::Error>().is_some());

    if config.get_password().is_none() && !is_raw_io_failure {
        ConnectionFailure::AuthFailed
    } else {
        ConnectionFailure::NetworkUnreachable
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pg_schema_core::connection::ConnectionFailure;
    use tokio_postgres::Config;
    use tokio_postgres::config::SslMode;

    use super::map_connect_error;
    use crate::gateway::{test_support, tls};

    /// A tiny, dedicated multi-thread runtime for driving one real (but
    /// hermetic, loopback-only) `tokio_postgres::connect` attempt per test
    /// -- these tests need genuine `tokio_postgres::Error` values, and
    /// nothing outside the `tokio_postgres` crate can fabricate one
    /// directly (this module's own doc).
    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn a_refused_connection_maps_to_network_unreachable() {
        let port = test_support::refused_port();

        let mut config = Config::new();
        config
            .host("127.0.0.1")
            .port(port)
            .user("probe")
            .dbname("probe")
            .connect_timeout(Duration::from_secs(2));

        let error = runtime()
            .block_on(config.connect(tokio_postgres::NoTls))
            .err()
            .expect("nothing is listening on this port");

        assert_eq!(
            map_connect_error(&error, &config),
            ConnectionFailure::NetworkUnreachable
        );
    }

    #[test]
    fn a_refused_connection_with_a_credential_also_maps_to_network_unreachable() {
        // Same as above but with a password set, to prove the new
        // `get_password().is_none()` signal does not accidentally start
        // mattering when a real, unrelated network failure happens to
        // co-occur with *having* set a password (it shouldn't, and this
        // asserts the io::Error-source guard, not just the password
        // check, is doing real work).
        let port = test_support::refused_port();

        let mut config = Config::new();
        config
            .host("127.0.0.1")
            .port(port)
            .user("probe")
            .dbname("probe")
            .password("s3cret")
            .connect_timeout(Duration::from_secs(2));

        let error = runtime()
            .block_on(config.connect(tokio_postgres::NoTls))
            .err()
            .expect("nothing is listening on this port");

        assert_eq!(
            map_connect_error(&error, &config),
            ConnectionFailure::NetworkUnreachable
        );
    }

    #[test]
    fn a_server_declining_tls_maps_to_tls_failed() {
        let (port, server) = test_support::spawn_tls_declining_server();

        let mut config = Config::new();
        config
            .host("127.0.0.1")
            .port(port)
            .user("probe")
            .dbname("probe")
            .ssl_mode(SslMode::Require)
            .connect_timeout(Duration::from_secs(2));

        let error = runtime()
            .block_on(config.connect(tls::danger_accepting_connector()))
            .err()
            .expect("this fake server always declines TLS");

        server.join().unwrap();
        assert_eq!(
            map_connect_error(&error, &config),
            ConnectionFailure::TlsFailed
        );
    }

    #[test]
    fn a_server_demanding_a_password_that_was_never_supplied_maps_to_auth_failed() {
        let (port, server) = test_support::spawn_password_required_server();

        let mut config = Config::new();
        config
            .host("127.0.0.1")
            .port(port)
            .user("probe")
            .dbname("probe")
            .connect_timeout(Duration::from_secs(2));
        // Deliberately no `.password(...)` call -- this is exactly the
        // port's "not-yet-prompted" `credential: None` case
        // (`db_gateway.rs`'s "Credential channel" section).

        let error = runtime()
            .block_on(config.connect(tokio_postgres::NoTls))
            .err()
            .expect("this fake server always demands a password the client never supplied");

        server.join().unwrap();
        assert_eq!(
            map_connect_error(&error, &config),
            ConnectionFailure::AuthFailed,
            "a server demanding a password the client never supplied must be reported as \
             AuthFailed, not NetworkUnreachable"
        );
    }

    #[test]
    fn a_self_signed_certificate_under_verify_full_maps_to_tls_failed() {
        let (port, server) = test_support::spawn_self_signed_tls_server();

        let mut config = Config::new();
        config
            .host("127.0.0.1")
            .port(port)
            .user("probe")
            .dbname("probe")
            .ssl_mode(SslMode::Require)
            .connect_timeout(Duration::from_secs(2));

        let connector =
            tls::native_roots_connector().expect("native roots load on this development machine");
        let error = runtime()
            .block_on(config.connect(connector))
            .err()
            .expect("a self-signed certificate must fail verification under VerifyFull");

        server.join().unwrap();
        assert_eq!(
            map_connect_error(&error, &config),
            ConnectionFailure::TlsFailed,
            "a certificate-verification failure must be categorized identically to an outright \
             TLS refusal (this module's own doc, \"TLS-shape completeness\")"
        );
    }

    // A genuine `SqlState::INVALID_PASSWORD`/`INVALID_AUTHORIZATION_SPECIFICATION`
    // `DbError` cannot be produced hermetically: it requires a real server
    // completing role authentication and then rejecting it, which needs
    // real SCRAM/MD5 protocol negotiation this test suite does not
    // reimplement. `tests/postgres_integration.rs`'s
    // `reports_auth_failed_for_a_wrong_password` is the test that proves
    // this module's `AuthFailed` branch against a real, disposable
    // PostgreSQL container.
}
