//! [`ReferenceDto`]: the JSON shape of `crate::model::Reference`
//! (Modeling conventions: References between entities) — `qualifiedName`
//! plus `external`, shared verbatim by every entity that carries a
//! reference field (`Constraint`'s `referencedTable`, `Trigger`'s
//! `function`/`constraintTable`, `Table`'s `partitionOf`, `View`/
//! `MaterializedView`'s `dependencies`, `Sequence`'s `ownedBy`, and the
//! manifest's `installSchema`).

use crate::model::Reference;
use serde::Serialize;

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
}
