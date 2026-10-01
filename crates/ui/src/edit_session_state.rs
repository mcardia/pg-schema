//! Pure-Rust logic behind the edit-session `cxx-qt` bridge
//! (`crate::edit_session_bridge`, `specs/model-editing/tasks.md` tasks 17,
//! 18, 19, 20, and 21): loads an entity or a create draft, pushes confirm
//! through
//! [`pg_schema_core::editing::EditOperationService::apply`], and surfaces
//! [`pg_schema_core::editing::Diagnostic`] values keyed by
//! [`pg_schema_core::editing::FieldPath`] strings QML can bind. Table and
//! column editors mutate column drafts here; constraint and index editors
//! mutate kind-dependent drafts here; view, materialized-view, function,
//! procedure, and trigger editors mutate those drafts here; sequence,
//! enum, domain, composite, extension, partition, RLS-policy, and schema
//! editors mutate those drafts here; the
//! delete-impact dialog requests
//! [`pg_schema_core::editing::analyze`] and confirms via
//! [`EditOperation::Delete`]. Nothing here depends on `cxx-qt`/Qt — it is
//! unit-testable exactly like [`crate::undo_state`]
//! (docs/standards/TESTING.md).
//!
//! Validation never happens in QML (docs/standards/QT-QML.md). Confirm
//! is a synchronous call on the Qt thread (plan.md); this module is the
//! pure core of that call. A failed validation never mutates the model.
//! Cancelling is simply not calling [`EditSessionState::confirm`] or
//! [`EditSessionState::confirm_delete`] — task 15 already proved that is
//! not a history step.

use std::collections::BTreeMap;
use std::convert::Infallible;

use pg_schema_core::editing::{
    CommitError, CommitOutcome, Diagnostic, DiagnosticKind, EditOperation, EditOperationService,
    EntityDraft, EntityKind, EntityRef, FieldPath, SchemaDraft, Severity, analyze,
    validate_identifier,
};
use pg_schema_core::model::{
    AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, CheckOption, Column,
    ColumnGenerationRule, ColumnOrExpression, CompositeAttribute, CompositeType, Constraint,
    ConstraintKind, ConstraintTriggerDetails, DataType, Deferrability, Definition, DeleteAction,
    DomainCheckConstraint, DomainType, EntityId, EnumType, ExclusionElement, Extension,
    ExtensionVersion, Function, IdentityGeneration, IdentitySequence, Index, IndexColumn, Language,
    MatchType, MaterializedView, NullsOrder, ObjectName, OperatorClass, ParallelSafety,
    PartitionMembership, PartitionStrategy, Partitioning, PolicyCommand, Procedure, Reference,
    ReferentialAction, RlsPolicy, RoutineSecurity, SchemaModel, Sequence, SortOrder, SourceCode,
    Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
};
use pg_schema_core::project::visit_entity_ids;

/// Built-in PostgreSQL types the type picker offers. Owned here so QML
/// never invents the list (plan.md shared field components). User-defined
/// types from the loaded model are appended by [`EditSessionState::data_types`].
pub const BUILTIN_DATA_TYPES: &[&str] = &[
    "bigint",
    "bigserial",
    "boolean",
    "bytea",
    "character",
    "character varying",
    "cidr",
    "date",
    "double precision",
    "inet",
    "integer",
    "interval",
    "json",
    "jsonb",
    "macaddr",
    "money",
    "numeric",
    "real",
    "smallint",
    "smallserial",
    "serial",
    "text",
    "time",
    "time with time zone",
    "timestamp",
    "timestamp with time zone",
    "uuid",
    "xml",
];

/// Result of [`EditSessionState::confirm`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmResult {
    /// [`EditOperationService::apply`] committed one snapshot.
    Committed {
        snapshot_id: u64,
        changed_names: Vec<String>,
    },
    /// Validation (or apply) rejected the draft; the model is unchanged.
    Rejected,
    /// No entity or draft is loaded.
    Idle,
}

impl ConfirmResult {
    pub fn is_committed(&self) -> bool {
        matches!(self, Self::Committed { .. })
    }
}

/// Live column fields the table editor edits (model-files.md Column).
/// Strings stay raw so a blank name can surface [`DiagnosticKind::IdentifierBlank`]
/// on confirm without constructing an [`ObjectName`].
#[derive(Debug, Clone)]
struct ColumnDraft {
    id: EntityId,
    name: String,
    data_type: String,
    collation: String,
    not_null: bool,
    comment: String,
    /// `"none"` / `"default"` / `"identity"` / `"generated"` — owned
    /// independently of whether the corresponding expression is empty,
    /// so the column editor can open those fields from a fresh column.
    generation_kind: String,
    default_expression: String,
    identity_generation: String,
    generated_expression: String,
    identity_data_type: String,
    identity_unlogged: bool,
    identity_start: String,
    identity_increment: String,
    identity_min: String,
    identity_max: String,
    identity_cache: String,
    identity_cycle: bool,
}

/// One index `columns[]` entry or exclusion `elements[]` entry. Strings
/// stay raw so confirm can assemble [`ColumnOrExpression`] without QML
/// validating column-vs-expression.
#[derive(Debug, Clone)]
struct IndexElementDraft {
    uses_expression: bool,
    column: String,
    expression: String,
    operator_class: String,
    operator_class_parameters: String,
    sort_order: String,
    nulls_order: String,
    collation: String,
    operator: String,
}

/// One view / materialized-view `dependencies[]` entry.
#[derive(Debug, Clone)]
struct DependencyDraft {
    qualified_name: String,
    external: bool,
}

/// One function / procedure `arguments[]` entry. `name` stays raw so a
/// blank value means an unnamed positional argument, not an identifier
/// error.
#[derive(Debug, Clone)]
struct ArgumentDraft {
    name: String,
    data_type: String,
    mode: String,
    default_expression: String,
}

/// Nested materialized-view index. All Index fields are live so confirm
/// assembles from the draft, not a frozen original.
#[derive(Debug, Clone)]
struct MatViewIndexDraft {
    id: EntityId,
    name: String,
    unique: bool,
    method: String,
    columns: Vec<IndexElementDraft>,
    include: Vec<String>,
    nulls_not_distinct: bool,
    predicate: String,
}

/// One domain `CHECK` (model-files.md Domain type `checkConstraints[]`).
#[derive(Debug, Clone)]
struct DomainCheckDraft {
    name: String,
    expression: String,
    not_valid: bool,
}

/// View / routine / trigger / task-21 fields the editors edit.
#[derive(Debug, Clone)]
struct ExtraFields {
    check_option: String,
    security_barrier: bool,
    security_invoker: bool,
    populated: bool,
    dependencies: Vec<DependencyDraft>,
    arguments: Vec<ArgumentDraft>,
    language: String,
    volatility: String,
    routine_security: String,
    config_parameters: Vec<String>,
    returns_set: bool,
    strict: bool,
    parallel_safety: String,
    leakproof: bool,
    estimated_cost: String,
    estimated_rows: String,
    timing: String,
    event_insert: bool,
    event_update: bool,
    event_delete: bool,
    event_truncate: bool,
    level: String,
    trigger_function: String,
    trigger_function_external: bool,
    trigger_arguments: Vec<String>,
    update_of_enabled: bool,
    update_of_columns: Vec<String>,
    when_expression: String,
    old_transition: String,
    new_transition: String,
    enabled: bool,
    is_constraint_trigger: bool,
    constraint_table: String,
    constraint_table_external: bool,
    matview_indexes: Vec<MatViewIndexDraft>,
    seq_start: String,
    seq_increment: String,
    seq_min: String,
    seq_max: String,
    seq_cache: String,
    seq_cycle: bool,
    owned_by: String,
    owned_by_external: bool,
    enum_values: Vec<String>,
    collation: String,
    not_null: bool,
    default_expression: String,
    domain_checks: Vec<DomainCheckDraft>,
    extension_version: String,
    relocatable: bool,
    install_schema: String,
    install_schema_external: bool,
    partition_strategy: String,
    partition_keys: Vec<String>,
    partition_of: String,
    partition_of_external: bool,
    partition_bound: String,
    is_default_partition: bool,
    permissive: bool,
    policy_command: String,
    roles: Vec<String>,
    using_expression: String,
    with_check_expression: String,
}

impl Default for ExtraFields {
    fn default() -> Self {
        Self {
            check_option: String::new(),
            security_barrier: false,
            security_invoker: false,
            populated: true,
            dependencies: Vec::new(),
            arguments: Vec::new(),
            language: "sql".to_string(),
            volatility: "volatile".to_string(),
            routine_security: "invoker".to_string(),
            config_parameters: Vec::new(),
            returns_set: false,
            strict: false,
            parallel_safety: "unsafe".to_string(),
            leakproof: false,
            estimated_cost: "100".to_string(),
            estimated_rows: "0".to_string(),
            timing: "after".to_string(),
            event_insert: true,
            event_update: false,
            event_delete: false,
            event_truncate: false,
            level: "row".to_string(),
            trigger_function: String::new(),
            trigger_function_external: false,
            trigger_arguments: Vec::new(),
            update_of_enabled: false,
            update_of_columns: Vec::new(),
            when_expression: String::new(),
            old_transition: String::new(),
            new_transition: String::new(),
            enabled: true,
            is_constraint_trigger: false,
            constraint_table: String::new(),
            constraint_table_external: false,
            matview_indexes: Vec::new(),
            seq_start: "1".to_string(),
            seq_increment: "1".to_string(),
            seq_min: "1".to_string(),
            seq_max: i64::MAX.to_string(),
            seq_cache: "1".to_string(),
            seq_cycle: false,
            owned_by: String::new(),
            owned_by_external: false,
            enum_values: Vec::new(),
            collation: String::new(),
            not_null: false,
            default_expression: String::new(),
            domain_checks: Vec::new(),
            extension_version: "1.0".to_string(),
            relocatable: true,
            install_schema: "public".to_string(),
            install_schema_external: false,
            partition_strategy: String::new(),
            partition_keys: Vec::new(),
            partition_of: String::new(),
            partition_of_external: false,
            partition_bound: String::new(),
            is_default_partition: false,
            permissive: true,
            policy_command: "all".to_string(),
            roles: Vec::new(),
            using_expression: String::new(),
            with_check_expression: String::new(),
        }
    }
}

impl ExtraFields {
    fn from_view(view: &View) -> Self {
        Self {
            check_option: match view.check_option() {
                Some(CheckOption::Cascaded) => "cascaded".to_string(),
                Some(CheckOption::Local) => "local".to_string(),
                None => String::new(),
            },
            security_barrier: view.security_barrier(),
            security_invoker: view.security_invoker(),
            dependencies: view
                .dependencies()
                .iter()
                .map(DependencyDraft::from_reference)
                .collect(),
            ..Self::default()
        }
    }

    fn from_materialized_view(view: &MaterializedView) -> Self {
        Self {
            populated: view.populated(),
            matview_indexes: view
                .indexes()
                .iter()
                .map(MatViewIndexDraft::from_index)
                .collect(),
            ..Self::from_view_like(view.dependencies())
        }
    }

    fn from_view_like(dependencies: &[Reference]) -> Self {
        Self {
            dependencies: dependencies
                .iter()
                .map(DependencyDraft::from_reference)
                .collect(),
            ..Self::default()
        }
    }

    fn from_function(function: &Function) -> Self {
        Self {
            arguments: function
                .arguments()
                .iter()
                .map(ArgumentDraft::from_argument)
                .collect(),
            language: function.language().as_str().to_string(),
            volatility: volatility_slug(function.volatility()).to_string(),
            routine_security: routine_security_slug(function.security()).to_string(),
            config_parameters: function.config_parameters().to_vec(),
            returns_set: function.returns_set(),
            strict: function.strict(),
            parallel_safety: parallel_safety_slug(function.parallel_safety()).to_string(),
            leakproof: function.leakproof(),
            estimated_cost: function.estimated_cost().to_string(),
            estimated_rows: function.estimated_rows().to_string(),
            ..Self::default()
        }
    }

    fn from_procedure(procedure: &Procedure) -> Self {
        Self {
            arguments: procedure
                .arguments()
                .iter()
                .map(ArgumentDraft::from_argument)
                .collect(),
            language: procedure.language().as_str().to_string(),
            routine_security: routine_security_slug(procedure.security()).to_string(),
            config_parameters: procedure.config_parameters().to_vec(),
            ..Self::default()
        }
    }

    fn from_trigger(trigger: &Trigger) -> Self {
        Self {
            timing: trigger_timing_slug(trigger.timing()).to_string(),
            event_insert: trigger.events().contains(&TriggerEvent::Insert),
            event_update: trigger.events().contains(&TriggerEvent::Update),
            event_delete: trigger.events().contains(&TriggerEvent::Delete),
            event_truncate: trigger.events().contains(&TriggerEvent::Truncate),
            level: trigger_level_slug(trigger.level()).to_string(),
            trigger_function: trigger.function().qualified_name().to_string(),
            trigger_function_external: trigger.function().external(),
            trigger_arguments: trigger.arguments().to_vec(),
            update_of_enabled: trigger.columns().is_some(),
            update_of_columns: trigger
                .columns()
                .map(|columns| columns.to_vec())
                .unwrap_or_default(),
            when_expression: trigger.when_expression().unwrap_or("").to_string(),
            old_transition: trigger
                .old_transition_table_name()
                .map(ObjectName::as_str)
                .unwrap_or("")
                .to_string(),
            new_transition: trigger
                .new_transition_table_name()
                .map(ObjectName::as_str)
                .unwrap_or("")
                .to_string(),
            enabled: trigger.enabled(),
            is_constraint_trigger: trigger.is_constraint_trigger(),
            constraint_table: trigger
                .constraint_table()
                .map(Reference::qualified_name)
                .unwrap_or("")
                .to_string(),
            constraint_table_external: trigger.constraint_table().is_some_and(Reference::external),
            ..Self::default()
        }
    }

    fn from_sequence(sequence: &Sequence) -> Self {
        Self {
            seq_start: sequence.start_value().to_string(),
            seq_increment: sequence.increment_by().to_string(),
            seq_min: sequence.min_value().to_string(),
            seq_max: sequence.max_value().to_string(),
            seq_cache: sequence.cache_size().to_string(),
            seq_cycle: sequence.cycle(),
            owned_by: sequence
                .owned_by()
                .map(Reference::qualified_name)
                .unwrap_or("")
                .to_string(),
            owned_by_external: sequence.owned_by().is_some_and(Reference::external),
            ..Self::default()
        }
    }

    fn from_enum(enum_type: &EnumType) -> Self {
        Self {
            enum_values: enum_type.values().to_vec(),
            ..Self::default()
        }
    }

    fn from_domain(domain: &DomainType) -> Self {
        Self {
            collation: domain.collation().unwrap_or("").to_string(),
            not_null: domain.not_null(),
            default_expression: domain.default_expression().unwrap_or("").to_string(),
            domain_checks: domain
                .check_constraints()
                .iter()
                .map(DomainCheckDraft::from_check)
                .collect(),
            ..Self::default()
        }
    }

    fn from_extension(extension: &Extension) -> Self {
        Self {
            extension_version: extension.version().as_str().to_string(),
            relocatable: extension.relocatable(),
            install_schema: extension.install_schema().qualified_name().to_string(),
            install_schema_external: extension.install_schema().external(),
            ..Self::default()
        }
    }

    fn from_partition(table: &Table) -> Self {
        let partitioning = table.partitioning();
        let membership = table.partition_membership();
        Self {
            partition_strategy: partitioning
                .map(|part| partition_strategy_slug(part.strategy()).to_string())
                .unwrap_or_default(),
            partition_keys: partitioning
                .map(|part| part.key().to_vec())
                .unwrap_or_default(),
            partition_of: membership
                .map(|part| part.parent().qualified_name().to_string())
                .unwrap_or_default(),
            partition_of_external: membership.is_some_and(|part| part.parent().external()),
            partition_bound: membership
                .map(|part| part.bound().to_string())
                .unwrap_or_default(),
            is_default_partition: membership.is_some_and(PartitionMembership::is_default),
            ..Self::default()
        }
    }

    fn from_policy(policy: &RlsPolicy) -> Self {
        Self {
            permissive: policy.permissive(),
            policy_command: policy_command_slug(policy.command()).to_string(),
            roles: policy.roles().to_vec(),
            using_expression: policy.using_expression().unwrap_or("").to_string(),
            with_check_expression: policy.with_check_expression().unwrap_or("").to_string(),
            ..Self::default()
        }
    }
}

impl DependencyDraft {
    fn from_reference(reference: &Reference) -> Self {
        Self {
            qualified_name: reference.qualified_name().to_string(),
            external: reference.external(),
        }
    }
}

impl ArgumentDraft {
    fn new_default() -> Self {
        Self {
            name: String::new(),
            data_type: "integer".to_string(),
            mode: "in".to_string(),
            default_expression: String::new(),
        }
    }

    fn from_argument(argument: &Argument) -> Self {
        Self {
            name: argument
                .name()
                .map(ObjectName::as_str)
                .unwrap_or("")
                .to_string(),
            data_type: argument.data_type().as_str().to_string(),
            mode: argument_mode_slug(argument.mode()).to_string(),
            default_expression: argument.default_expression().unwrap_or("").to_string(),
        }
    }
}

impl DomainCheckDraft {
    fn new_default() -> Self {
        Self {
            name: String::new(),
            expression: String::new(),
            not_valid: false,
        }
    }

    fn from_check(check: &DomainCheckConstraint) -> Self {
        Self {
            name: check
                .name()
                .map(ObjectName::as_str)
                .unwrap_or("")
                .to_string(),
            expression: check.expression().to_string(),
            not_valid: check.not_valid(),
        }
    }
}

impl MatViewIndexDraft {
    fn from_index(index: &Index) -> Self {
        Self {
            id: index.id().clone(),
            name: index.name().as_str().to_string(),
            unique: index.unique(),
            method: index.method().as_str().to_string(),
            columns: index
                .columns()
                .iter()
                .map(IndexElementDraft::from_index_column)
                .collect(),
            include: index.include().to_vec(),
            nulls_not_distinct: index.nulls_not_distinct(),
            predicate: index.predicate().unwrap_or("").to_string(),
        }
    }
}

/// Live constraint / index fields the editors edit (model-files.md).
#[derive(Debug, Clone)]
struct ConstraintIndexFields {
    kind: String,
    columns: Vec<String>,
    include: Vec<String>,
    deferrable: bool,
    initially_deferred: bool,
    nulls_not_distinct: bool,
    referenced_table: String,
    referenced_external: bool,
    referenced_columns: Vec<String>,
    on_delete: String,
    on_delete_set_columns: Vec<String>,
    on_update: String,
    match_type: String,
    not_valid: bool,
    expression: String,
    no_inherit: bool,
    using: String,
    elements: Vec<IndexElementDraft>,
    predicate: String,
    unique: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImpactRow {
    qualified_name: String,
    kind: String,
}

/// One open editor: a create or update payload plus the live field
/// strings QML edits (which may not yet be valid [`ObjectName`]s).
struct PendingSession {
    target: Option<EntityRef>,
    draft: EntityDraft,
    name: String,
    comment: String,
    unlogged: bool,
    sql_body: String,
    data_type: String,
    selected_column: String,
    column_drafts: Vec<ColumnDraft>,
    constraint_index: ConstraintIndexFields,
    extra: ExtraFields,
}

/// Backs [`crate::edit_session_bridge::EditSessionBridgeRust`].
pub struct EditSessionState {
    service: EditOperationService,
    pending: Option<PendingSession>,
    diagnostics: Vec<Diagnostic>,
    last_outcome: Option<CommitOutcome>,
    apply_error_key: Option<&'static str>,
    draft_seq: u64,
    delete_target: Option<EntityRef>,
    impact_dependents: Vec<ImpactRow>,
    impact_external: Vec<ImpactRow>,
    editing_locked: bool,
    editor_dismissed: bool,
    target_missing: bool,
    dismiss_notice_key: Option<&'static str>,
}

impl Default for EditSessionState {
    fn default() -> Self {
        Self::new(EditOperationService::new(Vec::new(), Vec::new()))
    }
}

impl EditSessionState {
    pub fn new(service: EditOperationService) -> Self {
        let draft_seq = highest_draft_suffix(service.schemas(), service.extensions());
        Self {
            service,
            pending: None,
            diagnostics: Vec::new(),
            last_outcome: None,
            apply_error_key: None,
            draft_seq,
            delete_target: None,
            impact_dependents: Vec::new(),
            impact_external: Vec::new(),
            editing_locked: false,
            editor_dismissed: false,
            target_missing: false,
            dismiss_notice_key: None,
        }
    }

    pub fn service(&self) -> &EditOperationService {
        &self.service
    }

    /// Replaces the live service with `schemas` + `extensions` and
    /// dismisses an open editor whose loaded target is gone (undo /
    /// workspace restore). Create drafts (`target` is `None`) stay open.
    ///
    /// The draft-id counter rises to the highest draft id the new model
    /// holds and never falls, so a model loaded from a saved project
    /// cannot receive an id it already contains.
    pub fn apply_live_model(&mut self, schemas: Vec<SchemaModel>, extensions: Vec<Extension>) {
        self.draft_seq = self
            .draft_seq
            .max(highest_draft_suffix(&schemas, &extensions));
        self.service = EditOperationService::new(schemas, extensions);
        self.dismiss_if_target_missing();
    }

    pub fn editing_locked(&self) -> bool {
        self.editing_locked
    }

    pub fn set_editing_locked(&mut self, locked: bool) {
        self.editing_locked = locked;
    }

    pub fn editor_dismissed(&self) -> bool {
        self.editor_dismissed
    }

    pub fn target_missing(&self) -> bool {
        self.target_missing
    }

    pub fn dismiss_notice_key(&self) -> Option<&'static str> {
        self.dismiss_notice_key
    }

    pub fn undo(&mut self) -> bool {
        if self.editing_locked {
            self.apply_error_key = Some("edit-locked-import");
            return false;
        }
        if !self.service.undo() {
            return false;
        }
        self.dismiss_if_target_missing();
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.editing_locked {
            self.apply_error_key = Some("edit-locked-import");
            return false;
        }
        if !self.service.redo() {
            return false;
        }
        self.dismiss_if_target_missing();
        true
    }

    fn dismiss_if_target_missing(&mut self) {
        self.editor_dismissed = false;
        self.target_missing = false;
        self.dismiss_notice_key = None;
        let Some(pending) = self.pending.as_ref() else {
            if let Some(target) = self.delete_target.clone()
                && !entity_present(self.service.schemas(), self.service.extensions(), &target)
            {
                self.delete_target = None;
                self.impact_dependents.clear();
                self.impact_external.clear();
                self.target_missing = true;
                self.editor_dismissed = true;
                self.dismiss_notice_key = Some("edit-editor-target-missing-message");
            }
            return;
        };
        let Some(target) = pending.target.as_ref() else {
            return;
        };
        if entity_present(self.service.schemas(), self.service.extensions(), target) {
            return;
        }
        self.pending = None;
        self.diagnostics.clear();
        self.last_outcome = None;
        self.apply_error_key = None;
        self.target_missing = true;
        self.editor_dismissed = true;
        self.dismiss_notice_key = Some("edit-editor-target-missing-message");
    }

    pub fn name(&self) -> &str {
        self.pending.as_ref().map(|p| p.name.as_str()).unwrap_or("")
    }

