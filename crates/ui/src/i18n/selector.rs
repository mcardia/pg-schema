//! The language selector (task 3 of `specs/i18n/tasks.md`): combines the
//! persisted language override with the detected system locale to resolve
//! which registered [`Catalog`](super::catalog::Catalog) becomes active, per
//! plan.md's language selector: "combines the persisted override ('system'
//! or a specific language) with the detected system locale ... and resolves
//! to the closest registered catalog, defaulting to English on no match,
//! stale override, or undetectable locale."
//!
//! ## Locale detection is an input, not a dependency
//!
//! Real system-locale detection (Qt's `QLocale::system`, per plan.md) is
//! wired by the `cxx-qt` bridge (task 6) — this module never calls into Qt
//! and has no `cxx-qt`/`cxx` dependency of its own.
//! [`resolve_active_language`] takes the already-detected locale as a plain
//! `Option<&str>` parameter: `None` is spec.md's "undetectable system
//! locale" exception; `Some(tag)` is whatever BCP 47 tag the real detection
//! seam (task 6, via `QLocale::bcp47Name()` per plan.md and
//! `docs/reference/translations.md`'s "the one `QLocale::system` reports")
//! or a test supplies. This keeps every case in spec.md's "Language
//! selection" functional requirement exercisable by a pure, synchronous
//! unit test, with no Qt, no environment variables, and no process-global
//! state.
//!
//! ## Matching algorithm
//!
//! "Closest available catalog" (plan.md) is deliberately a small, in-house
//! matcher over [`unic_langid::LanguageIdentifier`] (already a direct
//! dependency of this crate — [`super::catalog`] uses it too) rather than a
//! dedicated negotiation crate such as `fluent-langneg` (already present
//! transitively, pulled in by `fluent-bundle`): the contract this module
//! actually needs — try an exact tag match, then fall back to a shared
//! primary-language subtag, ignoring region/script/variants, deterministic
//! on ties — is fully covered by direct [`LanguageIdentifier`] field
//! comparison over [`CatalogRegistry::languages`]'s already-stable sorted
//! order. `fluent-langneg`'s `negotiate_languages` is a six-step RFC 4647
//! engine (exact match, range match, ICU likely-subtags maximization,
//! variant fallback, region-stripped maximization, region-as-range) built
//! for negotiating a *list* of requested locales against a *list* of
//! accepted ones (e.g. HTTP `Accept-Language`) — correct, but its
//! likely-subtags maximization step depends on a bundled mock table (the
//! full ICU CLDR table sits behind its own `cldr` feature) whose exact
//! behavior for an arbitrary tag is not something this task can fully pin
//! down by inspection, and none of that machinery is needed to satisfy
//! plan.md's own, narrower phrase ("closest registered catalog") for a
//! single detected locale against a short, known list of shipped/drop-in
//! catalogs (KISS). Nothing here rules out swapping in a negotiation crate
//! later if the contract grows more elaborate — [`ResolutionReason`] and
//! [`ResolvedLanguage`] are the stable boundary any future implementation
//! change stays behind.

use std::str::FromStr;

use unic_langid::LanguageIdentifier;

use super::catalog::CatalogRegistry;

/// The catalog identifier the terminal English default resolves to —
/// `docs/reference/translations.md`'s required, complete baseline catalog.
/// Exported so a later task (the resolver, task 4) can reuse the same
/// constant instead of repeating the literal `"en"`.
pub const ENGLISH: &str = "en";

/// The persisted language choice this selector combines with the detected
/// system locale (plan.md's language selector). Persisting this value —
/// its file shape, corrupt-value recovery — is task 7's job
/// (`crates/adapter-config`); this module only ever consumes it as a plain
/// input value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanguageOverride {
    /// Follow the detected system locale — the default
    /// (`docs/reference/translations.md`).
    System,
    /// Always use this exact catalog identifier, regardless of the system
    /// locale — spec.md: "a specific language selects it directly."
    ///
    /// Matched against the registry by exact, un-normalized string equality
    /// (unlike the case-insensitive system-locale path below): the value is
    /// machine-authored, round-tripped verbatim from a registered
    /// `CatalogRegistry` identifier by tasks 7/9, never user-typed, so it is
    /// never canonicalized before lookup.
    Specific(String),
}

