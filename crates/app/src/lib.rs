//! Library surface for the `app` package (`specs/reverse-engineering/
//! tasks.md` task 23): every module the composition root needs, plus the
//! testable bootstrap seam ([`bootstrap`]) itself. `src/main.rs` is now a
//! thin binary entry point over [`bootstrap::bootstrap`] — see that
//! module's own doc for the full startup-sequence rationale (moved here
//! verbatim from `main.rs`'s own module doc, which previously carried the
//! entire sequence inline since there was no separate library target to
//! host it in).
//!
//! ## Why a library target at all
//!
//! Before this task, `crates/app` was a binary-only package: `main()`
//! constructed every adapter/bridge/QObject inline and drove `app.exec()`
//! in one un-splittable function, with no seam a `#[test]` could call
//! short of the blocking event loop itself — there was no
//! `crates/app/tests/` directory (task 23's own brief: "There is currently
//! no `crates/app/tests/` directory and no testable seam exposed short of
//! `app.exec()`"). Rust's own `tests/*.rs` integration-test mechanism links
//! against a package's *library* target exclusively — a binary-only
//! package exposes nothing a `tests/` file can `use`. Adding this
//! `src/lib.rs` is the standard, minimal fix (an ordinary "binary + library
//! in one package" layout, no new crate): every module below moves from a
//! private `mod` declared inside `main.rs` to a `pub mod` declared here,
//! `main.rs` becomes a thin `use app::bootstrap; fn main() { ... }` wrapper
//! depending on this library the same way `crates/app/tests/*.rs` now can,
//! and every existing `#[cfg(test)]` unit-test module colocated in these
//! files (`composition.rs`, `locale_change_filter.rs`, `telemetry.rs`)
//! keeps working completely unchanged — only the *root* `mod` declaration
//! moved, never the files' own contents.
//!
//! `crates/app/build.rs`'s `CxxQtBuilder` file list (`src/qobject_variant.rs`,
//! `src/locale_change_filter.rs`) is unaffected by this move: `cxx-qt-build`
//! parses those exact source files for their own `#[cxx_qt::bridge]`
//! modules regardless of which Rust target (`lib` or `bin`) declares them
//! via `mod`, and the compiled C++ glue links into the final `app` binary
//! either way — through the library target now, since that is the one
//! `pub mod`-declaring them, with the binary target depending on the
//! library target exactly as any ordinary bin-plus-lib package's binary
//! depends on its own library.
pub mod bootstrap;
pub mod composition;
pub mod i18n_wiring;
pub mod layout_jobs;
pub mod locale_change_filter;
pub mod project_service;
pub mod project_wiring;
pub mod qobject_variant;
pub mod recent_projects;
pub mod telemetry;
