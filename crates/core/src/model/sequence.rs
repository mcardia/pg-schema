//! [`Sequence`]: `docs/reference/model-files.md`'s Sequence shape —
//! standalone sequences only (Modeling conventions: One object, one
//! place; an identity column's implicit backing sequence is
//! [`super::IdentitySequence`] instead, folded into
//! [`super::ColumnGenerationRule::Identity`]).

use super::{DataType, EntityId, ObjectName, Reference};

/// A standalone PostgreSQL sequence (`CREATE SEQUENCE`): `id`, `name`,
/// its own `dataType`, `unlogged` persistence, the six `CREATE`-time
/// options (64-bit integer fields, model-files.md), and an optional
/// `ownedBy`/`comment`. Every component is already valid on the way in,
/// so construction is infallible — the identical shape as
/// [`super::IdentitySequence`] plus `id`/`name`/`ownedBy`/`comment`
/// (`column.rs`'s module docs explain why those four stay out of
/// `IdentitySequence` itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sequence {
    id: EntityId,
    name: ObjectName,
    data_type: DataType,
    unlogged: bool,
    start_value: i64,
    increment_by: i64,
    min_value: i64,
    max_value: i64,
    cache_size: i64,
    cycle: bool,
    owned_by: Option<Reference>,
    comment: Option<String>,
}

impl Sequence {
    // Flat record, no cross-field relationship to group away — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        data_type: DataType,
        unlogged: bool,
        start_value: i64,
        increment_by: i64,
        min_value: i64,
        max_value: i64,
        cache_size: i64,
        cycle: bool,
        owned_by: Option<Reference>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            data_type,
            unlogged,
            start_value,
            increment_by,
            min_value,
            max_value,
            cache_size,
            cycle,
            owned_by,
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

    /// `CREATE UNLOGGED SEQUENCE` / `relpersistence = 'u'` — the
    /// physical-storage carve-out model-files.md states explicitly.
    pub fn unlogged(&self) -> bool {
        self.unlogged
    }

    pub fn start_value(&self) -> i64 {
        self.start_value
    }

    pub fn increment_by(&self) -> i64 {
        self.increment_by
    }

    pub fn min_value(&self) -> i64 {
        self.min_value
    }

    pub fn max_value(&self) -> i64 {
        self.max_value
    }

    pub fn cache_size(&self) -> i64 {
        self.cache_size
    }

    pub fn cycle(&self) -> bool {
        self.cycle
    }

    /// `OWNED BY schema.table.column` — a lifecycle fact (model-files.md);
    /// `None` for `OWNED BY NONE`, PostgreSQL's own default.
    pub fn owned_by(&self) -> Option<&Reference> {
        self.owned_by.as_ref()
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DataType, EntityId, ObjectName, Reference};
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
    fn builds_a_standalone_sequence_and_exposes_its_fields() {
        // fixtures/acme.sql's own sales.invoice_number_seq.
        let sequence = Sequence::new(
            id("seq_sales_invoice_number_seq"),
            name("invoice_number_seq"),
            data_type("bigint"),
            false,
            10_000,
            1,
            1,
            9_223_372_036_854_775_807,
            20,
            false,
            None,
            None,
        );

        assert_eq!(sequence.data_type().as_str(), "bigint");
        assert!(!sequence.unlogged());
        assert_eq!(sequence.start_value(), 10_000);
        assert_eq!(sequence.increment_by(), 1);
        assert_eq!(sequence.min_value(), 1);
        assert_eq!(sequence.max_value(), 9_223_372_036_854_775_807);
        assert_eq!(sequence.cache_size(), 20);
        assert!(!sequence.cycle());
        assert_eq!(sequence.owned_by(), None);
        assert_eq!(sequence.comment(), None);
    }

    #[test]
    fn a_sequence_can_be_owned_by_a_column() {
        // OWNED BY schema.table.column — a lifecycle fact (model-files.md).
        let sequence = Sequence::new(
            id("seq_hr_employees_employee_id_seq"),
            name("employees_employee_id_seq"),
            data_type("integer"),
            false,
            1,
            1,
            1,
            2_147_483_647,
            1,
            false,
            Some(Reference::new("hr.employees.employee_id", false).unwrap()),
            None,
        );

        assert_eq!(
            sequence.owned_by().map(Reference::qualified_name),
            Some("hr.employees.employee_id")
        );
    }

    #[test]
    fn a_sequence_without_ownership_carries_none_for_owned_by() {
        // OWNED BY NONE — PostgreSQL's own default.
        let sequence = Sequence::new(
            id("seq_x"),
            name("x"),
            data_type("integer"),
            false,
            1,
            1,
            1,
            2_147_483_647,
            1,
            false,
            None,
            None,
        );

        assert!(sequence.owned_by().is_none());
    }

    #[test]
    fn builds_an_unlogged_sequence() {
        // CREATE UNLOGGED SEQUENCE / relpersistence = 'u' — the
        // physical-storage carve-out model-files.md states explicitly.
        let sequence = Sequence::new(
            id("seq_x"),
            name("x"),
            data_type("integer"),
            true,
            1,
            1,
            1,
            2_147_483_647,
            1,
            false,
            None,
            None,
        );

        assert!(sequence.unlogged());
    }

    #[test]
    fn builds_a_cycling_sequence_with_a_comment() {
        let sequence = Sequence::new(
            id("seq_x"),
            name("x"),
            data_type("smallint"),
            false,
            1,
            1,
            1,
            32_767,
            1,
            true,
            None,
            Some("Cycles back to MINVALUE".to_string()),
        );

        assert!(sequence.cycle());
        assert_eq!(sequence.comment(), Some("Cycles back to MINVALUE"));
    }

    #[test]
    fn increment_by_and_min_value_are_independent_and_not_interchangeable() {
        // INCREMENT BY 5 MINVALUE 100 — `increment_by` and `min_value`
        // are same-typed adjacent i64 parameters in `Sequence::new`
        // (cascade re-review of task 4: the only one of ten same-typed
        // pairs on Sequence every existing test left symmetric at `1`).
        let sequence = Sequence::new(
            id("seq_x"),
            name("x"),
            data_type("integer"),
            false,
            1,
            5,
            100,
            999_999,
            1,
            false,
            None,
            None,
        );

        assert_eq!(sequence.increment_by(), 5);
        assert_eq!(sequence.min_value(), 100);
    }
}
