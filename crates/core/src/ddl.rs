//! `ddl` — the ADR-009 in-house diff/DDL engine in the pure domain core.
//!
//! Pairwise comparison of every FR-002 entity type produces a typed
//! [`ChangeSet`], with rename-vs-drop+add identity handling and its
//! drop+add ambiguity [`Warning`]s; [`filter_selection`] narrows a full
//! generation's set to a [`Scope`], naming what it assumes to exist, or
//! refuses an [`EmptyScope`]; [`order`](fn@order) sorts it topologically over
//! the cross-reference graph of its two models, breaking a cycle with
//! [`DeferredClosing`]s or naming it in an [`OrderingError`]; [`emit`](fn@emit)
//! renders the ordered set as PostgreSQL 14+ DDL text, the creates, alters,
//! and drops of every entity kind; [`assemble`] gathers that script and
//! every [`Warning`] of the generation into a [`GenerationResult`], whose
//! saved file carries the warnings as a comment header. Both stages stay
//! pure functions — no I/O (ADR-003, ADR-009).

mod change;
mod emit;
mod order;
mod selection;
mod warnings;

pub use crate::editing::{EntityKind, EntityRefError};
pub use change::{
    Change, ChangeOp, ChangeSet, DdlEngine, EntityIdentity, Warning, WarningKind, diff,
};
pub use emit::emit;
pub use order::{DeferredClosing, OrderingError, order};
pub use selection::{EmptyScope, Scope, filter_selection};
pub use warnings::{GenerationResult, assemble};
