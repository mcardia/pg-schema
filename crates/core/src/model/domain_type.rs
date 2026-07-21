//! [`DomainType`]: `docs/reference/model-files.md`'s Domain type shape.

use super::{DataType, EntityId, ObjectName};

/// One `CHECK` on a domain (Data types: Domain type). `name` is `None`
/// for an anonymous check; `expression` is the raw `CHECK` expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainCheckConstraint {
    name: Option<ObjectName>,
    expression: String,
}

impl DomainCheckConstraint {
    pub fn new(name: Option<ObjectName>, expression: impl Into<String>) -> Self {
        Self {
            name,
            expression: expression.into(),
        }
    }

    pub fn name(&self) -> Option<&ObjectName> {
        self.name.as_ref()
    }

    pub fn expression(&self) -> &str {
        &self.expression
    }
}

/// A PostgreSQL domain type: `id`, unqualified `name`, `baseType`,
/// domain-level `NOT NULL`, an optional default expression, its `CHECK`
/// constraints in declaration order, and an optional comment. No
/// cross-field invariant beyond its components already being valid, so
/// construction is infallible — unlike a column, a domain's `NOT NULL`
/// and default expression are not mutually exclusive in PostgreSQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainType {
    id: EntityId,
    name: ObjectName,
    base_type: DataType,
    not_null: bool,
    default_expression: Option<String>,
    check_constraints: Vec<DomainCheckConstraint>,
    comment: Option<String>,
}

impl DomainType {
    pub fn new(
        id: EntityId,
        name: ObjectName,
        base_type: DataType,
        not_null: bool,
        default_expression: Option<String>,
        check_constraints: Vec<DomainCheckConstraint>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            base_type,
            not_null,
            default_expression,
            check_constraints,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn base_type(&self) -> &DataType {
        &self.base_type
    }

    pub fn not_null(&self) -> bool {
        self.not_null
    }

    pub fn default_expression(&self) -> Option<&str> {
        self.default_expression.as_deref()
    }

    /// `CHECK`s in declaration order — order isn't semantically load
    /// bearing in PostgreSQL, but preserved anyway (canonical
    /// serialization, ADR-007 rule 2).
    pub fn check_constraints(&self) -> &[DomainCheckConstraint] {
        &self.check_constraints
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_domain_with_an_anonymous_check() {
        let domain = DomainType::new(
            EntityId::new("dom_sales_email_address").unwrap(),
            ObjectName::new("email_address").unwrap(),
            DataType::new("citext").unwrap(),
            false,
            None,
            vec![DomainCheckConstraint::new(
                None,
                r"VALUE ~ '^[^@\s]+@[^@\s]+\.[^@\s]+$'",
            )],
            None,
        );

        assert_eq!(domain.base_type().as_str(), "citext");
        assert!(!domain.not_null());
        assert_eq!(domain.default_expression(), None);
        assert_eq!(domain.check_constraints().len(), 1);
        assert_eq!(domain.check_constraints()[0].name(), None);
    }

    #[test]
    fn builds_a_domain_with_a_named_check_and_default() {
        let domain = DomainType::new(
            EntityId::new("dom_inventory_positive_money").unwrap(),
            ObjectName::new("positive_money").unwrap(),
            DataType::new("numeric(12,2)").unwrap(),
            true,
            Some("0".to_string()),
            vec![DomainCheckConstraint::new(
                Some(ObjectName::new("positive_money_check").unwrap()),
                "VALUE > 0",
            )],
            Some("Always non-negative".to_string()),
        );

        assert!(domain.not_null());
        assert_eq!(domain.default_expression(), Some("0"));
        assert_eq!(
            domain.check_constraints()[0].name().map(ObjectName::as_str),
            Some("positive_money_check")
        );
        assert_eq!(domain.comment(), Some("Always non-negative"));
    }

    #[test]
    fn preserves_check_constraint_declaration_order() {
        let domain = DomainType::new(
            EntityId::new("dom_x").unwrap(),
            ObjectName::new("x").unwrap(),
            DataType::new("text").unwrap(),
            false,
            None,
            vec![
                DomainCheckConstraint::new(None, "VALUE <> ''"),
                DomainCheckConstraint::new(None, "length(VALUE) < 100"),
            ],
            None,
        );

        assert_eq!(domain.check_constraints()[0].expression(), "VALUE <> ''");
        assert_eq!(
            domain.check_constraints()[1].expression(),
            "length(VALUE) < 100"
        );
    }
}
