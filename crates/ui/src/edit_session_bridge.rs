//! The `cxx-qt` bridge for the model-editing edit session
//! (`specs/model-editing/tasks.md` task 17): loads an entity or a create
//! draft into QML properties, exposes a `confirm` invokable, and surfaces
//! per-field diagnostics keyed by C4 `FieldPath` strings. See
//! [`crate::edit_session_state`] for the actual logic — this file
//! converts boundary types and emits the Qt-visible property changes; it
//! makes no validation or apply decision of its own (mirrors
//! [`crate::undo_bridge`]).
//!
//! Confirm is a synchronous call on the Qt thread (plan.md: editing is
//! not a background job). Failed validation never mutates the model.
//! Cancel is just not calling confirm.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/core/qlist/qlist_QString.h");
        type QList_QString = cxx_qt_lib::QList<QString>;

        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;

        include!("cxx-qt-lib/core/qmap/qmap_QString_QVariant.h");
        type QMap_QString_QVariant = cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>;
    }

    extern "RustQt" {
        /// Edit-session controller — see the module doc. Properties are
        /// nouns; invokables are verbs (`docs/standards/CXX-QT.md`).
        #[qobject]
        #[qml_element]
        #[qproperty(QString, name, cxx_name = "name")]
        #[qproperty(QString, sql_body, cxx_name = "sqlBody")]
        #[qproperty(QString, data_type, cxx_name = "dataType")]
        #[qproperty(QString, selected_column, cxx_name = "selectedColumn")]
        #[qproperty(QList_QString, data_types, cxx_name = "dataTypes")]
        #[qproperty(QList_QString, column_names, cxx_name = "columnNames")]
        #[qproperty(i32, diagnostics_revision, cxx_name = "diagnosticsRevision")]
        #[qproperty(bool, confirm_succeeded, cxx_name = "confirmSucceeded")]
        #[qproperty(i32, last_snapshot_id, cxx_name = "lastSnapshotId")]
        #[qproperty(QList_QString, last_changed_names, cxx_name = "lastChangedNames")]
        #[qproperty(QString, apply_error_key, cxx_name = "applyErrorKey")]
        type EditSessionBridge = super::EditSessionBridgeRust;

        /// Opens a schema create draft with a default name.
        #[cxx_name = "loadCreateSchema"]
        #[qinvokable]
        fn load_create_schema(self: Pin<&mut EditSessionBridge>);

        /// Loads an existing schema by catalog name. Returns whether it
        /// was found.
        #[cxx_name = "loadSchema"]
        #[qinvokable]
        fn load_schema(self: Pin<&mut EditSessionBridge>, name: &QString) -> bool;

        /// Validate → apply synchronously. `true` when a snapshot was
        /// committed. Diagnostics for the rejected fields are then
        /// readable via [`Self::diagnostic_key`].
        #[cxx_name = "confirm"]
        #[qinvokable]
        fn confirm(self: Pin<&mut EditSessionBridge>) -> bool;

        /// Catalog key for the diagnostic on `field_path`, or empty.
        #[cxx_name = "diagnosticKey"]
        #[qinvokable]
        fn diagnostic_key(self: &EditSessionBridge, field_path: &QString) -> QString;

        /// `"error"`, `"warning"`, or empty when `field_path` has no
        /// diagnostic.
        #[cxx_name = "diagnosticSeverity"]
        #[qinvokable]
        fn diagnostic_severity(self: &EditSessionBridge, field_path: &QString) -> QString;

        /// Fluent interpolation args for `field_path`'s diagnostic.
        #[cxx_name = "diagnosticArgs"]
        #[qinvokable]
        fn diagnostic_args(self: &EditSessionBridge, field_path: &QString)
        -> QMap_QString_QVariant;
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        #[cxx_name = "make_unique"]
        fn edit_session_bridge_new() -> UniquePtr<EditSessionBridge>;
    }
}

use std::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};

use pg_schema_core::editing::{EditOperationService, Severity};

use crate::edit_session_state::{ConfirmResult, EditSessionState};

