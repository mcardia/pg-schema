//! `ddl` — the ADR-009 in-house diff/DDL engine in the pure domain core.
//!
//! Pairwise comparison of every FR-002 entity type produces a typed
//! [`ChangeSet`], with rename-vs-drop+add identity handling and its
//! drop+add ambiguity [`Warning`]s. Selection filtering, topological
//! ordering, emitters, and the rest of the warnings channel are later
//! tasks. Both stages stay pure functions — no I/O (ADR-003, ADR-009).

mod change;

pub use crate::editing::{EntityKind, EntityRefError};
pub use change::{
    Change, ChangeOp, ChangeSet, DdlEngine, EntityIdentity, Warning, WarningKind, diff,
};