/// Why [`resolve_active_language`] chose the [`ResolvedLanguage::identifier`]
/// it did — spec.md's and plan.md's distinct resolution outcomes, kept as
/// data so a caller (or a test) never has to re-derive "was this the
/// terminal English default because nothing matched, or because the system
/// locale itself could not be read" from the identifier string alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionReason {
    /// A [`LanguageOverride::Specific`] named a catalog identifier that is
    /// currently registered: used directly, no locale matching involved.
    SpecificOverride,
    /// The system locale's full tag (language, region, script, and
    /// variants) exactly matches a registered catalog identifier.
    ExactMatch,
    /// No exact match, but a registered catalog shares the system locale's
    /// primary language subtag (e.g. system locale `pt-BR` resolved to a
    /// registered `pt` catalog, or vice versa).
    ClosestMatch,
    /// The system locale could not be detected at all (`None`) — spec.md's
    /// "Undetectable system locale" exception: English, staying in system
    /// mode.
    UndetectableLocale,
    /// The system locale was detected but matches no registered catalog,
    /// even loosely — spec.md's plain "no match resolves to English", the
    /// terminal default.
    NoMatch,
}

/// The result of [`resolve_active_language`]: which catalog identifier
/// should become active, why, and — when the override was stale — which
/// identifier it named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLanguage {
    /// The catalog identifier to activate — a key
    /// [`CatalogRegistry::catalog`] can look up in every case except a
    /// genuinely absent English baseline, which
    /// `docs/reference/translations.md` rules out by contract (the shipped
    /// English catalog is required and complete) and is therefore out of
    /// this selector's scope to guard against.
    pub identifier: String,
    /// Which case above produced [`Self::identifier`].
    pub reason: ResolutionReason,
    /// Set when the caller's [`LanguageOverride::Specific`] named a catalog
    /// that is not (or no longer) registered — spec.md's stale-override
    /// exception: "fall back to system behavior with a notice." Carries the
    /// stale identifier itself, for that notice; resolution otherwise
    /// proceeds exactly as [`LanguageOverride::System`] would (including,
    /// per spec.md, still applying the undetectable-locale exception if the
    /// system locale is also unavailable).
    pub stale_override: Option<String>,
}

/// Combines `override_` with `detected_locale` against every catalog
/// currently registered in `registry`, per plan.md's language selector: a
/// [`LanguageOverride::Specific`] naming a live catalog wins outright; a
/// stale one, or [`LanguageOverride::System`], resolves the detected system
/// locale to the closest registered catalog, defaulting to English on no
/// match or an undetectable locale.
///
/// Logs the outcome at DEBUG (`docs/standards/logging-errors.md` names
/// "catalog resolution" itself as a DEBUG-level engine decision) on every
/// call, and additionally at WARN for the two exception paths spec.md
/// singles out — a stale override or an undetectable system locale — which
/// `docs/standards/logging-errors.md` classes as "degraded behavior the app
/// survives": the plain no-match-resolves-to-English case is not one of
/// those exceptions (spec.md states it as the ordinary, expected behavior
/// in the main body of the "Language selection" requirement, not among its
/// exceptions) and so stays at DEBUG only.
pub fn resolve_active_language(
    override_: &LanguageOverride,
    detected_locale: Option<&str>,
    registry: &CatalogRegistry,
) -> ResolvedLanguage {
    let resolved = match override_ {
        LanguageOverride::Specific(identifier) if registry.catalog(identifier).is_some() => {
            ResolvedLanguage {
                identifier: identifier.clone(),
                reason: ResolutionReason::SpecificOverride,
                stale_override: None,
            }
        }
        LanguageOverride::Specific(identifier) => {
            tracing::warn!(
                identifier = %identifier,
                "persisted language override names a catalog that is not \
                 currently registered; falling back to system locale behavior",
            );
            let mut resolved = resolve_by_locale(detected_locale, registry);
            resolved.stale_override = Some(identifier.clone());
            resolved
        }
        LanguageOverride::System => resolve_by_locale(detected_locale, registry),
    };

    tracing::debug!(
        identifier = %resolved.identifier,
        reason = ?resolved.reason,
        stale_override = ?resolved.stale_override,
        "resolved the active language",
    );
    resolved
}

