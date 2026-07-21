//! [`CompositeType`]: `docs/reference/model-files.md`'s Composite type
//! shape.
//!
//! A catalog-surface fidelity audit (the documentation-amendment stage
//! between `specs/reverse-engineering/tasks.md` tasks 3 and 4) added
//! `collation` and `comment` to [`CompositeAttribute`] — a composite
//! attribute can carry a non-default `COLLATE` override just like a table
//! column (confirmed live: `format_type()` never renders `COLLATE`,
//! model-files.md's Collation convention), and can carry its own
//! `COMMENT ON COLUMN composite_type.attribute` independently of the
//! composite type's own comment (confirmed live, mirroring a table
//! column's `comment`).

use super::{DataType, EntityId, ObjectName};

/// One attribute of a composite type, in declaration order
/// (`CREATE TYPE ... AS (...)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeAttribute {
    name: ObjectName,
    data_type: DataType,
    collation: Option<String>,
    comment: Option<String>,
}

impl CompositeAttribute {
    pub fn new(
        name: ObjectName,
        data_type: DataType,
        collation: Option<String>,
        comment: Option<String>,
    ) -> Self {
        Self {
            name,
            data_type,
            collation,
            comment,
        }
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn data_type(&self) -> &DataType {
        &self.data_type
    }

    /// The attribute's own `COLLATE` override (Collation convention,
    /// model-files.md) — `null` when it uses its type's own default
    /// collation.
    pub fn collation(&self) -> Option<&str> {
        self.collation.as_deref()
    }

    /// `COMMENT ON COLUMN composite_type_name.attribute_name`, or `null`.
    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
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
                CompositeAttribute::new(ObjectName::new("street").unwrap(), text(), None, None),
                CompositeAttribute::new(ObjectName::new("city").unwrap(), text(), None, None),
                CompositeAttribute::new(ObjectName::new("state").unwrap(), text(), None, None),
                CompositeAttribute::new(
                    ObjectName::new("postal_code").unwrap(),
                    text(),
                    None,
                    None,
                ),
                CompositeAttribute::new(ObjectName::new("country").unwrap(), text(), None, None),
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
    fn an_attribute_without_overrides_carries_no_collation_or_comment() {
        let attribute = CompositeAttribute::new(
            ObjectName::new("street").unwrap(),
            DataType::new("text").unwrap(),
            None,
            None,
        );

        assert_eq!(attribute.collation(), None);
        assert_eq!(attribute.comment(), None);
    }

    #[test]
    fn an_attribute_carries_its_own_collation_override_and_comment() {
        // CREATE TYPE ... AS (label text COLLATE "en_US.utf8") plus
        // COMMENT ON COLUMN composite_type.label — confirmed live:
        // format_type() never renders COLLATE, and a composite
        // attribute's own comment is independently settable, mirroring a
        // table column's own `collation`/`comment`.
        let attribute = CompositeAttribute::new(
            ObjectName::new("label").unwrap(),
            DataType::new("text").unwrap(),
            Some("en_US.utf8".to_string()),
            Some("Display label".to_string()),
        );

        assert_eq!(attribute.collation(), Some("en_US.utf8"));
        assert_eq!(attribute.comment(), Some("Display label"));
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
