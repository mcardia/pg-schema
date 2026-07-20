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
//! Scope for this task (specs/undo-history/tasks.md task 1): push, undo,
//! redo, cursor semantics, redo-branch discard on push, and cap eviction.
//! `can_undo`/`can_redo` queries and the reset-to-baseline API are task 2;
//! this module does not expose them yet.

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
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.current()
    }

    /// Moves the cursor one entry forward and returns the entry it now
    /// points at. A no-op returning `None` at the top — including on an
    /// empty history, which has no entry to move onto.
    pub fn redo(&mut self) -> Option<&T> {
        if self.entries.is_empty() || self.cursor + 1 >= self.entries.len() {
            return None;
        }
        self.cursor += 1;
        self.current()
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
}
