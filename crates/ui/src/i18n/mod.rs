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
//! Later tasks add sibling modules here, in `specs/i18n/tasks.md` order:
//! a language selector (task 3), a fallback-chain resolver (task 4), the
//! completeness gate (task 5), and the `cxx-qt` bridge singleton (task 6,
//! the first piece of this tree that does depend on Qt). None of that
//! exists yet.

pub mod catalog;
