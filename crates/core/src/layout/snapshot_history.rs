//! Snapshot/undo integration for diagram-layout arrangements
//! (`specs/diagram-layout/tasks.md` task 13): a dedicated
//! `History<LayoutSnapshot>` service so that a table move or a reset
//! becomes real, restorable undo history — spec.md's Undo integration
//! functional requirement, verbatim: "Table moves and resets are captured
//! as ADR-011 snapshots; undo restores the previous arrangement."
//!
//! ## Why a dedicated history, not `History<WorkspaceState>`
//!
//! The undo-history feature already instantiates ADR-011's generic
//! `crate::history::History<T>` once, at `T =
//! crate::workspace_state::WorkspaceState` (`crate::workspace_state`,
//! wired to QML by `pg_schema_ui::undo_bridge`/`undo_state`, shipped and
//! working — Ctrl+Z/Ctrl+Shift+Z already move a cursor through it). This
//! module deliberately does **not** reuse that instance, because it
//! cannot carry what this task needs restored. `crate::workspace_state`'s
//! own module doc says so explicitly: `WorkspaceState`/`ModelVersion`/
//! `LayoutVersion` are "explicitly a placeholder (tasks.md task 3)", and
//! their shared `AggregateVersion` carries *only* "per-aggregate version
//! stamps" — a `BTreeMap<AggregateId, Stamp>` — "never the actual DATA
//! those aggregates carry" (that module's own words). Its
//! `changed_since` is, by that same doc's own "Consumer contract", "a
//! pure equality check on recorded stamps, not on the aggregates' actual
//! content". `pg_schema_ui::undo_state`'s own module doc confirms the
//! consequence at the bridge: "This module owns no diffing logic of its
//! own" — `UndoHistoryState::undo`/`redo` hand back a
//! `WorkspaceStateDiff` (which *ids* changed), never a restored position.
//! So `History<WorkspaceState>` today answers "did diagram-layout's
//! aggregates change, and which ones" — it has no real position, no
//! `userOwned` marker, and no `LayoutMode` flag to hand back on undo,
//! because it was never given any to store in the first place. Building
//! this task's undo directly on top of it would therefore not satisfy
//! spec.md's own acceptance criterion ("the previous arrangement is
//! restored") at all — there is no arrangement data in that stack to
//! restore.
//!
//! Reconciling `WorkspaceState`/`AggregateVersion` with real model and
//! layout data ("re-instantiated with the real types by reverse-
//! engineering integration", that module's own words) is undo-history's
//! own task 7 — deliberately left open pending the workspace-shell
//! wiring, per an explicit operator ruling recorded in `AGENTS.md` and
//! `RESUME.md`. This module does not reopen or complete that decision; it
//! solves this task's own, narrower spec.md obligation — moves and resets
//! snapshotted, undo restores the arrangement — on data this feature
//! already owns outright.
//!
//! ## Reuse, not reimplementation
//!
//! [`LayoutHistory`] adds no undo/redo mechanics of its own. Every method
//! is a thin, same-shape delegation to `crate::history::History`
//! (ADR-011's own generic capped-vector-plus-cursor container — push,
//! undo, redo, cap eviction, redo-branch discard on push, and
//! `reset_to_baseline` are all already built and independently tested by
//! `crate::history`'s own test suite; nothing here re-derives any of it),
//! instantiated with `T = `[`LayoutSnapshot`] (task 11's real,
//! data-carrying type: every node's [`super::store::NodePosition`] —
//! position plus its `userOwned` marker — and the model's one
//! [`LayoutMode`] flag). Because `LayoutSnapshot` derives `Clone` +
//! `PartialEq` already (task 11), `History<LayoutSnapshot>` satisfies
//! itself with no further bound needed here.
//!
//! [`LayoutHistory`]'s own method names deliberately match
//! `pg_schema_ui::undo_state::UndoHistoryState`'s established shape
//! (`commit`/`undo`/`redo`/`can_undo`/`can_redo`/`reset_to_baseline`) —
//! the same contract at a different `T`, restoring real data here instead
//! of computing a stamp diff there.
//!
//! ## What produces the snapshots this service stores
//!
//! Both events spec.md names as snapshot-producing already yield a
//! complete, self-contained [`LayoutSnapshot`] value from existing task
//! 11/12 machinery, before this module is ever involved:
//!
//! - **A table move**: a drag updates one node's entry via
//!   [`LayoutSnapshot::set_position`] with `userOwned = true` (spec.md:
//!   "those positions become user-owned") — the caller has a new, whole
//!   snapshot in hand once the drag settles.
//! - **A reset**: spec.md's Reset to automatic — "On-demand full
//!   re-layout ... the result is undoable" — needs
//!   [`super::mode_policy::apply_layout_mode`]'s [`LayoutMode::
//!   Automatic`] branch to actually run, and that branch's own contract
//!   is to hand back a brand-new [`LayoutSnapshot`] with every position
//!   recomputed and every `userOwned` marker cleared — a shape task 12's
//!   own test suite already exercises directly. Getting there is not
//!   automatic, though: that function treats an empty `changes` list as
//!   a hard, unconditional no-op regardless of `graph` or the stored
//!   mode (that module's own docs), so a pure on-demand reset — carrying
//!   no model change of its own — needs a non-empty `changes` list, or
//!   some other future adaptation, to actually reach the Automatic
//!   branch rather than silently getting the unchanged snapshot back.
//!   Wiring an actual on-demand reset trigger through to that call
//!   correctly is a detail for whatever future integration point
//!   (plausibly task 22's UI reset-confirmation flow) decides how to
//!   invoke it — this module only needs a finished [`LayoutSnapshot`]
//!   handed to it via [`LayoutHistory::commit`], regardless of which
//!   exact call path produced it.
//!
//! This module's own job starts only once one of those values exists:
//! [`LayoutHistory::commit`] is the single entry point either event
//! calls, and [`LayoutHistory::undo`]/[`LayoutHistory::redo`] hand the
//! exact prior/next [`LayoutSnapshot`] straight back — genuine
//! restoration, not a diff a caller must apply.
//!
//! ## What this module is deliberately not
//!
//! - **Not wired into `History<WorkspaceState>` or the UI undo bridge.**
//!   A layout undo through [`LayoutHistory`] does not (today) bump any
//!   [`crate::workspace_state::LayoutVersion`] stamp, so
//!   `pg_schema_ui::undo_bridge`'s Ctrl+Z does not yet know to refresh a
//!   diagram view-model from it. Making the two stacks agree — most
//!   plausibly by having whatever commits here also advance the paired
//!   `LayoutVersion` stamp once `WorkspaceState` carries real layout
//!   identity — is future integration work for undo-history's own task 7
//!   or a later diagram-layout/`app` task, not this one: spec.md's own
//!   acceptance criterion only asks that "a table move or a reset ...
//!   undo[es] ... the previous arrangement", which this module already
//!   delivers completely and correctly on its own terms, independent of
//!   whether any other stack has been told about it yet.
//! - **Not the trigger.** Deciding that a move or a reset happened, and
//!   calling [`LayoutHistory::commit`] in response, is a future
//!   integration point (plausibly `app`/`ui` wiring) — mirrors
//!   [`super::mode_policy`]'s own "Not the trigger itself" scope note for
//!   the identical reason.
//! - **Not the live-sync reset trigger.** [`LayoutHistory::
//!   reset_to_baseline`] only exposes the mechanism
//!   (`crate::history::History::reset_to_baseline`); *deciding* a sync
//!   completed and calling it is out of scope here, matching spec.md's
//!   own exception ("Undo history reset on live sync (ADR-011):
//!   arrangements before the sync point are no longer undoable") without
//!   this module needing to know what a sync is.

