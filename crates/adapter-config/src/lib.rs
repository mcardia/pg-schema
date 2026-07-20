//! App config adapter: persists app-level state (connection metadata,
//! language override, theme override, recent projects) as canonical JSON in
//! the XDG config directory.
//! Implements `pg_schema_core::ports::DefinitionStore` for connection definitions.

mod connections;
mod language_override;

pub use connections::{JsonDefinitionStore, XdgResolutionError};
pub use language_override::{
    JsonLanguageOverrideStore, LanguageOverrideStoreError, LanguageOverrideValue,
};
