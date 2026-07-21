//! [`CompositeType`]: `docs/reference/model-files.md`'s Composite type
//! shape.

use super::{DataType, EntityId, ObjectName};

/// One attribute of a composite type, in declaration order
/// (`CREATE TYPE ... AS (...)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeAttribute {
    name: ObjectName,
    data_type: DataType,
}

impl CompositeAttribute {
    pub fn new(name: ObjectName, data_type: DataType) -> Self {
        Self { name, data_type }
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn data_type(&self) -> &DataType {
        &self.data_type
    }
}

/// A PostgreSQL composite type: `id`, unqualified `name`, ordered
/// `attributes`, an optional comment. No cross-field invariant beyond its
/// components already being valid, so construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeType {
    id: EntityId,
    name: ObjectName,
    attributes: Vec<CompositeAttribute>,
    comment: Option<String>,
}

impl CompositeType {
    pub fn new(
        id: EntityId,
        name: ObjectName,
        attributes: Vec<CompositeAttribute>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            attributes,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// Attributes exactly as `CREATE TYPE ... AS (...)` declared them.
    pub fn attributes(&self) -> &[CompositeAttribute] {
        &self.attributes
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_attribute_order_and_exposes_fields() {
        let text = || DataType::new("text").unwrap();
        let composite = CompositeType::new(
            EntityId::new("cmp_sales_address").unwrap(),
            ObjectName::new("address").unwrap(),
            vec![
                CompositeAttribute::new(ObjectName::new("street").unwrap(), text()),
                CompositeAttribute::new(ObjectName::new("city").unwrap(), text()),
                CompositeAttribute::new(ObjectName::new("state").unwrap(), text()),
                CompositeAttribute::new(ObjectName::new("postal_code").unwrap(), text()),
                CompositeAttribute::new(ObjectName::new("country").unwrap(), text()),
            ],
            None,
        );

        let names: Vec<&str> = composite
            .attributes()
            .iter()
            .map(|a| a.name().as_str())
            .collect();
        assert_eq!(names, ["street", "city", "state", "postal_code", "country"]);
        assert_eq!(composite.attributes()[0].data_type().as_str(), "text");
    }

    #[test]
    fn allows_an_empty_attribute_list_structurally() {
        let composite = CompositeType::new(
            EntityId::new("cmp_x").unwrap(),
            ObjectName::new("x").unwrap(),
            vec![],
            None,
        );

        assert!(composite.attributes().is_empty());
    }
}
