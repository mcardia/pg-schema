//! The `cxx-qt` bridge for the i18n translation singleton
//! (`specs/i18n/tasks.md` task 6; `docs/c4/i18n-c3.puml`'s "Translation
//! Bridge" component): the one `cxx-qt` `QObject` in the i18n module tree
//! ([`crate::i18n::catalog`]/[`crate::i18n::resolver`]/
//! [`crate::i18n::selector`]'s own module docs call this out explicitly —
//! none of the three has any `cxx-qt`/`cxx` dependency of its own).
//! Composes
//! [`crate::i18n::catalog::CatalogRegistry`]/[`crate::i18n::resolver::Resolver`]/
//! [`crate::i18n::selector::resolve_active_language`] through
//! [`crate::i18n::bridge_state::TranslationBridgeState`] (the actual logic;
//! this file only converts boundary types and bumps `revision`) into:
//!
//! - `tr(key)` / `trWithArgs(key, args)` — plan.md's `tr(key)`/`tr(key,
//!   args)` invokable pair, kept as two distinctly-named methods rather than
//!   one QML-visible overload: `cxx`/`cxx-qt` (the underlying FFI layer this
//!   bridge macro expands through) does not support two `extern`
//!   declarations sharing one exposed name, so a literal same-named overload
//!   is not available here the way it would be in hand-written C++. See the
//!   "QML calling convention" section below for the exact fallout and the
//!   forward obligation this leaves for whichever task first writes QML
//!   calling either of these.
//! - `revision` — a plain `i32` `qproperty`, bumped (via the generated
//!   `set_revision`, never by touching the backing field directly —
//!   `docs/standards/CXX-QT.md`: "mutate only via the generated setters")
//!   by exactly one when [`crate::i18n::bridge_state::TranslationBridgeState`]
//!   reports that a mutator actually changed the active catalog identifier.
//!   Never bumped otherwise (e.g. re-setting the override to the language
//!   already active) — every QML text binding is meant to key off this
//!   property (plan.md: "every QML text binding references `revision`"), so
//!   bumping it when nothing user-visible changed would just be wasted
//!   re-evaluation across the whole UI.
//! - `setLanguageOverrideSystem()` / `setLanguageOverrideSpecific(identifier)`
//!   — the settings-change trigger (task 9's picker calls one of these; task
//!   6 only builds the setter, per this task's own scope boundary — no
//!   persistence, no picker yet). Named after
//!   [`crate::i18n::selector::LanguageOverride`]'s own two variants
//!   directly, rather than a single invokable taking a bool discriminant
//!   plus a possibly-ignored string — self-documenting at the QML call site
//!   and avoids a magic-sentinel ambiguity (could `""` or the literal word
//!   `"system"` ever collide with a real, if oddly named, catalog
//!   identifier? `unic_langid`'s BCP 47 grammar would accept `"system"` as a
//!   syntactically valid primary-language subtag, so a sentinel string was
//!   never actually safe here).
//! - `refreshSystemLocale()` — the system-locale-change trigger (spec.md:
//!   "the system-locale change (while in system mode)"). Re-reads
//!   [`crate::i18n_system_locale::detect_system_locale`] (the real
//!   `QLocale::system().bcp47Name()` seam) and feeds it to
//!   [`crate::i18n::bridge_state::TranslationBridgeState::set_detected_locale`].
//!   See "Detecting the OS-level change" below for what this invokable does
//!   and does not do.
//! - `availableLanguages()` / `currentLanguageOverride()` /
//!   `hasStaleLanguageOverride()` (task 9 of `specs/i18n/tasks.md`, the
//!   settings language picker) — the picker's data source. `availableLanguages`
//!   returns every currently registered catalog (never a synthetic
//!   `"system"` entry — the picker's own QML mints that one, since its
//!   label is itself a `tr()` lookup best done in QML per the completeness
//!   gate's own reach, see `qml/SettingsDialog.qml`) as a `QVariantList` of
//!   `{ identifier, displayName }` maps: QML sees a plain JS array of
//!   objects, consumable directly as a `ComboBox`'s `model` with
//!   `textRole`/`valueRole`. `currentLanguageOverride` returns the raw
//!   persisted override in the same `identifier` vocabulary — the literal
//!   `"system"` sentinel, or a specific catalog identifier — so the picker
//!   can preselect the right entry without ever confusing "the override is
//!   System" with "System currently resolves to pt-BR."
//!   `hasStaleLanguageOverride` answers spec.md's "Language selection"
//!   stale-override exception ("fall back to system behavior with a
//!   notice"): `true` right after construction/a settings change if the
//!   persisted override named a catalog the registry does not currently
//!   have — see `qml/SettingsDialog.qml`'s own doc for exactly where that
//!   notice surfaces.
//!
//! ## Flat, top-level placement (not nested under `i18n/`)
//!
//! This file and [`crate::i18n_system_locale`] sit at `crates/ui/src/`, not
//! inside the `i18n/` module tree their names would otherwise suggest —
//! `cxx-qt-build`'s `QmlModule` requires every `.rs` file registered with it
//! to live in one single directory (a documented `cxx-qt-build` limitation
//! working around a Qt bug,
//! <https://bugreports.qt.io/browse/QTBUG-93443>; verified by build failure
//! when this file was first placed under `src/i18n/`: "Only one directory
//! is supported per QmlModule for rust_files"). This crate's `build.rs`
//! passes both files to the same `QmlModule` as
//! `definitions_model.rs`/`connection_manager.rs`, which already occupy
//! that one directory: `src/`. The rest of the `i18n` module tree
//! ([`crate::i18n::catalog`], [`crate::i18n::resolver`],
//! [`crate::i18n::selector`], [`crate::i18n::bridge_state`]) has no
//! `cxx-qt` bridge macro of its own and is therefore never passed to
//! `cxx-qt-build` at all, so the restriction never applies to it and it
//! stays nested.
//!
//! ## QML calling convention (forward obligation for tasks 8/10)
//!
//! `bridge.tr("some-key")` matches the completeness gate's existing QML
//! scanner (`crates/ui/tests/i18n_completeness_gate.rs`'s
//! `qml_referenced_keys`/`extract_tr_calls`) exactly — nothing changes
//! there. `bridge.trWithArgs("some-key", { ... })` does **not**: that
//! scanner only recognizes the literal token sequence `tr(`, and
//! `trWithArgs(` never contains it as a contiguous substring — a real,
//! verified gap this task introduces on purpose rather than by accident,
//! since no interpolated literal key exists anywhere in this crate yet
//! (task 6 adds no QML, no `resolve`/`tr`-shaped literal call of its own).
//! Two ways forward, left to whichever task first writes a literal,
//! interpolated QML lookup (most likely task 10, possibly task 8 on the
//! Rust side — though see the completeness gate's own "Task 8" forward
//! obligation, which already expects the error mapper to call
//! `Resolver::resolve` directly, a path this gap does not touch at all):
//!
//! 1. Extend `qml_referenced_keys`/`extract_tr_calls` (and, symmetrically,
//!    the Rust scanner's `key_arg_index` match) to also recognize
//!    `trWithArgs`/`tr_with_args`, at whatever argument index each
//!    language's convention puts the key; or
//! 2. Introduce a small QML-side (or shared JS module) convenience
//!    `function tr(key, args)` that calls `bridge.tr(key)` when `args` is
//!    `undefined` and `bridge.trWithArgs(key, args)` otherwise — every real
//!    QML call site then literally reads `tr("key")` / `tr("key", {
//!    ... })`, exactly plan.md's own phrasing, and the existing gate needs
//!    no changes at all.
//!
//! This task does not decide between the two — introducing either QML or a
//! gate-scanner change is outside "bridge singleton," this task's own scope
//! line, and doing so without exercising it end to end (no QML consumes
//! this bridge yet) would be scope creep this task is not positioned to
//! validate.
//!
//! **Task 10 took option 2**: `ConnectionEditorForm.qml` and
//! `ConnectPasswordDialog.qml` each declare their own local
//! `function tr(key, args)` (the former also needs interpolation, for the
//! test-succeeded server-version message; the latter has no interpolated
//! call today but gets the same wrapper for consistency with every other
//! text binding in that file) that calls `translationBridge.tr(key)` when
//! `args` is `undefined` and `translationBridge.trWithArgs(key, args)`
//! otherwise — every real call site in both files reads uniformly as
//! `root.tr("key")` / `root.tr("key", { ... })`. Verified against the
//! gate's own scanner (`crates/ui/tests/i18n_completeness_gate.rs`'s
//! `extract_tr_calls`): the wrapper's own declaration line, `function
//! tr(key, args) {`, is preceded by a space (a word boundary) so it *does*
//! match the `tr(` token sequence, but its first non-whitespace character
//! after `(` is the identifier `k`, not a quote, so
//! `read_first_quoted_argument` returns `None` and the declaration
//! contributes no false key — the scanner's own documented "first argument
//! not immediately a quote" skip path, exercised here by a definition
//! rather than a call. No change to the gate's extraction functions was
//! needed or made.
//!
//! ## Detecting the OS-level locale change
//!
//! `refreshSystemLocale()` is the *re-resolution* primitive: call it, and
//! the bridge re-reads the real system locale and re-resolves if the caller
//! is still in system mode. What this task does **not** provide is the
//! actual OS-level *trigger* — Qt delivers a system locale change to a
//! running process as a `QEvent::LocaleChange` sent to the application
//! object, which requires either subclassing `QGuiApplication` or
//! installing an event filter on it (`qApp->installEventFilter(...)`),
//! neither of which this bridge (an ordinary `QObject`, not the application
//! object) can do to itself. Wiring that filter — a small addition to
//! `crates/app`'s composition root, calling `refreshSystemLocale()` from it
//! — is left to whichever task first makes "system" a real, user-reachable
//! choice (task 9, or app-binary wiring alongside it): this task's own
//! scope line ("App-binary wiring... belongs to later tasks unless the
//! singleton registration itself requires a minimal hook") does not
//! require it yet, since nothing calls this bridge at all before task 10's
//! QML migration. The re-resolution logic itself is fully live-switch-
//! capable and tested today ([`crate::i18n::bridge_state`]'s own tests) —
//! only the automatic OS-level trigger is deferred.
//!
//! ## Ownership: constructed once, `configure`d before use
//!
//! Exactly `DefinitionsModel`/`ConnectionManagerBridge`'s own pattern
//! (`crate::definitions_model`/`crate::connection_manager`, this crate's own
//! established precedent): `Default`-constructible (a `cxx-qt` requirement
//! for a `#[qml_element]` type) but unusable until
//! [`qobject::TranslationBridge::configure`] runs — a plain Rust method,
//! never `#[qinvokable]`, taking the already-`Arc`-shared
//! [`crate::i18n::catalog::CatalogRegistry`]/[`crate::i18n::resolver::Resolver`]
//! the composition root builds exactly once (the recorded forward
//! obligation from tasks 3/4's own cascades: "Construct exactly ONE
//! `Resolver` per process ... and share it"). No `crates/app` wiring lands
//! in this task — nothing calls `TranslationBridge::new()` outside this
//! file's own module doc description; this crate's own precedent
//! deliberately keeps real `#[qobject]` construction out of its unit-test
//! tier (`crate::definitions_model`'s own module doc: real `QObject`
//! construction is deferred to the Qt Quick Test harness / `crates/app`'s
//! composition tests), so
//! [`crate::i18n::bridge_state::TranslationBridgeState`]'s own tests are
//! this task's red/green evidence instead.
//!
//! ## Task 9: `configure` gains a persister, `crates/app` wires the singleton
//!
//! [`qobject::TranslationBridge::configure`] now takes one more parameter,
//! `persister: Arc<dyn `[`LanguageOverridePersister`]`>` — threaded straight
//! through to
//! [`crate::i18n::bridge_state::TranslationBridgeState::new`], whose own
//! module doc ("Persisting a settings-driven override change") owns the
//! full rationale for why the persistence *decision* lives in the state
//! layer, not here. This file's own job stays exactly what its top-level
//! doc already claims — "converts boundary types and bumps `revision`" —
//! `configure` converts one more boundary value (an injected trait object)
//! and nothing about `set_language_override_system`/
//! `set_language_override_specific`'s own bodies changes at all; they still
//! only decide whether to bump `revision`, exactly as before.
//!
//! Task 6's own scope line above ("No `crates/app` wiring lands in this
//! task") no longer holds as of task 9: this is the task the singleton's
//! own forward-obligation section anticipated ("whichever task first makes
//! 'system' a real, user-reachable choice") — `crates/app`'s `main.rs` now
//! constructs and `configure`s a real `TranslationBridge`, and
//! `crates/app/src/i18n_wiring.rs` implements
//! [`LanguageOverridePersister`] over the real
//! `adapter_config::JsonLanguageOverrideStore`. `available_languages`/
//! `current_language_override`/`has_stale_language_override`'s own
//! marshalling logic is factored into free functions taking
//! `&TranslationBridgeState`
//! (`available_languages_for`/`current_language_override_for`/
//! `has_stale_language_override_for`, private free functions further below
//! in this same file) precisely so this file's own established
//! precedent — no real `#[qobject]` construction in this crate's unit
//! tests — still holds for this task's own new logic too: the actual
//! `QVariant`/`QMap`/`QList` marshalling is exercised directly, the same
//! way `qvariant_map_to_fluent_args` already is, above.
//! `crates/app/src/i18n_wiring.rs`'s own tests are what exercise the real
//! `#[qobject]` end to end (mirroring `crates/app/src/composition.rs`'s own
//! precedent for exactly that exception).

