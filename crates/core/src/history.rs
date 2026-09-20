//! Generic, capped snapshot history: `History<T>` is a capped vector of
//! values plus a cursor, per ADR-011's snapshot-based undo/redo ("a capped
//! stack of versions; undo and redo are pointer swaps") and this feature's
//! plan.md ("a capped vector of snapshots plus a cursor"). `T` is a type
//! argument, not `core` reaching into another feature's types — the
//! workspace instantiates this generic container with a paired
//! model+layout state once reverse engineering introduces those types;
//! this task only builds and tests the container itself, over a small
//! local test type. Stores values, not deltas — plan.md's KISS-first
//! plain-`Clone` memory strategy (the clone-vs-`im` benchmark is a later
//! task).
//!
//! Scope covers push, undo, redo, cursor semantics, redo-branch discard on
//! push, and cap eviction (specs/undo-history/tasks.md task 1), plus the
//! can-undo/can-redo availability queries and the reset-to-baseline API
//! that establishes the current entry as a fresh baseline on sync (task
//! 2). The paired model+layout state, per-aggregate version stamps, and
//! the clone-vs-`im` memory-strategy decision are later tasks over this
//! same container.

/// Default cap on the number of entries a [`History`] retains —
/// specs/undo-history/spec.md: "The cap is 100 entries by default, defined
/// as a single named constant." A push beyond this cap silently evicts the
/// oldest entry (spec exception: "Push at the cap evicts the oldest entry
/// silently").
pub const DEFAULT_CAPACITY: usize = 100;

/// A capped, cursor-addressed stack of `T` snapshots.
///
/// [`History::push`] commits a new value: it discards anything past the
/// cursor (the redo branch left by prior [`History::undo`] calls), appends
/// the value, and moves the cursor onto it — evicting the oldest entry
/// first if [`DEFAULT_CAPACITY`] would otherwise be exceeded.
/// [`History::undo`] / [`History::redo`] move the cursor one step and
/// return the entry it now points at; at the bottom (`undo`) or top
/// (`redo`) they are no-ops that return `None`, per the spec exception
/// "undo at the bottom or redo at the top is a no-op."
#[derive(Debug, Clone)]
pub struct History<T> {
    entries: Vec<T>,
    cursor: usize,
}

impl<T> History<T> {
    /// An empty history: no entries, nothing to undo or redo.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            cursor: 0,
        }
    }

    /// Number of entries currently retained (never exceeds
    /// [`DEFAULT_CAPACITY`]).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no entry has ever been pushed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry the cursor currently points at — the "current" state —
    /// or `None` before the first push.
    pub fn current(&self) -> Option<&T> {
        self.entries.get(self.cursor)
    }

    /// Commits `value` as the new current entry.
    ///
    /// Any entries past the cursor are discarded first (the redo branch);
    /// per the spec, "when a new change is committed, then the redo branch
    /// is discarded and redo becomes unavailable." If the cap is exceeded
    /// afterward, the oldest entry is evicted so undo depth never grows
    /// past [`DEFAULT_CAPACITY`].
    pub fn push(&mut self, value: T) {
        self.entries.truncate(self.cursor + 1);
        self.entries.push(value);
        self.cursor = self.entries.len() - 1;
        if self.entries.len() > DEFAULT_CAPACITY {
            self.entries.remove(0);
            self.cursor -= 1;
        }
    }

    /// Moves the cursor one entry back and returns the entry it now points
    /// at. A no-op returning `None` at the bottom — including on an empty
    /// history, where the cursor is already at its lower bound.
    pub fn undo(&mut self) -> Option<&T> {
        if !self.can_undo() {
            return None;
        }
        self.cursor -= 1;
        self.current()
    }

    /// Moves the cursor one entry forward and returns the entry it now
    /// points at. A no-op returning `None` at the top — including on an
    /// empty history, which has no entry to move onto.
    pub fn redo(&mut self) -> Option<&T> {
        if !self.can_redo() {
            return None;
        }
        self.cursor += 1;
        self.current()
    }

    /// True when a previous entry exists to undo onto — the availability
    /// state spec.md exposes to the UI ("Undo/redo availability state
    /// (can-undo / can-redo) exposed to the UI for menu and shortcut
    /// enablement"). Agrees exactly with [`History::undo`]'s no-op guard:
    /// `undo()` moves the cursor iff `can_undo()` is true.
    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    /// True when a forward entry exists to redo onto. Agrees exactly with
    /// [`History::redo`]'s no-op guard: `redo()` moves the cursor iff
    /// `can_redo()` is true. `entries.is_empty()` is covered implicitly —
    /// `cursor + 1 < 0` can never hold.
    pub fn can_redo(&self) -> bool {
        self.cursor + 1 < self.entries.len()
    }

    /// Clears the history and establishes the current entry as the sole
    /// baseline — spec.md "Reset on successful sync": "A dedicated reset
    /// operation clears the history and establishes the current state as
    /// baseline"; ADR-011: a successful sync "clears the history — the
    /// synced state becomes the new baseline." Uses the entry the cursor
    /// currently points at (not necessarily the top of the stack, if the
    /// caller had undone first) — any discarded redo branch is dropped
    /// along with everything else. After this call `can_undo()` and
    /// `can_redo()` are both `false`, matching the acceptance criterion
    /// "both undo and redo are unavailable."
    ///
    /// A no-op on an empty history: there is no current entry to become
    /// the baseline, so the history stays empty.
    pub fn reset_to_baseline(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        let current = self.entries.remove(self.cursor);
        self.entries.clear();
        self.entries.push(current);
        self.cursor = 0;
    }

    /// Overwrites the entry the cursor currently points at, in place — not
    /// a new step: the cursor does not move, nothing before or after it is
    /// discarded, and `can_undo()`/`can_redo()` are unaffected. A caller
    /// uses this to amend the current snapshot with data that completed
    /// asynchronously (an initial placement job, for instance) and that
    /// therefore must not itself become an undo-able entry — undoing must
    /// still land on the previously committed state, not on "before this
    /// amendment." A no-op on an empty history: there is no current entry
    /// to overwrite.
    pub fn replace_current(&mut self, value: T) {
        if let Some(slot) = self.entries.get_mut(self.cursor) {
            *slot = value;
        }
    }
}