/// Resolves `detected_locale` against `registry`'s catalogs: exact tag
/// match, then shared primary-language subtag, then the terminal English
/// default. Shared by [`resolve_active_language`]'s `System` case and its
/// stale-override fallback — both, per spec.md, behave identically once the
/// override itself is out of the picture.
fn resolve_by_locale(
    detected_locale: Option<&str>,
    registry: &CatalogRegistry,
) -> ResolvedLanguage {
    let Some(locale) = detected_locale else {
        tracing::warn!(
            "system locale is undetectable; defaulting to English while \
             staying in system mode",
        );
        return ResolvedLanguage {
            identifier: ENGLISH.to_string(),
            reason: ResolutionReason::UndetectableLocale,
            stale_override: None,
        };
    };

    let Ok(wanted) = LanguageIdentifier::from_str(locale) else {
        return ResolvedLanguage {
            identifier: ENGLISH.to_string(),
            reason: ResolutionReason::NoMatch,
            stale_override: None,
        };
    };

    if let Some(identifier) = find_registered(registry, |candidate| candidate == wanted) {
        return ResolvedLanguage {
            identifier,
            reason: ResolutionReason::ExactMatch,
            stale_override: None,
        };
    }

    if let Some(identifier) =
        find_registered(registry, |candidate| candidate.language == wanted.language)
    {
        return ResolvedLanguage {
            identifier,
            reason: ResolutionReason::ClosestMatch,
            stale_override: None,
        };
    }

    ResolvedLanguage {
        identifier: ENGLISH.to_string(),
        reason: ResolutionReason::NoMatch,
        stale_override: None,
    }
}