use super::store::LayoutSnapshot;
use crate::history::History;

/// One model's diagram-layout undo/redo history: every committed
/// arrangement, cursor-addressed. See the module docs for why this wraps
/// its own `History<LayoutSnapshot>` rather than reusing
/// `History<WorkspaceState>`.
#[derive(Debug, Default)]
pub struct LayoutHistory {
    history: History<LayoutSnapshot>,
}

impl LayoutHistory {
    /// An empty history: no arrangement has been committed yet, nothing
    /// to undo or redo.
    pub fn new() -> Self {
        Self::default()
    }

    /// See `crate::history::History::can_undo`.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// See `crate::history::History::can_redo`.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Commits `snapshot` as the new current arrangement — the single
    /// entry point both a table move and a reset call (module docs):
    /// discards any redo branch and evicts at the cap, per
    /// `crate::history::History::push`'s own unchanged contract.
    pub fn commit(&mut self, snapshot: LayoutSnapshot) {
        self.history.push(snapshot);
    }

    /// Commits `snapshot` only when it genuinely differs from whatever
    /// currently sits on top of history — or unconditionally, the first
    /// time, when history is still empty and there is nothing yet to
    /// compare against. The deduplicating counterpart to [`Self::commit`],
    /// added for `specs/diagram-layout/tasks.md` task 23's own cascade-
    /// review amendment: `crate::diagram_layout_controller`'s own
    /// `commit_table_drag` rebuilds its *pre-drag* entry, on every call,
    /// from the controller's own retained `arrangement`/`layout_snapshot`
    /// state — which, from the second drag onward, already reconstructs
    /// the *previous* drag's own post-drag entry byte-for-byte
    /// (`crate::diagram_canvas_state::full_snapshot_for_reset`'s own
    /// contract). [`Self::commit`]'s own unconditional push
    /// (`crate::history::History::push` has no equality check by design —
    /// ADR-011's generic container stores whatever it is given) would
    /// otherwise commit that exact duplicate every time, so every *second*
    /// `undoLayout()` call would land on a cursor move whose restored
    /// value is byte-identical to what was already rendered — a silent,
    /// dead click that roughly halves effective undo depth across a
    /// multi-drag session. `crate::history::History::current` backs the
    /// comparison; `LayoutSnapshot` already derives `PartialEq` (task 11).
    pub fn commit_if_changed(&mut self, snapshot: LayoutSnapshot) {
        if self.history.current() != Some(&snapshot) {
            self.history.push(snapshot);
        }
    }

