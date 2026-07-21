//! [`ColumnOrExpression`]: the "one of column/expression" shape
//! `docs/reference/model-files.md` uses twice — an index column entry
//! and an exclusion constraint element ("Exactly one of column/
//! expression is non-null per element/entry" in the Index and
//! Constraint: exclusion sections respectively). Modeled as an enum so
//! the illegal state (both, or neither) is unrepresentable (ADR-003),
//! rather than two `Option<String>` fields validated at construction
//! time — no runtime validation applies beyond the type system, matching
//! the house pattern ([`super::ColumnGenerationRule`],
//! [`super::PartitionStrategy`]).

/// What one index-column entry or exclusion-constraint element targets:
/// a plain column name, or a raw expression. PostgreSQL requires exactly
/// one; the type makes the other state unrepresentable (module docs
/// above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnOrExpression {
    /// A plain column name.
    Column(String),
    /// A raw expression (`lower(name)`, `circle(pos, radius)`, …).
    Expression(String),
}

impl ColumnOrExpression {
    /// The column name, if this targets a plain column.
    pub fn column(&self) -> Option<&str> {
        match self {
            Self::Column(name) => Some(name),
            Self::Expression(_) => None,
        }
    }

    /// The raw expression, if this targets an expression.
    pub fn expression(&self) -> Option<&str> {
        match self {
            Self::Expression(expression) => Some(expression),
            Self::Column(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_target_projects_as_a_column_and_not_an_expression() {
        let target = ColumnOrExpression::Column("last_name".to_string());
        assert_eq!(target.column(), Some("last_name"));
        assert_eq!(target.expression(), None);
    }

    #[test]
    fn an_expression_target_projects_as_an_expression_and_not_a_column() {
        let target = ColumnOrExpression::Expression("lower(name)".to_string());
        assert_eq!(target.expression(), Some("lower(name)"));
        assert_eq!(target.column(), None);
    }
}
