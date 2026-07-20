//! UI-side internationalization (ADR-012: key-based Fluent catalogs
//! resolved in Rust). Nothing in this module tree depends on `cxx-qt` or
//! `cxx` — like [`crate::view_model`], it is unit-testable exactly as
//! `crates/core` itself is (docs/standards/TESTING.md), with no QML engine
//! and no `QGuiApplication`.
//!
//! ## Layout
//!
//! - [`catalog`] — the catalog registry (task 2 of `specs/i18n/tasks.md`):
//!   discovers shipped and drop-in `.ftl` catalogs, validates each against
//!   `docs/reference/translations.md`'s two validation-failure modes, and
//!   registers the survivors by language identifier. Read this module
//!   first — every later i18n task is built on top of
//!   [`catalog::CatalogRegistry`].
//!
//! - [`selector`] — the language selector (task 3 of
//!   `specs/i18n/tasks.md`): combines the persisted override ("system" or a
//!   specific language, taken as a plain input value — persistence itself
//!   is task 7's job) with the detected system locale (also a plain input
//!   value — real `QLocale::system` wiring is task 6's job) to resolve which
//!   [`catalog::CatalogRegistry`]-registered catalog becomes active.
//!
//! - [`resolver`] — the fallback-chain resolver (task 4 of
//!   `specs/i18n/tasks.md`): given a [`catalog::CatalogRegistry`] and the
//!   [`selector::ResolvedLanguage::identifier`] the selector chose, turns
//!   a message key (plus optional Fluent interpolation arguments) into
//!   user-visible text — active-then-English, once-per-key
//!   fallback/missing-everywhere reporting, raw-key last resort, and
//!   interpolation-error safety.
//!
//! - [`error_mapping`] — the error-code → message-key mapper (task 8 of
//!   `specs/i18n/tasks.md`): turns each of `crates/core`'s typed error
//!   enums into an `error-*` message key, plus the unmapped-code generic
//!   fallback path (spec.md's "Core error mapping" FR and exception). No
//!   `cxx-qt`/`cxx` dependency of its own, exactly like [`catalog`],
//!   [`resolver`], and [`selector`] above — read that module's own doc for
//!   the full mapping list and its i18n-completeness-gate coverage
//!   mechanism.
//!
//! The completeness gate (task 5) lives in `crates/ui/tests/`, not here (an
//! integration test over this whole crate's `src`/`qml` trees, per its own
//! module doc). Task 6 adds [`bridge_state`] below plus two flat, top-level
//! sibling modules of this tree rather than nested ones —
//! `crate::i18n_bridge` (the actual `cxx-qt` bridge,
//! `crate::i18n_bridge::qobject::TranslationBridge`) and
//! `crate::i18n_system_locale` (the real `QLocale::system().bcp47Name()`
//! detection seam [`selector`]'s own module doc names as this task's job).
//! Both had to move out of this directory: `cxx-qt-build`'s `QmlModule`
//! requires every `.rs` file it registers to live in one single directory
//! (a documented limitation working around a Qt bug,
//! <https://bugreports.qt.io/browse/QTBUG-93443>), and this crate's
//! `build.rs` already registers `definitions_model.rs`/`connection_manager.rs`
//! from `src/` directly — see `crate::i18n_bridge`'s own module doc for the
//! full rationale. [`bridge_state`] itself has no `cxx-qt` bridge macro, so
//! it is never passed to `cxx-qt-build` and stays nested here, right next to
//! [`catalog`]/[`resolver`]/[`selector`]:
//!
//! - [`bridge_state`] — the pure-Rust state
//!   ([`bridge_state::TranslationBridgeState`]) behind the bridge singleton:
//!   composes [`catalog::CatalogRegistry`]/[`resolver::Resolver`]/
//!   [`selector::resolve_active_language`] into live-switchable
//!   `tr(key)`/`tr(key, args)` lookups. No `cxx-qt`/`cxx` dependency of its
//!   own — this task's own red/green evidence lives in its unit tests,
//!   exactly like [`catalog`]/[`resolver`]/[`selector`] above.

pub mod bridge_state;
pub mod catalog;
pub mod error_mapping;
pub mod resolver;
pub mod selector;
