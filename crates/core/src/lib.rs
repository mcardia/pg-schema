//! Domain core: pure Rust, no I/O. Owns the `ConnectionDefinition` aggregate,
//! the port traits (`SecretStore`, `DefinitionStore`, `DbGateway`), the
//! credential lifecycle rules that coordinate the two, the session
//! registry, the generic capped `History<T>` snapshot container
//! (ADR-011), and the placeholder paired `WorkspaceState` value type that
//! instantiates it (per-aggregate version stamps and the stamp
//! convention). Zero Qt and zero tokio dependencies — the ADR-003
//! pure-core guard (docs/standards/TESTING.md) fails the build otherwise.

pub mod connection;
pub mod credentials;
pub mod history;
pub mod ports;
pub mod session;
pub mod workspace_state;
