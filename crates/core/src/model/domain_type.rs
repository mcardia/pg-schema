//! [`DomainType`]: `docs/reference/model-files.md`'s Domain type shape.
//!
//! A catalog-surface fidelity audit (the documentation-amendment stage
//! between `specs/reverse-engineering/tasks.md` tasks 3 and 4) added
//! `collation` to [`DomainType`] (`format_type()` never renders `COLLATE`,
//! confirmed live even reading a domain's base type directly —
//! model-files.md's Collation convention) and `not_valid` to
//! [`DomainCheckConstraint`] (`ALTER DOMAIN ... ADD CONSTRAINT ... CHECK
//! (...) NOT VALID` is accepted and readable back via
//! `pg_constraint.convalidated`, confirmed live — the same ADR-009 hard
//! case `Constraint`'s `check` kind already carries).

use super::{DataType, EntityId, ObjectName};

/// One `CHECK` on a domain (Data types: Domain type). `name` is `None`
/// for an anonymous check; `expression` is the raw `CHECK` expression;
/// `notValid` is the same ADR-009 hard case as `Constraint`'s `check`
/// kind's field of the same name (module docs above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainCheckConstraint {
    name: Option<ObjectName>,
    expression: String,
    not_valid: bool,
}

impl DomainCheckConstraint {
    pub fn new(name: Option<ObjectName>, expression: impl Into<String>, not_valid: bool) -> Self {
        Self {
            name,
            expression: expression.into(),
            not_valid,
        }
    }

    pub fn name(&self) -> Option<&ObjectName> {
        self.name.as_ref()
    }

    pub fn expression(&self) -> &str {
        &self.expression
    }

    /// `NOT VALID` — the constraint is declared but not yet enforced
    /// against existing values (module docs above).
    pub fn not_valid(&self) -> bool {
        self.not_valid
    }
}

/// A PostgreSQL domain type: `id`, unqualified `name`, `baseType`,
/// `collation`, domain-level `NOT NULL`, an optional default expression,
/// its `CHECK` constraints in declaration order, and an optional comment.
/// No cross-field invariant beyond its components already being valid, so
/// construction is infallible — unlike a column, a domain's `NOT NULL`
/// and default expression are not mutually exclusive in PostgreSQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainType {
    id: EntityId,
    name: ObjectName,
    base_type: DataType,
    collation: Option<String>,
    not_null: bool,
    default_expression: Option<String>,
    check_constraints: Vec<DomainCheckConstraint>,
    comment: Option<String>,
}

impl DomainType {
    // Flat record, no cross-field relationship to group away — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        base_type: DataType,
        collation: Option<String>,
        not_null: bool,
        default_expression: Option<String>,
        check_constraints: Vec<DomainCheckConstraint>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            base_type,
            collation,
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

    /// `baseType`'s own `COLLATE` override (Collation convention,
    /// model-files.md) — `null` when it uses its own default collation.
    pub fn collation(&self) -> Option<&str> {
        self.collation.as_deref()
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
            None,
            false,
            None,
            vec![DomainCheckConstraint::new(
                None,
                r"VALUE ~ '^[^@\s]+@[^@\s]+\.[^@\s]+$'",
                false,
            )],
            None,
        );

        assert_eq!(domain.base_type().as_str(), "citext");
        assert_eq!(domain.collation(), None);
        assert!(!domain.not_null());
        assert_eq!(domain.default_expression(), None);
        assert_eq!(domain.check_constraints().len(), 1);
        assert_eq!(domain.check_constraints()[0].name(), None);
        assert!(!domain.check_constraints()[0].not_valid());
    }

    #[test]
    fn builds_a_domain_with_a_named_check_and_default() {
        let domain = DomainType::new(
            EntityId::new("dom_inventory_positive_money").unwrap(),
            ObjectName::new("positive_money").unwrap(),
            DataType::new("numeric(12,2)").unwrap(),
            None,
            true,
            Some("0".to_string()),
            vec![DomainCheckConstraint::new(
                Some(ObjectName::new("positive_money_check").unwrap()),
                "VALUE > 0",
                false,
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
    fn builds_a_domain_with_a_collation_override() {
        // CREATE DOMAIN ... AS text COLLATE "en_US.utf8" — confirmed
        // live: format_type() never renders COLLATE, even reading the
        // base type directly off the domain.
        let domain = DomainType::new(
            EntityId::new("dom_x").unwrap(),
            ObjectName::new("x").unwrap(),
            DataType::new("text").unwrap(),
            Some("en_US.utf8".to_string()),
            false,
            None,
            vec![],
            None,
        );

        assert_eq!(domain.collation(), Some("en_US.utf8"));
    }

    #[test]
    fn builds_a_domain_with_a_not_valid_check() {
        // ALTER DOMAIN ... ADD CONSTRAINT ... CHECK (...) NOT VALID —
        // confirmed live, readable back via pg_constraint.convalidated.
        let domain = DomainType::new(
            EntityId::new("dom_x").unwrap(),
            ObjectName::new("x").unwrap(),
            DataType::new("integer").unwrap(),
            None,
            false,
            None,
            vec![DomainCheckConstraint::new(
                Some(ObjectName::new("chk_pos").unwrap()),
                "VALUE > 0",
                true,
            )],
            None,
        );

        assert!(domain.check_constraints()[0].not_valid());
    }

    #[test]
    fn preserves_check_constraint_declaration_order() {
        let domain = DomainType::new(
            EntityId::new("dom_x").unwrap(),
            ObjectName::new("x").unwrap(),
            DataType::new("text").unwrap(),
            None,
            false,
            None,
            vec![
                DomainCheckConstraint::new(None, "VALUE <> ''", false),
                DomainCheckConstraint::new(None, "length(VALUE) < 100", false),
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
