//! Builds a `tokio_postgres::Config` from a `ConnectionDefinition` plus an
//! already-resolved, optional credential
//! (`pg_schema_core::ports::db_gateway`'s "Credential channel" section:
//! `DbGateway` never resolves a `Secret` itself, only accepts one its
//! caller already resolved).

use std::time::Duration;

use pg_schema_core::connection::ConnectionDefinition;
use pg_schema_core::ports::Secret;

use super::tls;

/// How long the initial TCP dial may take before `tokio_postgres` reports
/// [`pg_schema_core::connection::ConnectionFailure::NetworkUnreachable`]
/// (`error::map_connect_error`'s "error connecting to server" branch) --
/// generous for a real network hop, short enough that a black-holed host
/// does not hang the whole attempt indefinitely even without an explicit
/// user cancellation (ADR-006 cancellation is still the primary, immediate
/// way out of a stuck attempt; this is a defensive upper bound underneath
/// it). Bounds only the TCP dial itself
/// (`tokio_postgres`'s own `connect_socket` step, driven by
/// `Config::connect_timeout`) -- not the TLS handshake or the
/// authentication exchange that follow it.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Builds the `tokio_postgres::Config` for one `test_connection` attempt.
/// `credential` is `None` for passwordless auth or the not-yet-supplied
/// case (`db_gateway`'s "Credential channel" section) -- when absent, no
/// password is set on the config at all, so `tokio_postgres` negotiates
/// whatever passwordless method the server's `pg_hba.conf` allows (`trust`,
/// `peer`, ...).
pub(crate) fn build(
    definition: &ConnectionDefinition,
    credential: Option<&Secret>,
) -> tokio_postgres::Config {
    let mut config = tokio_postgres::Config::new();
    config
        .host(definition.host().as_str())
        .port(definition.port().value())
        .dbname(definition.database().as_str())
        .user(definition.user().as_str())
        .ssl_mode(tls::ssl_mode(definition.tls_mode()))
        .connect_timeout(CONNECT_TIMEOUT);

    if let Some(secret) = credential {
        config.password(secret.expose_secret());
    }

    config
}

#[cfg(test)]
mod tests {
    use pg_schema_core::connection::{
        ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
    };
    use pg_schema_core::ports::Secret;
    use tokio_postgres::config::{Host as ConfigHost, SslMode};

    use super::build;

    fn definition(tls_mode: TlsMode) -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new("prod").unwrap(),
            Host::new("db.example.com").unwrap(),
            Port::new(5433).unwrap(),
            DatabaseName::new("app").unwrap(),
            Username::new("alice").unwrap(),
            tls_mode,
        )
    }

    #[test]
    fn maps_host_port_database_and_user() {
        let config = build(&definition(TlsMode::Disable), None);

        assert!(matches!(
            config.get_hosts(),
            [ConfigHost::Tcp(host)] if host == "db.example.com"
        ));
        assert_eq!(config.get_ports(), [5433]);
        assert_eq!(config.get_dbname(), Some("app"));
        assert_eq!(config.get_user(), Some("alice"));
    }

    #[test]
    fn no_credential_leaves_the_password_unset() {
        let config = build(&definition(TlsMode::Disable), None);

        assert_eq!(config.get_password(), None);
    }

    #[test]
    fn a_credential_sets_the_password() {
        let secret = Secret::new("s3cret");

        let config = build(&definition(TlsMode::Disable), Some(&secret));

        assert_eq!(config.get_password(), Some("s3cret".as_bytes()));
    }

    #[test]
    fn disable_negotiates_ssl_mode_disable() {
        let config = build(&definition(TlsMode::Disable), None);

        assert_eq!(config.get_ssl_mode(), SslMode::Disable);
    }

    #[test]
    fn require_and_verify_full_both_negotiate_ssl_mode_require() {
        assert_eq!(
            build(&definition(TlsMode::Require), None).get_ssl_mode(),
            SslMode::Require
        );
        assert_eq!(
            build(&definition(TlsMode::VerifyFull), None).get_ssl_mode(),
            SslMode::Require
        );
    }

    #[test]
    fn sets_a_bounded_connect_timeout() {
        let config = build(&definition(TlsMode::Disable), None);

        assert!(config.get_connect_timeout().is_some());
    }
}
