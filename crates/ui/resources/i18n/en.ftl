## English baseline catalog — the required, complete baseline
## (docs/reference/translations.md). Seeded by connection-management i18n
## task 8 (specs/i18n/tasks.md) with exactly `catalog-language-name` plus
## the `error-*` keys crates/ui/src/i18n/error_mapping.rs references
## (`error_mapping::all_message_keys()`), per that task's binding cascade
## obligation (recorded in commits 6bf897b and a0808dd). i18n task 9 grows
## it again with the settings dialog's own keys (the completeness gate
## requires every key a new surface references, per that task's own
## sanctioned exception to the "task 11 completes the baseline" seed
## policy). i18n task 10 grows it again with every key the
## connection-management surfaces (task 10's own migration, `qml/*.qml` and
## `crates/ui/src/{definitions_model,connection_manager}.rs`) reference, per
## the same sanctioned exception. Task 11 still owns growing this into the
## full baseline for every other, not-yet-built surface — do not add a key
## here that nothing references yet.

catalog-language-name = English

## error-* — the error mapper's reserved namespace (docs/reference/
## translations.md): one key per crates/core error variant, plus the
## unmapped-code generic fallback below.

error-empty-name = Connection name must not be empty.
error-empty-host = Host must not be empty.
error-invalid-port = Port must be between 1 and 65535.
error-empty-database = Database name must not be empty.
error-empty-user = User name must not be empty.
error-duplicate-name = A connection definition with this name already exists.
error-definition-not-found = No connection definition exists for this entry.
error-duplicate-id = More than one connection definition claims the same identity.
error-network-unreachable = The server could not be reached.
error-auth-failed = Authentication failed.
error-tls-failed = TLS negotiation or certificate validation failed.
error-unsupported-version = The server's PostgreSQL version is not supported.
error-secret-store-unavailable = No persistent secret store is available.
error-secret-store-access-denied = Secret store access was denied.
error-definitions-load-failed = Failed to load the connection definitions.
error-definitions-save-failed = Failed to save the connection definitions.
error-session-already-connected = A session is already connected for this definition.
error-session-not-connected = No session is connected for this definition.
error-import-connection-lost = The import was aborted: the connection was lost, or a required privilege was revoked mid-import.
error-project-no-working-project = There is no project to save.
error-project-inspect-target = The save target could not be inspected: { $detail }
error-project-unsafe-schema-name = A schema name is not safe to use as a file name: { $detail }
error-project-write-create-dir = The project directory could not be created: { $detail }
error-project-write-temp = A project file could not be written: { $detail }
error-project-write-fsync = A project file could not be flushed to disk: { $detail }
error-project-write-rename = A project file could not be committed: { $detail }
error-project-load-read = The project directory could not be read: { $detail }
error-project-load-validate = A project file failed validation: { $detail }
error-project-load-semantic = The project is internally inconsistent: { $detail }
error-project-recent-update-failed = The recent-projects list could not be updated: { $detail }
error-project-missing-directory = That project directory is missing or is not a directory: { $detail }

## The unmapped-code generic path (spec.md's "Core error mapping"
## exception): renders when a core error code has no dedicated error-*
## entry above. { $code } is interpolated by the caller (see
## error_mapping::generic_error_message_key's own doc).
error-generic = An unexpected error occurred (code: { $code }).

## settings-* — the settings dialog's own namespace (docs/reference/
## translations.md): the dialog is created by i18n task 9
## (specs/i18n/tasks.md); theming later appends its own keys to this same
## namespace for the same dialog shell.

settings-dialog-title = Settings
settings-language-picker-label = Language
settings-language-system-option = System
settings-language-stale-override-notice = Your saved language is no longer available. Using the system language instead.

## app-* — top-level app chrome (docs/reference/translations.md): window
## title and common buttons shared across every feature surface.

app-window-title = pg-schema
app-window-title-dirty = pg-schema *
app-settings-button = Settings

## connection-* — the connection-management surfaces (docs/reference/
## translations.md's "Connection management" namespace suggestion):
## migrated from connection-management's own interim-English literals
## (i18n task 10, specs/i18n/tasks.md) by the QT-QML.md "interim policy"
## exception connection-management (execution position 1) was granted.

connection-keyring-degraded-notice = No persistent secret store is available. Passwords will be held for this session only.
connection-list-new-button = New connection

