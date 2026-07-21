//! [`AccessMethod`]: the PostgreSQL index access method vocabulary
//! (`btree`, `gist`, `gin`, …) shared by [`super::Index::method`] and
//! [`super::ConstraintKind::Exclusion`]'s `using` field — both are
//! documented "non-blank" in `docs/reference/model-files.md` (Index;
//! Constraint: exclusion), so the validation is written once here rather
//! than duplicated per field.

use super::is_blank;
use thiserror::Error;

/// [`AccessMethod`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AccessMethodError {
    /// The access method was empty (or only whitespace).
    #[error("access method must not be blank")]
    Blank,
}

/// A PostgreSQL index access method (`btree`, `gist`, `gin`, `hash`,
/// `brin`, …), carried verbatim (`crate::model`'s docs: never trimmed
/// once accepted).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccessMethod(String);

impl AccessMethod {
    /// Builds an access method from anything string-like, rejecting a
    /// blank value.
    pub fn new(value: impl Into<String>) -> Result<Self, AccessMethodError> {
        let value = value.into();
        if is_blank(&value) {
            Err(AccessMethodError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The access method's string form, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_from_a_non_blank_value() {
        assert_eq!(AccessMethod::new("gist").unwrap().as_str(), "gist");
    }

    #[test]
    fn rejects_an_empty_value() {
        assert_eq!(AccessMethod::new(""), Err(AccessMethodError::Blank));
    }

    #[test]
    fn rejects_a_whitespace_only_value() {
        assert_eq!(AccessMethod::new("   "), Err(AccessMethodError::Blank));
    }

    #[test]
    fn preserves_surrounding_whitespace_verbatim_once_accepted() {
        let method = AccessMethod::new("  padded_but_meaningful  ").unwrap();
        assert_eq!(method.as_str(), "  padded_but_meaningful  ");
    }
}
