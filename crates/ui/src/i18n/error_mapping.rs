//! The error-code → message-key mapper (task 8 of `specs/i18n/tasks.md`):
//! turns each of `crates/core`'s typed, `thiserror`-derived error enums
//! into a stable `error-*` message key — plan.md's UI-side error mapper,
//! "turns each code into a message key," covered by the same completeness
//! gate the rest of this crate's i18n keys are (spec.md's "Core error
//! mapping" FR: "The domain core emits typed error codes with parameters,
//! never user-visible text; the UI maps each code to a message key. The
//! completeness gate covers these keys too.").
//!
//! ## What is mapped
//!
//! Every `thiserror`-derived error enum `crates/core` defines as of
//! reverse-engineering task 21 (verified by inspection: `grep -rn
//! "thiserror::Error" crates/core/src`) — seven enums, nineteen variants,
//! nineteen `error-*` keys, one per variant:
//!
//! - [`ConnectionDefinitionError`]: `EmptyName`, `EmptyHost`, `InvalidPort`,
//!   `EmptyDatabase`, `EmptyUser`
//! - [`DefinitionsError`]: `DuplicateName`, `NotFound`, `DuplicateId`
//! - [`ConnectionFailure`]: `NetworkUnreachable`, `AuthFailed`, `TlsFailed`,
//!   `UnsupportedVersion`
//! - [`SecretStoreError`]: `Unavailable`, `AccessDenied`
//! - [`DefinitionStoreError`]: `LoadFailed`, `SaveFailed`
//! - [`SessionRegistryError`]: `AlreadyConnected`, `NotConnected`
//! - [`IntrospectionFailure`] (`specs/reverse-engineering/tasks.md` task
//!   21): `ConnectionLost` — the one whole-operation failure
//!   `Introspector::discover_schemas`/`extract`/`ImportOrchestrator::import`
//!   can report; `crates/adapter-pg/src/introspection.rs`'s own "Degraded
//!   paths" module doc records that a privilege revocation surfaces through
//!   this exact same variant, "the same disposition as connection loss" —
//!   so `error-import-connection-lost`'s own catalog text below covers both
//!   of spec.md's mid-import abort exceptions at once, honestly, rather
//!   than implying a distinction this port cannot actually draw.
//!
//! `pg_schema_core::credentials::CredentialOutcome` is deliberately **not**
//! mapped here: it is not itself a `thiserror` error type — a plain outcome
//! enum whose only failure case, `Degraded(SecretStoreError)`, already
//! wraps [`SecretStoreError`], already covered above; mapping it separately
//! would duplicate the same two keys under a different name.
//!
//! Each per-type function below (`connection_definition_message_key`, ...)
//! is an exhaustive `match` with no wildcard arm: the compiler, not a
//! human, is what actually enforces "an error type without a mapped key is
//! a defect" (`docs/standards/logging-errors.md`) — adding a new variant to
//! any of the seven enums above breaks this crate's build until a key is
//! added for it here.
//!
//! ## The unmapped-code generic path
//!
//! spec.md's own exception: "An unmapped error code renders a generic
//! error message with the code visible, reported as a defect" —
//! `docs/reference/translations.md` restates it as following "the same
//! defect-severity path as missing-everywhere." Because every real,
//! existing core error variant above is exhaustively matched (no wildcard
//! arm can ever silently swallow one), there is no live call site today
//! that can actually produce a genuinely unmapped *typed* error — this
//! task's own scope line is explicit that the mapper "covers the real,
//! existing typed errors, not hypothetical ones," so no speculative
//! seventh error enum is introduced here just to manufacture one.
//!
//! [`generic_error_message_key`] is the exception's boundary function
//! instead: a defensive fallback for a *string* error code some
//! not-yet-written call site might hold (forwarded from a core type this
//! mapper has not yet been extended to cover) that this module simply has
//! no entry for. It always returns [`GENERIC_ERROR_KEY`] and reports the
//! given code at defect severity — directly unit-tested below by calling
//! it with an arbitrary probe string, which exercises the fallback path
//! honestly without inventing a new domain error type to do it.
//! `GENERIC_ERROR_KEY`'s own catalog entry (`resources/i18n/en.ftl`)
//! carries a `{ $code }` placeholder; interpolating the actual code into it
//! at render time is the caller's job (most likely task 10) — this task
//! only fixes the key and the defect report, not a rendering call site (no
//! `Resolver`/bridge wiring lands in this task, per its own scope line).
//!
//! ## Gate coverage: enumeration, not a literal call site
//!
//! Every function below *returns* a key through a variable — the shape
//! `crates/ui/tests/i18n_completeness_gate.rs`'s own module doc names
//! explicitly as invisible to its two literal-scanning extractors
//! (`rust_referenced_keys`/`qml_referenced_keys` only ever see a key
//! sitting directly in a `resolve(...)`/`tr(...)` call's argument
//! position). Routing every mapped key through a direct
//! `Resolver::resolve("error-...")` call site was rejected: nothing calls
//! the resolver from this mapper today (no `CatalogRegistry`/`Resolver`
//! instance to call it against — this module stays pure and
//! dependency-free, per this task's own "pure and unit-testable" scope
//! line), and threading dummy registry/resolver instances through this
//! module for the sole purpose of tricking a scanner would be needless
//! complexity for no behavioral gain (KISS/YAGNI).
//!
//! Instead, [`all_message_keys`] is the gate's own documented option (a):
//! an exhaustive enumeration — every function above's full output set,
//! plus [`GENERIC_ERROR_KEY`] — that the gate test imports directly and
//! folds into its own `referenced` set alongside its two scanners' output.
//! The per-type `match` blocks above are what the compiler actually
//! enforces against a forgotten variant; the small sample arrays this
//! function iterates to drive those matches (one representative value per
//! variant, e.g. `ConnectionDefinitionError::InvalidPort(0)`) are not
//! independently compiler-checked against each enum's variant count —
//! forgetting to add a new variant's sample here would not itself fail to
//! compile. This residual risk is accepted and documented rather than
//! solved with an enum-iteration crate (e.g. `strum`): seven enums, nineteen
//! variants total, all payload-irrelevant to key selection, is well within
//! what a same-function, colocated array and its own pinned unit test
//! (`all_message_keys_enumerates_every_mapped_key_plus_the_generic_fallback`)
//! keeps honest by inspection — the same standard of care this crate's own
//! completeness gate already applies to its own, larger documented scanner
//! gaps.

