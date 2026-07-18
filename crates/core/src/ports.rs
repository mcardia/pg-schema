//! The three ports this feature's core defines, per plan.md: `SecretStore`
//! (credential storage keyed by definition id), `DefinitionStore`
//! (definitions-collection persistence), and `DbGateway` (test/open/close a
//! PostgreSQL connection, with cancellation of an in-flight attempt).
//! Adapters implement these against real backends — `adapter-config`
//! (tasks 10-11) for `DefinitionStore`, `adapter-secrets` (task 12) for
//! `SecretStore`, `adapter-pg` (tasks 13-16) for `DbGateway` — this crate
//! never depends on their concrete types (ADR-003 pure-core guard).

mod db_gateway;
mod definition_store;
mod secret;
mod secret_store;

#[cfg(test)]
pub(crate) mod fakes;

pub use db_gateway::{
    CancellationHandle, DbGateway, DbSession, DisconnectNotice, SessionOutcomeCallback,
    TestOutcomeCallback,
};
pub use definition_store::{DefinitionStore, DefinitionStoreError};
pub use secret::Secret;
pub use secret_store::{SecretStore, SecretStoreError};