connection-editor-title-new = New connection
connection-editor-title-edit = Edit connection
connection-editor-name-label = Name
connection-editor-name-hint = Name must not be empty.
connection-editor-host-label = Host
connection-editor-host-hint = Host must not be empty.
connection-editor-port-label = Port
connection-editor-database-label = Database
connection-editor-database-hint = Database must not be empty.
connection-editor-user-label = User
connection-editor-user-hint = User must not be empty.
connection-editor-password-label-new = Password
connection-editor-password-label-edit = Password (leave blank to keep the current one)
connection-editor-tls-label = TLS mode
connection-editor-tls-option-disable = Disable
connection-editor-tls-option-require = Require
connection-editor-tls-option-verify-full = Verify full
connection-editor-add-button = Add
connection-editor-save-button = Save
connection-editor-duplicate-button = Duplicate
connection-editor-delete-button = Delete
connection-editor-test-button = Test connection
connection-editor-cancel-test-button = Cancel test
connection-editor-connect-button = Connect
connection-editor-cancel-connect-button = Cancel connect
connection-editor-disconnect-button = Disconnect
connection-editor-connected-label = Connected.
connection-editor-test-succeeded = Connected successfully — server version { $serverVersion }.
connection-editor-session-already-open = A session for this connection is already open.
connection-editor-session-dropped-notice = The connection was dropped unexpectedly.

connection-password-dialog-title = Password required
connection-password-dialog-message = No stored password was found for this connection. Enter one to continue.
connection-password-dialog-placeholder = Password
connection-password-dialog-save-checkbox = Save this password to the keyring

connection-duplicate-dialog-title = Duplicate connection
connection-duplicate-dialog-placeholder = New connection name

## undo-* — the Edit-menu Undo/Redo component's own namespace (docs/reference/
## translations.md's suggested "Undo/redo" -> `undo` namespace prefix): the
## two catalog labels crates/ui/qml/UndoRedoController.qml's `undoAction`/
## `redoAction` render (specs/undo-history/tasks.md task 6).

undo-menu-undo-label = Undo
undo-menu-redo-label = Redo

## workspace-* — the workspace shell's own namespace (docs/reference/
## translations.md): the main window's menu bar and pre-import empty state
## (specs/reverse-engineering/tasks.md task 20). Only entries for the
## features actually landed at this point in AGENTS.md's execution order
## exist here — see crates/ui/qml/main.qml's own module doc for the
## menu-by-menu reasoning.

workspace-menu-project = Project
workspace-menu-project-open = Open…
workspace-menu-project-recent = Recent projects
workspace-menu-project-recent-empty = No recent projects
workspace-menu-project-save = Save
workspace-menu-project-save-as = Save as…
workspace-menu-project-close = Close project
workspace-menu-project-quit = Quit
workspace-menu-edit = Edit
workspace-menu-database = Database
workspace-menu-database-connections = Connections…
workspace-menu-database-import = Import…

workspace-connections-dialog-title = Connections
workspace-import-dialog-title = Import a database

workspace-empty-state-guidance = No project is open yet. Manage your database connections, import a database to reverse engineer, or open an existing project to get started.
workspace-empty-state-manage-connections-button = Manage connections
workspace-empty-state-import-button = Import a database
workspace-empty-state-open-project-button = Open a project
workspace-empty-state-recent-heading = Recent projects
workspace-empty-state-recent-missing = Missing

project-open-dialog-title = Open project
project-save-as-dialog-title = Save project as
project-save-as-confirm-title = Replace existing files?
project-save-as-confirm-message = The selected directory is not empty. Saving will write project files into it. Continue?
project-close-prompt-title = Unsaved changes
project-close-prompt-message = This project has unsaved changes. Save before closing?
project-error-dialog-title = Project error
project-recent-missing-title = Project not found
project-recent-missing-message = This project directory is missing or has been moved. Remove it from the recent list?
project-recents-recovery-title = Recent projects
project-recents-recovery-message = The recent-projects list could not be read and was reset.

## import-wizard-* — the import wizard's own content namespace
## (specs/reverse-engineering/tasks.md task 21): schema selection,
## progress, cancel, and result, over ImportWizardBridge
## (crates/ui/src/import_wizard.rs). The dialog shell's own title lives
## under workspace-* above (mirrors workspace-connections-dialog-title:
## the dialog is owned by the workspace shell; its internal content is
## this namespace, mirroring how connection-* is ConnectionManager's own
## internal-content namespace).

