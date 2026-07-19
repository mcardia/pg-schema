//! The `ConnectionDefinition` aggregate and its validated value types, the
//! in-memory definitions collection that owns identity for saved entries,
//! and the connection-test outcome and failure-category types.

mod collection;
mod definition;
mod test_result;

pub use collection::{DefinitionId, DefinitionsCollection, DefinitionsError};
pub use definition::{
    ConnectionDefinition, ConnectionDefinitionError, ConnectionName, DatabaseName, Host, Port,
    TlsMode, Username,
};
pub use test_result::{ConnectionFailure, MIN_SUPPORTED_MAJOR_VERSION, TestOutcome};