    pub fn set_name(&mut self, name: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.name = name.into();
        }
    }

    pub fn comment(&self) -> &str {
        self.pending
            .as_ref()
            .map(|p| p.comment.as_str())
            .unwrap_or("")
    }

    pub fn set_comment(&mut self, comment: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.comment = comment.into();
        }
    }

    pub fn unlogged(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.unlogged)
    }

    pub fn set_unlogged(&mut self, unlogged: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.unlogged = unlogged;
        }
    }

    pub fn column_count(&self) -> usize {
        self.pending
            .as_ref()
            .map(|p| p.column_drafts.len())
            .unwrap_or(0)
    }

    pub fn sql_body(&self) -> &str {
        self.pending
            .as_ref()
            .map(|p| p.sql_body.as_str())
            .unwrap_or("")
    }

    pub fn set_sql_body(&mut self, sql_body: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.sql_body = sql_body.into();
        }
    }

    pub fn data_type(&self) -> &str {
        self.pending
            .as_ref()
            .map(|p| p.data_type.as_str())
            .unwrap_or("")
    }

    pub fn set_data_type(&mut self, data_type: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.data_type = data_type.into();
        }
    }

    pub fn selected_column(&self) -> &str {
        self.pending
            .as_ref()
            .map(|p| p.selected_column.as_str())
            .unwrap_or("")
    }

    pub fn set_selected_column(&mut self, selected_column: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.selected_column = selected_column.into();
        }
    }

    /// PostgreSQL types the type picker lists: built-ins plus enum /
    /// domain / composite types from the live model, schema-qualified.
    pub fn data_types(&self) -> Vec<String> {
        let mut types: Vec<String> = BUILTIN_DATA_TYPES
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        for schema in self.service.schemas() {
            let schema_name = schema.name().as_str();
            for enum_type in schema.enum_types() {
                types.push(format!("{schema_name}.{}", enum_type.name().as_str()));
            }
            for domain in schema.domain_types() {
                types.push(format!("{schema_name}.{}", domain.name().as_str()));
            }
            for composite in schema.composite_types() {
                types.push(format!("{schema_name}.{}", composite.name().as_str()));
            }
        }
        types.sort();
        types.dedup();
        types
    }

    /// Column names of the FK referenced table when it is in-model.
    /// Empty when the reference is external or the table is missing —
    /// the picker then stays editable free text.
    pub fn referenced_table_column_names(&self) -> Vec<String> {
        self.column_names_for_qualified_table(self.referenced_table(), self.referenced_external())
    }

    pub fn column_names_for_qualified_table(&self, qualified: &str, external: bool) -> Vec<String> {
        if external || qualified.is_empty() {
            return Vec::new();
        }
        let default_schema = self.pending_schema().unwrap_or("");
        let (schema, table) = split_qualified_table(qualified, default_schema);
        self.columns_of(&schema, &table).unwrap_or_default()
    }

    fn pending_schema(&self) -> Option<&str> {
        match &self.pending.as_ref()?.draft {
            EntityDraft::Schema(schema) => Some(schema.name().as_str()),
            EntityDraft::Table { schema, .. }
            | EntityDraft::Column { schema, .. }
            | EntityDraft::Constraint { schema, .. }
            | EntityDraft::Index { schema, .. }
            | EntityDraft::View { schema, .. }
            | EntityDraft::MaterializedView { schema, .. }
            | EntityDraft::Function { schema, .. }
            | EntityDraft::Procedure { schema, .. }
            | EntityDraft::Trigger { schema, .. }
            | EntityDraft::Sequence { schema, .. }
            | EntityDraft::Enum { schema, .. }
            | EntityDraft::Domain { schema, .. }
            | EntityDraft::Composite { schema, .. }
            | EntityDraft::Partition { schema, .. }
            | EntityDraft::RlsPolicy { schema, .. } => Some(schema.as_str()),
            EntityDraft::Extension(_) => None,
        }
    }

    /// Column names of the parent table currently in session, if any.
    pub fn column_names(&self) -> Vec<String> {
        let Some(pending) = self.pending.as_ref() else {
            return Vec::new();
        };
        if !pending.column_drafts.is_empty() {
            return pending
                .column_drafts
                .iter()
                .map(|column| column.name.clone())
                .collect();
        }
        match &pending.draft {
            EntityDraft::Table { table, .. }
            | EntityDraft::Partition {
                partition: table, ..
            } => table
                .columns()
                .iter()
                .map(|column| column.name().as_str().to_string())
                .collect(),
            EntityDraft::Column { schema, table, .. }
            | EntityDraft::Constraint { schema, table, .. }
            | EntityDraft::Index { schema, table, .. }
            | EntityDraft::Trigger { schema, table, .. }
            | EntityDraft::RlsPolicy { schema, table, .. } => self
                .columns_of(schema.as_str(), table.as_str())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    pub fn last_outcome(&self) -> Option<&CommitOutcome> {
        self.last_outcome.as_ref()
    }

    /// Entity ids of tables, views, materialized views, and partitions
    /// named in the last successful confirm — the FR-003 placement
    /// handoff's input. Empty when nothing diagram-visible changed, or
    /// confirm never succeeded.
    pub fn changed_diagram_node_ids(&self) -> Vec<EntityId> {
        let Some(outcome) = self.last_outcome.as_ref() else {
            return Vec::new();
        };
        diagram_node_ids_for(self.service.schemas(), outcome.changed())
    }

    /// Catalog key for a non-validation apply failure (`CommitError`
    /// other than [`CommitError::Invalid`]), or `None` when confirm did
    /// not fail that way.
    pub fn apply_error_key(&self) -> Option<&'static str> {
        self.apply_error_key
    }

    pub fn diagnostic_for(&self, field: &str) -> Option<&Diagnostic> {
        if let Some(diagnostic) = self
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.field() == Some(field))
        {
            return Some(diagnostic);
        }
        self.diagnostics.iter().find(|diagnostic| {
            matches!(diagnostic.kind(), DiagnosticKind::SerialAndGenerated { .. })
                && diagnostic
                    .field()
                    .and_then(data_type_path_for_generation_field)
                    .as_deref()
                    == Some(field)
        })
    }

    pub fn diagnostic_key(&self, field: &str) -> Option<&'static str> {
        self.diagnostic_for(field).map(|diagnostic| {
            crate::i18n::error_mapping::diagnostic_kind_message_key(diagnostic.kind())
        })
    }

    pub fn diagnostic_severity(&self, field: &str) -> Option<Severity> {
        self.diagnostic_for(field).map(Diagnostic::severity)
    }

    /// Fluent interpolation parameters for `field`'s diagnostic, keyed by
    /// the catalog placeholder names (`len`, `max`, `name`, …).
    pub fn diagnostic_args(&self, field: &str) -> BTreeMap<String, String> {
        let Some(diagnostic) = self.diagnostic_for(field) else {
            return BTreeMap::new();
        };
        args_for_kind(diagnostic.kind())
    }

    /// Opens a schema create draft with a sensible default name.
    pub fn load_create_schema(&mut self) {
        self.draft_seq += 1;
        let id =
            EntityId::new(format!("sch_draft_{}", self.draft_seq)).expect("draft id is non-blank");
        let name = ObjectName::new("schema").expect("default schema name is non-blank");
        self.pending = Some(PendingSession {
            target: None,
            draft: EntityDraft::Schema(SchemaDraft::new(id, name, None)),
            name: "schema".to_string(),
            comment: String::new(),
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
    }

    /// Loads an existing schema by catalog name into the session.
    pub fn load_schema(&mut self, name: &str) -> bool {
        let Some(schema) = self
            .service
            .schemas()
            .iter()
            .find(|candidate| candidate.name().as_str() == name)
        else {
            return false;
        };
        let object_name = schema.name().clone();
        self.pending = Some(PendingSession {
            target: Some(EntityRef::for_schema(object_name.clone())),
            draft: EntityDraft::Schema(SchemaDraft::new(
                schema.id().clone(),
                object_name,
                schema.comment().map(str::to_string),
            )),
            name: schema.name().as_str().to_string(),
            comment: schema.comment().unwrap_or("").to_string(),
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
        true
    }

    /// Loads a table create draft (used by nested-path tests and the
    /// table editor). SQL body stays empty; data type defaults to the
    /// first column's type when present.
    pub fn load_create_table(&mut self, schema: ObjectName, table: Table) {
        let name = table.name().as_str().to_string();
        let comment = table.comment().unwrap_or("").to_string();
        let unlogged = table.unlogged();
        let data_type = table
            .columns()
            .first()
            .map(|column| column.data_type().as_str().to_string())
            .unwrap_or_default();
        let selected_column = table
            .columns()
            .first()
            .map(|column| column.name().as_str().to_string())
            .unwrap_or_default();
        let column_drafts = table
            .columns()
            .iter()
            .map(ColumnDraft::from_column)
            .collect();
        self.pending = Some(PendingSession {
            target: None,
            draft: EntityDraft::Table { schema, table },
            name,
            comment,
            unlogged,
            sql_body: String::new(),
            data_type,
            selected_column,
            column_drafts,
            constraint_index: ConstraintIndexFields::default(),
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
    }

    /// Opens a table create draft in `schema` with a default name and
    /// one integer column. Returns whether `schema` is a non-blank
    /// identifier (QML never validates; a blank schema cannot be an
    /// [`ObjectName`]).
    pub fn load_create_table_in(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        let table = default_new_table(self.draft_seq);
        self.load_create_table(schema_name, table);
        true
    }

    /// Loads an existing table by schema and catalog name.
    pub fn load_table(&mut self, schema: &str, name: &str) -> bool {
        let Some(found) = self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .tables()
                .iter()
                .find(|table| table.name().as_str() == name)
                .map(|table| (candidate.name().clone(), table.clone()))
        }) else {
            return false;
        };
        let (schema_name, table) = found;
        let table_name = table.name().as_str().to_string();
        let comment = table.comment().unwrap_or("").to_string();
        let unlogged = table.unlogged();
        let data_type = table
            .columns()
            .first()
            .map(|column| column.data_type().as_str().to_string())
            .unwrap_or_default();
        let selected_column = table
            .columns()
            .first()
            .map(|column| column.name().as_str().to_string())
            .unwrap_or_default();
        let column_drafts = table
            .columns()
            .iter()
            .map(ColumnDraft::from_column)
            .collect();
        let Ok(target) =
            EntityRef::new(schema_name.clone(), table.name().clone(), EntityKind::Table)
        else {
            return false;
        };
        self.pending = Some(PendingSession {
            target: Some(target),
            draft: EntityDraft::Table {
                schema: schema_name,
                table,
            },
            name: table_name,
            comment,
            unlogged,
            sql_body: String::new(),
            data_type,
            selected_column,
            column_drafts,
            constraint_index: ConstraintIndexFields::default(),
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
        true
    }

    /// Opens a constraint create draft on `schema`.`table`. Returns
    /// whether both names are non-blank identifiers. Does not require
    /// the parent table to exist — confirm surfaces apply errors.
    pub fn load_create_constraint(&mut self, schema: &str, table: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        let Ok(table_name) = ObjectName::new(table) else {
            return false;
        };
        self.draft_seq += 1;
        let first_column = self.first_parent_column(schema, table);
        let constraint = default_primary_key(self.draft_seq, &first_column);
        let mut constraint_index = ConstraintIndexFields::from_constraint(&constraint);
        if constraint_index.columns.is_empty() {
            constraint_index.columns.push(first_column);
        }
        self.pending = Some(PendingSession {
            target: None,
            draft: EntityDraft::Constraint {
                schema: schema_name,
                table: table_name,
                constraint,
            },
            name: "constraint".to_string(),
            comment: String::new(),
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index,
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
        true
    }

    /// Loads an existing constraint by parent table and catalog name.
    pub fn load_constraint(&mut self, schema: &str, table: &str, name: &str) -> bool {
        let Some((schema_name, table_name, constraint)) = self.find_constraint(schema, table, name)
        else {
            return false;
        };
        let Ok(target) = EntityRef::with_parent_table(
            schema_name.clone(),
            table_name.clone(),
            constraint.name().clone(),
            EntityKind::Constraint,
        ) else {
            return false;
        };
        let constraint_name = constraint.name().as_str().to_string();
        let constraint_index = ConstraintIndexFields::from_constraint(&constraint);
        self.pending = Some(PendingSession {
            target: Some(target),
            draft: EntityDraft::Constraint {
                schema: schema_name,
                table: table_name,
                constraint,
            },
            name: constraint_name,
            comment: String::new(),
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index,
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
        true
    }

    /// Opens an index create draft on `schema`.`table`.
    pub fn load_create_index(&mut self, schema: &str, table: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        let Ok(table_name) = ObjectName::new(table) else {
            return false;
        };
        self.draft_seq += 1;
        let first_column = self.first_parent_column(schema, table);
        let index = default_btree_index(self.draft_seq, &first_column);
        let constraint_index = ConstraintIndexFields::from_index(&index);
        self.pending = Some(PendingSession {
            target: None,
            draft: EntityDraft::Index {
                schema: schema_name,
                table: table_name,
                index,
            },
            name: "index".to_string(),
            comment: String::new(),
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index,
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
        true
    }

    /// Loads an existing index by parent table and catalog name.
    pub fn load_index(&mut self, schema: &str, table: &str, name: &str) -> bool {
        let Some((schema_name, table_name, index)) = self.find_index(schema, table, name) else {
            return false;
        };
        let Ok(target) = EntityRef::with_parent_table(
            schema_name.clone(),
            table_name.clone(),
            index.name().clone(),
            EntityKind::Index,
        ) else {
            return false;
        };
        let index_name = index.name().as_str().to_string();
        let constraint_index = ConstraintIndexFields::from_index(&index);
        self.pending = Some(PendingSession {
            target: Some(target),
            draft: EntityDraft::Index {
                schema: schema_name,
                table: table_name,
                index,
            },
            name: index_name,
            comment: String::new(),
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index,
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
        true
    }

    /// Opens a view create draft in `schema`. Returns whether `schema` is
    /// a non-blank identifier. Does not require the schema to exist —
    /// confirm surfaces apply errors.
    pub fn load_create_view(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_view(None, schema_name, default_new_view(self.draft_seq));
        true
    }

    /// Loads an existing view by schema and catalog name.
    pub fn load_view(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, view)) = self.find_view(schema, name) else {
            return false;
        };
        let Ok(target) = EntityRef::new(schema_name.clone(), view.name().clone(), EntityKind::View)
        else {
            return false;
        };
        self.open_view(Some(target), schema_name, view);
        true
    }

    /// Opens a materialized-view create draft in `schema`.
    pub fn load_create_materialized_view(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_materialized_view(None, schema_name, default_new_matview(self.draft_seq));
        true
    }

    /// Loads an existing materialized view by schema and catalog name.
    pub fn load_materialized_view(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, materialized_view)) = self.find_materialized_view(schema, name)
        else {
            return false;
        };
        let Ok(target) = EntityRef::new(
            schema_name.clone(),
            materialized_view.name().clone(),
            EntityKind::MaterializedView,
        ) else {
            return false;
        };
        self.open_materialized_view(Some(target), schema_name, materialized_view);
        true
    }

    /// Opens a function create draft in `schema`.
    pub fn load_create_function(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_function(None, schema_name, default_new_function(self.draft_seq));
        true
    }

    /// Loads an existing function by schema and catalog name.
    pub fn load_function(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, function)) = self.find_function(schema, name) else {
            return false;
        };
        let Ok(target) = EntityRef::new(
            schema_name.clone(),
            function.name().clone(),
            EntityKind::Function,
        ) else {
            return false;
        };
        self.open_function(Some(target), schema_name, function);
        true
    }

    /// Opens a procedure create draft in `schema`.
    pub fn load_create_procedure(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_procedure(None, schema_name, default_new_procedure(self.draft_seq));
        true
    }

    /// Loads an existing procedure by schema and catalog name.
    pub fn load_procedure(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, procedure)) = self.find_procedure(schema, name) else {
            return false;
        };
        let Ok(target) = EntityRef::new(
            schema_name.clone(),
            procedure.name().clone(),
            EntityKind::Procedure,
        ) else {
            return false;
        };
        self.open_procedure(Some(target), schema_name, procedure);
        true
    }

    /// Opens a trigger create draft on `schema`.`table`. Does not require
    /// the parent table to exist — confirm surfaces apply errors.
    pub fn load_create_trigger(&mut self, schema: &str, table: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        let Ok(table_name) = ObjectName::new(table) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_trigger(
            None,
            schema_name,
            table_name,
            default_new_trigger(self.draft_seq, schema),
        );
        true
    }

    /// Loads an existing trigger by parent table and catalog name.
    pub fn load_trigger(&mut self, schema: &str, table: &str, name: &str) -> bool {
        let Some((schema_name, table_name, trigger)) = self.find_trigger(schema, table, name)
        else {
            return false;
        };
        let Ok(target) = EntityRef::with_parent_table(
            schema_name.clone(),
            table_name.clone(),
            trigger.name().clone(),
            EntityKind::Trigger,
        ) else {
            return false;
        };
        self.open_trigger(Some(target), schema_name, table_name, trigger);
        true
    }

    /// Opens a sequence create draft in `schema`.
    pub fn load_create_sequence(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_sequence(None, schema_name, default_new_sequence(self.draft_seq));
        true
    }

    /// Loads an existing sequence by schema and catalog name.
    pub fn load_sequence(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, sequence)) = self.find_sequence(schema, name) else {
            return false;
        };
        let Ok(target) = EntityRef::new(
            schema_name.clone(),
            sequence.name().clone(),
            EntityKind::Sequence,
        ) else {
            return false;
        };
        self.open_sequence(Some(target), schema_name, sequence);
        true
    }

    /// Opens an enum create draft in `schema`.
    pub fn load_create_enum(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_enum(None, schema_name, default_new_enum(self.draft_seq));
        true
    }

    /// Loads an existing enum by schema and catalog name.
    pub fn load_enum(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, enum_type)) = self.find_enum(schema, name) else {
            return false;
        };
        let Ok(target) = EntityRef::new(
            schema_name.clone(),
            enum_type.name().clone(),
            EntityKind::Enum,
        ) else {
            return false;
        };
        self.open_enum(Some(target), schema_name, enum_type);
        true
    }

    /// Opens a domain create draft in `schema`.
    pub fn load_create_domain(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_domain(None, schema_name, default_new_domain(self.draft_seq));
        true
    }

    /// Loads an existing domain by schema and catalog name.
    pub fn load_domain(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, domain_type)) = self.find_domain(schema, name) else {
            return false;
        };
        let Ok(target) = EntityRef::new(
            schema_name.clone(),
            domain_type.name().clone(),
            EntityKind::Domain,
        ) else {
            return false;
        };
        self.open_domain(Some(target), schema_name, domain_type);
        true
    }

    /// Opens a composite-type create draft in `schema`.
    pub fn load_create_composite(&mut self, schema: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_composite(None, schema_name, default_new_composite(self.draft_seq));
        true
    }

    /// Loads an existing composite type by schema and catalog name.
    pub fn load_composite(&mut self, schema: &str, name: &str) -> bool {
        let Some((schema_name, composite_type)) = self.find_composite(schema, name) else {
            return false;
        };
        let Ok(target) = EntityRef::new(
            schema_name.clone(),
            composite_type.name().clone(),
            EntityKind::Composite,
        ) else {
            return false;
        };
        self.open_composite(Some(target), schema_name, composite_type);
        true
    }

    /// Opens an extension create draft (database-scoped). Its default
    /// install schema is `public`, an external reference exactly when the
    /// model holds no `public` schema.
    pub fn load_create_extension(&mut self) {
        self.draft_seq += 1;
        let public_is_modeled = self
            .service
            .schemas()
            .iter()
            .any(|schema| schema.name().as_str() == "public");
        self.open_extension(
            None,
            default_new_extension(self.draft_seq, public_is_modeled),
        );
    }

    /// Loads an existing extension by catalog name.
    pub fn load_extension(&mut self, name: &str) -> bool {
        let Some(extension) = self
            .service
            .extensions()
            .iter()
            .find(|candidate| candidate.name().as_str() == name)
            .cloned()
        else {
            return false;
        };
        let Ok(schema) = ObjectName::new(extension.install_schema().qualified_name()) else {
            return false;
        };
        let Ok(target) = EntityRef::new(schema, extension.name().clone(), EntityKind::Extension)
        else {
            return false;
        };
        self.open_extension(Some(target), extension);
        true
    }

    /// Opens a partition create draft of `schema`.`table`.
    pub fn load_create_partition(&mut self, schema: &str, table: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        let Ok(parent_table) = ObjectName::new(table) else {
            return false;
        };
        self.draft_seq += 1;
        let partition_seq = self.draft_seq;
        // The partition is a table of its own, so each copied column takes
        // a freshly minted id: the parent's ids stay the parent's, and the
        // project reader refuses an id held twice.
        let columns = match self.table_columns_of(schema, table) {
            Some(parent_columns) => parent_columns
                .iter()
                .map(|column| {
                    self.draft_seq += 1;
                    column_copy_with_id(column, draft_column_id(self.draft_seq))
                })
                .collect(),
            None => default_new_table(partition_seq).columns().to_vec(),
        };
        self.open_partition(
            None,
            schema_name.clone(),
            parent_table,
            default_new_partition(partition_seq, &format!("{schema}.{table}"), columns),
        );
        true
    }

    /// Loads an existing partition by parent table and catalog name.
    pub fn load_partition(&mut self, schema: &str, table: &str, name: &str) -> bool {
        let Some((schema_name, parent_table, partition)) = self.find_partition(schema, table, name)
        else {
            return false;
        };
        let Ok(target) = EntityRef::with_parent_table(
            schema_name.clone(),
            parent_table.clone(),
            partition.name().clone(),
            EntityKind::Partition,
        ) else {
            return false;
        };
        self.open_partition(Some(target), schema_name, parent_table, partition);
        true
    }

    /// Opens an RLS-policy create draft on `schema`.`table`.
    pub fn load_create_rls_policy(&mut self, schema: &str, table: &str) -> bool {
        let Ok(schema_name) = ObjectName::new(schema) else {
            return false;
        };
        let Ok(table_name) = ObjectName::new(table) else {
            return false;
        };
        self.draft_seq += 1;
        self.open_rls_policy(
            None,
            schema_name,
            table_name,
            default_new_policy(self.draft_seq),
        );
        true
    }

    /// Loads an existing RLS policy by parent table and catalog name.
    pub fn load_rls_policy(&mut self, schema: &str, table: &str, name: &str) -> bool {
        let Some((schema_name, table_name, policy)) = self.find_rls_policy(schema, table, name)
        else {
            return false;
        };
        let Ok(target) = EntityRef::with_parent_table(
            schema_name.clone(),
            table_name.clone(),
            policy.name().clone(),
            EntityKind::RlsPolicy,
        ) else {
            return false;
        };
        self.open_rls_policy(Some(target), schema_name, table_name, policy);
        true
    }

    pub fn seq_start(&self) -> &str {
        self.extra()
            .map(|extra| extra.seq_start.as_str())
            .unwrap_or("1")
    }

    pub fn set_seq_start(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.seq_start = value.into();
        }
    }

    pub fn seq_increment(&self) -> &str {
        self.extra()
            .map(|extra| extra.seq_increment.as_str())
            .unwrap_or("1")
    }

    pub fn set_seq_increment(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.seq_increment = value.into();
        }
    }

    pub fn seq_min(&self) -> &str {
        self.extra()
            .map(|extra| extra.seq_min.as_str())
            .unwrap_or("1")
    }

    pub fn set_seq_min(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.seq_min = value.into();
        }
    }

    pub fn seq_max(&self) -> &str {
        self.extra()
            .map(|extra| extra.seq_max.as_str())
            .unwrap_or("")
    }

    pub fn set_seq_max(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.seq_max = value.into();
        }
    }

    pub fn seq_cache(&self) -> &str {
        self.extra()
            .map(|extra| extra.seq_cache.as_str())
            .unwrap_or("1")
    }

    pub fn set_seq_cache(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.seq_cache = value.into();
        }
    }

    pub fn seq_cycle(&self) -> bool {
        self.extra().is_some_and(|extra| extra.seq_cycle)
    }

    pub fn set_seq_cycle(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.seq_cycle = value;
        }
    }

    pub fn owned_by(&self) -> &str {
        self.extra()
            .map(|extra| extra.owned_by.as_str())
            .unwrap_or("")
    }

    pub fn set_owned_by(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.owned_by = value.into();
        }
    }

    pub fn owned_by_external(&self) -> bool {
        self.extra().is_some_and(|extra| extra.owned_by_external)
    }

    pub fn set_owned_by_external(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.owned_by_external = value;
        }
    }

    pub fn enum_value_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.enum_values.len())
            .unwrap_or(0)
    }

    pub fn enum_value(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.enum_values.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_enum_value(&mut self, index: usize, value: impl Into<String>) {
        if let Some(label) = self
            .extra_mut()
            .and_then(|extra| extra.enum_values.get_mut(index))
        {
            *label = value.into();
        }
    }

    pub fn add_enum_value(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.enum_values.push(String::new());
        }
    }

    pub fn remove_enum_value(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.enum_values.len()
        {
            extra.enum_values.remove(index);
        }
    }

    pub fn collation(&self) -> &str {
        self.extra()
            .map(|extra| extra.collation.as_str())
            .unwrap_or("")
    }

    pub fn set_collation(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.collation = value.into();
        }
    }

    pub fn not_null(&self) -> bool {
        self.extra().is_some_and(|extra| extra.not_null)
    }

    pub fn set_not_null(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.not_null = value;
        }
    }

    pub fn default_expression(&self) -> &str {
        self.extra()
            .map(|extra| extra.default_expression.as_str())
            .unwrap_or("")
    }

    pub fn set_default_expression(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.default_expression = value.into();
        }
    }

    pub fn domain_check_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.domain_checks.len())
            .unwrap_or(0)
    }

    pub fn domain_check_name(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.domain_checks.get(index))
            .map(|check| check.name.as_str())
            .unwrap_or("")
    }

    pub fn set_domain_check_name(&mut self, index: usize, value: impl Into<String>) {
        if let Some(check) = self
            .extra_mut()
            .and_then(|extra| extra.domain_checks.get_mut(index))
        {
            check.name = value.into();
        }
    }

    pub fn domain_check_expression(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.domain_checks.get(index))
            .map(|check| check.expression.as_str())
            .unwrap_or("")
    }

    pub fn set_domain_check_expression(&mut self, index: usize, value: impl Into<String>) {
        if let Some(check) = self
            .extra_mut()
            .and_then(|extra| extra.domain_checks.get_mut(index))
        {
            check.expression = value.into();
        }
    }

    pub fn domain_check_not_valid(&self, index: usize) -> bool {
        self.extra()
            .and_then(|extra| extra.domain_checks.get(index))
            .is_some_and(|check| check.not_valid)
    }

    pub fn set_domain_check_not_valid(&mut self, index: usize, value: bool) {
        if let Some(check) = self
            .extra_mut()
            .and_then(|extra| extra.domain_checks.get_mut(index))
        {
            check.not_valid = value;
        }
    }

    pub fn add_domain_check(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.domain_checks.push(DomainCheckDraft::new_default());
        }
    }

    pub fn remove_domain_check(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.domain_checks.len()
        {
            extra.domain_checks.remove(index);
        }
    }

    pub fn extension_version(&self) -> &str {
        self.extra()
            .map(|extra| extra.extension_version.as_str())
            .unwrap_or("")
    }

    pub fn set_extension_version(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.extension_version = value.into();
        }
    }

    pub fn relocatable(&self) -> bool {
        self.extra().is_some_and(|extra| extra.relocatable)
    }

    pub fn set_relocatable(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.relocatable = value;
        }
    }

    pub fn install_schema(&self) -> &str {
        self.extra()
            .map(|extra| extra.install_schema.as_str())
            .unwrap_or("")
    }

    pub fn set_install_schema(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.install_schema = value.into();
        }
    }

    pub fn install_schema_external(&self) -> bool {
        self.extra()
            .is_some_and(|extra| extra.install_schema_external)
    }

    pub fn set_install_schema_external(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.install_schema_external = value;
        }
    }

    pub fn partition_strategy(&self) -> &str {
        self.extra()
            .map(|extra| extra.partition_strategy.as_str())
            .unwrap_or("")
    }

    pub fn set_partition_strategy(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.partition_strategy = value.into();
        }
    }

    pub fn apply_partition_strategy(&mut self, value: impl Into<String>) {
        let value = value.into();
        if let Some(extra) = self.extra_mut() {
            extra.partition_strategy = value;
            if !extra.partition_strategy.is_empty() && extra.partition_keys.is_empty() {
                extra.partition_keys.push(String::new());
            }
        }
    }

    pub fn partition_key_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.partition_keys.len())
            .unwrap_or(0)
    }

    pub fn partition_key(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.partition_keys.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_partition_key(&mut self, index: usize, value: impl Into<String>) {
        if let Some(key) = self
            .extra_mut()
            .and_then(|extra| extra.partition_keys.get_mut(index))
        {
            *key = value.into();
        }
    }

    pub fn add_partition_key(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.partition_keys.push(String::new());
        }
    }

    pub fn remove_partition_key(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.partition_keys.len()
        {
            extra.partition_keys.remove(index);
        }
    }

    pub fn partition_of(&self) -> &str {
        self.extra()
            .map(|extra| extra.partition_of.as_str())
            .unwrap_or("")
    }

    pub fn set_partition_of(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.partition_of = value.into();
        }
    }

    pub fn partition_of_external(&self) -> bool {
        self.extra()
            .is_some_and(|extra| extra.partition_of_external)
    }

    pub fn set_partition_of_external(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.partition_of_external = value;
        }
    }

    pub fn partition_bound(&self) -> &str {
        self.extra()
            .map(|extra| extra.partition_bound.as_str())
            .unwrap_or("")
    }

    pub fn set_partition_bound(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.partition_bound = value.into();
        }
    }

    pub fn is_default_partition(&self) -> bool {
        self.extra().is_some_and(|extra| extra.is_default_partition)
    }

    pub fn set_is_default_partition(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.is_default_partition = value;
        }
    }

    pub fn apply_is_default_partition(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.is_default_partition = value;
            if value {
                extra.partition_bound = "DEFAULT".to_string();
            } else if extra.partition_bound == "DEFAULT" {
                extra.partition_bound = "FOR VALUES FROM (0) TO (100)".to_string();
            }
        }
    }

    pub fn permissive(&self) -> bool {
        self.extra().is_some_and(|extra| extra.permissive)
    }

    pub fn set_permissive(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.permissive = value;
        }
    }

    pub fn policy_command(&self) -> &str {
        self.extra()
            .map(|extra| extra.policy_command.as_str())
            .unwrap_or("all")
    }

    pub fn set_policy_command(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.policy_command = value.into();
        }
    }

    pub fn role_count(&self) -> usize {
        self.extra().map(|extra| extra.roles.len()).unwrap_or(0)
    }

    pub fn role(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.roles.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_role(&mut self, index: usize, value: impl Into<String>) {
        if let Some(role) = self
            .extra_mut()
            .and_then(|extra| extra.roles.get_mut(index))
        {
            *role = value.into();
        }
    }

    pub fn add_role(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.roles.push(String::new());
        }
    }

    pub fn remove_role(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.roles.len()
        {
            extra.roles.remove(index);
        }
    }

    pub fn using_expression(&self) -> &str {
        self.extra()
            .map(|extra| extra.using_expression.as_str())
            .unwrap_or("")
    }

    pub fn set_using_expression(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.using_expression = value.into();
        }
    }

    pub fn with_check_expression(&self) -> &str {
        self.extra()
            .map(|extra| extra.with_check_expression.as_str())
            .unwrap_or("")
    }

    pub fn set_with_check_expression(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.with_check_expression = value.into();
        }
    }

    pub fn check_option(&self) -> &str {
        self.extra()
            .map(|extra| extra.check_option.as_str())
            .unwrap_or("")
    }

    pub fn set_check_option(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.check_option = value.into();
        }
    }

    pub fn security_barrier(&self) -> bool {
        self.extra().is_some_and(|extra| extra.security_barrier)
    }

    pub fn set_security_barrier(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.security_barrier = value;
        }
    }

    pub fn security_invoker(&self) -> bool {
        self.extra().is_some_and(|extra| extra.security_invoker)
    }

    pub fn set_security_invoker(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.security_invoker = value;
        }
    }

    pub fn populated(&self) -> bool {
        self.extra().is_some_and(|extra| extra.populated)
    }

    pub fn set_populated(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.populated = value;
        }
    }

    pub fn language(&self) -> &str {
        self.extra()
            .map(|extra| extra.language.as_str())
            .unwrap_or("sql")
    }

    pub fn set_language(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.language = value.into();
        }
    }

    pub fn volatility(&self) -> &str {
        self.extra()
            .map(|extra| extra.volatility.as_str())
            .unwrap_or("volatile")
    }

    pub fn set_volatility(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.volatility = value.into();
        }
    }

    pub fn routine_security(&self) -> &str {
        self.extra()
            .map(|extra| extra.routine_security.as_str())
            .unwrap_or("invoker")
    }

    pub fn set_routine_security(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.routine_security = value.into();
        }
    }

    pub fn returns_set(&self) -> bool {
        self.extra().is_some_and(|extra| extra.returns_set)
    }

    pub fn set_returns_set(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.returns_set = value;
        }
    }

    pub fn strict(&self) -> bool {
        self.extra().is_some_and(|extra| extra.strict)
    }

    pub fn set_strict(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.strict = value;
        }
    }

    pub fn parallel_safety(&self) -> &str {
        self.extra()
            .map(|extra| extra.parallel_safety.as_str())
            .unwrap_or("unsafe")
    }

    pub fn set_parallel_safety(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.parallel_safety = value.into();
        }
    }

    pub fn leakproof(&self) -> bool {
        self.extra().is_some_and(|extra| extra.leakproof)
    }

    pub fn set_leakproof(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.leakproof = value;
        }
    }

    pub fn estimated_cost(&self) -> &str {
        self.extra()
            .map(|extra| extra.estimated_cost.as_str())
            .unwrap_or("100")
    }

    pub fn set_estimated_cost(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.estimated_cost = value.into();
        }
    }

    pub fn estimated_rows(&self) -> &str {
        self.extra()
            .map(|extra| extra.estimated_rows.as_str())
            .unwrap_or("0")
    }

    pub fn set_estimated_rows(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.estimated_rows = value.into();
        }
    }

    pub fn trigger_timing(&self) -> &str {
        self.extra()
            .map(|extra| extra.timing.as_str())
            .unwrap_or("after")
    }

    pub fn set_trigger_timing(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.timing = value.into();
        }
    }

    pub fn trigger_level(&self) -> &str {
        self.extra()
            .map(|extra| extra.level.as_str())
            .unwrap_or("row")
    }

    pub fn set_trigger_level(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.level = value.into();
        }
    }

    pub fn trigger_function(&self) -> &str {
        self.extra()
            .map(|extra| extra.trigger_function.as_str())
            .unwrap_or("")
    }

    pub fn set_trigger_function(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.trigger_function = value.into();
        }
    }

    pub fn trigger_function_external(&self) -> bool {
        self.extra()
            .is_some_and(|extra| extra.trigger_function_external)
    }

    pub fn set_trigger_function_external(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.trigger_function_external = value;
        }
    }

    pub fn when_expression(&self) -> &str {
        self.extra()
            .map(|extra| extra.when_expression.as_str())
            .unwrap_or("")
    }

    pub fn set_when_expression(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.when_expression = value.into();
        }
    }

    pub fn old_transition_table_name(&self) -> &str {
        self.extra()
            .map(|extra| extra.old_transition.as_str())
            .unwrap_or("")
    }

    pub fn set_old_transition_table_name(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.old_transition = value.into();
        }
    }

    pub fn new_transition_table_name(&self) -> &str {
        self.extra()
            .map(|extra| extra.new_transition.as_str())
            .unwrap_or("")
    }

    pub fn set_new_transition_table_name(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.new_transition = value.into();
        }
    }

    pub fn trigger_enabled(&self) -> bool {
        self.extra().is_some_and(|extra| extra.enabled)
    }

    pub fn set_trigger_enabled(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.enabled = value;
        }
    }

    pub fn is_constraint_trigger(&self) -> bool {
        self.extra()
            .is_some_and(|extra| extra.is_constraint_trigger)
    }

    pub fn set_is_constraint_trigger(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.is_constraint_trigger = value;
        }
    }

    pub fn constraint_table(&self) -> &str {
        self.extra()
            .map(|extra| extra.constraint_table.as_str())
            .unwrap_or("")
    }

    pub fn set_constraint_table(&mut self, value: impl Into<String>) {
        if let Some(extra) = self.extra_mut() {
            extra.constraint_table = value.into();
        }
    }

    pub fn constraint_table_external(&self) -> bool {
        self.extra()
            .is_some_and(|extra| extra.constraint_table_external)
    }

    pub fn set_constraint_table_external(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.constraint_table_external = value;
        }
    }

    pub fn event_insert(&self) -> bool {
        self.extra().is_some_and(|extra| extra.event_insert)
    }

    pub fn set_event_insert(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.event_insert = value;
        }
    }

    pub fn event_update(&self) -> bool {
        self.extra().is_some_and(|extra| extra.event_update)
    }

    pub fn set_event_update(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.event_update = value;
        }
    }

    pub fn event_delete(&self) -> bool {
        self.extra().is_some_and(|extra| extra.event_delete)
    }

    pub fn set_event_delete(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.event_delete = value;
        }
    }

    pub fn event_truncate(&self) -> bool {
        self.extra().is_some_and(|extra| extra.event_truncate)
    }

    pub fn set_event_truncate(&mut self, value: bool) {
        if let Some(extra) = self.extra_mut() {
            extra.event_truncate = value;
        }
    }

    pub fn dependency_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.dependencies.len())
            .unwrap_or(0)
    }

    pub fn dependency_qualified_name(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.dependencies.get(index))
            .map(|dependency| dependency.qualified_name.as_str())
            .unwrap_or("")
    }

    pub fn set_dependency_qualified_name(&mut self, index: usize, value: impl Into<String>) {
        if let Some(dependency) = self
            .extra_mut()
            .and_then(|extra| extra.dependencies.get_mut(index))
        {
            dependency.qualified_name = value.into();
        }
    }

    pub fn dependency_external(&self, index: usize) -> bool {
        self.extra()
            .and_then(|extra| extra.dependencies.get(index))
            .is_some_and(|dependency| dependency.external)
    }

    pub fn set_dependency_external(&mut self, index: usize, value: bool) {
        if let Some(dependency) = self
            .extra_mut()
            .and_then(|extra| extra.dependencies.get_mut(index))
        {
            dependency.external = value;
        }
    }

    pub fn add_dependency(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.dependencies.push(DependencyDraft {
                qualified_name: String::new(),
                external: false,
            });
        }
    }

    pub fn remove_dependency(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.dependencies.len()
        {
            extra.dependencies.remove(index);
        }
    }

    pub fn argument_count(&self) -> usize {
        self.extra().map(|extra| extra.arguments.len()).unwrap_or(0)
    }

    pub fn argument_name(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.arguments.get(index))
            .map(|argument| argument.name.as_str())
            .unwrap_or("")
    }

    pub fn set_argument_name(&mut self, index: usize, value: impl Into<String>) {
        if let Some(argument) = self
            .extra_mut()
            .and_then(|extra| extra.arguments.get_mut(index))
        {
            argument.name = value.into();
        }
    }

    pub fn argument_data_type(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.arguments.get(index))
            .map(|argument| argument.data_type.as_str())
            .unwrap_or("")
    }

    pub fn set_argument_data_type(&mut self, index: usize, value: impl Into<String>) {
        if let Some(argument) = self
            .extra_mut()
            .and_then(|extra| extra.arguments.get_mut(index))
        {
            argument.data_type = value.into();
        }
    }

    pub fn argument_mode(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.arguments.get(index))
            .map(|argument| argument.mode.as_str())
            .unwrap_or("in")
    }

    pub fn set_argument_mode(&mut self, index: usize, value: impl Into<String>) {
        if let Some(argument) = self
            .extra_mut()
            .and_then(|extra| extra.arguments.get_mut(index))
        {
            argument.mode = value.into();
        }
    }

    pub fn argument_default_expression(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.arguments.get(index))
            .map(|argument| argument.default_expression.as_str())
            .unwrap_or("")
    }

    pub fn set_argument_default_expression(&mut self, index: usize, value: impl Into<String>) {
        if let Some(argument) = self
            .extra_mut()
            .and_then(|extra| extra.arguments.get_mut(index))
        {
            argument.default_expression = value.into();
        }
    }

    pub fn add_argument(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.arguments.push(ArgumentDraft::new_default());
        }
    }

    pub fn remove_argument(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.arguments.len()
        {
            extra.arguments.remove(index);
        }
    }

    pub fn config_parameter_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.config_parameters.len())
            .unwrap_or(0)
    }

    pub fn config_parameter(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.config_parameters.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_config_parameter(&mut self, index: usize, value: impl Into<String>) {
        if let Some(parameter) = self
            .extra_mut()
            .and_then(|extra| extra.config_parameters.get_mut(index))
        {
            *parameter = value.into();
        }
    }

    pub fn add_config_parameter(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.config_parameters.push(String::new());
        }
    }

    pub fn remove_config_parameter(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.config_parameters.len()
        {
            extra.config_parameters.remove(index);
        }
    }

    pub fn trigger_argument_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.trigger_arguments.len())
            .unwrap_or(0)
    }

    pub fn trigger_argument(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.trigger_arguments.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_trigger_argument(&mut self, index: usize, value: impl Into<String>) {
        if let Some(argument) = self
            .extra_mut()
            .and_then(|extra| extra.trigger_arguments.get_mut(index))
        {
            *argument = value.into();
        }
    }

    pub fn add_trigger_argument(&mut self) {
        if let Some(extra) = self.extra_mut() {
            extra.trigger_arguments.push(String::new());
        }
    }

    pub fn remove_trigger_argument(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.trigger_arguments.len()
        {
            extra.trigger_arguments.remove(index);
        }
    }

    pub fn update_of_enabled(&self) -> bool {
        self.extra().is_some_and(|extra| extra.update_of_enabled)
    }

    /// Kind-switch for trigger `UPDATE OF` columns: injects a default
    /// parent column when enabling an empty list.
    pub fn apply_update_of_enabled(&mut self, enabled: bool) {
        let column = self.default_picker_column();
        let Some(extra) = self.extra_mut() else {
            return;
        };
        extra.update_of_enabled = enabled;
        if enabled && extra.update_of_columns.is_empty() {
            extra.update_of_columns.push(column);
        }
    }

    pub fn update_of_column_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.update_of_columns.len())
            .unwrap_or(0)
    }

    pub fn update_of_column(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.update_of_columns.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_update_of_column(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self
            .extra_mut()
            .and_then(|extra| extra.update_of_columns.get_mut(index))
        {
            *column = value.into();
        }
    }

    pub fn add_update_of_column(&mut self) {
        let column = self.default_picker_column();
        if let Some(extra) = self.extra_mut() {
            extra.update_of_columns.push(column);
            extra.update_of_enabled = true;
        }
    }

    pub fn remove_update_of_column(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.update_of_columns.len()
        {
            extra.update_of_columns.remove(index);
        }
    }

    pub fn mat_view_index_count(&self) -> usize {
        self.extra()
            .map(|extra| extra.matview_indexes.len())
            .unwrap_or(0)
    }

    pub fn mat_view_index_name(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.matview_indexes.get(index))
            .map(|draft| draft.name.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_name(&mut self, index: usize, value: impl Into<String>) {
        if let Some(draft) = self
            .extra_mut()
            .and_then(|extra| extra.matview_indexes.get_mut(index))
        {
            draft.name = value.into();
        }
    }

    pub fn mat_view_index_unique(&self, index: usize) -> bool {
        self.extra()
            .and_then(|extra| extra.matview_indexes.get(index))
            .is_some_and(|draft| draft.unique)
    }

    pub fn set_mat_view_index_unique(&mut self, index: usize, value: bool) {
        if let Some(draft) = self
            .extra_mut()
            .and_then(|extra| extra.matview_indexes.get_mut(index))
        {
            draft.unique = value;
        }
    }

    pub fn mat_view_index_method(&self, index: usize) -> &str {
        self.extra()
            .and_then(|extra| extra.matview_indexes.get(index))
            .map(|draft| draft.method.as_str())
            .unwrap_or("btree")
    }

    pub fn set_mat_view_index_method(&mut self, index: usize, value: impl Into<String>) {
        if let Some(draft) = self
            .extra_mut()
            .and_then(|extra| extra.matview_indexes.get_mut(index))
        {
            draft.method = value.into();
        }
    }

    pub fn add_mat_view_index(&mut self) {
        self.draft_seq += 1;
        let seq = self.draft_seq;
        let column = self.default_picker_column();
        if let Some(extra) = self.extra_mut() {
            extra
                .matview_indexes
                .push(MatViewIndexDraft::from_index(&default_btree_index(
                    seq, &column,
                )));
        }
    }

    pub fn remove_mat_view_index(&mut self, index: usize) {
        if let Some(extra) = self.extra_mut()
            && index < extra.matview_indexes.len()
        {
            extra.matview_indexes.remove(index);
        }
    }

    pub fn mat_view_index_column_count(&self, index: usize) -> usize {
        self.mat_view_index(index)
            .map(|draft| draft.columns.len())
            .unwrap_or(0)
    }

    pub fn add_mat_view_index_column(&mut self, index: usize) {
        let column = self.default_picker_column();
        if let Some(draft) = self.mat_view_index_mut(index) {
            draft.columns.push(IndexElementDraft::new_column(column));
        }
    }

    pub fn remove_mat_view_index_column(&mut self, index: usize, column: usize) {
        if let Some(draft) = self.mat_view_index_mut(index)
            && column < draft.columns.len()
        {
            draft.columns.remove(column);
        }
    }

    pub fn mat_view_index_column_uses_expression(&self, index: usize, column: usize) -> bool {
        self.mat_view_index_element(index, column)
            .is_some_and(|element| element.uses_expression)
    }

    pub fn set_mat_view_index_column_uses_expression(
        &mut self,
        index: usize,
        column: usize,
        uses_expression: bool,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.uses_expression = uses_expression;
        }
    }

    pub fn mat_view_index_column_name(&self, index: usize, column: usize) -> &str {
        self.mat_view_index_element(index, column)
            .map(|element| element.column.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_column_name(
        &mut self,
        index: usize,
        column: usize,
        name: impl Into<String>,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.column = name.into();
        }
    }

    pub fn mat_view_index_column_expression(&self, index: usize, column: usize) -> &str {
        self.mat_view_index_element(index, column)
            .map(|element| element.expression.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_column_expression(
        &mut self,
        index: usize,
        column: usize,
        value: impl Into<String>,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.expression = value.into();
        }
    }

    pub fn mat_view_index_column_operator_class(&self, index: usize, column: usize) -> &str {
        self.mat_view_index_element(index, column)
            .map(|element| element.operator_class.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_column_operator_class(
        &mut self,
        index: usize,
        column: usize,
        value: impl Into<String>,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.operator_class = value.into();
        }
    }

    pub fn mat_view_index_column_operator_class_parameters(
        &self,
        index: usize,
        column: usize,
    ) -> &str {
        self.mat_view_index_element(index, column)
            .map(|element| element.operator_class_parameters.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_column_operator_class_parameters(
        &mut self,
        index: usize,
        column: usize,
        value: impl Into<String>,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.operator_class_parameters = value.into();
        }
    }

    pub fn mat_view_index_column_sort_order(&self, index: usize, column: usize) -> &str {
        self.mat_view_index_element(index, column)
            .map(|element| element.sort_order.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_column_sort_order(
        &mut self,
        index: usize,
        column: usize,
        value: impl Into<String>,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.sort_order = value.into();
        }
    }

    pub fn mat_view_index_column_nulls_order(&self, index: usize, column: usize) -> &str {
        self.mat_view_index_element(index, column)
            .map(|element| element.nulls_order.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_column_nulls_order(
        &mut self,
        index: usize,
        column: usize,
        value: impl Into<String>,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.nulls_order = value.into();
        }
    }

    pub fn mat_view_index_column_collation(&self, index: usize, column: usize) -> &str {
        self.mat_view_index_element(index, column)
            .map(|element| element.collation.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_column_collation(
        &mut self,
        index: usize,
        column: usize,
        value: impl Into<String>,
    ) {
        if let Some(element) = self.mat_view_index_element_mut(index, column) {
            element.collation = value.into();
        }
    }

    pub fn mat_view_index_include_count(&self, index: usize) -> usize {
        self.mat_view_index(index)
            .map(|draft| draft.include.len())
            .unwrap_or(0)
    }

    pub fn mat_view_index_include(&self, index: usize, include: usize) -> &str {
        self.mat_view_index(index)
            .and_then(|draft| draft.include.get(include))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_mat_view_index_include(
        &mut self,
        index: usize,
        include: usize,
        name: impl Into<String>,
    ) {
        if let Some(slot) = self
            .mat_view_index_mut(index)
            .and_then(|draft| draft.include.get_mut(include))
        {
            *slot = name.into();
        }
    }

    pub fn add_mat_view_index_include(&mut self, index: usize) {
        let column = self.default_picker_column();
        if let Some(draft) = self.mat_view_index_mut(index) {
            draft.include.push(column);
        }
    }

    pub fn remove_mat_view_index_include(&mut self, index: usize, include: usize) {
        if let Some(draft) = self.mat_view_index_mut(index)
            && include < draft.include.len()
        {
            draft.include.remove(include);
        }
    }

    pub fn mat_view_index_nulls_not_distinct(&self, index: usize) -> bool {
        self.mat_view_index(index)
            .is_some_and(|draft| draft.nulls_not_distinct)
    }

    pub fn set_mat_view_index_nulls_not_distinct(&mut self, index: usize, value: bool) {
        if let Some(draft) = self.mat_view_index_mut(index) {
            draft.nulls_not_distinct = value;
        }
    }

    pub fn mat_view_index_predicate(&self, index: usize) -> &str {
        self.mat_view_index(index)
            .map(|draft| draft.predicate.as_str())
            .unwrap_or("")
    }

    pub fn set_mat_view_index_predicate(&mut self, index: usize, value: impl Into<String>) {
        if let Some(draft) = self.mat_view_index_mut(index) {
            draft.predicate = value.into();
        }
    }

    fn mat_view_index(&self, index: usize) -> Option<&MatViewIndexDraft> {
        self.extra()
            .and_then(|extra| extra.matview_indexes.get(index))
    }

    fn mat_view_index_mut(&mut self, index: usize) -> Option<&mut MatViewIndexDraft> {
        self.extra_mut()
            .and_then(|extra| extra.matview_indexes.get_mut(index))
    }

    fn mat_view_index_element(&self, index: usize, column: usize) -> Option<&IndexElementDraft> {
        self.mat_view_index(index)
            .and_then(|draft| draft.columns.get(column))
    }

    fn mat_view_index_element_mut(
        &mut self,
        index: usize,
        column: usize,
    ) -> Option<&mut IndexElementDraft> {
        self.mat_view_index_mut(index)
            .and_then(|draft| draft.columns.get_mut(column))
    }

    pub fn constraint_kind(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.kind.as_str())
            .unwrap_or("primaryKey")
    }

    pub fn set_constraint_kind(&mut self, kind: &str) {
        let normalized = match kind {
            "unique" | "foreignKey" | "check" | "exclusion" => kind.to_string(),
            _ => "primaryKey".to_string(),
        };
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        let kind_changed = pending.constraint_index.kind != normalized;
        pending.constraint_index.kind = normalized;
        if !kind_changed {
            return;
        }
        match pending.constraint_index.kind.as_str() {
            "foreignKey" => {
                if pending.constraint_index.referenced_columns.is_empty() {
                    pending.constraint_index.referenced_columns =
                        pending.constraint_index.columns.clone();
                    if pending.constraint_index.referenced_columns.is_empty() {
                        pending
                            .constraint_index
                            .referenced_columns
                            .push(String::new());
                    }
                }
            }
            "check" => {}
            "exclusion" => {
                if pending.constraint_index.using.is_empty()
                    || pending.constraint_index.using == "btree"
                {
                    pending.constraint_index.using = "gist".to_string();
                }
                if pending.constraint_index.elements.is_empty() {
                    let column = pending
                        .constraint_index
                        .columns
                        .first()
                        .cloned()
                        .unwrap_or_default();
                    pending
                        .constraint_index
                        .elements
                        .push(IndexElementDraft::new_column(column));
                }
            }
            _ => {}
        }
        if matches!(
            pending.constraint_index.kind.as_str(),
            "primaryKey" | "unique" | "foreignKey"
        ) && pending.constraint_index.columns.is_empty()
        {
            pending.constraint_index.columns.push(String::new());
        }
    }

    pub fn constraint_column_count(&self) -> usize {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.columns.len())
            .unwrap_or(0)
    }

    pub fn constraint_column(&self, index: usize) -> &str {
        self.pending
            .as_ref()
            .and_then(|pending| pending.constraint_index.columns.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_constraint_column(&mut self, index: usize, name: impl Into<String>) {
        if let Some(column) = self
            .pending
            .as_mut()
            .and_then(|pending| pending.constraint_index.columns.get_mut(index))
        {
            *column = name.into();
        }
    }

    pub fn add_constraint_column(&mut self) {
        let column = self.default_picker_column();
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.columns.push(column);
        }
    }

    pub fn remove_constraint_column(&mut self, index: usize) {
        if let Some(pending) = self.pending.as_mut()
            && index < pending.constraint_index.columns.len()
        {
            pending.constraint_index.columns.remove(index);
        }
    }

    pub fn constraint_include_count(&self) -> usize {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.include.len())
            .unwrap_or(0)
    }

    pub fn constraint_include(&self, index: usize) -> &str {
        self.pending
            .as_ref()
            .and_then(|pending| pending.constraint_index.include.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_constraint_include(&mut self, index: usize, name: impl Into<String>) {
        if let Some(column) = self
            .pending
            .as_mut()
            .and_then(|pending| pending.constraint_index.include.get_mut(index))
        {
            *column = name.into();
        }
    }

    pub fn add_constraint_include(&mut self) {
        let column = self.default_picker_column();
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.include.push(column);
        }
    }

    pub fn remove_constraint_include(&mut self, index: usize) {
        if let Some(pending) = self.pending.as_mut()
            && index < pending.constraint_index.include.len()
        {
            pending.constraint_index.include.remove(index);
        }
    }

    pub fn deferrable(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.constraint_index.deferrable)
    }

    pub fn set_deferrable(&mut self, deferrable: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.deferrable = deferrable;
            if !deferrable {
                pending.constraint_index.initially_deferred = false;
            }
        }
    }

    pub fn initially_deferred(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.constraint_index.initially_deferred)
    }

    pub fn set_initially_deferred(&mut self, initially_deferred: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.initially_deferred = initially_deferred;
        }
    }

    pub fn nulls_not_distinct(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.constraint_index.nulls_not_distinct)
    }

    pub fn set_nulls_not_distinct(&mut self, value: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.nulls_not_distinct = value;
        }
    }

    pub fn referenced_table(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.referenced_table.as_str())
            .unwrap_or("")
    }

    pub fn set_referenced_table(&mut self, value: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.referenced_table = value.into();
        }
    }

    pub fn referenced_external(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.constraint_index.referenced_external)
    }

    pub fn set_referenced_external(&mut self, value: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.referenced_external = value;
        }
    }

    pub fn referenced_column_count(&self) -> usize {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.referenced_columns.len())
            .unwrap_or(0)
    }

    pub fn referenced_column(&self, index: usize) -> &str {
        self.pending
            .as_ref()
            .and_then(|pending| pending.constraint_index.referenced_columns.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_referenced_column(&mut self, index: usize, name: impl Into<String>) {
        if let Some(column) = self
            .pending
            .as_mut()
            .and_then(|pending| pending.constraint_index.referenced_columns.get_mut(index))
        {
            *column = name.into();
        }
    }

    pub fn add_referenced_column(&mut self) {
        let column = self.default_picker_column();
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.referenced_columns.push(column);
        }
    }

    pub fn remove_referenced_column(&mut self, index: usize) {
        if let Some(pending) = self.pending.as_mut()
            && index < pending.constraint_index.referenced_columns.len()
        {
            pending.constraint_index.referenced_columns.remove(index);
        }
    }

    pub fn on_delete(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.on_delete.as_str())
            .unwrap_or("noAction")
    }

    pub fn set_on_delete(&mut self, value: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.on_delete = value.into();
        }
    }

    pub fn on_delete_set_column_count(&self) -> usize {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.on_delete_set_columns.len())
            .unwrap_or(0)
    }

    pub fn on_delete_set_column(&self, index: usize) -> &str {
        self.pending
            .as_ref()
            .and_then(|pending| pending.constraint_index.on_delete_set_columns.get(index))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_on_delete_set_column(&mut self, index: usize, name: impl Into<String>) {
        if let Some(column) = self.pending.as_mut().and_then(|pending| {
            pending
                .constraint_index
                .on_delete_set_columns
                .get_mut(index)
        }) {
            *column = name.into();
        }
    }

    pub fn add_on_delete_set_column(&mut self) {
        let column = self.default_picker_column();
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.on_delete_set_columns.push(column);
        }
    }

    pub fn remove_on_delete_set_column(&mut self, index: usize) {
        if let Some(pending) = self.pending.as_mut()
            && index < pending.constraint_index.on_delete_set_columns.len()
        {
            pending.constraint_index.on_delete_set_columns.remove(index);
        }
    }

    pub fn on_update(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.on_update.as_str())
            .unwrap_or("noAction")
    }

    pub fn set_on_update(&mut self, value: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.on_update = value.into();
        }
    }

    pub fn match_type(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.match_type.as_str())
            .unwrap_or("simple")
    }

    pub fn set_match_type(&mut self, value: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.match_type = value.into();
        }
    }

    pub fn not_valid(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.constraint_index.not_valid)
    }

    pub fn set_not_valid(&mut self, value: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.not_valid = value;
        }
    }

    pub fn check_expression(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.expression.as_str())
            .unwrap_or("")
    }

    pub fn set_check_expression(&mut self, value: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.expression = value.into();
        }
    }

    pub fn no_inherit(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.constraint_index.no_inherit)
    }

    pub fn set_no_inherit(&mut self, value: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.no_inherit = value;
        }
    }

    pub fn access_method(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.using.as_str())
            .unwrap_or("btree")
    }

    pub fn set_access_method(&mut self, value: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.using = value.into();
        }
    }

    pub fn predicate(&self) -> &str {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.predicate.as_str())
            .unwrap_or("")
    }

    pub fn set_predicate(&mut self, value: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.predicate = value.into();
        }
    }

    pub fn index_unique(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.constraint_index.unique)
    }

    pub fn set_index_unique(&mut self, value: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.constraint_index.unique = value;
        }
    }

    pub fn exclusion_element_count(&self) -> usize {
        self.element_count()
    }

    pub fn index_column_count(&self) -> usize {
        self.element_count()
    }

    pub fn add_exclusion_element(&mut self) {
        self.add_element();
    }

    pub fn remove_exclusion_element(&mut self, index: usize) {
        self.remove_element(index);
    }

    pub fn add_index_column(&mut self) {
        self.add_element();
    }

    pub fn remove_index_column(&mut self, index: usize) {
        self.remove_element(index);
    }

    pub fn index_include_count(&self) -> usize {
        self.constraint_include_count()
    }

    pub fn index_include(&self, index: usize) -> &str {
        self.constraint_include(index)
    }

    pub fn set_index_include(&mut self, index: usize, name: impl Into<String>) {
        self.set_constraint_include(index, name);
    }

    pub fn add_index_include(&mut self) {
        self.add_constraint_include();
    }

    pub fn remove_index_include(&mut self, index: usize) {
        self.remove_constraint_include(index);
    }

    pub fn index_column_uses_expression(&self, index: usize) -> bool {
        self.element(index)
            .is_some_and(|element| element.uses_expression)
    }

    pub fn set_index_column_uses_expression(&mut self, index: usize, uses_expression: bool) {
        if let Some(element) = self.element_mut(index) {
            element.uses_expression = uses_expression;
        }
    }

    pub fn exclusion_element_uses_expression(&self, index: usize) -> bool {
        self.index_column_uses_expression(index)
    }

    pub fn set_exclusion_element_uses_expression(&mut self, index: usize, uses_expression: bool) {
        self.set_index_column_uses_expression(index, uses_expression);
    }

    pub fn index_column_name(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.column.as_str())
            .unwrap_or("")
    }

    pub fn set_index_column_name(&mut self, index: usize, name: impl Into<String>) {
        if let Some(element) = self.element_mut(index) {
            element.column = name.into();
        }
    }

    pub fn exclusion_element_column(&self, index: usize) -> &str {
        self.index_column_name(index)
    }

    pub fn set_exclusion_element_column(&mut self, index: usize, name: impl Into<String>) {
        self.set_index_column_name(index, name);
    }

    pub fn index_column_expression(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.expression.as_str())
            .unwrap_or("")
    }

    pub fn set_index_column_expression(&mut self, index: usize, value: impl Into<String>) {
        if let Some(element) = self.element_mut(index) {
            element.expression = value.into();
        }
    }

    pub fn exclusion_element_expression(&self, index: usize) -> &str {
        self.index_column_expression(index)
    }

    pub fn set_exclusion_element_expression(&mut self, index: usize, value: impl Into<String>) {
        self.set_index_column_expression(index, value);
    }

    pub fn index_column_operator_class(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.operator_class.as_str())
            .unwrap_or("")
    }

    pub fn set_index_column_operator_class(&mut self, index: usize, value: impl Into<String>) {
        if let Some(element) = self.element_mut(index) {
            element.operator_class = value.into();
        }
    }

    pub fn exclusion_element_operator_class(&self, index: usize) -> &str {
        self.index_column_operator_class(index)
    }

    pub fn set_exclusion_element_operator_class(&mut self, index: usize, value: impl Into<String>) {
        self.set_index_column_operator_class(index, value);
    }

    pub fn index_column_operator_class_parameters(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.operator_class_parameters.as_str())
            .unwrap_or("")
    }

    pub fn set_index_column_operator_class_parameters(
        &mut self,
        index: usize,
        value: impl Into<String>,
    ) {
        if let Some(element) = self.element_mut(index) {
            element.operator_class_parameters = value.into();
        }
    }

    pub fn exclusion_element_operator_class_parameters(&self, index: usize) -> &str {
        self.index_column_operator_class_parameters(index)
    }

    pub fn set_exclusion_element_operator_class_parameters(
        &mut self,
        index: usize,
        value: impl Into<String>,
    ) {
        self.set_index_column_operator_class_parameters(index, value);
    }

    pub fn index_column_sort_order(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.sort_order.as_str())
            .unwrap_or("")
    }

    pub fn set_index_column_sort_order(&mut self, index: usize, value: impl Into<String>) {
        if let Some(element) = self.element_mut(index) {
            element.sort_order = value.into();
        }
    }

    pub fn exclusion_element_sort_order(&self, index: usize) -> &str {
        self.index_column_sort_order(index)
    }

    pub fn set_exclusion_element_sort_order(&mut self, index: usize, value: impl Into<String>) {
        self.set_index_column_sort_order(index, value);
    }

    pub fn index_column_nulls_order(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.nulls_order.as_str())
            .unwrap_or("")
    }

    pub fn set_index_column_nulls_order(&mut self, index: usize, value: impl Into<String>) {
        if let Some(element) = self.element_mut(index) {
            element.nulls_order = value.into();
        }
    }

    pub fn exclusion_element_nulls_order(&self, index: usize) -> &str {
        self.index_column_nulls_order(index)
    }

    pub fn set_exclusion_element_nulls_order(&mut self, index: usize, value: impl Into<String>) {
        self.set_index_column_nulls_order(index, value);
    }

    pub fn index_column_collation(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.collation.as_str())
            .unwrap_or("")
    }

    pub fn set_index_column_collation(&mut self, index: usize, value: impl Into<String>) {
        if let Some(element) = self.element_mut(index) {
            element.collation = value.into();
        }
    }

    pub fn exclusion_element_collation(&self, index: usize) -> &str {
        self.index_column_collation(index)
    }

    pub fn set_exclusion_element_collation(&mut self, index: usize, value: impl Into<String>) {
        self.set_index_column_collation(index, value);
    }

    pub fn exclusion_element_operator(&self, index: usize) -> &str {
        self.element(index)
            .map(|element| element.operator.as_str())
            .unwrap_or("")
    }

    pub fn set_exclusion_element_operator(&mut self, index: usize, value: impl Into<String>) {
        if let Some(element) = self.element_mut(index) {
            element.operator = value.into();
        }
    }

    /// Loads a view-like SQL body into the session without applying.
    /// Later view editors own the full draft; the shared field only
    /// needs the body string stored as-is.
    pub fn load_sql_body(&mut self, sql_body: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.sql_body = sql_body.into();
        }
    }

    pub fn add_column(&mut self) {
        if self.pending.is_none() {
            return;
        }
        self.draft_seq += 1;
        let draft = ColumnDraft::new_default(self.draft_seq);
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        pending.column_drafts.push(draft);
        if pending.selected_column.is_empty() {
            pending.selected_column = pending
                .column_drafts
                .last()
                .map(|column| column.name.clone())
                .unwrap_or_default();
        }
    }

    pub fn remove_column(&mut self, index: usize) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        if index < pending.column_drafts.len() {
            pending.column_drafts.remove(index);
        }
    }

    pub fn column_name(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.name.as_str())
            .unwrap_or("")
    }

    pub fn set_column_name(&mut self, index: usize, name: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.name = name.into();
        }
    }

    pub fn column_data_type(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.data_type.as_str())
            .unwrap_or("")
    }

    pub fn set_column_data_type(&mut self, index: usize, data_type: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.data_type = data_type.into();
        }
    }

    pub fn column_collation(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.collation.as_str())
            .unwrap_or("")
    }

    pub fn set_column_collation(&mut self, index: usize, collation: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.collation = collation.into();
        }
    }

    pub fn column_not_null(&self, index: usize) -> bool {
        self.column_draft(index).is_some_and(|c| c.not_null)
    }

    pub fn set_column_not_null(&mut self, index: usize, not_null: bool) {
        if let Some(column) = self.column_draft_mut(index) {
            column.not_null = not_null;
        }
    }

    pub fn column_comment(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.comment.as_str())
            .unwrap_or("")
    }

    pub fn set_column_comment(&mut self, index: usize, comment: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.comment = comment.into();
        }
    }

    pub fn column_default_expression(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.default_expression.as_str())
            .unwrap_or("")
    }

    pub fn set_column_default_expression(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.default_expression = value.into();
        }
    }

    pub fn column_identity_generation(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.identity_generation.as_str())
            .unwrap_or("")
    }

    pub fn set_column_identity_generation(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_generation = value.into();
        }
    }

    pub fn column_generated_expression(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.generated_expression.as_str())
            .unwrap_or("")
    }

    pub fn set_column_generated_expression(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.generated_expression = value.into();
        }
    }

    pub fn column_generation_kind(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.generation_kind.as_str())
            .unwrap_or("none")
    }

    pub fn set_column_generation_kind(&mut self, index: usize, kind: &str) {
        let Some(column) = self.column_draft_mut(index) else {
            return;
        };
        column.generation_kind = match kind {
            "default" | "identity" | "generated" => kind.to_string(),
            _ => "none".to_string(),
        };
        match column.generation_kind.as_str() {
            "default" => {
                column.identity_generation.clear();
                column.generated_expression.clear();
            }
            "identity" => {
                column.default_expression.clear();
                column.generated_expression.clear();
                if column.identity_generation.is_empty() {
                    column.identity_generation = "always".to_string();
                }
            }
            "generated" => {
                column.default_expression.clear();
                column.identity_generation.clear();
            }
            _ => {
                column.default_expression.clear();
                column.identity_generation.clear();
                column.generated_expression.clear();
            }
        }
    }

    pub fn column_identity_sequence_data_type(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.identity_data_type.as_str())
            .unwrap_or("")
    }

    pub fn set_column_identity_sequence_data_type(
        &mut self,
        index: usize,
        value: impl Into<String>,
    ) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_data_type = value.into();
        }
    }

    pub fn column_identity_sequence_unlogged(&self, index: usize) -> bool {
        self.column_draft(index)
            .is_some_and(|c| c.identity_unlogged)
    }

    pub fn set_column_identity_sequence_unlogged(&mut self, index: usize, unlogged: bool) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_unlogged = unlogged;
        }
    }

    pub fn column_identity_sequence_start(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.identity_start.as_str())
            .unwrap_or("")
    }

    pub fn set_column_identity_sequence_start(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_start = value.into();
        }
    }

    pub fn column_identity_sequence_increment(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.identity_increment.as_str())
            .unwrap_or("")
    }

    pub fn set_column_identity_sequence_increment(
        &mut self,
        index: usize,
        value: impl Into<String>,
    ) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_increment = value.into();
        }
    }

    pub fn column_identity_sequence_min(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.identity_min.as_str())
            .unwrap_or("")
    }

    pub fn set_column_identity_sequence_min(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_min = value.into();
        }
    }

    pub fn column_identity_sequence_max(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.identity_max.as_str())
            .unwrap_or("")
    }

    pub fn set_column_identity_sequence_max(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_max = value.into();
        }
    }

    pub fn column_identity_sequence_cache(&self, index: usize) -> &str {
        self.column_draft(index)
            .map(|c| c.identity_cache.as_str())
            .unwrap_or("")
    }

    pub fn set_column_identity_sequence_cache(&mut self, index: usize, value: impl Into<String>) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_cache = value.into();
        }
    }

    pub fn column_identity_sequence_cycle(&self, index: usize) -> bool {
        self.column_draft(index).is_some_and(|c| c.identity_cycle)
    }

    pub fn set_column_identity_sequence_cycle(&mut self, index: usize, cycle: bool) {
        if let Some(column) = self.column_draft_mut(index) {
            column.identity_cycle = cycle;
        }
    }

    /// Resolves the delete `EntityRef`. Extensions are database-scoped:
    /// the tree row's schema is ignored and identity uses the install
    /// schema, matching [`Self::load_extension`].
    fn resolve_delete_target(
        &self,
        kind: &str,
        schema: &str,
        name: &str,
        parent_table: &str,
    ) -> Option<EntityRef> {
        if kind == "extension" {
            return self.extension_ref_by_name(name);
        }
        entity_ref_from_parts(kind, schema, name, parent_table)
    }

    fn extension_ref_by_name(&self, name: &str) -> Option<EntityRef> {
        let extension = self
            .service
            .extensions()
            .iter()
            .find(|candidate| candidate.name().as_str() == name)?;
        let schema = ObjectName::new(extension.install_schema().qualified_name()).ok()?;
        EntityRef::new(schema, extension.name().clone(), EntityKind::Extension).ok()
    }

    /// Requests [`analyze`] for a pending delete. Dependents and
    /// informational externals are then readable via
    /// [`Self::delete_dependent_names`] / [`Self::delete_external_names`].
    pub fn analyze_delete(
        &mut self,
        kind: &str,
        schema: &str,
        name: &str,
        parent_table: &str,
    ) -> bool {
        let Some(target) = self.resolve_delete_target(kind, schema, name, parent_table) else {
            return false;
        };
        let report = analyze(self.service.schemas(), &target);
        self.delete_target = Some(target);
        self.impact_dependents = report
            .dependents()
            .iter()
            .map(ImpactRow::from_dependent)
            .collect();
        self.impact_external = report
            .external()
            .iter()
            .map(ImpactRow::from_dependent)
            .collect();
        self.clear_confirm_surface();
        true
    }

    pub fn delete_dependent_names(&self) -> Vec<String> {
        self.impact_dependents
            .iter()
            .map(|row| row.qualified_name.clone())
            .collect()
    }

    pub fn delete_dependent_kinds(&self) -> Vec<String> {
        self.impact_dependents
            .iter()
            .map(|row| row.kind.clone())
            .collect()
    }

    pub fn delete_external_names(&self) -> Vec<String> {
        self.impact_external
            .iter()
            .map(|row| row.qualified_name.clone())
            .collect()
    }

    pub fn delete_external_kinds(&self) -> Vec<String> {
        self.impact_external
            .iter()
            .map(|row| row.kind.clone())
            .collect()
    }

    /// Apply [`EditOperation::Delete`] for the target last loaded by
    /// [`Self::analyze_delete`]. Cancel is simply not calling this.
    pub fn confirm_delete(&mut self) -> ConfirmResult {
        if self.editing_locked {
            self.apply_error_key = Some("edit-locked-import");
            return ConfirmResult::Rejected;
        }
        let Some(target) = self.delete_target.clone() else {
            return ConfirmResult::Idle;
        };
        let operation = EditOperation::Delete(target);
        match self.service.apply(&operation) {
            Ok(outcome) => {
                self.diagnostics = Vec::new();
                self.apply_error_key = None;
                self.retain_committed(outcome)
            }
            Err(CommitError::Invalid(report)) => {
                self.diagnostics = report.diagnostics().to_vec();
                self.last_outcome = None;
                // The delete dialog renders no field, so a refused delete is
                // always told by its banner, whatever the diagnostic carries.
                self.apply_error_key = Some(
                    unrendered_invalid_key(&operation, &self.diagnostics)
                        .unwrap_or(INVALID_ELSEWHERE_KEY),
                );
                ConfirmResult::Rejected
            }
            Err(error) => {
                tracing::error!(error = %error, "edit session confirm delete failed to apply");
                self.diagnostics = Vec::new();
                self.last_outcome = None;
                self.apply_error_key =
                    Some(crate::i18n::error_mapping::commit_error_message_key(&error));
                ConfirmResult::Rejected
            }
        }
    }

    /// Validate → apply. Failed validation never mutates. Reserved-word
    /// warnings stay on the session after a successful commit.
    pub fn confirm(&mut self) -> ConfirmResult {
        if self.editing_locked {
            self.apply_error_key = Some("edit-locked-import");
            return ConfirmResult::Rejected;
        }
        let Some(pending) = self.pending.as_ref() else {
            return ConfirmResult::Idle;
        };
        match assemble_operation(pending) {
            Err(diagnostics) => {
                self.diagnostics = diagnostics;
                self.last_outcome = None;
                self.apply_error_key = None;
                ConfirmResult::Rejected
            }
            Ok(operation) => match self.service.apply(&operation) {
                Ok(outcome) => {
                    let mut diagnostics = Vec::new();
                    collect_identifier_warnings(&operation, &mut diagnostics);
                    self.diagnostics = diagnostics;
                    self.apply_error_key = None;
                    self.retain_committed(outcome)
                }
                Err(CommitError::Invalid(report)) => {
                    self.diagnostics = report.diagnostics().to_vec();
                    self.last_outcome = None;
                    self.apply_error_key = unrendered_invalid_key(&operation, &self.diagnostics);
                    ConfirmResult::Rejected
                }
                Err(error) => {
                    tracing::error!(
                        error = %error,
                        "edit session confirm failed to apply"
                    );
                    self.diagnostics = Vec::new();
                    self.last_outcome = None;
                    self.apply_error_key =
                        Some(crate::i18n::error_mapping::commit_error_message_key(&error));
                    ConfirmResult::Rejected
                }
            },
        }
    }

    fn retain_committed(&mut self, outcome: CommitOutcome) -> ConfirmResult {
        let snapshot_id = outcome.snapshot_id().value();
        let changed_names = outcome
            .changed()
            .iter()
            .map(|entity| entity.name().as_str().to_string())
            .collect();
        self.last_outcome = Some(outcome);
        ConfirmResult::Committed {
            snapshot_id,
            changed_names,
        }
    }

    fn column_draft(&self, index: usize) -> Option<&ColumnDraft> {
        self.pending.as_ref()?.column_drafts.get(index)
    }

    fn column_draft_mut(&mut self, index: usize) -> Option<&mut ColumnDraft> {
        self.pending.as_mut()?.column_drafts.get_mut(index)
    }

    fn clear_confirm_surface(&mut self) {
        self.diagnostics.clear();
        self.last_outcome = None;
        self.apply_error_key = None;
        self.editor_dismissed = false;
        self.target_missing = false;
        self.dismiss_notice_key = None;
    }

    fn extra(&self) -> Option<&ExtraFields> {
        self.pending.as_ref().map(|pending| &pending.extra)
    }

    fn extra_mut(&mut self) -> Option<&mut ExtraFields> {
        self.pending.as_mut().map(|pending| &mut pending.extra)
    }

    fn table_columns_of(&self, schema: &str, table: &str) -> Option<Vec<Column>> {
        self.service
            .schemas()
            .iter()
            .find(|candidate| candidate.name().as_str() == schema)?
            .tables()
            .iter()
            .find(|candidate| candidate.name().as_str() == table)
            .map(|found| found.columns().to_vec())
    }

    fn columns_of(&self, schema: &str, table: &str) -> Option<Vec<String>> {
        self.service
            .schemas()
            .iter()
            .find(|candidate| candidate.name().as_str() == schema)?
            .tables()
            .iter()
            .find(|candidate| candidate.name().as_str() == table)
            .map(|found| {
                found
                    .columns()
                    .iter()
                    .map(|column| column.name().as_str().to_string())
                    .collect()
            })
    }

    fn first_parent_column(&self, schema: &str, table: &str) -> String {
        self.columns_of(schema, table)
            .and_then(|columns| columns.into_iter().next())
            .unwrap_or_default()
    }

    fn default_picker_column(&self) -> String {
        self.column_names().into_iter().next().unwrap_or_default()
    }

    fn find_constraint(
        &self,
        schema: &str,
        table: &str,
        name: &str,
    ) -> Option<(ObjectName, ObjectName, Constraint)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate.tables().iter().find_map(|found| {
                if found.name().as_str() != table {
                    return None;
                }
                found
                    .constraints()
                    .iter()
                    .find(|constraint| constraint.name().as_str() == name)
                    .map(|constraint| {
                        (
                            candidate.name().clone(),
                            found.name().clone(),
                            constraint.clone(),
                        )
                    })
            })
        })
    }

    fn find_index(
        &self,
        schema: &str,
        table: &str,
        name: &str,
    ) -> Option<(ObjectName, ObjectName, Index)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate.tables().iter().find_map(|found| {
                if found.name().as_str() != table {
                    return None;
                }
                found
                    .indexes()
                    .iter()
                    .find(|index| index.name().as_str() == name)
                    .map(|index| {
                        (
                            candidate.name().clone(),
                            found.name().clone(),
                            index.clone(),
                        )
                    })
            })
        })
    }

    fn open_view(&mut self, target: Option<EntityRef>, schema: ObjectName, view: View) {
        let name = view.name().as_str().to_string();
        let comment = view.comment().unwrap_or("").to_string();
        let sql_body = view.definition().as_str().to_string();
        let column_drafts = view
            .columns()
            .iter()
            .map(ColumnDraft::from_view_column)
            .collect();
        let extra = ExtraFields::from_view(&view);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::View { schema, view },
            name,
            comment,
            unlogged: false,
            sql_body,
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts,
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_materialized_view(
        &mut self,
        target: Option<EntityRef>,
        schema: ObjectName,
        materialized_view: MaterializedView,
    ) {
        let name = materialized_view.name().as_str().to_string();
        let comment = materialized_view.comment().unwrap_or("").to_string();
        let sql_body = materialized_view.definition().as_str().to_string();
        let column_drafts = materialized_view
            .columns()
            .iter()
            .map(ColumnDraft::from_view_column)
            .collect();
        let extra = ExtraFields::from_materialized_view(&materialized_view);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::MaterializedView {
                schema,
                materialized_view,
            },
            name,
            comment,
            unlogged: false,
            sql_body,
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts,
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_function(&mut self, target: Option<EntityRef>, schema: ObjectName, function: Function) {
        let name = function.name().as_str().to_string();
        let comment = function.comment().unwrap_or("").to_string();
        let sql_body = function.source_code().as_str().to_string();
        let data_type = function.return_type().as_str().to_string();
        let extra = ExtraFields::from_function(&function);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Function { schema, function },
            name,
            comment,
            unlogged: false,
            sql_body,
            data_type,
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_procedure(
        &mut self,
        target: Option<EntityRef>,
        schema: ObjectName,
        procedure: Procedure,
    ) {
        let name = procedure.name().as_str().to_string();
        let comment = procedure.comment().unwrap_or("").to_string();
        let sql_body = procedure.source_code().as_str().to_string();
        let extra = ExtraFields::from_procedure(&procedure);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Procedure { schema, procedure },
            name,
            comment,
            unlogged: false,
            sql_body,
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_trigger(
        &mut self,
        target: Option<EntityRef>,
        schema: ObjectName,
        table: ObjectName,
        trigger: Trigger,
    ) {
        let name = trigger.name().as_str().to_string();
        let comment = trigger.comment().unwrap_or("").to_string();
        let extra = ExtraFields::from_trigger(&trigger);
        let constraint_index = ConstraintIndexFields {
            deferrable: trigger.deferrable(),
            initially_deferred: trigger.initially_deferred(),
            ..ConstraintIndexFields::default()
        };
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Trigger {
                schema,
                table,
                trigger,
            },
            name,
            comment,
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index,
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_sequence(&mut self, target: Option<EntityRef>, schema: ObjectName, sequence: Sequence) {
        let name = sequence.name().as_str().to_string();
        let comment = sequence.comment().unwrap_or("").to_string();
        let unlogged = sequence.unlogged();
        let data_type = sequence.data_type().as_str().to_string();
        let extra = ExtraFields::from_sequence(&sequence);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Sequence { schema, sequence },
            name,
            comment,
            unlogged,
            sql_body: String::new(),
            data_type,
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_enum(&mut self, target: Option<EntityRef>, schema: ObjectName, enum_type: EnumType) {
        let name = enum_type.name().as_str().to_string();
        let comment = enum_type.comment().unwrap_or("").to_string();
        let extra = ExtraFields::from_enum(&enum_type);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Enum { schema, enum_type },
            name,
            comment,
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_domain(
        &mut self,
        target: Option<EntityRef>,
        schema: ObjectName,
        domain_type: DomainType,
    ) {
        let name = domain_type.name().as_str().to_string();
        let comment = domain_type.comment().unwrap_or("").to_string();
        let data_type = domain_type.base_type().as_str().to_string();
        let extra = ExtraFields::from_domain(&domain_type);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Domain {
                schema,
                domain_type,
            },
            name,
            comment,
            unlogged: false,
            sql_body: String::new(),
            data_type,
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_composite(
        &mut self,
        target: Option<EntityRef>,
        schema: ObjectName,
        composite_type: CompositeType,
    ) {
        let name = composite_type.name().as_str().to_string();
        let comment = composite_type.comment().unwrap_or("").to_string();
        let column_drafts = composite_type
            .attributes()
            .iter()
            .map(ColumnDraft::from_composite_attribute)
            .collect();
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Composite {
                schema,
                composite_type,
            },
            name,
            comment,
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts,
            constraint_index: ConstraintIndexFields::default(),
            extra: ExtraFields::default(),
        });
        self.clear_confirm_surface();
    }

    fn open_extension(&mut self, target: Option<EntityRef>, extension: Extension) {
        let name = extension.name().as_str().to_string();
        let comment = extension.comment().unwrap_or("").to_string();
        let extra = ExtraFields::from_extension(&extension);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Extension(extension),
            name,
            comment,
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_partition(
        &mut self,
        target: Option<EntityRef>,
        schema: ObjectName,
        parent_table: ObjectName,
        partition: Table,
    ) {
        let name = partition.name().as_str().to_string();
        let comment = partition.comment().unwrap_or("").to_string();
        let unlogged = partition.unlogged();
        let column_drafts = partition
            .columns()
            .iter()
            .map(ColumnDraft::from_column)
            .collect();
        let extra = ExtraFields::from_partition(&partition);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::Partition {
                schema,
                parent_table,
                partition,
            },
            name,
            comment,
            unlogged,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts,
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn open_rls_policy(
        &mut self,
        target: Option<EntityRef>,
        schema: ObjectName,
        table: ObjectName,
        policy: RlsPolicy,
    ) {
        let name = policy.name().as_str().to_string();
        let comment = policy.comment().unwrap_or("").to_string();
        let extra = ExtraFields::from_policy(&policy);
        self.pending = Some(PendingSession {
            target,
            draft: EntityDraft::RlsPolicy {
                schema,
                table,
                policy,
            },
            name,
            comment,
            unlogged: false,
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
            column_drafts: Vec::new(),
            constraint_index: ConstraintIndexFields::default(),
            extra,
        });
        self.clear_confirm_surface();
    }

    fn find_view(&self, schema: &str, name: &str) -> Option<(ObjectName, View)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .views()
                .iter()
                .find(|view| view.name().as_str() == name)
                .map(|view| (candidate.name().clone(), view.clone()))
        })
    }

    fn find_materialized_view(
        &self,
        schema: &str,
        name: &str,
    ) -> Option<(ObjectName, MaterializedView)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .materialized_views()
                .iter()
                .find(|view| view.name().as_str() == name)
                .map(|view| (candidate.name().clone(), view.clone()))
        })
    }

    fn find_function(&self, schema: &str, name: &str) -> Option<(ObjectName, Function)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .functions()
                .iter()
                .find(|function| function.name().as_str() == name)
                .map(|function| (candidate.name().clone(), function.clone()))
        })
    }

    fn find_procedure(&self, schema: &str, name: &str) -> Option<(ObjectName, Procedure)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .procedures()
                .iter()
                .find(|procedure| procedure.name().as_str() == name)
                .map(|procedure| (candidate.name().clone(), procedure.clone()))
        })
    }

    fn find_trigger(
        &self,
        schema: &str,
        table: &str,
        name: &str,
    ) -> Option<(ObjectName, ObjectName, Trigger)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate.tables().iter().find_map(|found| {
                if found.name().as_str() != table {
                    return None;
                }
                found
                    .triggers()
                    .iter()
                    .find(|trigger| trigger.name().as_str() == name)
                    .map(|trigger| {
                        (
                            candidate.name().clone(),
                            found.name().clone(),
                            trigger.clone(),
                        )
                    })
            })
        })
    }

    fn find_sequence(&self, schema: &str, name: &str) -> Option<(ObjectName, Sequence)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .sequences()
                .iter()
                .find(|sequence| sequence.name().as_str() == name)
                .map(|sequence| (candidate.name().clone(), sequence.clone()))
        })
    }

    fn find_enum(&self, schema: &str, name: &str) -> Option<(ObjectName, EnumType)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .enum_types()
                .iter()
                .find(|enum_type| enum_type.name().as_str() == name)
                .map(|enum_type| (candidate.name().clone(), enum_type.clone()))
        })
    }

    fn find_domain(&self, schema: &str, name: &str) -> Option<(ObjectName, DomainType)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .domain_types()
                .iter()
                .find(|domain| domain.name().as_str() == name)
                .map(|domain| (candidate.name().clone(), domain.clone()))
        })
    }

    fn find_composite(&self, schema: &str, name: &str) -> Option<(ObjectName, CompositeType)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate
                .composite_types()
                .iter()
                .find(|composite| composite.name().as_str() == name)
                .map(|composite| (candidate.name().clone(), composite.clone()))
        })
    }

    fn find_partition(
        &self,
        schema: &str,
        table: &str,
        name: &str,
    ) -> Option<(ObjectName, ObjectName, Table)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate.tables().iter().find_map(|found| {
                if found.name().as_str() != name {
                    return None;
                }
                let parent = found.partition_membership()?.parent().qualified_name();
                let expected = format!("{schema}.{table}");
                if parent != expected {
                    return None;
                }
                Some((
                    candidate.name().clone(),
                    ObjectName::new(table).ok()?,
                    found.clone(),
                ))
            })
        })
    }

    fn find_rls_policy(
        &self,
        schema: &str,
        table: &str,
        name: &str,
    ) -> Option<(ObjectName, ObjectName, RlsPolicy)> {
        self.service.schemas().iter().find_map(|candidate| {
            if candidate.name().as_str() != schema {
                return None;
            }
            candidate.tables().iter().find_map(|found| {
                if found.name().as_str() != table {
                    return None;
                }
                found
                    .rls_policies()
                    .iter()
                    .find(|policy| policy.name().as_str() == name)
                    .map(|policy| {
                        (
                            candidate.name().clone(),
                            found.name().clone(),
                            policy.clone(),
                        )
                    })
            })
        })
    }

    fn element_count(&self) -> usize {
        self.pending
            .as_ref()
            .map(|pending| pending.constraint_index.elements.len())
            .unwrap_or(0)
    }

    fn element(&self, index: usize) -> Option<&IndexElementDraft> {
        self.pending.as_ref()?.constraint_index.elements.get(index)
    }

    fn element_mut(&mut self, index: usize) -> Option<&mut IndexElementDraft> {
        self.pending
            .as_mut()?
            .constraint_index
            .elements
            .get_mut(index)
    }

    fn add_element(&mut self) {
        let column = self.default_picker_column();
        if let Some(pending) = self.pending.as_mut() {
            pending
                .constraint_index
                .elements
                .push(IndexElementDraft::new_column(column));
        }
    }

    fn remove_element(&mut self, index: usize) {
        if let Some(pending) = self.pending.as_mut()
            && index < pending.constraint_index.elements.len()
        {
            pending.constraint_index.elements.remove(index);
        }
    }
}