    /// Moves one step back and returns the restored arrangement — the
    /// actual prior [`LayoutSnapshot`], not a stamp diff (module docs'
    /// "Why a dedicated history" section). `None` at the bottom — a
    /// no-op, matching `crate::history::History::undo`.
    pub fn undo(&mut self) -> Option<&LayoutSnapshot> {
        self.history.undo()
    }

    /// Moves one step forward and returns the restored arrangement — see
    /// [`Self::undo`]; symmetric at the top.
    pub fn redo(&mut self) -> Option<&LayoutSnapshot> {
        self.history.redo()
    }

    /// ADR-011's reset-on-sync: clears the history and makes the current
    /// arrangement the new baseline — see
    /// `crate::history::History::reset_to_baseline`. spec.md's own
    /// exception: "Undo history reset on live sync (ADR-011): arrangements
    /// before the sync point are no longer undoable."
    pub fn reset_to_baseline(&mut self) {
        self.history.reset_to_baseline();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutMode, NodePosition, Position};
    use crate::model::EntityId;

    fn position(id: &str, x: f64, y: f64, user_owned: bool) -> NodePosition {
        NodePosition::new(EntityId::new(id).unwrap(), Position::new(x, y), user_owned)
    }

    fn snapshot_with(entries: &[(&str, f64, f64, bool)]) -> LayoutSnapshot {
        let mut snapshot = LayoutSnapshot::new();
        for &(id, x, y, user_owned) in entries {
            snapshot.set_position(position(id, x, y, user_owned));
        }
        snapshot
    }