use std::pin::Pin;
use std::sync::Arc;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QMetaTypeType, QString, QVariant};
use fluent::FluentArgs;

use crate::i18n::bridge_state::{LanguageOverridePersister, TranslationBridgeState};
use crate::i18n::catalog::CatalogRegistry;
use crate::i18n::resolver::Resolver;
use crate::i18n::selector::LanguageOverride;
use crate::i18n_system_locale;

/// The picker's own identifier for "follow the system locale" — the same
/// literal `setLanguageOverrideSystem`/`setLanguageOverrideSpecific` already
/// treat as unambiguous enough (see this file's own module doc, "the
/// `setLanguageOverrideSystem()` / `setLanguageOverrideSpecific(identifier)`"
/// bullet, for why a sentinel string was never fully safe here and is used
/// anyway) and `adapter-config`'s own `SYSTEM_SENTINEL` — all three layers
/// agree on this exact string.
const SYSTEM_OVERRIDE_IDENTIFIER: &str = "system";

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;

        include!("cxx-qt-lib/core/qmap/qmap_QString_QVariant.h");
        type QMap_QString_QVariant = cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>;

        include!("cxx-qt-lib/core/qlist/qlist_QVariant.h");
        type QList_QVariant = cxx_qt_lib::QList<QVariant>;
    }

    extern "RustQt" {
        /// The translation-bridge singleton — see the module doc above for
        /// the full contract.
        #[qobject]
        #[qml_element]
        #[qproperty(i32, revision, cxx_name = "revision")]
        type TranslationBridge = super::TranslationBridgeRust;

        /// Looks up `key` in the active language, falling back to English
        /// and, as a last resort, the raw key — never a blank, never a
        /// panic (`crate::i18n::resolver::Resolver::resolve`'s own
        /// contract).
        #[cxx_name = "tr"]
        #[qinvokable]
        fn tr(self: &TranslationBridge, key: &QString) -> QString;

        /// Looks up `key` with Fluent interpolation arguments from `args` —
        /// a QML object literal (`{ count: n }`) arrives here as a
        /// `QVariantMap`; see the module doc's "QML calling convention"
        /// section for why this is not simply an overload of `tr`.
        #[cxx_name = "trWithArgs"]
        #[qinvokable]
        fn tr_with_args(
            self: &TranslationBridge,
            key: &QString,
            args: &QMap_QString_QVariant,
        ) -> QString;

        /// Settings change: follow the detected system locale again.
        /// Returns whether the active catalog identifier actually changed.
        #[cxx_name = "setLanguageOverrideSystem"]
        #[qinvokable]
        fn set_language_override_system(self: Pin<&mut TranslationBridge>) -> bool;

        /// Settings change: pin the active language to `identifier`
        /// regardless of the system locale. Returns whether the active
        /// catalog identifier actually changed.
        #[cxx_name = "setLanguageOverrideSpecific"]
        #[qinvokable]
        fn set_language_override_specific(
            self: Pin<&mut TranslationBridge>,
            identifier: &QString,
        ) -> bool;

        /// Re-reads the real system locale
        /// (`crate::i18n_system_locale::detect_system_locale`) and
        /// re-resolves if still in system mode. Returns whether the active
        /// catalog identifier actually changed. See the module doc's
        /// "Detecting the OS-level locale change" section for what calls
        /// this today (nothing yet) and what will.
        #[cxx_name = "refreshSystemLocale"]
        #[qinvokable]
        fn refresh_system_locale(self: Pin<&mut TranslationBridge>) -> bool;

        /// Every currently registered catalog (never a synthetic "system"
        /// entry — see the module doc's task-9 bullet above), each a
        /// `{ identifier, displayName }` `QVariantMap`.
        #[cxx_name = "availableLanguages"]
        #[qinvokable]
        fn available_languages(self: &TranslationBridge) -> QList_QVariant;

        /// The raw persisted override, in the same `identifier` vocabulary
        /// `availableLanguages` returns: the literal `"system"` sentinel, or
        /// a specific catalog identifier.
        #[cxx_name = "currentLanguageOverride"]
        #[qinvokable]
        fn current_language_override(self: &TranslationBridge) -> QString;

        /// Whether the persisted override currently names a catalog the
        /// registry does not have (spec.md's stale-override exception).
        #[cxx_name = "hasStaleLanguageOverride"]
        #[qinvokable]
        fn has_stale_language_override(self: &TranslationBridge) -> bool;
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new, unconfigured `TranslationBridge` on the heap —
        /// see `crate::definitions_model`'s identical
        /// `definitions_model_new` for the full rationale (the composition
        /// root is the one caller outside this crate's own QML that needs
        /// an instance to `configure` before handing it to QML).
        #[cxx_name = "make_unique"]
        fn translation_bridge_new() -> UniquePtr<TranslationBridge>;
    }
}

