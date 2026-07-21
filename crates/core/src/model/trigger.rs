//! [`Trigger`]: `docs/reference/model-files.md`'s Trigger shape. Only
//! user-visible triggers qualify — `pg_trigger.tgisinternal = false`
//! (deciding which rows qualify is an introspection concern,
//! `specs/reverse-engineering/tasks.md` task 14, not this module's; the
//! document's own module docs record that a bare `tgconstraint <> 0`
//! check, without that filter, misclassifies all 52 internal
//! `RI_ConstraintTrigger_*` rows in `fixtures/acme.sql`).
//!
//! ## `isConstraintTrigger`/`deferrable`/`initiallyDeferred`/`constraintTable`
//! grouped into [`ConstraintTriggerDetails`]
//!
//! model-files.md documents these four fields as flat but conditionally
//! related: `deferrable` "is `false` whenever `isConstraintTrigger` is
//! `false`" (PostgreSQL rejects `DEFERRABLE` on an ordinary trigger,
//! confirmed live), `initiallyDeferred` is meaningful only when
//! `deferrable` is `true`, and `constraintTable` is `null` "for the
//! ordinary case (including every non-constraint trigger)". Rather than
//! four independent fields that can misrepresent, say, an ordinary
//! trigger with `deferrable: true` attached, this module groups them the
//! same way [`super::Table`] groups its partitioning facets: `None` for
//! an ordinary trigger, `Some(`[`ConstraintTriggerDetails`]`)` for a
//! `CREATE CONSTRAINT TRIGGER`, reusing [`super::Deferrability`] as-is —
//! the identical `deferrable`/`initiallyDeferred` pair
//! [`super::ConstraintKind::ForeignKey`] already models, and PostgreSQL
//! itself rejects the same illegal combination (`NOT DEFERRABLE INITIALLY
//! DEFERRED`) on both. [`Trigger`]'s own accessors still project the
//! document's four flat fields exactly, with the exact nullability/
//! defaults it specifies.

use super::{Deferrability, EntityId, ObjectName, Reference};

/// `BEFORE`/`AFTER`/`INSTEAD OF` (model-files.md's `timing`). A closed
/// set — every variant is always valid, so no runtime validation applies
/// beyond the type system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerTiming {
    Before,
    After,
    InsteadOf,
}

/// One firing event a trigger fires on (model-files.md's `events`, "one
/// or more of"). Same rationale as [`TriggerTiming`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerEvent {
    Insert,
    Update,
    Delete,
    Truncate,
}

/// `FOR EACH ROW` / `FOR EACH STATEMENT` (model-files.md's `level`). Same
/// rationale as [`TriggerTiming`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerLevel {
    Row,
    Statement,
}

/// A trigger's constraint-trigger facet — present only when `CREATE
/// CONSTRAINT TRIGGER` declared it (module docs above): its
/// `deferrable`/`initiallyDeferred` pair (reusing [`Deferrability`]
/// as-is) plus an optional second legacy constraint table
/// (`pg_trigger.tgconstrrelid`, non-zero).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintTriggerDetails {
    deferrability: Deferrability,
    constraint_table: Option<Reference>,
}

impl ConstraintTriggerDetails {
    pub fn new(deferrability: Deferrability, constraint_table: Option<Reference>) -> Self {
        Self {
            deferrability,
            constraint_table,
        }
    }

    pub fn deferrability(&self) -> Deferrability {
        self.deferrability
    }

    /// The second table of a legacy two-table referential-integrity
    /// constraint trigger pair; `None` for the ordinary case.
    pub fn constraint_table(&self) -> Option<&Reference> {
        self.constraint_table.as_ref()
    }
}

/// A PostgreSQL trigger, nested under its owning table (module docs
/// above): `id`, `name`, `timing`, `events`, `level`, the trigger
/// `function`, literal `arguments`, an optional column-specific
/// `UPDATE OF` list, an optional `whenExpression`, optional transition
/// table names, `enabled`, its constraint-trigger facet (module docs
/// above), and an optional comment. Every component is already valid on
/// the way in, so construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    id: EntityId,
    name: ObjectName,
    timing: TriggerTiming,
    events: Vec<TriggerEvent>,
    level: TriggerLevel,
    function: Reference,
    arguments: Vec<String>,
    columns: Option<Vec<String>>,
    when_expression: Option<String>,
    old_transition_table_name: Option<ObjectName>,
    new_transition_table_name: Option<ObjectName>,
    enabled: bool,
    constraint_trigger: Option<ConstraintTriggerDetails>,
    comment: Option<String>,
}

