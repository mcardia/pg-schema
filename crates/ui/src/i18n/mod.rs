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
//! Later tasks add sibling modules here, in `specs/i18n/tasks.md` order:
//! the completeness gate (task 5) and the `cxx-qt` bridge singleton
//! (task 6, the first piece of this tree that does depend on Qt). Neither
//! exists yet.

pub mod catalog;
pub mod resolver;
pub mod selector;
