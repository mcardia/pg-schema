## English baseline catalog — the required, complete baseline
## (docs/reference/translations.md). Seeded by connection-management i18n
## task 8 (specs/i18n/tasks.md) with exactly `catalog-language-name` plus
## the `error-*` keys crates/ui/src/i18n/error_mapping.rs references
## (`error_mapping::all_message_keys()`), per that task's binding cascade
## obligation (recorded in commits 6bf897b and a0808dd). i18n task 9 grows
## it again with the settings dialog's own keys (the completeness gate
## requires every key a new surface references, per that task's own
## sanctioned exception to the "task 11 completes the baseline" seed
## policy). Task 11 still owns growing this into the full baseline for
## every other surface — do not add a key here that nothing references yet.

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

app-settings-button = Settings
