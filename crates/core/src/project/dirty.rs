//! Dirty-state derivation — `specs/project-save-load/tasks.md` task 9.
//! spec.md's Unsaved-changes tracking: "Dirty state derives from
//! comparing the current model+layout version against the last-saved
//! version (ADR-011 versions make this a pointer comparison); the
//! indicator clears on save." Exception: "Undo back to the exact
//! last-saved version clears the dirty state."
//!
//! ## Derived, not tracked
//!
//! [`DirtyState`] holds exactly one thing: the last-saved
//! [`crate::workspace_state::WorkspaceState`], or `None` before the
//! first save. [`DirtyState::is_dirty`] is not a stored flag flipped by
//! individual edit/save/undo call sites — it is computed fresh, every
//! time, as "does `current` differ from what I last recorded as saved."
//! This is what the plan's "pointer comparison" phrase means:
//! `WorkspaceState`'s `PartialEq` compares two small per-aggregate stamp
//! maps (`crate::workspace_state`'s own placeholder shape), never the
//! full domain model, so the comparison is cheap regardless of how many
//! tables a real model carries.
//!
//! The undo-to-saved exception falls out of this for free, with no
//! dedicated code path: if a caller undoes `History<WorkspaceState>`
//! back onto the exact entry that was last saved, `current` becomes
//! that same value again, and the very next `is_dirty` call sees
//! equality and reports clean — exactly as if no edit had ever
//! happened. There is nothing to "clear" because nothing was ever
//! latched; see the tests below for the undo round-trip proving this
//! directly against `crate::history::History`.
//!
//! This inherits `crate::workspace_state`'s own "Consumer contract"
//! (that module's docs), and the stakes are higher here than for that
//! module's own `changed_since`: `is_dirty` trusts that every edit
//! which actually changes an aggregate bumps that aggregate's stamp via
//! `Stamp::next` before the next comparison. A future edit path that
//! forgets to bump a touched aggregate's stamp would make `current`
//! compare equal to `last_saved` despite real content having changed —
//! silently under-reporting the *entire workspace* as clean, not just
//! one stale aggregate, which is exactly the loss-of-work risk this
//! indicator exists to prevent. `DirtyState` has no way to detect this
//! from inside; upholding the stamp-bump convention on every edit path
//! is what keeps it trustworthy, same as for every other consumer of
//! that convention.
//!
//! ## Before the first save
//!
//! [`DirtyState::new`] starts with no last-saved version recorded, and
//! [`DirtyState::is_dirty`] reports `true` unconditionally until
//! [`DirtyState::mark_saved`] is called at least once — a freshly
//! imported, never-yet-saved project has unsaved work to lose, matching
//! spec.md's Save and save-as: "First-time save behaves as save-as."
//! [`DirtyState::mark_saved`] is also the right call immediately after
//! a *load* (`crate::project::load_project`), not only after a literal
//! save: the state a project was just loaded from is, by definition,
//! already the last-saved version, so the workspace should read as
//! clean the moment loading finishes — wiring that call is
//! `specs/project-save-load/tasks.md` task 12's job (the app-level
//! save/load service), not this module's.

use crate::workspace_state::WorkspaceState;

/// Tracks the last-saved [`WorkspaceState`] and derives whether a given
/// current state has unsaved changes relative to it. See the module
/// docs for why this is a derivation, not a mutable flag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirtyState {
    last_saved: Option<WorkspaceState>,
}

impl DirtyState {
    /// No version has ever been recorded as saved — see the module
    /// docs' "Before the first save".
    pub fn new() -> Self {
        Self::default()
    }

    /// `true` when `current` differs from the last-saved version, or
    /// nothing has been saved yet (module docs' "Before the first
    /// save"). `false` exactly when `current` equals the last-saved
    /// version — whether reached by a fresh save, or by undoing back
    /// onto it (module docs' "Derived, not tracked").
    pub fn is_dirty(&self, current: &WorkspaceState) -> bool {
        match &self.last_saved {
            Some(saved) => saved != current,
            None => true,
        }
    }

    /// Records `current` as the last-saved version — spec.md: "the
    /// indicator clears on save." Idempotent: calling this again with a
    /// state equal to what is already recorded leaves `is_dirty`
    /// reporting `false`, same as before the call.
    pub fn mark_saved(&mut self, current: &WorkspaceState) {
        self.last_saved = Some(current.clone());
    }

