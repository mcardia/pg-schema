//! The `cxx-qt` bridge for the model-editing edit session
//! (`specs/model-editing/tasks.md` tasks 17, 18, 19, 20, and 21): loads an
//! entity or a create draft into QML properties, exposes confirm /
//! confirm-delete invokables, and surfaces per-field diagnostics keyed by
//! C4 `FieldPath` strings. See [`crate::edit_session_state`] for the actual
//! logic — this file converts boundary types and emits the Qt-visible
//! property changes; it makes no validation or apply decision of its
//! own (mirrors [`crate::undo_bridge`]).
//!
//! Confirm is a synchronous call on the Qt thread (plan.md: editing is
//! not a background job). Failed validation never mutates the model.
//! Cancel is just not calling confirm / confirmDelete.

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
        #[qproperty(QString, comment, cxx_name = "comment")]
        #[qproperty(bool, unlogged, cxx_name = "unlogged")]
        #[qproperty(QString, sql_body, cxx_name = "sqlBody")]
        #[qproperty(QString, data_type, cxx_name = "dataType")]
        #[qproperty(QString, selected_column, cxx_name = "selectedColumn")]
        #[qproperty(QList_QString, data_types, cxx_name = "dataTypes")]
        #[qproperty(QList_QString, column_names, cxx_name = "columnNames")]
        #[qproperty(i32, column_count, cxx_name = "columnCount")]
        #[qproperty(i32, columns_revision, cxx_name = "columnsRevision")]
        #[qproperty(i32, diagnostics_revision, cxx_name = "diagnosticsRevision")]
        #[qproperty(bool, confirm_succeeded, cxx_name = "confirmSucceeded")]
        #[qproperty(i32, last_snapshot_id, cxx_name = "lastSnapshotId")]
        #[qproperty(QList_QString, last_changed_names, cxx_name = "lastChangedNames")]
        #[qproperty(QString, apply_error_key, cxx_name = "applyErrorKey")]
        #[qproperty(QList_QString, dependent_names, cxx_name = "dependentNames")]
        #[qproperty(QList_QString, dependent_kinds, cxx_name = "dependentKinds")]
        #[qproperty(QList_QString, external_names, cxx_name = "externalNames")]
        #[qproperty(QList_QString, external_kinds, cxx_name = "externalKinds")]
        #[qproperty(QString, constraint_kind, cxx_name = "constraintKind")]
        #[qproperty(bool, deferrable, cxx_name = "deferrable")]
        #[qproperty(bool, initially_deferred, cxx_name = "initiallyDeferred")]
        #[qproperty(bool, nulls_not_distinct, cxx_name = "nullsNotDistinct")]
        #[qproperty(QString, referenced_table, cxx_name = "referencedTable")]
        #[qproperty(bool, referenced_external, cxx_name = "referencedExternal")]
        #[qproperty(QString, on_delete, cxx_name = "onDelete")]
        #[qproperty(QString, on_update, cxx_name = "onUpdate")]
        #[qproperty(QString, match_type, cxx_name = "matchType")]
        #[qproperty(bool, not_valid, cxx_name = "notValid")]
        #[qproperty(QString, check_expression, cxx_name = "checkExpression")]
        #[qproperty(bool, no_inherit, cxx_name = "noInherit")]
        #[qproperty(QString, access_method, cxx_name = "accessMethod")]
        #[qproperty(QString, predicate, cxx_name = "predicate")]
        #[qproperty(bool, index_unique, cxx_name = "indexUnique")]
        #[qproperty(i32, constraint_column_count, cxx_name = "constraintColumnCount")]
        #[qproperty(i32, constraint_include_count, cxx_name = "constraintIncludeCount")]
        #[qproperty(i32, referenced_column_count, cxx_name = "referencedColumnCount")]
        #[qproperty(i32, on_delete_set_column_count, cxx_name = "onDeleteSetColumnCount")]
        #[qproperty(i32, exclusion_element_count, cxx_name = "exclusionElementCount")]
        #[qproperty(i32, index_column_count, cxx_name = "indexColumnCount")]
        #[qproperty(i32, index_include_count, cxx_name = "indexIncludeCount")]
        #[qproperty(QString, check_option, cxx_name = "checkOption")]
        #[qproperty(bool, security_barrier, cxx_name = "securityBarrier")]
        #[qproperty(bool, security_invoker, cxx_name = "securityInvoker")]
        #[qproperty(bool, populated, cxx_name = "populated")]
        #[qproperty(QString, language, cxx_name = "language")]
        #[qproperty(QString, volatility, cxx_name = "volatility")]
        #[qproperty(QString, routine_security, cxx_name = "routineSecurity")]
        #[qproperty(bool, returns_set, cxx_name = "returnsSet")]
        #[qproperty(bool, strict, cxx_name = "strict")]
        #[qproperty(QString, parallel_safety, cxx_name = "parallelSafety")]
        #[qproperty(bool, leakproof, cxx_name = "leakproof")]
        #[qproperty(QString, estimated_cost, cxx_name = "estimatedCost")]
        #[qproperty(QString, estimated_rows, cxx_name = "estimatedRows")]
        #[qproperty(QString, trigger_timing, cxx_name = "triggerTiming")]
        #[qproperty(QString, trigger_level, cxx_name = "triggerLevel")]
        #[qproperty(QString, trigger_function, cxx_name = "triggerFunction")]
        #[qproperty(bool, trigger_function_external, cxx_name = "triggerFunctionExternal")]
        #[qproperty(QString, when_expression, cxx_name = "whenExpression")]
        #[qproperty(
            QString,
            old_transition_table_name,
            cxx_name = "oldTransitionTableName"
        )]
        #[qproperty(
            QString,
            new_transition_table_name,
            cxx_name = "newTransitionTableName"
        )]
        #[qproperty(bool, trigger_enabled, cxx_name = "triggerEnabled")]
        #[qproperty(bool, is_constraint_trigger, cxx_name = "isConstraintTrigger")]
        #[qproperty(QString, constraint_table, cxx_name = "constraintTable")]
        #[qproperty(bool, constraint_table_external, cxx_name = "constraintTableExternal")]
        #[qproperty(bool, event_insert, cxx_name = "eventInsert")]
        #[qproperty(bool, event_update, cxx_name = "eventUpdate")]
        #[qproperty(bool, event_delete, cxx_name = "eventDelete")]
        #[qproperty(bool, event_truncate, cxx_name = "eventTruncate")]
        #[qproperty(bool, update_of_enabled, cxx_name = "updateOfEnabled")]
        #[qproperty(i32, dependency_count, cxx_name = "dependencyCount")]
        #[qproperty(i32, argument_count, cxx_name = "argumentCount")]
        #[qproperty(i32, config_parameter_count, cxx_name = "configParameterCount")]
        #[qproperty(i32, trigger_argument_count, cxx_name = "triggerArgumentCount")]
        #[qproperty(i32, update_of_column_count, cxx_name = "updateOfColumnCount")]
        #[qproperty(i32, mat_view_index_count, cxx_name = "matViewIndexCount")]
        #[qproperty(QString, seq_start, cxx_name = "seqStart")]
        #[qproperty(QString, seq_increment, cxx_name = "seqIncrement")]
        #[qproperty(QString, seq_min, cxx_name = "seqMin")]
        #[qproperty(QString, seq_max, cxx_name = "seqMax")]
        #[qproperty(QString, seq_cache, cxx_name = "seqCache")]
        #[qproperty(bool, seq_cycle, cxx_name = "seqCycle")]
        #[qproperty(QString, owned_by, cxx_name = "ownedBy")]
        #[qproperty(bool, owned_by_external, cxx_name = "ownedByExternal")]
        #[qproperty(QString, collation, cxx_name = "collation")]
        #[qproperty(bool, not_null, cxx_name = "notNull")]
        #[qproperty(QString, default_expression, cxx_name = "defaultExpression")]
        #[qproperty(QString, extension_version, cxx_name = "extensionVersion")]
        #[qproperty(bool, relocatable, cxx_name = "relocatable")]
        #[qproperty(QString, install_schema, cxx_name = "installSchema")]
        #[qproperty(bool, install_schema_external, cxx_name = "installSchemaExternal")]
        #[qproperty(QString, partition_strategy, cxx_name = "partitionStrategy")]
        #[qproperty(QString, partition_of, cxx_name = "partitionOf")]
        #[qproperty(bool, partition_of_external, cxx_name = "partitionOfExternal")]
        #[qproperty(QString, partition_bound, cxx_name = "partitionBound")]
        #[qproperty(bool, is_default_partition, cxx_name = "isDefaultPartition")]
        #[qproperty(bool, permissive, cxx_name = "permissive")]
        #[qproperty(QString, policy_command, cxx_name = "policyCommand")]
        #[qproperty(QString, using_expression, cxx_name = "usingExpression")]
        #[qproperty(QString, with_check_expression, cxx_name = "withCheckExpression")]
        #[qproperty(i32, enum_value_count, cxx_name = "enumValueCount")]
        #[qproperty(i32, domain_check_count, cxx_name = "domainCheckCount")]
        #[qproperty(i32, partition_key_count, cxx_name = "partitionKeyCount")]
        #[qproperty(i32, role_count, cxx_name = "roleCount")]
        #[qproperty(bool, editing_locked, cxx_name = "editingLocked")]
        #[qproperty(bool, editor_dismissed, cxx_name = "editorDismissed")]
        #[qproperty(bool, target_missing, cxx_name = "targetMissing")]
        #[qproperty(QString, dismiss_notice_key, cxx_name = "dismissNoticeKey")]
        #[qproperty(bool, can_undo, cxx_name = "canUndo")]
        #[qproperty(bool, can_redo, cxx_name = "canRedo")]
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

        /// Opens a table create draft in `schema`.
        #[cxx_name = "loadCreateTable"]
        #[qinvokable]
        fn load_create_table(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        /// Loads an existing table. Returns whether it was found.
        #[cxx_name = "loadTable"]
        #[qinvokable]
        fn load_table(self: Pin<&mut EditSessionBridge>, schema: &QString, name: &QString) -> bool;

        #[cxx_name = "loadCreateConstraint"]
        #[qinvokable]
        fn load_create_constraint(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
        ) -> bool;

        #[cxx_name = "loadConstraint"]
        #[qinvokable]
        fn load_constraint(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateIndex"]
        #[qinvokable]
        fn load_create_index(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
        ) -> bool;

        #[cxx_name = "loadIndex"]
        #[qinvokable]
        fn load_index(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateView"]
        #[qinvokable]
        fn load_create_view(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        #[cxx_name = "loadView"]
        #[qinvokable]
        fn load_view(self: Pin<&mut EditSessionBridge>, schema: &QString, name: &QString) -> bool;

        #[cxx_name = "loadCreateMaterializedView"]
        #[qinvokable]
        fn load_create_materialized_view(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
        ) -> bool;

        #[cxx_name = "loadMaterializedView"]
        #[qinvokable]
        fn load_materialized_view(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateFunction"]
        #[qinvokable]
        fn load_create_function(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        #[cxx_name = "loadFunction"]
        #[qinvokable]
        fn load_function(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateProcedure"]
        #[qinvokable]
        fn load_create_procedure(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        #[cxx_name = "loadProcedure"]
        #[qinvokable]
        fn load_procedure(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateTrigger"]
        #[qinvokable]
        fn load_create_trigger(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
        ) -> bool;

        #[cxx_name = "loadTrigger"]
        #[qinvokable]
        fn load_trigger(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateSequence"]
        #[qinvokable]
        fn load_create_sequence(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        #[cxx_name = "loadSequence"]
        #[qinvokable]
        fn load_sequence(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateEnum"]
        #[qinvokable]
        fn load_create_enum(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        #[cxx_name = "loadEnum"]
        #[qinvokable]
        fn load_enum(self: Pin<&mut EditSessionBridge>, schema: &QString, name: &QString) -> bool;

        #[cxx_name = "loadCreateDomain"]
        #[qinvokable]
        fn load_create_domain(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        #[cxx_name = "loadDomain"]
        #[qinvokable]
        fn load_domain(self: Pin<&mut EditSessionBridge>, schema: &QString, name: &QString)
        -> bool;

        #[cxx_name = "loadCreateComposite"]
        #[qinvokable]
        fn load_create_composite(self: Pin<&mut EditSessionBridge>, schema: &QString) -> bool;

        #[cxx_name = "loadComposite"]
        #[qinvokable]
        fn load_composite(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateExtension"]
        #[qinvokable]
        fn load_create_extension(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "loadExtension"]
        #[qinvokable]
        fn load_extension(self: Pin<&mut EditSessionBridge>, name: &QString) -> bool;

        #[cxx_name = "loadCreatePartition"]
        #[qinvokable]
        fn load_create_partition(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
        ) -> bool;

        #[cxx_name = "loadPartition"]
        #[qinvokable]
        fn load_partition(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
            name: &QString,
        ) -> bool;

        #[cxx_name = "loadCreateRlsPolicy"]
        #[qinvokable]
        fn load_create_rls_policy(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
        ) -> bool;

        #[cxx_name = "loadRlsPolicy"]
        #[qinvokable]
        fn load_rls_policy(
            self: Pin<&mut EditSessionBridge>,
            schema: &QString,
            table: &QString,
            name: &QString,
        ) -> bool;

        /// Applies the trigger UPDATE OF kind-switch, injecting a default
        /// parent column when enabling an empty list.
        #[cxx_name = "applyUpdateOfEnabled"]
        #[qinvokable]
        fn apply_update_of_enabled(self: Pin<&mut EditSessionBridge>, enabled: bool);

        /// Applies a constraint kind, injecting kind-dependent list
        /// defaults and refreshing count qproperties.
        #[cxx_name = "applyConstraintKind"]
        #[qinvokable]
        fn apply_constraint_kind(self: Pin<&mut EditSessionBridge>, kind: &QString);

        /// Column names of the currently typed referenced table (FK).
        #[cxx_name = "referencedColumnNames"]
        #[qinvokable]
        fn referenced_column_names(self: &EditSessionBridge) -> QList_QString;

        /// Appends a default column draft.
        #[cxx_name = "addColumn"]
        #[qinvokable]
        fn add_column(self: Pin<&mut EditSessionBridge>);

        /// Removes the column draft at `index`.
        #[cxx_name = "removeColumn"]
        #[qinvokable]
        fn remove_column(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "columnName"]
        #[qinvokable]
        fn column_name(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnName"]
        #[qinvokable]
        fn set_column_name(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "columnDataType"]
        #[qinvokable]
        fn column_data_type(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnDataType"]
        #[qinvokable]
        fn set_column_data_type(self: Pin<&mut EditSessionBridge>, index: i32, data_type: &QString);

        #[cxx_name = "columnCollation"]
        #[qinvokable]
        fn column_collation(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnCollation"]
        #[qinvokable]
        fn set_column_collation(self: Pin<&mut EditSessionBridge>, index: i32, collation: &QString);

        #[cxx_name = "columnNotNull"]
        #[qinvokable]
        fn column_not_null(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setColumnNotNull"]
        #[qinvokable]
        fn set_column_not_null(self: Pin<&mut EditSessionBridge>, index: i32, not_null: bool);

        #[cxx_name = "columnComment"]
        #[qinvokable]
        fn column_comment(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnComment"]
        #[qinvokable]
        fn set_column_comment(self: Pin<&mut EditSessionBridge>, index: i32, comment: &QString);

        #[cxx_name = "columnDefaultExpression"]
        #[qinvokable]
        fn column_default_expression(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnDefaultExpression"]
        #[qinvokable]
        fn set_column_default_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnIdentityGeneration"]
        #[qinvokable]
        fn column_identity_generation(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnIdentityGeneration"]
        #[qinvokable]
        fn set_column_identity_generation(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnGeneratedExpression"]
        #[qinvokable]
        fn column_generated_expression(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnGeneratedExpression"]
        #[qinvokable]
        fn set_column_generated_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnGenerationKind"]
        #[qinvokable]
        fn column_generation_kind(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnGenerationKind"]
        #[qinvokable]
        fn set_column_generation_kind(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            kind: &QString,
        );

        #[cxx_name = "columnIdentitySequenceDataType"]
        #[qinvokable]
        fn column_identity_sequence_data_type(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnIdentitySequenceDataType"]
        #[qinvokable]
        fn set_column_identity_sequence_data_type(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnIdentitySequenceUnlogged"]
        #[qinvokable]
        fn column_identity_sequence_unlogged(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setColumnIdentitySequenceUnlogged"]
        #[qinvokable]
        fn set_column_identity_sequence_unlogged(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            unlogged: bool,
        );

        #[cxx_name = "columnIdentitySequenceStart"]
        #[qinvokable]
        fn column_identity_sequence_start(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnIdentitySequenceStart"]
        #[qinvokable]
        fn set_column_identity_sequence_start(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnIdentitySequenceIncrement"]
        #[qinvokable]
        fn column_identity_sequence_increment(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnIdentitySequenceIncrement"]
        #[qinvokable]
        fn set_column_identity_sequence_increment(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnIdentitySequenceMin"]
        #[qinvokable]
        fn column_identity_sequence_min(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnIdentitySequenceMin"]
        #[qinvokable]
        fn set_column_identity_sequence_min(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnIdentitySequenceMax"]
        #[qinvokable]
        fn column_identity_sequence_max(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnIdentitySequenceMax"]
        #[qinvokable]
        fn set_column_identity_sequence_max(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnIdentitySequenceCache"]
        #[qinvokable]
        fn column_identity_sequence_cache(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setColumnIdentitySequenceCache"]
        #[qinvokable]
        fn set_column_identity_sequence_cache(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "columnIdentitySequenceCycle"]
        #[qinvokable]
        fn column_identity_sequence_cycle(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setColumnIdentitySequenceCycle"]
        #[qinvokable]
        fn set_column_identity_sequence_cycle(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            cycle: bool,
        );

        #[cxx_name = "constraintColumn"]
        #[qinvokable]
        fn constraint_column(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setConstraintColumn"]
        #[qinvokable]
        fn set_constraint_column(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "addConstraintColumn"]
        #[qinvokable]
        fn add_constraint_column(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeConstraintColumn"]
        #[qinvokable]
        fn remove_constraint_column(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "constraintInclude"]
        #[qinvokable]
        fn constraint_include(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setConstraintInclude"]
        #[qinvokable]
        fn set_constraint_include(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "addConstraintInclude"]
        #[qinvokable]
        fn add_constraint_include(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeConstraintInclude"]
        #[qinvokable]
        fn remove_constraint_include(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "referencedColumn"]
        #[qinvokable]
        fn referenced_column(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setReferencedColumn"]
        #[qinvokable]
        fn set_referenced_column(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "addReferencedColumn"]
        #[qinvokable]
        fn add_referenced_column(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeReferencedColumn"]
        #[qinvokable]
        fn remove_referenced_column(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "onDeleteSetColumn"]
        #[qinvokable]
        fn on_delete_set_column(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setOnDeleteSetColumn"]
        #[qinvokable]
        fn set_on_delete_set_column(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "addOnDeleteSetColumn"]
        #[qinvokable]
        fn add_on_delete_set_column(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeOnDeleteSetColumn"]
        #[qinvokable]
        fn remove_on_delete_set_column(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "addExclusionElement"]
        #[qinvokable]
        fn add_exclusion_element(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeExclusionElement"]
        #[qinvokable]
        fn remove_exclusion_element(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "addIndexColumn"]
        #[qinvokable]
        fn add_index_column(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeIndexColumn"]
        #[qinvokable]
        fn remove_index_column(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "indexInclude"]
        #[qinvokable]
        fn index_include(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexInclude"]
        #[qinvokable]
        fn set_index_include(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "addIndexInclude"]
        #[qinvokable]
        fn add_index_include(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeIndexInclude"]
        #[qinvokable]
        fn remove_index_include(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "indexColumnUsesExpression"]
        #[qinvokable]
        fn index_column_uses_expression(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setIndexColumnUsesExpression"]
        #[qinvokable]
        fn set_index_column_uses_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            uses_expression: bool,
        );

        #[cxx_name = "indexColumnName"]
        #[qinvokable]
        fn index_column_name(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexColumnName"]
        #[qinvokable]
        fn set_index_column_name(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "indexColumnExpression"]
        #[qinvokable]
        fn index_column_expression(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexColumnExpression"]
        #[qinvokable]
        fn set_index_column_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "indexColumnOperatorClass"]
        #[qinvokable]
        fn index_column_operator_class(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexColumnOperatorClass"]
        #[qinvokable]
        fn set_index_column_operator_class(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "indexColumnOperatorClassParameters"]
        #[qinvokable]
        fn index_column_operator_class_parameters(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexColumnOperatorClassParameters"]
        #[qinvokable]
        fn set_index_column_operator_class_parameters(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "indexColumnSortOrder"]
        #[qinvokable]
        fn index_column_sort_order(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexColumnSortOrder"]
        #[qinvokable]
        fn set_index_column_sort_order(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "indexColumnNullsOrder"]
        #[qinvokable]
        fn index_column_nulls_order(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexColumnNullsOrder"]
        #[qinvokable]
        fn set_index_column_nulls_order(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "indexColumnCollation"]
        #[qinvokable]
        fn index_column_collation(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setIndexColumnCollation"]
        #[qinvokable]
        fn set_index_column_collation(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "exclusionElementUsesExpression"]
        #[qinvokable]
        fn exclusion_element_uses_expression(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setExclusionElementUsesExpression"]
        #[qinvokable]
        fn set_exclusion_element_uses_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            uses_expression: bool,
        );

        #[cxx_name = "exclusionElementColumn"]
        #[qinvokable]
        fn exclusion_element_column(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setExclusionElementColumn"]
        #[qinvokable]
        fn set_exclusion_element_column(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            name: &QString,
        );

        #[cxx_name = "exclusionElementExpression"]
        #[qinvokable]
        fn exclusion_element_expression(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setExclusionElementExpression"]
        #[qinvokable]
        fn set_exclusion_element_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "exclusionElementOperatorClass"]
        #[qinvokable]
        fn exclusion_element_operator_class(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setExclusionElementOperatorClass"]
        #[qinvokable]
        fn set_exclusion_element_operator_class(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "exclusionElementOperatorClassParameters"]
        #[qinvokable]
        fn exclusion_element_operator_class_parameters(
            self: &EditSessionBridge,
            index: i32,
        ) -> QString;

        #[cxx_name = "setExclusionElementOperatorClassParameters"]
        #[qinvokable]
        fn set_exclusion_element_operator_class_parameters(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "exclusionElementSortOrder"]
        #[qinvokable]
        fn exclusion_element_sort_order(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setExclusionElementSortOrder"]
        #[qinvokable]
        fn set_exclusion_element_sort_order(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "exclusionElementNullsOrder"]
        #[qinvokable]
        fn exclusion_element_nulls_order(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setExclusionElementNullsOrder"]
        #[qinvokable]
        fn set_exclusion_element_nulls_order(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "exclusionElementCollation"]
        #[qinvokable]
        fn exclusion_element_collation(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setExclusionElementCollation"]
        #[qinvokable]
        fn set_exclusion_element_collation(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "exclusionElementOperator"]
        #[qinvokable]
        fn exclusion_element_operator(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setExclusionElementOperator"]
        #[qinvokable]
        fn set_exclusion_element_operator(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "dependencyQualifiedName"]
        #[qinvokable]
        fn dependency_qualified_name(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setDependencyQualifiedName"]
        #[qinvokable]
        fn set_dependency_qualified_name(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "dependencyExternal"]
        #[qinvokable]
        fn dependency_external(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setDependencyExternal"]
        #[qinvokable]
        fn set_dependency_external(self: Pin<&mut EditSessionBridge>, index: i32, value: bool);

        #[cxx_name = "addDependency"]
        #[qinvokable]
        fn add_dependency(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeDependency"]
        #[qinvokable]
        fn remove_dependency(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "argumentName"]
        #[qinvokable]
        fn argument_name(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setArgumentName"]
        #[qinvokable]
        fn set_argument_name(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "argumentDataType"]
        #[qinvokable]
        fn argument_data_type(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setArgumentDataType"]
        #[qinvokable]
        fn set_argument_data_type(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "argumentMode"]
        #[qinvokable]
        fn argument_mode(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setArgumentMode"]
        #[qinvokable]
        fn set_argument_mode(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "argumentDefaultExpression"]
        #[qinvokable]
        fn argument_default_expression(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setArgumentDefaultExpression"]
        #[qinvokable]
        fn set_argument_default_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "addArgument"]
        #[qinvokable]
        fn add_argument(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeArgument"]
        #[qinvokable]
        fn remove_argument(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "configParameter"]
        #[qinvokable]
        fn config_parameter(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setConfigParameter"]
        #[qinvokable]
        fn set_config_parameter(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "addConfigParameter"]
        #[qinvokable]
        fn add_config_parameter(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeConfigParameter"]
        #[qinvokable]
        fn remove_config_parameter(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "triggerArgument"]
        #[qinvokable]
        fn trigger_argument(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setTriggerArgument"]
        #[qinvokable]
        fn set_trigger_argument(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "addTriggerArgument"]
        #[qinvokable]
        fn add_trigger_argument(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeTriggerArgument"]
        #[qinvokable]
        fn remove_trigger_argument(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "updateOfColumn"]
        #[qinvokable]
        fn update_of_column(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setUpdateOfColumn"]
        #[qinvokable]
        fn set_update_of_column(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "addUpdateOfColumn"]
        #[qinvokable]
        fn add_update_of_column(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeUpdateOfColumn"]
        #[qinvokable]
        fn remove_update_of_column(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "matViewIndexName"]
        #[qinvokable]
        fn mat_view_index_name(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setMatViewIndexName"]
        #[qinvokable]
        fn set_mat_view_index_name(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "matViewIndexUnique"]
        #[qinvokable]
        fn mat_view_index_unique(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setMatViewIndexUnique"]
        #[qinvokable]
        fn set_mat_view_index_unique(self: Pin<&mut EditSessionBridge>, index: i32, value: bool);

        #[cxx_name = "matViewIndexMethod"]
        #[qinvokable]
        fn mat_view_index_method(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setMatViewIndexMethod"]
        #[qinvokable]
        fn set_mat_view_index_method(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "addMatViewIndex"]
        #[qinvokable]
        fn add_mat_view_index(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeMatViewIndex"]
        #[qinvokable]
        fn remove_mat_view_index(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "matViewIndexColumnCount"]
        #[qinvokable]
        fn mat_view_index_column_count(self: &EditSessionBridge, index: i32) -> i32;

        #[cxx_name = "addMatViewIndexColumn"]
        #[qinvokable]
        fn add_mat_view_index_column(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "removeMatViewIndexColumn"]
        #[qinvokable]
        fn remove_mat_view_index_column(self: Pin<&mut EditSessionBridge>, index: i32, column: i32);

        #[cxx_name = "matViewIndexColumnUsesExpression"]
        #[qinvokable]
        fn mat_view_index_column_uses_expression(
            self: &EditSessionBridge,
            index: i32,
            column: i32,
        ) -> bool;

        #[cxx_name = "setMatViewIndexColumnUsesExpression"]
        #[qinvokable]
        fn set_mat_view_index_column_uses_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            uses_expression: bool,
        );

        #[cxx_name = "matViewIndexColumnName"]
        #[qinvokable]
        fn mat_view_index_column_name(self: &EditSessionBridge, index: i32, column: i32)
        -> QString;

        #[cxx_name = "setMatViewIndexColumnName"]
        #[qinvokable]
        fn set_mat_view_index_column_name(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            value: &QString,
        );

        #[cxx_name = "matViewIndexColumnExpression"]
        #[qinvokable]
        fn mat_view_index_column_expression(
            self: &EditSessionBridge,
            index: i32,
            column: i32,
        ) -> QString;

        #[cxx_name = "setMatViewIndexColumnExpression"]
        #[qinvokable]
        fn set_mat_view_index_column_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            value: &QString,
        );

        #[cxx_name = "matViewIndexColumnOperatorClass"]
        #[qinvokable]
        fn mat_view_index_column_operator_class(
            self: &EditSessionBridge,
            index: i32,
            column: i32,
        ) -> QString;

        #[cxx_name = "setMatViewIndexColumnOperatorClass"]
        #[qinvokable]
        fn set_mat_view_index_column_operator_class(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            value: &QString,
        );

        #[cxx_name = "matViewIndexColumnOperatorClassParameters"]
        #[qinvokable]
        fn mat_view_index_column_operator_class_parameters(
            self: &EditSessionBridge,
            index: i32,
            column: i32,
        ) -> QString;

        #[cxx_name = "setMatViewIndexColumnOperatorClassParameters"]
        #[qinvokable]
        fn set_mat_view_index_column_operator_class_parameters(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            value: &QString,
        );

        #[cxx_name = "matViewIndexColumnSortOrder"]
        #[qinvokable]
        fn mat_view_index_column_sort_order(
            self: &EditSessionBridge,
            index: i32,
            column: i32,
        ) -> QString;

        #[cxx_name = "setMatViewIndexColumnSortOrder"]
        #[qinvokable]
        fn set_mat_view_index_column_sort_order(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            value: &QString,
        );

        #[cxx_name = "matViewIndexColumnNullsOrder"]
        #[qinvokable]
        fn mat_view_index_column_nulls_order(
            self: &EditSessionBridge,
            index: i32,
            column: i32,
        ) -> QString;

        #[cxx_name = "setMatViewIndexColumnNullsOrder"]
        #[qinvokable]
        fn set_mat_view_index_column_nulls_order(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            value: &QString,
        );

        #[cxx_name = "matViewIndexColumnCollation"]
        #[qinvokable]
        fn mat_view_index_column_collation(
            self: &EditSessionBridge,
            index: i32,
            column: i32,
        ) -> QString;

        #[cxx_name = "setMatViewIndexColumnCollation"]
        #[qinvokable]
        fn set_mat_view_index_column_collation(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            column: i32,
            value: &QString,
        );

        #[cxx_name = "matViewIndexIncludeCount"]
        #[qinvokable]
        fn mat_view_index_include_count(self: &EditSessionBridge, index: i32) -> i32;

        #[cxx_name = "matViewIndexInclude"]
        #[qinvokable]
        fn mat_view_index_include(self: &EditSessionBridge, index: i32, include: i32) -> QString;

        #[cxx_name = "setMatViewIndexInclude"]
        #[qinvokable]
        fn set_mat_view_index_include(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            include: i32,
            value: &QString,
        );

        #[cxx_name = "addMatViewIndexInclude"]
        #[qinvokable]
        fn add_mat_view_index_include(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "removeMatViewIndexInclude"]
        #[qinvokable]
        fn remove_mat_view_index_include(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            include: i32,
        );

        #[cxx_name = "matViewIndexNullsNotDistinct"]
        #[qinvokable]
        fn mat_view_index_nulls_not_distinct(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setMatViewIndexNullsNotDistinct"]
        #[qinvokable]
        fn set_mat_view_index_nulls_not_distinct(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: bool,
        );

        #[cxx_name = "matViewIndexPredicate"]
        #[qinvokable]
        fn mat_view_index_predicate(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setMatViewIndexPredicate"]
        #[qinvokable]
        fn set_mat_view_index_predicate(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "enumValue"]
        #[qinvokable]
        fn enum_value(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setEnumValue"]
        #[qinvokable]
        fn set_enum_value(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "addEnumValue"]
        #[qinvokable]
        fn add_enum_value(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeEnumValue"]
        #[qinvokable]
        fn remove_enum_value(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "domainCheckName"]
        #[qinvokable]
        fn domain_check_name(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setDomainCheckName"]
        #[qinvokable]
        fn set_domain_check_name(self: Pin<&mut EditSessionBridge>, index: i32, name: &QString);

        #[cxx_name = "domainCheckExpression"]
        #[qinvokable]
        fn domain_check_expression(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setDomainCheckExpression"]
        #[qinvokable]
        fn set_domain_check_expression(
            self: Pin<&mut EditSessionBridge>,
            index: i32,
            value: &QString,
        );

        #[cxx_name = "domainCheckNotValid"]
        #[qinvokable]
        fn domain_check_not_valid(self: &EditSessionBridge, index: i32) -> bool;

        #[cxx_name = "setDomainCheckNotValid"]
        #[qinvokable]
        fn set_domain_check_not_valid(self: Pin<&mut EditSessionBridge>, index: i32, value: bool);

        #[cxx_name = "addDomainCheck"]
        #[qinvokable]
        fn add_domain_check(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeDomainCheck"]
        #[qinvokable]
        fn remove_domain_check(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "partitionKey"]
        #[qinvokable]
        fn partition_key(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setPartitionKey"]
        #[qinvokable]
        fn set_partition_key(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "addPartitionKey"]
        #[qinvokable]
        fn add_partition_key(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removePartitionKey"]
        #[qinvokable]
        fn remove_partition_key(self: Pin<&mut EditSessionBridge>, index: i32);

        #[cxx_name = "applyPartitionStrategy"]
        #[qinvokable]
        fn apply_partition_strategy(self: Pin<&mut EditSessionBridge>, value: &QString);

        #[cxx_name = "applyIsDefaultPartition"]
        #[qinvokable]
        fn apply_is_default_partition(self: Pin<&mut EditSessionBridge>, value: bool);

        #[cxx_name = "role"]
        #[qinvokable]
        fn role(self: &EditSessionBridge, index: i32) -> QString;

        #[cxx_name = "setRole"]
        #[qinvokable]
        fn set_role(self: Pin<&mut EditSessionBridge>, index: i32, value: &QString);

        #[cxx_name = "addRole"]
        #[qinvokable]
        fn add_role(self: Pin<&mut EditSessionBridge>);

        #[cxx_name = "removeRole"]
        #[qinvokable]
        fn remove_role(self: Pin<&mut EditSessionBridge>, index: i32);

        /// Populate the delete-impact lists from [`analyze`].
        #[cxx_name = "analyzeDelete"]
        #[qinvokable]
        fn analyze_delete(
            self: Pin<&mut EditSessionBridge>,
            kind: &QString,
            schema: &QString,
            name: &QString,
            parent_table: &QString,
        ) -> bool;

        /// Apply the pending delete. Cancel is not calling this.
        #[cxx_name = "confirmDelete"]
        #[qinvokable]
        fn confirm_delete(self: Pin<&mut EditSessionBridge>) -> bool;

        /// Validate → apply synchronously. `true` when a snapshot was
        /// committed. Diagnostics for the rejected fields are then
        /// readable via [`Self::diagnostic_key`].
        #[cxx_name = "confirm"]
        #[qinvokable]
        fn confirm(self: Pin<&mut EditSessionBridge>) -> bool;

        /// Restore the previous committed snapshot into the session and
        /// the workspace tree/tabs/diagram.
        #[cxx_name = "undo"]
        #[qinvokable]
        fn undo(self: Pin<&mut EditSessionBridge>) -> bool;

        /// Restore the next committed snapshot.
        #[cxx_name = "redo"]
        #[qinvokable]
        fn redo(self: Pin<&mut EditSessionBridge>) -> bool;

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

    // Enables `self.qt_thread()` / `CxxQtThread::queue(...)` so
    // `WorkspaceModel::set_model` can rebind this session without a
    // crate-internal type cycle (`specs/model-editing/tasks.md` task 22).
    impl cxx_qt::Threading for EditSessionBridge {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        #[cxx_name = "make_unique"]
        fn edit_session_bridge_new() -> UniquePtr<EditSessionBridge>;
    }
}

use std::pin::Pin;

use cxx_qt::{CxxQtThread, CxxQtType};
use cxx_qt_lib::{QString, QVariant};

use pg_schema_core::editing::{EditOperationService, Severity};

use crate::edit_session_state::{ConfirmResult, EditSessionState};
use crate::workspace_model::qobject::WorkspaceModel;

/// The backing Rust struct for [`qobject::EditSessionBridge`].
pub struct EditSessionBridgeRust {
    confirmed_workspace: Option<crate::confirmed_workspace::ConfirmedWorkspace>,
    state: EditSessionState,
    name: QString,
    comment: QString,
    unlogged: bool,
    sql_body: QString,
    data_type: QString,
    selected_column: QString,
    data_types: qobject::QList_QString,
    column_names: qobject::QList_QString,
    column_count: i32,
    columns_revision: i32,
    diagnostics_revision: i32,
    confirm_succeeded: bool,
    last_snapshot_id: i32,
    last_changed_names: qobject::QList_QString,
    apply_error_key: QString,
    dependent_names: qobject::QList_QString,
    dependent_kinds: qobject::QList_QString,
    external_names: qobject::QList_QString,
    external_kinds: qobject::QList_QString,
    constraint_kind: QString,
    deferrable: bool,
    initially_deferred: bool,
    nulls_not_distinct: bool,
    referenced_table: QString,
    referenced_external: bool,
    on_delete: QString,
    on_update: QString,
    match_type: QString,
    not_valid: bool,
    check_expression: QString,
    no_inherit: bool,
    access_method: QString,
    predicate: QString,
    index_unique: bool,
    constraint_column_count: i32,
    constraint_include_count: i32,
    referenced_column_count: i32,
    on_delete_set_column_count: i32,
    exclusion_element_count: i32,
    index_column_count: i32,
    index_include_count: i32,
    check_option: QString,
    security_barrier: bool,
    security_invoker: bool,
    populated: bool,
    language: QString,
    volatility: QString,
    routine_security: QString,
    returns_set: bool,
    strict: bool,
    parallel_safety: QString,
    leakproof: bool,
    estimated_cost: QString,
    estimated_rows: QString,
    trigger_timing: QString,
    trigger_level: QString,
    trigger_function: QString,
    trigger_function_external: bool,
    when_expression: QString,
    old_transition_table_name: QString,
    new_transition_table_name: QString,
    trigger_enabled: bool,
    is_constraint_trigger: bool,
    constraint_table: QString,
    constraint_table_external: bool,
    event_insert: bool,
    event_update: bool,
    event_delete: bool,
    event_truncate: bool,
    update_of_enabled: bool,
    dependency_count: i32,
    argument_count: i32,
    config_parameter_count: i32,
    trigger_argument_count: i32,
    update_of_column_count: i32,
    mat_view_index_count: i32,
    seq_start: QString,
    seq_increment: QString,
    seq_min: QString,
    seq_max: QString,
    seq_cache: QString,
    seq_cycle: bool,
    owned_by: QString,
    owned_by_external: bool,
    collation: QString,
    not_null: bool,
    default_expression: QString,
    extension_version: QString,
    relocatable: bool,
    install_schema: QString,
    install_schema_external: bool,
    partition_strategy: QString,
    partition_of: QString,
    partition_of_external: bool,
    partition_bound: QString,
    is_default_partition: bool,
    permissive: bool,
    policy_command: QString,
    using_expression: QString,
    with_check_expression: QString,
    enum_value_count: i32,
    domain_check_count: i32,
    partition_key_count: i32,
    role_count: i32,
    editing_locked: bool,
    editor_dismissed: bool,
    target_missing: bool,
    dismiss_notice_key: QString,
    can_undo: bool,
    can_redo: bool,
    workspace_thread: Option<Box<CxxQtThread<WorkspaceModel>>>,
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
            comment: QString::default(),
            unlogged: false,
            sql_body: QString::default(),
            data_type: QString::default(),
            selected_column: QString::default(),
            data_types,
            column_names: qobject::QList_QString::default(),
            column_count: 0,
            columns_revision: 0,
            diagnostics_revision: 0,
            confirm_succeeded: false,
            last_snapshot_id: 0,
            last_changed_names: qobject::QList_QString::default(),
            apply_error_key: QString::default(),
            dependent_names: qobject::QList_QString::default(),
            dependent_kinds: qobject::QList_QString::default(),
            external_names: qobject::QList_QString::default(),
            external_kinds: qobject::QList_QString::default(),
            constraint_kind: QString::from("primaryKey"),
            deferrable: false,
            initially_deferred: false,
            nulls_not_distinct: false,
            referenced_table: QString::default(),
            referenced_external: false,
            on_delete: QString::from("noAction"),
            on_update: QString::from("noAction"),
            match_type: QString::from("simple"),
            not_valid: false,
            check_expression: QString::default(),
            no_inherit: false,
            access_method: QString::from("btree"),
            predicate: QString::default(),
            index_unique: false,
            constraint_column_count: 0,
            constraint_include_count: 0,
            referenced_column_count: 0,
            on_delete_set_column_count: 0,
            exclusion_element_count: 0,
            index_column_count: 0,
            index_include_count: 0,
            check_option: QString::default(),
            security_barrier: false,
            security_invoker: false,
            populated: true,
            language: QString::from("sql"),
            volatility: QString::from("volatile"),
            routine_security: QString::from("invoker"),
            returns_set: false,
            strict: false,
            parallel_safety: QString::from("unsafe"),
            leakproof: false,
            estimated_cost: QString::from("100"),
            estimated_rows: QString::from("0"),
            trigger_timing: QString::from("after"),
            trigger_level: QString::from("row"),
            trigger_function: QString::default(),
            trigger_function_external: false,
            when_expression: QString::default(),
            old_transition_table_name: QString::default(),
            new_transition_table_name: QString::default(),
            trigger_enabled: true,
            is_constraint_trigger: false,
            constraint_table: QString::default(),
            constraint_table_external: false,
            event_insert: true,
            event_update: false,
            event_delete: false,
            event_truncate: false,
            update_of_enabled: false,
            dependency_count: 0,
            argument_count: 0,
            config_parameter_count: 0,
            trigger_argument_count: 0,
            update_of_column_count: 0,
            mat_view_index_count: 0,
            seq_start: QString::from("1"),
            seq_increment: QString::from("1"),
            seq_min: QString::from("1"),
            seq_max: QString::from(i64::MAX.to_string()),
            seq_cache: QString::from("1"),
            seq_cycle: false,
            owned_by: QString::default(),
            owned_by_external: false,
            collation: QString::default(),
            not_null: false,
            default_expression: QString::default(),
            extension_version: QString::from("1.0"),
            relocatable: true,
            install_schema: QString::from("public"),
            install_schema_external: false,
            partition_strategy: QString::default(),
            partition_of: QString::default(),
            partition_of_external: false,
            partition_bound: QString::default(),
            is_default_partition: false,
            permissive: true,
            policy_command: QString::from("all"),
            using_expression: QString::default(),
            with_check_expression: QString::default(),
            enum_value_count: 0,
            domain_check_count: 0,
            partition_key_count: 0,
            role_count: 0,
            editing_locked: false,
            editor_dismissed: false,
            target_missing: false,
            dismiss_notice_key: QString::default(),
            can_undo: false,
            can_redo: false,
            workspace_thread: None,
            confirmed_workspace: None,
        }
    }
}

impl qobject::EditSessionBridge {
    pub fn configure_confirmed_workspace(
        mut self: Pin<&mut Self>,
        workspace: crate::confirmed_workspace::ConfirmedWorkspace,
    ) {
        self.as_mut().rust_mut().confirmed_workspace = Some(workspace);
    }

    pub fn refresh_confirmed_workspace(mut self: Pin<&mut Self>, restore: bool) {
        if restore {
            // `current()` is `None` after
            // `crate::confirmed_workspace::ConfirmedWorkspace::clear` (a
            // closed project): fall back to an empty model rather than
            // leaving this bridge's own live service on the closed
            // project's stale schemas — the `unwrap_or_default` is the
            // whole fix, matching `apply_live_model`'s own doc ("dismisses
            // an open editor whose loaded target is gone").
            let (schemas, extensions) = self
                .confirmed_workspace
                .as_ref()
                .and_then(|workspace| workspace.current())
                .map(|snapshot| (snapshot.schemas, snapshot.extensions))
                .unwrap_or_default();
            self.as_mut()
                .state_mut()
                .apply_live_model(schemas, extensions);
        }
        self.sync_from_state();
    }
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::edit_session_bridge_new()
    }

    /// Hands a live [`EditOperationService`] to this bridge. Plain Rust
    /// — the composition root wires it; QML never constructs a service.
    pub fn bind_service(mut self: Pin<&mut Self>, service: EditOperationService) {
        self.as_mut()
            .state_mut()
            .apply_live_model(service.schemas().to_vec(), service.extensions().to_vec());
        self.as_mut().sync_from_state();
    }

    /// Hands this session a `CxxQtThread` for the workspace so a confirmed
    /// edit can queue [`WorkspaceModel::apply_model`] directly —
    /// [`Self::hand_off_workspace_refresh`]'s own doc has the full account
    /// of when this path actually runs today. Plain Rust — the
    /// composition root wires it.
    ///
    /// [`WorkspaceModel::apply_model`]: crate::workspace_model::qobject::WorkspaceModel::apply_model
    pub fn configure_workspace(mut self: Pin<&mut Self>, thread: CxxQtThread<WorkspaceModel>) {
        self.as_mut().rust_mut().workspace_thread = Some(Box::new(thread));
    }

    /// A confirmed edit reaches the diagram-visible `WorkspaceModel` one of
    /// two ways. The real production composition
    /// (`app::project_wiring::wire_confirmed_workspace`) always calls
    /// [`Self::configure_confirmed_workspace`] before any edit can confirm,
    /// so `self.confirmed_workspace` is always `Some` there and the first
    /// branch — a direct, synchronous `ConfirmedWorkspace::commit_model`
    /// call — always runs; `bootstrap::bootstrap`'s own composition is the
    /// one site that wires it. The second branch (queuing
    /// [`WorkspaceModel::apply_model`] over [`Self::configure_workspace`]'s
    /// own `workspace_thread`) is consequently unreachable in production
    /// today — R4 of `plans/plan-readiness-fixes-code-quality.md`'s
    /// re-verification cycle confirmed this at source and left it in
    /// place rather than deleting it, because
    /// `crates/ui/tests/model_editing_propagation_qml.rs` (a
    /// `specs/model-editing/tasks.md` task 24 acceptance suite proving
    /// criteria 7–9 against the real, shipped QML) still constructs this
    /// bridge through exactly this unwired path; migrating that suite onto
    /// a full `ConfirmedWorkspace` composition was judged out of that
    /// bounded repair task's own scope and reported instead.
    fn hand_off_workspace_refresh(self: Pin<&mut Self>) {
        if let Some(workspace) = &self.confirmed_workspace {
            workspace.commit_model(
                self.state().service().schemas().to_vec(),
                self.state().service().extensions().to_vec(),
                &self.state().changed_diagram_node_ids(),
            );
            return;
        }
        let Some(thread) = self.workspace_thread.clone() else {
            return;
        };
        let ids = self.as_ref().state().changed_diagram_node_ids();
        let schemas = self.as_ref().state().service().schemas().to_vec();
        let extensions = self.as_ref().state().service().extensions().to_vec();
        let _ = thread.queue(move |mut workspace| {
            workspace.as_mut().apply_model(schemas, extensions, &ids);
        });
    }

    /// Restore path: keep an open create draft, dismiss a loaded entity
    /// that disappeared.
    pub fn apply_live_model(
        mut self: Pin<&mut Self>,
        schemas: Vec<pg_schema_core::model::SchemaModel>,
        extensions: Vec<pg_schema_core::model::Extension>,
    ) {
        self.as_mut()
            .state_mut()
            .apply_live_model(schemas, extensions);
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

    pub fn load_create_table(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_table_in(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_table(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_table(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_constraint(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
    ) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_constraint(&schema.to_string(), &table.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_constraint(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
        name: &QString,
    ) -> bool {
        let found = self.as_mut().state_mut().load_constraint(
            &schema.to_string(),
            &table.to_string(),
            &name.to_string(),
        );
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_index(mut self: Pin<&mut Self>, schema: &QString, table: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_index(&schema.to_string(), &table.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_index(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
        name: &QString,
    ) -> bool {
        let found = self.as_mut().state_mut().load_index(
            &schema.to_string(),
            &table.to_string(),
            &name.to_string(),
        );
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_view(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_view(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_view(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_view(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_materialized_view(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_materialized_view(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_materialized_view(
        mut self: Pin<&mut Self>,
        schema: &QString,
        name: &QString,
    ) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_materialized_view(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_function(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_function(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_function(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_function(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_procedure(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_procedure(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_procedure(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_procedure(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_trigger(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
    ) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_trigger(&schema.to_string(), &table.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_trigger(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
        name: &QString,
    ) -> bool {
        let found = self.as_mut().state_mut().load_trigger(
            &schema.to_string(),
            &table.to_string(),
            &name.to_string(),
        );
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_sequence(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_sequence(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_sequence(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_sequence(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_enum(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_enum(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_enum(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_enum(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_domain(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_domain(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_domain(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_domain(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_composite(mut self: Pin<&mut Self>, schema: &QString) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_composite(&schema.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_composite(mut self: Pin<&mut Self>, schema: &QString, name: &QString) -> bool {
        let found = self
            .as_mut()
            .state_mut()
            .load_composite(&schema.to_string(), &name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_extension(mut self: Pin<&mut Self>) {
        self.as_mut().state_mut().load_create_extension();
        self.as_mut().sync_from_state();
    }

    pub fn load_extension(mut self: Pin<&mut Self>, name: &QString) -> bool {
        let found = self.as_mut().state_mut().load_extension(&name.to_string());
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_partition(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
    ) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_partition(&schema.to_string(), &table.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_partition(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
        name: &QString,
    ) -> bool {
        let found = self.as_mut().state_mut().load_partition(
            &schema.to_string(),
            &table.to_string(),
            &name.to_string(),
        );
        self.as_mut().sync_from_state();
        found
    }

    pub fn load_create_rls_policy(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
    ) -> bool {
        let loaded = self
            .as_mut()
            .state_mut()
            .load_create_rls_policy(&schema.to_string(), &table.to_string());
        self.as_mut().sync_from_state();
        loaded
    }

    pub fn load_rls_policy(
        mut self: Pin<&mut Self>,
        schema: &QString,
        table: &QString,
        name: &QString,
    ) -> bool {
        let found = self.as_mut().state_mut().load_rls_policy(
            &schema.to_string(),
            &table.to_string(),
            &name.to_string(),
        );
        self.as_mut().sync_from_state();
        found
    }

    pub fn apply_update_of_enabled(mut self: Pin<&mut Self>, enabled: bool) {
        self.as_mut().flush_scalar_qproperties();
        self.as_mut().state_mut().apply_update_of_enabled(enabled);
        self.as_mut().sync_from_state();
    }

    pub fn apply_constraint_kind(mut self: Pin<&mut Self>, kind: &QString) {
        self.as_mut().flush_scalar_qproperties();
        self.as_mut()
            .state_mut()
            .set_constraint_kind(&kind.to_string());
        self.as_mut().sync_from_state();
    }

    pub fn referenced_column_names(&self) -> qobject::QList_QString {
        qlist_from_strings(&self.state.column_names_for_qualified_table(
            &self.referenced_table().to_string(),
            *self.referenced_external(),
        ))
    }

    pub fn add_column(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_column();
        self.as_mut().sync_from_state();
    }

    pub fn remove_column(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_column(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn column_name(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_name(index)))
            .unwrap_or_default()
    }

    pub fn set_column_name(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_name(index, name.to_string());
        }
    }

    pub fn column_data_type(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_data_type(index)))
            .unwrap_or_default()
    }

    pub fn set_column_data_type(mut self: Pin<&mut Self>, index: i32, data_type: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_data_type(index, data_type.to_string());
        }
    }

    pub fn column_collation(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_collation(index)))
            .unwrap_or_default()
    }

    pub fn set_column_collation(mut self: Pin<&mut Self>, index: i32, collation: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_collation(index, collation.to_string());
        }
    }

    pub fn column_not_null(&self, index: i32) -> bool {
        to_index(index)
            .map(|index| self.state.column_not_null(index))
            .unwrap_or(false)
    }

    pub fn set_column_not_null(mut self: Pin<&mut Self>, index: i32, not_null: bool) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_not_null(index, not_null);
        }
    }

    pub fn column_comment(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_comment(index)))
            .unwrap_or_default()
    }

    pub fn set_column_comment(mut self: Pin<&mut Self>, index: i32, comment: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_comment(index, comment.to_string());
        }
    }

    pub fn column_default_expression(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_default_expression(index)))
            .unwrap_or_default()
    }

    pub fn set_column_default_expression(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_default_expression(index, value.to_string());
        }
    }

    pub fn column_identity_generation(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_identity_generation(index)))
            .unwrap_or_default()
    }

    pub fn set_column_identity_generation(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_generation(index, value.to_string());
        }
    }

    pub fn column_generated_expression(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_generated_expression(index)))
            .unwrap_or_default()
    }

    pub fn set_column_generated_expression(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_generated_expression(index, value.to_string());
        }
    }

    pub fn column_generation_kind(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_generation_kind(index)))
            .unwrap_or_else(|| QString::from("none"))
    }

    pub fn set_column_generation_kind(mut self: Pin<&mut Self>, index: i32, kind: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_generation_kind(index, &kind.to_string());
            self.as_mut().notify_columns();
        }
    }

    pub fn column_identity_sequence_data_type(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_identity_sequence_data_type(index)))
            .unwrap_or_default()
    }

    pub fn set_column_identity_sequence_data_type(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_data_type(index, value.to_string());
        }
    }

    pub fn column_identity_sequence_unlogged(&self, index: i32) -> bool {
        to_index(index)
            .map(|index| self.state.column_identity_sequence_unlogged(index))
            .unwrap_or(false)
    }

    pub fn set_column_identity_sequence_unlogged(
        mut self: Pin<&mut Self>,
        index: i32,
        unlogged: bool,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_unlogged(index, unlogged);
        }
    }

    pub fn column_identity_sequence_start(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_identity_sequence_start(index)))
            .unwrap_or_default()
    }

    pub fn set_column_identity_sequence_start(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_start(index, value.to_string());
        }
    }

    pub fn column_identity_sequence_increment(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_identity_sequence_increment(index)))
            .unwrap_or_default()
    }

    pub fn set_column_identity_sequence_increment(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_increment(index, value.to_string());
        }
    }

    pub fn column_identity_sequence_min(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_identity_sequence_min(index)))
            .unwrap_or_default()
    }

    pub fn set_column_identity_sequence_min(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_min(index, value.to_string());
        }
    }

    pub fn column_identity_sequence_max(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_identity_sequence_max(index)))
            .unwrap_or_default()
    }

    pub fn set_column_identity_sequence_max(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_max(index, value.to_string());
        }
    }

    pub fn column_identity_sequence_cache(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.column_identity_sequence_cache(index)))
            .unwrap_or_default()
    }

    pub fn set_column_identity_sequence_cache(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_cache(index, value.to_string());
        }
    }

    pub fn column_identity_sequence_cycle(&self, index: i32) -> bool {
        to_index(index)
            .map(|index| self.state.column_identity_sequence_cycle(index))
            .unwrap_or(false)
    }

    pub fn set_column_identity_sequence_cycle(mut self: Pin<&mut Self>, index: i32, cycle: bool) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_column_identity_sequence_cycle(index, cycle);
        }
    }

    pub fn constraint_column(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.constraint_column(index)))
            .unwrap_or_default()
    }

    pub fn set_constraint_column(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_constraint_column(index, name.to_string());
        }
    }

    pub fn add_constraint_column(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_constraint_column();
        self.as_mut().sync_from_state();
    }

    pub fn remove_constraint_column(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_constraint_column(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn constraint_include(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.constraint_include(index)))
            .unwrap_or_default()
    }

    pub fn set_constraint_include(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_constraint_include(index, name.to_string());
        }
    }

    pub fn add_constraint_include(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_constraint_include();
        self.as_mut().sync_from_state();
    }

    pub fn remove_constraint_include(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_constraint_include(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn referenced_column(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.referenced_column(index)))
            .unwrap_or_default()
    }

    pub fn set_referenced_column(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_referenced_column(index, name.to_string());
        }
    }

    pub fn add_referenced_column(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_referenced_column();
        self.as_mut().sync_from_state();
    }

    pub fn remove_referenced_column(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_referenced_column(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn on_delete_set_column(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.on_delete_set_column(index)))
            .unwrap_or_default()
    }

    pub fn set_on_delete_set_column(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_on_delete_set_column(index, name.to_string());
        }
    }

    pub fn add_on_delete_set_column(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_on_delete_set_column();
        self.as_mut().sync_from_state();
    }

    pub fn remove_on_delete_set_column(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_on_delete_set_column(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn add_exclusion_element(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_exclusion_element();
        self.as_mut().sync_from_state();
    }

    pub fn remove_exclusion_element(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_exclusion_element(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn add_index_column(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_index_column();
        self.as_mut().sync_from_state();
    }

    pub fn remove_index_column(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_index_column(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn index_include(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_include(index)))
            .unwrap_or_default()
    }

    pub fn set_index_include(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_include(index, name.to_string());
        }
    }

    pub fn add_index_include(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_index_include();
        self.as_mut().sync_from_state();
    }

    pub fn remove_index_include(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_index_include(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn index_column_uses_expression(&self, index: i32) -> bool {
        to_index(index)
            .map(|index| self.state.index_column_uses_expression(index))
            .unwrap_or(false)
    }

    pub fn set_index_column_uses_expression(
        mut self: Pin<&mut Self>,
        index: i32,
        uses_expression: bool,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_uses_expression(index, uses_expression);
            self.as_mut().notify_columns();
        }
    }

    pub fn index_column_name(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_column_name(index)))
            .unwrap_or_default()
    }

    pub fn set_index_column_name(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_name(index, name.to_string());
        }
    }

    pub fn index_column_expression(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_column_expression(index)))
            .unwrap_or_default()
    }

    pub fn set_index_column_expression(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_expression(index, value.to_string());
        }
    }

    pub fn index_column_operator_class(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_column_operator_class(index)))
            .unwrap_or_default()
    }

    pub fn set_index_column_operator_class(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_operator_class(index, value.to_string());
        }
    }

    pub fn index_column_operator_class_parameters(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_column_operator_class_parameters(index)))
            .unwrap_or_default()
    }

    pub fn set_index_column_operator_class_parameters(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_operator_class_parameters(index, value.to_string());
        }
    }

    pub fn index_column_sort_order(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_column_sort_order(index)))
            .unwrap_or_default()
    }

    pub fn set_index_column_sort_order(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_sort_order(index, value.to_string());
        }
    }

    pub fn index_column_nulls_order(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_column_nulls_order(index)))
            .unwrap_or_default()
    }

    pub fn set_index_column_nulls_order(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_nulls_order(index, value.to_string());
        }
    }

    pub fn index_column_collation(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.index_column_collation(index)))
            .unwrap_or_default()
    }

    pub fn set_index_column_collation(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_index_column_collation(index, value.to_string());
        }
    }

    pub fn exclusion_element_uses_expression(&self, index: i32) -> bool {
        to_index(index)
            .map(|index| self.state.exclusion_element_uses_expression(index))
            .unwrap_or(false)
    }

    pub fn set_exclusion_element_uses_expression(
        mut self: Pin<&mut Self>,
        index: i32,
        uses_expression: bool,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_uses_expression(index, uses_expression);
            self.as_mut().notify_columns();
        }
    }

    pub fn exclusion_element_column(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.exclusion_element_column(index)))
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_column(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_column(index, name.to_string());
        }
    }

    pub fn exclusion_element_expression(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.exclusion_element_expression(index)))
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_expression(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_expression(index, value.to_string());
        }
    }

    pub fn exclusion_element_operator_class(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.exclusion_element_operator_class(index)))
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_operator_class(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_operator_class(index, value.to_string());
        }
    }

    pub fn exclusion_element_operator_class_parameters(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| {
                QString::from(
                    self.state
                        .exclusion_element_operator_class_parameters(index),
                )
            })
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_operator_class_parameters(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_operator_class_parameters(index, value.to_string());
        }
    }

    pub fn exclusion_element_sort_order(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.exclusion_element_sort_order(index)))
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_sort_order(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_sort_order(index, value.to_string());
        }
    }

    pub fn exclusion_element_nulls_order(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.exclusion_element_nulls_order(index)))
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_nulls_order(
        mut self: Pin<&mut Self>,
        index: i32,
        value: &QString,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_nulls_order(index, value.to_string());
        }
    }

    pub fn exclusion_element_collation(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.exclusion_element_collation(index)))
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_collation(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_collation(index, value.to_string());
        }
    }

    pub fn exclusion_element_operator(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.exclusion_element_operator(index)))
            .unwrap_or_default()
    }

    pub fn set_exclusion_element_operator(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_exclusion_element_operator(index, value.to_string());
        }
    }

    pub fn dependency_qualified_name(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.dependency_qualified_name(index)))
            .unwrap_or_default()
    }

    pub fn set_dependency_qualified_name(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_dependency_qualified_name(index, value.to_string());
        }
    }

    pub fn dependency_external(&self, index: i32) -> bool {
        to_index(index).is_some_and(|index| self.state.dependency_external(index))
    }

    pub fn set_dependency_external(mut self: Pin<&mut Self>, index: i32, value: bool) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_dependency_external(index, value);
        }
    }

    pub fn add_dependency(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_dependency();
        self.as_mut().sync_from_state();
    }

    pub fn remove_dependency(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_dependency(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn argument_name(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.argument_name(index)))
            .unwrap_or_default()
    }

    pub fn set_argument_name(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_argument_name(index, value.to_string());
        }
    }

    pub fn argument_data_type(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.argument_data_type(index)))
            .unwrap_or_default()
    }

    pub fn set_argument_data_type(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_argument_data_type(index, value.to_string());
        }
    }

    pub fn argument_mode(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.argument_mode(index)))
            .unwrap_or_default()
    }

    pub fn set_argument_mode(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_argument_mode(index, value.to_string());
        }
    }

    pub fn argument_default_expression(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.argument_default_expression(index)))
            .unwrap_or_default()
    }

    pub fn set_argument_default_expression(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_argument_default_expression(index, value.to_string());
        }
    }

    pub fn add_argument(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_argument();
        self.as_mut().sync_from_state();
    }

    pub fn remove_argument(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_argument(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn config_parameter(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.config_parameter(index)))
            .unwrap_or_default()
    }

    pub fn set_config_parameter(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_config_parameter(index, value.to_string());
        }
    }

    pub fn add_config_parameter(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_config_parameter();
        self.as_mut().sync_from_state();
    }

    pub fn remove_config_parameter(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_config_parameter(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn trigger_argument(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.trigger_argument(index)))
            .unwrap_or_default()
    }

    pub fn set_trigger_argument(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_trigger_argument(index, value.to_string());
        }
    }

    pub fn add_trigger_argument(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_trigger_argument();
        self.as_mut().sync_from_state();
    }

    pub fn remove_trigger_argument(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_trigger_argument(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn update_of_column(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.update_of_column(index)))
            .unwrap_or_default()
    }

    pub fn set_update_of_column(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_update_of_column(index, value.to_string());
        }
    }

    pub fn add_update_of_column(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_update_of_column();
        self.as_mut().sync_from_state();
    }

    pub fn remove_update_of_column(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_update_of_column(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn mat_view_index_name(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.mat_view_index_name(index)))
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_name(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_name(index, value.to_string());
        }
    }

    pub fn mat_view_index_unique(&self, index: i32) -> bool {
        to_index(index).is_some_and(|index| self.state.mat_view_index_unique(index))
    }

    pub fn set_mat_view_index_unique(mut self: Pin<&mut Self>, index: i32, value: bool) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_unique(index, value);
        }
    }

    pub fn mat_view_index_method(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.mat_view_index_method(index)))
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_method(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_method(index, value.to_string());
        }
    }

    pub fn add_mat_view_index(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_mat_view_index();
        self.as_mut().sync_from_state();
    }

    pub fn remove_mat_view_index(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_mat_view_index(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn mat_view_index_column_count(&self, index: i32) -> i32 {
        to_index(index)
            .map(|index| count_i32(self.state.mat_view_index_column_count(index)))
            .unwrap_or(0)
    }

    pub fn add_mat_view_index_column(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().add_mat_view_index_column(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn remove_mat_view_index_column(mut self: Pin<&mut Self>, index: i32, column: i32) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut()
                .state_mut()
                .remove_mat_view_index_column(index, column);
            self.as_mut().sync_from_state();
        }
    }

    pub fn mat_view_index_column_uses_expression(&self, index: i32, column: i32) -> bool {
        to_index(index).is_some_and(|index| {
            to_index(column).is_some_and(|column| {
                self.state
                    .mat_view_index_column_uses_expression(index, column)
            })
        })
    }

    pub fn set_mat_view_index_column_uses_expression(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        uses_expression: bool,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_column_uses_expression(index, column, uses_expression);
            self.as_mut().notify_columns();
        }
    }

    pub fn mat_view_index_column_name(&self, index: i32, column: i32) -> QString {
        to_index(index)
            .zip(to_index(column))
            .map(|(index, column)| {
                QString::from(self.state.mat_view_index_column_name(index, column))
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_column_name(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut().state_mut().set_mat_view_index_column_name(
                index,
                column,
                value.to_string(),
            );
        }
    }

    pub fn mat_view_index_column_expression(&self, index: i32, column: i32) -> QString {
        to_index(index)
            .zip(to_index(column))
            .map(|(index, column)| {
                QString::from(self.state.mat_view_index_column_expression(index, column))
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_column_expression(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_column_expression(index, column, value.to_string());
        }
    }

    pub fn mat_view_index_column_operator_class(&self, index: i32, column: i32) -> QString {
        to_index(index)
            .zip(to_index(column))
            .map(|(index, column)| {
                QString::from(
                    self.state
                        .mat_view_index_column_operator_class(index, column),
                )
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_column_operator_class(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_column_operator_class(index, column, value.to_string());
        }
    }

    pub fn mat_view_index_column_operator_class_parameters(
        &self,
        index: i32,
        column: i32,
    ) -> QString {
        to_index(index)
            .zip(to_index(column))
            .map(|(index, column)| {
                QString::from(
                    self.state
                        .mat_view_index_column_operator_class_parameters(index, column),
                )
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_column_operator_class_parameters(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_column_operator_class_parameters(
                    index,
                    column,
                    value.to_string(),
                );
        }
    }

    pub fn mat_view_index_column_sort_order(&self, index: i32, column: i32) -> QString {
        to_index(index)
            .zip(to_index(column))
            .map(|(index, column)| {
                QString::from(self.state.mat_view_index_column_sort_order(index, column))
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_column_sort_order(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_column_sort_order(index, column, value.to_string());
        }
    }

    pub fn mat_view_index_column_nulls_order(&self, index: i32, column: i32) -> QString {
        to_index(index)
            .zip(to_index(column))
            .map(|(index, column)| {
                QString::from(self.state.mat_view_index_column_nulls_order(index, column))
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_column_nulls_order(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_column_nulls_order(index, column, value.to_string());
        }
    }

    pub fn mat_view_index_column_collation(&self, index: i32, column: i32) -> QString {
        to_index(index)
            .zip(to_index(column))
            .map(|(index, column)| {
                QString::from(self.state.mat_view_index_column_collation(index, column))
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_column_collation(
        mut self: Pin<&mut Self>,
        index: i32,
        column: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(column)) = (to_index(index), to_index(column)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_column_collation(index, column, value.to_string());
        }
    }

    pub fn mat_view_index_include_count(&self, index: i32) -> i32 {
        to_index(index)
            .map(|index| count_i32(self.state.mat_view_index_include_count(index)))
            .unwrap_or(0)
    }

    pub fn mat_view_index_include(&self, index: i32, include: i32) -> QString {
        to_index(index)
            .zip(to_index(include))
            .map(|(index, include)| {
                QString::from(self.state.mat_view_index_include(index, include))
            })
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_include(
        mut self: Pin<&mut Self>,
        index: i32,
        include: i32,
        value: &QString,
    ) {
        if let (Some(index), Some(include)) = (to_index(index), to_index(include)) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_include(index, include, value.to_string());
        }
    }

    pub fn add_mat_view_index_include(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().add_mat_view_index_include(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn remove_mat_view_index_include(mut self: Pin<&mut Self>, index: i32, include: i32) {
        if let (Some(index), Some(include)) = (to_index(index), to_index(include)) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut()
                .state_mut()
                .remove_mat_view_index_include(index, include);
            self.as_mut().sync_from_state();
        }
    }

    pub fn mat_view_index_nulls_not_distinct(&self, index: i32) -> bool {
        to_index(index).is_some_and(|index| self.state.mat_view_index_nulls_not_distinct(index))
    }

    pub fn set_mat_view_index_nulls_not_distinct(
        mut self: Pin<&mut Self>,
        index: i32,
        value: bool,
    ) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_nulls_not_distinct(index, value);
        }
    }

    pub fn mat_view_index_predicate(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.mat_view_index_predicate(index)))
            .unwrap_or_default()
    }

    pub fn set_mat_view_index_predicate(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_mat_view_index_predicate(index, value.to_string());
        }
    }

    pub fn enum_value(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.enum_value(index)))
            .unwrap_or_default()
    }

    pub fn set_enum_value(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_enum_value(index, value.to_string());
        }
    }

    pub fn add_enum_value(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_enum_value();
        self.as_mut().sync_from_state();
    }

    pub fn remove_enum_value(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_enum_value(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn domain_check_name(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.domain_check_name(index)))
            .unwrap_or_default()
    }

    pub fn set_domain_check_name(mut self: Pin<&mut Self>, index: i32, name: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_domain_check_name(index, name.to_string());
        }
    }

    pub fn domain_check_expression(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.domain_check_expression(index)))
            .unwrap_or_default()
    }

    pub fn set_domain_check_expression(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_domain_check_expression(index, value.to_string());
        }
    }

    pub fn domain_check_not_valid(&self, index: i32) -> bool {
        to_index(index)
            .map(|index| self.state.domain_check_not_valid(index))
            .unwrap_or(false)
    }

    pub fn set_domain_check_not_valid(mut self: Pin<&mut Self>, index: i32, value: bool) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_domain_check_not_valid(index, value);
        }
    }

    pub fn add_domain_check(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_domain_check();
        self.as_mut().sync_from_state();
    }

    pub fn remove_domain_check(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_domain_check(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn partition_key(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.partition_key(index)))
            .unwrap_or_default()
    }

    pub fn set_partition_key(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut()
                .state_mut()
                .set_partition_key(index, value.to_string());
        }
    }

    pub fn add_partition_key(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_partition_key();
        self.as_mut().sync_from_state();
    }

    pub fn remove_partition_key(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_partition_key(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn apply_partition_strategy(mut self: Pin<&mut Self>, value: &QString) {
        self.as_mut().flush_scalar_qproperties();
        self.as_mut()
            .state_mut()
            .apply_partition_strategy(value.to_string());
        self.as_mut().sync_from_state();
        self.as_mut().notify_columns();
    }

    pub fn apply_is_default_partition(mut self: Pin<&mut Self>, value: bool) {
        self.as_mut().flush_scalar_qproperties();
        self.as_mut().state_mut().apply_is_default_partition(value);
        self.as_mut().sync_from_state();
        self.as_mut().notify_columns();
    }

    pub fn role(&self, index: i32) -> QString {
        to_index(index)
            .map(|index| QString::from(self.state.role(index)))
            .unwrap_or_default()
    }

    pub fn set_role(mut self: Pin<&mut Self>, index: i32, value: &QString) {
        if let Some(index) = to_index(index) {
            self.as_mut().state_mut().set_role(index, value.to_string());
        }
    }

    pub fn add_role(mut self: Pin<&mut Self>) {
        self.as_mut().flush_editor_qproperties();
        self.as_mut().state_mut().add_role();
        self.as_mut().sync_from_state();
    }

    pub fn remove_role(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = to_index(index) {
            self.as_mut().flush_editor_qproperties();
            self.as_mut().state_mut().remove_role(index);
            self.as_mut().sync_from_state();
        }
    }

    pub fn analyze_delete(
        mut self: Pin<&mut Self>,
        kind: &QString,
        schema: &QString,
        name: &QString,
        parent_table: &QString,
    ) -> bool {
        let analyzed = self.as_mut().state_mut().analyze_delete(
            &kind.to_string(),
            &schema.to_string(),
            &name.to_string(),
            &parent_table.to_string(),
        );
        self.as_mut().sync_from_state();
        analyzed
    }

    pub fn confirm_delete(mut self: Pin<&mut Self>) -> bool {
        if let Some(snapshot) = self
            .confirmed_workspace
            .as_ref()
            .and_then(|workspace| workspace.current())
        {
            self.as_mut()
                .state_mut()
                .apply_live_model(snapshot.schemas, snapshot.extensions);
        }
        let locked = *self.as_ref().editing_locked();
        self.as_mut().state_mut().set_editing_locked(locked);
        let result = self.as_mut().state_mut().confirm_delete();
        let committed = result.is_committed();
        match &result {
            ConfirmResult::Committed {
                snapshot_id,
                changed_names,
            } => {
                tracing::info!(
                    snapshot_id,
                    changed = changed_names.len(),
                    "edit session delete confirmed"
                );
            }
            ConfirmResult::Rejected => {
                if self.as_ref().state().apply_error_key().is_none() {
                    tracing::debug!("edit session confirm delete rejected");
                }
            }
            ConfirmResult::Idle => {}
        }
        self.as_mut().sync_from_state();
        if committed {
            self.as_mut().hand_off_workspace_refresh();
        }
        committed
    }

    pub fn confirm(mut self: Pin<&mut Self>) -> bool {
        self.as_mut().flush_editor_qproperties();
        if let Some(snapshot) = self
            .confirmed_workspace
            .as_ref()
            .and_then(|workspace| workspace.current())
        {
            self.as_mut()
                .state_mut()
                .apply_live_model(snapshot.schemas, snapshot.extensions);
        }
        let locked = *self.as_ref().editing_locked();
        self.as_mut().state_mut().set_editing_locked(locked);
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
        if committed {
            self.as_mut().hand_off_workspace_refresh();
        }
        committed
    }

    pub fn undo(mut self: Pin<&mut Self>) -> bool {
        if let Some(workspace) = self.confirmed_workspace.clone() {
            if *self.editing_locked() {
                return false;
            }
            // Fire-and-let-the-observer-propagate — mirrors `confirm()`'s
            // own confirmed_workspace branch above (`hand_off_workspace_refresh`
            // calls `workspace.commit_model(...)` and returns with no
            // explicit local refresh). `workspace.undo()` already drives
            // `ConfirmedWorkspace::restore`'s own observer
            // (`crates/app/src/project_wiring.rs`'s `state.observe(...)`),
            // which queues exactly one `refresh_confirmed_workspace` call
            // back onto this bridge's own Qt thread. Calling it again here,
            // synchronously, made one logical undo drive two refreshes —
            // a stage-2 cascade finding on
            // `plans/plan-readiness-fixes-code-quality.md` step 1.
            return workspace.undo();
        }
        let locked = *self.as_ref().editing_locked();
        self.as_mut().state_mut().set_editing_locked(locked);
        let restored = self.as_mut().state_mut().undo();
        self.as_mut().sync_from_state();
        if restored {
            self.as_mut().hand_off_workspace_refresh();
        }
        restored
    }

    pub fn redo(mut self: Pin<&mut Self>) -> bool {
        if let Some(workspace) = self.confirmed_workspace.clone() {
            if *self.editing_locked() {
                return false;
            }
            // See `undo()`'s own comment above — identical reasoning.
            return workspace.redo();
        }
        let locked = *self.as_ref().editing_locked();
        self.as_mut().state_mut().set_editing_locked(locked);
        let restored = self.as_mut().state_mut().redo();
        self.as_mut().sync_from_state();
        if restored {
            self.as_mut().hand_off_workspace_refresh();
        }
        restored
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

    /// Copies live editor qproperties into state so a later
    /// `sync_from_state` cannot restore stale loaded values over
    /// in-progress editor input. Kind is applied last so kind-switch
    /// defaults see the flushed scalars.
    fn flush_editor_qproperties(mut self: Pin<&mut Self>) {
        let constraint_kind = self.constraint_kind().to_string();
        self.as_mut().flush_scalar_qproperties();
        self.as_mut()
            .state_mut()
            .set_constraint_kind(&constraint_kind);
    }

    fn flush_scalar_qproperties(mut self: Pin<&mut Self>) {
        let name = self.name().to_string();
        let comment = self.comment().to_string();
        let unlogged = *self.unlogged();
        let deferrable = *self.deferrable();
        let initially_deferred = *self.initially_deferred();
        let nulls_not_distinct = *self.nulls_not_distinct();
        let referenced_table = self.referenced_table().to_string();
        let referenced_external = *self.referenced_external();
        let on_delete = self.on_delete().to_string();
        let on_update = self.on_update().to_string();
        let match_type = self.match_type().to_string();
        let not_valid = *self.not_valid();
        let check_expression = self.check_expression().to_string();
        let no_inherit = *self.no_inherit();
        let access_method = self.access_method().to_string();
        let predicate = self.predicate().to_string();
        let index_unique = *self.index_unique();
        let check_option = self.check_option().to_string();
        let security_barrier = *self.security_barrier();
        let security_invoker = *self.security_invoker();
        let populated = *self.populated();
        let language = self.language().to_string();
        let volatility = self.volatility().to_string();
        let routine_security = self.routine_security().to_string();
        let returns_set = *self.returns_set();
        let strict = *self.strict();
        let parallel_safety = self.parallel_safety().to_string();
        let leakproof = *self.leakproof();
        let estimated_cost = self.estimated_cost().to_string();
        let estimated_rows = self.estimated_rows().to_string();
        let trigger_timing = self.trigger_timing().to_string();
        let trigger_level = self.trigger_level().to_string();
        let trigger_function = self.trigger_function().to_string();
        let trigger_function_external = *self.trigger_function_external();
        let when_expression = self.when_expression().to_string();
        let old_transition_table_name = self.old_transition_table_name().to_string();
        let new_transition_table_name = self.new_transition_table_name().to_string();
        let trigger_enabled = *self.trigger_enabled();
        let is_constraint_trigger = *self.is_constraint_trigger();
        let constraint_table = self.constraint_table().to_string();
        let constraint_table_external = *self.constraint_table_external();
        let event_insert = *self.event_insert();
        let event_update = *self.event_update();
        let event_delete = *self.event_delete();
        let event_truncate = *self.event_truncate();
        let sql_body = self.sql_body().to_string();
        let data_type = self.data_type().to_string();
        let selected_column = self.selected_column().to_string();
        let seq_start = self.seq_start().to_string();
        let seq_increment = self.seq_increment().to_string();
        let seq_min = self.seq_min().to_string();
        let seq_max = self.seq_max().to_string();
        let seq_cache = self.seq_cache().to_string();
        let seq_cycle = *self.seq_cycle();
        let owned_by = self.owned_by().to_string();
        let owned_by_external = *self.owned_by_external();
        let collation = self.collation().to_string();
        let not_null = *self.not_null();
        let default_expression = self.default_expression().to_string();
        let extension_version = self.extension_version().to_string();
        let relocatable = *self.relocatable();
        let install_schema = self.install_schema().to_string();
        let install_schema_external = *self.install_schema_external();
        let partition_strategy = self.partition_strategy().to_string();
        let partition_of = self.partition_of().to_string();
        let partition_of_external = *self.partition_of_external();
        let partition_bound = self.partition_bound().to_string();
        let is_default_partition = *self.is_default_partition();
        let permissive = *self.permissive();
        let policy_command = self.policy_command().to_string();
        let using_expression = self.using_expression().to_string();
        let with_check_expression = self.with_check_expression().to_string();
        self.as_mut().state_mut().set_name(name);
        self.as_mut().state_mut().set_comment(comment);
        self.as_mut().state_mut().set_unlogged(unlogged);
        self.as_mut().state_mut().set_deferrable(deferrable);
        self.as_mut()
            .state_mut()
            .set_initially_deferred(initially_deferred);
        self.as_mut()
            .state_mut()
            .set_nulls_not_distinct(nulls_not_distinct);
        self.as_mut()
            .state_mut()
            .set_referenced_table(referenced_table);
        self.as_mut()
            .state_mut()
            .set_referenced_external(referenced_external);
        self.as_mut().state_mut().set_on_delete(on_delete);
        self.as_mut().state_mut().set_on_update(on_update);
        self.as_mut().state_mut().set_match_type(match_type);
        self.as_mut().state_mut().set_not_valid(not_valid);
        self.as_mut()
            .state_mut()
            .set_check_expression(check_expression);
        self.as_mut().state_mut().set_no_inherit(no_inherit);
        self.as_mut().state_mut().set_access_method(access_method);
        self.as_mut().state_mut().set_predicate(predicate);
        self.as_mut().state_mut().set_index_unique(index_unique);
        self.as_mut().state_mut().set_check_option(check_option);
        self.as_mut()
            .state_mut()
            .set_security_barrier(security_barrier);
        self.as_mut()
            .state_mut()
            .set_security_invoker(security_invoker);
        self.as_mut().state_mut().set_populated(populated);
        self.as_mut().state_mut().set_language(language);
        self.as_mut().state_mut().set_volatility(volatility);
        self.as_mut()
            .state_mut()
            .set_routine_security(routine_security);
        self.as_mut().state_mut().set_returns_set(returns_set);
        self.as_mut().state_mut().set_strict(strict);
        self.as_mut()
            .state_mut()
            .set_parallel_safety(parallel_safety);
        self.as_mut().state_mut().set_leakproof(leakproof);
        self.as_mut().state_mut().set_estimated_cost(estimated_cost);
        self.as_mut().state_mut().set_estimated_rows(estimated_rows);
        self.as_mut().state_mut().set_trigger_timing(trigger_timing);
        self.as_mut().state_mut().set_trigger_level(trigger_level);
        self.as_mut()
            .state_mut()
            .set_trigger_function(trigger_function);
        self.as_mut()
            .state_mut()
            .set_trigger_function_external(trigger_function_external);
        self.as_mut()
            .state_mut()
            .set_when_expression(when_expression);
        self.as_mut()
            .state_mut()
            .set_old_transition_table_name(old_transition_table_name);
        self.as_mut()
            .state_mut()
            .set_new_transition_table_name(new_transition_table_name);
        self.as_mut()
            .state_mut()
            .set_trigger_enabled(trigger_enabled);
        self.as_mut()
            .state_mut()
            .set_is_constraint_trigger(is_constraint_trigger);
        self.as_mut()
            .state_mut()
            .set_constraint_table(constraint_table);
        self.as_mut()
            .state_mut()
            .set_constraint_table_external(constraint_table_external);
        self.as_mut().state_mut().set_event_insert(event_insert);
        self.as_mut().state_mut().set_event_update(event_update);
        self.as_mut().state_mut().set_event_delete(event_delete);
        self.as_mut().state_mut().set_event_truncate(event_truncate);
        self.as_mut().state_mut().set_sql_body(sql_body);
        self.as_mut().state_mut().set_data_type(data_type);
        self.as_mut()
            .state_mut()
            .set_selected_column(selected_column);
        self.as_mut().state_mut().set_seq_start(seq_start);
        self.as_mut().state_mut().set_seq_increment(seq_increment);
        self.as_mut().state_mut().set_seq_min(seq_min);
        self.as_mut().state_mut().set_seq_max(seq_max);
        self.as_mut().state_mut().set_seq_cache(seq_cache);
        self.as_mut().state_mut().set_seq_cycle(seq_cycle);
        self.as_mut().state_mut().set_owned_by(owned_by);
        self.as_mut()
            .state_mut()
            .set_owned_by_external(owned_by_external);
        self.as_mut().state_mut().set_collation(collation);
        self.as_mut().state_mut().set_not_null(not_null);
        self.as_mut()
            .state_mut()
            .set_default_expression(default_expression);
        self.as_mut()
            .state_mut()
            .set_extension_version(extension_version);
        self.as_mut().state_mut().set_relocatable(relocatable);
        self.as_mut().state_mut().set_install_schema(install_schema);
        self.as_mut()
            .state_mut()
            .set_install_schema_external(install_schema_external);
        self.as_mut()
            .state_mut()
            .set_partition_strategy(partition_strategy);
        self.as_mut().state_mut().set_partition_of(partition_of);
        self.as_mut()
            .state_mut()
            .set_partition_of_external(partition_of_external);
        self.as_mut()
            .state_mut()
            .set_partition_bound(partition_bound);
        self.as_mut()
            .state_mut()
            .set_is_default_partition(is_default_partition);
        self.as_mut().state_mut().set_permissive(permissive);
        self.as_mut().state_mut().set_policy_command(policy_command);
        self.as_mut()
            .state_mut()
            .set_using_expression(using_expression);
        self.as_mut()
            .state_mut()
            .set_with_check_expression(with_check_expression);
    }

    fn notify_columns(mut self: Pin<&mut Self>) {
        let column_names = qlist_from_strings(&self.as_ref().state().column_names());
        let column_count = i32::try_from(self.as_ref().state().column_count()).unwrap_or(i32::MAX);
        let columns_revision = self.as_ref().columns_revision().wrapping_add(1);
        self.as_mut().set_column_names(column_names);
        self.as_mut().set_column_count(column_count);
        self.as_mut().set_columns_revision(columns_revision);
    }

    fn sync_from_state(mut self: Pin<&mut Self>) {
        let name = QString::from(self.as_ref().state().name());
        let comment = QString::from(self.as_ref().state().comment());
        let unlogged = self.as_ref().state().unlogged();
        let sql_body = QString::from(self.as_ref().state().sql_body());
        let data_type = QString::from(self.as_ref().state().data_type());
        let selected_column = QString::from(self.as_ref().state().selected_column());
        let data_types = qlist_from_strings(&self.as_ref().state().data_types());
        let column_names = qlist_from_strings(&self.as_ref().state().column_names());
        let column_count = i32::try_from(self.as_ref().state().column_count()).unwrap_or(i32::MAX);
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
        let dependent_names = qlist_from_strings(&self.as_ref().state().delete_dependent_names());
        let dependent_kinds = qlist_from_strings(&self.as_ref().state().delete_dependent_kinds());
        let external_names = qlist_from_strings(&self.as_ref().state().delete_external_names());
        let external_kinds = qlist_from_strings(&self.as_ref().state().delete_external_kinds());
        let constraint_kind = QString::from(self.as_ref().state().constraint_kind());
        let deferrable = self.as_ref().state().deferrable();
        let initially_deferred = self.as_ref().state().initially_deferred();
        let nulls_not_distinct = self.as_ref().state().nulls_not_distinct();
        let referenced_table = QString::from(self.as_ref().state().referenced_table());
        let referenced_external = self.as_ref().state().referenced_external();
        let on_delete = QString::from(self.as_ref().state().on_delete());
        let on_update = QString::from(self.as_ref().state().on_update());
        let match_type = QString::from(self.as_ref().state().match_type());
        let not_valid = self.as_ref().state().not_valid();
        let check_expression = QString::from(self.as_ref().state().check_expression());
        let no_inherit = self.as_ref().state().no_inherit();
        let access_method = QString::from(self.as_ref().state().access_method());
        let predicate = QString::from(self.as_ref().state().predicate());
        let index_unique = self.as_ref().state().index_unique();
        let constraint_column_count = count_i32(self.as_ref().state().constraint_column_count());
        let constraint_include_count = count_i32(self.as_ref().state().constraint_include_count());
        let referenced_column_count = count_i32(self.as_ref().state().referenced_column_count());
        let on_delete_set_column_count =
            count_i32(self.as_ref().state().on_delete_set_column_count());
        let exclusion_element_count = count_i32(self.as_ref().state().exclusion_element_count());
        let index_column_count = count_i32(self.as_ref().state().index_column_count());
        let index_include_count = count_i32(self.as_ref().state().index_include_count());
        let check_option = QString::from(self.as_ref().state().check_option());
        let security_barrier = self.as_ref().state().security_barrier();
        let security_invoker = self.as_ref().state().security_invoker();
        let populated = self.as_ref().state().populated();
        let language = QString::from(self.as_ref().state().language());
        let volatility = QString::from(self.as_ref().state().volatility());
        let routine_security = QString::from(self.as_ref().state().routine_security());
        let returns_set = self.as_ref().state().returns_set();
        let strict = self.as_ref().state().strict();
        let parallel_safety = QString::from(self.as_ref().state().parallel_safety());
        let leakproof = self.as_ref().state().leakproof();
        let estimated_cost = QString::from(self.as_ref().state().estimated_cost());
        let estimated_rows = QString::from(self.as_ref().state().estimated_rows());
        let trigger_timing = QString::from(self.as_ref().state().trigger_timing());
        let trigger_level = QString::from(self.as_ref().state().trigger_level());
        let trigger_function = QString::from(self.as_ref().state().trigger_function());
        let trigger_function_external = self.as_ref().state().trigger_function_external();
        let when_expression = QString::from(self.as_ref().state().when_expression());
        let old_transition_table_name =
            QString::from(self.as_ref().state().old_transition_table_name());
        let new_transition_table_name =
            QString::from(self.as_ref().state().new_transition_table_name());
        let trigger_enabled = self.as_ref().state().trigger_enabled();
        let is_constraint_trigger = self.as_ref().state().is_constraint_trigger();
        let constraint_table = QString::from(self.as_ref().state().constraint_table());
        let constraint_table_external = self.as_ref().state().constraint_table_external();
        let event_insert = self.as_ref().state().event_insert();
        let event_update = self.as_ref().state().event_update();
        let event_delete = self.as_ref().state().event_delete();
        let event_truncate = self.as_ref().state().event_truncate();
        let update_of_enabled = self.as_ref().state().update_of_enabled();
        let dependency_count = count_i32(self.as_ref().state().dependency_count());
        let argument_count = count_i32(self.as_ref().state().argument_count());
        let config_parameter_count = count_i32(self.as_ref().state().config_parameter_count());
        let trigger_argument_count = count_i32(self.as_ref().state().trigger_argument_count());
        let update_of_column_count = count_i32(self.as_ref().state().update_of_column_count());
        let mat_view_index_count = count_i32(self.as_ref().state().mat_view_index_count());
        let seq_start = QString::from(self.as_ref().state().seq_start());
        let seq_increment = QString::from(self.as_ref().state().seq_increment());
        let seq_min = QString::from(self.as_ref().state().seq_min());
        let seq_max = QString::from(self.as_ref().state().seq_max());
        let seq_cache = QString::from(self.as_ref().state().seq_cache());
        let seq_cycle = self.as_ref().state().seq_cycle();
        let owned_by = QString::from(self.as_ref().state().owned_by());
        let owned_by_external = self.as_ref().state().owned_by_external();
        let collation = QString::from(self.as_ref().state().collation());
        let not_null = self.as_ref().state().not_null();
        let default_expression = QString::from(self.as_ref().state().default_expression());
        let extension_version = QString::from(self.as_ref().state().extension_version());
        let relocatable = self.as_ref().state().relocatable();
        let install_schema = QString::from(self.as_ref().state().install_schema());
        let install_schema_external = self.as_ref().state().install_schema_external();
        let partition_strategy = QString::from(self.as_ref().state().partition_strategy());
        let partition_of = QString::from(self.as_ref().state().partition_of());
        let partition_of_external = self.as_ref().state().partition_of_external();
        let partition_bound = QString::from(self.as_ref().state().partition_bound());
        let is_default_partition = self.as_ref().state().is_default_partition();
        let permissive = self.as_ref().state().permissive();
        let policy_command = QString::from(self.as_ref().state().policy_command());
        let using_expression = QString::from(self.as_ref().state().using_expression());
        let with_check_expression = QString::from(self.as_ref().state().with_check_expression());
        let enum_value_count = count_i32(self.as_ref().state().enum_value_count());
        let domain_check_count = count_i32(self.as_ref().state().domain_check_count());
        let partition_key_count = count_i32(self.as_ref().state().partition_key_count());
        let role_count = count_i32(self.as_ref().state().role_count());
        let editor_dismissed = self.as_ref().state().editor_dismissed();
        let target_missing = self.as_ref().state().target_missing();
        let dismiss_notice_key =
            QString::from(self.as_ref().state().dismiss_notice_key().unwrap_or(""));
        let locked = *self.as_ref().editing_locked() || self.as_ref().state().editing_locked();
        let can_undo = !locked
            && self.confirmed_workspace.as_ref().map_or_else(
                || self.as_ref().state().service().can_undo(),
                |workspace| workspace.can_undo(),
            );
        let can_redo = !locked
            && self.confirmed_workspace.as_ref().map_or_else(
                || self.as_ref().state().service().can_redo(),
                |workspace| workspace.can_redo(),
            );
        let diagnostics_revision = self.as_ref().diagnostics_revision().wrapping_add(1);
        let columns_revision = self.as_ref().columns_revision().wrapping_add(1);

        self.as_mut().set_name(name);
        self.as_mut().set_comment(comment);
        self.as_mut().set_unlogged(unlogged);
        self.as_mut().set_sql_body(sql_body);
        self.as_mut().set_data_type(data_type);
        self.as_mut().set_selected_column(selected_column);
        self.as_mut().set_data_types(data_types);
        self.as_mut().set_column_names(column_names);
        self.as_mut().set_column_count(column_count);
        self.as_mut().set_last_changed_names(last_changed_names);
        self.as_mut().set_last_snapshot_id(last_snapshot_id);
        self.as_mut().set_confirm_succeeded(confirm_succeeded);
        self.as_mut().set_apply_error_key(apply_error_key);
        self.as_mut().set_dependent_names(dependent_names);
        self.as_mut().set_dependent_kinds(dependent_kinds);
        self.as_mut().set_external_names(external_names);
        self.as_mut().set_external_kinds(external_kinds);
        self.as_mut().set_constraint_kind(constraint_kind);
        self.as_mut().set_deferrable(deferrable);
        self.as_mut().set_initially_deferred(initially_deferred);
        self.as_mut().set_nulls_not_distinct(nulls_not_distinct);
        self.as_mut().set_referenced_table(referenced_table);
        self.as_mut().set_referenced_external(referenced_external);
        self.as_mut().set_on_delete(on_delete);
        self.as_mut().set_on_update(on_update);
        self.as_mut().set_match_type(match_type);
        self.as_mut().set_not_valid(not_valid);
        self.as_mut().set_check_expression(check_expression);
        self.as_mut().set_no_inherit(no_inherit);
        self.as_mut().set_access_method(access_method);
        self.as_mut().set_predicate(predicate);
        self.as_mut().set_index_unique(index_unique);
        self.as_mut()
            .set_constraint_column_count(constraint_column_count);
        self.as_mut()
            .set_constraint_include_count(constraint_include_count);
        self.as_mut()
            .set_referenced_column_count(referenced_column_count);
        self.as_mut()
            .set_on_delete_set_column_count(on_delete_set_column_count);
        self.as_mut()
            .set_exclusion_element_count(exclusion_element_count);
        self.as_mut().set_index_column_count(index_column_count);
        self.as_mut().set_index_include_count(index_include_count);
        self.as_mut().set_check_option(check_option);
        self.as_mut().set_security_barrier(security_barrier);
        self.as_mut().set_security_invoker(security_invoker);
        self.as_mut().set_populated(populated);
        self.as_mut().set_language(language);
        self.as_mut().set_volatility(volatility);
        self.as_mut().set_routine_security(routine_security);
        self.as_mut().set_returns_set(returns_set);
        self.as_mut().set_strict(strict);
        self.as_mut().set_parallel_safety(parallel_safety);
        self.as_mut().set_leakproof(leakproof);
        self.as_mut().set_estimated_cost(estimated_cost);
        self.as_mut().set_estimated_rows(estimated_rows);
        self.as_mut().set_trigger_timing(trigger_timing);
        self.as_mut().set_trigger_level(trigger_level);
        self.as_mut().set_trigger_function(trigger_function);
        self.as_mut()
            .set_trigger_function_external(trigger_function_external);
        self.as_mut().set_when_expression(when_expression);
        self.as_mut()
            .set_old_transition_table_name(old_transition_table_name);
        self.as_mut()
            .set_new_transition_table_name(new_transition_table_name);
        self.as_mut().set_trigger_enabled(trigger_enabled);
        self.as_mut()
            .set_is_constraint_trigger(is_constraint_trigger);
        self.as_mut().set_constraint_table(constraint_table);
        self.as_mut()
            .set_constraint_table_external(constraint_table_external);
        self.as_mut().set_event_insert(event_insert);
        self.as_mut().set_event_update(event_update);
        self.as_mut().set_event_delete(event_delete);
        self.as_mut().set_event_truncate(event_truncate);
        self.as_mut().set_update_of_enabled(update_of_enabled);
        self.as_mut().set_dependency_count(dependency_count);
        self.as_mut().set_argument_count(argument_count);
        self.as_mut()
            .set_config_parameter_count(config_parameter_count);
        self.as_mut()
            .set_trigger_argument_count(trigger_argument_count);
        self.as_mut()
            .set_update_of_column_count(update_of_column_count);
        self.as_mut().set_mat_view_index_count(mat_view_index_count);
        self.as_mut().set_seq_start(seq_start);
        self.as_mut().set_seq_increment(seq_increment);
        self.as_mut().set_seq_min(seq_min);
        self.as_mut().set_seq_max(seq_max);
        self.as_mut().set_seq_cache(seq_cache);
        self.as_mut().set_seq_cycle(seq_cycle);
        self.as_mut().set_owned_by(owned_by);
        self.as_mut().set_owned_by_external(owned_by_external);
        self.as_mut().set_collation(collation);
        self.as_mut().set_not_null(not_null);
        self.as_mut().set_default_expression(default_expression);
        self.as_mut().set_extension_version(extension_version);
        self.as_mut().set_relocatable(relocatable);
        self.as_mut().set_install_schema(install_schema);
        self.as_mut()
            .set_install_schema_external(install_schema_external);
        self.as_mut().set_partition_strategy(partition_strategy);
        self.as_mut().set_partition_of(partition_of);
        self.as_mut()
            .set_partition_of_external(partition_of_external);
        self.as_mut().set_partition_bound(partition_bound);
        self.as_mut().set_is_default_partition(is_default_partition);
        self.as_mut().set_permissive(permissive);
        self.as_mut().set_policy_command(policy_command);
        self.as_mut().set_using_expression(using_expression);
        self.as_mut()
            .set_with_check_expression(with_check_expression);
        self.as_mut().set_enum_value_count(enum_value_count);
        self.as_mut().set_domain_check_count(domain_check_count);
        self.as_mut().set_partition_key_count(partition_key_count);
        self.as_mut().set_role_count(role_count);
        self.as_mut().set_editor_dismissed(editor_dismissed);
        self.as_mut().set_target_missing(target_missing);
        self.as_mut().set_dismiss_notice_key(dismiss_notice_key);
        self.as_mut().set_can_undo(can_undo);
        self.as_mut().set_can_redo(can_redo);
        self.as_mut().set_diagnostics_revision(diagnostics_revision);
        self.as_mut().set_columns_revision(columns_revision);
    }
}

fn to_index(index: i32) -> Option<usize> {
    usize::try_from(index).ok()
}

fn count_i32(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

fn qlist_from_strings(values: &[String]) -> qobject::QList_QString {
    values
        .iter()
        .map(|value| QString::from(value.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::editing::EditOperationService;
    use pg_schema_core::model::{
        AccessMethod, Column, ColumnGenerationRule, ColumnOrExpression, Constraint, ConstraintKind,
        DataType, Deferrability, EntityId, Index, IndexColumn, ObjectName, RowSecurity,
        SchemaModel, SortOrder, Table,
    };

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

    fn schema_with_table(schema_id: &str, schema_name: &str, table: Table) -> SchemaModel {
        SchemaModel::new(
            EntityId::new(schema_id).unwrap(),
            ObjectName::new(schema_name).unwrap(),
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
        )
    }

    fn simple_table() -> Table {
        Table::new(
            EntityId::new("tbl_orders").unwrap(),
            ObjectName::new("orders").unwrap(),
            None,
            false,
            vec![Column::new(
                EntityId::new("col_id").unwrap(),
                ObjectName::new("id").unwrap(),
                DataType::new("integer").unwrap(),
                None,
                true,
                ColumnGenerationRule::None,
                None,
            )],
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
    fn bind_service_dismisses_a_loaded_entity_that_the_new_model_does_not_contain() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_table(&QString::from("sales"), &QString::from("orders"))
        );

        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_hr", "hr")],
            Vec::new(),
        ));

        assert!(*bridge.editor_dismissed());
        assert_eq!(
            bridge.dismiss_notice_key().to_string(),
            "edit-editor-target-missing-message"
        );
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

    #[test]
    fn load_create_table_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().load_create_table(&QString::from("sales")));
        bridge.pin_mut().set_name(QString::from("orders"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
        assert_eq!(*bridge.column_count(), 1);
    }

    #[test]
    fn add_column_after_renaming_keeps_the_typed_table_fields() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().load_create_table(&QString::from("sales")));
        bridge.pin_mut().set_name(QString::from("orders"));
        bridge.pin_mut().set_comment(QString::from("order rows"));
        bridge.pin_mut().set_unlogged(true);
        bridge.pin_mut().add_column();

        assert_eq!(bridge.name().to_string(), "orders");
        assert_eq!(bridge.comment().to_string(), "order rows");
        assert!(*bridge.unlogged());
        assert_eq!(*bridge.column_count(), 2);
        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn set_generation_kind_default_is_readable_with_an_empty_expression() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().load_create_table(&QString::from("sales")));
        bridge
            .pin_mut()
            .set_column_generation_kind(0, &QString::from("default"));

        assert_eq!(bridge.column_generation_kind(0).to_string(), "default");
        assert_eq!(bridge.column_default_expression(0).to_string(), "");
    }

    #[test]
    fn load_table_copies_the_existing_name() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));

        assert!(
            bridge
                .pin_mut()
                .load_table(&QString::from("sales"), &QString::from("orders"))
        );
        assert_eq!(bridge.name().to_string(), "orders");
        assert_eq!(bridge.column_name(0).to_string(), "id");
        assert!(
            !bridge
                .pin_mut()
                .load_table(&QString::from("sales"), &QString::from("missing"))
        );
    }

    #[test]
    fn analyze_delete_then_confirm_delete_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().analyze_delete(
            &QString::from("table"),
            &QString::from("sales"),
            &QString::from("orders"),
            &QString::from(""),
        ));
        assert!(bridge.pin_mut().confirm_delete());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn confirm_delete_of_missing_target_sets_apply_error_key() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().analyze_delete(
            &QString::from("table"),
            &QString::from("sales"),
            &QString::from("orders"),
            &QString::from(""),
        ));
        assert!(!bridge.pin_mut().confirm_delete());
        assert_eq!(
            bridge.apply_error_key().to_string(),
            "error-edit-apply-failed"
        );
    }

    fn table_with_pk_and_index() -> Table {
        Table::new(
            EntityId::new("tbl_orders").unwrap(),
            ObjectName::new("orders").unwrap(),
            None,
            false,
            vec![Column::new(
                EntityId::new("col_id").unwrap(),
                ObjectName::new("id").unwrap(),
                DataType::new("integer").unwrap(),
                None,
                true,
                ColumnGenerationRule::None,
                None,
            )],
            vec![Constraint::new(
                EntityId::new("con_pk").unwrap(),
                ObjectName::new("orders_pk").unwrap(),
                ConstraintKind::PrimaryKey {
                    columns: vec!["id".into()],
                    include: Vec::new(),
                    deferrability: Deferrability::NotDeferrable,
                },
            )],
            vec![Index::new(
                EntityId::new("idx_id").unwrap(),
                ObjectName::new("orders_id_idx").unwrap(),
                false,
                AccessMethod::new("btree").unwrap(),
                vec![IndexColumn::new(
                    ColumnOrExpression::Column("id".into()),
                    None,
                    Some(SortOrder::Asc),
                    None,
                    None,
                )],
                Vec::new(),
                false,
                None,
            )],
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    #[test]
    fn load_create_constraint_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));

        assert!(
            bridge
                .pin_mut()
                .load_create_constraint(&QString::from("sales"), &QString::from("orders"))
        );
        assert_eq!(bridge.name().to_string(), "constraint");
        assert_eq!(bridge.constraint_kind().to_string(), "primaryKey");
        bridge.pin_mut().set_name(QString::from("orders_id_pk"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn load_constraint_copies_the_existing_name() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table(
                "sch_sales",
                "sales",
                table_with_pk_and_index(),
            )],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().load_constraint(
            &QString::from("sales"),
            &QString::from("orders"),
            &QString::from("orders_pk")
        ));
        assert_eq!(bridge.name().to_string(), "orders_pk");
        assert_eq!(bridge.constraint_column(0).to_string(), "id");
        assert!(!bridge.pin_mut().load_constraint(
            &QString::from("sales"),
            &QString::from("orders"),
            &QString::from("missing")
        ));
    }

    #[test]
    fn apply_constraint_kind_foreign_key_refreshes_referenced_column_count() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table(
                "sch_sales",
                "sales",
                table_with_pk_and_index(),
            )],
            Vec::new(),
        ));

        assert!(
            bridge
                .pin_mut()
                .load_create_constraint(&QString::from("sales"), &QString::from("orders"))
        );
        bridge
            .pin_mut()
            .apply_constraint_kind(&QString::from("foreignKey"));
        assert_eq!(bridge.constraint_kind().to_string(), "foreignKey");
        assert_eq!(*bridge.referenced_column_count(), 1);
        bridge.pin_mut().add_referenced_column();
        assert_eq!(*bridge.referenced_column_count(), 2);
    }

    #[test]
    fn load_create_index_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));

        assert!(
            bridge
                .pin_mut()
                .load_create_index(&QString::from("sales"), &QString::from("orders"))
        );
        bridge.pin_mut().set_name(QString::from("orders_id_idx"));
        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn load_index_copies_the_existing_name() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table(
                "sch_sales",
                "sales",
                table_with_pk_and_index(),
            )],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().load_index(
            &QString::from("sales"),
            &QString::from("orders"),
            &QString::from("orders_id_idx")
        ));
        assert_eq!(bridge.name().to_string(), "orders_id_idx");
        assert_eq!(bridge.index_column_name(0).to_string(), "id");
    }

    #[test]
    fn missing_parent_column_confirm_surfaces_on_columns_path() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_constraint(&QString::from("sales"), &QString::from("orders"))
        );
        bridge
            .pin_mut()
            .set_constraint_column(0, &QString::from("missing_col"));

        assert!(!bridge.pin_mut().confirm());
        assert_eq!(
            bridge
                .diagnostic_key(&QString::from("columns[0]"))
                .to_string(),
            "error-edit-missing-parent-column"
        );
    }

    #[test]
    fn constraint_apply_failure_sets_apply_error_key() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_constraint(&QString::from("sales"), &QString::from("orders"))
        );

        assert!(!bridge.pin_mut().confirm());
        assert_eq!(
            bridge.apply_error_key().to_string(),
            "error-edit-apply-failed"
        );
    }

    #[test]
    fn cancel_of_constraint_draft_does_not_call_confirm() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_constraint(&QString::from("sales"), &QString::from("orders"))
        );
        bridge.pin_mut().set_name(QString::from("orders_extra_pk"));

        assert!(!bridge.confirm_succeeded());
        assert_eq!(*bridge.last_snapshot_id(), 0);
    }

    #[test]
    fn load_create_view_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(bridge.pin_mut().load_create_view(&QString::from("sales")));
        assert_eq!(bridge.name().to_string(), "view");
        bridge.pin_mut().set_name(QString::from("v_totals"));
        bridge
            .pin_mut()
            .set_sql_body(QString::from("SELECT 1 AS column_1"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn load_create_materialized_view_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(
            bridge
                .pin_mut()
                .load_create_materialized_view(&QString::from("sales"))
        );
        bridge.pin_mut().set_name(QString::from("mv_totals"));
        bridge
            .pin_mut()
            .set_sql_body(QString::from("SELECT 1 AS column_1"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn load_create_procedure_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(
            bridge
                .pin_mut()
                .load_create_procedure(&QString::from("sales"))
        );
        bridge.pin_mut().set_name(QString::from("archive_orders"));
        bridge.pin_mut().set_sql_body(QString::from("SELECT 1"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn load_create_trigger_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_trigger(&QString::from("sales"), &QString::from("orders"))
        );
        bridge.pin_mut().set_name(QString::from("orders_audit"));
        bridge
            .pin_mut()
            .set_trigger_function(QString::from("sales.fn"));
        bridge.pin_mut().set_trigger_function_external(true);

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn cancel_of_view_draft_does_not_call_confirm() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(bridge.pin_mut().load_create_view(&QString::from("sales")));
        bridge.pin_mut().set_name(QString::from("v_totals"));

        assert!(!bridge.confirm_succeeded());
        assert_eq!(*bridge.last_snapshot_id(), 0);
    }

    #[test]
    fn load_create_function_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));

        assert!(
            bridge
                .pin_mut()
                .load_create_function(&QString::from("sales"))
        );
        bridge.pin_mut().set_name(QString::from("add_one"));
        bridge.pin_mut().set_sql_body(QString::from("SELECT 1"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn load_create_trigger_missing_table_sets_apply_error_key() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_trigger(&QString::from("sales"), &QString::from("orders"))
        );
        bridge
            .pin_mut()
            .set_trigger_function(QString::from("sales.fn"));

        assert!(!bridge.pin_mut().confirm());
        assert_eq!(
            bridge.apply_error_key().to_string(),
            "error-edit-apply-failed"
        );
    }

    #[test]
    fn apply_update_of_enabled_refreshes_update_of_column_count() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_trigger(&QString::from("sales"), &QString::from("orders"))
        );
        assert_eq!(*bridge.update_of_column_count(), 0);

        bridge.pin_mut().apply_update_of_enabled(true);

        assert!(*bridge.update_of_enabled());
        assert_eq!(*bridge.update_of_column_count(), 1);
        assert_eq!(bridge.update_of_column(0).to_string(), "id");
    }

    #[test]
    fn add_column_after_typing_sql_body_keeps_the_body() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(bridge.pin_mut().load_create_view(&QString::from("sales")));
        bridge
            .pin_mut()
            .set_sql_body(QString::from("SELECT 2 AS column_1"));
        bridge.pin_mut().add_column();

        assert_eq!(bridge.sql_body().to_string(), "SELECT 2 AS column_1");
        assert_eq!(*bridge.column_count(), 2);
    }

    #[test]
    fn add_argument_after_typing_return_type_keeps_the_type() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_function(&QString::from("sales"))
        );
        bridge.pin_mut().set_data_type(QString::from("bigint"));
        bridge.pin_mut().add_argument();

        assert_eq!(bridge.data_type().to_string(), "bigint");
        assert_eq!(*bridge.argument_count(), 1);
    }

    #[test]
    fn toggling_mat_view_index_column_expression_bumps_columns_revision() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_materialized_view(&QString::from("sales"))
        );
        bridge.pin_mut().add_mat_view_index();
        let before = *bridge.columns_revision();

        bridge
            .pin_mut()
            .set_mat_view_index_column_uses_expression(0, 0, true);

        assert!(bridge.mat_view_index_column_uses_expression(0, 0));
        assert_ne!(*bridge.columns_revision(), before);
    }

    #[test]
    fn add_enum_value_after_typing_comment_keeps_the_comment() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(bridge.pin_mut().load_create_enum(&QString::from("sales")));
        bridge
            .pin_mut()
            .set_comment(QString::from("order status labels"));
        bridge.pin_mut().add_enum_value();

        assert_eq!(bridge.comment().to_string(), "order status labels");
        assert_eq!(*bridge.enum_value_count(), 2);
    }

    #[test]
    fn add_domain_check_after_typing_comment_keeps_the_comment() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(bridge.pin_mut().load_create_domain(&QString::from("sales")));
        bridge.pin_mut().set_comment(QString::from("email domain"));
        bridge.pin_mut().add_domain_check();

        assert_eq!(bridge.comment().to_string(), "email domain");
        assert_eq!(*bridge.domain_check_count(), 1);
    }

    #[test]
    fn apply_partition_strategy_injects_a_key_and_bumps_revision() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![schema_with_table("sch_sales", "sales", simple_table())],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_partition(&QString::from("sales"), &QString::from("orders"))
        );
        assert_eq!(*bridge.partition_key_count(), 0);
        let before = *bridge.columns_revision();

        bridge
            .pin_mut()
            .apply_partition_strategy(&QString::from("range"));

        assert_eq!(bridge.partition_strategy().to_string(), "range");
        assert_eq!(*bridge.partition_key_count(), 1);
        assert_ne!(*bridge.columns_revision(), before);
    }

    #[test]
    fn load_create_sequence_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        assert!(
            bridge
                .pin_mut()
                .load_create_sequence(&QString::from("sales"))
        );
        bridge.pin_mut().set_name(QString::from("order_seq"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    #[test]
    fn load_create_extension_then_confirm_commits() {
        let mut bridge = qobject::EditSessionBridge::new();
        bridge.pin_mut().bind_service(EditOperationService::new(
            vec![empty_schema("sch_sales", "sales")],
            Vec::new(),
        ));
        bridge.pin_mut().load_create_extension();
        bridge.pin_mut().set_name(QString::from("citext"));
        bridge.pin_mut().set_extension_version(QString::from("1.6"));

        assert!(bridge.pin_mut().confirm());
        assert!(bridge.confirm_succeeded());
    }

    // -- confirmed_workspace-wired undo()/redo(): exactly one refresh, not
    // two (stage-2 cascade finding on
    // `plans/plan-readiness-fixes-code-quality.md` step 1, TASK C item 4).
    // No observer is registered on `workspace` here — unlike production's
    // `crates/app/src/project_wiring.rs`, which always wires one — so a
    // synchronous, redundant local refresh inside `undo()`/`redo()` is the
    // only way this bridge's own retained model could pick up the
    // restored snapshot in this test. Before the fix, `undo()` called
    // `self.refresh_confirmed_workspace(restored)` directly, which
    // synced this bridge's own state regardless of any observer; after
    // the fix, `undo()`/`redo()` fire-and-let-the-observer-propagate,
    // exactly like `confirm()`'s own, already-established
    // confirmed_workspace branch — so with no observer wired, this
    // bridge's own retained model must stay exactly as `bind_service`
    // left it. -----------------------------------------------------------

    #[test]
    fn confirmed_workspace_undo_does_not_synchronously_refresh_this_bridge() {
        use crate::confirmed_workspace::ConfirmedWorkspace;
        use pg_schema_core::layout::LayoutSnapshot;

        let with_table = schema_with_table("sch_sales", "sales", simple_table());
        let without_table = empty_schema("sch_sales", "sales");

        let workspace = ConfirmedWorkspace::default();
        workspace.install(vec![with_table], Vec::new(), LayoutSnapshot::new());
        // A confirmed delete of "orders" — undo() below must bring it
        // back only through the observer, never synchronously.
        workspace.commit_model(vec![without_table.clone()], Vec::new(), &[]);

        let mut bridge = qobject::EditSessionBridge::new();
        bridge
            .pin_mut()
            .bind_service(EditOperationService::new(vec![without_table], Vec::new()));
        bridge.pin_mut().configure_confirmed_workspace(workspace);

        assert!(
            bridge.pin_mut().undo(),
            "the confirmed_workspace's own history has a real step to undo"
        );
        assert!(
            !bridge
                .pin_mut()
                .load_table(&QString::from("sales"), &QString::from("orders")),
            "undo() must not itself, synchronously, re-apply the restored snapshot onto this \
             bridge's own retained model — only the workspace's own registered observer may do \
             that; a stray synchronous refresh here is exactly the double-refresh this test \
             guards against"
        );
    }

    #[test]
    fn confirmed_workspace_redo_does_not_synchronously_refresh_this_bridge() {
        use crate::confirmed_workspace::ConfirmedWorkspace;
        use pg_schema_core::layout::LayoutSnapshot;

        let with_table = schema_with_table("sch_sales", "sales", simple_table());
        let without_table = empty_schema("sch_sales", "sales");

        let workspace = ConfirmedWorkspace::default();
        workspace.install(
            vec![without_table.clone()],
            Vec::new(),
            LayoutSnapshot::new(),
        );
        // A confirmed create of "orders" — redo() below (after undoing
        // it away) must bring it back only through the observer.
        workspace.commit_model(vec![with_table], Vec::new(), &[]);
        assert!(workspace.undo(), "sanity: back at the table-less baseline");

        let mut bridge = qobject::EditSessionBridge::new();
        bridge
            .pin_mut()
            .bind_service(EditOperationService::new(vec![without_table], Vec::new()));
        bridge.pin_mut().configure_confirmed_workspace(workspace);

        assert!(
            bridge.pin_mut().redo(),
            "the confirmed_workspace's own history has a real step to redo"
        );
        assert!(
            !bridge
                .pin_mut()
                .load_table(&QString::from("sales"), &QString::from("orders")),
            "redo() must not itself, synchronously, re-apply the restored snapshot onto this \
             bridge's own retained model — only the workspace's own registered observer may do \
             that"
        );
    }
}