use pg_schema_core::connection::{
    ConnectionDefinitionError, ConnectionFailure, ConnectionName, DefinitionId, DefinitionsError,
};
use pg_schema_core::editing::{CommitError, DiagnosticKind};
use pg_schema_core::ports::{DefinitionStoreError, SecretStoreError};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use pg_schema_core::session::SessionRegistryError;

use crate::project_ops::PROJECT_ERROR_KEYS;

/// The `error-` namespace's fallback key (`docs/reference/translations.md`):
/// renders when [`generic_error_message_key`] is given a code this mapper
/// has no dedicated entry for. Its catalog body (`resources/i18n/en.ftl`)
/// carries a `{ $code }` placeholder — interpolating the real code into it
/// is the caller's job, not this module's (see the module documentation's
/// "unmapped-code generic path" section).
pub const GENERIC_ERROR_KEY: &str = "error-generic";

/// Maps every [`ConnectionDefinitionError`] variant to its `error-*` key.
/// Exhaustive: adding a variant to that enum without adding an arm here is
/// a compile error (`docs/standards/logging-errors.md`: "an error type
/// without a mapped key is a defect caught by the i18n completeness
/// gate").
pub fn connection_definition_message_key(error: &ConnectionDefinitionError) -> &'static str {
    match error {
        ConnectionDefinitionError::EmptyName => "error-empty-name",
        ConnectionDefinitionError::EmptyHost => "error-empty-host",
        ConnectionDefinitionError::InvalidPort(_) => "error-invalid-port",
        ConnectionDefinitionError::EmptyDatabase => "error-empty-database",
        ConnectionDefinitionError::EmptyUser => "error-empty-user",
    }
}

/// Maps every [`DefinitionsError`] variant to its `error-*` key. Exhaustive
/// — see [`connection_definition_message_key`]'s doc.
pub fn definitions_message_key(error: &DefinitionsError) -> &'static str {
    match error {
        DefinitionsError::DuplicateName(_) => "error-duplicate-name",
        DefinitionsError::NotFound(_) => "error-definition-not-found",
        DefinitionsError::DuplicateId(_) => "error-duplicate-id",
    }
}