/// The backing Rust struct for [`qobject::TranslationBridge`]. `state` is
/// `None` until [`qobject::TranslationBridge::configure`] runs — mirrors
/// `crate::definitions_model`/`crate::connection_manager`'s identical
/// pattern. `revision` is the `qproperty`'s own backing field
/// (`docs/standards/CXX-QT.md`); nothing outside
/// [`qobject::TranslationBridge::bump_revision`] ever writes it directly.
#[derive(Default)]
pub struct TranslationBridgeRust {
    state: Option<TranslationBridgeState>,
    revision: i32,
}

/// Converts a QML-supplied `QVariantMap` into Fluent's own [`FluentArgs`] —
/// the `trWithArgs`/`tr(key, args)` half of plan.md's bridge contract.
/// Supports the value shapes QML/JS actually produces for an object
/// literal's values (`{ count: 5 }`, `{ name: "Ada" }`, `{ ok: true }`): a
/// string passes through as Fluent's own `String` value; a number as
/// Fluent's `Number`; a bool is stringified (Fluent has no boolean value of
/// its own). Any other `QVariant` payload — not expected from an ordinary
/// QML object literal, but not ruled out at the type level either — is
/// silently skipped: the resulting `FluentArgs` simply lacks that key,
/// which `Resolver::resolve` already handles exactly like a caller who
/// forgot the argument (an interpolation error, reported, never a panic —
/// the resolver's own contract).
///
/// ## Why this discriminates on `QVariant::type_id()` first, never on
/// `value::<T>()`'s own success/failure
///
/// A cascade review (task 6) caught the original shape of this function —
/// `if let Some(text) = value.value::<QString>() { .. } else if let
/// Some(number) = value.value::<f64>() { .. } else if ..` — as broken:
/// `QVariant::value::<T>()` succeeds whenever Qt's own `canConvert<T>()`
/// would, not only when the variant's *stored* type actually is `T`. Qt
/// freely converts int/double/bool (and, empirically confirmed, several
/// other types) to `QString`, so the `QString` branch above silently
/// intercepted *every* numeric or bool argument — every interpolation
/// value became `FluentValue::String`, never `FluentValue::Number`, which
/// breaks CLDR plural-category selection (a `String` selector only ever
/// does literal-equality matching, never category matching, so `$count =
/// 1` always fell through to the catch-all `*[other]` variant) and Fluent's
/// `NUMBER()` formatting options (which only apply to a `Number` value).
/// Reordering the branches cannot fix this either: `QString("42")
/// .value::<f64>()` also succeeds (`canConvert<double>()` is `true` for a
/// numeric-looking string), yielding `42.0` and silently turning a string
/// argument into a number. The only correct discriminator is the
/// `QVariant`'s own *stored* type, read via [`QVariant::type_id`]
/// (`QMetaTypeType`) *before* any conversion is attempted — `value::<T>()`
/// is then only ever called once the branch below already knows the
/// conversion is meaningful, never as a trial-and-error probe.
fn qvariant_map_to_fluent_args(map: &qobject::QMap_QString_QVariant) -> FluentArgs<'static> {
    let mut args = FluentArgs::new();
    for (key, value) in map.iter() {
        let key = key.to_string();
        match value.type_id() {
            QMetaTypeType::QString => {
                if let Some(text) = value.value::<QString>() {
                    args.set(key, text.to_string());
                }
            }
            QMetaTypeType::Bool => {
                if let Some(flag) = value.value::<bool>() {
                    args.set(key, if flag { "true" } else { "false" }.to_string());
                }
            }
            // Every numeric `QMetaTypeType` QML/JS can realistically hand a
            // Q_INVOKABLE through a `QVariantMap` object-literal argument:
            // JS numbers are always IEEE754 doubles at the engine boundary
            // (`Double`), but a `QVariant` already holding a genuine `int`
            // (e.g. forwarded from a model role or another C++ call site)
            // is just as real a caller as a literal QML object — all of
            // these convert losslessly enough to `f64` for Fluent's own
            // `Number` type, which is itself `f64`-backed.
            QMetaTypeType::Int
            | QMetaTypeType::UInt
            | QMetaTypeType::LongLong
            | QMetaTypeType::ULongLong
            | QMetaTypeType::Double
            | QMetaTypeType::Float
            | QMetaTypeType::Long
            | QMetaTypeType::Short
            | QMetaTypeType::ULong
            | QMetaTypeType::UShort => {
                if let Some(number) = value.value::<f64>() {
                    args.set(key, number);
                }
            }
            _ => {
                tracing::debug!(
                    key = %key,
                    "skipping an interpolation argument whose QVariant type this bridge does \
                     not convert to a Fluent value (supported: string, number, bool)",
                );
            }
        }
    }
    args
}

