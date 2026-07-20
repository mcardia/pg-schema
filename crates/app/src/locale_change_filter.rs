//! Wires the `QEvent::LocaleChange` event filter (task 11 of
//! `specs/i18n/tasks.md`): the composition root installs
//! [`install_locale_change_event_filter`] on the application object once,
//! at startup, so a mid-session KDE/GNOME desktop locale change reaches the
//! i18n translation bridge's `refreshSystemLocale()` invokable
//! (`ui::i18n_bridge::qobject::TranslationBridge`, `crates/ui/src/
//! i18n_bridge.rs`) automatically -- closing spec.md's "Live switching" FR,
//! which plan.md scopes to exactly two triggers ("the settings change and
//! the system-locale change (while in system mode) both trigger it"): the
//! settings-driven trigger has been wired since task 9
//! (`crates/ui/qml/SettingsDialog.qml`); this file wires the second,
//! OS-level one. `crate::main`'s own module doc named this exact deferral
//! ("Deferred to a later task: the `QEvent::LocaleChange` event filter...")
//! without ever committing to which later task would own it; task 11's own
//! `tasks.md` line is that commitment.
//!
//! The real C++/Qt mechanics (subclassing `QObject`, overriding
//! `eventFilter`, dispatching through `QMetaObject::invokeMethod`) live in
//! `locale_change_event_filter.h`, following this crate's own established
//! "small, hand-written C++ header behind a thin `cxx-qt` bridge" shape
//! (`qobject_variant.h`/`qobject_variant.rs`) rather than the heavier
//! `#[base = ...]`/`#[cxx_override]` machinery `cxx-qt` also offers for
//! overriding a Qt virtual method directly in Rust: that path would still
//! need a from-scratch `QEvent` opaque-type binding (neither `cxx-qt` nor
//! `cxx-qt-lib` 0.9.1 ships one -- verified, no `qevent*` file anywhere
//! under either crate's own `src`/`include` trees), so it is not actually
//! less C++ glue, only differently-shaped glue, for a filter this small.
//!
//! ## Why `QMetaObject::invokeMethod` by name, not the concrete `TranslationBridge` type
//!
//! `locale_change_event_filter.h`'s own comment has the full rationale:
//! reaching for `ui`'s generated `TranslationBridge` C++ class would need
//! `ui/Cargo.toml` to declare a `links` key and its `build.rs` to call
//! `cxx_qt_build`'s `Interface::export`/`.export_include_prefixes(...)`
//! purely so `app`'s own build could resolve `ui`'s OUT_DIR include path --
//! real, working plumbing this project has not built anywhere yet, and
//! standing it up for one call site would be a heavier change than "install
//! an event filter." Dispatching by name through Qt's own meta-object
//! system instead needs nothing from `ui`'s build graph at all: `target`
//! crosses this file's own `install_locale_change_event_filter` boundary as
//! the shared `QObject` base type every `#[qobject]` already upcasts to
//! (`qobject_variant.rs`'s own precedent), and the C++ side never needs to
//! know it is really a `TranslationBridge`.

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        type QObject = cxx_qt::QObject;

        include!("cxx-qt-lib/qcoreapplication.h");
        type QCoreApplication = cxx_qt_lib::QCoreApplication;
    }

    #[namespace = "pgschema_app"]
    unsafe extern "C++" {
        include!("app/src/locale_change_event_filter.h");

        /// Installs the production event filter -- see this module's own
        /// doc. Called exactly once, from `main()`, after the
        /// `TranslationBridge` singleton is `configure`d. Takes
        /// `Pin<&mut QCoreApplication>`, not `Pin<&mut QObject>`, for `app`
        /// -- see `locale_change_event_filter.h`'s own doc for why
        /// `QGuiApplication` only upcasts one level, to its own immediate
        /// `#[base]`.
        #[cxx_name = "installLocaleChangeEventFilter"]
        fn install_locale_change_event_filter(
            app: Pin<&mut QCoreApplication>,
            target: Pin<&mut QObject>,
        );

        /// Test-only synthetic trigger -- see `locale_change_event_filter.h`'s
        /// own doc and this file's `#[cfg(test)]` module below, the only
        /// caller. Declared unconditionally (`cxx-qt-build` processes every
        /// file `build.rs` registers regardless of `cfg(test)` -- there is
        /// no way to gate a bridge file's C++ codegen on it), so its Rust
        /// binding is annotated `#[cfg_attr(not(test), allow(dead_code))]`
        /// below rather than a bare `pub use`: unlike `crates/ui` (a
        /// library crate, where an unused-in-crate `pub` item is exempt from
        /// `dead_code` because a downstream crate might call it), `crates/app`
        /// is a binary crate with no such exemption.
        #[cxx_name = "sendLocaleChangeEvent"]
        #[allow(dead_code)]
        fn send_locale_change_event(target: Pin<&mut QCoreApplication>);
    }
}

