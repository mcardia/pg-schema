//! The resolver (task 4 of `specs/i18n/tasks.md`): turns a message key —
//! plus optional Fluent interpolation arguments — into user-visible text,
//! per plan.md's resolver: "lookups try active-then-English, report each
//! fallback/missing key once per session, render the raw key only when a
//! key is missing everywhere, and never panic on interpolation errors
//! (English text + report)."
//!
//! `docs/reference/translations.md`'s "Fallback policy" is this module's
//! binding contract:
//!
//! - The chain is exactly two steps — active language, then English —
//!   never a third, intermediate language.
//! - A key missing in the active language but present in English is an
//!   ordinary, informational **fallback**: the English text renders, and
//!   the outcome is reported once per key, at WARN
//!   (`docs/standards/logging-errors.md`: "i18n fallbacks at WARN, once
//!   per key").
//! - A key absent from English too is a **defect**: "missing
//!   everywhere". The raw key itself renders (never a blank) and is
//!   reported at ERROR, not WARN. `docs/standards/logging-errors.md`
//!   reserves WARN for "degraded behavior the app survives," which is
//!   exactly the ordinary-fallback case; a key absent from the required,
//!   complete English baseline signals a bug in the calling code (per
//!   `docs/reference/translations.md`, reachable in practice only for a
//!   key assembled outside the completeness gate's static reach), which
//!   is why it earns ERROR's "an operation failed and the user sees a
//!   failure" instead — the raw key visibly on screen *is* the user
//!   seeing the failure.
//! - Interpolation errors (the active catalog's message can't be
//!   rendered with the given arguments — wrong count, wrong shape, or a
//!   Fluent expression the active bundle can't evaluate) never panic:
//!   the English message renders instead, and the error is reported —
//!   also at ERROR, by the same defect-severity reasoning: mismatched
//!   arguments signal a bug in the calling code, not an ordinary
//!   translation gap. Unlike the two cases above, this report is *not*
//!   deduplicated: `specs/i18n/tasks.md`'s task 4 line lists
//!   "once-per-session missing-key reporting" and "interpolation-error
//!   safety" as two separate bullets, and `docs/reference/translations.md`'s
//!   dedicated dedup paragraph talks only about "the same still-missing
//!   key," never about mismatched arguments — a persistently wrong call
//!   site (e.g. a dialog re-rendered every frame with a stale argument
//!   shape) is exactly the kind of regression that should keep showing
//!   up in the log rather than going silent after the first frame.
//!
//! ## Why `resolve` takes `&CatalogRegistry` per call, instead of storing one
//!
//! plan.md says the resolver "holds the active FluentBundle plus the
//! English baseline," which would most literally mean [`Resolver`]
//! borrows from a [`CatalogRegistry`] with a lifetime parameter. This
//! module deliberately does not do that: [`Resolver`] carries no
//! lifetime and no reference to a registry at all — only the
//! session-scoped, once-per-key dedup bookkeeping the fallback policy
//! needs. [`Resolver::resolve`] instead takes the registry and the active
//! language identifier as plain per-call arguments. Two reasons:
//!
//! - **No self-referential struct risk for task 6.** Task 6's bridge is a
//!   `cxx-qt` `QObject` that will need to hold both the catalog data and
//!   the resolver for the app's lifetime. If [`Resolver`] borrowed from a
//!   sibling `CatalogRegistry` field of that same struct, the struct
//!   would be self-referential — not expressible in safe Rust without an
//!   extra crate or `unsafe`. A lifetime-free [`Resolver`] sidesteps the
//!   question entirely, leaving task 6 free to choose whatever ownership
//!   shape it wants for the registry (an `Arc`, a `'static` value
//!   promoted at the composition root, or something else) without that
//!   choice ever touching this module. Baking in one particular choice
//!   now would mean deciding task 6's architecture without an ADR backing
//!   it, which is not this task's call to make.
//! - **"Once per running session" must survive a live language change.**
//!   The active language can change without restart (plan.md's bridge);
//!   whatever holds the dedup state must keep living across that change,
//!   or a key already reported under one active language would wrongly
//!   report again after a switch to another one that also lacks it.
//!   Making [`Resolver`] itself the long-lived, session-scoped object —
//!   constructed once, fed a possibly-different `active_identifier` on
//!   each call as the active language changes — is what actually keeps
//!   the "once per key, per running session"
//!   (`docs/reference/translations.md`) promise true across live
//!   switching, rather than requiring task 6 to thread a second, separate
//!   piece of shared state through every reconstruction.
//!
//! ## Dedup state: interior mutability, not `&mut self`
//!
//! [`Resolver::resolve`] takes `&self`, not `&mut self`: its dedup
//! bookkeeping lives behind [`std::sync::Mutex`]. Task 6's bridge is a
//! `QObject`; a `tr()`-style invokable reads far more naturally as an
//! `&self` method than as a `&mut self` one (QML has no notion of
//! "borrowing" a singleton mutably), and an `&self` resolver is trivially
//! shareable behind an `Arc` if task 6 ends up needing that. Plain
//! `std::sync::Mutex` (not a single-threaded `RefCell`) matches
//! [`super::catalog::CatalogBundle`]'s own choice to be the `Send + Sync`
//! concurrent specialization "to keep the door open for a later task to
//! share ... without revisiting this choice" — [`Resolver`] extends that
//! same door to its own state, so it is `Send + Sync` too and never
//! becomes the reason a later `Arc<Resolver>` fails to compile.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use fluent::FluentArgs;