/// Maps every [`ConnectionFailure`] variant to its `error-*` key.
/// Exhaustive — see [`connection_definition_message_key`]'s doc.
pub fn connection_failure_message_key(error: &ConnectionFailure) -> &'static str {
    match error {
        ConnectionFailure::NetworkUnreachable => "error-network-unreachable",
        ConnectionFailure::AuthFailed => "error-auth-failed",
        ConnectionFailure::TlsFailed => "error-tls-failed",
        ConnectionFailure::UnsupportedVersion(_) => "error-unsupported-version",
    }
}

/// Maps every [`SecretStoreError`] variant to its `error-*` key. Exhaustive
/// — see [`connection_definition_message_key`]'s doc.
pub fn secret_store_message_key(error: &SecretStoreError) -> &'static str {
    match error {
        SecretStoreError::Unavailable => "error-secret-store-unavailable",
        SecretStoreError::AccessDenied => "error-secret-store-access-denied",
    }
}

/// Maps every [`DefinitionStoreError`] variant to its `error-*` key.
/// Exhaustive — see [`connection_definition_message_key`]'s doc.
pub fn definition_store_message_key(error: &DefinitionStoreError) -> &'static str {
    match error {
        DefinitionStoreError::LoadFailed(_) => "error-definitions-load-failed",
        DefinitionStoreError::SaveFailed(_) => "error-definitions-save-failed",
    }
}

/// Maps every [`SessionRegistryError`] variant to its `error-*` key.
/// Exhaustive — see [`connection_definition_message_key`]'s doc.
pub fn session_registry_message_key(error: &SessionRegistryError) -> &'static str {
    match error {
        SessionRegistryError::AlreadyConnected(_) => "error-session-already-connected",
        SessionRegistryError::NotConnected(_) => "error-session-not-connected",
    }
}

/// Maps every [`IntrospectionFailure`] variant to its `error-*` key.
/// Exhaustive — see [`connection_definition_message_key`]'s doc; see the
/// module documentation's "What is mapped" section for why one key covers
/// both of spec.md's mid-import abort exceptions.
pub fn introspection_failure_message_key(failure: &IntrospectionFailure) -> &'static str {
    match failure {
        IntrospectionFailure::ConnectionLost => "error-import-connection-lost",
    }
}

/// Maps every editing [`DiagnosticKind`] to its catalog key. Exhaustive —
/// see [`connection_definition_message_key`]'s doc. Keys live in
/// `error-edit-*` / `warning-edit-*` so they do not collide with the
/// connection-definition `error-duplicate-name` / `error-empty-name`
/// entries already in this mapper.
pub fn diagnostic_kind_message_key(kind: &DiagnosticKind) -> &'static str {
    match kind {
        DiagnosticKind::UnsupportedRename { .. } => "error-edit-unsupported-rename",
        DiagnosticKind::IdentifierBlank => "error-edit-identifier-blank",
        DiagnosticKind::IdentifierContainsNul => "error-edit-identifier-contains-nul",
        DiagnosticKind::IdentifierTooLong { .. } => "error-edit-identifier-too-long",
        DiagnosticKind::ReservedWord => "warning-edit-reserved-word",
        DiagnosticKind::DuplicateName { .. } => "error-edit-duplicate-name",
        DiagnosticKind::SerialAndGenerated { .. } => "error-edit-serial-and-generated",
        DiagnosticKind::MissingReferencedTable { .. } => "error-edit-missing-referenced-table",
        DiagnosticKind::MissingReferencedColumn { .. } => "error-edit-missing-referenced-column",
        DiagnosticKind::MissingParentColumn { .. } => "error-edit-missing-parent-column",
        DiagnosticKind::MissingReference { .. } => "error-edit-missing-reference",
        DiagnosticKind::DuplicateEntityId { .. } => "error-edit-duplicate-entity-id",
        DiagnosticKind::ExternalReferenceResolves { .. } => {
            "error-edit-external-reference-resolves"
        }
    }
}

/// Maps a non-validation [`CommitError`] to a catalog key. `Invalid`
/// already carries field diagnostics; this is the shared confirm
/// fallback for apply-function failures (`SchemaNotFound`, …).
pub fn commit_error_message_key(error: &CommitError) -> &'static str {
    match error {
        CommitError::Invalid(_) => GENERIC_ERROR_KEY,
        _ => "error-edit-apply-failed",
    }
}

