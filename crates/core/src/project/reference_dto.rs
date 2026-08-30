//! [`ReferenceDto`]: the JSON shape of `crate::model::Reference`
//! (Modeling conventions: References between entities) — `qualifiedName`
//! plus `external`, shared verbatim by every entity that carries a
//! reference field (`Constraint`'s `referencedTable`, `Trigger`'s
//! `function`/`constraintTable`, `Table`'s `partitionOf`, `View`/
//! `MaterializedView`'s `dependencies`, `Sequence`'s `ownedBy`, and the
//! manifest's `installSchema`).
//!
//! [`ReferenceRead`]/[`reference_from_read`] are reader pass 2's own
//! inverse (`specs/project-save-load/tasks.md` task 7): a plain
//! `#[derive(Deserialize)]` counterpart to [`ReferenceDto`] above (an
//! owned `String` rather than `&str`, since a reader owns what it just
//! parsed) plus the one fallible step schema validation alone cannot rule
//! out — `Reference::new`'s own blank-qualified-name check
//! (`crate::model::reference`'s module docs) — kept as a defensive `Result`
//! rather than an `expect`, per `docs/standards/logging-errors.md`'s
//! narrow true-invariant permission: `docs/reference/manifest.schema.json`
//! and `docs/reference/model-file.schema.json` already constrain every
//! `qualifiedName` field to the `nonBlankString` pattern, but trusting
//! that alignment unconditionally would make a future schema/domain drift
//! (the exact "version-skewed schema at runtime" case that standard
//! names) an `expect`-triggered panic instead of a reported error.

use crate::model::{Reference, ReferenceError};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReferenceDto {
    qualified_name: String,
    external: bool,
}

pub(super) fn reference_dto(reference: &Reference) -> ReferenceDto {
    ReferenceDto {
        qualified_name: reference.qualified_name().to_string(),
        external: reference.external(),
    }
}

/// Also derives [`Serialize`] (unlike every other `*Read` type in this
/// module's sibling files, which stay deserialize-only) — `model_file`'s
/// hand-written `ConstraintRead` reader needs to re-serialize a parsed
/// `ConstraintKindRead::ForeignKey` variant to discover exactly which
/// JSON keys it consumed (module docs on `model_file::ConstraintRead`'s
/// own `Deserialize` impl), and `referencedTable` is one of that
/// variant's own fields.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReferenceRead {
    qualified_name: String,
    external: bool,
}

pub(super) fn reference_from_read(read: ReferenceRead) -> Result<Reference, ReferenceError> {
    Reference::new(read.qualified_name, read.external)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_with_stable_key_order_and_the_documented_fields() {
        let dto = reference_dto(&Reference::new("sales.orders", false).unwrap());
        let json = serde_json::to_string(&dto).unwrap();
        assert_eq!(json, r#"{"qualifiedName":"sales.orders","external":false}"#);
    }

    #[test]
    fn carries_the_external_flag_through_unchanged() {
        let dto = reference_dto(&Reference::new("public", true).unwrap());
        assert_eq!(dto.qualified_name, "public");
        assert!(dto.external);
    }

    #[test]
    fn deserializes_back_into_the_same_reference_it_serialized_from() {
        let original = Reference::new("sales.orders", false).unwrap();
        let json = serde_json::to_string(&reference_dto(&original)).unwrap();
        let read: ReferenceRead = serde_json::from_str(&json).unwrap();
        let round_tripped = reference_from_read(read).unwrap();
        assert_eq!(round_tripped, original);
    }

    #[test]
    fn rejects_a_blank_qualified_name_defensively() {
        // Schema validation (pass 1) already rejects a blank
        // `qualifiedName` via the `nonBlankString` pattern, so this should
        // never trigger on genuinely schema-valid input — proven here as
        // the defensive fallback `docs/standards/logging-errors.md`
        // requires rather than an `expect`.
        let read = ReferenceRead {
            qualified_name: String::new(),
            external: false,
        };
        assert_eq!(
            reference_from_read(read),
            Err(ReferenceError::BlankQualifiedName)
        );
    }
}