use super::catalog::{Catalog, CatalogRegistry};
use super::selector::ENGLISH;

/// Which of the fallback policy's two severities a previously-reported
/// missing key fell into (`docs/reference/translations.md`'s "Two
/// severities, matching spec.md exactly"). Exposed on [`Resolver`] purely
/// for inspection: production code never branches on this, only tests
/// (and a future diagnostics surface) asking "what has this session
/// already reported, and how."
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    /// Missing in the active language, found in English — expected,
    /// unremarkable for any not-yet-complete catalog.
    Fallback,
    /// Absent from English too — a defect: the calling code referenced a
    /// key the completeness gate's static reach never saw.
    MissingEverywhere,
}

/// The fallback-chain resolution engine (task 4 of
/// `specs/i18n/tasks.md`): active-then-English lookups, once-per-key
/// fallback/missing-everywhere reporting for the life of one
/// [`Resolver`], and interpolation-error safety. See the module
/// documentation above for why this type carries no lifetime and no
/// stored registry reference.
///
/// One [`Resolver`] is meant to live for the whole running session
/// (`docs/reference/translations.md`: "once per key, per running
/// session"): constructing a fresh one resets the dedup bookkeeping,
/// which would under-report a regression that a real session should keep
/// surfacing. Task 6's composition root is expected to build exactly one
/// and keep it alive (e.g. behind an `Arc`) for as long as the app runs.
#[derive(Debug, Default)]
pub struct Resolver {
    /// Every key already reported this session, and which severity it
    /// was reported at — the once-per-key dedup gate. A single map
    /// (rather than two separate sets) is correct because a given key's
    /// classification cannot flip within one session: catalog discovery
    /// runs once at startup (`docs/reference/translations.md`), so
    /// whether English itself has a given key is fixed for the whole
    /// session, and a key that resolves as an ordinary fallback under one
    /// active language can therefore never later resolve as
    /// missing-everywhere (or vice versa) under a different one.
    reported: Mutex<HashMap<String, ReportKind>>,
    /// How many interpolation errors this session has reported —
    /// deliberately not deduplicated (see the module documentation), and
    /// deliberately a count rather than a list of keys: a diagnostics
    /// surface wanting the actual keys back is speculative (YAGNI) and
    /// would otherwise grow unbounded across a long session with a
    /// persistently broken call site.
    interpolation_errors: Mutex<usize>,
}

/// The outcome of trying the active-language catalog alone —
/// [`Resolver::try_active`]'s return type. Kept private: callers outside
/// this module only ever see [`Resolver::resolve`]'s final `String`.
enum ActiveOutcome {
    /// Rendered cleanly from the active catalog: no report needed.
    Hit(String),
    /// The active catalog has the key, but the given arguments could not
    /// satisfy its message. `reason` is the joined Fluent resolver error
    /// text, carried through to the interpolation-error report.
    InterpolationError { reason: String },
    /// The active catalog is not currently registered, or is registered
    /// but lacks the key.
    Missing,
}

