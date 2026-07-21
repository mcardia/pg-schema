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
//!
//! ## `identitySequence`: folded into the `Identity` variant, not a sibling field
//!
//! A catalog-surface fidelity audit (the documentation-amendment stage
//! between `specs/reverse-engineering/tasks.md` tasks 3 and 4) found that
//! `identityGeneration` alone silently drops an identity column's real
//! backing-sequence state: `GENERATED ALWAYS AS IDENTITY (START WITH 100
//! INCREMENT BY 5 MINVALUE 10 MAXVALUE 999 CACHE 7 CYCLE)` puts all six
//! options in `pg_sequence`, confirmed live, none of which
//! `identityGeneration`'s two-value mode carries. model-files.md now
//! documents an `identitySequence` sub-object, present exactly when
//! `identityGeneration` is non-null. Rather than adding a ninth top-level
//! `Option` field to [`Column`] (which would also make "`identityGeneration`
//! is `None` while `identitySequence` is `Some`" a representable, illegal
//! state), [`IdentitySequence`] is folded directly into
//! [`ColumnGenerationRule::Identity`] alongside [`IdentityGeneration`] —
//! the same "illegal states unrepresentable" principle this module already
//! applies one level up. [`Column::identity_sequence`] projects it back
//! onto the document's flat field.
//!
//! A cascade review of that same amendment found `IdentitySequence`'s
//! first pass omitted `dataType` and `unlogged` on a false premise (the
//! doc claimed the sequence's type always matches the column's own):
//! confirmed live, `ALTER SEQUENCE lt_id_seq AS bigint` on an `integer`
//! identity column is accepted and independently alterable, and
//! `ALTER SEQUENCE lt_id_seq SET UNLOGGED` likewise changes the
//! sequence's persistence independently of the owning table's. Both
//! fields are added here for the same round-trip-fidelity reason every
//! other `IdentitySequence` field exists.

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

/// An identity column's implicit backing sequence's own configurable
/// state (model-files.md's `identitySequence` sub-object) — its own
/// `dataType` and `unlogged` persistence, plus the same six `CREATE`-time
/// options and 64-bit-integer convention as `Sequence`, minus
/// `id`/`name`/`ownedBy`/`comment` (module docs above). Every combination
/// is a real, independently declarable `pg_sequence` state, so
/// construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentitySequence {
    data_type: DataType,
    unlogged: bool,
    start_value: i64,
    increment_by: i64,
    min_value: i64,
    max_value: i64,
    cache_size: i64,
    cycle: bool,
}

impl IdentitySequence {
    #[allow(clippy::too_many_arguments)] // Flat record, no cross-field relationship to group away (`Table::new`'s `#[allow]` comment, `table.rs`, states the general policy).
    pub fn new(
        data_type: DataType,
        unlogged: bool,
        start_value: i64,
        increment_by: i64,
        min_value: i64,
        max_value: i64,
        cache_size: i64,
        cycle: bool,
    ) -> Self {
        Self {
            data_type,
            unlogged,
            start_value,
            increment_by,
            min_value,
            max_value,
            cache_size,
            cycle,
        }
    }

    /// The backing sequence's own type — confirmed independently
    /// alterable from the column's own `dataType` (module docs above),
    /// so this is not a projection of `Column::data_type`.
    pub fn data_type(&self) -> &DataType {
        &self.data_type
    }

    /// `ALTER SEQUENCE ... SET UNLOGGED` — confirmed independent of the
    /// owning table's own persistence (module docs above).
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
    /// `GENERATED ... AS IDENTITY`, plus the implicit backing sequence's
    /// own configurable state (module docs above: `identitySequence` is
    /// folded in here, not a sibling `Option`).
    Identity(IdentityGeneration, IdentitySequence),
    /// `GENERATED ALWAYS AS (<expr>) STORED`.
    GeneratedExpression(String),
}

/// A PostgreSQL table column: `id`, `name`, `dataType`, `collation`,
/// `notNull`, its default-value rule, and an optional comment. Every
/// component is already valid on the way in, so construction is
/// infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    id: EntityId,
    name: ObjectName,
    data_type: DataType,
    collation: Option<String>,
    not_null: bool,
    generation_rule: ColumnGenerationRule,
    comment: Option<String>,
}

