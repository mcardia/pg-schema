//! Pure-Rust logic behind the undo/redo `cxx-qt` bridge
//! (`crate::undo_bridge`, `specs/undo-history/tasks.md` task 5): wraps
//! `pg_schema_core::history::History<WorkspaceState>` (ADR-011's capped
//! snapshot history, instantiated here with the paired
//! `pg_schema_core::workspace_state::WorkspaceState` placeholder — task 3)
//! and turns an undo/redo move into the stamp-diff payload the bridge
//! emits, or `None` for a no-op. Nothing here depends on `cxx-qt`/Qt — it
//! is unit-testable exactly like `crate::view_model`/
//! `crate::i18n::bridge_state` (docs/standards/TESTING.md: "Prefer testing
//! the bridge's Rust-side logic directly ... without a full Qt app where
//! possible").
//!
//! ## The diff is core's, never re-derived here
//!
//! [`UndoHistoryState::undo`]/[`UndoHistoryState::redo`] compute the
//! change-emission payload by calling
//! `pg_schema_core::workspace_state::WorkspaceState::changed_since` on the
//! outgoing state (the entry `History::current` pointed at *before* the
//! move) against the incoming one (the entry the move lands on) — the
//! exact "diff the outgoing state ... against the incoming state" sequence
//! `pg_schema_core::workspace_state`'s own module doc names as "the
//! integration proof tying the two together the way the task-5 ui bridge
//! will." This module owns no diffing logic of its own; it only decides
//! *when* to call `changed_since` (on an actual move) and *when not to* (a
//! no-op at the bottom/top, per spec.md's "the UI never offers it").

use pg_schema_core::history::History;
use pg_schema_core::workspace_state::{WorkspaceState, WorkspaceStateDiff};

/// Backs the undo/redo bridge (`crate::undo_bridge::UndoHistoryBridgeRust`):
/// owns the `History<WorkspaceState>` and turns a move into a
/// [`WorkspaceStateDiff`] only when the move actually happened.
#[derive(Debug, Default)]
pub struct UndoHistoryState {
    history: History<WorkspaceState>,
}

impl UndoHistoryState {
    /// An empty history: nothing to undo or redo.
    pub fn new() -> Self {
        Self::default()
    }

    /// See `pg_schema_core::history::History::can_undo`.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// See `pg_schema_core::history::History::can_redo`.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Commits `state` as the new current snapshot — spec.md "committing a
    /// change pushes a new entry": discards any redo branch, evicts at the
    /// cap (`pg_schema_core::history::History::push`'s own contract,
    /// unchanged here).
    pub fn commit(&mut self, state: WorkspaceState) {
        self.history.push(state);
    }

    /// The cursor's current snapshot, if any entry has been committed.
    pub fn current(&self) -> Option<&WorkspaceState> {
        self.history.current()
    }

    /// Moves one step back. `None` at the bottom — a no-op, per spec.md's
    /// "the UI never offers it": `can_undo()` was already `false`, the
    /// cursor does not move, and no diff is computed. `Some(diff)` on an
    /// actual move: the outgoing state (current before the move) diffed
    /// against the incoming one (current after) — see the module doc.
    pub fn undo(&mut self) -> Option<WorkspaceStateDiff> {
        self.restore(History::undo)
    }

    /// Moves one step forward — see [`Self::undo`]'s doc; symmetric at the
    /// top.
    pub fn redo(&mut self) -> Option<WorkspaceStateDiff> {
        self.restore(History::redo)
    }

    /// Shared undo/redo shape: capture the outgoing entry, attempt the
    /// move, and diff only if it actually happened. `move_cursor` is
    /// `History::undo`/`History::redo`, passed in by the two callers above
    /// so this no-op guard lives in exactly one place.
    fn restore(
        &mut self,
        move_cursor: impl FnOnce(&mut History<WorkspaceState>) -> Option<&WorkspaceState>,
    ) -> Option<WorkspaceStateDiff> {
        // The `outgoing` clone is borrow-checker-forced (it must outlive the
        // `&mut self.history` borrow `move_cursor` takes next); `incoming`
        // needs no clone of its own — `changed_since(&self, &previous)`
        // takes `&self` and returns an owned `WorkspaceStateDiff`, so the
        // `&WorkspaceState` `move_cursor` yields is enough on its own.
        let outgoing = self.history.current()?.clone();
        Some(move_cursor(&mut self.history)?.changed_since(&outgoing))
    }