impl Resolver {
    /// A fresh resolver with empty dedup bookkeeping — the intended
    /// session start (see the struct documentation for why this should
    /// happen once per running session, not once per lookup).
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolves `key` against `registry`, trying `active_identifier`
    /// first and falling back to the English baseline
    /// ([`ENGLISH`](super::selector::ENGLISH)), per
    /// `docs/reference/translations.md`'s fallback policy. `args` is
    /// threaded straight through to Fluent's own
    /// interpolation/plural-selection resolution
    /// ([`fluent::FluentArgs`] — no project-specific wrapper: this crate
    /// already depends on `fluent` directly, per ADR-012, so there is no
    /// hexagonal boundary here for a wrapper to insulate).
    ///
    /// Never panics: a missing active catalog, a missing English
    /// catalog, a missing key, or interpolation arguments the active
    /// catalog's message can't satisfy all degrade gracefully per the
    /// fallback policy, down to the raw key itself as the documented
    /// last resort.
    pub fn resolve(
        &self,
        registry: &CatalogRegistry,
        active_identifier: &str,
        key: &str,
        args: Option<&FluentArgs<'_>>,
    ) -> String {
        match self.try_active(registry, active_identifier, key, args) {
            ActiveOutcome::Hit(rendered) => rendered,
            ActiveOutcome::InterpolationError { reason } => {
                self.report_interpolation_error(key, active_identifier, &reason);
                // The interpolation-error report above already explains
                // why English is being used; an English hit here is not
                // a *separate* fallback event, so it must not also emit
                // the ordinary-fallback report.
                self.render_english_or_raw_key(registry, key, args, false, active_identifier)
            }
            ActiveOutcome::Missing => {
                // Active *is* English: there is no second, distinct chain
                // step to report a fallback for — a miss here can only
                // ever be missing-everywhere.
                let report_fallback_if_found = active_identifier != ENGLISH;
                self.render_english_or_raw_key(
                    registry,
                    key,
                    args,
                    report_fallback_if_found,
                    active_identifier,
                )
            }
        }
    }

    /// Which severity `key` was reported at this session, if any —
    /// introspection for tests and future diagnostics; never consulted by
    /// [`Self::resolve`] itself beyond the internal dedup check.
    pub fn reported_kind(&self, key: &str) -> Option<ReportKind> {
        let reported = self.reported.lock().unwrap_or_else(PoisonError::into_inner);
        reported.get(key).copied()
    }

