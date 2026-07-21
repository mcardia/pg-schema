//! [`DataType`]: the canonical PostgreSQL type string every `dataType`
//! field in `docs/reference/model-files.md` carries — exactly what
//! `format_type()` produces (`integer`, `numeric(12,2)`, `text[]`,
//! `hr.employee_role`, …), schema-qualified for non-built-in types,
//! **never decomposed** into base-type/precision/scale (Modeling
//! conventions: "`dataType` is PostgreSQL's own canonical type string").
//! Shared across every field that carries one — a column, a domain's base
//! type, a composite attribute — rather than redefined per entity.

use super::is_blank;
use thiserror::Error;

/// [`DataType`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DataTypeError {
    /// The type string was empty (or only whitespace).
    #[error("data type must not be blank")]
    Blank,
}

/// A PostgreSQL type as `format_type()` renders it — the single string a
/// `psql \d` or `pg_dump` reader already sees, carried verbatim
/// (`crate::model`'s docs: never decomposed, never trimmed once
/// accepted).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DataType(String);

impl DataType {
    /// Builds a data type from anything string-like, rejecting a blank
    /// value.
    pub fn new(value: impl Into<String>) -> Result<Self, DataTypeError> {
        let value = value.into();
        if is_blank(&value) {
            Err(DataTypeError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The canonical type string, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_a_simple_built_in_type_verbatim() {
        assert_eq!(DataType::new("integer").unwrap().as_str(), "integer");
    }

    #[test]
    fn preserves_a_parameterized_type_verbatim() {
        assert_eq!(
            DataType::new("numeric(12,2)").unwrap().as_str(),
            "numeric(12,2)"
        );
    }

    #[test]
    fn preserves_a_schema_qualified_type_verbatim() {
        assert_eq!(
            DataType::new("hr.employee_role").unwrap().as_str(),
            "hr.employee_role"
        );
    }

    #[test]
    fn preserves_an_array_type_verbatim() {
        assert_eq!(DataType::new("text[]").unwrap().as_str(), "text[]");
    }

    #[test]
    fn rejects_an_empty_value() {
        assert_eq!(DataType::new(""), Err(DataTypeError::Blank));
    }

    #[test]
    fn rejects_a_whitespace_only_value() {
        assert_eq!(DataType::new("   "), Err(DataTypeError::Blank));
    }

    #[test]
    fn preserves_surrounding_whitespace_verbatim_once_accepted() {
        let data_type = DataType::new("  padded_but_meaningful  ").unwrap();
        assert_eq!(data_type.as_str(), "  padded_but_meaningful  ");
    }
}
