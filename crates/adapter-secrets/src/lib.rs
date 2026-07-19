//! Secret storage adapter: stores and reads connection credentials via the
//! Secret Service D-Bus API or the Flatpak Secret portal, selected
//! transparently by `oo7` (ADR-004). Implements `pg_schema_core::ports::SecretStore`.

mod secret_store;

pub use secret_store::Oo7SecretStore;