fn assemble_operation(pending: &PendingSession) -> Result<EditOperation, Vec<Diagnostic>> {
    let name = pending.name.clone();
    let object_name = match ObjectName::new(&name) {
        Err(_) => {
            return Err(validate_identifier("name", &name).diagnostics().to_vec());
        }
        Ok(object_name) => object_name,
    };
    let draft = rewrite_draft(pending, object_name)?;
    Ok(match &pending.target {
        Some(target) => EditOperation::Update {
            target: target.clone(),
            draft,
        },
        None => EditOperation::Create(draft),
    })
}

fn rewrite_draft(
    pending: &PendingSession,
    name: ObjectName,
) -> Result<EntityDraft, Vec<Diagnostic>> {
    match &pending.draft {
        EntityDraft::Schema(schema) => Ok(EntityDraft::Schema(SchemaDraft::new(
            schema.id().clone(),
            name,
            optional_text(&pending.comment),
        ))),
        EntityDraft::Table { schema, table } => {
            let columns = assemble_columns(&pending.column_drafts)?;
            Ok(EntityDraft::Table {
                schema: schema.clone(),
                table: table_from_draft(table, name, &pending.comment, pending.unlogged, columns),
            })
        }
        EntityDraft::Constraint {
            schema,
            table,
            constraint,
        } => Ok(EntityDraft::Constraint {
            schema: schema.clone(),
            table: table.clone(),
            constraint: assemble_constraint(constraint, name, &pending.constraint_index)?,
        }),
        EntityDraft::Index {
            schema,
            table,
            index,
        } => Ok(EntityDraft::Index {
            schema: schema.clone(),
            table: table.clone(),
            index: assemble_index(index, name, &pending.constraint_index)?,
        }),
        EntityDraft::View { schema, view } => Ok(EntityDraft::View {
            schema: schema.clone(),
            view: assemble_view(view, name, pending)?,
        }),
        EntityDraft::MaterializedView {
            schema,
            materialized_view,
        } => Ok(EntityDraft::MaterializedView {
            schema: schema.clone(),
            materialized_view: assemble_materialized_view(materialized_view, name, pending)?,
        }),
        EntityDraft::Function { schema, function } => Ok(EntityDraft::Function {
            schema: schema.clone(),
            function: assemble_function(function, name, pending)?,
        }),
        EntityDraft::Procedure { schema, procedure } => Ok(EntityDraft::Procedure {
            schema: schema.clone(),
            procedure: assemble_procedure(procedure, name, pending)?,
        }),
        EntityDraft::Trigger {
            schema,
            table,
            trigger,
        } => Ok(EntityDraft::Trigger {
            schema: schema.clone(),
            table: table.clone(),
            trigger: assemble_trigger(trigger, name, pending)?,
        }),
        EntityDraft::Sequence { schema, sequence } => Ok(EntityDraft::Sequence {
            schema: schema.clone(),
            sequence: assemble_sequence(sequence, name, pending)?,
        }),
        EntityDraft::Enum { schema, enum_type } => Ok(EntityDraft::Enum {
            schema: schema.clone(),
            enum_type: assemble_enum(enum_type, name, pending),
        }),
        EntityDraft::Domain {
            schema,
            domain_type,
        } => Ok(EntityDraft::Domain {
            schema: schema.clone(),
            domain_type: assemble_domain(domain_type, name, pending)?,
        }),
        EntityDraft::Composite {
            schema,
            composite_type,
        } => Ok(EntityDraft::Composite {
            schema: schema.clone(),
            composite_type: assemble_composite(composite_type, name, pending)?,
        }),
        EntityDraft::Extension(extension) => Ok(EntityDraft::Extension(assemble_extension(
            extension, name, pending,
        )?)),
        EntityDraft::Partition {
            schema,
            parent_table,
            partition,
        } => {
            let partition = assemble_partition(partition, name, pending)?;
            let parent_table = parent_table_from_partition_of(pending, parent_table)?;
            Ok(EntityDraft::Partition {
                schema: schema.clone(),
                parent_table,
                partition,
            })
        }
        EntityDraft::RlsPolicy {
            schema,
            table,
            policy,
        } => Ok(EntityDraft::RlsPolicy {
            schema: schema.clone(),
            table: table.clone(),
            policy: assemble_rls_policy(policy, name, pending)?,
        }),
        other => Ok(other.clone()),
    }
}