import-wizard-step-connection-guidance = Pick a database you are currently connected to, then continue.
import-wizard-no-connections = No saved connection is currently connected. Open Connections and connect to one first.
import-wizard-open-connections-button = Open Connections…
import-wizard-next-button = Next
import-wizard-close-button = Close

import-wizard-discovering = Listing schemas…
import-wizard-blocked-message = No schemas are visible with this connection's privileges. The import cannot proceed.
import-wizard-cancel-button = Cancel
import-wizard-start-button = Start import

import-wizard-step-progress-title = Importing…
import-wizard-preparing = Preparing…

import-wizard-succeeded = Import completed: { $schemaCount ->
    [one] 1 schema imported.
   *[other] { $schemaCount } schemas imported.
}
import-wizard-external-notices = { $noticeCount ->
    [one] 1 reference points outside the imported schemas (informational).
   *[other] { $noticeCount } references point outside the imported schemas (informational).
}
import-wizard-warnings = { $warningCount ->
    [one] 1 object was skipped due to a degraded catalog read.
   *[other] { $warningCount } objects were skipped due to a degraded catalog read.
}
import-wizard-cancelled = Import cancelled. No changes were made.
import-wizard-new-import-button = New import

import-wizard-phase-sequences = Sequences
import-wizard-phase-enum-types = Enum types
import-wizard-phase-domain-types = Domain types
import-wizard-phase-composite-types = Composite types
import-wizard-phase-tables = Tables
import-wizard-phase-views = Views
import-wizard-phase-materialized-views = Materialized views
import-wizard-phase-functions = Functions
import-wizard-phase-procedures = Procedures

## workspace-tree-* / workspace-schema-tab-* — the loaded workspace's own
## content namespace (specs/reverse-engineering/tasks.md task 22): the
## schema tabs and single collapsible entity tree, over WorkspaceModel
## (crates/ui/src/workspace_model.rs). The entity tree's group labels mirror
## import-wizard-phase-* wording where the underlying entity kind is the
## same nine-way classification (crate::workspace_model_state's own doc),
## but live under their own namespace since they name a static tree group,
## not a progress phase.

workspace-tree-group-sequences = Sequences
workspace-tree-group-enum-types = Enum types
workspace-tree-group-domain-types = Domain types
workspace-tree-group-composite-types = Composite types
workspace-tree-group-tables = Tables
workspace-tree-group-views = Views
workspace-tree-group-materialized-views = Materialized views
workspace-tree-group-functions = Functions
workspace-tree-group-procedures = Procedures

## diagram-layout-* — DiagramCanvas.qml's own layout-mode toggle, reset
## command, undo control, and confirmation dialog (specs/diagram-layout/
## tasks.md task 22).

diagram-layout-mode-preserve-label = Preserve my layout
diagram-layout-mode-automatic-label = Accept automatic changes
diagram-layout-reset-button = Reset layout
diagram-layout-reset-confirm-title = Reset layout?
diagram-layout-reset-confirm-message = This replaces your current arrangement with a fresh automatic layout. Your manually placed tables will no longer be marked as manually placed. You can undo this afterward.

## edit-field-* / error-edit-* / warning-edit-* — model-editing structured
## editors (specs/model-editing/tasks.md task 17): shared field-component
## labels and the DiagnosticKind mapper keys
## (crates/ui/src/i18n/error_mapping.rs diagnostic_kind_message_key).