/// Builds one `availableLanguages` entry: a `QVariantMap` with exactly two
/// string fields, `identifier`/`displayName` — QML sees a plain JS object
/// (`{ identifier: "...", displayName: "..." }`), directly consumable as a
/// `ComboBox` model row via `textRole`/`valueRole`.
fn language_entry(identifier: &str, display_name: &str) -> QVariant {
    let mut entry = qobject::QMap_QString_QVariant::default();
    entry.insert(
        QString::from("identifier"),
        QVariant::from(&QString::from(identifier)),
    );
    entry.insert(
        QString::from("displayName"),
        QVariant::from(&QString::from(display_name)),
    );
    QVariant::from(&entry)
}

/// [`qobject::TranslationBridge::available_languages`]'s actual logic, as a
/// free function over `&TranslationBridgeState` — see this file's own
/// module doc, "Task 9: `configure` gains a persister", for why this is
/// factored out rather than living directly on the `#[qobject]` impl below:
/// it keeps the real `QVariant`/`QMap`/`QList` marshalling exercisable
/// without constructing a real `#[qobject]` instance, exactly like
/// [`qvariant_map_to_fluent_args`] above. Every currently registered
/// catalog, in [`crate::i18n::catalog::CatalogRegistry::languages`]'s own
/// stable order; never a synthetic `"system"` entry (the module doc's
/// task-9 bullet explains why that is QML's own job).
fn available_languages_for(state: &TranslationBridgeState) -> qobject::QList_QVariant {
    let mut list = qobject::QList_QVariant::default();
    for identifier in state.registered_languages() {
        let display_name = state.catalog_display_name(identifier).unwrap_or(identifier);
        list.append_clone(&language_entry(identifier, display_name));
    }
    list
}