fn assemble_columns(drafts: &[ColumnDraft]) -> Result<Vec<Column>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut columns = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let name_path = FieldPath::new("columns").at(index).field("name");
        let type_path = FieldPath::new("columns").at(index).field("dataType");
        let object_name = match ObjectName::new(&draft.name) {
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&name_path.to_string(), &draft.name)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
            Ok(name) => Some(name),
        };
        let data_type = match DataType::new(&draft.data_type) {
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&type_path.to_string(), &draft.data_type)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
            Ok(data_type) => Some(data_type),
        };
        let (Some(object_name), Some(data_type)) = (object_name, data_type) else {
            continue;
        };
        columns.push(draft.to_column(object_name, data_type));
    }
    if diagnostics.is_empty() {
        Ok(columns)
    } else {
        Err(diagnostics)
    }
}

fn table_from_draft(
    table: &Table,
    name: ObjectName,
    comment: &str,
    unlogged: bool,
    columns: Vec<Column>,
) -> Table {
    Table::new(
        table.id().clone(),
        name,
        optional_text(comment),
        unlogged,
        columns,
        table.constraints().to_vec(),
        table.indexes().to_vec(),
        table.triggers().to_vec(),
        table.row_security(),
        table.rls_policies().to_vec(),
        table.partitioning().cloned(),
        table.partition_membership().cloned(),
    )
}

fn parent_table_from_partition_of(
    pending: &PendingSession,
    fallback: &ObjectName,
) -> Result<ObjectName, Vec<Diagnostic>> {
    let qualified = pending.extra.partition_of.as_str();
    if qualified.trim().is_empty() {
        return Err(validate_identifier("partitionOf", qualified)
            .diagnostics()
            .to_vec());
    }
    let (_, table) = split_qualified_table(qualified, fallback.as_str());
    ObjectName::new(&table).map_err(|_| {
        validate_identifier("partitionOf", qualified)
            .diagnostics()
            .to_vec()
    })
}

fn split_qualified_table(qualified: &str, default_schema: &str) -> (String, String) {
    match qualified.split_once('.') {
        Some((schema, table)) => (schema.to_string(), table.to_string()),
        None => (default_schema.to_string(), qualified.to_string()),
    }
}

