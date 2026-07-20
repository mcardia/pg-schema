//! The pure-Rust state behind the `cxx-qt` translation-bridge singleton
//! (task 6 of `specs/i18n/tasks.md`,
//! `crate::i18n_bridge::qobject::TranslationBridge`): composes the
//! already-committed [`CatalogRegistry`], [`Resolver`], and
//! [`resolve_active_language`] into the one piece of state a live-switchable
//! `tr(key)`/`tr(key, args)` lookup needs, without depending on `cxx-qt` or
//! `cxx` at all — exactly the same "pure state / thin bridge" split
//! `crate::view_model` already established for
//! `crate::definitions_model`/`crate::connection_manager` (this crate's own
//! root doc), just one level deeper, inside the `i18n` module tree next to
//! its three already-committed, equally Qt-free siblings ([`super::catalog`],
//! [`super::resolver`], [`super::selector`]). `crate::i18n_bridge` itself
//! sits flat at `crates/ui/src/`, not nested here — see that module's own
//! doc for why (a `cxx-qt-build`/`QmlModule` directory restriction).
//!
//! ## Ownership: exactly one [`CatalogRegistry`] and one [`Resolver`] per process
//!
//! Both are taken as `Arc<...>`, constructed once by the composition root and
//! shared here — never rebuilt per lookup or per language switch. This is a
//! recorded forward obligation from tasks 3/4's own cascades:
//! `docs/reference/translations.md`'s "once per key, per running session"
//! promise (the [`Resolver`]'s own module doc: "must survive a live language
//! change") only holds if the *same* `Resolver` keeps living across every
//! override/locale change this state applies — reconstructing one on every
//! switch would silently reset its dedup bookkeeping. Discovery itself only
//! ever runs once, at startup (`docs/reference/translations.md`), so the same
//! is true of the registry: nothing here ever calls
//! [`CatalogRegistry::discover`] again.
//!
//! ## What "changed" means
//!
//! Every mutator below ([`TranslationBridgeState::set_override`],
//! [`TranslationBridgeState::set_detected_locale`]) returns `bool`: whether
//! the *resolved active catalog identifier* actually changed as a result.
//! This is deliberately not "did any input change" — setting the override to
//! "system" while the system locale already resolves to the language already
//! active changes nothing user-visible. `crate::i18n_bridge` uses this
//! return value to decide whether to bump its `revision` `qproperty` at all,
//! mirroring Qt's own idiom of a property setter only emitting its change
//! signal when the value actually changed (`docs/standards/CXX-QT.md`:
//! "mutate only via the generated setters ... so change signals are
//! emitted").

use std::sync::Arc;

use fluent::FluentArgs;

use super::catalog::CatalogRegistry;
use super::resolver::Resolver;
use super::selector::{LanguageOverride, ResolvedLanguage, resolve_active_language};

/// Everything one running session's `tr`/`tr_with_args` lookups need,
/// live-switchable without ever reconstructing the registry or the resolver.
/// See the module doc's "Ownership" section for why both are `Arc`-shared
/// rather than owned outright.
pub struct TranslationBridgeState {
    registry: Arc<CatalogRegistry>,
    resolver: Arc<Resolver>,
    override_: LanguageOverride,
    detected_locale: Option<String>,
    resolved: ResolvedLanguage,
}

impl TranslationBridgeState {
    /// Resolves the initial active language immediately from `override_` and
    /// `detected_locale` — a fresh [`TranslationBridgeState`] is never left
    /// unresolved, waiting for the first mutator call.
    pub fn new(
        registry: Arc<CatalogRegistry>,
        resolver: Arc<Resolver>,
        override_: LanguageOverride,
        detected_locale: Option<String>,
    ) -> Self {
        let resolved = resolve_active_language(&override_, detected_locale.as_deref(), &registry);
        Self {
            registry,
            resolver,
            override_,
            detected_locale,
            resolved,
        }
    }

    /// The catalog identifier currently active. `super::bridge`'s own tests
    /// (and a future diagnostics surface) read this; production lookups
    /// never need it directly, since [`Self::tr`]/[`Self::tr_with_args`]
    /// already thread it through to the resolver themselves.
    pub fn active_identifier(&self) -> &str {
        &self.resolved.identifier
    }

    /// Looks up `key` with no interpolation arguments — the `tr(key)` half
    /// of plan.md's bridge contract.
    pub fn tr(&self, key: &str) -> String {
        self.resolver
            .resolve(&self.registry, &self.resolved.identifier, key, None)
    }

