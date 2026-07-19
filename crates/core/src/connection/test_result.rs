//! The categorized outcome of testing (or opening) a PostgreSQL connection:
//! [`TestOutcome`] on success, [`ConnectionFailure`] on failure — the result
//! shape `DbGateway::test_connection` (task 6) returns.
//!
//! Both types are adapter-agnostic by design: neither carries a
//! `tokio-postgres`/rustls source-error payload, which would drag adapter
//! types into the pure core (docs/standards/TESTING.md pure-core guard). The
//! adapter-pg gateway (task 14) maps its concrete connection errors into one
//! of the four [`ConnectionFailure`] categories; the UI (tasks 17/19) maps
//! each category to an i18n message key (docs/standards/logging-errors.md).

use thiserror::Error;

/// The minimum PostgreSQL major version this app supports (PRD scope:
/// PostgreSQL 14-17) -- the single source of truth for the version-gate
/// threshold `adapter-pg`'s `DbGateway` enforces after a successful
/// connect (connection-management task 15; consumed by
/// `adapter-pg::gateway::version`). No upper bound is defined: the PRD
/// only blocks versions *below* 14 (task 5 cascade review explicitly
/// rejected a `MAX_SUPPORTED_MAJOR_VERSION` counterpart) -- a server
/// reporting a newer major than this app has been tested against is never
/// rejected by this threshold, only versions below it are.
pub const MIN_SUPPORTED_MAJOR_VERSION: u32 = 14;

/// Successful outcome of testing (or opening) a connection: the server
/// accepted the connection and answered `SELECT version()`. Carries the
/// server-reported version string so the UI can display it (spec: "success
/// is reported... with server version"). The adapter decides the exact text
/// it passes in; core treats it as an opaque, display-ready string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestOutcome {
    server_version: String,
}

impl TestOutcome {
    pub fn new(server_version: impl Into<String>) -> Self {
        Self {
            server_version: server_version.into(),
        }
    }

    pub fn server_version(&self) -> &str {
        &self.server_version
    }
}

/// Categorized, machine-readable failure of a connection attempt (test or
/// open-session). Each variant maps to a distinct, actionable message in the
/// UI (docs/standards/logging-errors.md); the `Display` text here is for
/// logs only, never shown to the user directly. Adapters (task 14) map
/// concrete `tokio-postgres`/rustls errors into one of these four
/// categories — this type deliberately carries no source-error payload, so
/// `core` never depends on adapter error types.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConnectionFailure {
    /// The server host/port could not be reached (DNS failure, connection
    /// refused, timeout, routing failure, ...).
    #[error("network unreachable")]
    NetworkUnreachable,
    /// The server rejected the supplied credentials.
    #[error("authentication failed")]
    AuthFailed,
    /// TLS negotiation or certificate validation failed.
    #[error("TLS negotiation or certificate validation failed")]
    TlsFailed,
    /// The server answered but reports a major version below
    /// [`MIN_SUPPORTED_MAJOR_VERSION`] (PRD scope is PostgreSQL 14-17).
    /// Carries the server-reported version string, so the UI can state
    /// which version was found.
    #[error("unsupported server version: {0}")]
    UnsupportedVersion(String),
}

#[cfg(test)]
mod tests {
    use super::{ConnectionFailure, MIN_SUPPORTED_MAJOR_VERSION, TestOutcome};

    #[test]
    fn min_supported_major_version_is_fourteen() {
        assert_eq!(MIN_SUPPORTED_MAJOR_VERSION, 14);
    }

    #[test]
    fn test_outcome_exposes_the_server_version() {
        let outcome = TestOutcome::new("16.2");
        assert_eq!(outcome.server_version(), "16.2");
    }

    #[test]
    fn test_outcomes_with_the_same_server_version_are_equal() {
        assert_eq!(TestOutcome::new("16.2"), TestOutcome::new("16.2"));
    }

    #[test]
    fn test_outcomes_with_different_server_versions_are_not_equal() {
        assert_ne!(TestOutcome::new("16.2"), TestOutcome::new("14.0"));
    }

    #[test]
    fn network_unreachable_is_a_bare_variant() {
        assert_eq!(
            ConnectionFailure::NetworkUnreachable,
            ConnectionFailure::NetworkUnreachable
        );
    }

    #[test]
    fn auth_failed_is_a_bare_variant() {
        assert_eq!(ConnectionFailure::AuthFailed, ConnectionFailure::AuthFailed);
    }

    #[test]
    fn tls_failed_is_a_bare_variant() {
        assert_eq!(ConnectionFailure::TlsFailed, ConnectionFailure::TlsFailed);
    }

    #[test]
    fn unsupported_version_carries_the_reported_server_version() {
        let failure = ConnectionFailure::UnsupportedVersion("13.4".to_string());
        assert_eq!(
            failure,
            ConnectionFailure::UnsupportedVersion("13.4".to_string())
        );
    }

    #[test]
    fn unsupported_version_with_different_reported_versions_are_not_equal() {
        assert_ne!(
            ConnectionFailure::UnsupportedVersion("13.4".to_string()),
            ConnectionFailure::UnsupportedVersion("12.9".to_string())
        );
    }

    #[test]
    fn unsupported_version_display_includes_the_reported_version() {
        let failure = ConnectionFailure::UnsupportedVersion("13.4".to_string());
        assert!(failure.to_string().contains("13.4"));
    }

    #[test]
    fn every_failure_category_produces_a_distinct_display_message() {
        let messages = [
            ConnectionFailure::NetworkUnreachable.to_string(),
            ConnectionFailure::AuthFailed.to_string(),
            ConnectionFailure::TlsFailed.to_string(),
            ConnectionFailure::UnsupportedVersion("13.4".to_string()).to_string(),
        ];

        for (i, a) in messages.iter().enumerate() {
            for (j, b) in messages.iter().enumerate() {
                if i != j {
                    assert_ne!(a, b, "failure categories must be distinguishable");
                }
            }
        }
    }

    #[test]
    fn the_four_failure_categories_are_pairwise_distinct() {
        let network = ConnectionFailure::NetworkUnreachable;
        let auth = ConnectionFailure::AuthFailed;
        let tls = ConnectionFailure::TlsFailed;
        let version = ConnectionFailure::UnsupportedVersion("13.4".to_string());

        assert_ne!(network, auth);
        assert_ne!(network, tls);
        assert_ne!(network, version);
        assert_ne!(auth, tls);
        assert_ne!(auth, version);
        assert_ne!(tls, version);
    }
}
