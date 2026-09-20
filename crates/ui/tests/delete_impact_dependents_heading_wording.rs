//! R5 regression (`plans/plan-readiness-fixes-code-quality.md`'s
//! re-verification cycle): `crates/ui/qml/DeleteImpactDialog.qml` renders
//! one blanket heading (`edit-delete-impact-dependents-heading`) above the
//! whole dependents list, with no per-row action distinction. Since step 7
//! of the same plan (F07), a `SequenceDefault` dependent — a column listed
//! only because the sequence default being removed touches it — is kept,
//! its default merely detached; it is never itself removed. A heading that
//! unconditionally says every listed object "will be removed" is therefore
//! false for that row. Fixed by correcting the wording to something true
//! for every row regardless of which specific mutation touches it, in both
//! the English baseline and the pt-BR reference translation (the shipped
//! completeness/reference-translation guarantees
//! `crates/ui/src/i18n/catalog.rs`'s own tests already enforce).
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;

const DEPENDENTS_HEADING_KEY: &str = "edit-delete-impact-dependents-heading";

fn resolved(identifier: &str) -> String {
    let registry = CatalogRegistry::discover(&shipped_catalogs(), None);
    let resolver = Resolver::new();
    resolver.resolve(&registry, identifier, DEPENDENTS_HEADING_KEY, None)
}

#[test]
fn the_dependents_heading_never_unconditionally_claims_every_listed_object_is_removed() {
    let english = resolved("en");
    assert!(
        !english.to_lowercase().contains("will be removed"),
        "a SequenceDefault dependent (a column) is kept, its default merely detached (F07) — \
         a blanket \"will be removed\" claim is false for that row; got: {english:?}"
    );
    assert_ne!(
        english, DEPENDENTS_HEADING_KEY,
        "the key must still resolve to real English text, not fall back to the raw key"
    );
}

#[test]
fn the_pt_br_reference_translation_carries_the_same_corrected_wording() {
    let portuguese = resolved("pt-BR");
    assert!(
        !portuguese.to_lowercase().contains("serão removidos"),
        "the pt-BR reference translation must not still claim every listed object \"serão \
         removidos\" once the English wording no longer does; got: {portuguese:?}"
    );
    assert_ne!(
        portuguese, DEPENDENTS_HEADING_KEY,
        "the key must resolve to real pt-BR text, not fall back to the raw key"
    );
}