edit-field-name-label = Name
edit-field-data-type-label = Data type
edit-field-column-label = Column
edit-field-sql-body-label = SQL body
edit-field-comment-label = Comment
edit-field-unlogged-label = Unlogged
edit-field-collation-label = Collation
edit-field-not-null-label = Not null
edit-field-generation-label = Default / identity / generated
edit-generation-none = None
edit-generation-default = Default expression
edit-generation-identity = Identity
edit-generation-generated = Generated
edit-field-default-expression-label = Default expression
edit-field-identity-generation-label = Identity generation
edit-identity-always = Always
edit-identity-by-default = By default
edit-field-generated-expression-label = Generated expression
edit-field-identity-sequence-heading = Identity sequence
edit-field-identity-sequence-data-type-label = Sequence data type
edit-field-identity-sequence-unlogged-label = Sequence unlogged
edit-field-identity-sequence-start-label = Start value
edit-field-identity-sequence-increment-label = Increment
edit-field-identity-sequence-min-label = Minimum value
edit-field-identity-sequence-max-label = Maximum value
edit-field-identity-sequence-cache-label = Cache size
edit-field-identity-sequence-cycle-label = Cycle
edit-table-editor-title = Table
edit-table-columns-heading = Columns
edit-table-add-column = Add column
edit-table-remove-column = Remove column
edit-editor-confirm = Confirm
edit-editor-cancel = Cancel
edit-delete-impact-title = Delete
edit-delete-impact-dependents-heading = These objects depend on the target and will be affected by this deletion:
edit-delete-impact-external-heading = External references (informational):
edit-delete-impact-external-note = References from objects outside the model are listed only. They do not block deletion.
edit-delete-confirm = Delete
edit-delete-cancel = Cancel
edit-entity-kind-schema = Schema
edit-entity-kind-table = Table
edit-entity-kind-column = Column
edit-entity-kind-constraint = Constraint
edit-entity-kind-index = Index
edit-entity-kind-view = View
edit-entity-kind-materialized-view = Materialized view
edit-entity-kind-function = Function
edit-entity-kind-procedure = Procedure
edit-entity-kind-trigger = Trigger
edit-entity-kind-sequence = Sequence
edit-entity-kind-enum = Enum
edit-entity-kind-domain = Domain
edit-entity-kind-composite = Composite type
edit-entity-kind-extension = Extension
edit-entity-kind-partition = Partition
edit-entity-kind-rls-policy = RLS policy

error-edit-identifier-blank = Name must not be blank.
error-edit-identifier-contains-nul = Name must not contain a NUL byte.
error-edit-identifier-too-long = Identifier is { $len } bytes; PostgreSQL identifiers are at most { $max } bytes.
warning-edit-reserved-word = This name is a PostgreSQL reserved word and will be quoted.
error-edit-duplicate-name = The name { $name } is already used in this namespace.
error-edit-serial-and-generated = Serial type { $dataType } cannot combine with generated or identity.
error-edit-missing-referenced-table = Referenced table { $qualifiedName } is not in the model.
error-edit-missing-referenced-column = Referenced column { $column } is not on { $qualifiedName }.
error-edit-missing-parent-column = Column { $column } is not on the parent table.
error-edit-missing-reference = { $qualifiedName } is not in the model.
error-edit-duplicate-entity-id = The id { $id } is already used by another object in the project.
error-edit-external-reference-resolves = { $qualifiedName } is in the model, so this reference cannot be marked as external.
error-edit-invalid-elsewhere = This change was rejected because it would leave something outside this editor pointing at what changed.
error-edit-duplicate-id-elsewhere = This change was rejected because it would give an object an id that another object in the project already uses.
error-edit-external-resolves-elsewhere = This change was rejected because it would leave a reference marked as external pointing at an object that is part of the project.
error-edit-apply-failed = The edit could not be applied.
error-edit-unsupported-rename = Cannot rename: entity { $entity }, field { $field }, contains a dependent SQL expression or type that cannot be updated safely.

