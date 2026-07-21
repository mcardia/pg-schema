//! [`Column`]: `docs/reference/model-files.md`'s Column shape.
//!
//! model-files.md lists `defaultExpression`, `identityGeneration`, and
//! `generatedExpression` as three separate JSON fields, "mutually
//! exclusive — PostgreSQL itself does not allow combining them." Rather
//! than validating that constraint at construction time (three `Option`
//! parameters plus a runtime check, and an eighth constructor argument
//! that would also trip `clippy::too_many_arguments`), [`ColumnGenerationRule`]
//! makes the illegal combination unrepresentable (ADR-003: "illegal
//! states unrepresentable"). [`Column`]'s accessors
//! (`default_expression`, `identity_generation`, `generated_expression`)
//! still expose exactly the three documented fields' shape and
//! nullability — the enum is an internal representation choice, not a
//! deviation from the document a consumer of this type would ever
//! observe. Mapping it back to the three literal JSON fields is an
//! adapter-level concern (`crates/adapter-fs`, `specs/project-save-load/`).

use super::{DataType, EntityId, ObjectName};

/// `GENERATED ... AS IDENTITY` mode (model-files.md's
/// `identityGeneration`). A closed set — every variant is always valid,
/// so no runtime validation applies to this field beyond the type
/// system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityGeneration {
    Always,
    ByDefault,
}

/// A column's default-value rule: none of the three PostgreSQL allows, or
/// exactly one of them (module docs above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnGenerationRule {
    /// No default expression, identity generation, or generated
    /// expression.
    None,
    /// `DEFAULT <expr>`.
    DefaultExpression(String),
    /// `GENERATED ... AS IDENTITY`.
    Identity(IdentityGeneration),
    /// `GENERATED ALWAYS AS (<expr>) STORED`.
    GeneratedExpression(String),
}

/// A PostgreSQL table column: `id`, `name`, `dataType`, `notNull`, its
/// default-value rule, and an optional comment. Every component is
/// already valid on the way in, so construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    id: EntityId,
    name: ObjectName,
    data_type: DataType,
    not_null: bool,
    generation_rule: ColumnGenerationRule,
    comment: Option<String>,
}

impl Column {
    pub fn new(
        id: EntityId,
        name: ObjectName,
        data_type: DataType,
        not_null: bool,
        generation_rule: ColumnGenerationRule,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            data_type,
            not_null,
            generation_rule,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn data_type(&self) -> &DataType {
        &self.data_type
    }

    pub fn not_null(&self) -> bool {
        self.not_null
    }

    /// The column's default-value rule directly — `None`, a raw default
    /// expression, an identity mode, or a raw generated expression.
    pub fn generation_rule(&self) -> &ColumnGenerationRule {
        &self.generation_rule
    }

    /// Projects [`Column::generation_rule`] onto model-files.md's flat
    /// `defaultExpression` field.
    pub fn default_expression(&self) -> Option<&str> {
        match &self.generation_rule {
            ColumnGenerationRule::DefaultExpression(expr) => Some(expr),
            _ => None,
        }
    }

    /// Projects [`Column::generation_rule`] onto model-files.md's flat
    /// `identityGeneration` field.
    pub fn identity_generation(&self) -> Option<IdentityGeneration> {
        match self.generation_rule {
            ColumnGenerationRule::Identity(mode) => Some(mode),
            _ => None,
        }
    }

    /// Projects [`Column::generation_rule`] onto model-files.md's flat
    /// `generatedExpression` field.
    pub fn generated_expression(&self) -> Option<&str> {
        match &self.generation_rule {
            ColumnGenerationRule::GeneratedExpression(expr) => Some(expr),
            _ => None,
        }
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    #[test]
    fn builds_an_ordinary_column_with_no_generation_rule() {
        let col = Column::new(
            id("col_x"),
            name("x"),
            data_type("text"),
            false,
            ColumnGenerationRule::None,
            None,
        );

        assert_eq!(col.default_expression(), None);
        assert_eq!(col.identity_generation(), None);
        assert_eq!(col.generated_expression(), None);
        assert_eq!(*col.generation_rule(), ColumnGenerationRule::None);
    }

    #[test]
    fn builds_a_column_with_only_a_default_expression() {
        let col = Column::new(
            id("col_x"),
            name("x"),
            data_type("boolean"),
            true,
            ColumnGenerationRule::DefaultExpression("true".to_string()),
            None,
        );

        assert_eq!(col.default_expression(), Some("true"));
        assert_eq!(col.identity_generation(), None);
        assert_eq!(col.generated_expression(), None);
    }

    #[test]
    fn builds_a_column_with_only_identity_generation() {
        let col = Column::new(
            id("col_employee_id"),
            name("employee_id"),
            data_type("integer"),
            true,
            ColumnGenerationRule::Identity(IdentityGeneration::Always),
            None,
        );

        assert_eq!(col.identity_generation(), Some(IdentityGeneration::Always));
        assert_eq!(col.default_expression(), None);
        assert_eq!(col.generated_expression(), None);
    }

    #[test]
    fn builds_a_column_with_only_a_generated_expression() {
        let col = Column::new(
            id("col_full_name"),
            name("full_name"),
            data_type("text"),
            false,
            ColumnGenerationRule::GeneratedExpression("first_name || ' ' || last_name".to_string()),
            Some("Stored generated column".to_string()),
        );

        assert_eq!(
            col.generated_expression(),
            Some("first_name || ' ' || last_name")
        );
        assert_eq!(col.default_expression(), None);
        assert_eq!(col.identity_generation(), None);
        assert_eq!(col.comment(), Some("Stored generated column"));
    }
}