impl Column {
    pub fn new(
        id: EntityId,
        name: ObjectName,
        data_type: DataType,
        collation: Option<String>,
        not_null: bool,
        generation_rule: ColumnGenerationRule,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            data_type,
            collation,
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

    /// The column's own `COLLATE` override (Collation convention,
    /// model-files.md) — `null` when the column uses its type's own
    /// default collation.
    pub fn collation(&self) -> Option<&str> {
        self.collation.as_deref()
    }

    pub fn not_null(&self) -> bool {
        self.not_null
    }

    /// The column's default-value rule directly — `None`, a raw default
    /// expression, an identity mode plus its sequence state, or a raw
    /// generated expression.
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
            ColumnGenerationRule::Identity(mode, _) => Some(mode),
            _ => None,
        }
    }

    /// Projects [`Column::generation_rule`] onto model-files.md's flat
    /// `identitySequence` field — `Some` exactly when
    /// [`Column::identity_generation`] is `Some` (One object, one place,
    /// model-files.md).
    pub fn identity_sequence(&self) -> Option<&IdentitySequence> {
        match &self.generation_rule {
            ColumnGenerationRule::Identity(_, sequence) => Some(sequence),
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

    /// The default sequence state for a `smallint`/`integer` identity
    /// column, matching `fixtures/acme.sql`'s own `employee_id`
    /// (confirmed live: `integer`-typed, not unlogged, `START 1
    /// INCREMENT 1 MINVALUE 1 MAXVALUE 2147483647 CACHE 1 NO CYCLE`).
    fn default_int_identity_sequence() -> IdentitySequence {
        IdentitySequence::new(
            data_type("integer"),
            false,
            1,
            1,
            1,
            2_147_483_647,
            1,
            false,
        )
    }

    #[test]
    fn builds_an_ordinary_column_with_no_generation_rule() {
        let col = Column::new(
            id("col_x"),
            name("x"),
            data_type("text"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );

        assert_eq!(col.default_expression(), None);
        assert_eq!(col.identity_generation(), None);
        assert_eq!(col.identity_sequence(), None);
        assert_eq!(col.generated_expression(), None);
        assert_eq!(*col.generation_rule(), ColumnGenerationRule::None);
    }

    #[test]
    fn builds_a_column_with_only_a_default_expression() {
        let col = Column::new(
            id("col_x"),
            name("x"),
            data_type("boolean"),
            None,
            true,
            ColumnGenerationRule::DefaultExpression("true".to_string()),
            None,
        );

        assert_eq!(col.default_expression(), Some("true"));
        assert_eq!(col.identity_generation(), None);
        assert_eq!(col.identity_sequence(), None);
        assert_eq!(col.generated_expression(), None);
    }

    #[test]
    fn builds_a_column_with_identity_generation_and_its_backing_sequence() {
        let col = Column::new(
            id("col_employee_id"),
            name("employee_id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::Identity(
                IdentityGeneration::Always,
                default_int_identity_sequence(),
            ),
            None,
        );

        assert_eq!(col.identity_generation(), Some(IdentityGeneration::Always));
        assert_eq!(
            col.identity_sequence(),
            Some(&default_int_identity_sequence())
        );
        assert_eq!(col.default_expression(), None);
        assert_eq!(col.generated_expression(), None);
    }

    #[test]
    fn an_identity_sequence_preserves_every_non_default_option() {
        // GENERATED ALWAYS AS IDENTITY (START WITH 100 INCREMENT BY 5
        // MINVALUE 10 MAXVALUE 999 CACHE 7 CYCLE) — confirmed live: all
        // six options land in pg_sequence, none of which
        // `identityGeneration` alone carries (this is the D1 fidelity
        // gap the `identitySequence` field closes).
        let sequence = IdentitySequence::new(data_type("integer"), false, 100, 5, 10, 999, 7, true);

        assert_eq!(sequence.start_value(), 100);
        assert_eq!(sequence.increment_by(), 5);
        assert_eq!(sequence.min_value(), 10);
        assert_eq!(sequence.max_value(), 999);
        assert_eq!(sequence.cache_size(), 7);
        assert!(sequence.cycle());
    }

    #[test]
    fn an_identity_sequences_data_type_can_diverge_from_the_columns_own() {
        // ALTER SEQUENCE lt_id_seq AS bigint — confirmed live: accepted
        // on an `integer` identity column, leaving `seqmax =
        // 9223372036854775807`, which does not fit `integer`. Assuming
        // the sequence's type always equals the column's own `dataType`
        // (the false premise the cascade review found) would regenerate
        // a MAXVALUE PostgreSQL itself rejects for that assumed type.
        let sequence = IdentitySequence::new(
            data_type("bigint"),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
        );

        assert_eq!(sequence.data_type().as_str(), "bigint");
        assert_eq!(sequence.max_value(), 9_223_372_036_854_775_807);
    }

    #[test]
    fn an_identity_sequence_can_be_unlogged_independently_of_its_table() {
        // ALTER SEQUENCE lt_id_seq SET UNLOGGED — confirmed live:
        // accepted independently of the owning table's own persistence.
        let sequence =
            IdentitySequence::new(data_type("integer"), true, 1, 1, 1, 2_147_483_647, 1, false);

        assert!(sequence.unlogged());
    }

    #[test]
    fn an_identity_sequence_is_not_unlogged_by_default() {
        assert!(!default_int_identity_sequence().unlogged());
    }

    #[test]
    fn builds_a_column_with_only_a_generated_expression() {
        let col = Column::new(
            id("col_full_name"),
            name("full_name"),
            data_type("text"),
            None,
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
        assert_eq!(col.identity_sequence(), None);
        assert_eq!(col.comment(), Some("Stored generated column"));
    }

    #[test]
    fn builds_a_column_with_a_collation_override() {
        // CREATE TABLE ... (name text COLLATE "en_US.utf8") — confirmed
        // live: format_type() never renders COLLATE, so this sibling
        // field is the only way to carry a non-default collation.
        let col = Column::new(
            id("col_name"),
            name("name"),
            data_type("text"),
            Some("en_US.utf8".to_string()),
            false,
            ColumnGenerationRule::None,
            None,
        );

        assert_eq!(col.collation(), Some("en_US.utf8"));
    }

    #[test]
    fn a_column_without_a_collation_override_carries_none() {
        let col = Column::new(
            id("col_x"),
            name("x"),
            data_type("text"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );

        assert_eq!(col.collation(), None);
    }
}
