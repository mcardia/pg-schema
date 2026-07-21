//! [`EnumType`]: `docs/reference/model-files.md`'s Enum type shape — one
//! of the three data-type kinds FR-002 groups together (Data types: Enum
//! type). `values` is carried in PostgreSQL's own defined order
//! (`enumsortorder`); order is meaningful, so this module never reorders
//! or deduplicates what it is given.

use super::{EntityId, ObjectName};

/// A PostgreSQL enum type: `id`, unqualified `name`, ordered `values`,
/// optional `comment`. No cross-field invariant beyond its components
/// already being valid on the way in (`id`/`name` are pre-validated), so
/// construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumType {
    id: EntityId,
    name: ObjectName,
    values: Vec<String>,
    comment: Option<String>,
}

impl EnumType {
    pub fn new(
        id: EntityId,
        name: ObjectName,
        values: Vec<String>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            values,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// Every label, in PostgreSQL's own defined order — order is
    /// meaningful (model-files.md) and preserved exactly as given.
    pub fn values(&self) -> &[String] {
        &self.values
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_value_order_and_exposes_fields() {
        let enum_type = EnumType::new(
            EntityId::new("enm_hr_employee_role").unwrap(),
            ObjectName::new("employee_role").unwrap(),
            vec![
                "staff".to_string(),
                "manager".to_string(),
                "director".to_string(),
                "executive".to_string(),
            ],
            None,
        );

        assert_eq!(enum_type.id().as_str(), "enm_hr_employee_role");
        assert_eq!(enum_type.name().as_str(), "employee_role");
        assert_eq!(
            enum_type.values(),
            ["staff", "manager", "director", "executive"]
        );
        assert_eq!(enum_type.comment(), None);
    }

    #[test]
    fn carries_a_comment_when_present() {
        let enum_type = EnumType::new(
            EntityId::new("enm_x").unwrap(),
            ObjectName::new("x").unwrap(),
            vec!["a".to_string()],
            Some("a note".to_string()),
        );

        assert_eq!(enum_type.comment(), Some("a note"));
    }

    #[test]
    fn allows_an_empty_values_array_structurally() {
        // model-files.md doesn't mark `values` non-empty; a freshly
        // `CREATE TYPE ... AS ENUM ()`-created type (before any `ALTER
        // TYPE ... ADD VALUE`) has none yet.
        let enum_type = EnumType::new(
            EntityId::new("enm_x").unwrap(),
            ObjectName::new("x").unwrap(),
            vec![],
            None,
        );

        assert!(enum_type.values().is_empty());
    }
}
