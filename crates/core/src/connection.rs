//! The `ConnectionDefinition` aggregate and its validated value types.

mod definition;

pub use definition::{
    ConnectionDefinition, ConnectionDefinitionError, ConnectionName, DatabaseName, Host, Port,
    TlsMode, Username,
};