impl Trigger {
    // Flat record, no cross-field relationship left to group away beyond
    // `ConstraintTriggerDetails` (module docs above) — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this
    // follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        timing: TriggerTiming,
        events: Vec<TriggerEvent>,
        level: TriggerLevel,
        function: Reference,
        arguments: Vec<String>,
        columns: Option<Vec<String>>,
        when_expression: Option<String>,
        old_transition_table_name: Option<ObjectName>,
        new_transition_table_name: Option<ObjectName>,
        enabled: bool,
        constraint_trigger: Option<ConstraintTriggerDetails>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            timing,
            events,
            level,
            function,
            arguments,
            columns,
            when_expression,
            old_transition_table_name,
            new_transition_table_name,
            enabled,
            constraint_trigger,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn timing(&self) -> TriggerTiming {
        self.timing
    }

    /// One or more firing events (model-files.md).
    pub fn events(&self) -> &[TriggerEvent] {
        &self.events
    }

    pub fn level(&self) -> TriggerLevel {
        self.level
    }

    /// The trigger function — often cross-schema (model-files.md).
    pub fn function(&self) -> &Reference {
        &self.function
    }

    /// Literal arguments from `EXECUTE FUNCTION fn(arg1, arg2, ...)`, in
    /// declaration order (`pg_trigger.tgargs`, `NUL`-decoded).
    pub fn arguments(&self) -> &[String] {
        &self.arguments
    }

    /// Column names for `UPDATE OF col1, col2, ...`; `None` when the
    /// trigger is not column-specific.
    pub fn columns(&self) -> Option<&[String]> {
        self.columns.as_deref()
    }

    pub fn when_expression(&self) -> Option<&str> {
        self.when_expression.as_deref()
    }

    /// `REFERENCING OLD TABLE AS name` (`pg_trigger.tgoldtable`).
    pub fn old_transition_table_name(&self) -> Option<&ObjectName> {
        self.old_transition_table_name.as_ref()
    }

    /// `REFERENCING NEW TABLE AS name` (`pg_trigger.tgnewtable`).
    pub fn new_transition_table_name(&self) -> Option<&ObjectName> {
        self.new_transition_table_name.as_ref()
    }

    /// `false` only when `pg_trigger.tgenabled = 'D'`; `true` otherwise,
    /// including the replica-aware firing modes (model-files.md's What
    /// this shape deliberately does not carry section explains the
    /// `'R'`/`'A'` limitation this collapses).
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// `CREATE CONSTRAINT TRIGGER` — projects [`Trigger::constraint_trigger`]
    /// onto model-files.md's flat `isConstraintTrigger` field.
    pub fn is_constraint_trigger(&self) -> bool {
        self.constraint_trigger.is_some()
    }

    /// Projects [`Trigger::constraint_trigger`] onto model-files.md's
    /// flat `deferrable` field — `false` (not absent) whenever this is
    /// not a constraint trigger, matching that field's non-nullable
    /// `boolean` type.
    pub fn deferrable(&self) -> bool {
        self.constraint_trigger
            .as_ref()
            .is_some_and(|details| details.deferrability().deferrable())
    }

    /// Projects [`Trigger::constraint_trigger`] onto model-files.md's
    /// flat `initiallyDeferred` field — `false` whenever
    /// [`Trigger::deferrable`] is `false`.
    pub fn initially_deferred(&self) -> bool {
        self.constraint_trigger
            .as_ref()
            .is_some_and(|details| details.deferrability().initially_deferred())
    }

    /// Projects [`Trigger::constraint_trigger`] onto model-files.md's
    /// flat `constraintTable` field — `None` for the ordinary case,
    /// including every non-constraint trigger.
    pub fn constraint_table(&self) -> Option<&Reference> {
        self.constraint_trigger
            .as_ref()
            .and_then(ConstraintTriggerDetails::constraint_table)
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Deferrability, EntityId, ObjectName, Reference};
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn a_trigger_function() -> Reference {
        Reference::new("audit.log_change", false).unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        events: Vec<TriggerEvent>,
        level: TriggerLevel,
        arguments: Vec<String>,
        columns: Option<Vec<String>>,
        when_expression: Option<String>,
        old_transition_table_name: Option<ObjectName>,
        new_transition_table_name: Option<ObjectName>,
        enabled: bool,
        constraint_trigger: Option<ConstraintTriggerDetails>,
    ) -> Trigger {
        Trigger::new(
            id("trg_x"),
            name("x"),
            TriggerTiming::After,
            events,
            level,
            a_trigger_function(),
            arguments,
            columns,
            when_expression,
            old_transition_table_name,
            new_transition_table_name,
            enabled,
            constraint_trigger,
            None,
        )
    }

