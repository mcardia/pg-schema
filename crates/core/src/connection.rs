//! The `ConnectionDefinition` aggregate and its validated value types, plus
//! the in-memory definitions collection that owns identity for saved
//! entries.

mod collection;
mod definition;

pub use collection::{DefinitionId, DefinitionsCollection, DefinitionsError};
pub use definition::{
    ConnectionDefinition, ConnectionDefinitionError, ConnectionName, DatabaseName, Host, Port,
    TlsMode, Username,
};