    #[test]
    fn a_fresh_history_can_undo_and_can_redo_are_both_false() {
        let history = LayoutHistory::new();

        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn a_single_commit_leaves_can_undo_and_can_redo_false() {
        let mut history = LayoutHistory::new();

        history.commit(snapshot_with(&[("tbl_orders", 0.0, 0.0, false)]));

        assert!(!history.can_undo(), "nothing precedes the only entry");
        assert!(!history.can_redo(), "nothing follows the only entry");
    }

    // -- commit_if_changed: the dedup guard (task 23 cascade-review --------
    // -- amendment) ----------------------------------------------------------

    #[test]
    fn commit_if_changed_pushes_even_on_an_empty_history_where_current_is_none() {
        let first = snapshot_with(&[("tbl_orders", 0.0, 0.0, false)]);
        let second = snapshot_with(&[("tbl_orders", 10.0, 0.0, true)]);
        let mut history = LayoutHistory::new();

        history.commit_if_changed(first.clone());
        history.commit(second);

        assert_eq!(
            history.undo(),
            Some(&first),
            "the very first commit_if_changed call must still push -- current() being \
             None is the empty-history seeding case, not a genuine duplicate"
        );
    }

    #[test]
    fn commit_if_changed_skips_the_push_when_the_snapshot_equals_the_current_top() {
        let first = snapshot_with(&[("tbl_orders", 0.0, 0.0, false)]);
        let second = snapshot_with(&[("tbl_orders", 10.0, 0.0, true)]);
        let mut history = LayoutHistory::new();
        history.commit(first.clone());
        history.commit(second.clone());
        history.undo(); // cursor back on `first`; `second` is now a live redo branch

        history.commit_if_changed(first);

        assert!(
            history.can_redo(),
            "a byte-identical commit_if_changed call must not push a redundant entry -- a \
             real push here would discard the live redo branch, per History::push's own \
             unconditional 'redo branch is discarded' contract"
        );
        assert_eq!(
            history.redo(),
            Some(&second),
            "the redo branch must survive completely untouched"
        );
    }

    #[test]
    fn commit_if_changed_pushes_when_the_snapshot_differs_from_the_current_top() {
        let first = snapshot_with(&[("tbl_orders", 0.0, 0.0, false)]);
        let second = snapshot_with(&[("tbl_orders", 10.0, 0.0, true)]);
        let mut history = LayoutHistory::new();
        history.commit(first.clone());

        history.commit_if_changed(second);

        assert!(
            history.can_undo(),
            "a genuinely different snapshot must still push a new entry"
        );
        assert_eq!(history.undo(), Some(&first));
    }

    // -- (a) a move produces a snapshot undo restores exactly ------------

    #[test]
    fn a_move_produces_a_snapshot_that_undo_restores_exactly() {
        let before_move = snapshot_with(&[
            ("tbl_orders", 100.0, 50.0, false),
            ("tbl_customers", 10.0, 20.0, false),
        ]);
        let mut history = LayoutHistory::new();
        history.commit(before_move.clone());

        // The user drags tbl_orders: a new, whole LayoutSnapshot with the
        // moved node's position updated and marked user-owned (spec.md:
        // "those positions become user-owned").
        let mut after_move = before_move.clone();
        after_move.set_position(position("tbl_orders", 400.0, 300.0, true));
        history.commit(after_move);
        assert!(history.can_undo());

        let restored = history.undo();

        assert_eq!(
            restored,
            Some(&before_move),
            "undo must restore the exact pre-move LayoutSnapshot -- real \
             position data, not merely a stamp"
        );
    }

    // -- (b) a reset produces a snapshot undo restores the pre-reset -----
    // -- arrangement -------------------------------------------------------

    #[test]
    fn a_reset_produces_a_snapshot_that_undo_restores_the_pre_reset_arrangement() {
        // A user-owned arrangement, still in the LayoutMode::Preserve
        // default, before the reset.
        let before_reset = snapshot_with(&[
            ("tbl_orders", 400.0, 300.0, true),
            ("tbl_customers", 10.0, 20.0, false),
        ]);
        let mut history = LayoutHistory::new();
        history.commit(before_reset.clone());

        // "Reset to automatic": a full re-layout in LayoutMode::Automatic
        // discards every user-owned marker (mode_policy's own automatic-
        // mode contract) and recomputes every position -- a wholly
        // different LayoutSnapshot value.
        let mut after_reset = LayoutSnapshot::new();
        after_reset.set_layout_mode(LayoutMode::Automatic);
        after_reset.set_position(position("tbl_orders", 0.0, 0.0, false));
        after_reset.set_position(position("tbl_customers", 150.0, 0.0, false));
        history.commit(after_reset);

        let restored = history.undo();

        assert_eq!(
            restored,
            Some(&before_reset),
            "undo after a reset must restore the exact pre-reset arrangement, \
             including every user-owned marker"
        );
        assert_eq!(
            restored.unwrap().layout_mode(),
            LayoutMode::Preserve,
            "the restored snapshot's own LayoutMode must come back too"
        );
    }

    // -- (c) can_undo/can_redo track the cursor at each point ------------

    #[test]
    fn can_undo_and_can_redo_track_the_cursor_through_a_commit_undo_redo_sequence() {
        let mut history = LayoutHistory::new();
        assert!(!history.can_undo());
        assert!(!history.can_redo());

        history.commit(snapshot_with(&[("a", 0.0, 0.0, false)]));
        assert!(!history.can_undo(), "still nothing precedes the only entry");
        assert!(!history.can_redo());

        history.commit(snapshot_with(&[("a", 10.0, 0.0, true)]));
        assert!(
            history.can_undo(),
            "a second commit gives undo somewhere to land"
        );
        assert!(!history.can_redo());

        history.undo();
        assert!(!history.can_undo(), "back at the bottom entry");
        assert!(history.can_redo(), "the move just undone is now redoable");
    }

    // -- (d) redo after undo restores the forward state -------------------

    #[test]
    fn redo_after_undo_restores_the_forward_arrangement() {
        let first = snapshot_with(&[("a", 0.0, 0.0, false)]);
        let second = snapshot_with(&[("a", 10.0, 0.0, true)]);
        let mut history = LayoutHistory::new();
        history.commit(first);
        history.commit(second.clone());
        history.undo();

        let redone = history.redo();

        assert_eq!(
            redone,
            Some(&second),
            "redo must restore the exact snapshot that was undone"
        );
        assert!(!history.can_redo());
        assert!(history.can_undo());
    }

    #[test]
    fn undo_on_an_empty_history_is_a_no_op() {
        let mut history = LayoutHistory::new();

        assert_eq!(history.undo(), None);
    }

    #[test]
    fn redo_at_the_top_is_a_no_op() {
        let mut history = LayoutHistory::new();
        history.commit(snapshot_with(&[("a", 0.0, 0.0, false)]));

        assert_eq!(history.redo(), None);
    }

    #[test]
    fn commit_after_undo_discards_the_redo_branch() {
        let mut history = LayoutHistory::new();
        history.commit(snapshot_with(&[("a", 0.0, 0.0, false)]));
        history.commit(snapshot_with(&[("a", 10.0, 0.0, true)]));
        history.undo();

        history.commit(snapshot_with(&[("a", 20.0, 0.0, true)]));

        assert_eq!(
            history.redo(),
            None,
            "the discarded redo branch must not resurface"
        );
    }

    // -- (e) reset_to_baseline clears undo/redo availability --------------
    // Mirrors pg_schema_ui::undo_state's own
    // `reset_to_baseline_disables_both_can_undo_and_can_redo` almost
    // exactly -- the identical ADR-011 contract, at a different `T`.

    #[test]
    fn reset_to_baseline_disables_both_can_undo_and_can_redo() {
        let mut history = LayoutHistory::new();
        history.commit(snapshot_with(&[("a", 0.0, 0.0, false)]));
        history.commit(snapshot_with(&[("a", 10.0, 0.0, true)]));

        history.reset_to_baseline();

        assert!(!history.can_undo(), "ADR-011: undo unavailable after reset");
        assert!(!history.can_redo(), "ADR-011: redo unavailable after reset");
        assert_eq!(history.undo(), None);
    }

    #[test]
    fn reset_to_baseline_on_an_empty_history_is_a_no_op() {
        let mut history = LayoutHistory::new();

        history.reset_to_baseline();

        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn reset_to_baseline_keeps_the_current_arrangement_as_the_new_undoable_baseline() {
        let mut history = LayoutHistory::new();
        history.commit(snapshot_with(&[("a", 0.0, 0.0, false)]));
        let baseline = snapshot_with(&[("a", 10.0, 0.0, true)]);
        history.commit(baseline.clone());

        history.reset_to_baseline();
        history.commit(snapshot_with(&[("a", 20.0, 0.0, true)]));

        assert_eq!(
            history.undo(),
            Some(&baseline),
            "the arrangement current when the sync happened is the new floor -- \
             nothing before it is undoable, per ADR-011's live-sync exception"
        );
        assert_eq!(history.undo(), None, "nothing precedes the new baseline");
    }
}