/// The backing Rust struct for [`qobject::EditSessionBridge`].
pub struct EditSessionBridgeRust {
    state: EditSessionState,
    name: QString,
    sql_body: QString,
    data_type: QString,
    selected_column: QString,
    data_types: qobject::QList_QString,
    column_names: qobject::QList_QString,
    diagnostics_revision: i32,
    confirm_succeeded: bool,
    last_snapshot_id: i32,
    last_changed_names: qobject::QList_QString,
    apply_error_key: QString,
}

impl Default for EditSessionBridgeRust {
    fn default() -> Self {
        let state = EditSessionState::default();
        let data_types: qobject::QList_QString = state
            .data_types()
            .iter()
            .map(|value| QString::from(value.as_str()))
            .collect();
        Self {
            state,
            name: QString::default(),
            sql_body: QString::default(),
            data_type: QString::default(),
            selected_column: QString::default(),
            data_types,
            column_names: qobject::QList_QString::default(),
            diagnostics_revision: 0,
            confirm_succeeded: false,
            last_snapshot_id: 0,
            last_changed_names: qobject::QList_QString::default(),
            apply_error_key: QString::default(),
        }
    }
}

impl qobject::EditSessionBridge {
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::edit_session_bridge_new()
    }

    /// Hands a live [`EditOperationService`] to this bridge. Plain Rust
    /// — the composition root wires it; QML never constructs a service.
    pub fn bind_service(mut self: Pin<&mut Self>, service: EditOperationService) {
        self.as_mut().rust_mut().state = EditSessionState::new(service);
        self.as_mut().sync_from_state();
    }

    pub fn load_create_schema(mut self: Pin<&mut Self>) {
        self.as_mut().state_mut().load_create_schema();
        self.as_mut().sync_from_state();
    }

    pub fn load_schema(mut self: Pin<&mut Self>, name: &QString) -> bool {
        let found = self.as_mut().state_mut().load_schema(&name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn confirm(mut self: Pin<&mut Self>) -> bool {
        let name = self.name().to_string();
        let sql_body = self.sql_body().to_string();
        let data_type = self.data_type().to_string();
        let selected_column = self.selected_column().to_string();
        self.as_mut().state_mut().set_name(name);
        self.as_mut().state_mut().set_sql_body(sql_body);
        self.as_mut().state_mut().set_data_type(data_type);
        self.as_mut()
            .state_mut()
            .set_selected_column(selected_column);

        let result = self.as_mut().state_mut().confirm();
        let committed = result.is_committed();
        match &result {
            ConfirmResult::Committed {
                snapshot_id,
                changed_names,
            } => {
                tracing::info!(
                    snapshot_id,
                    changed = changed_names.len(),
                    "edit session confirmed"
                );
            }
            ConfirmResult::Rejected => {
                if self.as_ref().state().apply_error_key().is_none() {
                    tracing::debug!("edit session confirm rejected by validation");
                }
            }
            ConfirmResult::Idle => {}
        }
        self.as_mut().sync_from_state();
        committed
    }

    pub fn diagnostic_key(&self, field_path: &QString) -> QString {
        self.state
            .diagnostic_key(&field_path.to_string())
            .map(QString::from)
            .unwrap_or_default()
    }

    pub fn diagnostic_severity(&self, field_path: &QString) -> QString {
        match self.state.diagnostic_severity(&field_path.to_string()) {
            Some(Severity::Error) => QString::from("error"),
            Some(Severity::Warning) => QString::from("warning"),
            None => QString::default(),
        }
    }

    pub fn diagnostic_args(&self, field_path: &QString) -> qobject::QMap_QString_QVariant {
        let mut map = qobject::QMap_QString_QVariant::default();
        for (key, value) in self.state.diagnostic_args(&field_path.to_string()) {
            map.insert(
                QString::from(key.as_str()),
                QVariant::from(&QString::from(value.as_str())),
            );
        }
        map
    }

    fn state(&self) -> &EditSessionState {
        &self.state
    }

    fn state_mut(self: Pin<&mut Self>) -> &mut EditSessionState {
        &mut self.rust_mut().get_mut().state
    }

    fn sync_from_state(mut self: Pin<&mut Self>) {
        let name = QString::from(self.as_ref().state().name());
        let sql_body = QString::from(self.as_ref().state().sql_body());
        let data_type = QString::from(self.as_ref().state().data_type());
        let selected_column = QString::from(self.as_ref().state().selected_column());
        let data_types: qobject::QList_QString = self
            .as_ref()
            .state()
            .data_types()
            .iter()
            .map(|value| QString::from(value.as_str()))
            .collect();
        let column_names: qobject::QList_QString = self
            .as_ref()
            .state()
            .column_names()
            .iter()
            .map(|value| QString::from(value.as_str()))
            .collect();
        let last_changed_names: qobject::QList_QString = self
            .as_ref()
            .state()
            .last_outcome()
            .map(|outcome| {
                outcome
                    .changed()
                    .iter()
                    .map(|entity| QString::from(entity.name().as_str()))
                    .collect()
            })
            .unwrap_or_default();
        let last_snapshot_id = self
            .as_ref()
            .state()
            .last_outcome()
            .map(|outcome| i32::try_from(outcome.snapshot_id().value()).unwrap_or(i32::MAX))
            .unwrap_or(0);
        let confirm_succeeded = self.as_ref().state().last_outcome().is_some();
        let apply_error_key = QString::from(self.as_ref().state().apply_error_key().unwrap_or(""));
        let diagnostics_revision = self.as_ref().diagnostics_revision().wrapping_add(1);

        self.as_mut().set_name(name);
        self.as_mut().set_sql_body(sql_body);
        self.as_mut().set_data_type(data_type);
        self.as_mut().set_selected_column(selected_column);
        self.as_mut().set_data_types(data_types);
        self.as_mut().set_column_names(column_names);
        self.as_mut().set_last_changed_names(last_changed_names);
        self.as_mut().set_last_snapshot_id(last_snapshot_id);
        self.as_mut().set_confirm_succeeded(confirm_succeeded);
        self.as_mut().set_apply_error_key(apply_error_key);
        self.as_mut().set_diagnostics_revision(diagnostics_revision);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::editing::EditOperationService;
    use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};

    fn empty_schema(schema_id: &str, schema_name: &str) -> SchemaModel {
        SchemaModel::new(
            EntityId::new(schema_id).unwrap(),
            ObjectName::new(schema_name).unwrap(),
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

    #[test]
    fn a_fresh_bridge_confirm_is_idle() {
        let mut bridge = qobject::EditSessionBridge::new();

        assert!(!bridge.pin_mut().confirm());
        assert!(!bridge.confirm_succeeded());
    }

    #[test]
    fn load_create_schema_then_confirm_commits_and_exposes_the_changed_set() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().load_create_schema();
        bridge.pin_mut().set_name(QString::from("hr"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
        assert_eq!(*bridge.last_snapshot_id(), 1);
        let changed: Vec<String> = bridge
            .last_changed_names()
            .iter()
            .map(|value| value.to_string())
            .collect();
        assert_eq!(changed, vec!["hr".to_string()]);
        assert!(
            bridge
                .diagnostic_key(&QString::from("name"))
                .to_string()
                .is_empty()
        );
    }

    #[test]
    fn blank_name_confirm_surfaces_the_name_diagnostic_key() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().load_create_schema();
        bridge.pin_mut().set_name(QString::from(""));

        assert!(!bridge.pin_mut().confirm());
        assert!(!bridge.confirm_succeeded());
        assert_eq!(
            bridge.diagnostic_key(&QString::from("name")).to_string(),
            "error-edit-identifier-blank"
        );
        assert_eq!(
            bridge
                .diagnostic_severity(&QString::from("name"))
                .to_string(),
            "error"
        );
    }

    #[test]
    fn load_schema_copies_the_existing_name() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().load_schema(&QString::from("sales")));
        assert_eq!(bridge.name().to_string(), "sales");
        assert!(!bridge.pin_mut().load_schema(&QString::from("missing")));
    }

    #[test]
    fn data_types_are_non_empty_built_ins_from_the_bridge() {
        let bridge = qobject::EditSessionBridge::new();

        let types: Vec<String> = bridge
            .data_types()
            .iter()
            .map(|value| value.to_string())
            .collect();
        assert!(types.contains(&"integer".to_string()));
        assert!(types.contains(&"text".to_string()));
    }
}