    /// ADR-011's reset-on-sync: clears the history and makes the current
    /// entry the new baseline — see
    /// `pg_schema_core::history::History::reset_to_baseline`.
    pub fn reset_to_baseline(&mut self) {
        self.history.reset_to_baseline();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::workspace_state::{AggregateId, LayoutVersion, ModelVersion, Stamp};

    /// Builds a [`WorkspaceState`] from plain `(id, stamp)` pairs — mirrors
    /// `pg_schema_core::workspace_state`'s own test helper of the same
    /// shape.
    fn state(model_stamps: &[(&str, u64)], layout_stamps: &[(&str, u64)]) -> WorkspaceState {
        let model = model_stamps
            .iter()
            .fold(ModelVersion::new(), |v, (id, stamp)| {
                v.set(AggregateId::new(*id), Stamp::new(*stamp))
            });
        let layout = layout_stamps
            .iter()
            .fold(LayoutVersion::new(), |v, (id, stamp)| {
                v.set(AggregateId::new(*id), Stamp::new(*stamp))
            });
        WorkspaceState { model, layout }
    }

    #[test]
    fn a_fresh_history_can_undo_and_can_redo_are_both_false() {
        let history = UndoHistoryState::new();

        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn a_single_commit_leaves_can_undo_and_can_redo_false() {
        let mut history = UndoHistoryState::new();

        history.commit(state(&[("t1", 1)], &[]));

        assert!(!history.can_undo(), "nothing precedes the only entry");
        assert!(!history.can_redo(), "nothing follows the only entry");
    }

    #[test]
    fn a_second_commit_makes_can_undo_true() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[]));

        history.commit(state(&[("t1", 2)], &[]));

        assert!(history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn undo_on_an_empty_history_is_a_no_op() {
        let mut history = UndoHistoryState::new();

        assert_eq!(history.undo(), None);
    }

    #[test]
    fn undo_after_a_single_commit_is_a_no_op() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[]));

        assert_eq!(history.undo(), None);
        assert!(!history.can_undo(), "the no-op must not move the cursor");
    }

    #[test]
    fn redo_at_the_top_is_a_no_op() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[]));
        history.commit(state(&[("t1", 2)], &[]));

        assert_eq!(history.redo(), None);
    }

    #[test]
    fn undo_after_two_commits_reports_the_diff_between_the_two_states() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[("n1", 1)]));
        history.commit(state(&[("t1", 2)], &[("n1", 1)])); // only the model bumped

        let diff = history.undo().expect("a second entry exists to undo onto");

        assert_eq!(
            diff.model,
            std::collections::BTreeSet::from([AggregateId::new("t1")])
        );
        assert!(
            diff.layout.is_empty(),
            "the layout aggregate was never touched"
        );
    }

    #[test]
    fn each_undo_diffs_against_the_immediately_adjacent_entry_not_the_baseline() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[("n1", 1)])); // A
        history.commit(state(&[("t1", 2)], &[("n1", 1)])); // B: model bumped
        history.commit(state(&[("t1", 2)], &[("n1", 2)])); // C: layout bumped

        // C -> B: only the layout aggregate must be reported, proving this
        // undo diffed against B (the immediately preceding entry), not A.
        let diff_c_to_b = history.undo().unwrap();
        assert!(diff_c_to_b.model.is_empty());
        assert_eq!(
            diff_c_to_b.layout,
            std::collections::BTreeSet::from([AggregateId::new("n1")])
        );

        // B -> A: only the model aggregate must be reported.
        let diff_b_to_a = history.undo().unwrap();
        assert_eq!(
            diff_b_to_a.model,
            std::collections::BTreeSet::from([AggregateId::new("t1")])
        );
        assert!(diff_b_to_a.layout.is_empty());
    }

    #[test]
    fn redo_after_undo_reports_the_forward_diff() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[]));
        history.commit(state(&[("t1", 2)], &[]));
        history.undo();

        let diff = history.redo().expect("the redo branch is still live");

        assert_eq!(
            diff.model,
            std::collections::BTreeSet::from([AggregateId::new("t1")])
        );
    }

    #[test]
    fn commit_after_undo_discards_the_redo_branch() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[]));
        history.commit(state(&[("t1", 2)], &[]));
        history.undo();

        history.commit(state(&[("t1", 3)], &[]));

        assert_eq!(
            history.redo(),
            None,
            "the discarded redo branch must not resurface"
        );
    }

    #[test]
    fn everything_differs_reports_every_aggregate_in_both_model_and_layout() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1), ("t2", 1)], &[("n1", 1)]));
        history.commit(state(&[("t1", 2), ("t2", 2)], &[("n1", 2)]));

        let diff = history.undo().unwrap();

        assert_eq!(
            diff.model,
            std::collections::BTreeSet::from([AggregateId::new("t1"), AggregateId::new("t2")])
        );
        assert_eq!(
            diff.layout,
            std::collections::BTreeSet::from([AggregateId::new("n1")])
        );
    }

    #[test]
    fn reset_to_baseline_disables_both_can_undo_and_can_redo() {
        let mut history = UndoHistoryState::new();
        history.commit(state(&[("t1", 1)], &[]));
        history.commit(state(&[("t1", 2)], &[]));

        history.reset_to_baseline();

        assert!(!history.can_undo(), "ADR-011: undo unavailable after reset");
        assert!(!history.can_redo(), "ADR-011: redo unavailable after reset");
        assert_eq!(history.undo(), None);
    }

    #[test]
    fn reset_to_baseline_on_an_empty_history_is_a_no_op() {
        let mut history = UndoHistoryState::new();

        history.reset_to_baseline();

        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }
}