edit-constraint-editor-title = Constraint
edit-index-editor-title = Index
edit-field-constraint-kind-label = Kind
edit-constraint-kind-primary-key = Primary key
edit-constraint-kind-unique = Unique
edit-constraint-kind-foreign-key = Foreign key
edit-constraint-kind-check = Check
edit-constraint-kind-exclusion = Exclusion
edit-constraint-columns-heading = Columns
edit-constraint-include-heading = Include
edit-constraint-add-column = Add column
edit-constraint-remove-column = Remove column
edit-constraint-add-include = Add include column
edit-constraint-remove-include = Remove include column
edit-field-deferrable-label = Deferrable
edit-field-initially-deferred-label = Initially deferred
edit-field-nulls-not-distinct-label = Nulls not distinct
edit-field-referenced-table-label = Referenced table
edit-field-referenced-external-label = External reference
edit-field-referenced-columns-heading = Referenced columns
edit-constraint-add-referenced-column = Add referenced column
edit-constraint-remove-referenced-column = Remove referenced column
edit-field-on-delete-label = On delete
edit-field-on-update-label = On update
edit-referential-no-action = No action
edit-referential-restrict = Restrict
edit-referential-cascade = Cascade
edit-referential-set-null = Set null
edit-referential-set-default = Set default
edit-field-on-delete-set-columns-heading = On-delete set columns
edit-constraint-add-on-delete-set-column = Add set column
edit-constraint-remove-on-delete-set-column = Remove set column
edit-field-match-type-label = Match type
edit-match-simple = Simple
edit-match-full = Full
edit-match-partial = Partial
edit-field-not-valid-label = Not valid
edit-field-check-expression-label = Check expression
edit-field-no-inherit-label = No inherit
edit-field-using-label = Using
edit-field-method-label = Method
edit-exclusion-elements-heading = Elements
edit-constraint-add-element = Add element
edit-constraint-remove-element = Remove element
edit-field-predicate-label = Predicate
edit-field-index-unique-label = Unique
edit-index-columns-heading = Columns
edit-index-add-column = Add column
edit-index-remove-column = Remove column
edit-index-include-heading = Include
edit-index-add-include = Add include column
edit-index-remove-include = Remove include column
edit-field-element-target-label = Target
edit-element-target-column = Column
edit-element-target-expression = Expression
edit-field-expression-label = Expression
edit-field-operator-class-label = Operator class
edit-field-operator-class-parameters-label = Operator class parameters
edit-field-sort-order-label = Sort order
edit-sort-order-default = Default
edit-sort-order-asc = Ascending
edit-sort-order-desc = Descending
edit-field-nulls-order-label = Nulls order
edit-nulls-order-default = Default
edit-nulls-order-first = First
edit-nulls-order-last = Last
edit-field-operator-label = Operator
edit-view-editor-title = View
edit-materialized-view-editor-title = Materialized view
edit-function-editor-title = Function
edit-procedure-editor-title = Procedure
edit-trigger-editor-title = Trigger
edit-view-columns-heading = Columns
edit-view-add-column = Add column
edit-view-remove-column = Remove column
edit-field-check-option-label = Check option
edit-check-option-none = None
edit-check-option-cascaded = Cascaded
edit-check-option-local = Local
edit-field-security-barrier-label = Security barrier
edit-field-security-invoker-label = Security invoker
edit-field-populated-label = Populated
edit-view-dependencies-heading = Dependencies
edit-view-add-dependency = Add dependency
edit-view-remove-dependency = Remove dependency
edit-field-dependency-label = Dependency
edit-field-dependency-external-label = External reference
edit-matview-indexes-heading = Indexes
edit-matview-add-index = Add index
edit-matview-remove-index = Remove index
edit-function-arguments-heading = Arguments
edit-function-add-argument = Add argument
edit-function-remove-argument = Remove argument
edit-field-argument-mode-label = Mode
edit-argument-mode-in = In
edit-argument-mode-out = Out
edit-argument-mode-inout = In/out
edit-argument-mode-variadic = Variadic
edit-argument-mode-table = Table
edit-field-argument-default-label = Default expression
edit-field-returns-set-label = Returns set
edit-field-language-label = Language
edit-field-volatility-label = Volatility
edit-volatility-immutable = Immutable
edit-volatility-stable = Stable
edit-volatility-volatile = Volatile
edit-field-routine-security-label = Security
edit-routine-security-invoker = Invoker
edit-routine-security-definer = Definer
edit-field-strict-label = Strict
edit-field-parallel-safety-label = Parallel safety
edit-parallel-safe = Safe
edit-parallel-restricted = Restricted
edit-parallel-unsafe = Unsafe
edit-field-leakproof-label = Leakproof
edit-field-estimated-cost-label = Estimated cost
edit-field-estimated-rows-label = Estimated rows
edit-function-config-heading = Configuration parameters
edit-function-add-config = Add parameter
edit-function-remove-config = Remove parameter
edit-field-config-parameter-label = Parameter
edit-field-trigger-timing-label = Timing
edit-trigger-timing-before = Before
edit-trigger-timing-after = After
edit-trigger-timing-instead-of = Instead of
edit-field-trigger-events-heading = Events
edit-trigger-event-insert = Insert
edit-trigger-event-update = Update
edit-trigger-event-delete = Delete
edit-trigger-event-truncate = Truncate
edit-field-trigger-level-label = Level
edit-trigger-level-row = Row
edit-trigger-level-statement = Statement
edit-field-trigger-function-label = Function
edit-field-trigger-function-external-label = External function
edit-trigger-arguments-heading = Arguments
edit-trigger-add-argument = Add argument
edit-trigger-remove-argument = Remove argument
edit-field-update-of-label = Update of columns
edit-trigger-update-of-columns-heading = Update-of columns
edit-trigger-add-update-of-column = Add column
edit-trigger-remove-update-of-column = Remove column
edit-field-when-expression-label = When expression
edit-field-old-transition-label = Old transition table
edit-field-new-transition-label = New transition table
edit-field-trigger-enabled-label = Enabled
edit-field-constraint-trigger-label = Constraint trigger
edit-field-constraint-table-label = Constraint table
edit-field-constraint-table-external-label = External constraint table
edit-schema-editor-title = Schema
edit-sequence-editor-title = Sequence
edit-enum-editor-title = Enum
edit-domain-editor-title = Domain
edit-composite-editor-title = Composite type
edit-extension-editor-title = Extension
edit-partition-editor-title = Partition
edit-rls-policy-editor-title = RLS policy
edit-enum-values-heading = Values
edit-enum-add-value = Add value
edit-enum-remove-value = Remove value
edit-field-enum-value-label = Label
edit-field-owned-by-label = Owned by
edit-field-owned-by-external-label = External owner
edit-domain-checks-heading = Check constraints
edit-domain-add-check = Add check
edit-domain-remove-check = Remove check
edit-composite-attributes-heading = Attributes
edit-composite-add-attribute = Add attribute
edit-composite-remove-attribute = Remove attribute
edit-field-extension-version-label = Version
edit-field-relocatable-label = Relocatable
edit-field-install-schema-label = Install schema
edit-field-install-schema-external-label = External install schema
edit-field-partition-strategy-label = Partition strategy
edit-partition-strategy-none = None
edit-partition-strategy-range = Range
edit-partition-strategy-list = List
edit-partition-strategy-hash = Hash
edit-partition-keys-heading = Partition keys
edit-partition-add-key = Add key
edit-partition-remove-key = Remove key
edit-field-partition-key-label = Key
edit-field-partition-of-label = Partition of
edit-field-partition-of-external-label = External parent table
edit-field-partition-bound-label = Partition bound
edit-field-default-partition-label = Default partition
edit-field-permissive-label = Permissive
edit-field-policy-command-label = Command
edit-policy-command-all = All
edit-policy-command-select = Select
edit-policy-command-insert = Insert
edit-policy-command-update = Update
edit-policy-command-delete = Delete
edit-rls-roles-heading = Roles
edit-rls-add-role = Add role
edit-rls-remove-role = Remove role
edit-field-role-label = Role
edit-field-using-expression-label = USING expression
edit-field-with-check-expression-label = WITH CHECK expression