    /// The last-saved version, if any has been recorded — for callers
    /// that need the recorded value itself rather than a yes/no answer
    /// against one `current` candidate.
    pub fn last_saved(&self) -> Option<&WorkspaceState> {
        self.last_saved.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;
    use crate::workspace_state::{AggregateId, LayoutVersion, ModelVersion, Stamp};

    /// Builds a [`WorkspaceState`] from plain `(id, stamp)` pairs —
    /// mirrors `crate::workspace_state`'s own test helper of the same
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
    fn a_fresh_dirty_state_reports_dirty_before_any_save_regardless_of_current() {
        let dirty = DirtyState::new();

        assert!(
            dirty.is_dirty(&WorkspaceState::new()),
            "even an empty state is dirty until the first save records a baseline"
        );
        assert!(dirty.is_dirty(&state(&[("t1", 1)], &[])));
    }

    #[test]
    fn default_dirty_state_behaves_exactly_like_new() {
        let dirty = DirtyState::default();

        assert!(dirty.is_dirty(&WorkspaceState::new()));
        assert_eq!(dirty.last_saved(), None);
    }

    #[test]
    fn last_saved_is_none_before_any_save() {
        let dirty = DirtyState::new();

        assert_eq!(dirty.last_saved(), None);
    }

    #[test]
    fn is_dirty_is_false_immediately_after_marking_the_same_state_saved() {
        let mut dirty = DirtyState::new();
        let current = state(&[("t1", 1)], &[("n1", 1)]);

        dirty.mark_saved(&current);

        assert!(!dirty.is_dirty(&current), "the indicator clears on save");
    }

    #[test]
    fn mark_saved_records_the_exact_value_returned_by_last_saved() {
        let mut dirty = DirtyState::new();
        let current = state(&[("t1", 1)], &[("n1", 1)]);

        dirty.mark_saved(&current);

        assert_eq!(dirty.last_saved(), Some(&current));
    }

    #[test]
    fn is_dirty_is_true_once_current_diverges_from_the_last_saved_state() {
        let mut dirty = DirtyState::new();
        let saved = state(&[("t1", 1)], &[]);
        dirty.mark_saved(&saved);

        let edited = state(&[("t1", 2)], &[]);

        assert!(
            dirty.is_dirty(&edited),
            "an edit that bumps a stamp must be reported dirty"
        );
    }

    #[test]
    fn is_dirty_reacts_to_a_layout_only_change_too() {
        let mut dirty = DirtyState::new();
        let saved = state(&[("t1", 1)], &[("n1", 1)]);
        dirty.mark_saved(&saved);

        let moved = state(&[("t1", 1)], &[("n1", 2)]); // model unchanged, layout bumped

        assert!(
            dirty.is_dirty(&moved),
            "a layout-only move is still an unsaved change"
        );
    }

    #[test]
    fn is_dirty_compares_by_value_not_by_identity() {
        // Two independently constructed states with identical stamps —
        // proves the comparison is WorkspaceState's PartialEq (a value
        // comparison), never some kind of pointer/identity check that
        // only two literal clones of the same instance could satisfy.
        let mut dirty = DirtyState::new();
        let saved = state(&[("t1", 1)], &[("n1", 1)]);
        dirty.mark_saved(&saved);

        let same_by_value = state(&[("t1", 1)], &[("n1", 1)]);

        assert!(!dirty.is_dirty(&same_by_value));
    }

    #[test]
    fn mark_saved_again_with_the_current_state_moves_the_baseline_forward() {
        let mut dirty = DirtyState::new();
        let first_save = state(&[("t1", 1)], &[]);
        dirty.mark_saved(&first_save);
        let edited = state(&[("t1", 2)], &[]);
        assert!(dirty.is_dirty(&edited));

        dirty.mark_saved(&edited);

        assert!(!dirty.is_dirty(&edited), "the new save is the new baseline");
        assert!(
            dirty.is_dirty(&first_save),
            "the old baseline is no longer what is recorded as saved"
        );
    }

    #[test]
    fn re_saving_an_already_saved_state_is_idempotent() {
        let mut dirty = DirtyState::new();
        let current = state(&[("t1", 1)], &[]);
        dirty.mark_saved(&current);

        dirty.mark_saved(&current);

        assert!(!dirty.is_dirty(&current));
        assert_eq!(dirty.last_saved(), Some(&current));
    }

    // -- Undo-to-saved, against the real History<WorkspaceState> --------
    // spec.md's exception: "Undo back to the exact last-saved version
    // clears the dirty state." Proven here with no special-case code in
    // DirtyState itself — see the module docs' "Derived, not tracked".

    #[test]
    fn undoing_back_onto_the_exact_saved_entry_clears_dirty_with_no_special_casing() {
        let mut history = History::new();
        let mut dirty = DirtyState::new();

        let saved = state(&[("t1", 1)], &[("n1", 1)]);
        history.push(saved.clone());
        dirty.mark_saved(history.current().unwrap());

        let edited = state(&[("t1", 2)], &[("n1", 1)]);
        history.push(edited);
        assert!(
            dirty.is_dirty(history.current().unwrap()),
            "the edit must read as dirty before any undo"
        );

        let restored = history.undo().expect("a saved entry exists to undo onto");

        assert!(
            !dirty.is_dirty(restored),
            "undoing back onto the exact saved entry must clear dirty"
        );
    }

    #[test]
    fn undoing_past_the_saved_entry_stays_dirty_against_an_older_state() {
        let mut history = History::new();
        let mut dirty = DirtyState::new();

        let older = state(&[("t1", 0)], &[]);
        history.push(older);
        let saved = state(&[("t1", 1)], &[]);
        history.push(saved);
        dirty.mark_saved(history.current().unwrap());
        let edited = state(&[("t1", 2)], &[]);
        history.push(edited);

        history.undo(); // back onto `saved` — clean
        let restored_past_saved = history.undo().expect("one more entry precedes it");

        assert!(
            dirty.is_dirty(restored_past_saved),
            "undoing past the saved entry lands on a state that was never saved"
        );
    }

    #[test]
    fn redoing_back_onto_the_saved_entry_also_clears_dirty() {
        let mut history = History::new();
        let mut dirty = DirtyState::new();

        history.push(state(&[("t1", 0)], &[])); // older, never saved
        let saved = state(&[("t1", 1)], &[]);
        history.push(saved.clone());
        dirty.mark_saved(history.current().unwrap());
        history.push(state(&[("t1", 2)], &[])); // edited, past the saved entry
        history.undo(); // cursor -> saved
        history.undo(); // cursor -> older

        let restored = history
            .redo()
            .expect("the saved entry is one step forward from the older one");

        assert!(
            !dirty.is_dirty(restored),
            "redo landing back on the saved entry must clear dirty, same as undo"
        );
    }
}