fn optional_text(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn default_primary_key(seq: u64, column: &str) -> Constraint {
    Constraint::new(
        EntityId::new(format!("con_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("constraint").expect("default constraint name is non-blank"),
        ConstraintKind::PrimaryKey {
            columns: if column.is_empty() {
                Vec::new()
            } else {
                vec![column.to_string()]
            },
            include: Vec::new(),
            deferrability: Deferrability::NotDeferrable,
        },
    )
}

fn default_btree_index(seq: u64, column: &str) -> Index {
    Index::new(
        EntityId::new(format!("idx_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("index").expect("default index name is non-blank"),
        false,
        AccessMethod::new("btree").expect("btree is a non-blank access method"),
        vec![IndexColumn::new(
            ColumnOrExpression::Column(column.to_string()),
            None,
            Some(SortOrder::Asc),
            None,
            None,
        )],
        Vec::new(),
        false,
        None,
    )
}

fn assemble_constraint(
    original: &Constraint,
    name: ObjectName,
    fields: &ConstraintIndexFields,
) -> Result<Constraint, Vec<Diagnostic>> {
    let kind = assemble_constraint_kind(fields)?;
    Ok(Constraint::new(original.id().clone(), name, kind))
}

fn assemble_constraint_kind(
    fields: &ConstraintIndexFields,
) -> Result<ConstraintKind, Vec<Diagnostic>> {
    let deferrability = deferrability_from(fields.deferrable, fields.initially_deferred);
    match fields.kind.as_str() {
        "unique" => Ok(ConstraintKind::Unique {
            columns: fields.columns.clone(),
            include: fields.include.clone(),
            nulls_not_distinct: fields.nulls_not_distinct,
            deferrability,
        }),
        "foreignKey" => {
            let referenced_table =
                match Reference::new(&fields.referenced_table, fields.referenced_external) {
                    Ok(referenced) => referenced,
                    Err(_) => {
                        return Err(validate_identifier(
                            "referencedTable",
                            &fields.referenced_table,
                        )
                        .diagnostics()
                        .to_vec());
                    }
                };
            Ok(ConstraintKind::ForeignKey {
                columns: fields.columns.clone(),
                referenced_table,
                referenced_columns: fields.referenced_columns.clone(),
                on_delete: delete_action_from(&fields.on_delete, &fields.on_delete_set_columns),
                on_update: referential_action_from(&fields.on_update),
                match_type: match_type_from(&fields.match_type),
                deferrability,
                not_valid: fields.not_valid,
            })
        }
        "check" => {
            let details = CheckConstraintDetails::new(
                fields.expression.clone(),
                fields.not_valid,
                fields.no_inherit,
            )
            .map_err(|_| {
                validate_identifier("expression", &fields.expression)
                    .diagnostics()
                    .to_vec()
            })?;
            Ok(ConstraintKind::Check(details))
        }
        "exclusion" => {
            let using = match AccessMethod::new(&fields.using) {
                Ok(using) => using,
                Err(_) => {
                    return Err(validate_identifier("using", &fields.using)
                        .diagnostics()
                        .to_vec());
                }
            };
            Ok(ConstraintKind::Exclusion {
                using,
                elements: fields
                    .elements
                    .iter()
                    .map(IndexElementDraft::to_exclusion)
                    .collect(),
                predicate: optional_text(&fields.predicate),
                include: fields.include.clone(),
                deferrability,
            })
        }
        _ => Ok(ConstraintKind::PrimaryKey {
            columns: fields.columns.clone(),
            include: fields.include.clone(),
            deferrability,
        }),
    }
}

fn assemble_index(
    original: &Index,
    name: ObjectName,
    fields: &ConstraintIndexFields,
) -> Result<Index, Vec<Diagnostic>> {
    let method = match AccessMethod::new(&fields.using) {
        Ok(method) => method,
        Err(_) => {
            return Err(validate_identifier("method", &fields.using)
                .diagnostics()
                .to_vec());
        }
    };
    Ok(Index::new(
        original.id().clone(),
        name,
        fields.unique,
        method,
        fields
            .elements
            .iter()
            .map(IndexElementDraft::to_index_column)
            .collect(),
        fields.include.clone(),
        fields.nulls_not_distinct,
        optional_text(&fields.predicate),
    ))
}

fn assemble_view(
    original: &View,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<View, Vec<Diagnostic>> {
    let columns = assemble_view_columns(&pending.column_drafts)?;
    let definition = definition_from_body(&pending.sql_body)?;
    let dependencies = assemble_dependencies(&pending.extra.dependencies)?;
    Ok(View::new(
        original.id().clone(),
        name,
        columns,
        definition,
        dependencies,
        check_option_from(&pending.extra.check_option),
        pending.extra.security_barrier,
        pending.extra.security_invoker,
        optional_text(&pending.comment),
    ))
}

fn assemble_materialized_view(
    original: &MaterializedView,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<MaterializedView, Vec<Diagnostic>> {
    let columns = assemble_view_columns(&pending.column_drafts)?;
    let definition = definition_from_body(&pending.sql_body)?;
    let dependencies = assemble_dependencies(&pending.extra.dependencies)?;
    let indexes = assemble_matview_indexes(&pending.extra.matview_indexes)?;
    Ok(MaterializedView::new(
        original.id().clone(),
        name,
        columns,
        definition,
        dependencies,
        pending.extra.populated,
        indexes,
        optional_text(&pending.comment),
    ))
}

fn assemble_function(
    original: &Function,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<Function, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let arguments = match assemble_arguments(&pending.extra.arguments) {
        Ok(arguments) => arguments,
        Err(errors) => {
            diagnostics.extend(errors);
            Vec::new()
        }
    };
    let return_type = match DataType::new(&pending.data_type) {
        Ok(data_type) => Some(data_type),
        Err(_) => {
            diagnostics.extend(
                validate_identifier("returnType", &pending.data_type)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    let language = match Language::new(&pending.extra.language) {
        Ok(language) => Some(language),
        Err(_) => {
            diagnostics.extend(
                validate_identifier("language", &pending.extra.language)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    let source_code = match source_code_from_body(&pending.sql_body) {
        Ok(source_code) => Some(source_code),
        Err(errors) => {
            diagnostics.extend(errors);
            None
        }
    };
    diagnostics.extend(config_parameter_diagnostics(
        &pending.extra.config_parameters,
    ));
    let estimated_cost = match parse_f64(&pending.extra.estimated_cost) {
        Some(value) => value,
        None => {
            diagnostics.extend(
                validate_identifier("estimatedCost", "")
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            100.0
        }
    };
    let estimated_rows = match parse_f64(&pending.extra.estimated_rows) {
        Some(value) => value,
        None => {
            diagnostics.extend(
                validate_identifier("estimatedRows", "")
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            0.0
        }
    };
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    Ok(Function::new(
        original.id().clone(),
        name,
        arguments,
        return_type.expect("return type assembled"),
        pending.extra.returns_set,
        language.expect("language assembled"),
        volatility_from(&pending.extra.volatility),
        routine_security_from(&pending.extra.routine_security),
        pending.extra.config_parameters.clone(),
        pending.extra.strict,
        parallel_safety_from(&pending.extra.parallel_safety),
        pending.extra.leakproof,
        estimated_cost,
        estimated_rows,
        source_code.expect("source code assembled"),
        optional_text(&pending.comment),
    ))
}

fn assemble_procedure(
    original: &Procedure,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<Procedure, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let arguments = match assemble_arguments(&pending.extra.arguments) {
        Ok(arguments) => arguments,
        Err(errors) => {
            diagnostics.extend(errors);
            Vec::new()
        }
    };
    let language = match Language::new(&pending.extra.language) {
        Ok(language) => Some(language),
        Err(_) => {
            diagnostics.extend(
                validate_identifier("language", &pending.extra.language)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    let source_code = match source_code_from_body(&pending.sql_body) {
        Ok(source_code) => Some(source_code),
        Err(errors) => {
            diagnostics.extend(errors);
            None
        }
    };
    diagnostics.extend(config_parameter_diagnostics(
        &pending.extra.config_parameters,
    ));
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    Ok(Procedure::new(
        original.id().clone(),
        name,
        arguments,
        language.expect("language assembled"),
        routine_security_from(&pending.extra.routine_security),
        pending.extra.config_parameters.clone(),
        source_code.expect("source code assembled"),
        optional_text(&pending.comment),
    ))
}

fn assemble_trigger(
    original: &Trigger,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<Trigger, Vec<Diagnostic>> {
    let extra = &pending.extra;
    let mut diagnostics = Vec::new();
    let function = match Reference::new(&extra.trigger_function, extra.trigger_function_external) {
        Ok(function) => Some(function),
        Err(_) => {
            diagnostics.extend(
                validate_identifier("function", &extra.trigger_function)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    let old_transition = match optional_object_name(&extra.old_transition, "oldTransitionTableName")
    {
        Ok(name) => name,
        Err(errors) => {
            diagnostics.extend(errors);
            None
        }
    };
    let new_transition = match optional_object_name(&extra.new_transition, "newTransitionTableName")
    {
        Ok(name) => name,
        Err(errors) => {
            diagnostics.extend(errors);
            None
        }
    };
    let constraint_trigger = match assemble_constraint_trigger(extra, pending) {
        Ok(details) => details,
        Err(errors) => {
            diagnostics.extend(errors);
            None
        }
    };
    let events = trigger_events(extra);
    if events.is_empty() {
        diagnostics.extend(
            validate_identifier("events", "")
                .diagnostics()
                .iter()
                .cloned(),
        );
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    let columns = if extra.update_of_enabled {
        Some(extra.update_of_columns.clone())
    } else {
        None
    };
    Ok(Trigger::new(
        original.id().clone(),
        name,
        trigger_timing_from(&extra.timing),
        events,
        trigger_level_from(&extra.level),
        function.expect("function assembled"),
        extra.trigger_arguments.clone(),
        columns,
        optional_text(&extra.when_expression),
        old_transition,
        new_transition,
        extra.enabled,
        constraint_trigger,
        optional_text(&pending.comment),
    ))
}

fn assemble_constraint_trigger(
    extra: &ExtraFields,
    pending: &PendingSession,
) -> Result<Option<ConstraintTriggerDetails>, Vec<Diagnostic>> {
    if !extra.is_constraint_trigger {
        return Ok(None);
    }
    let constraint_table = if extra.constraint_table.is_empty() {
        None
    } else {
        match Reference::new(&extra.constraint_table, extra.constraint_table_external) {
            Ok(reference) => Some(reference),
            Err(_) => {
                return Err(
                    validate_identifier("constraintTable", &extra.constraint_table)
                        .diagnostics()
                        .to_vec(),
                );
            }
        }
    };
    Ok(Some(ConstraintTriggerDetails::new(
        deferrability_from(
            pending.constraint_index.deferrable,
            pending.constraint_index.initially_deferred,
        ),
        constraint_table,
    )))
}

fn assemble_sequence(
    original: &Sequence,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<Sequence, Vec<Diagnostic>> {
    let extra = &pending.extra;
    let data_type = match DataType::new(&pending.data_type) {
        Ok(data_type) => data_type,
        Err(_) => {
            return Err(validate_identifier("dataType", &pending.data_type)
                .diagnostics()
                .to_vec());
        }
    };
    let owned_by = if extra.owned_by.is_empty() {
        None
    } else {
        match Reference::new(&extra.owned_by, extra.owned_by_external) {
            Ok(reference) => Some(reference),
            Err(_) => {
                return Err(validate_identifier("ownedBy", &extra.owned_by)
                    .diagnostics()
                    .to_vec());
            }
        }
    };
    Ok(Sequence::new(
        original.id().clone(),
        name,
        data_type,
        pending.unlogged,
        parse_i64(&extra.seq_start, 1),
        parse_i64(&extra.seq_increment, 1),
        parse_i64(&extra.seq_min, 1),
        parse_i64(&extra.seq_max, i64::MAX),
        parse_i64(&extra.seq_cache, 1),
        extra.seq_cycle,
        owned_by,
        optional_text(&pending.comment),
    ))
}

fn assemble_enum(original: &EnumType, name: ObjectName, pending: &PendingSession) -> EnumType {
    EnumType::new(
        original.id().clone(),
        name,
        pending.extra.enum_values.clone(),
        optional_text(&pending.comment),
    )
}

fn assemble_domain(
    original: &DomainType,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<DomainType, Vec<Diagnostic>> {
    let extra = &pending.extra;
    let mut diagnostics = Vec::new();
    let base_type = match DataType::new(&pending.data_type) {
        Ok(data_type) => Some(data_type),
        Err(_) => {
            diagnostics.extend(
                validate_identifier("baseType", &pending.data_type)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    let checks = match assemble_domain_checks(&extra.domain_checks) {
        Ok(checks) => checks,
        Err(errors) => {
            diagnostics.extend(errors);
            Vec::new()
        }
    };
    let Some(base_type) = base_type else {
        return Err(diagnostics);
    };
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    Ok(DomainType::new(
        original.id().clone(),
        name,
        base_type,
        optional_text(&extra.collation),
        extra.not_null,
        optional_text(&extra.default_expression),
        checks,
        optional_text(&pending.comment),
    ))
}

fn assemble_domain_checks(
    drafts: &[DomainCheckDraft],
) -> Result<Vec<DomainCheckConstraint>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut checks = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let name = if draft.name.is_empty() {
            None
        } else {
            match ObjectName::new(&draft.name) {
                Ok(name) => Some(name),
                Err(_) => {
                    diagnostics.extend(
                        validate_identifier(
                            &FieldPath::new("checkConstraints")
                                .at(index)
                                .field("name")
                                .to_string(),
                            &draft.name,
                        )
                        .diagnostics()
                        .iter()
                        .cloned(),
                    );
                    None
                }
            }
        };
        if !diagnostics.is_empty() && name.is_none() && !draft.name.is_empty() {
            continue;
        }
        checks.push(DomainCheckConstraint::new(
            name,
            draft.expression.clone(),
            draft.not_valid,
        ));
    }
    if diagnostics.is_empty() {
        Ok(checks)
    } else {
        Err(diagnostics)
    }
}

fn assemble_composite(
    original: &CompositeType,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<CompositeType, Vec<Diagnostic>> {
    Ok(CompositeType::new(
        original.id().clone(),
        name,
        assemble_composite_attributes(&pending.column_drafts)?,
        optional_text(&pending.comment),
    ))
}

fn assemble_composite_attributes(
    drafts: &[ColumnDraft],
) -> Result<Vec<CompositeAttribute>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut attributes = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let name_path = FieldPath::new("attributes").at(index).field("name");
        let type_path = FieldPath::new("attributes").at(index).field("dataType");
        let object_name = match ObjectName::new(&draft.name) {
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&name_path.to_string(), &draft.name)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
            Ok(name) => Some(name),
        };
        let data_type = match DataType::new(&draft.data_type) {
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&type_path.to_string(), &draft.data_type)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
            Ok(data_type) => Some(data_type),
        };
        let (Some(object_name), Some(data_type)) = (object_name, data_type) else {
            continue;
        };
        attributes.push(CompositeAttribute::new(
            object_name,
            data_type,
            optional_text(&draft.collation),
            optional_text(&draft.comment),
        ));
    }
    if diagnostics.is_empty() {
        Ok(attributes)
    } else {
        Err(diagnostics)
    }
}

fn assemble_extension(
    original: &Extension,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<Extension, Vec<Diagnostic>> {
    let extra = &pending.extra;
    let mut diagnostics = Vec::new();
    let version = match ExtensionVersion::new(&extra.extension_version) {
        Ok(version) => Some(version),
        Err(_) => {
            diagnostics.extend(
                validate_identifier("version", &extra.extension_version)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    let install_schema = match Reference::new(&extra.install_schema, extra.install_schema_external)
    {
        Ok(reference) => Some(reference),
        Err(_) => {
            diagnostics.extend(
                validate_identifier("installSchema", &extra.install_schema)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    let (Some(version), Some(install_schema)) = (version, install_schema) else {
        return Err(diagnostics);
    };
    Ok(Extension::new(
        original.id().clone(),
        name,
        version,
        extra.relocatable,
        install_schema,
        optional_text(&pending.comment),
    ))
}

fn assemble_partition(
    original: &Table,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<Table, Vec<Diagnostic>> {
    let extra = &pending.extra;
    let mut diagnostics = Vec::new();
    let columns = match assemble_columns(&pending.column_drafts) {
        Ok(columns) => columns,
        Err(errors) => {
            diagnostics.extend(errors);
            Vec::new()
        }
    };
    let partitioning = if extra.partition_strategy.is_empty() {
        None
    } else {
        Some(Partitioning::new(
            partition_strategy_from(&extra.partition_strategy),
            extra.partition_keys.clone(),
        ))
    };
    if extra.partition_of.trim().is_empty() {
        diagnostics.extend(
            validate_identifier("partitionOf", &extra.partition_of)
                .diagnostics()
                .iter()
                .cloned(),
        );
    }
    let membership = match Reference::new(&extra.partition_of, extra.partition_of_external) {
        Ok(parent) => {
            let is_default = extra.is_default_partition
                || extra.partition_bound.trim().eq_ignore_ascii_case("DEFAULT");
            if is_default {
                Some(PartitionMembership::new(parent, "DEFAULT", true))
            } else if extra.partition_bound.trim().is_empty() {
                diagnostics.extend(
                    validate_identifier("partitionBound", &extra.partition_bound)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            } else {
                Some(PartitionMembership::new(
                    parent,
                    extra.partition_bound.clone(),
                    false,
                ))
            }
        }
        Err(_) => {
            diagnostics.extend(
                validate_identifier("partitionOf", &extra.partition_of)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            None
        }
    };
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    Ok(Table::new(
        original.id().clone(),
        name,
        optional_text(&pending.comment),
        pending.unlogged,
        columns,
        original.constraints().to_vec(),
        original.indexes().to_vec(),
        original.triggers().to_vec(),
        original.row_security(),
        original.rls_policies().to_vec(),
        partitioning,
        membership,
    ))
}

fn assemble_rls_policy(
    original: &RlsPolicy,
    name: ObjectName,
    pending: &PendingSession,
) -> Result<RlsPolicy, Vec<Diagnostic>> {
    let extra = &pending.extra;
    let mut diagnostics = Vec::new();
    let mut roles = Vec::new();
    for (index, role) in extra.roles.iter().enumerate() {
        if ObjectName::new(role).is_err() {
            diagnostics.extend(
                validate_identifier(&FieldPath::new("roles").at(index).to_string(), role)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
            continue;
        }
        roles.push(role.clone());
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    Ok(RlsPolicy::new(
        original.id().clone(),
        name,
        extra.permissive,
        policy_command_from(&extra.policy_command),
        roles,
        optional_text(&extra.using_expression),
        optional_text(&extra.with_check_expression),
        optional_text(&pending.comment),
    ))
}

fn assemble_view_columns(drafts: &[ColumnDraft]) -> Result<Vec<ViewColumn>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut columns = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let name_path = FieldPath::new("columns").at(index).field("name");
        let type_path = FieldPath::new("columns").at(index).field("dataType");
        let object_name = match ObjectName::new(&draft.name) {
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&name_path.to_string(), &draft.name)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
            Ok(name) => Some(name),
        };
        let data_type = match DataType::new(&draft.data_type) {
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&type_path.to_string(), &draft.data_type)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
            Ok(data_type) => Some(data_type),
        };
        let (Some(object_name), Some(data_type)) = (object_name, data_type) else {
            continue;
        };
        columns.push(ViewColumn::new(
            object_name,
            data_type,
            optional_text(&draft.comment),
        ));
    }
    if diagnostics.is_empty() {
        Ok(columns)
    } else {
        Err(diagnostics)
    }
}

fn assemble_dependencies(drafts: &[DependencyDraft]) -> Result<Vec<Reference>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut dependencies = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let path = FieldPath::new("dependencies").at(index).to_string();
        match Reference::new(&draft.qualified_name, draft.external) {
            Ok(reference) => dependencies.push(reference),
            Err(_) => diagnostics.extend(
                validate_identifier(&path, &draft.qualified_name)
                    .diagnostics()
                    .iter()
                    .cloned(),
            ),
        }
    }
    if diagnostics.is_empty() {
        Ok(dependencies)
    } else {
        Err(diagnostics)
    }
}

fn assemble_arguments(drafts: &[ArgumentDraft]) -> Result<Vec<Argument>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut arguments = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let type_path = FieldPath::new("arguments").at(index).field("dataType");
        let data_type = match DataType::new(&draft.data_type) {
            Ok(data_type) => Some(data_type),
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&type_path.to_string(), &draft.data_type)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
        };
        let argument_name = if draft.name.is_empty() {
            None
        } else {
            let name_path = FieldPath::new("arguments").at(index).field("name");
            match ObjectName::new(&draft.name) {
                Ok(name) => Some(name),
                Err(_) => {
                    diagnostics.extend(
                        validate_identifier(&name_path.to_string(), &draft.name)
                            .diagnostics()
                            .iter()
                            .cloned(),
                    );
                    None
                }
            }
        };
        let Some(data_type) = data_type else {
            continue;
        };
        if !draft.name.is_empty() && argument_name.is_none() {
            continue;
        }
        arguments.push(Argument::new(
            argument_name,
            data_type,
            argument_mode_from(&draft.mode),
            optional_text(&draft.default_expression),
        ));
    }
    if diagnostics.is_empty() {
        Ok(arguments)
    } else {
        Err(diagnostics)
    }
}

fn assemble_matview_indexes(drafts: &[MatViewIndexDraft]) -> Result<Vec<Index>, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut indexes = Vec::new();
    for (index, draft) in drafts.iter().enumerate() {
        let name_path = FieldPath::new("indexes").at(index).field("name");
        let method_path = FieldPath::new("indexes").at(index).field("method");
        let object_name = match ObjectName::new(&draft.name) {
            Ok(name) => Some(name),
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&name_path.to_string(), &draft.name)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
        };
        let method = match AccessMethod::new(&draft.method) {
            Ok(method) => Some(method),
            Err(_) => {
                diagnostics.extend(
                    validate_identifier(&method_path.to_string(), &draft.method)
                        .diagnostics()
                        .iter()
                        .cloned(),
                );
                None
            }
        };
        let (Some(object_name), Some(method)) = (object_name, method) else {
            continue;
        };
        indexes.push(Index::new(
            draft.id.clone(),
            object_name,
            draft.unique,
            method,
            draft
                .columns
                .iter()
                .map(IndexElementDraft::to_index_column)
                .collect(),
            draft.include.clone(),
            draft.nulls_not_distinct,
            optional_text(&draft.predicate),
        ));
    }
    if diagnostics.is_empty() {
        Ok(indexes)
    } else {
        Err(diagnostics)
    }
}

fn definition_from_body(sql_body: &str) -> Result<Definition, Vec<Diagnostic>> {
    Definition::new(sql_body).map_err(|_| {
        validate_identifier("definition", sql_body)
            .diagnostics()
            .to_vec()
    })
}

fn source_code_from_body(sql_body: &str) -> Result<SourceCode, Vec<Diagnostic>> {
    SourceCode::new(sql_body).map_err(|_| {
        validate_identifier("sourceCode", sql_body)
            .diagnostics()
            .to_vec()
    })
}

fn config_parameter_diagnostics(parameters: &[String]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for (index, parameter) in parameters.iter().enumerate() {
        if parameter.trim().is_empty() {
            let path = FieldPath::new("configParameters").at(index).to_string();
            diagnostics.extend(
                validate_identifier(&path, parameter)
                    .diagnostics()
                    .iter()
                    .cloned(),
            );
        }
    }
    diagnostics
}

fn optional_object_name(value: &str, field: &str) -> Result<Option<ObjectName>, Vec<Diagnostic>> {
    if value.is_empty() {
        return Ok(None);
    }
    match ObjectName::new(value) {
        Ok(name) => Ok(Some(name)),
        Err(_) => Err(validate_identifier(field, value).diagnostics().to_vec()),
    }
}

fn check_option_from(value: &str) -> Option<CheckOption> {
    match value {
        "cascaded" => Some(CheckOption::Cascaded),
        "local" => Some(CheckOption::Local),
        _ => None,
    }
}

fn volatility_from(value: &str) -> Volatility {
    match value {
        "immutable" => Volatility::Immutable,
        "stable" => Volatility::Stable,
        _ => Volatility::Volatile,
    }
}

fn parallel_safety_from(value: &str) -> ParallelSafety {
    match value {
        "safe" => ParallelSafety::Safe,
        "restricted" => ParallelSafety::Restricted,
        _ => ParallelSafety::Unsafe,
    }
}

fn routine_security_from(value: &str) -> RoutineSecurity {
    match value {
        "definer" => RoutineSecurity::Definer,
        _ => RoutineSecurity::Invoker,
    }
}

fn argument_mode_from(value: &str) -> ArgumentMode {
    match value {
        "out" => ArgumentMode::Out,
        "inout" => ArgumentMode::InOut,
        "variadic" => ArgumentMode::Variadic,
        "table" => ArgumentMode::Table,
        _ => ArgumentMode::In,
    }
}

fn trigger_timing_from(value: &str) -> TriggerTiming {
    match value {
        "before" => TriggerTiming::Before,
        "insteadOf" => TriggerTiming::InsteadOf,
        _ => TriggerTiming::After,
    }
}

fn trigger_level_from(value: &str) -> TriggerLevel {
    match value {
        "statement" => TriggerLevel::Statement,
        _ => TriggerLevel::Row,
    }
}

fn trigger_events(extra: &ExtraFields) -> Vec<TriggerEvent> {
    let mut events = Vec::new();
    if extra.event_insert {
        events.push(TriggerEvent::Insert);
    }
    if extra.event_update {
        events.push(TriggerEvent::Update);
    }
    if extra.event_delete {
        events.push(TriggerEvent::Delete);
    }
    if extra.event_truncate {
        events.push(TriggerEvent::Truncate);
    }
    events
}

fn parse_f64(value: &str) -> Option<f64> {
    value.parse().ok()
}

fn volatility_slug(value: Volatility) -> &'static str {
    match value {
        Volatility::Immutable => "immutable",
        Volatility::Stable => "stable",
        Volatility::Volatile => "volatile",
    }
}

fn parallel_safety_slug(value: ParallelSafety) -> &'static str {
    match value {
        ParallelSafety::Safe => "safe",
        ParallelSafety::Restricted => "restricted",
        ParallelSafety::Unsafe => "unsafe",
    }
}

fn routine_security_slug(value: RoutineSecurity) -> &'static str {
    match value {
        RoutineSecurity::Invoker => "invoker",
        RoutineSecurity::Definer => "definer",
    }
}

fn argument_mode_slug(value: ArgumentMode) -> &'static str {
    match value {
        ArgumentMode::In => "in",
        ArgumentMode::Out => "out",
        ArgumentMode::InOut => "inout",
        ArgumentMode::Variadic => "variadic",
        ArgumentMode::Table => "table",
    }
}

fn trigger_timing_slug(value: TriggerTiming) -> &'static str {
    match value {
        TriggerTiming::Before => "before",
        TriggerTiming::After => "after",
        TriggerTiming::InsteadOf => "insteadOf",
    }
}

fn trigger_level_slug(value: TriggerLevel) -> &'static str {
    match value {
        TriggerLevel::Row => "row",
        TriggerLevel::Statement => "statement",
    }
}

fn partition_strategy_slug(value: PartitionStrategy) -> &'static str {
    match value {
        PartitionStrategy::Range => "range",
        PartitionStrategy::List => "list",
        PartitionStrategy::Hash => "hash",
    }
}

fn partition_strategy_from(value: &str) -> PartitionStrategy {
    match value {
        "list" => PartitionStrategy::List,
        "hash" => PartitionStrategy::Hash,
        _ => PartitionStrategy::Range,
    }
}

fn policy_command_slug(value: PolicyCommand) -> &'static str {
    match value {
        PolicyCommand::All => "all",
        PolicyCommand::Select => "select",
        PolicyCommand::Insert => "insert",
        PolicyCommand::Update => "update",
        PolicyCommand::Delete => "delete",
    }
}

fn policy_command_from(value: &str) -> PolicyCommand {
    match value {
        "select" => PolicyCommand::Select,
        "insert" => PolicyCommand::Insert,
        "update" => PolicyCommand::Update,
        "delete" => PolicyCommand::Delete,
        _ => PolicyCommand::All,
    }
}

fn deferrability_from(deferrable: bool, initially_deferred: bool) -> Deferrability {
    if deferrable {
        Deferrability::Deferrable { initially_deferred }
    } else {
        Deferrability::NotDeferrable
    }
}

fn delete_action_from(value: &str, set_columns: &[String]) -> DeleteAction {
    let columns = if set_columns.is_empty() {
        None
    } else {
        Some(set_columns.to_vec())
    };
    match value {
        "restrict" => DeleteAction::Restrict,
        "cascade" => DeleteAction::Cascade,
        "setNull" => DeleteAction::SetNull { columns },
        "setDefault" => DeleteAction::SetDefault { columns },
        _ => DeleteAction::NoAction,
    }
}

fn referential_action_from(value: &str) -> ReferentialAction {
    match value {
        "restrict" => ReferentialAction::Restrict,
        "cascade" => ReferentialAction::Cascade,
        "setNull" => ReferentialAction::SetNull,
        "setDefault" => ReferentialAction::SetDefault,
        _ => ReferentialAction::NoAction,
    }
}

fn match_type_from(value: &str) -> MatchType {
    match value {
        "full" => MatchType::Full,
        "partial" => MatchType::Partial,
        _ => MatchType::Simple,
    }
}

fn delete_action_slug(action: &DeleteAction) -> &'static str {
    match action.action() {
        ReferentialAction::Restrict => "restrict",
        ReferentialAction::Cascade => "cascade",
        ReferentialAction::SetNull => "setNull",
        ReferentialAction::SetDefault => "setDefault",
        ReferentialAction::NoAction => "noAction",
    }
}

fn referential_action_slug(action: ReferentialAction) -> &'static str {
    match action {
        ReferentialAction::Restrict => "restrict",
        ReferentialAction::Cascade => "cascade",
        ReferentialAction::SetNull => "setNull",
        ReferentialAction::SetDefault => "setDefault",
        ReferentialAction::NoAction => "noAction",
    }
}

fn match_type_slug(value: MatchType) -> &'static str {
    match value {
        MatchType::Full => "full",
        MatchType::Partial => "partial",
        MatchType::Simple => "simple",
    }
}

fn constraint_kind_slug(kind: &ConstraintKind) -> &'static str {
    match kind {
        ConstraintKind::PrimaryKey { .. } => "primaryKey",
        ConstraintKind::Unique { .. } => "unique",
        ConstraintKind::ForeignKey { .. } => "foreignKey",
        ConstraintKind::Check(_) => "check",
        ConstraintKind::Exclusion { .. } => "exclusion",
    }
}

fn sort_order_slug(value: Option<SortOrder>) -> String {
    match value {
        Some(SortOrder::Asc) => "asc".to_string(),
        Some(SortOrder::Desc) => "desc".to_string(),
        None => String::new(),
    }
}

fn nulls_order_slug(value: Option<NullsOrder>) -> String {
    match value {
        Some(NullsOrder::First) => "first".to_string(),
        Some(NullsOrder::Last) => "last".to_string(),
        None => String::new(),
    }
}

fn sort_order_from(value: &str) -> Option<SortOrder> {
    match value {
        "asc" => Some(SortOrder::Asc),
        "desc" => Some(SortOrder::Desc),
        _ => None,
    }
}

fn nulls_order_from(value: &str) -> Option<NullsOrder> {
    match value {
        "first" => Some(NullsOrder::First),
        "last" => Some(NullsOrder::Last),
        _ => None,
    }
}

fn format_operator_class_parameters(parameters: Option<&BTreeMap<String, String>>) -> String {
    let Some(parameters) = parameters else {
        return String::new();
    };
    parameters
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_operator_class_parameters(value: &str) -> BTreeMap<String, String> {
    let mut parameters = BTreeMap::new();
    for part in value.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((key, val)) = part.split_once('=')
            && !key.trim().is_empty()
        {
            parameters.insert(key.trim().to_string(), val.trim().to_string());
        }
    }
    parameters
}

fn operator_class_from(name: &str, parameters: &str) -> Option<OperatorClass> {
    if name.is_empty() {
        None
    } else {
        Some(OperatorClass::new(
            name,
            parse_operator_class_parameters(parameters),
        ))
    }
}

fn default_new_table(seq: u64) -> Table {
    Table::new(
        EntityId::new(format!("tbl_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("table").expect("default table name is non-blank"),
        None,
        false,
        vec![Column::new(
            EntityId::new(format!("col_draft_{seq}")).expect("draft id is non-blank"),
            ObjectName::new("id").expect("default column name is non-blank"),
            DataType::new("integer").expect("integer is a non-blank type"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        pg_schema_core::model::RowSecurity::new(false, false),
        Vec::new(),
        None,
        None,
    )
}

fn default_new_view(seq: u64) -> View {
    View::new(
        EntityId::new(format!("vw_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("view").expect("default view name is non-blank"),
        vec![ViewColumn::new(
            ObjectName::new("column_1").expect("default column name is non-blank"),
            DataType::new("integer").expect("integer is a non-blank type"),
            None,
        )],
        Definition::new("SELECT 1").expect("default view body is non-blank"),
        Vec::new(),
        None,
        false,
        false,
        None,
    )
}

fn default_new_matview(seq: u64) -> MaterializedView {
    MaterializedView::new(
        EntityId::new(format!("mvw_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("matview").expect("default matview name is non-blank"),
        vec![ViewColumn::new(
            ObjectName::new("column_1").expect("default column name is non-blank"),
            DataType::new("integer").expect("integer is a non-blank type"),
            None,
        )],
        Definition::new("SELECT 1").expect("default matview body is non-blank"),
        Vec::new(),
        true,
        Vec::new(),
        None,
    )
}

fn default_new_function(seq: u64) -> Function {
    Function::new(
        EntityId::new(format!("fn_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("function").expect("default function name is non-blank"),
        Vec::new(),
        DataType::new("integer").expect("integer is a non-blank type"),
        false,
        Language::new("sql").expect("sql is a non-blank language"),
        Volatility::Volatile,
        RoutineSecurity::Invoker,
        Vec::new(),
        false,
        ParallelSafety::Unsafe,
        false,
        100.0,
        0.0,
        SourceCode::new("SELECT 1").expect("default function body is non-blank"),
        None,
    )
}

fn default_new_procedure(seq: u64) -> Procedure {
    Procedure::new(
        EntityId::new(format!("prc_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("procedure").expect("default procedure name is non-blank"),
        Vec::new(),
        Language::new("sql").expect("sql is a non-blank language"),
        RoutineSecurity::Invoker,
        Vec::new(),
        SourceCode::new("SELECT 1").expect("default procedure body is non-blank"),
        None,
    )
}

fn default_new_trigger(seq: u64, schema: &str) -> Trigger {
    Trigger::new(
        EntityId::new(format!("trg_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("trigger").expect("default trigger name is non-blank"),
        TriggerTiming::After,
        vec![TriggerEvent::Insert],
        TriggerLevel::Row,
        Reference::new(format!("{schema}.fn"), false)
            .expect("default trigger function is non-blank"),
        Vec::new(),
        None,
        None,
        None,
        None,
        true,
        None,
        None,
    )
}

fn default_new_sequence(seq: u64) -> Sequence {
    Sequence::new(
        EntityId::new(format!("seq_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("sequence").expect("default sequence name is non-blank"),
        DataType::new("bigint").expect("bigint is a non-blank type"),
        false,
        1,
        1,
        1,
        i64::MAX,
        1,
        false,
        None,
        None,
    )
}

fn default_new_enum(seq: u64) -> EnumType {
    EnumType::new(
        EntityId::new(format!("enm_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("enum").expect("default enum name is non-blank"),
        vec!["value".to_string()],
        None,
    )
}

fn default_new_domain(seq: u64) -> DomainType {
    DomainType::new(
        EntityId::new(format!("dom_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("domain").expect("default domain name is non-blank"),
        DataType::new("text").expect("text is a non-blank type"),
        None,
        false,
        None,
        Vec::new(),
        None,
    )
}

fn default_new_composite(seq: u64) -> CompositeType {
    CompositeType::new(
        EntityId::new(format!("cmp_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("composite").expect("default composite name is non-blank"),
        vec![CompositeAttribute::new(
            ObjectName::new("attr_1").expect("default attribute name is non-blank"),
            DataType::new("text").expect("text is a non-blank type"),
            None,
            None,
        )],
        None,
    )
}

fn default_new_extension(seq: u64, public_is_modeled: bool) -> Extension {
    Extension::new(
        EntityId::new(format!("ext_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("extension").expect("default extension name is non-blank"),
        ExtensionVersion::new("1.0").expect("default extension version is non-blank"),
        true,
        Reference::new("public", !public_is_modeled).expect("default install schema is non-blank"),
        None,
    )
}

fn default_new_partition(seq: u64, parent_qualified: &str, columns: Vec<Column>) -> Table {
    Table::new(
        EntityId::new(format!("tbl_part_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("partition").expect("default partition name is non-blank"),
        None,
        false,
        columns,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        pg_schema_core::model::RowSecurity::new(false, false),
        Vec::new(),
        None,
        Some(PartitionMembership::new(
            Reference::new(parent_qualified, false).expect("parent reference is non-blank"),
            "FOR VALUES FROM (0) TO (100)",
            false,
        )),
    )
}

fn default_new_policy(seq: u64) -> RlsPolicy {
    RlsPolicy::new(
        EntityId::new(format!("pol_draft_{seq}")).expect("draft id is non-blank"),
        ObjectName::new("policy").expect("default policy name is non-blank"),
        true,
        PolicyCommand::All,
        Vec::new(),
        None,
        None,
        None,
    )
}

fn data_type_path_for_generation_field(field: &str) -> Option<String> {
    const SUFFIXES: [&str; 2] = ["generatedExpression", "identityGeneration"];
    for suffix in SUFFIXES {
        if field == suffix {
            return Some("dataType".to_string());
        }
        let dotted = format!(".{suffix}");
        if let Some(prefix) = field.strip_suffix(&dotted) {
            return Some(format!("{prefix}.dataType"));
        }
    }
    None
}

fn entity_present(schemas: &[SchemaModel], extensions: &[Extension], target: &EntityRef) -> bool {
    match target.kind() {
        EntityKind::Schema => schemas.iter().any(|schema| schema.name() == target.name()),
        EntityKind::Table | EntityKind::Partition => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .tables()
                    .iter()
                    .any(|table| table.name() == target.name())
        }),
        EntityKind::Column => nested_entity_present(schemas, target, |table| {
            table
                .columns()
                .iter()
                .any(|column| column.name() == target.name())
        }),
        EntityKind::Constraint => nested_entity_present(schemas, target, |table| {
            table
                .constraints()
                .iter()
                .any(|constraint| constraint.name() == target.name())
        }),
        EntityKind::Index => nested_entity_present(schemas, target, |table| {
            table
                .indexes()
                .iter()
                .any(|index| index.name() == target.name())
        }),
        EntityKind::Trigger => nested_entity_present(schemas, target, |table| {
            table
                .triggers()
                .iter()
                .any(|trigger| trigger.name() == target.name())
        }),
        EntityKind::RlsPolicy => nested_entity_present(schemas, target, |table| {
            table
                .rls_policies()
                .iter()
                .any(|policy| policy.name() == target.name())
        }),
        EntityKind::View => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .views()
                    .iter()
                    .any(|view| view.name() == target.name())
        }),
        EntityKind::MaterializedView => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .materialized_views()
                    .iter()
                    .any(|view| view.name() == target.name())
        }),
        EntityKind::Function => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .functions()
                    .iter()
                    .any(|function| function.name() == target.name())
        }),
        EntityKind::Procedure => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .procedures()
                    .iter()
                    .any(|procedure| procedure.name() == target.name())
        }),
        EntityKind::Sequence => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .sequences()
                    .iter()
                    .any(|sequence| sequence.name() == target.name())
        }),
        EntityKind::Enum => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .enum_types()
                    .iter()
                    .any(|enum_type| enum_type.name() == target.name())
        }),
        EntityKind::Domain => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .domain_types()
                    .iter()
                    .any(|domain| domain.name() == target.name())
        }),
        EntityKind::Composite => schemas.iter().any(|schema| {
            schema.name() == target.schema()
                && schema
                    .composite_types()
                    .iter()
                    .any(|composite| composite.name() == target.name())
        }),
        EntityKind::Extension => extensions
            .iter()
            .any(|extension| extension.name() == target.name()),
    }
}

fn nested_entity_present(
    schemas: &[SchemaModel],
    target: &EntityRef,
    predicate: impl Fn(&Table) -> bool,
) -> bool {
    let Some(parent) = target.parent_table() else {
        return false;
    };
    schemas.iter().any(|schema| {
        schema.name() == target.schema()
            && schema
                .tables()
                .iter()
                .any(|table| table.name() == parent && predicate(table))
    })
}

fn diagram_node_ids_for(
    schemas: &[pg_schema_core::model::SchemaModel],
    changed: &[EntityRef],
) -> Vec<EntityId> {
    let mut ids = Vec::new();
    for entity in changed {
        let Some(schema) = schemas
            .iter()
            .find(|candidate| candidate.name() == entity.schema())
        else {
            continue;
        };
        match entity.kind() {
            EntityKind::Table => {
                if let Some(table) = schema
                    .tables()
                    .iter()
                    .find(|table| table.name() == entity.name())
                {
                    ids.push(table.id().clone());
                }
            }
            EntityKind::View => {
                if let Some(view) = schema
                    .views()
                    .iter()
                    .find(|view| view.name() == entity.name())
                {
                    ids.push(view.id().clone());
                }
            }
            EntityKind::MaterializedView => {
                if let Some(mat_view) = schema
                    .materialized_views()
                    .iter()
                    .find(|mat_view| mat_view.name() == entity.name())
                {
                    ids.push(mat_view.id().clone());
                }
            }
            EntityKind::Partition => {
                if let Some(table) = schema
                    .tables()
                    .iter()
                    .find(|table| table.name() == entity.name())
                {
                    ids.push(table.id().clone());
                }
            }
            _ => {}
        }
    }
    ids
}

fn entity_ref_from_parts(
    kind: &str,
    schema: &str,
    name: &str,
    parent_table: &str,
) -> Option<EntityRef> {
    let kind = parse_entity_kind(kind)?;
    let object_name = ObjectName::new(name).ok()?;
    if kind == EntityKind::Schema {
        return Some(EntityRef::for_schema(object_name));
    }
    let schema_name = ObjectName::new(schema).ok()?;
    if kind.is_table_scoped() {
        let parent = ObjectName::new(parent_table).ok()?;
        EntityRef::with_parent_table(schema_name, parent, object_name, kind).ok()
    } else {
        EntityRef::new(schema_name, object_name, kind).ok()
    }
}

fn parse_entity_kind(kind: &str) -> Option<EntityKind> {
    match kind {
        "schema" => Some(EntityKind::Schema),
        "table" => Some(EntityKind::Table),
        "column" => Some(EntityKind::Column),
        "constraint" => Some(EntityKind::Constraint),
        "index" => Some(EntityKind::Index),
        "view" => Some(EntityKind::View),
        "materializedView" => Some(EntityKind::MaterializedView),
        "function" => Some(EntityKind::Function),
        "procedure" => Some(EntityKind::Procedure),
        "trigger" => Some(EntityKind::Trigger),
        "sequence" => Some(EntityKind::Sequence),
        "enum" => Some(EntityKind::Enum),
        "domain" => Some(EntityKind::Domain),
        "composite" => Some(EntityKind::Composite),
        "extension" => Some(EntityKind::Extension),
        "partition" => Some(EntityKind::Partition),
        "rlsPolicy" => Some(EntityKind::RlsPolicy),
        _ => None,
    }
}

fn entity_kind_slug(kind: EntityKind) -> &'static str {
    match kind {
        EntityKind::Schema => "schema",
        EntityKind::Table => "table",
        EntityKind::Column => "column",
        EntityKind::Constraint => "constraint",
        EntityKind::Index => "index",
        EntityKind::View => "view",
        EntityKind::MaterializedView => "materializedView",
        EntityKind::Function => "function",
        EntityKind::Procedure => "procedure",
        EntityKind::Trigger => "trigger",
        EntityKind::Sequence => "sequence",
        EntityKind::Enum => "enum",
        EntityKind::Domain => "domain",
        EntityKind::Composite => "composite",
        EntityKind::Extension => "extension",
        EntityKind::Partition => "partition",
        EntityKind::RlsPolicy => "rlsPolicy",
    }
}

fn qualified_name(entity: &EntityRef) -> String {
    if entity.kind() == EntityKind::Schema {
        return entity.name().as_str().to_string();
    }
    match entity.parent_table() {
        Some(parent) => format!(
            "{}.{}.{}",
            entity.schema().as_str(),
            parent.as_str(),
            entity.name().as_str()
        ),
        None => format!("{}.{}", entity.schema().as_str(), entity.name().as_str()),
    }
}

impl IndexElementDraft {
    fn new_column(column: impl Into<String>) -> Self {
        Self {
            uses_expression: false,
            column: column.into(),
            expression: String::new(),
            operator_class: String::new(),
            operator_class_parameters: String::new(),
            sort_order: "asc".to_string(),
            nulls_order: String::new(),
            collation: String::new(),
            operator: "=".to_string(),
        }
    }

    fn from_index_column(column: &IndexColumn) -> Self {
        Self {
            uses_expression: column.target().expression().is_some(),
            column: column.target().column().unwrap_or("").to_string(),
            expression: column.target().expression().unwrap_or("").to_string(),
            operator_class: column.operator_class().unwrap_or("").to_string(),
            operator_class_parameters: format_operator_class_parameters(
                column.operator_class_parameters(),
            ),
            sort_order: sort_order_slug(column.sort_order()),
            nulls_order: nulls_order_slug(column.nulls_order()),
            collation: column.collation().unwrap_or("").to_string(),
            operator: "=".to_string(),
        }
    }

    fn from_exclusion(element: &ExclusionElement) -> Self {
        Self {
            uses_expression: element.target().expression().is_some(),
            column: element.target().column().unwrap_or("").to_string(),
            expression: element.target().expression().unwrap_or("").to_string(),
            operator_class: element.operator_class().unwrap_or("").to_string(),
            operator_class_parameters: format_operator_class_parameters(
                element.operator_class_parameters(),
            ),
            sort_order: sort_order_slug(element.sort_order()),
            nulls_order: nulls_order_slug(element.nulls_order()),
            collation: element.collation().unwrap_or("").to_string(),
            operator: element.operator().to_string(),
        }
    }

    fn target(&self) -> ColumnOrExpression {
        if self.uses_expression {
            ColumnOrExpression::Expression(self.expression.clone())
        } else {
            ColumnOrExpression::Column(self.column.clone())
        }
    }

    fn to_index_column(&self) -> IndexColumn {
        IndexColumn::new(
            self.target(),
            operator_class_from(&self.operator_class, &self.operator_class_parameters),
            sort_order_from(&self.sort_order),
            nulls_order_from(&self.nulls_order),
            optional_text(&self.collation),
        )
    }

    fn to_exclusion(&self) -> ExclusionElement {
        ExclusionElement::new(
            self.target(),
            operator_class_from(&self.operator_class, &self.operator_class_parameters),
            sort_order_from(&self.sort_order),
            nulls_order_from(&self.nulls_order),
            optional_text(&self.collation),
            self.operator.clone(),
        )
    }
}

impl Default for ConstraintIndexFields {
    fn default() -> Self {
        Self {
            kind: "primaryKey".to_string(),
            columns: Vec::new(),
            include: Vec::new(),
            deferrable: false,
            initially_deferred: false,
            nulls_not_distinct: false,
            referenced_table: String::new(),
            referenced_external: false,
            referenced_columns: Vec::new(),
            on_delete: "noAction".to_string(),
            on_delete_set_columns: Vec::new(),
            on_update: "noAction".to_string(),
            match_type: "simple".to_string(),
            not_valid: false,
            expression: String::new(),
            no_inherit: false,
            using: "btree".to_string(),
            elements: Vec::new(),
            predicate: String::new(),
            unique: false,
        }
    }
}

impl ConstraintIndexFields {
    fn from_constraint(constraint: &Constraint) -> Self {
        let mut fields = Self {
            kind: constraint_kind_slug(constraint.kind()).to_string(),
            ..Self::default()
        };
        match constraint.kind() {
            ConstraintKind::PrimaryKey {
                columns,
                include,
                deferrability,
            } => {
                fields.columns = columns.clone();
                fields.include = include.clone();
                fields.deferrable = deferrability.deferrable();
                fields.initially_deferred = deferrability.initially_deferred();
            }
            ConstraintKind::Unique {
                columns,
                include,
                nulls_not_distinct,
                deferrability,
            } => {
                fields.columns = columns.clone();
                fields.include = include.clone();
                fields.nulls_not_distinct = *nulls_not_distinct;
                fields.deferrable = deferrability.deferrable();
                fields.initially_deferred = deferrability.initially_deferred();
            }
            ConstraintKind::ForeignKey {
                columns,
                referenced_table,
                referenced_columns,
                on_delete,
                on_update,
                match_type,
                deferrability,
                not_valid,
            } => {
                fields.columns = columns.clone();
                fields.referenced_table = referenced_table.qualified_name().to_string();
                fields.referenced_external = referenced_table.external();
                fields.referenced_columns = referenced_columns.clone();
                fields.on_delete = delete_action_slug(on_delete).to_string();
                fields.on_delete_set_columns = on_delete
                    .set_columns()
                    .map(|columns| columns.to_vec())
                    .unwrap_or_default();
                fields.on_update = referential_action_slug(*on_update).to_string();
                fields.match_type = match_type_slug(*match_type).to_string();
                fields.deferrable = deferrability.deferrable();
                fields.initially_deferred = deferrability.initially_deferred();
                fields.not_valid = *not_valid;
            }
            ConstraintKind::Check(details) => {
                fields.expression = details.expression().to_string();
                fields.not_valid = details.not_valid();
                fields.no_inherit = details.no_inherit();
            }
            ConstraintKind::Exclusion {
                using,
                elements,
                predicate,
                include,
                deferrability,
            } => {
                fields.using = using.as_str().to_string();
                fields.elements = elements
                    .iter()
                    .map(IndexElementDraft::from_exclusion)
                    .collect();
                fields.predicate = predicate.clone().unwrap_or_default();
                fields.include = include.clone();
                fields.deferrable = deferrability.deferrable();
                fields.initially_deferred = deferrability.initially_deferred();
            }
        }
        fields
    }

    fn from_index(index: &Index) -> Self {
        Self {
            kind: String::new(),
            columns: Vec::new(),
            include: index.include().to_vec(),
            deferrable: false,
            initially_deferred: false,
            nulls_not_distinct: index.nulls_not_distinct(),
            referenced_table: String::new(),
            referenced_external: false,
            referenced_columns: Vec::new(),
            on_delete: "noAction".to_string(),
            on_delete_set_columns: Vec::new(),
            on_update: "noAction".to_string(),
            match_type: "simple".to_string(),
            not_valid: false,
            expression: String::new(),
            no_inherit: false,
            using: index.method().as_str().to_string(),
            elements: index
                .columns()
                .iter()
                .map(IndexElementDraft::from_index_column)
                .collect(),
            predicate: index.predicate().unwrap_or("").to_string(),
            unique: index.unique(),
        }
    }
}

impl ImpactRow {
    fn from_dependent(dependent: &pg_schema_core::editing::Dependent) -> Self {
        Self {
            qualified_name: qualified_name(dependent.entity()),
            kind: entity_kind_slug(dependent.entity().kind()).to_string(),
        }
    }
}

impl ColumnDraft {
    fn new_default(seq: u64) -> Self {
        Self {
            id: draft_column_id(seq),
            name: format!("column_{seq}"),
            data_type: "integer".to_string(),
            collation: String::new(),
            not_null: false,
            comment: String::new(),
            generation_kind: "none".to_string(),
            default_expression: String::new(),
            identity_generation: String::new(),
            generated_expression: String::new(),
            identity_data_type: "integer".to_string(),
            identity_unlogged: false,
            identity_start: "1".to_string(),
            identity_increment: "1".to_string(),
            identity_min: "1".to_string(),
            identity_max: "2147483647".to_string(),
            identity_cache: "1".to_string(),
            identity_cycle: false,
        }
    }

    fn from_view_column(column: &ViewColumn) -> Self {
        let mut draft = Self::new_default(1);
        draft.name = column.name().as_str().to_string();
        draft.data_type = column.data_type().as_str().to_string();
        draft.comment = column.comment().unwrap_or("").to_string();
        draft
    }

    fn from_composite_attribute(attribute: &CompositeAttribute) -> Self {
        let mut draft = Self::new_default(1);
        draft.name = attribute.name().as_str().to_string();
        draft.data_type = attribute.data_type().as_str().to_string();
        draft.collation = attribute.collation().unwrap_or("").to_string();
        draft.comment = attribute.comment().unwrap_or("").to_string();
        draft
    }

    fn from_column(column: &Column) -> Self {
        let mut draft = Self {
            id: column.id().clone(),
            name: column.name().as_str().to_string(),
            data_type: column.data_type().as_str().to_string(),
            collation: column.collation().unwrap_or("").to_string(),
            not_null: column.not_null(),
            comment: column.comment().unwrap_or("").to_string(),
            generation_kind: generation_kind_slug(column.generation_rule()).to_string(),
            default_expression: column.default_expression().unwrap_or("").to_string(),
            identity_generation: match column.identity_generation() {
                Some(IdentityGeneration::Always) => "always".to_string(),
                Some(IdentityGeneration::ByDefault) => "byDefault".to_string(),
                None => String::new(),
            },
            generated_expression: column.generated_expression().unwrap_or("").to_string(),
            identity_data_type: "integer".to_string(),
            identity_unlogged: false,
            identity_start: "1".to_string(),
            identity_increment: "1".to_string(),
            identity_min: "1".to_string(),
            identity_max: "2147483647".to_string(),
            identity_cache: "1".to_string(),
            identity_cycle: false,
        };
        if let Some(sequence) = column.identity_sequence() {
            draft.identity_data_type = sequence.data_type().as_str().to_string();
            draft.identity_unlogged = sequence.unlogged();
            draft.identity_start = sequence.start_value().to_string();
            draft.identity_increment = sequence.increment_by().to_string();
            draft.identity_min = sequence.min_value().to_string();
            draft.identity_max = sequence.max_value().to_string();
            draft.identity_cache = sequence.cache_size().to_string();
            draft.identity_cycle = sequence.cycle();
        }
        draft
    }

    fn to_column(&self, name: ObjectName, data_type: DataType) -> Column {
        Column::new(
            self.id.clone(),
            name,
            data_type,
            optional_text(&self.collation),
            self.not_null,
            self.generation_rule(),
            optional_text(&self.comment),
        )
    }

    fn generation_rule(&self) -> ColumnGenerationRule {
        match self.generation_kind.as_str() {
            "generated" => {
                ColumnGenerationRule::GeneratedExpression(self.generated_expression.clone())
            }
            "identity" => ColumnGenerationRule::Identity(
                identity_mode(&self.identity_generation).unwrap_or(IdentityGeneration::Always),
                self.identity_sequence(),
            ),
            "default" => ColumnGenerationRule::DefaultExpression(self.default_expression.clone()),
            _ => ColumnGenerationRule::None,
        }
    }

    fn identity_sequence(&self) -> IdentitySequence {
        let data_type = DataType::new(&self.identity_data_type)
            .unwrap_or_else(|_| DataType::new("integer").expect("integer is a non-blank type"));
        IdentitySequence::new(
            data_type,
            self.identity_unlogged,
            parse_i64(&self.identity_start, 1),
            parse_i64(&self.identity_increment, 1),
            parse_i64(&self.identity_min, 1),
            parse_i64(&self.identity_max, 2_147_483_647),
            parse_i64(&self.identity_cache, 1),
            self.identity_cycle,
        )
    }
}

/// The id of the column draft minted as number `seq`.
fn draft_column_id(seq: u64) -> EntityId {
    EntityId::new(format!("col_draft_{seq}")).expect("draft id is non-blank")
}

/// `column` under `id`, every other facet kept.
fn column_copy_with_id(column: &Column, id: EntityId) -> Column {
    Column::new(
        id,
        column.name().clone(),
        column.data_type().clone(),
        column.collation().map(str::to_string),
        column.not_null(),
        column.generation_rule().clone(),
        column.comment().map(str::to_string),
    )
}

fn generation_kind_slug(rule: &ColumnGenerationRule) -> &'static str {
    match rule {
        ColumnGenerationRule::GeneratedExpression(_) => "generated",
        ColumnGenerationRule::Identity(_, _) => "identity",
        ColumnGenerationRule::DefaultExpression(_) => "default",
        ColumnGenerationRule::None => "none",
    }
}

fn identity_mode(value: &str) -> Option<IdentityGeneration> {
    match value {
        "always" => Some(IdentityGeneration::Always),
        "byDefault" => Some(IdentityGeneration::ByDefault),
        _ => None,
    }
}

fn parse_i64(value: &str, default: i64) -> i64 {
    value.parse().unwrap_or(default)
}

/// Operator ruling D1(b): a catalog key for a validation diagnostic the
/// currently open editor has no field to show, or `None` when every
/// diagnostic in `diagnostics` anchors to one it does. Two sources reach
/// a table/partition `Update`, and this fallback covers both:
///
/// - D1(a)'s cross-table walk
///   (`crates/core/src/editing/validation/contradictions.rs`'s
///   `check_incoming_references`) reports a missing-referenced-column
///   diagnostic against another table's foreign key, or a sequence's
///   `ownedBy`, anchored at an unprefixed `referencedColumns[N]` /
///   `referencedTable` / `ownedBy`.
/// - The table's *own* constraint, index, RLS, or trigger diagnostics —
///   e.g. a primary key still naming a column the same `Update` drops —
///   anchor under `constraints` / `indexes` / `rlsPolicies` / `triggers`.
///
/// Neither family has a widget: `crates/ui/qml/TableEditor.qml` (its own
/// header names constraints, indexes, triggers, RLS, and partition
/// fields as later tasks) renders only the top-level `name`
/// (`IdentifierField`, `fieldPath: "name"`) and, per column,
/// `columns[N].name` / `columns[N].dataType`
/// (`crates/ui/qml/ColumnEditor.qml`) — `columns` is the one root this
/// list keeps, since those two sub-paths genuinely render;
/// `crates/ui/qml/PartitionEditor.qml` adds nothing beyond `name`,
/// `columns[N].…`, `partitionOf`, and `partitionBound` (no core
/// validator emits an `Invalid` diagnostic at the latter two, so they
/// need no entry here). Stage-2 finding 1: an earlier version of this
/// list wrongly kept `constraints` / `indexes` / `rlsPolicies` /
/// `triggers`, on a doc comment's claim — since corrected — that the
/// table editor rendered diagnostics under all four; it renders none of
/// them, so a table's own dangling-reference-after-drop committed
/// silently, the same "Confirm does nothing visible" shape D1(b) exists
/// to close. Without this fallback, `confirm()` rejects with a report
/// the table editor shows nowhere and Confirm appears to do nothing —
/// trading D1(a)'s silent bad save for an equally silent dead button.
///
/// Stage-2 finding 2: this scan must only consider [`Severity::Error`]
/// diagnostics. `diagnostics` is the *whole* composed report
/// (`crates/core/src/editing/commit.rs`'s `EditOperationService::apply`
/// composes `identifier_report` — reserved-word checks over every
/// identifier on the draft, including `constraints[N].name` /
/// `indexes[N].name` — alongside the contradiction/uniqueness checks),
/// and [`ValidationReport::is_valid`] already treats a
/// [`Severity::Warning`] as non-blocking. A table carrying a
/// reserved-word-named constraint or index always contributes such a
/// warning, unprefixed under `constraints`/`indexes` — an unrendered
/// root by design (Stage-2 finding 1, above). Scanning severity-blind
/// let that warning alone raise the generic key even when the *actual*
/// blocking `Error` sits under a root the editor does render
/// (`columns`/`name`), pointing the user at "something outside this
/// editor" when the real, on-screen cause was already there.
///
/// A [`Severity::Error`] diagnostic with no field at all is unrendered by
/// every editor, whatever the operation: the commit raises one only for a
/// cause outside the drafted entity (a foreign key elsewhere that the
/// operation made resolve to a table lacking a referenced column, a reference
/// held by another entity that the project reader refuses) or for an id that
/// sits in no field an editor renders. Any operation, not only a table-like
/// `Update`, raises the key of the first such diagnostic, chosen by its kind
/// ([`fieldless_refusal_key`]).
fn unrendered_invalid_key(
    operation: &EditOperation,
    diagnostics: &[Diagnostic],
) -> Option<&'static str> {
    const TABLE_KNOWN_FIELD_ROOTS: &[&str] = &["name", "columns"];
    if let Some(diagnostic) = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.severity() == Severity::Error && diagnostic.field().is_none())
    {
        return Some(fieldless_refusal_key(diagnostic.kind()));
    }
    let is_table_like_update = matches!(operation, EditOperation::Update { .. })
        && matches!(operation.kind(), EntityKind::Table | EntityKind::Partition);
    if !is_table_like_update {
        return None;
    }
    let has_unrendered_diagnostic = diagnostics.iter().any(|diagnostic| {
        if diagnostic.severity() != Severity::Error {
            return false;
        }
        let root = diagnostic
            .field()
            .map(|field| field.split(['[', '.']).next().unwrap_or(field));
        !matches!(root, Some(root) if TABLE_KNOWN_FIELD_ROOTS.contains(&root))
    });
    has_unrendered_diagnostic.then_some(INVALID_ELSEWHERE_KEY)
}

/// The generic banner: the cause lies outside the editor that is open.
const INVALID_ELSEWHERE_KEY: &str = "error-edit-invalid-elsewhere";

/// The banner key for a refusal whose diagnostic names no field, chosen by
/// the diagnostic's kind. The generic text states a dangling reference
/// outside the editor; it would misstate an id another object already holds,
/// and a reference marked external whose target now resolves.
fn fieldless_refusal_key(kind: &DiagnosticKind) -> &'static str {
    match kind {
        DiagnosticKind::DuplicateEntityId { .. } => "error-edit-duplicate-id-elsewhere",
        DiagnosticKind::ExternalReferenceResolves { .. } => {
            "error-edit-external-resolves-elsewhere"
        }
        _ => INVALID_ELSEWHERE_KEY,
    }
}

fn collect_identifier_warnings(operation: &EditOperation, out: &mut Vec<Diagnostic>) {
    for (field, value) in identifier_warning_names(operation) {
        let report = validate_identifier(&field, &value);
        out.extend(
            report
                .diagnostics()
                .iter()
                .filter(|diagnostic| diagnostic.severity() == Severity::Warning)
                .cloned(),
        );
    }
}

fn identifier_warning_names(operation: &EditOperation) -> Vec<(String, String)> {
    match operation {
        EditOperation::Create(draft) | EditOperation::Update { draft, .. } => match draft {
            EntityDraft::Schema(schema) => {
                vec![("name".into(), schema.name().as_str().to_string())]
            }
            EntityDraft::Table { table, .. } => table_identifier_warning_names(table),
            EntityDraft::Constraint { constraint, .. } => {
                vec![("name".into(), constraint.name().as_str().to_string())]
            }
            EntityDraft::Index { index, .. } => {
                vec![("name".into(), index.name().as_str().to_string())]
            }
            EntityDraft::View { view, .. } => view_identifier_warning_names(view),
            EntityDraft::MaterializedView {
                materialized_view, ..
            } => materialized_view_identifier_warning_names(materialized_view),
            EntityDraft::Function { function, .. } => {
                routine_identifier_warning_names(function.name(), function.arguments())
            }
            EntityDraft::Procedure { procedure, .. } => {
                routine_identifier_warning_names(procedure.name(), procedure.arguments())
            }
            EntityDraft::Trigger { trigger, .. } => {
                vec![("name".into(), trigger.name().as_str().to_string())]
            }
            EntityDraft::Sequence { sequence, .. } => {
                vec![("name".into(), sequence.name().as_str().to_string())]
            }
            EntityDraft::Enum { enum_type, .. } => {
                vec![("name".into(), enum_type.name().as_str().to_string())]
            }
            EntityDraft::Domain { domain_type, .. } => domain_identifier_warning_names(domain_type),
            EntityDraft::Composite { composite_type, .. } => {
                composite_identifier_warning_names(composite_type)
            }
            EntityDraft::Extension(extension) => {
                vec![("name".into(), extension.name().as_str().to_string())]
            }
            EntityDraft::Partition { partition, .. } => table_identifier_warning_names(partition),
            EntityDraft::RlsPolicy { policy, .. } => {
                vec![("name".into(), policy.name().as_str().to_string())]
            }
            _ => Vec::new(),
        },
        EditOperation::Delete(_) => Vec::new(),
    }
}

fn table_identifier_warning_names(table: &Table) -> Vec<(String, String)> {
    let mut names = vec![("name".into(), table.name().as_str().to_string())];
    for (index, column) in table.columns().iter().enumerate() {
        names.push((
            FieldPath::new("columns")
                .at(index)
                .field("name")
                .to_string(),
            column.name().as_str().to_string(),
        ));
    }
    for (index, constraint) in table.constraints().iter().enumerate() {
        names.push((
            FieldPath::new("constraints")
                .at(index)
                .field("name")
                .to_string(),
            constraint.name().as_str().to_string(),
        ));
    }
    for (index, index_def) in table.indexes().iter().enumerate() {
        names.push((
            FieldPath::new("indexes")
                .at(index)
                .field("name")
                .to_string(),
            index_def.name().as_str().to_string(),
        ));
    }
    names
}

fn domain_identifier_warning_names(domain: &DomainType) -> Vec<(String, String)> {
    let mut names = vec![("name".into(), domain.name().as_str().to_string())];
    for (index, check) in domain.check_constraints().iter().enumerate() {
        if let Some(check_name) = check.name() {
            names.push((
                FieldPath::new("checkConstraints")
                    .at(index)
                    .field("name")
                    .to_string(),
                check_name.as_str().to_string(),
            ));
        }
    }
    names
}

fn composite_identifier_warning_names(composite: &CompositeType) -> Vec<(String, String)> {
    let mut names = vec![("name".into(), composite.name().as_str().to_string())];
    for (index, attribute) in composite.attributes().iter().enumerate() {
        names.push((
            FieldPath::new("attributes")
                .at(index)
                .field("name")
                .to_string(),
            attribute.name().as_str().to_string(),
        ));
    }
    names
}

fn view_identifier_warning_names(view: &View) -> Vec<(String, String)> {
    view_like_column_warning_names(view.name(), view.columns())
}

fn materialized_view_identifier_warning_names(view: &MaterializedView) -> Vec<(String, String)> {
    let mut names = view_like_column_warning_names(view.name(), view.columns());
    for (index, index_def) in view.indexes().iter().enumerate() {
        names.push((
            FieldPath::new("indexes")
                .at(index)
                .field("name")
                .to_string(),
            index_def.name().as_str().to_string(),
        ));
    }
    names
}

fn view_like_column_warning_names(
    name: &ObjectName,
    columns: &[ViewColumn],
) -> Vec<(String, String)> {
    let mut names = vec![("name".into(), name.as_str().to_string())];
    for (index, column) in columns.iter().enumerate() {
        names.push((
            FieldPath::new("columns")
                .at(index)
                .field("name")
                .to_string(),
            column.name().as_str().to_string(),
        ));
    }
    names
}

fn routine_identifier_warning_names(
    name: &ObjectName,
    arguments: &[Argument],
) -> Vec<(String, String)> {
    let mut names = vec![("name".into(), name.as_str().to_string())];
    for (index, argument) in arguments.iter().enumerate() {
        if let Some(argument_name) = argument.name() {
            names.push((
                FieldPath::new("arguments")
                    .at(index)
                    .field("name")
                    .to_string(),
                argument_name.as_str().to_string(),
            ));
        }
    }
    names
}

fn args_for_kind(kind: &DiagnosticKind) -> BTreeMap<String, String> {
    let mut args = BTreeMap::new();
    match kind {
        DiagnosticKind::UnsupportedRename { entity, field } => {
            args.insert("entity".into(), entity.clone());
            args.insert("field".into(), field.clone());
        }
        DiagnosticKind::IdentifierTooLong { len, max } => {
            args.insert("len".to_string(), len.to_string());
            args.insert("max".to_string(), max.to_string());
        }
        DiagnosticKind::DuplicateName { name } => {
            args.insert("name".to_string(), name.clone());
        }
        DiagnosticKind::SerialAndGenerated { data_type } => {
            args.insert("dataType".to_string(), data_type.clone());
        }
        DiagnosticKind::MissingReferencedTable { qualified_name } => {
            args.insert("qualifiedName".to_string(), qualified_name.clone());
        }
        DiagnosticKind::MissingReferencedColumn {
            qualified_name,
            column,
        } => {
            args.insert("qualifiedName".to_string(), qualified_name.clone());
            args.insert("column".to_string(), column.clone());
        }
        DiagnosticKind::MissingParentColumn { column } => {
            args.insert("column".to_string(), column.clone());
        }
        DiagnosticKind::MissingReference {
            qualified_name,
            target_kind,
        }
        | DiagnosticKind::ExternalReferenceResolves {
            qualified_name,
            target_kind,
        } => {
            args.insert("qualifiedName".to_string(), qualified_name.clone());
            args.insert("targetKind".to_string(), target_kind.clone());
        }
        DiagnosticKind::DuplicateEntityId { id } => {
            args.insert("id".to_string(), id.clone());
        }
        DiagnosticKind::IdentifierBlank
        | DiagnosticKind::IdentifierContainsNul
        | DiagnosticKind::ReservedWord => {}
    }
    args
}

/// The number `N` of the `…_draft_N` id `id`, or 0 when `id` is not a
/// draft id this state could have minted. It reads the digits after the
/// last `_draft_` (`tbl_part_draft_7` is 7; `a1_draft_5` is 5), and only
/// a suffix that fits `u32` counts: a larger one can never be reached by
/// a session that mints one id per user action, and capping it keeps
/// `draft_seq += 1` from overflowing on a hand-edited id.
fn draft_suffix(id: &str) -> u64 {
    let Some((_, tail)) = id.rsplit_once("_draft_") else {
        return 0;
    };
    if tail.is_empty() || !tail.bytes().all(|byte| byte.is_ascii_digit()) {
        return 0;
    }
    tail.parse::<u32>().map_or(0, u64::from)
}

/// The highest draft-id number any entity of the model holds, over every
/// id-bearing family the project reader checks
/// ([`pg_schema_core::project::visit_entity_ids`] owns that list). A
/// minted id is `{prefix}_draft_{seq}` (the `default_new_*` functions),
/// so seeding `draft_seq` with this value keeps every id a session mints
/// clear of every id the model it edits already holds.
fn highest_draft_suffix(schemas: &[SchemaModel], extensions: &[Extension]) -> u64 {
    let labels = vec![String::new(); schemas.len()];
    let mut highest = 0;
    let Ok(()) = visit_entity_ids::<Infallible>(schemas, &labels, extensions, |id, _, _| {
        highest = highest.max(draft_suffix(id.as_str()));
        Ok(())
    });
    highest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_rename_diagnostic_carries_entity_and_field_for_localization() {
        let args = args_for_kind(&DiagnosticKind::UnsupportedRename {
            entity: "view_orders".into(),
            field: "definition".into(),
        });
        assert_eq!(args.get("entity").map(String::as_str), Some("view_orders"));
        assert_eq!(args.get("field").map(String::as_str), Some("definition"));
    }

    #[test]
    fn rename_confirm_retargets_a_row_typed_column_naming_the_renamed_schema() {
        // R2 regression (`plans/plan-readiness-fixes-code-quality.md`'s
        // re-verification cycle): a qualified `dataType` naming the
        // schema being renamed (here, "holder"'s row-typed reference to
        // "orders") is structured enough to retarget, never a reason to
        // refuse the whole rename -- this used to be, and must not again
        // become, `ConfirmResult::Rejected`.
        let schemas = vec![schema_with_tables(
            "sales",
            "sales",
            vec![
                simple_table(
                    "orders",
                    "orders",
                    vec![simple_column("id", "id", "integer")],
                ),
                simple_table(
                    "holder",
                    "holder",
                    vec![simple_column("holder_value", "value", "sales.orders")],
                ),
            ],
        )];
        let mut session = EditSessionState::new(EditOperationService::new(schemas.clone(), vec![]));
        assert!(session.load_schema("sales"));
        session.set_name("warehouse");

        let result = session.confirm();

        assert!(
            matches!(result, ConfirmResult::Committed { .. }),
            "expected Committed, got {result:?}"
        );
        assert!(session.diagnostic_for("name").is_none());
        let holder = session.service().schemas()[0]
            .tables()
            .iter()
            .find(|table| table.name().as_str() == "holder")
            .expect("holder survives the rename, only its own schema renamed");
        assert_eq!(
            holder.columns()[0].data_type().as_str(),
            "warehouse.orders",
            "the schema segment retargets; the referenced table name is preserved verbatim"
        );
        assert_eq!(session.name(), "warehouse");
        assert!(session.service().can_undo());
        assert_eq!(session.apply_error_key(), None);
    }

    #[test]
    fn unsupported_rename_confirm_exposes_localized_diagnostic_and_keeps_input() {
        // A domain's own `baseType` is never retargeted: `checks.rs`'s
        // `retarget_data_type` applies to the `dataType` of a table, view
        // or materialized-view column only, so a schema rename that
        // qualifies any other `dataType` with the old schema is refused --
        // this scenario stays refused, proving the UI-level
        // diagnostic-exposure/keeps-input surface this file owns still
        // works once the retargeting case above stopped exercising it.
        let schemas = vec![SchemaModel::new(
            id("sales"),
            name("sales"),
            None,
            Vec::new(),
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            vec![DomainType::new(
                id("d_status"),
                name("d_status"),
                data_type("sales.status"),
                None,
                false,
                None,
                Vec::new(),
                None,
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let mut session = EditSessionState::new(EditOperationService::new(schemas.clone(), vec![]));
        assert!(session.load_schema("sales"));
        session.set_name("warehouse");
        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_key("name"),
            Some("error-edit-unsupported-rename")
        );
        assert_eq!(
            session
                .diagnostic_args("name")
                .get("entity")
                .map(String::as_str),
            Some("d_status")
        );
        assert_eq!(
            session
                .diagnostic_args("name")
                .get("field")
                .map(String::as_str),
            Some("baseType")
        );
        assert_eq!(session.name(), "warehouse");
        assert_eq!(session.service().schemas(), schemas);
        assert!(!session.service().can_undo());
        assert_eq!(session.apply_error_key(), None);
    }
    use pg_schema_core::editing::{EntityKind, MAX_IDENTIFIER_BYTES};
    use pg_schema_core::model::{
        AccessMethod, Column, ColumnGenerationRule, ColumnOrExpression, CompositeAttribute,
        CompositeType, Constraint, ConstraintKind, DataType, Deferrability, DeleteAction,
        DomainCheckConstraint, DomainType, EntityId, EnumType, Extension, ExtensionVersion,
        IdentityGeneration, Index, IndexColumn, MatchType, ObjectName, PartitionMembership,
        PolicyCommand, Reference, ReferentialAction, RlsPolicy, RowSecurity, SchemaModel, Sequence,
        SortOrder,
    };

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn empty_schema(schema_id: &str, schema_name: &str) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_enum(schema_id: &str, schema_name: &str, enum_name: &str) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            vec![EnumType::new(
                id("enm_role"),
                name(enum_name),
                vec!["admin".into()],
                None,
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn simple_column(column_id: &str, column_name: &str, type_name: &str) -> Column {
        Column::new(
            id(column_id),
            name(column_name),
            data_type(type_name),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn simple_table(table_id: &str, table_name: &str, columns: Vec<Column>) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            columns,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn schema_with_tables(schema_id: &str, schema_name: &str, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            tables,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn table_with_fk(
        table_id: &str,
        table_name: &str,
        constraint_id: &str,
        constraint_name: &str,
        referenced: &str,
        external: bool,
    ) -> Table {
        let fk = Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into()],
                referenced_table: Reference::new(referenced, external).unwrap(),
                referenced_columns: vec!["id".into()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id", "integer")],
            vec![fk],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    #[test]
    fn load_create_schema_fills_a_default_name_without_committing() {
        let mut session = EditSessionState::default();

        session.load_create_schema();

        assert_eq!(session.name(), "schema");
        assert!(session.service().schemas().is_empty());
        assert!(!session.service().can_undo());
        assert!(session.last_outcome().is_none());
    }

    #[test]
    fn load_schema_copies_the_existing_name_into_the_session() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_schema("sales"));
        assert_eq!(session.name(), "sales");
        assert!(!session.load_schema("missing"));
    }

    #[test]
    fn blank_name_on_confirm_surfaces_on_name_and_does_not_mutate() {
        let mut session = EditSessionState::default();
        session.load_create_schema();
        session.set_name("");

        let result = session.confirm();

        assert_eq!(result, ConfirmResult::Rejected);
        let diagnostic = session.diagnostic_for("name").expect("name diagnostic");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::IdentifierBlank);
        assert_eq!(diagnostic.severity(), Severity::Error);
        assert_eq!(
            session.diagnostic_key("name"),
            Some("error-edit-identifier-blank")
        );
        assert!(session.service().schemas().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn too_long_identifier_surfaces_on_name_with_len_and_max_args() {
        let mut session = EditSessionState::default();
        session.load_create_schema();
        let too_long = "a".repeat(MAX_IDENTIFIER_BYTES + 1);
        session.set_name(&too_long);

        let result = session.confirm();

        assert_eq!(result, ConfirmResult::Rejected);
        let diagnostic = session.diagnostic_for("name").expect("name diagnostic");
        assert_eq!(
            diagnostic.kind(),
            &DiagnosticKind::IdentifierTooLong {
                len: MAX_IDENTIFIER_BYTES + 1,
                max: MAX_IDENTIFIER_BYTES,
            }
        );
        let args = session.diagnostic_args("name");
        assert_eq!(args.get("len").map(String::as_str), Some("64"));
        assert_eq!(args.get("max").map(String::as_str), Some("63"));
        assert!(session.service().schemas().is_empty());
    }

    #[test]
    fn nested_too_long_column_name_surfaces_on_the_field_path() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        let too_long = "a".repeat(MAX_IDENTIFIER_BYTES + 1);
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_long", &too_long, "integer")],
            ),
        );

        let result = session.confirm();

        assert_eq!(result, ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("columns[0].name")
            .expect("nested field path");
        assert!(matches!(
            diagnostic.kind(),
            DiagnosticKind::IdentifierTooLong { .. }
        ));
        assert!(
            session
                .service()
                .schemas()
                .iter()
                .all(|schema| schema.tables().is_empty())
        );
    }

    #[test]
    fn duplicate_name_surfaces_on_name_and_does_not_mutate() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_schema();
        session.set_name("sales");
        let before = session.service().schemas().to_vec();

        let result = session.confirm();

        assert_eq!(result, ConfirmResult::Rejected);
        let diagnostic = session.diagnostic_for("name").expect("duplicate");
        assert!(matches!(
            diagnostic.kind(),
            DiagnosticKind::DuplicateName { .. }
        ));
        assert_eq!(
            session.diagnostic_key("name"),
            Some("error-edit-duplicate-name")
        );
        assert_eq!(session.service().schemas(), before.as_slice());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn successful_confirm_returns_snapshot_and_changed_set() {
        let mut session = EditSessionState::default();
        session.load_create_schema();
        session.set_name("hr");

        let result = session.confirm();

        match result {
            ConfirmResult::Committed {
                snapshot_id,
                changed_names,
            } => {
                assert_eq!(snapshot_id, 1);
                assert_eq!(changed_names, vec!["hr".to_string()]);
            }
            other => panic!("expected committed, got {other:?}"),
        }
        assert_eq!(session.service().schemas().len(), 1);
        assert_eq!(session.service().schemas()[0].name().as_str(), "hr");
        assert!(session.service().can_undo());
        assert!(session.diagnostic_for("name").is_none());
        let outcome = session.last_outcome().expect("outcome retained");
        assert_eq!(outcome.changed()[0].kind(), EntityKind::Schema);
    }

    #[test]
    fn reserved_word_warning_is_non_blocking_and_still_commits() {
        let mut session = EditSessionState::default();
        session.load_create_schema();
        session.set_name("select");

        let result = session.confirm();

        assert!(result.is_committed());
        assert_eq!(session.service().schemas()[0].name().as_str(), "select");
        let diagnostic = session.diagnostic_for("name").expect("warning");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
        assert_eq!(
            session.diagnostic_key("name"),
            Some("warning-edit-reserved-word")
        );
    }

    #[test]
    fn nested_reserved_word_column_warning_surfaces_after_confirm() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_select", "select", "integer")],
            ),
        );

        assert!(session.confirm().is_committed());
        let diagnostic = session
            .diagnostic_for("columns[0].name")
            .expect("nested reserved-word warning");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
    }

    #[test]
    fn apply_failure_other_than_invalid_sets_apply_error_key() {
        let mut session = EditSessionState::default();
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id", "integer")],
            ),
        );

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(session.apply_error_key(), Some("error-edit-apply-failed"));
        assert!(session.diagnostic_for("name").is_none());
        assert!(session.service().schemas().is_empty());
    }

    /// Operator ruling D1(a) + D1(b) together: part 1
    /// (`crates/core/src/editing/validation/contradictions.rs`) now
    /// refuses this Remove-column commit; part 2 makes that refusal
    /// visible. Before D1(b), `CommitError::Invalid`'s arm always
    /// cleared `apply_error_key`, and the table editor renders per-field
    /// diagnostics only under its own `columns`/`constraints`/`indexes`/
    /// `rlsPolicies`/`triggers`/`name` paths — never the unprefixed
    /// `referencedColumns[0]` this new check emits (it belongs to
    /// `order_items`'s foreign key, not to any field on the `orders`
    /// draft) — so Confirm would reject with nothing on screen. This is
    /// exactly the "Confirm does nothing" shape the ruling names.
    #[test]
    fn table_update_dropping_a_column_a_foreign_key_elsewhere_still_names_sets_a_generic_apply_error_key()
     {
        let orders = simple_table(
            "tbl_orders",
            "orders",
            vec![simple_column("col_id", "id", "integer")],
        );
        let order_items = table_with_fk(
            "tbl_order_items",
            "order_items",
            "con_order_items_order_fk",
            "order_items_order_fk",
            "sales.orders",
            false,
        );
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![orders, order_items],
            )],
            Vec::new(),
        ));

        assert!(session.load_table("sales", "orders"));
        session.remove_column(0);

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.apply_error_key(),
            Some("error-edit-invalid-elsewhere"),
            "confirm must not silently do nothing when the only diagnostic is one this editor \
             has no field for"
        );
        assert!(
            session.diagnostic_for("referencedColumns[0]").is_some(),
            "the diagnostic itself is still recorded, just rendered nowhere by this editor"
        );
        let orders_columns = session
            .service()
            .schemas()
            .iter()
            .flat_map(|schema| schema.tables())
            .find(|table| table.name().as_str() == "orders")
            .map(|table| table.columns().len());
        assert_eq!(
            orders_columns,
            Some(1),
            "the rejected update must not have mutated the model"
        );
    }

    /// Stage-2 finding 1 repair: `TABLE_KNOWN_FIELD_ROOTS` used to
    /// wrongly keep `constraints` / `indexes` / `rlsPolicies` /
    /// `triggers`, on a doc comment's claim that the table editor
    /// rendered diagnostics under all of them — it renders none. So a
    /// table's own primary key still naming a column the same `Update`
    /// drops committed with `apply_error_key` staying `None` and nothing
    /// on screen: the same "Confirm does nothing visible" shape D1(b)
    /// exists to close, reached here with no cross-table reference
    /// involved at all. `table_with_constraint_and_index`'s `orders_pk`
    /// names `id`; dropping column 0 ("id") leaves the PK naming a
    /// column the draft no longer has.
    #[test]
    fn table_update_dropping_a_column_its_own_primary_key_still_lists_sets_a_generic_apply_error_key()
     {
        let mut session = session_with_orders();

        assert!(session.load_table("sales", "orders"));
        session.remove_column(0);

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.apply_error_key(),
            Some("error-edit-invalid-elsewhere"),
            "a diagnostic anchored under this table's own constraints/indexes/\
             rlsPolicies/triggers is rendered nowhere by this editor either"
        );
        assert!(
            session
                .diagnostic_for("constraints[0].columns[0]")
                .is_some()
        );
    }

    /// Stage-2 finding 2 repair: `unrendered_invalid_key` used to scan
    /// every diagnostic regardless of severity. `orders`'s primary key
    /// is named "select" — a reserved word — so every apply of this
    /// table draft carries a non-blocking `Severity::Warning` at
    /// `constraints[0].name`, a root the table editor renders nowhere.
    /// Setting column 0 to `serial` plus a generated expression raises
    /// the actual blocking `Severity::Error`
    /// (`DiagnosticKind::SerialAndGenerated`) at
    /// `columns[0].generatedExpression`, under the `columns` root the
    /// table editor does render — unlike a blank column name, this
    /// combination passes the UI-side `assemble_columns` check
    /// untouched, so the operation still reaches
    /// `EditOperationService::apply` and its composed report. Before the
    /// fix, the unrendered warning alone was enough to raise the generic
    /// "error-edit-invalid-elsewhere" banner even though the real
    /// rejection reason was already on screen — pointing the user away
    /// from it.
    #[test]
    fn table_update_rejected_for_a_rendered_reason_ignores_an_unrendered_reserved_word_warning() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_reserved_word_constraint()],
            )],
            Vec::new(),
        ));

        assert!(session.load_table("sales", "orders"));
        session.set_column_data_type(0, "serial");
        session.set_column_generation_kind(0, "generated");
        session.set_column_generated_expression(0, "1");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.apply_error_key(),
            None,
            "the real rejection reason (serial plus a generated expression) is \
             already rendered under the columns root; an unrendered reserved-word \
             warning elsewhere must not raise the generic banner"
        );
        let column_error = session
            .diagnostic_for("columns[0].generatedExpression")
            .expect("serial-plus-generated error");
        assert_eq!(
            column_error.kind(),
            &DiagnosticKind::SerialAndGenerated {
                data_type: "serial".into(),
            }
        );
        assert_eq!(column_error.severity(), Severity::Error);
        let constraint_warning = session
            .diagnostic_for("constraints[0].name")
            .expect("reserved-word warning on the constraint name");
        assert_eq!(constraint_warning.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(constraint_warning.severity(), Severity::Warning);
    }

    #[test]
    fn cancel_is_not_calling_confirm_and_is_not_a_history_step() {
        let mut session = EditSessionState::default();
        session.load_create_schema();
        session.set_name("hr");

        assert!(session.service().schemas().is_empty());
        assert!(!session.service().can_undo());
        assert!(session.last_outcome().is_none());
    }

    #[test]
    fn data_types_come_from_the_session_not_qml_and_include_model_types() {
        let session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_enum("sch_hr", "hr", "employee_role")],
            Vec::new(),
        ));

        let types = session.data_types();
        assert!(types.contains(&"integer".to_string()));
        assert!(types.contains(&"text".to_string()));
        assert!(types.contains(&"hr.employee_role".to_string()));
        assert_eq!(types.iter().filter(|t| *t == "integer").count(), 1);
    }

    #[test]
    fn column_names_come_from_the_loaded_table_draft() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![
                    simple_column("col_id", "id", "integer"),
                    simple_column("col_name", "label", "text"),
                ],
            ),
        );

        assert_eq!(
            session.column_names(),
            vec!["id".to_string(), "label".to_string()]
        );
        assert_eq!(session.data_type(), "integer");
        assert_eq!(session.selected_column(), "id");
    }

    #[test]
    fn sql_body_is_stored_as_is() {
        let mut session = EditSessionState::default();
        session.load_create_schema();
        session.set_sql_body("SELECT 1 FROM orders WHERE id = 1");

        assert_eq!(session.sql_body(), "SELECT 1 FROM orders WHERE id = 1");
        session.confirm();
        // Schema confirm ignores the body; it is just retained on the session.
        assert_eq!(session.sql_body(), "SELECT 1 FROM orders WHERE id = 1");
    }

    #[test]
    fn serial_and_generated_surfaces_on_the_column_data_type_field_path() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![Column::new(
                    id("col_id"),
                    name("id"),
                    data_type("serial"),
                    None,
                    true,
                    ColumnGenerationRule::GeneratedExpression("1".into()),
                    None,
                )],
            ),
        );

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("columns[0].dataType")
            .expect("SerialAndGenerated on the type picker FieldPath");
        assert!(matches!(
            diagnostic.kind(),
            DiagnosticKind::SerialAndGenerated { .. }
        ));
        assert_eq!(
            session.diagnostic_key("columns[0].dataType"),
            Some("error-edit-serial-and-generated")
        );
        assert!(
            session
                .service()
                .schemas()
                .iter()
                .all(|schema| schema.tables().is_empty())
        );
    }

    #[test]
    fn load_create_table_in_schema_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_table_in("sales"));
        assert_eq!(session.name(), "table");
        assert_eq!(session.column_count(), 1);
        assert_eq!(session.column_name(0), "id");
        assert!(session.service().schemas()[0].tables().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn confirming_a_new_table_exposes_its_id_for_fr003_placement() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_table_in("sales"));
        session.set_name("orders");

        assert!(session.confirm().is_committed());
        let ids = session.changed_diagram_node_ids();
        assert_eq!(ids.len(), 1);
        assert_eq!(
            ids[0],
            session.service().schemas()[0].tables()[0].id().clone()
        );
    }

    /// Plan step 20, option (C): creating the table an external foreign key
    /// points at reclassifies the key in the same commit, and the table that
    /// owns the key is reported, so the diagram handoff reaches it and draws
    /// the new edge (`layout/graph.rs` stops skipping the key).
    #[test]
    fn confirming_the_target_of_an_external_foreign_key_exposes_the_owning_table_for_placement() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![table_with_fk(
                        "tbl_orders",
                        "orders",
                        "con_orders_fk",
                        "orders_fk",
                        "hr.employees",
                        true,
                    )],
                ),
                empty_schema("sch_hr", "hr"),
            ],
            Vec::new(),
        ));
        session.load_create_table(
            name("hr"),
            simple_table(
                "tbl_employees",
                "employees",
                vec![simple_column("col_emp_id", "id", "integer")],
            ),
        );

        assert!(session.confirm().is_committed());

        let ids = session.changed_diagram_node_ids();
        assert!(ids.contains(&id("tbl_orders")), "{ids:?}");
        assert!(ids.contains(&id("tbl_employees")), "{ids:?}");
    }

    /// Plan step 20: the foreign key lacks a referenced column on the table
    /// the create would make it resolve to. The refusal has no field (the key
    /// lies outside the drafted table), so the generic banner key renders it.
    #[test]
    fn table_create_over_an_external_foreign_key_lacking_a_referenced_column_sets_the_generic_key()
    {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![table_with_fk(
                        "tbl_orders",
                        "orders",
                        "con_orders_fk",
                        "orders_fk",
                        "hr.employees",
                        true,
                    )],
                ),
                empty_schema("sch_hr", "hr"),
            ],
            Vec::new(),
        ));
        session.load_create_table(
            name("hr"),
            simple_table(
                "tbl_employees",
                "employees",
                vec![simple_column("col_badge", "badge", "integer")],
            ),
        );

        assert_eq!(session.confirm(), ConfirmResult::Rejected);

        assert_eq!(
            session.apply_error_key(),
            Some("error-edit-invalid-elsewhere")
        );
        assert!(session.service().schemas()[1].tables().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn confirming_a_schema_does_not_expose_diagram_node_ids() {
        let mut session = EditSessionState::default();
        session.load_create_schema();
        session.set_name("hr");

        assert!(session.confirm().is_committed());
        assert!(session.changed_diagram_node_ids().is_empty());
    }

    #[test]
    fn confirming_a_new_partition_exposes_its_id_for_fr003_placement() {
        let mut session = session_with_orders();
        assert!(session.load_create_partition("sales", "orders"));
        session.set_name("orders_2024");

        assert!(session.confirm().is_committed());
        let ids = session.changed_diagram_node_ids();
        let partition = session.service().schemas()[0]
            .tables()
            .iter()
            .find(|table| table.name().as_str() == "orders_2024")
            .expect("partition table");
        assert_eq!(ids, vec![partition.id().clone()]);
    }

    #[test]
    fn load_table_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![Table::new(
                    id("tbl_orders"),
                    name("orders"),
                    Some("order rows".into()),
                    true,
                    vec![simple_column("col_id", "id", "integer")],
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    RowSecurity::new(false, false),
                    Vec::new(),
                    None,
                    None,
                )],
            )],
            Vec::new(),
        ));

        assert!(session.load_table("sales", "orders"));
        assert_eq!(session.name(), "orders");
        assert_eq!(session.comment(), "order rows");
        assert!(session.unlogged());
        assert_eq!(session.column_count(), 1);
        assert_eq!(session.column_name(0), "id");
        assert!(!session.load_table("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
        assert!(!session.service().can_undo());
    }

    #[test]
    fn applying_a_model_that_drops_the_loaded_entity_dismisses_the_draft() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![Table::new(
                    id("tbl_orders"),
                    name("orders"),
                    None,
                    false,
                    vec![simple_column("col_id", "id", "integer")],
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    RowSecurity::new(false, false),
                    Vec::new(),
                    None,
                    None,
                )],
            )],
            Vec::new(),
        ));
        assert!(session.load_table("sales", "orders"));
        session.set_name("renamed");

        session.apply_live_model(vec![empty_schema("sch_sales", "sales")], Vec::new());

        assert!(session.target_missing());
        assert!(session.editor_dismissed());
        assert_eq!(
            session.dismiss_notice_key(),
            Some("edit-editor-target-missing-message")
        );
        assert!(session.name().is_empty(), "unconfirmed input is discarded");
        assert!(session.service().schemas()[0].tables().is_empty());
    }

    #[test]
    fn a_create_draft_is_not_dismissed_when_the_model_is_replaced() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_table_in("sales"));
        session.set_name("orders");

        session.apply_live_model(vec![empty_schema("sch_hr", "hr")], Vec::new());

        assert!(!session.target_missing());
        assert!(!session.editor_dismissed());
        assert_eq!(session.name(), "orders");
        assert_eq!(session.service().schemas()[0].name().as_str(), "hr");
    }

    #[test]
    fn confirm_is_rejected_while_editing_is_locked() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_table_in("sales"));
        session.set_name("orders");
        session.set_editing_locked(true);

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert!(session.service().schemas()[0].tables().is_empty());
        assert_eq!(session.apply_error_key(), Some("edit-locked-import"));
    }

    #[test]
    fn confirm_delete_is_rejected_while_editing_is_locked() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id", "integer")],
                )],
            )],
            Vec::new(),
        ));
        assert!(session.analyze_delete("table", "sales", "orders", ""));
        session.set_editing_locked(true);

        assert_eq!(session.confirm_delete(), ConfirmResult::Rejected);
        assert_eq!(session.service().schemas()[0].tables().len(), 1);
        assert_eq!(session.apply_error_key(), Some("edit-locked-import"));
    }

    #[test]
    fn undo_is_rejected_while_editing_is_locked() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_table_in("sales"));
        session.set_name("orders");
        assert!(session.confirm().is_committed());
        session.set_editing_locked(true);

        assert!(!session.undo());
        assert_eq!(session.service().schemas()[0].tables().len(), 1);
        assert_eq!(session.apply_error_key(), Some("edit-locked-import"));
    }

    #[test]
    fn column_draft_mutations_do_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id", "integer")],
            ),
        );
        session.set_column_name(0, "order_id");
        session.set_column_comment(0, "pk");
        session.add_column();
        session.set_column_name(1, "label");
        session.set_column_data_type(1, "text");

        assert_eq!(session.column_name(0), "order_id");
        assert_eq!(session.column_comment(0), "pk");
        assert_eq!(session.column_count(), 2);
        assert_eq!(session.column_names(), vec!["order_id", "label"]);
        assert!(session.service().schemas()[0].tables().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn confirm_table_create_commits_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id", "integer")],
            ),
        );
        session.set_comment("order rows");
        session.set_unlogged(true);

        let result = session.confirm();

        assert!(result.is_committed());
        assert_eq!(session.service().history().len(), 2);
        let table = &session.service().schemas()[0].tables()[0];
        assert_eq!(table.name().as_str(), "orders");
        assert_eq!(table.comment(), Some("order rows"));
        assert!(table.unlogged());
        assert_eq!(table.columns()[0].name().as_str(), "id");
    }

    #[test]
    fn set_generation_kind_default_then_confirm_stores_the_expression() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id", "integer")],
            ),
        );
        session.set_column_generation_kind(0, "default");
        assert_eq!(session.column_generation_kind(0), "default");
        session.set_column_default_expression(0, "0");

        assert!(session.confirm().is_committed());
        assert_eq!(
            session.service().schemas()[0].tables()[0].columns()[0].generation_rule(),
            &ColumnGenerationRule::DefaultExpression("0".into())
        );
    }

    #[test]
    fn set_generation_kind_generated_then_confirm_stores_the_expression() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id", "integer")],
            ),
        );
        session.set_column_generation_kind(0, "generated");
        assert_eq!(session.column_generation_kind(0), "generated");
        session.set_column_generated_expression(0, "1");

        assert!(session.confirm().is_committed());
        assert_eq!(
            session.service().schemas()[0].tables()[0].columns()[0].generation_rule(),
            &ColumnGenerationRule::GeneratedExpression("1".into())
        );
    }

    #[test]
    fn set_generation_kind_identity_then_confirm_stores_identity() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id", "integer")],
            ),
        );
        session.set_column_generation_kind(0, "identity");
        assert_eq!(session.column_generation_kind(0), "identity");
        assert_eq!(session.column_identity_generation(0), "always");

        assert!(session.confirm().is_committed());
        match session.service().schemas()[0].tables()[0].columns()[0].generation_rule() {
            ColumnGenerationRule::Identity(IdentityGeneration::Always, _) => {}
            other => panic!("expected identity always, got {other:?}"),
        }
    }

    #[test]
    fn cancel_of_a_table_draft_is_not_a_history_step() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_table(
            name("sales"),
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id", "integer")],
            ),
        );
        session.set_name("invoices");

        assert!(session.service().schemas()[0].tables().is_empty());
        assert!(!session.service().can_undo());
        assert!(session.last_outcome().is_none());
    }

    #[test]
    fn analyze_delete_lists_dependents() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_hr",
                    "hr",
                    vec![simple_table(
                        "tbl_employees",
                        "employees",
                        vec![simple_column("col_id", "id", "integer")],
                    )],
                ),
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![table_with_fk(
                        "tbl_orders",
                        "orders",
                        "con_fk",
                        "orders_employees_fk",
                        "hr.employees",
                        false,
                    )],
                ),
            ],
            Vec::new(),
        ));

        assert!(session.analyze_delete("table", "hr", "employees", ""));
        assert_eq!(
            session.delete_dependent_names(),
            vec!["sales.orders.orders_employees_fk".to_string()]
        );
        assert_eq!(
            session.delete_dependent_kinds(),
            vec!["constraint".to_string()]
        );
        assert!(session.delete_external_names().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn analyze_delete_of_an_extension_uses_install_schema_not_the_tree_schema() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_hr", "hr")],
            vec![sample_extension()],
        ));

        assert!(session.analyze_delete("extension", "hr", "pgcrypto", ""));
        assert!(session.confirm_delete().is_committed());
        assert!(session.service().extensions().is_empty());
    }

    #[test]
    fn analyze_delete_lists_externals_as_informational() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_fk(
                    "tbl_orders",
                    "orders",
                    "con_fk",
                    "orders_legacy_fk",
                    "other_app.legacy_customers",
                    true,
                )],
            )],
            Vec::new(),
        ));

        assert!(session.analyze_delete("table", "sales", "orders", ""));
        assert!(session.delete_dependent_names().is_empty());
        assert_eq!(
            session.delete_external_names(),
            vec!["other_app.legacy_customers".to_string()]
        );
        assert_eq!(session.delete_external_kinds(), vec!["table".to_string()]);
    }

    #[test]
    fn confirm_delete_cascades_and_is_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_hr",
                    "hr",
                    vec![simple_table(
                        "tbl_employees",
                        "employees",
                        vec![simple_column("col_id", "id", "integer")],
                    )],
                ),
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![table_with_fk(
                        "tbl_orders",
                        "orders",
                        "con_fk",
                        "orders_employees_fk",
                        "hr.employees",
                        false,
                    )],
                ),
            ],
            Vec::new(),
        ));
        assert!(session.analyze_delete("table", "hr", "employees", ""));

        let result = session.confirm_delete();

        assert!(result.is_committed());
        assert_eq!(session.service().history().len(), 2);
        assert!(
            session
                .service()
                .schemas()
                .iter()
                .find(|schema| schema.name().as_str() == "hr")
                .unwrap()
                .tables()
                .is_empty()
        );
        let sales = session
            .service()
            .schemas()
            .iter()
            .find(|schema| schema.name().as_str() == "sales")
            .unwrap();
        assert!(sales.tables()[0].constraints().is_empty());
    }

    #[test]
    fn cancel_delete_leaves_the_model_and_history_unchanged() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id", "integer")],
                )],
            )],
            Vec::new(),
        ));
        assert!(session.analyze_delete("table", "sales", "orders", ""));

        assert_eq!(session.service().schemas()[0].tables().len(), 1);
        assert_eq!(session.service().history().len(), 1);
        assert!(!session.service().can_undo());
    }

    #[test]
    fn schema_delete_analyze_lists_occupants() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id", "integer")],
                )],
            )],
            Vec::new(),
        ));

        assert!(session.analyze_delete("schema", "sales", "sales", ""));
        assert!(
            session
                .delete_dependent_names()
                .iter()
                .any(|name| name == "sales.orders")
        );
        assert!(
            session
                .delete_dependent_kinds()
                .iter()
                .any(|kind| kind == "table")
        );
    }

    #[test]
    fn confirm_delete_of_a_missing_target_sets_apply_error_key() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.analyze_delete("table", "sales", "orders", ""));

        assert_eq!(session.confirm_delete(), ConfirmResult::Rejected);
        assert_eq!(session.apply_error_key(), Some("error-edit-apply-failed"));
        assert_eq!(session.service().history().len(), 1);
    }

    fn primary_key(constraint_id: &str, constraint_name: &str, columns: &[&str]) -> Constraint {
        Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::PrimaryKey {
                columns: columns.iter().map(|column| (*column).to_string()).collect(),
                include: Vec::new(),
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn btree_index(index_id: &str, index_name: &str, column: &str) -> Index {
        Index::new(
            id(index_id),
            name(index_name),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![IndexColumn::new(
                ColumnOrExpression::Column(column.to_string()),
                None,
                Some(SortOrder::Asc),
                None,
                None,
            )],
            Vec::new(),
            false,
            None,
        )
    }

    fn table_with_constraint_and_index() -> Table {
        Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![
                simple_column("col_id", "id", "integer"),
                simple_column("col_label", "label", "text"),
            ],
            vec![primary_key("con_pk", "orders_pk", &["id"])],
            vec![btree_index("idx_label", "orders_label_idx", "label")],
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    /// Same shape as [`table_with_constraint_and_index`], but the
    /// primary key's own name ("select") is a PostgreSQL reserved word
    /// — a non-blocking [`Severity::Warning`] `constraints[0].name`
    /// diagnostic every apply of this table draft carries, regardless
    /// of whether the apply is otherwise valid.
    fn table_with_reserved_word_constraint() -> Table {
        Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![
                simple_column("col_id", "id", "integer"),
                simple_column("col_label", "label", "text"),
            ],
            vec![primary_key("con_pk", "select", &["id"])],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn session_with_orders() -> EditSessionState {
        EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_constraint_and_index()],
            )],
            Vec::new(),
        ))
    }

    fn schema_with_view(schema_id: &str, schema_name: &str, view: View) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![view],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_matview(
        schema_id: &str,
        schema_name: &str,
        view: MaterializedView,
    ) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![view],
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_function(schema_id: &str, schema_name: &str, function: Function) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![function],
            Vec::new(),
        )
    }

    fn schema_with_procedure(
        schema_id: &str,
        schema_name: &str,
        procedure: Procedure,
    ) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![procedure],
        )
    }

    fn sample_view() -> View {
        View::new(
            id("vw_totals"),
            name("order_totals"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT count(*) AS total FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn sample_matview() -> MaterializedView {
        MaterializedView::new(
            id("mvw_totals"),
            name("order_totals_mv"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT count(*) AS total FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            true,
            Vec::new(),
            None,
        )
    }

    fn sample_function() -> Function {
        Function::new(
            id("fn_add_one"),
            name("add_one"),
            vec![Argument::new(
                Some(name("p_value")),
                data_type("integer"),
                ArgumentMode::In,
                None,
            )],
            data_type("integer"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            Vec::new(),
            true,
            ParallelSafety::Safe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT p_value + 1").unwrap(),
            None,
        )
    }

    fn sample_procedure() -> Procedure {
        Procedure::new(
            id("prc_archive"),
            name("archive_orders"),
            Vec::new(),
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            Vec::new(),
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn sample_trigger() -> Trigger {
        Trigger::new(
            id("trg_orders_audit"),
            name("orders_audit"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new("sales.fn", false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        )
    }

    fn table_with_trigger() -> Table {
        Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("col_id", "id", "integer")],
            Vec::new(),
            Vec::new(),
            vec![sample_trigger()],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn session_with_orders_and_customers() -> EditSessionState {
        EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![
                    simple_table(
                        "tbl_customers",
                        "customers",
                        vec![simple_column("col_cid", "id", "integer")],
                    ),
                    table_with_constraint_and_index(),
                ],
            )],
            Vec::new(),
        ))
    }

    #[test]
    fn load_create_constraint_does_not_commit() {
        let mut session = session_with_orders();

        assert!(session.load_create_constraint("sales", "orders"));
        assert_eq!(session.name(), "constraint");
        assert_eq!(session.constraint_kind(), "primaryKey");
        assert_eq!(session.constraint_column_count(), 1);
        assert_eq!(session.constraint_column(0), "id");
        assert_eq!(
            session.service().schemas()[0].tables()[0]
                .constraints()
                .len(),
            1
        );
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_constraint_copies_existing_fields_without_committing() {
        let mut session = session_with_orders();

        assert!(session.load_constraint("sales", "orders", "orders_pk"));
        assert_eq!(session.name(), "orders_pk");
        assert_eq!(session.constraint_kind(), "primaryKey");
        assert_eq!(session.constraint_column(0), "id");
        assert!(!session.load_constraint("sales", "orders", "missing"));
        assert_eq!(session.service().history().len(), 1);
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_create_index_does_not_commit() {
        let mut session = session_with_orders();

        assert!(session.load_create_index("sales", "orders"));
        assert_eq!(session.name(), "index");
        assert_eq!(session.access_method(), "btree");
        assert_eq!(session.index_column_count(), 1);
        assert_eq!(session.index_column_name(0), "id");
        assert!(!session.index_column_uses_expression(0));
        assert_eq!(
            session.service().schemas()[0].tables()[0].indexes().len(),
            1
        );
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_index_copies_existing_fields_without_committing() {
        let mut session = session_with_orders();

        assert!(session.load_index("sales", "orders", "orders_label_idx"));
        assert_eq!(session.name(), "orders_label_idx");
        assert_eq!(session.index_column_name(0), "label");
        assert!(!session.load_index("sales", "orders", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn missing_parent_column_surfaces_on_the_column_field_path() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_constraint_column(0, "missing_col");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("columns[0]")
            .expect("MissingParentColumn on the column FieldPath");
        assert_eq!(
            diagnostic.kind(),
            &DiagnosticKind::MissingParentColumn {
                column: "missing_col".into(),
            }
        );
        assert_eq!(
            session.diagnostic_key("columns[0]"),
            Some("error-edit-missing-parent-column")
        );
        assert_eq!(
            session.service().schemas()[0].tables()[0]
                .constraints()
                .len(),
            1
        );
        assert!(!session.service().can_undo());
    }

    #[test]
    fn fk_missing_referenced_table_surfaces_on_referenced_table() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_missing_fk");
        session.set_constraint_kind("foreignKey");
        session.set_constraint_column(0, "id");
        session.set_referenced_table("sales.missing");
        session.set_referenced_column(0, "id");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("referencedTable")
            .expect("MissingReferencedTable");
        assert!(matches!(
            diagnostic.kind(),
            DiagnosticKind::MissingReferencedTable { .. }
        ));
        assert_eq!(
            session.diagnostic_key("referencedTable"),
            Some("error-edit-missing-referenced-table")
        );
    }

    #[test]
    fn fk_missing_referenced_column_surfaces_on_referenced_columns() {
        let mut session = session_with_orders_and_customers();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_customers_fk");
        session.set_constraint_kind("foreignKey");
        session.set_constraint_column(0, "id");
        session.set_referenced_table("sales.customers");
        session.set_referenced_column(0, "missing_id");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("referencedColumns[0]")
            .expect("MissingReferencedColumn");
        assert!(matches!(
            diagnostic.kind(),
            DiagnosticKind::MissingReferencedColumn { .. }
        ));
        assert_eq!(
            session.diagnostic_key("referencedColumns[0]"),
            Some("error-edit-missing-referenced-column")
        );
    }

    #[test]
    fn confirm_primary_key_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_id_pk");
        session.set_constraint_kind("primaryKey");
        session.set_constraint_column(0, "id");

        let result = session.confirm();
        assert!(result.is_committed());
        assert_eq!(session.service().history().len(), 2);
        let names: Vec<_> = session.service().schemas()[0].tables()[0]
            .constraints()
            .iter()
            .map(|constraint| constraint.name().as_str().to_string())
            .collect();
        assert!(names.contains(&"orders_id_pk".to_string()));
    }

    #[test]
    fn confirm_unique_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_label_uq");
        session.set_constraint_kind("unique");
        session.set_constraint_column(0, "label");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        match session.service().schemas()[0].tables()[0]
            .constraints()
            .iter()
            .find(|constraint| constraint.name().as_str() == "orders_label_uq")
            .map(Constraint::kind)
        {
            Some(ConstraintKind::Unique { columns, .. }) => {
                assert_eq!(columns, &["label".to_string()]);
            }
            other => panic!("expected unique, got {other:?}"),
        }
    }

    #[test]
    fn confirm_foreign_key_commits_one_snapshot() {
        let mut session = session_with_orders_and_customers();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_customers_fk");
        session.set_constraint_kind("foreignKey");
        session.set_constraint_column(0, "id");
        session.set_referenced_table("sales.customers");
        session.set_referenced_column(0, "id");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        match session.service().schemas()[0].tables()[1]
            .constraints()
            .iter()
            .find(|constraint| constraint.name().as_str() == "orders_customers_fk")
            .map(Constraint::kind)
        {
            Some(ConstraintKind::ForeignKey {
                referenced_table, ..
            }) => {
                assert_eq!(referenced_table.qualified_name(), "sales.customers");
            }
            other => panic!("expected foreign key, got {other:?}"),
        }
    }

    #[test]
    fn confirm_check_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_id_positive");
        session.set_constraint_kind("check");
        session.set_check_expression("id > 0");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        match session.service().schemas()[0].tables()[0]
            .constraints()
            .iter()
            .find(|constraint| constraint.name().as_str() == "orders_id_positive")
            .map(Constraint::kind)
        {
            Some(ConstraintKind::Check(details)) => {
                assert_eq!(details.expression(), "id > 0");
            }
            other => panic!("expected check, got {other:?}"),
        }
    }

    #[test]
    fn switching_to_foreign_key_populates_referenced_columns_from_key_columns() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_constraint_kind("foreignKey");
        assert_eq!(session.referenced_column_count(), 1);
        session.add_referenced_column();
        assert_eq!(session.referenced_column_count(), 2);
    }

    #[test]
    fn referenced_table_column_names_come_from_the_target_table() {
        let mut session = session_with_orders_and_customers();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_constraint_kind("foreignKey");
        session.set_referenced_table("sales.customers");
        assert_eq!(
            session.referenced_table_column_names(),
            vec!["id".to_string()]
        );
    }

    #[test]
    fn blank_check_expression_surfaces_on_expression() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_blank_check");
        session.set_constraint_kind("check");
        session.set_check_expression("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_key("expression"),
            Some("error-edit-identifier-blank")
        );
    }

    #[test]
    fn switching_to_exclusion_sets_gist_and_one_element() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_constraint_kind("exclusion");
        assert_eq!(session.access_method(), "gist");
        assert_eq!(session.exclusion_element_count(), 1);
        session.add_exclusion_element();
        assert_eq!(session.exclusion_element_count(), 2);
    }

    #[test]
    fn confirm_exclusion_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_id_excl");
        session.set_constraint_kind("exclusion");
        session.set_exclusion_element_column(0, "id");
        session.set_exclusion_element_operator(0, "=");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        match session.service().schemas()[0].tables()[0]
            .constraints()
            .iter()
            .find(|constraint| constraint.name().as_str() == "orders_id_excl")
            .map(Constraint::kind)
        {
            Some(ConstraintKind::Exclusion {
                using, elements, ..
            }) => {
                assert_eq!(using.as_str(), "gist");
                assert_eq!(elements[0].target().column(), Some("id"));
            }
            other => panic!("expected exclusion, got {other:?}"),
        }
        assert!(session.load_constraint("sales", "orders", "orders_id_excl"));
        assert_eq!(session.constraint_kind(), "exclusion");
        assert_eq!(session.access_method(), "gist");
        assert_eq!(session.exclusion_element_count(), 1);
    }

    #[test]
    fn confirm_index_with_a_column_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_index("sales", "orders"));
        session.set_name("orders_id_idx");
        session.set_index_column_uses_expression(0, false);
        session.set_index_column_name(0, "id");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let index = session.service().schemas()[0].tables()[0]
            .indexes()
            .iter()
            .find(|index| index.name().as_str() == "orders_id_idx")
            .expect("created index");
        assert_eq!(index.columns()[0].target().column(), Some("id"));
    }

    #[test]
    fn confirm_index_with_an_expression_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_index("sales", "orders"));
        session.set_name("orders_label_lower_idx");
        session.set_index_column_uses_expression(0, true);
        session.set_index_column_expression(0, "lower(label)");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let index = session.service().schemas()[0].tables()[0]
            .indexes()
            .iter()
            .find(|index| index.name().as_str() == "orders_label_lower_idx")
            .expect("created index");
        assert_eq!(
            index.columns()[0].target().expression(),
            Some("lower(label)")
        );
    }

    #[test]
    fn nested_reserved_word_constraint_name_warning_surfaces_after_confirm() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("select");
        session.set_constraint_column(0, "id");

        assert!(session.confirm().is_committed());
        let diagnostic = session
            .diagnostic_for("name")
            .expect("reserved-word warning on the constraint name");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
    }

    #[test]
    fn nested_reserved_word_index_name_warning_surfaces_after_confirm() {
        let mut session = session_with_orders();
        assert!(session.load_create_index("sales", "orders"));
        session.set_name("select");
        session.set_index_column_name(0, "id");

        assert!(session.confirm().is_committed());
        let diagnostic = session
            .diagnostic_for("name")
            .expect("reserved-word warning on the index name");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
    }

    #[test]
    fn cancel_of_a_constraint_draft_is_not_a_history_step() {
        let mut session = session_with_orders();
        assert!(session.load_create_constraint("sales", "orders"));
        session.set_name("orders_extra_pk");

        assert_eq!(
            session.service().schemas()[0].tables()[0]
                .constraints()
                .len(),
            1
        );
        assert!(!session.service().can_undo());
        assert!(session.last_outcome().is_none());
    }

    #[test]
    fn cancel_of_an_index_draft_is_not_a_history_step() {
        let mut session = session_with_orders();
        assert!(session.load_create_index("sales", "orders"));
        session.set_name("orders_extra_idx");

        assert_eq!(
            session.service().schemas()[0].tables()[0].indexes().len(),
            1
        );
        assert!(!session.service().can_undo());
        assert!(session.last_outcome().is_none());
    }

    #[test]
    fn constraint_apply_failure_other_than_invalid_sets_apply_error_key() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_constraint("sales", "orders"));

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(session.apply_error_key(), Some("error-edit-apply-failed"));
        assert!(session.diagnostic_for("name").is_none());
        assert!(session.service().schemas()[0].tables().is_empty());
    }

    #[test]
    fn index_apply_failure_other_than_invalid_sets_apply_error_key() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_index("sales", "orders"));

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(session.apply_error_key(), Some("error-edit-apply-failed"));
        assert!(session.service().schemas()[0].tables().is_empty());
    }

    #[test]
    fn load_create_view_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_view("sales"));
        assert_eq!(session.name(), "view");
        assert_eq!(session.sql_body(), "SELECT 1");
        assert_eq!(session.column_count(), 1);
        assert!(session.service().schemas()[0].views().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_view_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_view("sch_sales", "sales", sample_view())],
            Vec::new(),
        ));

        assert!(session.load_view("sales", "order_totals"));
        assert_eq!(session.name(), "order_totals");
        assert!(session.sql_body().contains("count(*)"));
        assert_eq!(session.column_name(0), "total");
        assert_eq!(session.dependency_count(), 1);
        assert!(!session.load_view("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn load_create_materialized_view_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_materialized_view("sales"));
        assert_eq!(session.name(), "matview");
        assert!(session.populated());
        assert!(
            session.service().schemas()[0]
                .materialized_views()
                .is_empty()
        );
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_materialized_view_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_matview("sch_sales", "sales", sample_matview())],
            Vec::new(),
        ));

        assert!(session.load_materialized_view("sales", "order_totals_mv"));
        assert_eq!(session.name(), "order_totals_mv");
        assert!(session.populated());
        assert!(!session.load_materialized_view("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn load_create_function_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_function("sales"));
        assert_eq!(session.name(), "function");
        assert_eq!(session.sql_body(), "SELECT 1");
        assert_eq!(session.data_type(), "integer");
        assert_eq!(session.language(), "sql");
        assert!(session.service().schemas()[0].functions().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_function_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_function(
                "sch_sales",
                "sales",
                sample_function(),
            )],
            Vec::new(),
        ));

        assert!(session.load_function("sales", "add_one"));
        assert_eq!(session.name(), "add_one");
        assert_eq!(session.argument_count(), 1);
        assert_eq!(session.argument_name(0), "p_value");
        assert_eq!(session.volatility(), "immutable");
        assert!(!session.load_function("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn load_create_procedure_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_procedure("sales"));
        assert_eq!(session.name(), "procedure");
        assert_eq!(session.sql_body(), "SELECT 1");
        assert!(session.service().schemas()[0].procedures().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_procedure_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_procedure(
                "sch_sales",
                "sales",
                sample_procedure(),
            )],
            Vec::new(),
        ));

        assert!(session.load_procedure("sales", "archive_orders"));
        assert_eq!(session.name(), "archive_orders");
        assert!(!session.load_procedure("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn load_create_trigger_does_not_commit() {
        let mut session = session_with_orders();

        assert!(session.load_create_trigger("sales", "orders"));
        assert_eq!(session.name(), "trigger");
        assert_eq!(session.trigger_timing(), "after");
        assert!(session.event_insert());
        assert_eq!(session.trigger_function(), "sales.fn");
        assert_eq!(
            session.service().schemas()[0].tables()[0].triggers().len(),
            0
        );
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_trigger_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_trigger()],
            )],
            Vec::new(),
        ));

        assert!(session.load_trigger("sales", "orders", "orders_audit"));
        assert_eq!(session.name(), "orders_audit");
        assert_eq!(session.trigger_function(), "sales.fn");
        assert!(!session.load_trigger("sales", "orders", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_view_with_body_commits_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_view("sales"));
        session.set_name("v_totals");
        session.set_sql_body("SELECT 1 AS column_1");
        session.set_column_name(0, "column_1");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let view = &session.service().schemas()[0].views()[0];
        assert_eq!(view.name().as_str(), "v_totals");
        assert_eq!(view.definition().as_str(), "SELECT 1 AS column_1");
    }

    #[test]
    fn confirm_materialized_view_commits_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_materialized_view("sales"));
        session.set_name("mv_totals");
        session.set_sql_body("SELECT 1 AS column_1");
        session.set_populated(false);

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let view = &session.service().schemas()[0].materialized_views()[0];
        assert_eq!(view.name().as_str(), "mv_totals");
        assert!(!view.populated());
    }

    #[test]
    fn confirm_function_with_body_commits_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_function("sales"));
        session.set_name("add_one");
        session.set_sql_body("SELECT 1");
        session.set_data_type("integer");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let function = &session.service().schemas()[0].functions()[0];
        assert_eq!(function.name().as_str(), "add_one");
        assert_eq!(function.source_code().as_str(), "SELECT 1");
    }

    #[test]
    fn confirm_procedure_with_body_commits_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_procedure("sales"));
        session.set_name("archive_orders");
        session.set_sql_body("SELECT 1");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        assert_eq!(
            session.service().schemas()[0].procedures()[0]
                .name()
                .as_str(),
            "archive_orders"
        );
    }

    #[test]
    fn confirm_trigger_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_trigger("sales", "orders"));
        session.set_name("orders_touch");
        session.set_trigger_function("sales.fn");
        session.set_trigger_function_external(true);

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let names: Vec<_> = session.service().schemas()[0].tables()[0]
            .triggers()
            .iter()
            .map(|trigger| trigger.name().as_str().to_string())
            .collect();
        assert!(names.contains(&"orders_touch".to_string()));
    }

    #[test]
    fn the_default_trigger_draft_is_refused_at_the_function_field() {
        let mut session = session_with_orders();
        let triggers_before = session.service().schemas()[0].tables()[0].triggers().len();
        assert!(session.load_create_trigger("sales", "orders"));
        session.set_name("orders_touch");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("function")
            .expect("the commit gate anchors the missing function at the field");
        assert_eq!(
            diagnostic.kind(),
            &DiagnosticKind::MissingReference {
                qualified_name: "sales.fn".into(),
                target_kind: "function".into(),
            }
        );
        assert_eq!(
            session.service().schemas()[0].tables()[0].triggers().len(),
            triggers_before
        );
    }

    #[test]
    fn a_field_less_refusal_picks_its_banner_key_by_the_diagnostic_kind() {
        assert_eq!(
            fieldless_refusal_key(&DiagnosticKind::DuplicateEntityId { id: "t".into() }),
            "error-edit-duplicate-id-elsewhere"
        );
        assert_eq!(
            fieldless_refusal_key(&DiagnosticKind::ExternalReferenceResolves {
                qualified_name: "public".into(),
                target_kind: "schema".into(),
            }),
            "error-edit-external-resolves-elsewhere"
        );
        for kind in [
            DiagnosticKind::MissingReference {
                qualified_name: "sales.fn".into(),
                target_kind: "function".into(),
            },
            DiagnosticKind::MissingReferencedColumn {
                qualified_name: "hr.employees".into(),
                column: "badge".into(),
            },
        ] {
            assert_eq!(
                fieldless_refusal_key(&kind),
                "error-edit-invalid-elsewhere",
                "{kind:?}: the generic text states a dangling reference outside the editor"
            );
        }
    }

    /// `sales` holding one table that carries `id`, so a draft minted with
    /// that same id collides with it.
    fn sales_holding_the_id(id: &str) -> SchemaModel {
        schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                id,
                "other",
                vec![simple_column("col_other", "k", "integer")],
            )],
        )
    }

    /// A create draft is minted with `{prefix}_draft_{seq}` and keeps that id
    /// when the model is replaced under it, so a model that holds the id by
    /// then makes the commit gate refuse the create. The id sits in no field
    /// any editor renders, so the diagnostic carries none.
    #[test]
    fn a_table_create_whose_id_the_model_now_holds_is_refused_with_the_duplicate_id_key() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_table_in("sales"));
        session.apply_live_model(vec![sales_holding_the_id("tbl_draft_1")], Vec::new());

        assert_eq!(session.confirm(), ConfirmResult::Rejected);

        assert_eq!(
            session.apply_error_key(),
            Some("error-edit-duplicate-id-elsewhere")
        );
        let diagnostic = session
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.severity() == Severity::Error)
            .expect("the gate refuses with an error diagnostic");
        assert_eq!(diagnostic.field(), None);
        assert_eq!(
            diagnostic.kind(),
            &DiagnosticKind::DuplicateEntityId {
                id: "tbl_draft_1".into()
            }
        );
        assert_eq!(session.service().schemas()[0].tables().len(), 1);
        assert!(!session.service().can_undo());
    }

    /// The same refusal for an operation that is neither a table nor an
    /// Update: the banner is chosen by the diagnostic, not by the kind of
    /// draft that raised it.
    #[test]
    fn a_sequence_create_whose_id_the_model_now_holds_is_refused_with_the_duplicate_id_key() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_sequence("sales"));
        session.apply_live_model(vec![sales_holding_the_id("seq_draft_1")], Vec::new());

        assert_eq!(session.confirm(), ConfirmResult::Rejected);

        assert_eq!(
            session.apply_error_key(),
            Some("error-edit-duplicate-id-elsewhere")
        );
        assert!(session.service().schemas()[0].sequences().is_empty());
    }

    #[test]
    fn nested_reserved_word_view_column_warning_surfaces_after_confirm() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_view("sales"));
        session.set_name("v_select");
        session.set_column_name(0, "select");
        session.set_sql_body("SELECT 1");

        assert!(session.confirm().is_committed());
        let diagnostic = session
            .diagnostic_for("columns[0].name")
            .expect("nested reserved-word warning");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
    }

    #[test]
    fn nested_reserved_word_function_argument_warning_surfaces_after_confirm() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_function("sales"));
        session.set_name("fn_select");
        session.add_argument();
        session.set_argument_name(0, "select");
        session.set_argument_data_type(0, "integer");
        session.set_sql_body("SELECT 1");

        assert!(session.confirm().is_committed());
        let diagnostic = session
            .diagnostic_for("arguments[0].name")
            .expect("nested reserved-word warning on the argument");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
    }

    #[test]
    fn nested_reserved_word_trigger_name_warning_surfaces_after_confirm() {
        let mut session = session_with_orders();
        assert!(session.load_create_trigger("sales", "orders"));
        session.set_name("select");
        session.set_trigger_function("sales.fn");
        session.set_trigger_function_external(true);

        assert!(session.confirm().is_committed());
        let diagnostic = session
            .diagnostic_for("name")
            .expect("reserved-word warning on the trigger name");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
    }

    #[test]
    fn blank_view_name_on_confirm_surfaces_on_name() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_view("sales"));
        session.set_name("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session.diagnostic_for("name").expect("name diagnostic");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::IdentifierBlank);
        assert!(session.service().schemas()[0].views().is_empty());
    }

    #[test]
    fn blank_view_column_name_surfaces_on_the_field_path() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_view("sales"));
        session.set_column_name(0, "");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("columns[0].name")
            .expect("nested identifier blank");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::IdentifierBlank);
        assert!(session.service().schemas()[0].views().is_empty());
    }

    #[test]
    fn blank_function_name_on_confirm_surfaces_on_name() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_function("sales"));
        session.set_name("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_for("name").map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert!(session.service().schemas()[0].functions().is_empty());
    }

    #[test]
    fn cancel_of_a_view_draft_is_not_a_history_step() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_view("sales"));
        session.set_name("v_totals");

        assert!(session.service().schemas()[0].views().is_empty());
        assert!(!session.service().can_undo());
        assert!(session.last_outcome().is_none());
    }

    #[test]
    fn view_apply_failure_other_than_invalid_sets_apply_error_key() {
        let mut session = EditSessionState::default();
        assert!(session.load_create_view("sales"));

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(session.apply_error_key(), Some("error-edit-apply-failed"));
        assert!(session.diagnostic_for("name").is_none());
    }

    #[test]
    fn trigger_apply_failure_other_than_invalid_sets_apply_error_key() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_trigger("sales", "orders"));
        session.set_trigger_function("sales.fn");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(session.apply_error_key(), Some("error-edit-apply-failed"));
        assert!(session.service().schemas()[0].tables().is_empty());
    }

    #[test]
    fn apply_update_of_enabled_injects_a_parent_column() {
        let mut session = session_with_orders();
        assert!(session.load_create_trigger("sales", "orders"));
        assert_eq!(session.update_of_column_count(), 0);

        session.apply_update_of_enabled(true);

        assert!(session.update_of_enabled());
        assert_eq!(session.update_of_column_count(), 1);
        assert_eq!(session.update_of_column(0), "id");
    }

    #[test]
    fn blank_view_body_on_confirm_surfaces_on_definition() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_view("sales"));
        session.set_name("v_totals");
        session.set_sql_body("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("definition")
            .expect("blank body diagnostic");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::IdentifierBlank);
        assert!(session.service().schemas()[0].views().is_empty());
    }

    #[test]
    fn blank_function_body_on_confirm_surfaces_on_source_code() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_function("sales"));
        session.set_name("add_one");
        session.set_sql_body("   ");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_for("sourceCode").map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert!(session.service().schemas()[0].functions().is_empty());
    }

    #[test]
    fn invalid_estimated_cost_on_confirm_surfaces_on_the_field() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_function("sales"));
        session.set_name("add_one");
        session.set_sql_body("SELECT 1");
        session.set_estimated_cost("not-a-number");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session
                .diagnostic_for("estimatedCost")
                .map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert!(session.service().schemas()[0].functions().is_empty());
    }

    #[test]
    fn blank_config_parameter_on_confirm_surfaces_on_the_field_path() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_function("sales"));
        session.set_name("add_one");
        session.set_sql_body("SELECT 1");
        session.add_config_parameter();

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session
                .diagnostic_for("configParameters[0]")
                .map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert!(session.service().schemas()[0].functions().is_empty());
    }

    #[test]
    fn empty_trigger_events_on_confirm_surfaces_on_events() {
        let mut session = session_with_orders();
        assert!(session.load_create_trigger("sales", "orders"));
        session.set_name("orders_touch");
        session.set_trigger_function("sales.fn");
        session.set_event_insert(false);

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_for("events").map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert!(
            session.service().schemas()[0].tables()[0]
                .triggers()
                .is_empty()
        );
    }

    #[test]
    fn confirm_materialized_view_index_uses_live_columns_and_predicate() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_materialized_view("sales"));
        session.set_name("mv_totals");
        session.set_sql_body("SELECT 1 AS column_1");
        session.add_mat_view_index();
        session.set_mat_view_index_name(0, "mv_totals_idx");
        session.set_mat_view_index_unique(0, true);
        session.set_mat_view_index_nulls_not_distinct(0, true);
        session.set_mat_view_index_predicate(0, "column_1 IS NOT NULL");

        assert!(session.confirm().is_committed());
        let index = &session.service().schemas()[0].materialized_views()[0].indexes()[0];
        assert_eq!(index.name().as_str(), "mv_totals_idx");
        assert!(index.unique());
        assert!(index.nulls_not_distinct());
        assert_eq!(index.predicate(), Some("column_1 IS NOT NULL"));
        assert_eq!(index.columns()[0].target().column(), Some("column_1"));
    }

    #[test]
    fn matview_index_column_not_on_the_view_surfaces_on_the_field_path() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_materialized_view("sales"));
        session.set_name("mv_totals");
        session.set_sql_body("SELECT 1 AS column_1");
        session.add_mat_view_index();
        session.set_mat_view_index_name(0, "mv_totals_idx");
        session.set_mat_view_index_column_name(0, 0, "missing");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("indexes[0].columns[0]")
            .expect("missing parent column");
        assert_eq!(
            diagnostic.kind(),
            &DiagnosticKind::MissingParentColumn {
                column: "missing".into(),
            }
        );
    }

    fn schema_with_sequence(schema_id: &str, schema_name: &str, sequence: Sequence) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            vec![sequence],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_domain(schema_id: &str, schema_name: &str, domain: DomainType) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            vec![domain],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_composite(
        schema_id: &str,
        schema_name: &str,
        composite: CompositeType,
    ) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![composite],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn sample_sequence() -> Sequence {
        Sequence::new(
            id("seq_invoice"),
            name("invoice_number_seq"),
            data_type("bigint"),
            false,
            10_000,
            1,
            1,
            i64::MAX,
            20,
            false,
            None,
            None,
        )
    }

    fn sample_domain() -> DomainType {
        DomainType::new(
            id("dom_email"),
            name("email_address"),
            data_type("text"),
            None,
            false,
            None,
            vec![DomainCheckConstraint::new(
                Some(name("email_check")),
                "VALUE <> ''",
                false,
            )],
            None,
        )
    }

    fn sample_composite() -> CompositeType {
        CompositeType::new(
            id("cmp_address"),
            name("address"),
            vec![CompositeAttribute::new(
                name("city"),
                data_type("text"),
                None,
                None,
            )],
            None,
        )
    }

    fn sample_extension() -> Extension {
        Extension::new(
            id("ext_pgcrypto"),
            name("pgcrypto"),
            ExtensionVersion::new("1.3").unwrap(),
            true,
            Reference::new("public", false).unwrap(),
            Some("cryptographic functions".to_string()),
        )
    }

    fn sample_policy() -> RlsPolicy {
        RlsPolicy::new(
            id("pol_orders_select"),
            name("orders_select"),
            true,
            PolicyCommand::Select,
            vec!["acme_sales".to_string()],
            Some("true".to_string()),
            None,
            None,
        )
    }

    fn table_with_policy() -> Table {
        Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("col_id", "id", "integer")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(true, false),
            vec![sample_policy()],
            None,
            None,
        )
    }

    fn table_with_partition() -> Table {
        Table::new(
            id("tbl_orders_2024"),
            name("orders_2024"),
            None,
            false,
            vec![simple_column("col_id", "id", "integer")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            Some(PartitionMembership::new(
                Reference::new("sales.orders", false).unwrap(),
                "FOR VALUES FROM (0) TO (100)",
                false,
            )),
        )
    }

    #[test]
    fn load_create_sequence_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_sequence("sales"));
        assert_eq!(session.name(), "sequence");
        assert_eq!(session.data_type(), "bigint");
        assert_eq!(session.seq_start(), "1");
        assert!(session.service().schemas()[0].sequences().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_sequence_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_sequence(
                "sch_sales",
                "sales",
                sample_sequence(),
            )],
            Vec::new(),
        ));

        assert!(session.load_sequence("sales", "invoice_number_seq"));
        assert_eq!(session.name(), "invoice_number_seq");
        assert_eq!(session.seq_start(), "10000");
        assert_eq!(session.seq_cache(), "20");
        assert!(!session.load_sequence("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_sequence_commits_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_sequence("sales"));
        session.set_name("order_seq");
        session.set_seq_start("5");
        session.set_seq_increment("2");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let sequence = &session.service().schemas()[0].sequences()[0];
        assert_eq!(sequence.name().as_str(), "order_seq");
        assert_eq!(sequence.start_value(), 5);
        assert_eq!(sequence.increment_by(), 2);
    }

    #[test]
    fn blank_sequence_name_on_confirm_surfaces_on_name() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_sequence("sales"));
        session.set_name("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_for("name").map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert!(session.service().schemas()[0].sequences().is_empty());
    }

    #[test]
    fn load_create_enum_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_enum("sales"));
        assert_eq!(session.name(), "enum");
        assert_eq!(session.enum_value_count(), 1);
        assert!(session.service().schemas()[0].enum_types().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_enum_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_enum("sch_sales", "sales", "order_status")],
            Vec::new(),
        ));

        assert!(session.load_enum("sales", "order_status"));
        assert_eq!(session.name(), "order_status");
        assert_eq!(session.enum_value_count(), 1);
        assert_eq!(session.enum_value(0), "admin");
        assert!(!session.load_enum("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_enum_commits_live_labels() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_enum("sales"));
        session.set_name("order_status");
        session.set_enum_value(0, "pending");
        session.add_enum_value();
        session.set_enum_value(1, "shipped");

        assert!(session.confirm().is_committed());
        assert_eq!(
            session.service().schemas()[0].enum_types()[0].values(),
            ["pending", "shipped"]
        );
    }

    #[test]
    fn load_create_domain_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_domain("sales"));
        assert_eq!(session.name(), "domain");
        assert_eq!(session.data_type(), "text");
        assert_eq!(session.domain_check_count(), 0);
        assert!(session.service().schemas()[0].domain_types().is_empty());
    }

    #[test]
    fn load_domain_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_domain("sch_sales", "sales", sample_domain())],
            Vec::new(),
        ));

        assert!(session.load_domain("sales", "email_address"));
        assert_eq!(session.name(), "email_address");
        assert_eq!(session.domain_check_count(), 1);
        assert_eq!(session.domain_check_name(0), "email_check");
        assert_eq!(session.domain_check_expression(0), "VALUE <> ''");
        assert!(!session.load_domain("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_domain_commits_live_checks() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_domain("sales"));
        session.set_name("positive_int");
        session.set_data_type("integer");
        session.add_domain_check();
        session.set_domain_check_name(0, "positive_int_check");
        session.set_domain_check_expression(0, "VALUE > 0");

        assert!(session.confirm().is_committed());
        let domain = &session.service().schemas()[0].domain_types()[0];
        assert_eq!(domain.name().as_str(), "positive_int");
        assert_eq!(domain.check_constraints().len(), 1);
        assert_eq!(
            domain.check_constraints()[0].name().map(ObjectName::as_str),
            Some("positive_int_check")
        );
    }

    #[test]
    fn nested_reserved_word_domain_check_warning_surfaces_after_confirm() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_domain("sales"));
        session.set_name("positive_int");
        session.add_domain_check();
        session.set_domain_check_name(0, "select");
        session.set_domain_check_expression(0, "VALUE > 0");

        assert!(session.confirm().is_committed());
        let diagnostic = session
            .diagnostic_for("checkConstraints[0].name")
            .expect("nested reserved-word warning");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::ReservedWord);
        assert_eq!(diagnostic.severity(), Severity::Warning);
    }

    #[test]
    fn load_create_composite_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(session.load_create_composite("sales"));
        assert_eq!(session.name(), "composite");
        assert_eq!(session.column_count(), 1);
        assert!(session.service().schemas()[0].composite_types().is_empty());
    }

    #[test]
    fn load_composite_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_composite(
                "sch_sales",
                "sales",
                sample_composite(),
            )],
            Vec::new(),
        ));

        assert!(session.load_composite("sales", "address"));
        assert_eq!(session.name(), "address");
        assert_eq!(session.column_name(0), "city");
        assert!(!session.load_composite("sales", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_composite_commits_live_attributes() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_composite("sales"));
        session.set_name("address");
        session.set_column_name(0, "city");
        session.set_column_data_type(0, "text");
        session.add_column();
        session.set_column_name(1, "state");
        session.set_column_data_type(1, "text");

        assert!(session.confirm().is_committed());
        let names: Vec<_> = session.service().schemas()[0].composite_types()[0]
            .attributes()
            .iter()
            .map(|attribute| attribute.name().as_str())
            .collect();
        assert_eq!(names, ["city", "state"]);
    }

    #[test]
    fn blank_composite_attribute_name_surfaces_on_the_field_path() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_composite("sales"));
        session.set_name("address");
        session.set_column_name(0, "");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("attributes[0].name")
            .expect("nested identifier blank");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::IdentifierBlank);
        assert!(session.service().schemas()[0].composite_types().is_empty());
    }

    #[test]
    fn load_create_extension_does_not_commit() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        session.load_create_extension();
        assert_eq!(session.name(), "extension");
        assert_eq!(session.extension_version(), "1.0");
        assert_eq!(session.install_schema(), "public");
        assert!(session.service().extensions().is_empty());
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_extension_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            vec![sample_extension()],
        ));

        assert!(session.load_extension("pgcrypto"));
        assert_eq!(session.name(), "pgcrypto");
        assert_eq!(session.extension_version(), "1.3");
        assert!(session.relocatable());
        assert!(!session.load_extension("missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_extension_commits_one_snapshot() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_extension();
        session.set_name("citext");
        session.set_extension_version("1.6");
        session.set_install_schema("public");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        assert_eq!(session.service().extensions()[0].name().as_str(), "citext");
    }

    #[test]
    fn blank_extension_version_on_confirm_surfaces_on_version() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        session.load_create_extension();
        session.set_name("citext");
        session.set_extension_version("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_for("version").map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert!(session.service().extensions().is_empty());
    }

    #[test]
    fn load_create_partition_does_not_commit() {
        let mut session = session_with_orders();

        assert!(session.load_create_partition("sales", "orders"));
        assert_eq!(session.name(), "partition");
        assert_eq!(session.partition_of(), "sales.orders");
        assert_eq!(session.partition_bound(), "FOR VALUES FROM (0) TO (100)");
        assert_eq!(
            session.service().schemas()[0]
                .tables()
                .iter()
                .filter(|table| table.partition_membership().is_some())
                .count(),
            0
        );
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_partition_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![
                    simple_table(
                        "tbl_orders",
                        "orders",
                        vec![simple_column("col_id", "id", "integer")],
                    ),
                    table_with_partition(),
                ],
            )],
            Vec::new(),
        ));

        assert!(session.load_partition("sales", "orders", "orders_2024"));
        assert_eq!(session.name(), "orders_2024");
        assert_eq!(session.partition_bound(), "FOR VALUES FROM (0) TO (100)");
        assert!(!session.load_partition("sales", "orders", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_partition_commits_one_snapshot() {
        let mut session = session_with_orders();
        assert!(session.load_create_partition("sales", "orders"));
        session.set_name("orders_2024");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().history().len(), 2);
        let names: Vec<_> = session.service().schemas()[0]
            .tables()
            .iter()
            .map(|table| table.name().as_str().to_string())
            .collect();
        assert!(names.contains(&"orders_2024".to_string()));
    }

    #[test]
    fn load_create_rls_policy_does_not_commit() {
        let mut session = session_with_orders();

        assert!(session.load_create_rls_policy("sales", "orders"));
        assert_eq!(session.name(), "policy");
        assert!(session.permissive());
        assert_eq!(session.policy_command(), "all");
        assert_eq!(
            session.service().schemas()[0].tables()[0]
                .rls_policies()
                .len(),
            0
        );
        assert!(!session.service().can_undo());
    }

    #[test]
    fn load_rls_policy_copies_existing_fields_without_committing() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_policy()],
            )],
            Vec::new(),
        ));

        assert!(session.load_rls_policy("sales", "orders", "orders_select"));
        assert_eq!(session.name(), "orders_select");
        assert_eq!(session.policy_command(), "select");
        assert_eq!(session.role_count(), 1);
        assert_eq!(session.role(0), "acme_sales");
        assert!(!session.load_rls_policy("sales", "orders", "missing"));
        assert_eq!(session.service().history().len(), 1);
    }

    #[test]
    fn confirm_rls_policy_commits_live_roles() {
        let mut session = session_with_orders();
        assert!(session.load_create_rls_policy("sales", "orders"));
        session.set_name("orders_read");
        session.set_policy_command("select");
        session.add_role();
        session.set_role(0, "acme_sales");
        session.set_using_expression("true");

        assert!(session.confirm().is_committed());
        let policy = &session.service().schemas()[0].tables()[0].rls_policies()[0];
        assert_eq!(policy.name().as_str(), "orders_read");
        assert_eq!(policy.roles(), ["acme_sales".to_string()]);
        assert_eq!(policy.using_expression(), Some("true"));
    }

    #[test]
    fn blank_rls_role_surfaces_on_the_field_path() {
        let mut session = session_with_orders();
        assert!(session.load_create_rls_policy("sales", "orders"));
        session.set_name("orders_read");
        session.add_role();
        session.set_role(0, "");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        let diagnostic = session
            .diagnostic_for("roles[0]")
            .expect("nested identifier blank");
        assert_eq!(diagnostic.kind(), &DiagnosticKind::IdentifierBlank);
        assert!(
            session.service().schemas()[0].tables()[0]
                .rls_policies()
                .is_empty()
        );
    }

    #[test]
    fn cancel_of_a_sequence_draft_is_not_a_history_step() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(session.load_create_sequence("sales"));
        session.set_name("order_seq");

        assert!(session.service().schemas()[0].sequences().is_empty());
        assert!(!session.service().can_undo());
        assert!(session.last_outcome().is_none());
    }

    #[test]
    fn blank_partition_bound_on_confirm_surfaces_on_partition_bound() {
        let mut session = session_with_orders();
        assert!(session.load_create_partition("sales", "orders"));
        session.set_name("orders_2024");
        session.set_partition_bound("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session
                .diagnostic_for("partitionBound")
                .map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert_eq!(session.service().schemas()[0].tables().len(), 1);
    }

    #[test]
    fn blank_partition_of_on_confirm_surfaces_on_partition_of() {
        let mut session = session_with_orders();
        assert!(session.load_create_partition("sales", "orders"));
        session.set_name("orders_2024");
        session.set_partition_of("");

        assert_eq!(session.confirm(), ConfirmResult::Rejected);
        assert_eq!(
            session.diagnostic_for("partitionOf").map(Diagnostic::kind),
            Some(&DiagnosticKind::IdentifierBlank)
        );
        assert_eq!(session.service().schemas()[0].tables().len(), 1);
    }

    #[test]
    fn clearing_schema_comment_commits_none() {
        let mut session = EditSessionState::new(EditOperationService::new(
            vec![SchemaModel::new(
                id("sch_sales"),
                name("sales"),
                Some("note".into()),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )],
            Vec::new(),
        ));
        assert!(session.load_schema("sales"));
        session.set_comment("");

        assert!(session.confirm().is_committed());
        assert_eq!(session.service().schemas()[0].comment(), None);
    }

    #[test]
    fn load_create_partition_copies_the_parent_table_columns() {
        let mut session = session_with_orders();
        assert!(session.load_create_partition("sales", "orders"));
        assert_eq!(session.column_count(), 2);
        assert_eq!(session.column_name(0), "id");
        assert_eq!(session.column_name(1), "label");

        // The partition is a table of its own: its columns carry ids the
        // parent does not hold, and no two of them share one.
        session.set_name("orders_2024");
        assert!(session.confirm().is_committed());
        let tables = session.service().schemas()[0].tables();
        let parent = tables
            .iter()
            .find(|table| table.name().as_str() == "orders")
            .expect("the parent stays");
        let partition = tables
            .iter()
            .find(|table| table.name().as_str() == "orders_2024")
            .expect("the partition was created");
        let parent_ids: Vec<&str> = parent
            .columns()
            .iter()
            .map(|column| column.id().as_str())
            .collect();
        let partition_ids: Vec<&str> = partition
            .columns()
            .iter()
            .map(|column| column.id().as_str())
            .collect();
        assert_eq!(
            parent_ids,
            ["col_id", "col_label"],
            "the parent keeps its ids"
        );
        assert_eq!(partition_ids.len(), 2);
        assert_ne!(partition_ids[0], partition_ids[1]);
        for id in &partition_ids {
            assert!(!parent_ids.contains(id), "{id} is also the parent's");
        }
    }

    #[test]
    fn confirm_partition_uses_the_live_partition_of_parent() {
        let mut session = session_with_orders_and_customers();
        assert!(session.load_create_partition("sales", "orders"));
        session.set_name("orders_2024");
        session.set_partition_of("sales.customers");

        assert!(session.confirm().is_committed());
        assert!(session.load_partition("sales", "customers", "orders_2024"));
        assert!(!session.load_partition("sales", "orders", "orders_2024"));
    }

    /// Draft-id minting over a model that already holds draft ids (a
    /// reopened project): `docs/reference/model-files.md` makes ids
    /// stable and opaque, and the project reader refuses a duplicate, so
    /// every id a session mints must be clear of every id the model it
    /// edits holds.
    mod draft_id_seeding {
        use super::*;
        use pg_schema_core::layout::LayoutSnapshot;
        use pg_schema_core::project::{
            FileKind, LAYOUT_FILE_PATH, LoadedProject, MANIFEST_FILE_NAME, ProjectSemanticError,
            ProjectWriteInput, load_project, validate_project_file, write_project,
        };
        use std::collections::HashMap;

        /// Every create kind a generated script draws.
        const CREATE_KINDS: usize = 16;
        const KIND_LABELS: [&str; CREATE_KINDS] = [
            "schema",
            "table",
            "constraint",
            "index",
            "view",
            "materialized view",
            "function",
            "procedure",
            "trigger",
            "sequence",
            "enum",
            "domain",
            "composite",
            "extension",
            "policy",
            "partition",
        ];

        // ---- an oracle that is not the project reader ------------------

        fn skip_whitespace(chars: &[char], at: &mut usize) {
            while chars.get(*at).is_some_and(|c| c.is_whitespace()) {
                *at += 1;
            }
        }

        fn read_string(chars: &[char], at: &mut usize) -> String {
            assert_eq!(chars[*at], '"');
            *at += 1;
            let mut out = String::new();
            loop {
                match chars[*at] {
                    '\\' => {
                        out.push(chars[*at]);
                        out.push(chars[*at + 1]);
                        *at += 2;
                    }
                    '"' => {
                        *at += 1;
                        return out;
                    }
                    c => {
                        out.push(c);
                        *at += 1;
                    }
                }
            }
        }

        /// Walks one JSON text and records every string value held by a
        /// key named `id`, with the key path that leads to it.
        fn walk(
            chars: &[char],
            at: &mut usize,
            path: &mut Vec<String>,
            out: &mut Vec<(Vec<String>, String)>,
        ) {
            skip_whitespace(chars, at);
            match chars[*at] {
                '{' => {
                    *at += 1;
                    loop {
                        skip_whitespace(chars, at);
                        match chars[*at] {
                            '}' => {
                                *at += 1;
                                return;
                            }
                            ',' => {
                                *at += 1;
                            }
                            _ => {
                                let key = read_string(chars, at);
                                skip_whitespace(chars, at);
                                assert_eq!(chars[*at], ':');
                                *at += 1;
                                skip_whitespace(chars, at);
                                path.push(key.clone());
                                if key == "id" && chars[*at] == '"' {
                                    let value = read_string(chars, at);
                                    out.push((path.clone(), value));
                                } else {
                                    walk(chars, at, path, out);
                                }
                                path.pop();
                            }
                        }
                    }
                }
                '[' => {
                    *at += 1;
                    let mut index = 0usize;
                    loop {
                        skip_whitespace(chars, at);
                        match chars[*at] {
                            ']' => {
                                *at += 1;
                                return;
                            }
                            ',' => {
                                *at += 1;
                            }
                            _ => {
                                path.push(index.to_string());
                                walk(chars, at, path, out);
                                path.pop();
                                index += 1;
                            }
                        }
                    }
                }
                '"' => {
                    read_string(chars, at);
                }
                _ => {
                    while !matches!(chars.get(*at), Some(',' | '}' | ']') | None) {
                        *at += 1;
                    }
                }
            }
        }

        fn ids_held_by(json: &str) -> Vec<(Vec<String>, String)> {
            let chars: Vec<char> = json.chars().collect();
            let mut out = Vec::new();
            let mut at = 0;
            walk(&chars, &mut at, &mut Vec::new(), &mut out);
            out
        }

        /// Writes the model, walks the written manifest's extension ids and
        /// every written schema file's ids with the lexer above, asserts no
        /// id repeats, then runs the project reader over the same files.
        pub(super) fn write_walk_and_load(
            schemas: &[SchemaModel],
            extensions: &[Extension],
            context: &str,
        ) -> Result<LoadedProject, ProjectSemanticError> {
            let layout = LayoutSnapshot::new();
            let files = write_project(&ProjectWriteInput::new(schemas, extensions, &layout))
                .expect("generated names are path-safe");

            let mut seen: HashMap<String, String> = HashMap::new();
            let mut held = Vec::new();
            for (path, id) in ids_held_by(files.manifest()) {
                if path.first().map(String::as_str) == Some("extensions") {
                    held.push((MANIFEST_FILE_NAME.to_string(), path.join("/"), id));
                }
            }
            for file in files.schemas() {
                for (path, id) in ids_held_by(file.contents()) {
                    held.push((file.path().to_string(), path.join("/"), id));
                }
            }
            for (file, path, id) in held {
                let place = format!("{file}#{path}");
                if let Some(first) = seen.insert(id.clone(), place.clone()) {
                    panic!("{context}: id {id} is held at {first} and again at {place}");
                }
            }

            let manifest =
                validate_project_file(MANIFEST_FILE_NAME, FileKind::Manifest, files.manifest())
                    .unwrap_or_else(|error| panic!("{context}: manifest invalid: {error:?}"));
            let mut schema_files = HashMap::new();
            for file in files.schemas() {
                let value =
                    validate_project_file(file.path(), FileKind::ModelFile, file.contents())
                        .unwrap_or_else(|error| {
                            panic!("{context}: {} invalid: {error:?}", file.path())
                        });
                schema_files.insert(file.path().to_string(), value);
            }
            let layout_value =
                validate_project_file(LAYOUT_FILE_PATH, FileKind::LayoutFile, files.layout())
                    .unwrap_or_else(|error| panic!("{context}: layout invalid: {error:?}"));
            load_project(manifest, &schema_files, layout_value)
        }

        // ---- the reported scenario -------------------------------------

        fn committed_table_then_column(session: &mut EditSessionState) {
            assert!(session.load_create_table_in("sales"));
            session.set_name("orders");
            assert!(session.confirm().is_committed());
            assert!(session.load_table("sales", "orders"));
            session.add_column();
            assert!(session.confirm().is_committed());
        }

        #[test]
        fn a_second_session_over_a_saved_model_mints_ids_the_model_does_not_hold() {
            let mut first = EditSessionState::default();
            first.apply_live_model(vec![empty_schema("sch_sales", "sales")], Vec::new());
            committed_table_then_column(&mut first);
            let saved = write_walk_and_load(
                first.service().schemas(),
                first.service().extensions(),
                "session 1",
            )
            .expect("session 1's model loads");

            // A restart: a fresh state over the model the project reloaded.
            let mut second = EditSessionState::default();
            second.apply_live_model(saved.schemas().to_vec(), saved.extensions().to_vec());
            assert!(second.load_create_table_in("sales"));
            second.set_name("customers");
            assert!(second.confirm().is_committed());

            write_walk_and_load(
                second.service().schemas(),
                second.service().extensions(),
                "session 2",
            )
            .expect("session 2's model loads");
        }

        // ---- a partition's copied columns --------------------------------

        #[test]
        fn a_created_partition_carries_column_ids_distinct_from_its_parent() {
            let mut session = session_with_orders();
            assert!(session.load_create_partition("sales", "orders"));
            session.set_name("orders_2024");
            assert!(session.confirm().is_committed());

            write_walk_and_load(
                session.service().schemas(),
                session.service().extensions(),
                "a partition over its parent",
            )
            .expect("the project holds every id once and loads");
        }

        /// One column of each default-value rule, with and without a
        /// collation, a comment and `NOT NULL`.
        fn rich_column(index: usize, id: String) -> Column {
            let rule = match index % 4 {
                0 => ColumnGenerationRule::None,
                1 => ColumnGenerationRule::DefaultExpression("0".to_string()),
                2 => ColumnGenerationRule::GeneratedExpression("1 + 1".to_string()),
                _ => ColumnGenerationRule::Identity(
                    IdentityGeneration::ByDefault,
                    IdentitySequence::new(
                        DataType::new("integer").unwrap(),
                        index % 8 == 3,
                        5,
                        2,
                        1,
                        1000,
                        3,
                        index % 8 == 7,
                    ),
                ),
            };
            Column::new(
                EntityId::new(id).unwrap(),
                ObjectName::new(format!("c{index}")).unwrap(),
                DataType::new(if index.is_multiple_of(5) {
                    "text"
                } else {
                    "integer"
                })
                .unwrap(),
                index.is_multiple_of(5).then(|| "C".to_string()),
                index.is_multiple_of(3),
                rule,
                index.is_multiple_of(2).then(|| format!("note {index}")),
            )
        }

        fn partition_named<'a>(session: &'a EditSessionState, name: &str) -> &'a Table {
            session.service().schemas()[0]
                .tables()
                .iter()
                .find(|table| table.name().as_str() == name)
                .expect("the table is in the model")
        }

        #[test]
        fn a_created_partition_keeps_every_other_facet_of_each_copied_column() {
            let columns: Vec<Column> = (0..8)
                .map(|index| rich_column(index, format!("col_parent_{index}")))
                .collect();
            let mut session = EditSessionState::new(EditOperationService::new(
                vec![schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![simple_table("tbl_parent", "parent", columns.clone())],
                )],
                Vec::new(),
            ));
            assert!(session.load_create_partition("sales", "parent"));
            session.set_name("child");
            assert!(session.confirm().is_committed());

            let copies = partition_named(&session, "child").columns();
            assert_eq!(copies.len(), columns.len());
            for (copy, parent) in copies.iter().zip(&columns) {
                assert_ne!(copy.id(), parent.id());
                assert_eq!(copy.name(), parent.name());
                assert_eq!(copy.data_type(), parent.data_type());
                assert_eq!(copy.collation(), parent.collation());
                assert_eq!(copy.not_null(), parent.not_null());
                assert_eq!(copy.generation_rule(), parent.generation_rule());
                assert_eq!(copy.comment(), parent.comment());
            }
            assert_eq!(
                partition_named(&session, "parent").columns(),
                columns.as_slice(),
                "the parent is untouched"
            );
        }

        #[test]
        fn updating_an_existing_partition_keeps_its_column_ids() {
            let mut session = session_with_orders();
            assert!(session.load_create_partition("sales", "orders"));
            session.set_name("orders_2024");
            assert!(session.confirm().is_committed());
            let before: Vec<EntityId> = partition_named(&session, "orders_2024")
                .columns()
                .iter()
                .map(|column| column.id().clone())
                .collect();

            assert!(session.load_partition("sales", "orders", "orders_2024"));
            session.set_comment("rewritten");
            assert!(session.confirm().is_committed());

            let partition = partition_named(&session, "orders_2024");
            assert_eq!(partition.comment(), Some("rewritten"));
            let after: Vec<EntityId> = partition
                .columns()
                .iter()
                .map(|column| column.id().clone())
                .collect();
            assert_eq!(after, before);
        }

        #[test]
        fn a_column_added_after_a_partition_create_does_not_reuse_a_copied_id() {
            let mut session = session_with_orders();
            assert!(session.load_create_partition("sales", "orders"));
            session.set_name("orders_2024");
            assert!(session.confirm().is_committed());
            assert!(session.load_table("sales", "orders"));
            session.add_column();
            assert!(session.confirm().is_committed());

            write_walk_and_load(
                session.service().schemas(),
                session.service().extensions(),
                "a column minted after a partition create",
            )
            .expect("every id is held once");
        }

        /// A table of `index % 14` columns, in one of four shapes: plain, a
        /// partitioned parent, a partition of a sibling, or a table whose
        /// column ids are themselves draft ids.
        fn generated_table(index: usize) -> Vec<Table> {
            let width = index % 14;
            let shape = (index / 14) % 4;
            let columns: Vec<Column> = (0..width)
                .map(|column| {
                    let id = if shape == 3 {
                        format!("col_draft_{}", 3 * column + 1)
                    } else {
                        format!("col_t{index}_{column}")
                    };
                    rich_column(index + column, id)
                })
                .collect();
            let table_name = format!("t{index}");
            let table_id = format!("tbl_t{index}");
            match shape {
                1 => {
                    let key = (width > 0).then(|| "c".to_string() + &index.to_string());
                    vec![Table::new(
                        id(&table_id),
                        name(&table_name),
                        None,
                        false,
                        columns,
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        RowSecurity::new(false, false),
                        Vec::new(),
                        key.map(|first| {
                            pg_schema_core::model::Partitioning::new(
                                pg_schema_core::model::PartitionStrategy::Range,
                                vec![first],
                            )
                        }),
                        None,
                    )]
                }
                2 => {
                    let parent = Table::new(
                        id(&format!("tbl_p{index}")),
                        name(&format!("p{index}")),
                        None,
                        false,
                        columns.clone(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        RowSecurity::new(false, false),
                        Vec::new(),
                        None,
                        None,
                    );
                    let child = Table::new(
                        id(&table_id),
                        name(&table_name),
                        None,
                        false,
                        columns
                            .iter()
                            .enumerate()
                            .map(|(position, column)| {
                                rich_column(
                                    index + position,
                                    format!("{}_part", column.id().as_str()),
                                )
                            })
                            .collect(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        RowSecurity::new(false, false),
                        Vec::new(),
                        None,
                        Some(PartitionMembership::new(
                            Reference::new(format!("sales.p{index}"), false).unwrap(),
                            "FOR VALUES FROM (0) TO (10)",
                            false,
                        )),
                    );
                    vec![parent, child]
                }
                _ => vec![simple_table(&table_id, &table_name, columns)],
            }
        }

        #[test]
        fn a_partition_of_every_generated_table_loads_with_each_id_held_once() {
            const TABLES: usize = 14 * 24;
            let mut partitions = 0;
            let mut widths = [0usize; 14];
            for index in 0..TABLES {
                let tables = generated_table(index);
                let schemas = vec![schema_with_tables("sch_sales", "sales", tables.clone())];
                write_walk_and_load(&schemas, &[], &format!("table {index}: the base model"))
                    .expect("the generated base model loads");

                let subject = tables.last().expect("one table at least").clone();
                let mut session =
                    EditSessionState::new(EditOperationService::new(schemas, Vec::new()));
                let subject_name = subject.name().as_str().to_string();
                assert!(session.load_create_partition("sales", &subject_name));
                session.set_name(format!("part_of_{subject_name}"));
                let context = format!("table {index} ({subject_name})");
                assert!(session.confirm().is_committed(), "{context}: refused");
                partitions += 1;
                widths[subject.columns().len()] += 1;
                write_walk_and_load(
                    session.service().schemas(),
                    session.service().extensions(),
                    &context,
                )
                .unwrap_or_else(|error| panic!("{context}: the project is refused: {error:?}"));
            }
            assert_eq!(partitions, TABLES);
            assert_eq!(widths, [TABLES / 14; 14], "every width from 0 to 13");
        }

        // ---- the seed ---------------------------------------------------

        #[test]
        fn a_draft_suffix_is_the_digits_after_the_last_draft_marker() {
            let cases: [(&str, u64); 14] = [
                ("tbl_draft_12", 12),
                ("tbl_part_draft_7", 7),
                ("col_draft_0", 0),
                ("a1_draft_5", 5),
                ("x7_draft_9", 9),
                ("a_draft_3_draft_9", 9),
                ("a_draft_9_draft_3", 3),
                ("sch_sales", 0),
                ("x_draft_", 0),
                ("x_draft_abc", 0),
                ("x_draft_+5", 0),
                ("x_draft_4294967295", 4_294_967_295),
                ("x_draft_4294967296", 0),
                ("7_draft_x", 0),
            ];
            for (id, expected) in cases {
                assert_eq!(draft_suffix(id), expected, "suffix of {id}");
            }
        }

        /// A model whose only entity holding the highest draft id is the
        /// one `create` makes, at number 40, over a base every other id of
        /// which is below 10.
        fn model_with_one_entity_at_forty(
            create: impl FnOnce(&mut EditSessionState),
        ) -> (Vec<SchemaModel>, Vec<Extension>) {
            let mut builder = EditSessionState::default();
            builder.apply_live_model(vec![empty_schema("sch_sales", "sales")], Vec::new());
            assert!(builder.load_create_table_in("sales"));
            builder.set_name("orders");
            assert!(builder.confirm().is_committed());
            assert!(builder.load_create_materialized_view("sales"));
            builder.set_name("totals");
            assert!(builder.confirm().is_committed());
            assert!(builder.draft_seq < 10);

            builder.draft_seq = 39;
            create(&mut builder);
            assert_eq!(builder.draft_seq, 40);
            (
                builder.service().schemas().to_vec(),
                builder.service().extensions().to_vec(),
            )
        }

        #[test]
        fn a_session_seeds_its_counter_from_the_highest_draft_id_in_every_family() {
            type Create = fn(&mut EditSessionState);
            let families: [(&str, Create); 18] = [
                ("extension", |s| {
                    s.load_create_extension();
                    s.set_install_schema("sales");
                    s.set_install_schema_external(false);
                    assert!(s.confirm().is_committed());
                }),
                ("schema", |s| {
                    s.load_create_schema();
                    s.set_name("other");
                    assert!(s.confirm().is_committed());
                }),
                ("sequence", |s| {
                    assert!(s.load_create_sequence("sales"));
                    assert!(s.confirm().is_committed());
                }),
                ("enum", |s| {
                    assert!(s.load_create_enum("sales"));
                    assert!(s.confirm().is_committed());
                }),
                ("domain", |s| {
                    assert!(s.load_create_domain("sales"));
                    assert!(s.confirm().is_committed());
                }),
                ("composite", |s| {
                    assert!(s.load_create_composite("sales"));
                    assert!(s.confirm().is_committed());
                }),
                ("table", |s| {
                    assert!(s.load_create_table_in("sales"));
                    s.set_name("second");
                    assert!(s.confirm().is_committed());
                }),
                ("column", |s| {
                    assert!(s.load_table("sales", "orders"));
                    s.add_column();
                    assert!(s.confirm().is_committed());
                }),
                ("constraint", |s| {
                    assert!(s.load_create_constraint("sales", "orders"));
                    assert!(s.confirm().is_committed());
                }),
                ("table index", |s| {
                    assert!(s.load_create_index("sales", "orders"));
                    assert!(s.confirm().is_committed());
                }),
                ("trigger", |s| {
                    assert!(s.load_create_trigger("sales", "orders"));
                    s.set_trigger_function_external(true);
                    assert!(s.confirm().is_committed());
                }),
                ("policy", |s| {
                    assert!(s.load_create_rls_policy("sales", "orders"));
                    assert!(s.confirm().is_committed());
                }),
                ("view", |s| {
                    assert!(s.load_create_view("sales"));
                    assert!(s.confirm().is_committed());
                }),
                ("materialized view", |s| {
                    assert!(s.load_create_materialized_view("sales"));
                    s.set_name("other_totals");
                    assert!(s.confirm().is_committed());
                }),
                ("materialized view index", |s| {
                    assert!(s.load_materialized_view("sales", "totals"));
                    s.add_mat_view_index();
                    assert!(s.confirm().is_committed());
                }),
                ("function", |s| {
                    assert!(s.load_create_function("sales"));
                    assert!(s.confirm().is_committed());
                }),
                ("procedure", |s| {
                    assert!(s.load_create_procedure("sales"));
                    assert!(s.confirm().is_committed());
                }),
                ("partition", |s| {
                    // A partition takes its own id, then one fresh id per
                    // copied column, so start low enough that the last
                    // column's id is number 40.
                    let copied = s
                        .table_columns_of("sales", "orders")
                        .expect("the parent exists")
                        .len() as u64;
                    s.draft_seq = 39 - copied;
                    assert!(s.load_create_partition("sales", "orders"));
                    assert!(s.confirm().is_committed());
                }),
            ];

            for (family, create) in families {
                let (schemas, extensions) = model_with_one_entity_at_forty(create);
                assert_eq!(
                    highest_draft_suffix(&schemas, &extensions),
                    40,
                    "{family}: the helper reads the family's id"
                );

                let mut via_new = EditSessionState::new(EditOperationService::new(
                    schemas.clone(),
                    extensions.clone(),
                ));
                assert_eq!(via_new.draft_seq, 40, "{family}: seeded by new()");
                via_new.load_create_schema();
                assert_eq!(via_new.draft_seq, 41, "{family}: the next id is 41");

                let mut via_apply = EditSessionState::default();
                via_apply.apply_live_model(schemas, extensions);
                assert_eq!(
                    via_apply.draft_seq, 40,
                    "{family}: seeded by apply_live_model()"
                );
                via_apply.load_create_schema();
                assert_eq!(via_apply.draft_seq, 41, "{family}: the next id is 41");
            }
        }

        #[test]
        fn seeding_never_lowers_the_counter() {
            let (schemas, extensions) = model_with_one_entity_at_forty(|s| {
                assert!(s.load_create_sequence("sales"));
                assert!(s.confirm().is_committed());
            });
            let mut session = EditSessionState {
                draft_seq: 75,
                ..EditSessionState::default()
            };
            session.apply_live_model(schemas.clone(), extensions.clone());
            assert_eq!(session.draft_seq, 75);

            let mut lower = EditSessionState::new(EditOperationService::new(schemas, extensions));
            lower.draft_seq = 75;
            lower.apply_live_model(Vec::new(), Vec::new());
            assert_eq!(lower.draft_seq, 75);
        }

        // ---- the driven range ------------------------------------------

        struct Rng(u64);

        impl Rng {
            fn next(&mut self) -> u64 {
                self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = self.0;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            }

            fn below(&mut self, bound: usize) -> usize {
                (self.next() % bound as u64) as usize
            }
        }

        #[derive(Default)]
        struct Tally {
            sessions: usize,
            creates: usize,
            by_kind: [usize; CREATE_KINDS],
        }

        impl Tally {
            fn absorb(&mut self, other: Tally) {
                self.sessions += other.sessions;
                self.creates += other.creates;
                for (total, count) in self.by_kind.iter_mut().zip(other.by_kind) {
                    *total += count;
                }
            }
        }

        /// A script's model never holds more than this many schemas, which
        /// keeps every project reload (one schema file each) cheap.
        const MAX_SCHEMAS: usize = 3;

        fn fresh_name(counter: &mut u64) -> String {
            *counter += 1;
            format!("n{counter}")
        }

        fn tables_of(session: &EditSessionState) -> Vec<(String, String)> {
            session
                .service()
                .schemas()
                .iter()
                .flat_map(|schema| {
                    schema.tables().iter().map(|table| {
                        (
                            schema.name().as_str().to_string(),
                            table.name().as_str().to_string(),
                        )
                    })
                })
                .collect()
        }

        fn schema_names_of(session: &EditSessionState) -> Vec<String> {
            session
                .service()
                .schemas()
                .iter()
                .map(|schema| schema.name().as_str().to_string())
                .collect()
        }

        /// One random create of `kind`. `None` when the live model has no
        /// parent for it; otherwise whether the commit went through.
        fn create_of_kind(
            session: &mut EditSessionState,
            kind: usize,
            rng: &mut Rng,
            counter: &mut u64,
        ) -> Option<bool> {
            let schemas = schema_names_of(session);
            let tables = tables_of(session);
            let schema = (!schemas.is_empty()).then(|| schemas[rng.below(schemas.len())].clone());
            let table = (!tables.is_empty()).then(|| tables[rng.below(tables.len())].clone());
            let opened = match kind {
                0 => {
                    if schemas.len() >= MAX_SCHEMAS {
                        return None;
                    }
                    session.load_create_schema();
                    true
                }
                1 => session.load_create_table_in(&schema?),
                2 => {
                    let (s, t) = table?;
                    session.load_create_constraint(&s, &t)
                }
                3 => {
                    let (s, t) = table?;
                    session.load_create_index(&s, &t)
                }
                4 => session.load_create_view(&schema?),
                5 => session.load_create_materialized_view(&schema?),
                6 => session.load_create_function(&schema?),
                7 => session.load_create_procedure(&schema?),
                8 => {
                    let (s, t) = table?;
                    let opened = session.load_create_trigger(&s, &t);
                    // The default function names nothing in the model, so the
                    // reference is an external one the model does not hold.
                    session.set_trigger_function_external(true);
                    opened
                }
                9 => session.load_create_sequence(&schema?),
                10 => session.load_create_enum(&schema?),
                11 => session.load_create_domain(&schema?),
                12 => session.load_create_composite(&schema?),
                13 => {
                    let install_schema = schema?;
                    session.load_create_extension();
                    session.set_install_schema(install_schema);
                    // A schema the model holds is an internal reference.
                    session.set_install_schema_external(false);
                    true
                }
                14 => {
                    let (s, t) = table?;
                    session.load_create_rls_policy(&s, &t)
                }
                15 => {
                    let (s, t) = table?;
                    session.load_create_partition(&s, &t)
                }
                _ => unreachable!("kind is below CREATE_KINDS"),
            };
            if !opened {
                return None;
            }
            session.set_name(fresh_name(counter));
            Some(session.confirm().is_committed())
        }

        fn add_column_to_a_table(session: &mut EditSessionState, rng: &mut Rng, counter: &mut u64) {
            let tables = tables_of(session);
            if tables.is_empty() {
                return;
            }
            let (schema, table) = &tables[rng.below(tables.len())];
            if !session.load_table(schema, table) {
                return;
            }
            session.add_column();
            let last = session.column_count() - 1;
            session.set_column_name(last, fresh_name(counter));
            let _ = session.confirm();
        }

        fn run_script(seed: u64, tally: &mut Tally) {
            let mut rng = Rng(seed);
            let mut counter = 0u64;
            let mut schemas = vec![empty_schema("sch_seed", "seed")];
            let mut extensions = Vec::new();
            let sessions = 2 + rng.below(4);
            for session_number in 0..sessions {
                let context = format!("seed {seed}, session {}", session_number + 1);
                let mut session = EditSessionState::default();
                session.apply_live_model(schemas, extensions);
                let wanted = 10 + rng.below(4);
                let mut created = 0;
                let mut attempts = 0;
                while created < wanted {
                    attempts += 1;
                    assert!(attempts < 500, "{context}: creates keep failing");
                    match rng.below(CREATE_KINDS + 3) {
                        kind if kind < CREATE_KINDS => {
                            if let Some(true) =
                                create_of_kind(&mut session, kind, &mut rng, &mut counter)
                            {
                                created += 1;
                                tally.creates += 1;
                                tally.by_kind[kind] += 1;
                            }
                        }
                        kind if kind == CREATE_KINDS => {
                            add_column_to_a_table(&mut session, &mut rng, &mut counter);
                        }
                        kind if kind == CREATE_KINDS + 1 => {
                            session.undo();
                        }
                        _ => {
                            session.redo();
                        }
                    }
                }
                let loaded = write_walk_and_load(
                    session.service().schemas(),
                    session.service().extensions(),
                    &context,
                )
                .unwrap_or_else(|error| panic!("{context}: the project is refused: {error:?}"));
                schemas = loaded.schemas().to_vec();
                extensions = loaded.extensions().to_vec();
                tally.sessions += 1;
            }
        }

        #[test]
        fn every_session_over_a_reloaded_model_mints_unique_ids_over_a_seeded_range() {
            const SCRIPTS: u64 = 1_000;
            let threads = std::thread::available_parallelism()
                .map_or(1, |count| count.get())
                .min(8) as u64;
            let mut tally = Tally::default();
            std::thread::scope(|scope| {
                let workers: Vec<_> = (0..threads)
                    .map(|worker| {
                        scope.spawn(move || {
                            let mut part = Tally::default();
                            for script in (worker..SCRIPTS).step_by(threads as usize) {
                                run_script(0x5EED_0000 + script, &mut part);
                            }
                            part
                        })
                    })
                    .collect();
                for worker in workers {
                    tally.absorb(worker.join().expect("a script panicked"));
                }
            });
            assert!(tally.sessions >= 2_000, "sessions: {}", tally.sessions);
            assert!(tally.creates >= 20_000, "creates: {}", tally.creates);
            for (kind, count) in tally.by_kind.iter().enumerate() {
                assert!(*count > 0, "no {} create ever committed", KIND_LABELS[kind]);
            }
        }

        #[test]
        fn the_commit_gate_refuses_the_collision_seeding_prevents_and_the_walk_still_sees_it() {
            let mut first = EditSessionState::default();
            first.apply_live_model(vec![empty_schema("sch_sales", "sales")], Vec::new());
            committed_table_then_column(&mut first);
            let mut second = EditSessionState::default();
            second.apply_live_model(
                first.service().schemas().to_vec(),
                first.service().extensions().to_vec(),
            );
            // Force the collision the seeding prevents: the commit-time gate
            // refuses the table whose id the model already holds.
            second.draft_seq = 0;
            assert!(second.load_create_table_in("sales"));
            second.set_name("customers");
            assert_eq!(second.confirm(), ConfirmResult::Rejected);
            assert_eq!(second.service().schemas(), first.service().schemas());

            // The oracle is not the gate: a model that holds `tbl_draft_1`
            // twice, put together without a commit, must still fail the walk.
            let mut schemas = first.service().schemas().to_vec();
            let table = schemas[0].tables()[0].clone();
            schemas.push(SchemaModel::new(
                id("sch_hr"),
                name("hr"),
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![table],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ));
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                write_walk_and_load(&schemas, first.service().extensions(), "forced").map(|_| ())
            }));
            assert!(
                outcome.is_err(),
                "a model holding tbl_draft_1 twice must fail the walk"
            );
        }
    }

    /// The default extension draft's `installSchema` flag follows the model:
    /// `docs/reference/model-files.md` makes it `false` exactly when the
    /// schema has its own entry in `schemas`, and the project reader refuses
    /// a project whose flag says otherwise.
    mod default_extension_install_schema {
        use super::draft_id_seeding::write_walk_and_load;
        use super::*;
        use pg_schema_core::layout::LayoutSnapshot;
        use pg_schema_core::project::{ProjectWriteInput, write_project};

        fn session_over(schema_names: &[&str]) -> EditSessionState {
            let schemas = schema_names
                .iter()
                .enumerate()
                .map(|(index, schema)| empty_schema(&format!("sch_{index}"), schema))
                .collect();
            EditSessionState::new(EditOperationService::new(schemas, Vec::new()))
        }

        /// Opens the default extension draft, names it and confirms it,
        /// touching no other field.
        fn confirm_the_default_extension(session: &mut EditSessionState) {
            session.load_create_extension();
            session.set_name("pgcrypto");
            assert!(session.confirm().is_committed());
        }

        /// Every `external` flag the written manifest states under an
        /// `installSchema` key, read from the text itself and not from the
        /// editor's accessors.
        fn written_install_schema_flags(session: &EditSessionState) -> Vec<bool> {
            let layout = LayoutSnapshot::new();
            let files = write_project(&ProjectWriteInput::new(
                session.service().schemas(),
                session.service().extensions(),
                &layout,
            ))
            .expect("generated names are path-safe");
            let manifest = files.manifest();
            let mut flags = Vec::new();
            let mut rest = manifest;
            while let Some(at) = rest.find("\"installSchema\"") {
                rest = &rest[at + "\"installSchema\"".len()..];
                let external = rest
                    .find("\"external\"")
                    .expect("a reference carries its flag");
                let value = rest[external + "\"external\"".len()..]
                    .trim_start_matches([':', ' ', '\n', '\t']);
                flags.push(if value.starts_with("true") {
                    true
                } else {
                    assert!(value.starts_with("false"), "unreadable flag: {value}");
                    false
                });
            }
            flags
        }

        #[test]
        fn the_default_extension_draft_marks_public_external_when_public_is_not_modeled() {
            let mut session = session_over(&["hr"]);

            confirm_the_default_extension(&mut session);

            write_walk_and_load(
                session.service().schemas(),
                session.service().extensions(),
                "pgcrypto over [hr]",
            )
            .expect("the project holds a reference the model supports and loads");
            assert!(session.install_schema_external());
        }

        #[test]
        fn the_default_extension_draft_is_internal_when_public_is_modeled() {
            let mut session = session_over(&["public"]);

            session.load_create_extension();
            assert!(!session.install_schema_external());
            session.set_name("pgcrypto");
            assert!(session.confirm().is_committed());

            write_walk_and_load(
                session.service().schemas(),
                session.service().extensions(),
                "pgcrypto over [public]",
            )
            .expect("the project loads");
        }

        /// Every subset of `public`, a schema spelled `Public` (a distinct
        /// name), and four others: 64 models, each through the default
        /// create, confirm, write and load.
        #[test]
        fn the_default_extension_flag_follows_every_subset_of_the_model_through_write_and_load() {
            const UNIVERSE: [&str; 6] = ["public", "Public", "sales", "inventory", "hr", "audit"];
            let mut driven = 0;
            for mask in 0..(1u32 << UNIVERSE.len()) {
                let modeled: Vec<&str> = UNIVERSE
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| mask & (1 << bit) != 0)
                    .map(|(_, schema)| *schema)
                    .collect();
                let context = format!("pgcrypto over {modeled:?}");
                let mut session = session_over(&modeled);

                confirm_the_default_extension(&mut session);

                let public_is_modeled = modeled.contains(&"public");
                assert_eq!(
                    session.install_schema_external(),
                    !public_is_modeled,
                    "{context}: the draft's flag"
                );
                assert_eq!(
                    written_install_schema_flags(&session),
                    [!public_is_modeled],
                    "{context}: the written manifest"
                );
                write_walk_and_load(
                    session.service().schemas(),
                    session.service().extensions(),
                    &context,
                )
                .unwrap_or_else(|error| panic!("{context}: the project is refused: {error:?}"));
                driven += 1;
            }
            assert_eq!(driven, 64);
        }

        #[test]
        fn an_existing_extension_opens_with_the_flag_it_holds_not_one_derived_from_the_model() {
            let held = Extension::new(
                id("ext_held"),
                name("pgcrypto"),
                ExtensionVersion::new("1.3").expect("version is non-blank"),
                true,
                Reference::new("public", false).expect("reference is non-blank"),
                None,
            );
            let mut session = EditSessionState::new(EditOperationService::new(
                vec![empty_schema("sch_hr", "hr")],
                vec![held],
            ));

            assert!(session.load_extension("pgcrypto"));

            assert!(!session.install_schema_external());
        }
    }
}
