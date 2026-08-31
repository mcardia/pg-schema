//! Project storage adapter: canonical, schema-validated read/write of the
//! JSON project directory with atomic saves (ADR-007).
//!
//! [`save_project`] implements the atomic multi-file write protocol
//! (`specs/project-save-load/tasks.md` task 10; its own module docs in
//! `save.rs`) and, as of task 11, its dedicated not-writable/disk-full
//! error-path hardening (`save.rs`'s own test module: "Not-writable"/
//! "Disk-full" sections). [`load_project`] implements directory
//! reading and its own dedicated error-path hardening — partial-
//! directory reads, the third of task 11's three error classes — its
//! own module docs in `load.rs`.

mod load;
mod save;

pub use load::{LoadProjectError, load_project};
pub use save::{SaveProjectError, save_project};