    #[test]
    fn builds_an_ordinary_row_level_trigger_and_exposes_its_fields() {
        // fixtures/acme.sql's own sales.customers_audit.
        let trigger = build(
            vec![
                TriggerEvent::Insert,
                TriggerEvent::Update,
                TriggerEvent::Delete,
            ],
            TriggerLevel::Row,
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
        );

        assert_eq!(trigger.timing(), TriggerTiming::After);
        assert_eq!(
            trigger.events(),
            &[
                TriggerEvent::Insert,
                TriggerEvent::Update,
                TriggerEvent::Delete
            ]
        );
        assert_eq!(trigger.level(), TriggerLevel::Row);
        assert_eq!(trigger.function().qualified_name(), "audit.log_change");
        assert!(trigger.arguments().is_empty());
        assert_eq!(trigger.columns(), None);
        assert_eq!(trigger.when_expression(), None);
        assert_eq!(trigger.old_transition_table_name(), None);
        assert_eq!(trigger.new_transition_table_name(), None);
        assert!(trigger.enabled());
        assert!(!trigger.is_constraint_trigger());
        assert!(!trigger.deferrable());
        assert!(!trigger.initially_deferred());
        assert_eq!(trigger.constraint_table(), None);
    }

    #[test]
    fn a_disabled_trigger_reports_enabled_false() {
        // ALTER TABLE ... DISABLE TRIGGER — tgenabled = 'D'.
        let trigger = build(
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            vec![],
            None,
            None,
            None,
            None,
            false,
            None,
        );

        assert!(!trigger.enabled());
    }

    #[test]
    fn a_trigger_preserves_literal_argument_order_and_content() {
        // EXECUTE FUNCTION audit_fn('arg_one', 'arg two') — confirmed
        // live: tgargs decodes to exactly these two strings in order.
        let trigger = build(
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            vec!["arg_one".to_string(), "arg two".to_string()],
            None,
            None,
            None,
            None,
            true,
            None,
        );

        assert_eq!(
            trigger.arguments(),
            &["arg_one".to_string(), "arg two".to_string()],
            "trigger argument order must be preserved exactly, not merely counted"
        );
    }

    #[test]
    fn a_column_specific_trigger_carries_its_update_of_columns() {
        // UPDATE OF col1, col2 — `columns` is `None` only when the
        // trigger is not column-specific (model-files.md).
        let trigger = build(
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            vec![],
            Some(vec!["v".to_string()]),
            None,
            None,
            None,
            true,
            None,
        );

        assert_eq!(trigger.columns(), Some(&["v".to_string()][..]));
    }

    #[test]
    fn a_statement_level_trigger_can_carry_transition_tables_and_a_when_clause() {
        let trigger = build(
            vec![TriggerEvent::Update],
            TriggerLevel::Statement,
            vec![],
            None,
            Some("true".to_string()),
            Some(name("old_rows")),
            Some(name("new_rows")),
            true,
            None,
        );

        assert_eq!(trigger.level(), TriggerLevel::Statement);
        assert_eq!(trigger.when_expression(), Some("true"));
        assert_eq!(
            trigger.old_transition_table_name().map(ObjectName::as_str),
            Some("old_rows")
        );
        assert_eq!(
            trigger.new_transition_table_name().map(ObjectName::as_str),
            Some("new_rows")
        );
    }

    #[test]
    fn a_constraint_trigger_can_be_deferrable_and_initially_deferred() {
        // CREATE CONSTRAINT TRIGGER ... DEFERRABLE INITIALLY DEFERRED —
        // confirmed live: illegal on an ordinary trigger, legal here.
        let trigger = build(
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            vec![],
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::Deferrable {
                    initially_deferred: true,
                },
                None,
            )),
        );

        assert!(trigger.is_constraint_trigger());
        assert!(trigger.deferrable());
        assert!(trigger.initially_deferred());
        assert_eq!(trigger.constraint_table(), None);
    }

    #[test]
    fn a_constraint_trigger_can_name_a_second_legacy_constraint_table() {
        // pg_trigger.tgconstrrelid, non-zero — the second table of a
        // legacy two-table referential-integrity constraint trigger pair.
        let trigger = build(
            vec![TriggerEvent::Delete],
            TriggerLevel::Row,
            vec![],
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::NotDeferrable,
                Some(Reference::new("probe.other_table", false).unwrap()),
            )),
        );

        assert_eq!(
            trigger.constraint_table().map(Reference::qualified_name),
            Some("probe.other_table")
        );
    }

    #[test]
    fn an_insteadof_view_trigger_uses_the_insteadof_timing() {
        let trigger = Trigger::new(
            id("trg_x"),
            name("x"),
            TriggerTiming::InsteadOf,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            a_trigger_function(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );

        assert_eq!(trigger.timing(), TriggerTiming::InsteadOf);
    }

    #[test]
    fn a_trigger_can_fire_on_a_single_event_type() {
        let trigger = build(
            vec![TriggerEvent::Truncate],
            TriggerLevel::Statement,
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
        );

        assert_eq!(trigger.events(), &[TriggerEvent::Truncate]);
    }

    #[test]
    fn a_trigger_can_carry_a_comment() {
        let trigger = Trigger::new(
            id("trg_x"),
            name("x"),
            TriggerTiming::Before,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            a_trigger_function(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            Some("Audit trail".to_string()),
        );

        assert_eq!(trigger.comment(), Some("Audit trail"));
    }
}