/// The unmapped-code fallback (spec.md's "Core error mapping" exception):
/// reports `code` at defect severity and always returns
/// [`GENERIC_ERROR_KEY`] — see the module documentation's "unmapped-code
/// generic path" section for what this does and does not cover.
pub fn generic_error_message_key(code: &str) -> &'static str {
    tracing::error!(
        code = %code,
        "unmapped core error code; rendering the generic error message with the code visible",
    );
    GENERIC_ERROR_KEY
}

/// One representative instance of every [`ConnectionDefinitionError`]
/// variant — see the module documentation's "Gate coverage" section for
/// what compile-time guarantee this array does, and does not, carry.
fn connection_definition_samples() -> [ConnectionDefinitionError; 5] {
    [
        ConnectionDefinitionError::EmptyName,
        ConnectionDefinitionError::EmptyHost,
        ConnectionDefinitionError::InvalidPort(0),
        ConnectionDefinitionError::EmptyDatabase,
        ConnectionDefinitionError::EmptyUser,
    ]
}

/// One representative instance of every [`DefinitionsError`] variant.
fn definitions_samples() -> [DefinitionsError; 3] {
    let name = ConnectionName::new("sample").expect("non-empty literal");
    let id = DefinitionId::new(0);
    [
        DefinitionsError::DuplicateName(name),
        DefinitionsError::NotFound(id),
        DefinitionsError::DuplicateId(id),
    ]
}

/// One representative instance of every [`ConnectionFailure`] variant.
fn connection_failure_samples() -> [ConnectionFailure; 4] {
    [
        ConnectionFailure::NetworkUnreachable,
        ConnectionFailure::AuthFailed,
        ConnectionFailure::TlsFailed,
        ConnectionFailure::UnsupportedVersion(String::new()),
    ]
}

/// One representative instance of every [`SecretStoreError`] variant.
fn secret_store_samples() -> [SecretStoreError; 2] {
    [
        SecretStoreError::Unavailable,
        SecretStoreError::AccessDenied,
    ]
}

/// One representative instance of every [`DefinitionStoreError`] variant.
fn definition_store_samples() -> [DefinitionStoreError; 2] {
    [
        DefinitionStoreError::LoadFailed(String::new()),
        DefinitionStoreError::SaveFailed(String::new()),
    ]
}

/// One representative instance of every [`SessionRegistryError`] variant.
fn session_registry_samples() -> [SessionRegistryError; 2] {
    let id = DefinitionId::new(0);
    [
        SessionRegistryError::AlreadyConnected(id),
        SessionRegistryError::NotConnected(id),
    ]
}

/// One representative instance of every [`IntrospectionFailure`] variant.
fn introspection_failure_samples() -> [IntrospectionFailure; 1] {
    [IntrospectionFailure::ConnectionLost]
}

fn diagnostic_kind_samples() -> [DiagnosticKind; 13] {
    [
        DiagnosticKind::UnsupportedRename {
            entity: "view_orders".into(),
            field: "definition".into(),
        },
        DiagnosticKind::IdentifierBlank,
        DiagnosticKind::IdentifierContainsNul,
        DiagnosticKind::IdentifierTooLong { len: 0, max: 0 },
        DiagnosticKind::ReservedWord,
        DiagnosticKind::DuplicateName {
            name: String::new(),
        },
        DiagnosticKind::SerialAndGenerated {
            data_type: String::new(),
        },
        DiagnosticKind::MissingReferencedTable {
            qualified_name: String::new(),
        },
        DiagnosticKind::MissingReferencedColumn {
            qualified_name: String::new(),
            column: String::new(),
        },
        DiagnosticKind::MissingParentColumn {
            column: String::new(),
        },
        DiagnosticKind::MissingReference {
            qualified_name: String::new(),
            target_kind: String::new(),
        },
        DiagnosticKind::DuplicateEntityId { id: String::new() },
        DiagnosticKind::ExternalReferenceResolves {
            qualified_name: String::new(),
            target_kind: String::new(),
        },
    ]
}