impl<T> Default for History<T> {
    /// Delegates to [`History::new`] — an empty history, cursor at 0.
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_capacity_is_100() {
        assert_eq!(DEFAULT_CAPACITY, 100);
    }

    #[test]
    fn new_history_is_empty() {
        let history: History<i32> = History::new();

        assert!(history.is_empty());
        assert_eq!(history.len(), 0);
        assert_eq!(history.current(), None);
    }

    #[test]
    fn default_history_is_also_empty() {
        let history: History<i32> = History::default();

        assert!(history.is_empty());
        assert_eq!(history.current(), None);
    }

    #[test]
    fn push_becomes_the_current_entry() {
        let mut history = History::new();

        history.push(1);

        assert!(!history.is_empty());
        assert_eq!(history.len(), 1);
        assert_eq!(history.current(), Some(&1));
    }

    #[test]
    fn successive_pushes_keep_the_latest_value_current() {
        let mut history = History::new();

        history.push(1);
        history.push(2);
        history.push(3);

        assert_eq!(history.len(), 3);
        assert_eq!(history.current(), Some(&3));
    }

    #[test]
    fn undo_moves_the_cursor_back_and_returns_the_previous_entry() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);

        let restored = history.undo();

        assert_eq!(restored, Some(&2));
        assert_eq!(history.current(), Some(&2));
    }

    #[test]
    fn undo_at_the_bottom_is_a_no_op() {
        let mut history = History::new();
        history.push(1);

        let result = history.undo();

        assert_eq!(result, None);
        assert_eq!(history.current(), Some(&1), "cursor must not move");
    }

    #[test]
    fn undo_on_an_empty_history_is_a_no_op() {
        let mut history: History<i32> = History::new();

        let result = history.undo();

        assert_eq!(result, None);
        assert!(history.is_empty());
    }

    #[test]
    fn redo_walks_forward_through_the_same_states_after_undo() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);
        history.undo();
        history.undo();

        assert_eq!(history.redo(), Some(&2));
        assert_eq!(history.redo(), Some(&3));
    }

    #[test]
    fn redo_at_the_top_is_a_no_op() {
        let mut history = History::new();
        history.push(1);

        let result = history.redo();

        assert_eq!(result, None);
        assert_eq!(history.current(), Some(&1), "cursor must not move");
    }

    #[test]
    fn redo_on_an_empty_history_is_a_no_op() {
        let mut history: History<i32> = History::new();

        let result = history.redo();

        assert_eq!(result, None);
        assert!(history.is_empty());
    }

    #[test]
    fn push_after_undo_discards_the_redo_branch() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);
        history.undo();

        history.push(4);

        assert_eq!(history.current(), Some(&4));
        assert_eq!(history.len(), 3, "the discarded entry (3) must be gone");
        assert_eq!(
            history.redo(),
            None,
            "redo must be unavailable once its branch is discarded"
        );
    }

    #[test]
    fn push_evicts_the_oldest_entry_once_the_cap_is_exceeded() {
        let mut history = History::new();
        for value in 0..=DEFAULT_CAPACITY {
            history.push(value);
        }

        assert_eq!(
            history.len(),
            DEFAULT_CAPACITY,
            "undo depth must never exceed the cap"
        );
        assert_eq!(
            history.current(),
            Some(&DEFAULT_CAPACITY),
            "the newest push must survive eviction"
        );

        while history.undo().is_some() {}

        assert_eq!(
            history.current(),
            Some(&1),
            "entry 0 must have been evicted as the oldest; entry 1 is now the bottom"
        );
    }

    #[test]
    fn push_exactly_at_cap_does_not_evict() {
        let mut history = History::new();
        for value in 0..DEFAULT_CAPACITY {
            history.push(value);
        }

        assert_eq!(history.len(), DEFAULT_CAPACITY);

        while history.undo().is_some() {}

        assert_eq!(
            history.current(),
            Some(&0),
            "at exactly the cap, nothing must be evicted; entry 0 is still the bottom"
        );
    }

    #[test]
    fn push_beyond_cap_evicts_repeatedly() {
        let mut history = History::new();
        for value in 0..(DEFAULT_CAPACITY + 50) {
            history.push(value);
        }

        assert_eq!(history.len(), DEFAULT_CAPACITY);
        assert_eq!(
            history.current(),
            Some(&(DEFAULT_CAPACITY + 49)),
            "the newest push must survive sustained eviction"
        );

        while history.undo().is_some() {}

        assert_eq!(
            history.current(),
            Some(&50),
            "entries 0..=49 must all have been evicted; 50 is now the bottom"
        );
    }

    #[test]
    fn redo_at_the_top_of_a_multistep_branch_is_a_no_op() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);
        history.undo();
        history.undo();

        assert_eq!(history.redo(), Some(&2));
        assert_eq!(history.redo(), Some(&3));

        let result = history.redo();

        assert_eq!(result, None);
        assert_eq!(history.current(), Some(&3), "cursor must not move");
    }

    #[test]
    fn push_after_deeper_undo_discards_the_entire_redo_branch() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);
        history.push(4);
        history.undo();
        history.undo();
        history.undo();

        history.push(5);

        assert_eq!(history.current(), Some(&5));
        assert_eq!(
            history.len(),
            2,
            "entries 2, 3, and 4 must all be discarded, not just the immediate top"
        );
        assert_eq!(history.redo(), None);
    }

    // -- can_undo / can_redo --------------------------------------------

    #[test]
    fn can_undo_is_false_on_an_empty_history() {
        let history: History<i32> = History::new();

        assert!(!history.can_undo());
    }

    #[test]
    fn can_redo_is_false_on_an_empty_history() {
        let history: History<i32> = History::new();

        assert!(!history.can_redo());
    }

    #[test]
    fn can_undo_is_false_after_a_single_push() {
        let mut history = History::new();
        history.push(1);

        assert!(!history.can_undo(), "nothing precedes the only entry");
    }

    #[test]
    fn can_redo_is_false_after_a_single_push() {
        let mut history = History::new();
        history.push(1);

        assert!(!history.can_redo(), "nothing follows the only entry");
    }

    #[test]
    fn can_undo_is_true_after_a_second_push() {
        let mut history = History::new();
        history.push(1);
        history.push(2);

        assert!(history.can_undo());
    }

    #[test]
    fn can_redo_is_true_after_undoing_one_step() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.undo();

        assert!(history.can_redo());
    }

    #[test]
    fn can_undo_is_false_once_undone_back_to_the_bottom() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.undo();

        assert!(
            !history.can_undo(),
            "the bottom entry has nothing before it"
        );
    }

    #[test]
    fn can_redo_is_false_once_redone_back_to_the_top() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.undo();
        history.redo();

        assert!(!history.can_redo(), "the top entry has nothing after it");
    }

    #[test]
    fn can_redo_is_false_after_a_push_discards_the_redo_branch() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);
        history.undo();

        history.push(4);

        assert!(
            !history.can_redo(),
            "the redo branch was discarded by the new push"
        );
    }

    #[test]
    fn can_undo_matches_whether_undo_is_a_no_op_across_a_sequence_of_states() {
        let mut history = History::new();
        let mut snapshots = vec![history.clone()];
        for value in [1, 2, 3] {
            history.push(value);
            snapshots.push(history.clone());
        }
        history.undo();
        snapshots.push(history.clone());
        history.undo();
        snapshots.push(history.clone());
        history.redo();
        snapshots.push(history.clone());

        for mut snapshot in snapshots {
            let expected_movable = snapshot.can_undo();
            let actually_moved = snapshot.undo().is_some();
            assert_eq!(
                actually_moved, expected_movable,
                "undo() must no-op exactly when can_undo() is false"
            );
        }
    }

    #[test]
    fn can_redo_matches_whether_redo_is_a_no_op_across_a_sequence_of_states() {
        let mut history = History::new();
        let mut snapshots = vec![history.clone()];
        for value in [1, 2, 3] {
            history.push(value);
            snapshots.push(history.clone());
        }
        history.undo();
        snapshots.push(history.clone());
        history.undo();
        snapshots.push(history.clone());
        history.redo();
        snapshots.push(history.clone());
        history.push(4);
        snapshots.push(history.clone());

        for mut snapshot in snapshots {
            let expected_movable = snapshot.can_redo();
            let actually_moved = snapshot.redo().is_some();
            assert_eq!(
                actually_moved, expected_movable,
                "redo() must no-op exactly when can_redo() is false"
            );
        }
    }

    // -- reset_to_baseline -------------------------------------------------

    #[test]
    fn reset_to_baseline_on_an_empty_history_is_a_no_op() {
        let mut history: History<i32> = History::new();

        history.reset_to_baseline();

        assert!(history.is_empty());
        assert_eq!(history.current(), None);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn reset_to_baseline_keeps_only_the_current_entry() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);

        history.reset_to_baseline();

        assert_eq!(history.len(), 1, "every other entry must be discarded");
        assert_eq!(history.current(), Some(&3));
    }

    #[test]
    fn reset_to_baseline_disables_both_undo_and_redo() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);

        history.reset_to_baseline();

        assert!(!history.can_undo(), "ADR-011: undo unavailable after reset");
        assert!(!history.can_redo(), "ADR-011: redo unavailable after reset");
        assert_eq!(history.undo(), None);
        assert_eq!(history.redo(), None);
    }

    #[test]
    fn reset_to_baseline_uses_the_entry_the_cursor_points_at_not_the_top_of_the_stack() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);
        history.undo(); // cursor now points at 2, with 3 still a live redo branch

        history.reset_to_baseline();

        assert_eq!(
            history.current(),
            Some(&2),
            "the current entry (2), not the discarded redo branch (3), is the new baseline"
        );
        assert_eq!(history.len(), 1);
        assert_eq!(history.redo(), None, "the redo branch to 3 must be gone");
    }

    #[test]
    fn push_after_reset_to_baseline_starts_a_fresh_branch_from_the_baseline() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.reset_to_baseline();

        history.push(3);

        assert_eq!(history.current(), Some(&3));
        assert!(history.can_undo());
        assert_eq!(history.undo(), Some(&2), "the baseline is the new bottom");
        assert_eq!(history.undo(), None, "nothing precedes the baseline");
    }

    // -- replace_current --------------------------------------------------

    #[test]
    fn replace_current_overwrites_the_entry_at_the_cursor_without_moving_it() {
        let mut history = History::new();
        history.push(1);
        history.push(2);

        history.replace_current(20);

        assert_eq!(history.current(), Some(&20));
        assert_eq!(history.len(), 2, "no entry was added or removed");
    }

    #[test]
    fn replace_current_does_not_disturb_the_redo_branch() {
        let mut history = History::new();
        history.push(1);
        history.push(2);
        history.push(3);
        history.undo(); // cursor now points at 2, with 3 still a live redo branch

        history.replace_current(20);

        assert_eq!(history.current(), Some(&20));
        assert_eq!(
            history.redo(),
            Some(&3),
            "amending the current entry is not a new step: the redo branch survives"
        );
    }

    #[test]
    fn replace_current_leaves_undo_reaching_the_entry_below_unchanged() {
        let mut history = History::new();
        history.push(1);
        history.push(2);

        history.replace_current(20);

        assert_eq!(
            history.undo(),
            Some(&1),
            "the entry below the amended one is untouched"
        );
    }

    #[test]
    fn replace_current_on_an_empty_history_is_a_no_op() {
        let mut history: History<i32> = History::new();

        history.replace_current(1);

        assert!(history.is_empty(), "there was no current entry to amend");
        assert_eq!(history.current(), None);
    }
}
