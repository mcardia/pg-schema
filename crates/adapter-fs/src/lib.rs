//! Project storage adapter: canonical, schema-validated read/write of the
//! JSON project directory with atomic saves (ADR-007).
//!
//! [`save_project`] implements the atomic multi-file write protocol
//! (`specs/project-save-load/tasks.md` task 10; its own module docs in
//! `save.rs`). Directory reading and its dedicated error-path hardening
//! (not-writable, disk-full, partial-directory reads) are task 11's,
//! not yet built.

mod save;

pub use save::{SaveProjectError, save_project};