/// Every message key this mapper can produce: one per real core error
/// variant (18 today), plus [`GENERIC_ERROR_KEY`] — the i18n completeness
/// gate's (`crates/ui/tests/i18n_completeness_gate.rs`) option (a) plug-in
/// point (see the module documentation's "Gate coverage" section). Order
/// is not significant; the gate folds this into a set.
pub fn all_message_keys() -> impl Iterator<Item = &'static str> {
    connection_definition_samples()
        .into_iter()
        .map(|error| connection_definition_message_key(&error))
        .chain(
            definitions_samples()
                .into_iter()
                .map(|error| definitions_message_key(&error)),
        )
        .chain(
            connection_failure_samples()
                .into_iter()
                .map(|error| connection_failure_message_key(&error)),
        )
        .chain(
            secret_store_samples()
                .into_iter()
                .map(|error| secret_store_message_key(&error)),
        )
        .chain(
            definition_store_samples()
                .into_iter()
                .map(|error| definition_store_message_key(&error)),
        )
        .chain(
            session_registry_samples()
                .into_iter()
                .map(|error| session_registry_message_key(&error)),
        )
        .chain(
            introspection_failure_samples()
                .into_iter()
                .map(|error| introspection_failure_message_key(&error)),
        )
        .chain(std::iter::once(GENERIC_ERROR_KEY))
        .chain(PROJECT_ERROR_KEYS.iter().copied())
        .chain(
            diagnostic_kind_samples()
                .into_iter()
                .map(|kind| diagnostic_kind_message_key(&kind)),
        )
        .chain(std::iter::once("error-edit-apply-failed"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use pg_schema_core::connection::{ConnectionName, DefinitionId};
    use pg_schema_core::editing::DiagnosticKind;

    use super::*;

    #[test]
    fn connection_definition_error_variants_each_map_to_their_own_key() {
        assert_eq!(
            connection_definition_message_key(&ConnectionDefinitionError::EmptyName),
            "error-empty-name"
        );
        assert_eq!(
            connection_definition_message_key(&ConnectionDefinitionError::EmptyHost),
            "error-empty-host"
        );
        assert_eq!(
            connection_definition_message_key(&ConnectionDefinitionError::InvalidPort(0)),
            "error-invalid-port"
        );
        assert_eq!(
            connection_definition_message_key(&ConnectionDefinitionError::EmptyDatabase),
            "error-empty-database"
        );
        assert_eq!(
            connection_definition_message_key(&ConnectionDefinitionError::EmptyUser),
            "error-empty-user"
        );
    }

    #[test]
    fn definitions_error_variants_each_map_to_their_own_key() {
        let name = ConnectionName::new("prod").unwrap();
        let id = DefinitionId::new(1);

        assert_eq!(
            definitions_message_key(&DefinitionsError::DuplicateName(name)),
            "error-duplicate-name"
        );
        assert_eq!(
            definitions_message_key(&DefinitionsError::NotFound(id)),
            "error-definition-not-found"
        );
        assert_eq!(
            definitions_message_key(&DefinitionsError::DuplicateId(id)),
            "error-duplicate-id"
        );
    }

    #[test]
    fn connection_failure_variants_each_map_to_their_own_key() {
        assert_eq!(
            connection_failure_message_key(&ConnectionFailure::NetworkUnreachable),
            "error-network-unreachable"
        );
        assert_eq!(
            connection_failure_message_key(&ConnectionFailure::AuthFailed),
            "error-auth-failed"
        );
        assert_eq!(
            connection_failure_message_key(&ConnectionFailure::TlsFailed),
            "error-tls-failed"
        );
        assert_eq!(
            connection_failure_message_key(&ConnectionFailure::UnsupportedVersion(
                "13.4".to_string()
            )),
            "error-unsupported-version"
        );
    }

    #[test]
    fn secret_store_error_variants_each_map_to_their_own_key() {
        assert_eq!(
            secret_store_message_key(&SecretStoreError::Unavailable),
            "error-secret-store-unavailable"
        );
        assert_eq!(
            secret_store_message_key(&SecretStoreError::AccessDenied),
            "error-secret-store-access-denied"
        );
    }

    #[test]
    fn definition_store_error_variants_each_map_to_their_own_key() {
        assert_eq!(
            definition_store_message_key(&DefinitionStoreError::LoadFailed("boom".to_string())),
            "error-definitions-load-failed"
        );
        assert_eq!(
            definition_store_message_key(&DefinitionStoreError::SaveFailed("boom".to_string())),
            "error-definitions-save-failed"
        );
    }

    #[test]
    fn session_registry_error_variants_each_map_to_their_own_key() {
        let id = DefinitionId::new(1);

        assert_eq!(
            session_registry_message_key(&SessionRegistryError::AlreadyConnected(id)),
            "error-session-already-connected"
        );
        assert_eq!(
            session_registry_message_key(&SessionRegistryError::NotConnected(id)),
            "error-session-not-connected"
        );
    }

    #[test]
    fn introspection_failure_variants_each_map_to_their_own_key() {
        assert_eq!(
            introspection_failure_message_key(&IntrospectionFailure::ConnectionLost),
            "error-import-connection-lost"
        );
    }

    #[test]
    fn diagnostic_kind_variants_each_map_to_their_own_key() {
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::IdentifierBlank),
            "error-edit-identifier-blank"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::IdentifierContainsNul),
            "error-edit-identifier-contains-nul"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::IdentifierTooLong { len: 64, max: 63 }),
            "error-edit-identifier-too-long"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::ReservedWord),
            "warning-edit-reserved-word"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::DuplicateName {
                name: String::new()
            }),
            "error-edit-duplicate-name"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::SerialAndGenerated {
                data_type: String::new()
            }),
            "error-edit-serial-and-generated"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::MissingReferencedTable {
                qualified_name: String::new()
            }),
            "error-edit-missing-referenced-table"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::MissingReferencedColumn {
                qualified_name: String::new(),
                column: String::new(),
            }),
            "error-edit-missing-referenced-column"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::MissingParentColumn {
                column: String::new()
            }),
            "error-edit-missing-parent-column"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::MissingReference {
                qualified_name: String::new(),
                target_kind: String::new(),
            }),
            "error-edit-missing-reference"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::DuplicateEntityId { id: String::new() }),
            "error-edit-duplicate-entity-id"
        );
        assert_eq!(
            diagnostic_kind_message_key(&DiagnosticKind::ExternalReferenceResolves {
                qualified_name: String::new(),
                target_kind: String::new(),
            }),
            "error-edit-external-reference-resolves"
        );
    }

    #[test]
    fn commit_error_other_than_invalid_maps_to_apply_failed() {
        let error = CommitError::DeleteNoOp {
            kind: pg_schema_core::editing::EntityKind::Table,
            name: "orders".into(),
        };
        assert_eq!(commit_error_message_key(&error), "error-edit-apply-failed");
    }

    #[test]
    fn an_unmapped_code_renders_the_generic_key() {
        assert_eq!(
            generic_error_message_key("some-future-core-error-not-yet-mapped"),
            GENERIC_ERROR_KEY
        );
        assert_eq!(GENERIC_ERROR_KEY, "error-generic");
    }

    #[test]
    fn all_message_keys_enumerates_every_mapped_key_plus_the_generic_fallback() {
        let keys: BTreeSet<&str> = all_message_keys().collect();
        let expected: BTreeSet<&str> = BTreeSet::from([
            "error-empty-name",
            "error-empty-host",
            "error-invalid-port",
            "error-empty-database",
            "error-empty-user",
            "error-duplicate-name",
            "error-definition-not-found",
            "error-duplicate-id",
            "error-network-unreachable",
            "error-auth-failed",
            "error-tls-failed",
            "error-unsupported-version",
            "error-secret-store-unavailable",
            "error-secret-store-access-denied",
            "error-definitions-load-failed",
            "error-definitions-save-failed",
            "error-session-already-connected",
            "error-session-not-connected",
            "error-import-connection-lost",
            "error-generic",
            "error-project-no-working-project",
            "error-project-inspect-target",
            "error-project-unsafe-schema-name",
            "error-project-write-create-dir",
            "error-project-write-temp",
            "error-project-write-fsync",
            "error-project-write-rename",
            "error-project-load-read",
            "error-project-load-validate",
            "error-project-load-semantic",
            "error-project-recent-update-failed",
            "error-project-missing-directory",
            "error-edit-identifier-blank",
            "error-edit-identifier-contains-nul",
            "error-edit-identifier-too-long",
            "warning-edit-reserved-word",
            "error-edit-duplicate-name",
            "error-edit-serial-and-generated",
            "error-edit-missing-referenced-table",
            "error-edit-missing-referenced-column",
            "error-edit-missing-parent-column",
            "error-edit-missing-reference",
            "error-edit-duplicate-entity-id",
            "error-edit-external-reference-resolves",
            "error-edit-apply-failed",
            "error-edit-unsupported-rename",
        ]);

        assert_eq!(keys, expected);
        assert_eq!(
            keys.len(),
            46,
            "19 mapped core-error keys plus the generic fallback plus 12 project-save-load keys plus 13 editing DiagnosticKind keys plus apply-failed"
        );
    }
}