/// [`qobject::TranslationBridge::current_language_override`]'s actual
/// logic — see [`available_languages_for`]'s doc for why this is a free
/// function.
fn current_language_override_for(state: &TranslationBridgeState) -> QString {
    match state.current_override() {
        LanguageOverride::System => QString::from(SYSTEM_OVERRIDE_IDENTIFIER),
        LanguageOverride::Specific(identifier) => QString::from(identifier.as_str()),
    }
}

/// [`qobject::TranslationBridge::has_stale_language_override`]'s actual
/// logic — see [`available_languages_for`]'s doc for why this is a free
/// function.
fn has_stale_language_override_for(state: &TranslationBridgeState) -> bool {
    state.stale_override().is_some()
}

impl qobject::TranslationBridge {
    /// Constructs a new, unconfigured instance on the heap — see
    /// `crate::definitions_model::qobject::DefinitionsModel::new`'s
    /// identical doc for the full rationale.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::translation_bridge_new()
    }

    /// Wires this singleton to the already-`Arc`-shared registry/resolver
    /// the composition root constructs exactly once, the initial
    /// override/detected-locale pair, and the settings-picker's persistence
    /// sink (task 9 of `specs/i18n/tasks.md`; see this file's own module
    /// doc, "Task 9: `configure` gains a persister"). Plain Rust method,
    /// never exposed to QML — see `crate::definitions_model`'s "Configuring
    /// before use" section; the same rationale applies here.
    pub fn configure(
        self: Pin<&mut Self>,
        registry: Arc<CatalogRegistry>,
        resolver: Arc<Resolver>,
        override_: LanguageOverride,
        detected_locale: Option<String>,
        persister: Arc<dyn LanguageOverridePersister>,
    ) {
        self.rust_mut().state = Some(TranslationBridgeState::new(
            registry,
            resolver,
            override_,
            detected_locale,
            Some(persister),
        ));
    }

    fn state(&self) -> &TranslationBridgeState {
        self.state
            .as_ref()
            .expect("TranslationBridge::configure must be called before use")
    }

    fn state_mut(self: Pin<&mut Self>) -> &mut TranslationBridgeState {
        self.rust_mut()
            .get_mut()
            .state
            .as_mut()
            .expect("TranslationBridge::configure must be called before use")
    }

    /// Bumps `revision` by exactly one through the generated setter — never
    /// touches the backing field directly (`docs/standards/CXX-QT.md`).
    /// `wrapping_add` rather than a plain `+1`: a session lasting through
    /// more than `i32::MAX` language switches is not a real scenario this
    /// bridge needs to guard against with a panic path either way, but a
    /// silent wraparound is strictly friendlier than one.
    fn bump_revision(mut self: Pin<&mut Self>) {
        let next = self.as_ref().revision().wrapping_add(1);
        self.as_mut().set_revision(next);
    }

    pub fn tr(&self, key: &QString) -> QString {
        QString::from(&self.state().tr(&key.to_string()))
    }

    pub fn tr_with_args(&self, key: &QString, args: &qobject::QMap_QString_QVariant) -> QString {
        let fluent_args = qvariant_map_to_fluent_args(args);
        QString::from(&self.state().tr_with_args(&key.to_string(), &fluent_args))
    }

    pub fn set_language_override_system(mut self: Pin<&mut Self>) -> bool {
        let changed = self
            .as_mut()
            .state_mut()
            .set_override(LanguageOverride::System);
        if changed {
            self.as_mut().bump_revision();
        }
        changed
    }

    pub fn set_language_override_specific(mut self: Pin<&mut Self>, identifier: &QString) -> bool {
        let changed = self
            .as_mut()
            .state_mut()
            .set_override(LanguageOverride::Specific(identifier.to_string()));
        if changed {
            self.as_mut().bump_revision();
        }
        changed
    }

    pub fn refresh_system_locale(mut self: Pin<&mut Self>) -> bool {
        let detected = i18n_system_locale::detect_system_locale();
        let changed = self.as_mut().state_mut().set_detected_locale(detected);
        if changed {
            self.as_mut().bump_revision();
        }
        changed
    }

    pub fn available_languages(&self) -> qobject::QList_QVariant {
        available_languages_for(self.state())
    }

    pub fn current_language_override(&self) -> QString {
        current_language_override_for(self.state())
    }

    pub fn has_stale_language_override(&self) -> bool {
        has_stale_language_override_for(self.state())
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::sync::Arc;

    use cxx_qt_lib::{QByteArray, QVariant};
    use fluent::FluentValue;

    use super::{
        QString, available_languages_for, current_language_override_for,
        has_stale_language_override_for, qobject, qvariant_map_to_fluent_args,
    };
    use crate::i18n::bridge_state::{LanguageOverridePersister, TranslationBridgeState};
    use crate::i18n::catalog::{CatalogRegistry, ShippedCatalogSource};
    use crate::i18n::resolver::Resolver;
    use crate::i18n::selector::LanguageOverride;

    /// Builds a one-entry `QVariantMap` the same shape `tr_with_args` hands
    /// `qvariant_map_to_fluent_args` — headless: `QMap::insert`/
    /// `QVariant::from` are plain Qt Core value-type operations, no
    /// `QGuiApplication` required (verified empirically by the cascade
    /// review that flagged this test gap in the first place).
    fn map_with(key: &str, value: QVariant) -> qobject::QMap_QString_QVariant {
        let mut map = qobject::QMap_QString_QVariant::default();
        map.insert(QString::from(key), value);
        map
    }

    /// A tiny en-only registry with one plural message, for proving
    /// interpolation arguments actually reach Fluent's own CLDR
    /// plural-category selection — the strongest, most end-to-end signal
    /// that a value became a genuine `FluentValue::Number` rather than a
    /// `String` (a `String` selector never matches the `[one]` category:
    /// `fluent-bundle`'s own `FluentValue::matches` only does literal
    /// equality for a `String` selector, never CLDR category matching, so a
    /// misclassified argument always falls through to `*[other]`).
    fn plural_state() -> TranslationBridgeState {
        let registry = Arc::new(CatalogRegistry::discover(
            &[ShippedCatalogSource {
                identifier: "en".to_string(),
                source: "catalog-language-name = English\nitems = { $count ->\n    [one] Single item\n   *[other] Many items\n}\n".to_string(),
            }],
            None,
        ));
        TranslationBridgeState::new(
            registry,
            Arc::new(Resolver::new()),
            LanguageOverride::System,
            Some("en".to_string()),
            None,
        )
    }

    #[test]
    fn an_int_valued_argument_selects_the_fluent_one_plural_category() {
        // Red before the fix: QVariant::value::<QString>()'s can_convert
        // succeeds for an int (Qt coerces int -> QString), so the old
        // QString-first branch intercepted this value, turned it into
        // FluentValue::String("1"), and the plural selector fell to
        // `*[other]` ("Many items") even though $count is 1.
        let map = map_with("count", QVariant::from(&1i32));
        let args = qvariant_map_to_fluent_args(&map);
        let state = plural_state();

        assert_eq!(state.tr_with_args("items", &args), "Single item");
    }

    #[test]
    fn a_double_valued_argument_selects_the_fluent_one_plural_category() {
        let map = map_with("count", QVariant::from(&1.0f64));
        let args = qvariant_map_to_fluent_args(&map);
        let state = plural_state();

        assert_eq!(state.tr_with_args("items", &args), "Single item");
    }

    #[test]
    fn a_bool_valued_argument_becomes_the_stringified_convention() {
        let map = map_with("ok", QVariant::from(&true));
        let args = qvariant_map_to_fluent_args(&map);

        assert_eq!(
            args.get("ok"),
            Some(&FluentValue::String(Cow::Borrowed("true")))
        );
    }

    #[test]
    fn a_string_valued_argument_stays_a_fluent_string() {
        let map = map_with("name", QVariant::from(&QString::from("Ada")));
        let args = qvariant_map_to_fluent_args(&map);

        assert_eq!(
            args.get("name"),
            Some(&FluentValue::String(Cow::Borrowed("Ada")))
        );
    }

    #[test]
    fn a_numeric_looking_string_stays_a_fluent_string_not_a_number() {
        // The regression guard the cascade review named explicitly:
        // reordering the old branches (checking f64/bool before QString)
        // would have "fixed" the int/double/bool cases while silently
        // breaking this one, since `QVariant::value::<f64>()`'s
        // `can_convert` also succeeds for a numeric-looking QString and
        // yields `0.0` for a non-numeric one. Discriminating on the
        // QVariant's own stored type (`QMetaTypeType`) up front, before any
        // conversion is attempted, is what keeps this case correct.
        let map = map_with("code", QVariant::from(&QString::from("42")));
        let args = qvariant_map_to_fluent_args(&map);

        assert_eq!(
            args.get("code"),
            Some(&FluentValue::String(Cow::Borrowed("42")))
        );
    }

    #[test]
    fn an_unsupported_qvariant_type_is_silently_skipped() {
        let map = map_with("weird", QVariant::from(&QByteArray::default()));
        let args = qvariant_map_to_fluent_args(&map);

        assert_eq!(args.get("weird"), None);
    }

    const EN: &str = "catalog-language-name = English\n";
    const PT_BR: &str = "catalog-language-name = Português (Brasil)\n";

    fn shipped(identifier: &str, source: &str) -> ShippedCatalogSource {
        ShippedCatalogSource {
            identifier: identifier.to_string(),
            source: source.to_string(),
        }
    }

    fn state_with(
        sources: &[(&str, &str)],
        override_: LanguageOverride,
        detected_locale: Option<&str>,
        persister: Option<Arc<dyn LanguageOverridePersister>>,
    ) -> TranslationBridgeState {
        let sources: Vec<_> = sources
            .iter()
            .map(|(identifier, source)| shipped(identifier, source))
            .collect();
        let registry = Arc::new(CatalogRegistry::discover(&sources, None));
        TranslationBridgeState::new(
            registry,
            Arc::new(Resolver::new()),
            override_,
            detected_locale.map(str::to_string),
            persister,
        )
    }

    /// Reads one `identifier`/`displayName` field back out of a
    /// [`language_entry`]-shaped `QVariant` — the inverse of what
    /// [`available_languages_for`] builds, so a test can assert on the
    /// entries it produces without hand-decoding a `QVariantMap` inline
    /// every time.
    fn entry_field(entry: &QVariant, field: &str) -> String {
        let map = entry
            .value::<qobject::QMap_QString_QVariant>()
            .expect("an availableLanguages entry must be a QVariantMap");
        map.get(&QString::from(field))
            .expect("field must be present")
            .value::<QString>()
            .expect("field must be a QString")
            .to_string()
    }

    #[test]
    fn available_languages_lists_every_registered_catalog_by_its_own_display_name() {
        let state = state_with(
            &[("en", EN), ("pt-BR", PT_BR)],
            LanguageOverride::System,
            Some("en"),
            None,
        );

        let languages = available_languages_for(&state);

        assert_eq!(languages.len(), 2);
        let first = languages.get(0).expect("first entry");
        assert_eq!(entry_field(first, "identifier"), "en");
        assert_eq!(entry_field(first, "displayName"), "English");
        let second = languages.get(1).expect("second entry");
        assert_eq!(entry_field(second, "identifier"), "pt-BR");
        assert_eq!(entry_field(second, "displayName"), "Português (Brasil)");
    }

    #[test]
    fn available_languages_never_includes_a_synthetic_system_entry() {
        let state = state_with(&[("en", EN)], LanguageOverride::System, Some("en"), None);

        let languages = available_languages_for(&state);

        assert_eq!(
            languages.len(),
            1,
            "only the one real catalog, no \"system\" row"
        );
        assert_eq!(entry_field(languages.get(0).unwrap(), "identifier"), "en");
    }

    #[test]
    fn current_language_override_reports_the_system_sentinel_for_system_mode() {
        let state = state_with(
            &[("en", EN), ("pt-BR", PT_BR)],
            LanguageOverride::System,
            Some("pt-BR"),
            None,
        );

        assert_eq!(current_language_override_for(&state).to_string(), "system");
    }

    #[test]
    fn current_language_override_reports_the_specific_identifier_verbatim() {
        let state = state_with(
            &[("en", EN), ("pt-BR", PT_BR)],
            LanguageOverride::Specific("pt-BR".to_string()),
            Some("en"),
            None,
        );

        assert_eq!(current_language_override_for(&state).to_string(), "pt-BR");
    }

    #[test]
    fn has_stale_language_override_is_false_for_a_live_override() {
        let state = state_with(
            &[("en", EN), ("pt-BR", PT_BR)],
            LanguageOverride::Specific("pt-BR".to_string()),
            Some("en"),
            None,
        );

        assert!(!has_stale_language_override_for(&state));
    }

    #[test]
    fn has_stale_language_override_is_true_when_the_persisted_catalog_is_gone() {
        let state = state_with(
            &[("en", EN), ("pt-BR", PT_BR)],
            LanguageOverride::Specific("fr".to_string()),
            Some("en"),
            None,
        );

        assert!(has_stale_language_override_for(&state));
    }
}
