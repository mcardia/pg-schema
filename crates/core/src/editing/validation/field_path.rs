//! Field-path grammar for C4 `Diagnostic.field`.
//!
//! C4 keeps `field : Option<String>`. This type *produces* those strings
//! so nested draft fields (a generated expression on `columns[0]`, a
//! missing name in `constraints[1].referencedColumns[0]`) share one
//! documented grammar instead of ad-hoc literals. The identifier and
//! uniqueness slices that still diagnose a flat `"name"` go through
//! [`FieldPath::new`] so they emit the same grammar.
//!
//! ## Grammar
//!
//! ```text
//! field-path = segment ('.' segment)*
//! segment    = ident index?
//! ident      = ASCII letter, then letters / digits / '_'
//! index      = '[' DIGIT+ ']'
//! ```
//!
//! `ident` is a camelCase field name from `docs/reference/model-files.md`
//! (Column, Constraint, Index) so an editor can map a diagnostic back
//! onto a draft field. Arrays are 0-based. There is no quoting, no
//! whitespace, and no SQL-body addressing — view/function/trigger
//! source is unstructured by spec and is not a field path.
//!
//! Examples: `name`, `dataType`, `generatedExpression`,
//! `columns[0].name`, `constraints[1].referencedColumns[0]`,
//! `indexes[0].columns[2]`.

use std::fmt;

/// A path to a draft field, rendered as the C4 `Diagnostic.field` string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldPath {
    segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    name: &'static str,
    index: Option<usize>,
}

impl FieldPath {
    /// A top-level field (`name`, `dataType`, …).
    pub fn new(name: &'static str) -> Self {
        Self {
            segments: vec![Segment { name, index: None }],
        }
    }

    /// Indexes the last segment (`columns` → `columns[0]`).
    pub fn at(mut self, index: usize) -> Self {
        if let Some(segment) = self.segments.last_mut() {
            segment.index = Some(index);
        }
        self
    }

    /// Appends a nested field (`columns[0]` → `columns[0].name`).
    pub fn field(mut self, name: &'static str) -> Self {
        self.segments.push(Segment { name, index: None });
        self
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, segment) in self.segments.iter().enumerate() {
            if i > 0 {
                write!(f, ".")?;
            }
            write!(f, "{}", segment.name)?;
            if let Some(index) = segment.index {
                write!(f, "[{index}]")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::FieldPath;

    #[test]
    fn root_renders_as_the_field_name() {
        assert_eq!(FieldPath::new("name").to_string(), "name");
        assert_eq!(FieldPath::new("dataType").to_string(), "dataType");
    }

    #[test]
    fn indexed_segment_renders_with_brackets() {
        assert_eq!(FieldPath::new("columns").at(0).to_string(), "columns[0]");
    }

    #[test]
    fn nested_path_joins_with_dots() {
        assert_eq!(
            FieldPath::new("columns").at(0).field("name").to_string(),
            "columns[0].name"
        );
    }

    #[test]
    fn deep_nested_constraint_column_path() {
        assert_eq!(
            FieldPath::new("constraints")
                .at(1)
                .field("referencedColumns")
                .at(0)
                .to_string(),
            "constraints[1].referencedColumns[0]"
        );
    }

    #[test]
    fn index_key_column_path() {
        assert_eq!(
            FieldPath::new("indexes")
                .at(0)
                .field("columns")
                .at(2)
                .to_string(),
            "indexes[0].columns[2]"
        );
    }
}