    /// Looks up `key`, threading `args` through to Fluent's own
    /// interpolation/plural-selection resolution — the `tr(key, args)` half.
    pub fn tr_with_args(&self, key: &str, args: &FluentArgs<'_>) -> String {
        self.resolver
            .resolve(&self.registry, &self.resolved.identifier, key, Some(args))
    }

    /// Settings change (task 9's picker, through `crate::i18n_bridge`'s
    /// setter):
    /// replaces the persisted override and re-resolves against the
    /// already-stored detected locale. Returns whether the active catalog
    /// identifier actually changed — see the module doc's "What changed
    /// means" section.
    pub fn set_override(&mut self, override_: LanguageOverride) -> bool {
        self.override_ = override_;
        self.re_resolve()
    }

    /// System-locale change while in system mode (spec.md's other
    /// live-switching trigger): replaces the stored detected locale and
    /// re-resolves. A [`LanguageOverride::Specific`] override that is
    /// currently valid ignores the new locale entirely
    /// (`super::selector`'s own `SpecificOverride` branch never consults
    /// it) — this correctly reports `false` in that case, matching spec.md's
    /// own scoping of this trigger to system mode. A *stale* specific
    /// override falls back to system-locale behavior already
    /// (`super::selector`'s own contract), so a locale change can still
    /// legitimately change the active language while a stale override is
    /// set — accepted, documented behavior, not a bug: from the resolver's
    /// own perspective a stale override "proceeds exactly as System would."
    pub fn set_detected_locale(&mut self, detected_locale: Option<String>) -> bool {
        self.detected_locale = detected_locale;
        self.re_resolve()
    }