/// The first registered identifier — in [`CatalogRegistry::languages`]'s
/// stable, sorted order, the deliberate and deterministic tie-break when
/// more than one registered catalog would otherwise match equally well
/// (e.g. both `pt-BR` and `pt-PT` for a bare `pt` request) — whose parsed
/// [`LanguageIdentifier`] satisfies `matches`. A registered identifier that
/// does not itself parse as a well-formed BCP 47 tag is skipped, never
/// treated as a match: mirrors [`super::catalog`]'s own tolerance for an odd
/// identifier (it still registers a catalog; it just never participates in
/// locale matching here).
fn find_registered(
    registry: &CatalogRegistry,
    matches: impl Fn(LanguageIdentifier) -> bool,
) -> Option<String> {
    registry
        .languages()
        .find(|candidate| LanguageIdentifier::from_str(candidate).is_ok_and(&matches))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use crate::i18n::catalog::{CatalogRegistry, ShippedCatalogSource};
    use crate::i18n::selector::{
        ENGLISH, LanguageOverride, ResolutionReason, ResolvedLanguage, resolve_active_language,
    };

    const EN: &str = "catalog-language-name = English\n";
    const PT_BR: &str = "catalog-language-name = Português (Brasil)\n";
    const PT: &str = "catalog-language-name = Português\n";
    const EN_GB: &str = "catalog-language-name = English (UK)\n";
    const PT_PT: &str = "catalog-language-name = Português (Portugal)\n";

    fn shipped(identifier: &str, source: &str) -> ShippedCatalogSource {
        ShippedCatalogSource {
            identifier: identifier.to_string(),
            source: source.to_string(),
        }
    }

    fn registry(sources: &[(&str, &str)]) -> CatalogRegistry {
        let sources: Vec<_> = sources
            .iter()
            .map(|(identifier, source)| shipped(identifier, source))
            .collect();
        CatalogRegistry::discover(&sources, None)
    }

    #[test]
    fn exact_match_uses_the_system_locales_exact_tag() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);

        let resolved = resolve_active_language(&LanguageOverride::System, Some("pt-BR"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: "pt-BR".to_string(),
                reason: ResolutionReason::ExactMatch,
                stale_override: None,
            }
        );
    }

    #[test]
    fn closest_match_falls_back_to_a_shared_language_subtag_when_the_catalog_has_no_region() {
        let registry = registry(&[("en", EN), ("pt", PT)]);

        let resolved = resolve_active_language(&LanguageOverride::System, Some("pt-BR"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: "pt".to_string(),
                reason: ResolutionReason::ClosestMatch,
                stale_override: None,
            }
        );
    }

    #[test]
    fn closest_match_also_works_when_the_catalog_has_a_region_the_system_locale_lacks() {
        let registry = registry(&[("en-GB", EN_GB), ("pt-BR", PT_BR)]);

        let resolved = resolve_active_language(&LanguageOverride::System, Some("en"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: "en-GB".to_string(),
                reason: ResolutionReason::ClosestMatch,
                stale_override: None,
            }
        );
    }

    #[test]
    fn no_match_defaults_to_english() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);

        let resolved = resolve_active_language(&LanguageOverride::System, Some("de"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: ENGLISH.to_string(),
                reason: ResolutionReason::NoMatch,
                stale_override: None,
            }
        );
    }

    #[test]
    fn a_specific_override_takes_precedence_over_the_detected_system_locale() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);
        let override_ = LanguageOverride::Specific("pt-BR".to_string());

        let resolved = resolve_active_language(&override_, Some("de"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: "pt-BR".to_string(),
                reason: ResolutionReason::SpecificOverride,
                stale_override: None,
            }
        );
    }

    #[test]
    fn a_stale_override_falls_back_to_system_behavior_and_reports_the_stale_identifier() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);
        let override_ = LanguageOverride::Specific("fr".to_string());

        let resolved = resolve_active_language(&override_, Some("pt-BR"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: "pt-BR".to_string(),
                reason: ResolutionReason::ExactMatch,
                stale_override: Some("fr".to_string()),
            }
        );
    }

    #[test]
    fn undetectable_locale_defaults_to_english_while_staying_in_system_mode() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);

        let resolved = resolve_active_language(&LanguageOverride::System, None, &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: ENGLISH.to_string(),
                reason: ResolutionReason::UndetectableLocale,
                stale_override: None,
            }
        );
    }

    #[test]
    fn a_stale_override_combined_with_an_undetectable_locale_still_reports_the_stale_identifier() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);
        let override_ = LanguageOverride::Specific("fr".to_string());

        let resolved = resolve_active_language(&override_, None, &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: ENGLISH.to_string(),
                reason: ResolutionReason::UndetectableLocale,
                stale_override: Some("fr".to_string()),
            }
        );
    }

    #[test]
    fn a_malformed_detected_locale_string_is_a_no_match_not_an_undetectable_locale() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);

        let resolved =
            resolve_active_language(&LanguageOverride::System, Some("not a locale!!"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: ENGLISH.to_string(),
                reason: ResolutionReason::NoMatch,
                stale_override: None,
            }
        );
    }

    #[test]
    fn exact_match_is_case_insensitive_per_bcp_47_canonicalization() {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR)]);

        let resolved = resolve_active_language(&LanguageOverride::System, Some("PT-br"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: "pt-BR".to_string(),
                reason: ResolutionReason::ExactMatch,
                stale_override: None,
            }
        );
    }

    #[test]
    fn a_tie_between_two_equally_close_catalogs_breaks_deterministically_toward_the_first_in_sorted_order()
     {
        let registry = registry(&[("en", EN), ("pt-BR", PT_BR), ("pt-PT", PT_PT)]);

        let resolved = resolve_active_language(&LanguageOverride::System, Some("pt-MZ"), &registry);

        assert_eq!(
            resolved,
            ResolvedLanguage {
                identifier: "pt-BR".to_string(),
                reason: ResolutionReason::ClosestMatch,
                stale_override: None,
            }
        );
    }
}
