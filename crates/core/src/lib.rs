//! Domain core: pure Rust, no I/O. Owns the `ConnectionDefinition` aggregate,
//! the port traits (`SecretStore`, `DefinitionStore`, `DbGateway`), the
//! credential lifecycle rules that coordinate the two, and the session
//! registry. Zero Qt and zero tokio dependencies — the ADR-003 pure-core
//! guard (docs/standards/TESTING.md) fails the build otherwise.

pub mod connection;
pub mod credentials;
pub mod ports;
pub mod session;
