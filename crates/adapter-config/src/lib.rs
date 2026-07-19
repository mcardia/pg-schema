//! App config adapter: persists app-level state (connection metadata, theme
//! override, recent projects) as canonical JSON in the XDG config directory.
//! Implements `pg_schema_core::ports::DefinitionStore` for connection definitions.

mod connections;

pub use connections::{JsonDefinitionStore, XdgResolutionError};