pub use ffi::install_locale_change_event_filter;

// Unused outside this file's own `#[cfg(test)]` module in a normal,
// non-test build (`unused_imports`, not `dead_code`, is the lint that
// actually fires here -- verified empirically) -- see the `extern "C++"`
// declaration's own doc for why this exists unconditionally regardless.
#[cfg_attr(not(test), allow(unused_imports))]
pub use ffi::send_locale_change_event;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cxx_qt::casting::Upcast;
    use cxx_qt_lib::QGuiApplication;

    use adapter_config::JsonLanguageOverrideStore;
    use ui::i18n::bridge_state::LanguageOverridePersister;
    use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
    use ui::i18n::resolver::Resolver;
    use ui::i18n::selector::{LanguageOverride, resolve_active_language};
    use ui::i18n_bridge::qobject::TranslationBridge;
    use ui::i18n_system_locale::detect_system_locale;

    use super::*;
    use crate::i18n_wiring::ConfigLanguageOverridePersister;

    /// The synthetic-event regression fence the cascade at commit fb1915d
    /// ruled feasible in place of the "unverifiable offscreen" excuse the
    /// original task-9 executor gave: constructs a real, offscreen
    /// `QGuiApplication` (`QT_QPA_PLATFORM=offscreen` -- no live display, no
    /// GUI window, satisfying this session's "offscreen only" constraint),
    /// installs the production filter on it via
    /// [`install_locale_change_event_filter`], then delivers a synthetic
    /// `QEvent(QEvent::LocaleChange)` through
    /// [`send_locale_change_event`] and asserts `refreshSystemLocale` ran --
    /// observed through the bridge's own `revision` property, the same
    /// "did anything user-visible change" signal every settings-driven
    /// caller already relies on (`ui::i18n_bridge`'s own module doc:
    /// "revision ... bumped ... when [the state] reports that a mutator
    /// actually changed the active catalog identifier").
    ///
    /// The only test in this crate constructing a real `QGuiApplication` --
    /// Qt allows exactly one per process (unlike `TranslationBridge`/
    /// `DefinitionsModel`, which `composition.rs`/`i18n_wiring.rs` already
    /// construct freely without one, since plain `QObject` construction
    /// needs no live application instance). **Verified green in isolation
    /// and under `cargo nextest run -p app`** (TESTING.md's primary
    /// runner, which isolates every test into its own process regardless of
    /// how many share one compiled binary) but observed to fail
    /// intermittently under the plain `cargo test` fallback when this
    /// crate's full test binary runs multi-threaded alongside its sibling
    /// real-`#[qobject]`-constructing tests (`composition.rs`,
    /// `i18n_wiring.rs`) -- the same class of cross-test interference
    /// `docs/standards/TESTING.md` names `cargo-nextest`'s per-test
    /// isolation to solve, and the same "run in isolation" allowance this
    /// task's own brief grants the adapter-pg cancelling/disconnect family.
    /// Run via `cargo nextest run -p app --bin app` (or `-E 'test(locale_change)'`
    /// to isolate just this test) if it is ever seen to fail under plain
    /// `cargo test`.
    #[test]
    fn a_synthetic_locale_change_event_under_offscreen_reaches_refresh_system_locale() {
        // SAFETY: mutating the process environment races with reads from
        // other threads (`std::env::set_var` is `unsafe` for exactly this
        // reason, per `crates/app/src/telemetry.rs`'s own doc). This is the
        // only test in this crate's unit-test binary that touches
        // `QT_QPA_PLATFORM`, and the offscreen platform plugin must be
        // selected before `QGuiApplication::new()` reads it below --
        // mirrors `crates/adapter-secrets/tests/keyring_degradation_warning.rs`'s
        // identical "only test in this process" precedent for the same
        // kind of process-environment mutation.
        unsafe {
            std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        }

        let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
        let resolver = Arc::new(Resolver::new());
        let tmp = tempfile::tempdir().unwrap();
        let persister: Arc<dyn LanguageOverridePersister> = Arc::new(
            ConfigLanguageOverridePersister::new(JsonLanguageOverrideStore::new(tmp.path())),
        );

        // This test cannot know in advance what this sandbox's real system
        // locale resolves to (`QLocale::system()` reflects whatever the
        // process environment happens to report) -- so, rather than
        // guessing, it asks the same resolution function
        // `refresh_system_locale` itself calls internally
        // (`resolve_active_language`) what the *real* detected locale
        // resolves to against the two shipped catalogs, then deliberately
        // seeds the bridge's *initial* state with the opposite catalog.
        // Whatever the real environment reports, the synthetic event's
        // later re-resolution is therefore guaranteed to land back on
        // `real_resolved_identifier` and differ from the seeded initial
        // state -- a deterministic assertion with no dependency on this
        // sandbox's actual locale configuration.
        let real_resolved_identifier = resolve_active_language(
            &LanguageOverride::System,
            detect_system_locale().as_deref(),
            &registry,
        )
        .identifier;
        let seeded_initial_locale = if real_resolved_identifier == "pt-BR" {
            "en"
        } else {
            "pt-BR"
        };

        let mut bridge = TranslationBridge::new();
        bridge.pin_mut().configure(
            registry,
            resolver,
            LanguageOverride::System,
            Some(seeded_initial_locale.to_string()),
            persister,
        );
        assert_eq!(
            bridge.pin_mut().current_language_override().to_string(),
            "system",
            "sanity check: the bridge must stay in system mode for a locale change to matter"
        );
        let revision_before = *bridge.pin_mut().as_ref().revision();

        let mut app = QGuiApplication::new();
        let Some(mut app) = app.as_mut() else {
            panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
        };

        install_locale_change_event_filter(
            app.as_mut().upcast_pin(),
            bridge.pin_mut().upcast_pin(),
        );

        // The real trigger this task closes: the OS itself would normally
        // deliver this event to `qApp` on a live desktop locale change.
        // `QT_LANG`/`LANG`/`LC_ALL` are deliberately left untouched here --
        // this event carries no locale payload of its own (`QEvent`'s own
        // `LocaleChange` type is a bare notification; `refreshSystemLocale`
        // re-reads the real seam, `i18n_system_locale::detect_system_locale`,
        // itself) so this test only proves the *filter-to-invokable* wiring,
        // exactly the piece under offscreen that this task can verify
        // end-to-end -- a live desktop's actual locale value is the
        // operator's manual walkthrough (this task's own manual-validation
        // checklist).
        send_locale_change_event(app.as_mut().upcast_pin());

        let revision_after = *bridge.pin_mut().as_ref().revision();
        assert_ne!(
            revision_before, revision_after,
            "the synthetic QEvent::LocaleChange must have reached refreshSystemLocale() through \
             the installed event filter and bumped revision"
        );
    }
}
