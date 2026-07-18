//! Validated value types making up a `ConnectionDefinition`: the aggregate
//! this feature's core crate persists, edits, and hands to the `DbGateway`
//! port. Every field is validated at construction so an invalid definition
//! can never exist in the domain (ADR-003: value objects are immutable and
//! self-validating).

use thiserror::Error;

/// Structured, machine-readable validation failures for
/// [`ConnectionDefinition`] fields. The UI maps each variant to an i18n
/// message key (docs/standards/logging-errors.md); the `Display` text here
/// is for logs only, never shown to the user directly.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConnectionDefinitionError {
    /// The connection name was empty (or only whitespace).
    #[error("connection name must not be empty")]
    EmptyName,
    /// The host was empty (or only whitespace).
    #[error("host must not be empty")]
    EmptyHost,
    /// The port was outside the valid destination range (1..=65535); port
    /// 0 never identifies a real destination (RFC 6335).
    #[error("port must be between 1 and 65535, got {0}")]
    InvalidPort(u16),
    /// The database name was empty (or only whitespace).
    #[error("database name must not be empty")]
    EmptyDatabase,
    /// The user name was empty (or only whitespace).
    #[error("user name must not be empty")]
    EmptyUser,
}

/// Rejects a string that is empty once surrounding whitespace is trimmed,
/// returning the trimmed value otherwise. Shared by every string-backed
/// field newtype below.
fn non_empty(
    value: &str,
    err: ConnectionDefinitionError,
) -> Result<String, ConnectionDefinitionError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(err)
    } else {
        Ok(trimmed.to_string())
    }
}

/// The user-assigned label for a saved connection definition. Uniqueness
/// among saved definitions is enforced by the definitions collection, not
/// by this type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionName(String);

