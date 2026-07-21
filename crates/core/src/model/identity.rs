//! [`EntityId`]: the opaque, app-assigned merge identity every entity in
//! `docs/reference/model-files.md` carries (Modeling conventions:
//! Identity). This module fixes only that the field exists, is a
//! non-blank string, and is preserved verbatim — the algorithm that mints
//! and stabilizes an id across re-imports (OID-anchored where possible,
//! the rename-vs-drop+add heuristic) belongs to
//! `specs/reverse-engineering/tasks.md` task 8, not here.

use super::is_blank;
use thiserror::Error;

/// [`EntityId`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IdentityError {
    /// The id was empty (or only whitespace).
    #[error("entity id must not be blank")]
    Blank,
}

/// Opaque, stable identity for one entity in a model file — a schema, a
/// table, a column, a constraint, an index, … (model-files.md: Identity).
/// Two [`EntityId`]s are equal exactly when they carry the same string;
/// nothing about the string's shape beyond non-blankness is meaningful
/// here, since the minting algorithm is owned elsewhere (see the module
/// docs).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(String);

impl EntityId {
    /// Builds an id from anything string-like, rejecting a blank value
    /// (`crate::model`'s docs: "non-blank" means blank-after-trim, but
    /// the stored value is never trimmed).
    pub fn new(value: impl Into<String>) -> Result<Self, IdentityError> {
        let value = value.into();
        if is_blank(&value) {
            Err(IdentityError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The id's string form, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_from_a_non_blank_value() {
        let id = EntityId::new("tbl_sales_orders").unwrap();
        assert_eq!(id.as_str(), "tbl_sales_orders");
    }

    #[test]
    fn rejects_an_empty_value() {
        assert_eq!(EntityId::new(""), Err(IdentityError::Blank));
    }

    #[test]
    fn rejects_a_whitespace_only_value() {
        assert_eq!(EntityId::new("   "), Err(IdentityError::Blank));
    }

    #[test]
    fn preserves_surrounding_whitespace_verbatim_once_accepted() {
        let id = EntityId::new("  padded_but_meaningful  ").unwrap();
        assert_eq!(id.as_str(), "  padded_but_meaningful  ");
    }

    #[test]
    fn two_ids_with_the_same_string_are_equal() {
        assert_eq!(EntityId::new("x").unwrap(), EntityId::new("x").unwrap());
    }
}
