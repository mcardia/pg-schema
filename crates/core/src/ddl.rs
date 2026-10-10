//! `ddl` — the ADR-009 in-house diff/DDL engine in the pure domain core.
//!
//! Pairwise comparison of every FR-002 entity type produces a typed
//! [`ChangeSet`], with rename-vs-drop+add identity handling and its
//! drop+add ambiguity [`Warning`]s; [`order`](fn@order) sorts it topologically over
//! the cross-reference graph of its two models, breaking a cycle with
//! [`DeferredClosing`]s or naming it in an [`OrderingError`]; [`emit`](fn@emit)
//! renders the ordered set as PostgreSQL 14+ DDL text, so far the creates
//! of schemas, tables, and columns. Selection filtering, the other
//! emitters, and the rest of the warnings channel are later tasks. Both
//! stages stay pure functions — no I/O (ADR-003, ADR-009).

mod change;
mod emit;
mod order;

pub use crate::editing::{EntityKind, EntityRefError};
pub use change::{
    Change, ChangeOp, ChangeSet, DdlEngine, EntityIdentity, Warning, WarningKind, diff,
};
pub use emit::emit;
pub use order::{DeferredClosing, OrderingError, order};