## edit-context-* / edit-need-schema-* — model-editing entry points
## (specs/model-editing/tasks.md task 22): entity-tree and diagram
## context menus, and the no-schema prompt before a create flow.

edit-context-edit = Edit
edit-context-delete = Delete
edit-context-create-schema = Create schema
edit-context-create-table = Create table
edit-context-create-view = Create view
edit-context-create-materialized-view = Create materialized view
edit-context-create-function = Create function
edit-context-create-procedure = Create procedure
edit-context-create-sequence = Create sequence
edit-context-create-enum = Create enum
edit-context-create-domain = Create domain
edit-context-create-composite = Create composite type
edit-context-create-extension = Create extension
edit-context-create-column = Create column
edit-context-create-constraint = Create constraint
edit-context-create-index = Create index
edit-context-create-trigger = Create trigger
edit-context-create-partition = Create partition
edit-context-create-rls-policy = Create RLS policy
edit-context-edit-constraint = Edit constraint
edit-context-delete-constraint = Delete constraint
edit-context-edit-index = Edit index
edit-context-delete-index = Delete index
edit-context-edit-trigger = Edit trigger
edit-context-delete-trigger = Delete trigger
edit-context-edit-partition = Edit partition
edit-context-delete-partition = Delete partition
edit-context-edit-rls-policy = Edit RLS policy
edit-context-delete-rls-policy = Delete RLS policy
edit-context-edit-extension = Edit extension
edit-context-delete-extension = Delete extension
edit-need-schema-title = Create a schema first
edit-need-schema-message = This model has no schema. Create a schema before adding other objects.
edit-need-schema-confirm = Create schema
edit-locked-import = Editing is locked while an import is running.
edit-editor-target-missing-title = Entity no longer exists
edit-editor-target-missing-message = The entity being edited is no longer in the model. Unconfirmed changes were discarded.