    /// How many distinct keys this session has reported (fallback plus
    /// missing-everywhere combined).
    pub fn reported_count(&self) -> usize {
        self.reported
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// How many interpolation errors this session has reported — never
    /// deduplicated; see the module documentation.
    pub fn interpolation_error_count(&self) -> usize {
        *self
            .interpolation_errors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Tries `key` against `active_identifier`'s own catalog only —
    /// [`Self::resolve`]'s first chain step. A catalog not currently
    /// registered for `active_identifier` (the forward-obligation case:
    /// the selector can hand back an identifier — e.g. `"en"` on
    /// `NoMatch`/`UndetectableLocale` — with no guarantee it is actually
    /// registered) is treated exactly like a registered catalog simply
    /// lacking the key: both are [`ActiveOutcome::Missing`].
    fn try_active(
        &self,
        registry: &CatalogRegistry,
        active_identifier: &str,
        key: &str,
        args: Option<&FluentArgs<'_>>,
    ) -> ActiveOutcome {
        let Some(bundle) = registry.catalog(active_identifier).map(Catalog::bundle) else {
            return ActiveOutcome::Missing;
        };
        let Some(pattern) = bundle.get_message(key).and_then(|message| message.value()) else {
            return ActiveOutcome::Missing;
        };
        let mut errors = Vec::new();
        let rendered = bundle
            .format_pattern(pattern, args, &mut errors)
            .into_owned();
        if errors.is_empty() {
            return ActiveOutcome::Hit(rendered);
        }
        let reason = errors
            .iter()
            .map(std::string::ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        ActiveOutcome::InterpolationError { reason }
    }

    /// The chain's terminal step: renders `key` from the English baseline
    /// catalog, or — when English itself lacks it too — the raw key as
    /// the documented last resort.
    ///
    /// `report_fallback_if_found` controls whether a successful English
    /// render also emits the once-per-key ordinary-fallback report:
    /// `true` when [`Self::resolve`] arrived here because the key was
    /// simply missing in the active language (the ordinary case that
    /// report exists for); `false` when it arrived here after an
    /// interpolation error, whose own report already covers why English
    /// is being used.
    fn render_english_or_raw_key(
        &self,
        registry: &CatalogRegistry,
        key: &str,
        args: Option<&FluentArgs<'_>>,
        report_fallback_if_found: bool,
        active_identifier: &str,
    ) -> String {
        let english = registry
            .catalog(ENGLISH)
            .map(Catalog::bundle)
            .and_then(|bundle| {
                bundle
                    .get_message(key)
                    .and_then(|message| message.value())
                    .map(|pattern| (bundle, pattern))
            });
        let Some((bundle, pattern)) = english else {
            self.report_missing_everywhere_once(key);
            return key.to_string();
        };
        if report_fallback_if_found {
            self.report_fallback_once(key, active_identifier);
        }
        let mut errors = Vec::new();
        bundle
            .format_pattern(pattern, args, &mut errors)
            .into_owned()
    }

    fn report_fallback_once(&self, key: &str, active_identifier: &str) {
        if self.record_report(key, ReportKind::Fallback) {
            tracing::warn!(
                key = %key,
                active_language = %active_identifier,
                "translation key missing in the active language; falling back to English",
            );
        }
    }

    fn report_missing_everywhere_once(&self, key: &str) {
        if self.record_report(key, ReportKind::MissingEverywhere) {
            tracing::error!(
                key = %key,
                "translation key missing from both the active language and the English \
                 baseline; rendering the raw key",
            );
        }
    }

    fn report_interpolation_error(&self, key: &str, active_identifier: &str, reason: &str) {
        let mut count = self
            .interpolation_errors
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *count += 1;
        tracing::error!(
            key = %key,
            active_language = %active_identifier,
            reason = %reason,
            "translation lookup could not interpolate its arguments in the active language; \
             rendering the English message instead",
        );
    }

    /// Records that `key` was reported at `kind`, returning `true` only
    /// the first time — the once-per-key dedup gate
    /// (`docs/reference/translations.md`).
    fn record_report(&self, key: &str, kind: ReportKind) -> bool {
        let mut reported = self.reported.lock().unwrap_or_else(PoisonError::into_inner);
        if reported.contains_key(key) {
            false
        } else {
            reported.insert(key.to_string(), kind);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use fluent::FluentArgs;

    use super::*;
    use crate::i18n::catalog::{CatalogRegistry, ShippedCatalogSource};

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
    fn active_language_hit_returns_its_own_text_and_reports_nothing() {
        let registry = registry(&[
            ("de", "catalog-language-name = Deutsch\ngreeting = Hallo!\n"),
            ("en", "catalog-language-name = English\ngreeting = Hello!\n"),
        ]);
        let resolver = Resolver::new();

        let rendered = resolver.resolve(&registry, "de", "greeting", None);

        assert_eq!(rendered, "Hallo!");
        assert_eq!(resolver.reported_count(), 0);
        assert_eq!(resolver.interpolation_error_count(), 0);
    }

    #[test]
    fn missing_in_active_falls_back_to_english_and_reports_once() {
        let registry = registry(&[
            ("de", "catalog-language-name = Deutsch\n"),
            ("en", "catalog-language-name = English\ngreeting = Hello!\n"),
        ]);
        let resolver = Resolver::new();

        let first = resolver.resolve(&registry, "de", "greeting", None);
        let second = resolver.resolve(&registry, "de", "greeting", None);

        assert_eq!(first, "Hello!");
        assert_eq!(second, "Hello!");
        assert_eq!(
            resolver.reported_kind("greeting"),
            Some(ReportKind::Fallback)
        );
        assert_eq!(resolver.reported_count(), 1);
    }

    #[test]
    fn missing_everywhere_renders_the_raw_key_and_reports_as_a_defect_once() {
        let registry = registry(&[
            ("de", "catalog-language-name = Deutsch\n"),
            ("en", "catalog-language-name = English\n"),
        ]);
        let resolver = Resolver::new();

        let first = resolver.resolve(&registry, "de", "ghost-key", None);
        let second = resolver.resolve(&registry, "de", "ghost-key", None);

        assert_eq!(first, "ghost-key");
        assert_eq!(second, "ghost-key");
        assert_eq!(
            resolver.reported_kind("ghost-key"),
            Some(ReportKind::MissingEverywhere)
        );
        assert_eq!(resolver.reported_count(), 1);
    }

    #[test]
    fn active_catalog_absent_from_the_registry_still_falls_back_to_english() {
        // Only "en" is registered at all -- "fr" is not a catalog this
        // registry ever heard of, exercising the forward obligation from
        // task 3's cascade: the selector may hand back an identifier with
        // no guarantee it is actually registered.
        let registry = registry(&[("en", "catalog-language-name = English\ngreeting = Hello!\n")]);
        let resolver = Resolver::new();

        let rendered = resolver.resolve(&registry, "fr", "greeting", None);

        assert_eq!(rendered, "Hello!");
        assert_eq!(
            resolver.reported_kind("greeting"),
            Some(ReportKind::Fallback)
        );
    }

    #[test]
    fn both_active_and_english_absent_from_the_registry_renders_the_raw_key_without_panicking() {
        // An empty registry: neither the active nor the English catalog
        // is registered at all. The forward obligation from task 3's
        // cascade requires this to degrade gracefully -- raw-key last
        // resort plus a defect report -- never a panic.
        let registry = registry(&[]);
        let resolver = Resolver::new();

        let rendered = resolver.resolve(&registry, "fr", "greeting", None);

        assert_eq!(rendered, "greeting");
        assert_eq!(
            resolver.reported_kind("greeting"),
            Some(ReportKind::MissingEverywhere)
        );
    }

    #[test]
    fn active_language_being_english_itself_skips_the_ordinary_fallback_report() {
        // Active *is* English (e.g. the selector's own English default),
        // and English lacks the key: there is no separate second chain
        // step to report an ordinary fallback for, only the terminal
        // missing-everywhere defect.
        let registry = registry(&[("en", "catalog-language-name = English\n")]);
        let resolver = Resolver::new();

        let rendered = resolver.resolve(&registry, "en", "ghost-key", None);

        assert_eq!(rendered, "ghost-key");
        assert_eq!(
            resolver.reported_kind("ghost-key"),
            Some(ReportKind::MissingEverywhere)
        );
        // Exactly one report for this key, not an ordinary fallback
        // followed by a defect.
        assert_eq!(resolver.reported_count(), 1);
    }

    #[test]
    fn interpolation_error_renders_the_english_message_and_is_reported_without_deduplication() {
        let registry = registry(&[
            (
                "de",
                "catalog-language-name = Deutsch\ngreeting = { -undefined-term }\n",
            ),
            ("en", "catalog-language-name = English\ngreeting = Hello!\n"),
        ]);
        let resolver = Resolver::new();

        let first = resolver.resolve(&registry, "de", "greeting", None);
        let second = resolver.resolve(&registry, "de", "greeting", None);

        assert_eq!(first, "Hello!");
        assert_eq!(second, "Hello!");
        // Never deduplicated -- a persistently wrong call site should
        // keep showing up in the log every time it fires.
        assert_eq!(resolver.interpolation_error_count(), 2);
        // Not a "missing key" event: it must not appear in the
        // once-per-key dedup bookkeeping at all.
        assert_eq!(resolver.reported_count(), 0);
    }

    #[test]
    fn arguments_thread_through_to_fluent_plural_resolution() {
        let registry = registry(&[(
            "en",
            "catalog-language-name = English\nitems = { $count ->\n    [one] Single item\n   *[other] Many items\n}\n",
        )]);
        let resolver = Resolver::new();

        let mut one = FluentArgs::new();
        one.set("count", 1);
        let mut many = FluentArgs::new();
        many.set("count", 5);

        let singular = resolver.resolve(&registry, "en", "items", Some(&one));
        let plural = resolver.resolve(&registry, "en", "items", Some(&many));

        assert_eq!(singular, "Single item");
        assert_eq!(plural, "Many items");
        assert_eq!(resolver.reported_count(), 0);
        assert_eq!(resolver.interpolation_error_count(), 0);
    }

    #[test]
    fn plural_category_selection_is_driven_by_the_active_catalogs_own_language_not_english() {
        // Cascade F1 (downgraded MAJOR->MINOR, actioned per stage-3
        // synthesis): plan.md's resolver test-strategy row commits to
        // "Fluent plural/interpolation rendering per language" -- proof
        // that plural-category selection follows whichever catalog is
        // active, not a rule set hardcoded to English. Polish's CLDR
        // rules select "few" at 2 and "many" at 5; English's simpler
        // one/other rules select "other" for both. If the resolver ever
        // hardcoded English's category set (or otherwise ignored the
        // active bundle's own attached `LanguageIdentifier` --
        // `catalog.rs::build_catalog`), the "pl" results below would
        // collapse to the same "other"-branch text as English's.
        let registry = registry(&[
            (
                "pl",
                "catalog-language-name = Polski\nitems = { $count ->\n    [one] jeden przedmiot\n    [few] kilka przedmiotów\n    [many] wiele przedmiotów\n   *[other] przedmiotów\n}\n",
            ),
            (
                "en",
                "catalog-language-name = English\nitems = { $count ->\n    [one] one item\n   *[other] several items\n}\n",
            ),
        ]);
        let resolver = Resolver::new();

        let mut two = FluentArgs::new();
        two.set("count", 2);
        let mut five = FluentArgs::new();
        five.set("count", 5);

        let pl_two = resolver.resolve(&registry, "pl", "items", Some(&two));
        let pl_five = resolver.resolve(&registry, "pl", "items", Some(&five));
        let en_two = resolver.resolve(&registry, "en", "items", Some(&two));
        let en_five = resolver.resolve(&registry, "en", "items", Some(&five));

        assert_eq!(pl_two, "kilka przedmiotów");
        assert_eq!(pl_five, "wiele przedmiotów");
        // English's one/other rule set cannot distinguish 2 from 5: both
        // select "other". Polish's does distinguish them. The two
        // divergent assertions below are the load-bearing proof that
        // category selection is per-catalog, not per-English-hardcoded.
        assert_eq!(en_two, "several items");
        assert_eq!(en_five, "several items");
        assert_ne!(pl_two, en_two);
        assert_ne!(pl_five, en_five);
        assert_ne!(pl_two, pl_five);
        assert_eq!(resolver.reported_count(), 0);
        assert_eq!(resolver.interpolation_error_count(), 0);
    }

    #[test]
    fn fallback_dedup_survives_a_live_language_switch_to_a_different_active_language() {
        // Cascade M1 (validator-found gap, actioned per stage-3
        // synthesis): the module doc's load-bearing justification for the
        // lifetime-free, single-`Resolver` / single-map design is that
        // "once per key, per running session" must survive a live
        // language change (resolver.rs module doc, "Why `resolve` takes
        // `&CatalogRegistry` per call"). This resolves the *same* missing
        // key under two *different* active languages -- simulating task
        // 6 switching the active language live on one long-lived
        // `Resolver` -- and proves the dedup map is keyed by message key
        // alone, never by (key, active language).
        let registry = registry(&[
            ("de", "catalog-language-name = Deutsch\n"),
            ("fr", "catalog-language-name = Français\n"),
            ("en", "catalog-language-name = English\ngreeting = Hello!\n"),
        ]);
        let resolver = Resolver::new();

        let under_de = resolver.resolve(&registry, "de", "greeting", None);
        // A live language switch to a different active language that
        // *also* lacks "greeting" -- same `Resolver`, per the design this
        // test pins down.
        let under_fr = resolver.resolve(&registry, "fr", "greeting", None);

        assert_eq!(under_de, "Hello!");
        assert_eq!(under_fr, "Hello!");
        assert_eq!(
            resolver.reported_kind("greeting"),
            Some(ReportKind::Fallback)
        );
        // Exactly one report total, even though the fallback fired under
        // two different active languages within the same session.
        assert_eq!(resolver.reported_count(), 1);
    }
}