impl ConnectionName {
    pub fn new(value: impl AsRef<str>) -> Result<Self, ConnectionDefinitionError> {
        non_empty(value.as_ref(), ConnectionDefinitionError::EmptyName).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The server host: a hostname, IP address, or (per libpq convention) a
/// Unix-domain socket directory. No format beyond non-emptiness is
/// enforced here — resolving or connecting to it is the adapter's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host(String);

impl Host {
    pub fn new(value: impl AsRef<str>) -> Result<Self, ConnectionDefinitionError> {
        non_empty(value.as_ref(), ConnectionDefinitionError::EmptyHost).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A TCP port in the valid destination range (1..=65535).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Port(u16);

impl Port {
    pub fn new(value: u16) -> Result<Self, ConnectionDefinitionError> {
        if value == 0 {
            Err(ConnectionDefinitionError::InvalidPort(value))
        } else {
            Ok(Self(value))
        }
    }

    pub fn value(&self) -> u16 {
        self.0
    }
}

/// The target database name on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseName(String);

impl DatabaseName {
    pub fn new(value: impl AsRef<str>) -> Result<Self, ConnectionDefinitionError> {
        non_empty(value.as_ref(), ConnectionDefinitionError::EmptyDatabase).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The PostgreSQL role name to authenticate as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Username(String);

impl Username {
    pub fn new(value: impl AsRef<str>) -> Result<Self, ConnectionDefinitionError> {
        non_empty(value.as_ref(), ConnectionDefinitionError::EmptyUser).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// TLS posture for the connection, applied by the `DbGateway` adapter via
/// rustls (ADR-006). A closed set: every variant is always valid, so no
/// runtime validation applies to this field beyond the type system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    /// No TLS; the connection is unencrypted.
    Disable,
    /// TLS is required, but the server certificate is not verified.
    Require,
    /// TLS is required and the server certificate must verify against the
    /// trusted root store.
    VerifyFull,
}

/// A validated PostgreSQL connection definition: name, host, port,
/// database, user, and TLS posture. Every field is validated at
/// construction (via its own newtype), so an instance of this type is
/// always well-formed.
///
/// The password is deliberately absent from this type — credentials live
/// in the OS keyring via `SecretStore`, never on the definition (ADR-004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionDefinition {
    name: ConnectionName,
    host: Host,
    port: Port,
    database: DatabaseName,
    user: Username,
    tls_mode: TlsMode,
}

impl ConnectionDefinition {
    pub fn new(
        name: ConnectionName,
        host: Host,
        port: Port,
        database: DatabaseName,
        user: Username,
        tls_mode: TlsMode,
    ) -> Self {
        Self {
            name,
            host,
            port,
            database,
            user,
            tls_mode,
        }
    }

    pub fn name(&self) -> &ConnectionName {
        &self.name
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn port(&self) -> Port {
        self.port
    }

    pub fn database(&self) -> &DatabaseName {
        &self.database
    }

    pub fn user(&self) -> &Username {
        &self.user
    }

    pub fn tls_mode(&self) -> TlsMode {
        self.tls_mode
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        ConnectionDefinition, ConnectionDefinitionError, ConnectionName, DatabaseName, Host, Port,
        TlsMode, Username,
    };

    fn valid_definition() -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new("prod").unwrap(),
            Host::new("db.example.com").unwrap(),
            Port::new(5432).unwrap(),
            DatabaseName::new("app").unwrap(),
            Username::new("alice").unwrap(),
            TlsMode::VerifyFull,
        )
    }

    #[test]
    fn builds_a_valid_definition_and_exposes_its_fields() {
        let def = valid_definition();

        assert_eq!(def.name().as_str(), "prod");
        assert_eq!(def.host().as_str(), "db.example.com");
        assert_eq!(def.port().value(), 5432);
        assert_eq!(def.database().as_str(), "app");
        assert_eq!(def.user().as_str(), "alice");
        assert_eq!(def.tls_mode(), TlsMode::VerifyFull);
    }

    #[test]
    fn connection_name_rejects_empty_string() {
        assert_eq!(
            ConnectionName::new(""),
            Err(ConnectionDefinitionError::EmptyName)
        );
    }

    #[test]
    fn connection_name_rejects_whitespace_only() {
        assert_eq!(
            ConnectionName::new("   "),
            Err(ConnectionDefinitionError::EmptyName)
        );
    }

    #[test]
    fn connection_name_trims_surrounding_whitespace() {
        let name = ConnectionName::new("  prod  ").unwrap();
        assert_eq!(name.as_str(), "prod");
    }

    #[test]
    fn host_rejects_empty_string() {
        assert_eq!(Host::new(""), Err(ConnectionDefinitionError::EmptyHost));
    }

    #[test]
    fn host_trims_surrounding_whitespace() {
        let host = Host::new("  db.example.com  ").unwrap();
        assert_eq!(host.as_str(), "db.example.com");
    }

    #[test]
    fn port_rejects_zero() {
        assert_eq!(Port::new(0), Err(ConnectionDefinitionError::InvalidPort(0)));
    }

    #[test]
    fn port_accepts_range_boundaries() {
        assert_eq!(Port::new(1).unwrap().value(), 1);
        assert_eq!(Port::new(65535).unwrap().value(), 65535);
    }

    #[test]
    fn database_name_rejects_empty_string() {
        assert_eq!(
            DatabaseName::new(""),
            Err(ConnectionDefinitionError::EmptyDatabase)
        );
    }

    #[test]
    fn database_name_trims_surrounding_whitespace() {
        let db = DatabaseName::new("  app  ").unwrap();
        assert_eq!(db.as_str(), "app");
    }

    #[test]
    fn username_rejects_empty_string() {
        assert_eq!(Username::new(""), Err(ConnectionDefinitionError::EmptyUser));
    }

    #[test]
    fn username_trims_surrounding_whitespace() {
        let user = Username::new("  alice  ").unwrap();
        assert_eq!(user.as_str(), "alice");
    }

    #[test]
    fn tls_mode_variants_round_trip_through_the_definition() {
        for mode in [TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull] {
            let def = ConnectionDefinition::new(
                ConnectionName::new("prod").unwrap(),
                Host::new("db.example.com").unwrap(),
                Port::new(5432).unwrap(),
                DatabaseName::new("app").unwrap(),
                Username::new("alice").unwrap(),
                mode,
            );
            assert_eq!(def.tls_mode(), mode);
        }
    }
}
