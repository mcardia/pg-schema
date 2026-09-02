//! Pure-Rust logic behind the edit-session `cxx-qt` bridge
//! (`crate::edit_session_bridge`, `specs/model-editing/tasks.md` tasks 17
//! and 18): loads an entity or a create draft, pushes confirm through
//! [`pg_schema_core::editing::EditOperationService::apply`], and surfaces
//! [`pg_schema_core::editing::Diagnostic`] values keyed by
//! [`pg_schema_core::editing::FieldPath`] strings QML can bind. Table and
//! column editors mutate column drafts here; the delete-impact dialog
//! requests [`pg_schema_core::editing::analyze`] and confirms via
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

use pg_schema_core::editing::{
    CommitError, CommitOutcome, Diagnostic, DiagnosticKind, EditOperation, EditOperationService,
    EntityDraft, EntityKind, EntityRef, FieldPath, SchemaDraft, Severity, analyze,
    validate_identifier,
};
use pg_schema_core::model::{
    Column, ColumnGenerationRule, DataType, EntityId, IdentityGeneration, IdentitySequence,
    ObjectName, Table,
};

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
}

impl Default for EditSessionState {
    fn default() -> Self {
        Self::new(EditOperationService::new(Vec::new(), Vec::new()))
    }
}

impl EditSessionState {
    pub fn new(service: EditOperationService) -> Self {
        Self {
            service,
            pending: None,
            diagnostics: Vec::new(),
            last_outcome: None,
            apply_error_key: None,
            draft_seq: 0,
            delete_target: None,
            impact_dependents: Vec::new(),
            impact_external: Vec::new(),
        }
    }

    pub fn service(&self) -> &EditOperationService {
        &self.service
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
        });
        self.clear_confirm_surface();
        true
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
        let Some(target) = entity_ref_from_parts(kind, schema, name, parent_table) else {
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
        let Some(target) = self.delete_target.clone() else {
            return ConfirmResult::Idle;
        };
        match self.service.apply(&EditOperation::Delete(target)) {
            Ok(outcome) => {
                self.diagnostics = Vec::new();
                self.apply_error_key = None;
                self.retain_committed(outcome)
            }
            Err(CommitError::Invalid(report)) => {
                self.diagnostics = report.diagnostics().to_vec();
                self.last_outcome = None;
                self.apply_error_key = None;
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
                    self.apply_error_key = None;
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
            optional_text(&pending.comment).or_else(|| schema.comment().map(str::to_string)),
        ))),
        EntityDraft::Table { schema, table } => {
            let columns = assemble_columns(&pending.column_drafts)?;
            Ok(EntityDraft::Table {
                schema: schema.clone(),
                table: table_from_draft(table, name, &pending.comment, pending.unlogged, columns),
            })
        }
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

fn optional_text(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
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
            id: EntityId::new(format!("col_draft_{seq}")).expect("draft id is non-blank"),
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

fn args_for_kind(kind: &DiagnosticKind) -> BTreeMap<String, String> {
    let mut args = BTreeMap::new();
    match kind {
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
        DiagnosticKind::IdentifierBlank
        | DiagnosticKind::IdentifierContainsNul
        | DiagnosticKind::ReservedWord => {}
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::editing::{EntityKind, MAX_IDENTIFIER_BYTES};
    use pg_schema_core::model::{
        Column, ColumnGenerationRule, Constraint, ConstraintKind, DataType, Deferrability,
        DeleteAction, EntityId, EnumType, IdentityGeneration, MatchType, ObjectName, Reference,
        ReferentialAction, RowSecurity, SchemaModel,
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
}
