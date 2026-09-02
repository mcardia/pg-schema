//! `ddl` — the ADR-009 in-house diff/DDL engine in the pure domain core.
//!
//! This task (`specs/ddl-generation/tasks.md` task 1) lands the typed
//! change-set vocabulary ([`ChangeSet`], [`Change`], [`ChangeOp`],
//! [`EntityIdentity`]) and a callable [`diff`] skeleton. Pairwise
//! comparison per entity family, rename-vs-drop+add identity handling,
//! selection filtering, topological ordering, emitters, and the warnings
//! channel are later tasks. Both stages stay pure functions — no I/O
//! (ADR-003, ADR-009).

mod change;

pub use crate::editing::{EntityKind, EntityRefError};
pub use change::{Change, ChangeOp, ChangeSet, DdlEngine, EntityIdentity, diff};