    fn re_resolve(&mut self) -> bool {
        let resolved = resolve_active_language(
            &self.override_,
            self.detected_locale.as_deref(),
            &self.registry,
        );
        let changed = resolved.identifier != self.resolved.identifier;
        self.resolved = resolved;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::catalog::{CatalogRegistry, ShippedCatalogSource};

    const EN: &str = "catalog-language-name = English\ngreeting = Hello!\n";
    const PT_BR: &str = "catalog-language-name = Português (Brasil)\ngreeting = Olá!\n";

    fn shipped(identifier: &str, source: &str) -> ShippedCatalogSource {
        ShippedCatalogSource {
            identifier: identifier.to_string(),
            source: source.to_string(),
        }
    }

    fn registry_with(sources: &[(&str, &str)]) -> Arc<CatalogRegistry> {
        let sources: Vec<_> = sources
            .iter()
            .map(|(identifier, source)| shipped(identifier, source))
            .collect();
        Arc::new(CatalogRegistry::discover(&sources, None))
    }

    fn state(override_: LanguageOverride, detected_locale: Option<&str>) -> TranslationBridgeState {
        TranslationBridgeState::new(
            registry_with(&[("en", EN), ("pt-BR", PT_BR)]),
            Arc::new(Resolver::new()),
            override_,
            detected_locale.map(str::to_string),
        )
    }

    #[test]
    fn constructing_resolves_the_initial_active_language_immediately() {
        let state = state(LanguageOverride::Specific("pt-BR".to_string()), Some("en"));

        assert_eq!(state.active_identifier(), "pt-BR");
    }

    #[test]
    fn tr_resolves_through_the_active_catalog() {
        let state = state(LanguageOverride::Specific("pt-BR".to_string()), None);

        assert_eq!(state.tr("greeting"), "Olá!");
    }

    #[test]
    fn tr_with_args_threads_interpolation_arguments_to_fluent() {
        // Static per-branch text (mirrors resolver.rs's own
        // `arguments_thread_through_to_fluent_plural_resolution` fixture)
        // rather than interpolating `{ $count }` into the rendered text
        // itself: Fluent wraps an interpolated placeable in bidi-isolation
        // marks (U+2068/U+2069) by default, which is Fluent's own, correct
        // behavior and not something this test needs to assert on — the
        // point here is only that `tr_with_args` threads `args` through to
        // Fluent's plural-category selection, already exhaustively proven
        // at the resolver layer.
        let registry = registry_with(&[(
            "en",
            "catalog-language-name = English\nitems = { $count ->\n    [one] One item\n   *[other] Many items\n}\n",
        )]);
        let state = TranslationBridgeState::new(
            registry,
            Arc::new(Resolver::new()),
            LanguageOverride::System,
            Some("en".to_string()),
        );
        let mut one = FluentArgs::new();
        one.set("count", 1);
        let mut many = FluentArgs::new();
        many.set("count", 5);

        assert_eq!(state.tr_with_args("items", &one), "One item");
        assert_eq!(state.tr_with_args("items", &many), "Many items");
    }

    #[test]
    fn switching_the_override_to_a_different_resolved_language_reports_changed() {
        let mut state = state(LanguageOverride::System, Some("en"));

        let changed = state.set_override(LanguageOverride::Specific("pt-BR".to_string()));

        assert!(changed);
        assert_eq!(state.active_identifier(), "pt-BR");
        assert_eq!(state.tr("greeting"), "Olá!");
    }

    #[test]
    fn switching_the_override_to_the_same_resolved_language_reports_unchanged() {
        let mut state = state(LanguageOverride::System, Some("en"));

        let changed = state.set_override(LanguageOverride::Specific("en".to_string()));

        assert!(!changed);
        assert_eq!(state.active_identifier(), "en");
    }

    #[test]
    fn switching_the_override_back_to_system_follows_the_current_system_locale_again() {
        // spec.md acceptance criterion 4, exactly: the override starts
        // pinned away from whatever the system locale is; switching back to
        // "system" must immediately follow it again, using whatever locale
        // was already recorded (fed by a prior `set_detected_locale`/
        // `refreshSystemLocale`).
        let mut state = state(LanguageOverride::Specific("pt-BR".to_string()), Some("en"));
        assert_eq!(state.active_identifier(), "pt-BR");

        let changed = state.set_override(LanguageOverride::System);

        assert!(changed);
        assert_eq!(state.active_identifier(), "en");
    }

    #[test]
    fn system_locale_change_while_in_system_mode_reports_changed_when_the_catalog_differs() {
        let mut state = state(LanguageOverride::System, Some("en"));

        let changed = state.set_detected_locale(Some("pt-BR".to_string()));

        assert!(changed);
        assert_eq!(state.active_identifier(), "pt-BR");
    }

    #[test]
    fn system_locale_change_while_a_valid_specific_override_is_set_is_ignored() {
        let mut state = state(LanguageOverride::Specific("en".to_string()), Some("en"));

        let changed = state.set_detected_locale(Some("pt-BR".to_string()));

        assert!(
            !changed,
            "a valid specific override must not follow the system locale"
        );
        assert_eq!(state.active_identifier(), "en");
    }

    #[test]
    fn system_locale_change_while_a_stale_specific_override_is_set_still_re_resolves() {
        let mut state = state(LanguageOverride::Specific("fr".to_string()), Some("en"));
        assert_eq!(
            state.active_identifier(),
            "en",
            "a stale override starts by falling back to system behavior"
        );

        let changed = state.set_detected_locale(Some("pt-BR".to_string()));

        assert!(changed);
        assert_eq!(state.active_identifier(), "pt-BR");
    }

    #[test]
    fn fallback_dedup_survives_a_live_language_switch_through_the_bridge_state() {
        // Mirrors resolver.rs's own
        // `fallback_dedup_survives_a_live_language_switch_to_a_different_active_language`,
        // one layer up: proves this state's composition never reconstructs
        // the shared `Resolver` on a switch, which would silently reset the
        // once-per-session dedup bookkeeping the recorded forward obligation
        // (tasks 3/4's cascades) requires to survive live switching. Keeps
        // its own handle on the same `Arc<Resolver>` passed into `new` so it
        // can assert on the shared dedup state directly, rather than only on
        // the rendered text.
        let registry = registry_with(&[
            ("de", "catalog-language-name = Deutsch\n"),
            ("fr", "catalog-language-name = Français\n"),
            ("en", "catalog-language-name = English\ngreeting = Hello!\n"),
        ]);
        let resolver = Arc::new(Resolver::new());
        let mut state = TranslationBridgeState::new(
            registry,
            Arc::clone(&resolver),
            LanguageOverride::Specific("de".to_string()),
            None,
        );

        let under_de = state.tr("greeting");
        state.set_override(LanguageOverride::Specific("fr".to_string()));
        let under_fr = state.tr("greeting");

        assert_eq!(under_de, "Hello!");
        assert_eq!(under_fr, "Hello!");
        assert_eq!(
            resolver.reported_count(),
            1,
            "the same shared Resolver must dedup this key across the switch, not report twice"
        );
    }
}
