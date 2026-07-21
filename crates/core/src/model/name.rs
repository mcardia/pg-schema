//! [`ObjectName`]: the unqualified PostgreSQL object name every entity in
//! `docs/reference/model-files.md` carries as its own `name` field (a
//! schema, table, column, type, …) — non-blank per every dedicated
//! per-entity field table in that document. Shared here, rather than
//! repeated per entity, because the validation is identical everywhere it
//! appears (`crate::model`'s docs: blank-after-trim, stored untrimmed).

use super::is_blank;
use thiserror::Error;

/// [`ObjectName`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ObjectNameError {
    /// The name was empty (or only whitespace).
    #[error("object name must not be blank")]
    Blank,
}

/// An unqualified PostgreSQL object name (`orders`, `employee_id`,
/// `employee_role`, …).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectName(String);

impl ObjectName {
    /// Builds a name from anything string-like, rejecting a blank value.
    pub fn new(value: impl Into<String>) -> Result<Self, ObjectNameError> {
        let value = value.into();
        if is_blank(&value) {
            Err(ObjectNameError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The name's string form, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_from_a_non_blank_value() {
        assert_eq!(ObjectName::new("orders").unwrap().as_str(), "orders");
    }

    #[test]
    fn rejects_an_empty_value() {
        assert_eq!(ObjectName::new(""), Err(ObjectNameError::Blank));
    }

    #[test]
    fn rejects_a_whitespace_only_value() {
        assert_eq!(ObjectName::new("   "), Err(ObjectNameError::Blank));
    }

    #[test]
    fn preserves_surrounding_whitespace_verbatim_once_accepted() {
        let name = ObjectName::new("  padded_but_meaningful  ").unwrap();
        assert_eq!(name.as_str(), "  padded_but_meaningful  ");
    }
}
