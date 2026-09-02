//! Pure-Rust logic behind the edit-session `cxx-qt` bridge
//! (`crate::edit_session_bridge`, `specs/model-editing/tasks.md` task 17):
//! loads an entity or a create draft, pushes confirm through
//! [`pg_schema_core::editing::EditOperationService::apply`], and surfaces
//! [`pg_schema_core::editing::Diagnostic`] values keyed by
//! [`pg_schema_core::editing::FieldPath`] strings QML can bind. Nothing
//! here depends on `cxx-qt`/Qt — it is unit-testable exactly like
//! [`crate::undo_state`] (docs/standards/TESTING.md).
//!
//! Validation never happens in QML (docs/standards/QT-QML.md). Confirm
//! is a synchronous call on the Qt thread (plan.md); this module is the
//! pure core of that call. A failed validation never mutates the model.
//! Cancelling is simply not calling [`EditSessionState::confirm`] — task
//! 15 already proved that is not a history step.

use std::collections::BTreeMap;

use pg_schema_core::editing::{
    CommitError, CommitOutcome, Diagnostic, DiagnosticKind, EditOperation, EditOperationService,
    EntityDraft, EntityRef, FieldPath, SchemaDraft, Severity, validate_identifier,
};
use pg_schema_core::model::{EntityId, ObjectName, Table};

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

/// One open editor: a create or update payload plus the live field
/// strings QML edits (which may not yet be valid [`ObjectName`]s).
struct PendingSession {
    target: Option<EntityRef>,
    draft: EntityDraft,
    name: String,
    sql_body: String,
    data_type: String,
    selected_column: String,
}

/// Backs [`crate::edit_session_bridge::EditSessionBridgeRust`].
pub struct EditSessionState {
    service: EditOperationService,
    pending: Option<PendingSession>,
    diagnostics: Vec<Diagnostic>,
    last_outcome: Option<CommitOutcome>,
    apply_error_key: Option<&'static str>,
    draft_seq: u64,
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
        self.diagnostics
            .iter()
            .find(|diagnostic| diagnostic.field() == Some(field))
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
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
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
            sql_body: String::new(),
            data_type: String::new(),
            selected_column: String::new(),
        });
        self.clear_confirm_surface();
        true
    }

    /// Loads a table create draft (used by this task's nested-path tests
    /// and later by the table editor). SQL body stays empty; data type
    /// defaults to the first column's type when present.
    pub fn load_create_table(&mut self, schema: ObjectName, table: Table) {
        let name = table.name().as_str().to_string();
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
        self.pending = Some(PendingSession {
            target: None,
            draft: EntityDraft::Table { schema, table },
            name,
            sql_body: String::new(),
            data_type,
            selected_column,
        });
        self.clear_confirm_surface();
    }

    /// Loads a view-like SQL body into the session without applying.
    /// Later view editors own the full draft; the shared field only
    /// needs the body string stored as-is.
    pub fn load_sql_body(&mut self, sql_body: impl Into<String>) {
        if let Some(pending) = self.pending.as_mut() {
            pending.sql_body = sql_body.into();
        }
    }

    /// Validate → apply. Failed validation never mutates. Reserved-word
    /// warnings stay on the session after a successful commit.
    pub fn confirm(&mut self) -> ConfirmResult {
        let Some(pending) = self.pending.as_ref() else {
            return ConfirmResult::Idle;
        };
        let name = pending.name.clone();
        match ObjectName::new(&name) {
            Err(_) => {
                let report = validate_identifier("name", &name);
                self.diagnostics = report.diagnostics().to_vec();
                self.last_outcome = None;
                self.apply_error_key = None;
                ConfirmResult::Rejected
            }
            Ok(object_name) => {
                let operation = operation_with_name(pending, object_name);
                match self.service.apply(&operation) {
                    Ok(outcome) => {
                        let mut diagnostics = Vec::new();
                        collect_identifier_warnings(&operation, &mut diagnostics);
                        self.diagnostics = diagnostics;
                        self.apply_error_key = None;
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
                }
            }
        }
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

fn operation_with_name(pending: &PendingSession, name: ObjectName) -> EditOperation {
    let draft = rewrite_draft_name(&pending.draft, name);
    match &pending.target {
        Some(target) => EditOperation::Update {
            target: target.clone(),
            draft,
        },
        None => EditOperation::Create(draft),
    }
}

fn rewrite_draft_name(draft: &EntityDraft, name: ObjectName) -> EntityDraft {
    match draft {
        EntityDraft::Schema(schema) => EntityDraft::Schema(SchemaDraft::new(
            schema.id().clone(),
            name,
            schema.comment().map(str::to_string),
        )),
        EntityDraft::Table { schema, table } => EntityDraft::Table {
            schema: schema.clone(),
            table: table_with_name(table, name),
        },
        other => other.clone(),
    }
}

fn table_with_name(table: &Table, name: ObjectName) -> Table {
    Table::new(
        table.id().clone(),
        name,
        table.comment().map(str::to_string),
        table.unlogged(),
        table.columns().to_vec(),
        table.constraints().to_vec(),
        table.indexes().to_vec(),
        table.triggers().to_vec(),
        table.row_security(),
        table.rls_policies().to_vec(),
        table.partitioning().cloned(),
        table.partition_membership().cloned(),
    )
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
        Column, ColumnGenerationRule, DataType, EntityId, EnumType, ObjectName, RowSecurity,
        SchemaModel,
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
}
