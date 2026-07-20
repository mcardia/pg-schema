//! The placeholder paired workspace-state value type — the `T` that
//! instantiates `History<T>` (`crate::history`) once undo/redo has
//! something concrete to snapshot. Per specs/undo-history/spec.md "Paired
//! atomic restoration": "Each entry pairs the model version with the
//! layout version. A restore swaps both pointers in one operation;
//! observers see one consistent workspace state, never a model from one
//! entry with a layout from another ... the pairing is structural (one
//! entry, one value), not coordinated." [`WorkspaceState`] is that one
//! value: `History<WorkspaceState>::undo`/`redo` restore both the model
//! and the layout together by construction, because there is only one
//! field for the cursor to move onto — never two histories a caller has
//! to keep in sync by hand.
//!
//! This is explicitly a placeholder (tasks.md task 3): "a workspace-state
//! value type placeholder pairing model and layout versions with
//! per-aggregate version stamps ... re-instantiated with the real types
//! by reverse-engineering integration." [`AggregateId`] stands in for
//! whatever identity the real model (tables, views, functions) and the
//! real layout (nodes, edges) end up using; it commits to no domain shape
//! beyond "something you can look up a [`Stamp`] by."
//!
//! The stamp convention itself is defined here, for consumers to cite
//! rather than reimplement (plan.md: "The depth cap and the stamp
//! convention are defined here and cited by consumers"). Plan.md: "every
//! aggregate (table, view, function, layout node, …) carries a
//! monotonically increasing stamp bumped by the edit that produced it. On
//! restore, the cxx-qt view-models diff the stamps of the outgoing and
//! incoming versions and emit ... changes only for aggregates whose
//! stamps differ." [`AggregateVersion::changed_since`] — and the
//! [`ModelVersion`], [`LayoutVersion`] and [`WorkspaceState`] wrappers
//! built on it — is that comparison, made concrete and unit-tested here
//! so the task-5 ui bridge has one place to call rather than re-deriving
//! "differs" from scratch. Emitting the actual Qt row/property changes
//! from the result stays out of scope for `core` (plan.md's touchpoints
//! place "stamp-diffing convention for view-models" under `crates/ui/`;
//! spec.md: "QML-facing models diff stamps ... and emit changes" — the
//! emitting is the task-5 bridge's job, this module only supplies what
//! "differs" means).
//!
//! **Consumer contract**: [`AggregateVersion::changed_since`] decides
//! "changed" purely by stamp (in)equality — it has no way to see the edit
//! that produced a stamp, only the value recorded. That is only sound if
//! every edit that changes an aggregate advances that aggregate's stamp
//! strictly upward via [`Stamp::next`] before the next diff is taken;
//! equal stamps for the same [`AggregateId`] are DEFINITIONALLY treated
//! as "no change" by this module, regardless of whether the aggregate's
//! other fields actually differ. A consumer that records a version
//! without bumping the stamp (for instance, via [`Stamp::new`] with a
//! stale or reused value) produces a silently stale view — `changed_since`
//! will not surface that aggregate's real change. Honoring the
//! strict-bump contract on every edit is what makes the stamp convention
//! this module defines trustworthy for its consumers.

use std::collections::{BTreeMap, BTreeSet};

/// Opaque identity for an aggregate within a workspace version — a
/// placeholder for whatever identity the real model/layout types use
/// (table and view qualified names, function signatures, layout node
/// ids, …). See the module docs: re-instantiated with the real
/// identifier types by reverse-engineering integration.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AggregateId(String);

impl AggregateId {
    /// Builds an id from anything string-like.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id's string form.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A monotonically increasing per-aggregate version stamp — plan.md:
/// "every aggregate ... carries a monotonically increasing stamp bumped
/// by the edit that produced it." [`Stamp::next`] always produces a
/// value strictly greater than `self` — that is the mechanism by which
/// the monotonic increase is meant to happen — but the type does not
/// forbid [`Stamp::new`] from recording an arbitrary, non-monotonic
/// value; there is no invariant here that prevents a caller from
/// misusing it. By convention, not by an invariant this type enforces,
/// two stamps recorded for the same [`AggregateId`] are treated as equal
/// (no change) exactly when no edit touched that aggregate between the
/// two snapshots being compared. Consumers are responsible for upholding
/// that convention — see the module docs' "Consumer contract" and
/// [`AggregateVersion::changed_since`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stamp(u64);

impl Stamp {
    /// The stamp a freshly created aggregate starts at.
    pub const INITIAL: Stamp = Stamp(0);

    /// Builds a stamp from a raw value — for tests and callers that
    /// already track a counter of their own.
    pub fn new(value: u64) -> Self {
        Self(value)
    }

    /// The stamp the edit that just produced this aggregate bumps it to
    /// — strictly greater than `self`, per the monotonic-increase
    /// convention.
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }

    /// The raw stamp value.
    pub fn value(self) -> u64 {
        self.0
    }
}

/// A version's stamped aggregates: the placeholder shape standing in for
/// the real per-aggregate collections (tables/views/functions for the
/// model, nodes/edges for the layout) that reverse-engineering
/// integration substitutes here. Both [`ModelVersion`] and
/// [`LayoutVersion`] wrap one of these — the diffing logic in
/// [`AggregateVersion::changed_since`] is shared; only the domain each
/// wrapper's aggregates come from differs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AggregateVersion {
    stamps: BTreeMap<AggregateId, Stamp>,
}

impl AggregateVersion {
    /// A version with no aggregates yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records (or overwrites) the stamp `id` carries in this version —
    /// the edit that produced or last changed `id` stamps it here.
    pub fn set(mut self, id: AggregateId, stamp: Stamp) -> Self {
        self.stamps.insert(id, stamp);
        self
    }

    /// The stamp `id` carries in this version, if it is present at all.
    pub fn stamp_of(&self, id: &AggregateId) -> Option<Stamp> {
        self.stamps.get(id).copied()
    }

    /// The aggregate ids whose stamp differs between `previous` (the
    /// outgoing version) and `self` (the incoming version) — added,
    /// removed, or bumped. This is the stamp convention's operational
    /// definition: "differs" means exactly what this function returns,
    /// everywhere it is asked (plan.md: "the stamp convention ... defined
    /// here and cited by consumers").
    ///
    /// Consumer contract: this is a pure equality check on recorded
    /// stamps, not on the aggregates' actual content — it trusts that
    /// every edit advanced the changed aggregate's stamp via
    /// [`Stamp::next`]. An aggregate recorded with an unchanged (or
    /// non-monotonic) stamp after an edit is definitionally "unchanged"
    /// here, whether or not its real content differs; see the module
    /// docs' "Consumer contract".
    pub fn changed_since(&self, previous: &AggregateVersion) -> BTreeSet<AggregateId> {
        let mut changed = BTreeSet::new();
        for (id, stamp) in &self.stamps {
            if previous.stamp_of(id) != Some(*stamp) {
                changed.insert(id.clone());
            }
        }
        for id in previous.stamps.keys() {
            if !self.stamps.contains_key(id) {
                changed.insert(id.clone());
            }
        }
        changed
    }
}

/// The model's stamped aggregates at one point in workspace history — a
/// placeholder for the real reverse-engineering model version (tables,
/// views, functions, …). See the module docs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelVersion(AggregateVersion);

impl ModelVersion {
    /// A model version with no aggregates yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records (or overwrites) the stamp `id` carries in this model
    /// version.
    pub fn set(self, id: AggregateId, stamp: Stamp) -> Self {
        Self(self.0.set(id, stamp))
    }

    /// The stamp `id` carries in this model version, if present.
    pub fn stamp_of(&self, id: &AggregateId) -> Option<Stamp> {
        self.0.stamp_of(id)
    }

    /// The aggregate ids whose stamp differs between `previous` and
    /// `self` — see [`AggregateVersion::changed_since`].
    pub fn changed_since(&self, previous: &ModelVersion) -> BTreeSet<AggregateId> {
        self.0.changed_since(&previous.0)
    }
}

/// The layout's stamped aggregates at one point in workspace history — a
/// placeholder for the real diagram-layout node/edge version. See the
/// module docs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutVersion(AggregateVersion);

impl LayoutVersion {
    /// A layout version with no aggregates yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records (or overwrites) the stamp `id` carries in this layout
    /// version.
    pub fn set(self, id: AggregateId, stamp: Stamp) -> Self {
        Self(self.0.set(id, stamp))
    }

    /// The stamp `id` carries in this layout version, if present.
    pub fn stamp_of(&self, id: &AggregateId) -> Option<Stamp> {
        self.0.stamp_of(id)
    }

    /// The aggregate ids whose stamp differs between `previous` and
    /// `self` — see [`AggregateVersion::changed_since`].
    pub fn changed_since(&self, previous: &LayoutVersion) -> BTreeSet<AggregateId> {
        self.0.changed_since(&previous.0)
    }
}

/// The paired workspace-state value — the `T` that instantiates
/// `History<T>`. See the module docs for the atomic-pairing guarantee
/// this structural pairing gives for free: one `WorkspaceState`, one
/// `History` entry, so a restore can never mix a model from one entry
/// with a layout from another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceState {
    pub model: ModelVersion,
    pub layout: LayoutVersion,
}

impl WorkspaceState {
    /// A fresh workspace state with empty model and layout versions.
    pub fn new() -> Self {
        Self::default()
    }

    /// Which aggregates differ between `previous` (the outgoing state)
    /// and `self` (the incoming state), split by which paired version
    /// they belong to — spec.md's change-detection bridge: "QML-facing
    /// models diff stamps between the outgoing and incoming versions and
    /// emit changes only for aggregates that differ."
    pub fn changed_since(&self, previous: &WorkspaceState) -> WorkspaceStateDiff {
        WorkspaceStateDiff {
            model: self.model.changed_since(&previous.model),
            layout: self.layout.changed_since(&previous.layout),
        }
    }
}

/// The result of [`WorkspaceState::changed_since`]: the aggregate ids
/// that differ in the model and in the layout, independently. Consumers
/// (the task-5 ui bridge) use this to emit change signals only for the
/// view-model rows backing these ids; an empty pair means nothing to
/// refresh, a pair covering every id in both versions is the "everything
/// differs" case spec.md allows to degrade to a full refresh.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceStateDiff {
    pub model: BTreeSet<AggregateId>,
    pub layout: BTreeSet<AggregateId>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;

    /// Builds a [`WorkspaceState`] from plain `(id, stamp)` pairs — test
    /// shorthand only.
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

    // -- Stamp ---------------------------------------------------------

    #[test]
    fn initial_stamp_is_zero() {
        assert_eq!(Stamp::INITIAL.value(), 0);
    }

    #[test]
    fn stamp_next_is_strictly_greater_than_self() {
        let stamp = Stamp::new(5);

        assert!(stamp.next() > stamp, "the monotonic-increase convention");
        assert_eq!(stamp.next().value(), 6);
    }

    // -- WorkspaceState fresh state --------------------------------------

    #[test]
    fn a_fresh_workspace_state_has_no_aggregates() {
        let fresh = WorkspaceState::new();

        assert_eq!(fresh.model.stamp_of(&AggregateId::new("anything")), None);
        assert_eq!(fresh.layout.stamp_of(&AggregateId::new("anything")), None);
    }

    // -- Atomic restoration via History<WorkspaceState> ------------------
    // Proves criterion 1 / spec.md "Paired atomic restoration": a restore
    // yields one consistent value with both the model and the layout from
    // the same pushed entry — never a model from one entry paired with a
    // layout from another.

    #[test]
    fn undo_restores_the_model_and_layout_from_the_same_pushed_entry() {
        let state1 = state(&[("t1", 1)], &[("n1", 1)]);
        let state2 = state(&[("t1", 2), ("t2", 1)], &[("n1", 1), ("n2", 1)]);
        let mut history = History::new();
        history.push(state1.clone());
        history.push(state2);

        let restored = history.undo();

        assert_eq!(
            restored,
            Some(&state1),
            "undo must restore the exact paired entry — model and layout together"
        );
        let restored = restored.unwrap();
        assert_eq!(
            restored.model.stamp_of(&AggregateId::new("t2")),
            None,
            "t2 belongs only to state2's model — a mixed restore would leak it in"
        );
        assert_eq!(
            restored.layout.stamp_of(&AggregateId::new("n2")),
            None,
            "n2 belongs only to state2's layout — a mixed restore would leak it in"
        );
    }

    #[test]
    fn redo_restores_the_model_and_layout_from_the_same_pushed_entry() {
        let state1 = state(&[("t1", 1)], &[("n1", 1)]);
        let state2 = state(&[("t1", 2)], &[("n1", 2)]);
        let mut history = History::new();
        history.push(state1);
        history.push(state2.clone());
        history.undo();

        let restored = history.redo();

        assert_eq!(
            restored,
            Some(&state2),
            "redo must restore the exact paired entry — model and layout together"
        );
    }

    #[test]
    fn walking_undo_and_redo_never_pairs_a_model_with_a_layout_from_a_different_entry() {
        // Deliberately distinct numbering between the model stamp
        // (== generation) and the layout stamp (== generation * 10), so
        // that a cross-entry mix-up would show up as a mismatched pair
        // rather than silently agreeing by coincidence.
        let states: Vec<WorkspaceState> = (0u64..5)
            .map(|generation| state(&[("t1", generation)], &[("n1", generation * 10)]))
            .collect();
        let mut history = History::new();
        for s in &states {
            history.push(s.clone());
        }
        for _ in 0..4 {
            history.undo();
        }

        for (generation, expected) in states.iter().enumerate() {
            let generation = generation as u64;
            if generation > 0 {
                assert_eq!(history.redo(), Some(expected));
            }
            let current = history.current().unwrap();
            assert_eq!(current, expected);
            assert_eq!(
                current.model.stamp_of(&AggregateId::new("t1")),
                Some(Stamp::new(generation)),
                "model stamp must match this entry's generation"
            );
            assert_eq!(
                current.layout.stamp_of(&AggregateId::new("n1")),
                Some(Stamp::new(generation * 10)),
                "layout stamp must match the SAME entry's generation, never a neighbor's"
            );
        }
    }

    // -- Restore -> diff round-trip ---------------------------------------
    // The atomic-restore tests above never call `changed_since`, and the
    // `changed_since` tests below never go through `History` — this test
    // is the integration proof tying the two together the way the task-5
    // ui bridge will: diff the outgoing state (current before undo/redo)
    // against the incoming state (`history.current()` after).

    #[test]
    fn diffing_a_restored_state_against_the_outgoing_state_names_the_changed_aggregates() {
        let state_a = state(&[("t1", 1)], &[("n1", 1)]);
        let state_b = state(&[("t1", 2)], &[("n1", 1)]); // only the model aggregate bumped
        let mut history = History::new();
        history.push(state_a);
        history.push(state_b.clone());

        let restored = history.undo().unwrap();
        let diff = restored.changed_since(&state_b);

        assert_eq!(
            diff.model,
            BTreeSet::from([AggregateId::new("t1")]),
            "the model aggregate's stamp differs between the outgoing and incoming states"
        );
        assert!(
            diff.layout.is_empty(),
            "the layout aggregate was never touched, so it must not be reported as changed"
        );
    }

    // -- AggregateVersion::changed_since — the stamp convention ---------

    #[test]
    fn stamp_of_is_none_for_an_absent_aggregate() {
        let v = AggregateVersion::new().set(AggregateId::new("a"), Stamp::new(1));

        assert_eq!(v.stamp_of(&AggregateId::new("missing")), None);
    }

    #[test]
    fn changed_since_of_two_empty_versions_is_empty() {
        assert!(
            AggregateVersion::new()
                .changed_since(&AggregateVersion::new())
                .is_empty(),
            "zero aggregates on both sides — both loops in changed_since run zero iterations"
        );

        let diff = WorkspaceState::new().changed_since(&WorkspaceState::new());
        assert!(diff.model.is_empty());
        assert!(diff.layout.is_empty());
    }

    #[test]
    fn changed_since_is_empty_when_nothing_changed() {
        let v1 = AggregateVersion::new().set(AggregateId::new("a"), Stamp::new(1));
        let v2 = v1.clone();

        assert!(v2.changed_since(&v1).is_empty());
    }

    #[test]
    fn changed_since_reports_a_bumped_stamp() {
        let v1 = AggregateVersion::new().set(AggregateId::new("a"), Stamp::new(1));
        let v2 = AggregateVersion::new().set(AggregateId::new("a"), Stamp::new(2));

        assert_eq!(
            v2.changed_since(&v1),
            BTreeSet::from([AggregateId::new("a")]),
        );
    }

    #[test]
    fn changed_since_ignores_aggregates_with_an_unchanged_stamp() {
        let v1 = AggregateVersion::new()
            .set(AggregateId::new("a"), Stamp::new(1))
            .set(AggregateId::new("b"), Stamp::new(1));
        let v2 = AggregateVersion::new()
            .set(AggregateId::new("a"), Stamp::new(1))
            .set(AggregateId::new("b"), Stamp::new(2));

        assert_eq!(
            v2.changed_since(&v1),
            BTreeSet::from([AggregateId::new("b")]),
        );
    }

    #[test]
    fn changed_since_reports_an_added_aggregate() {
        let v1 = AggregateVersion::new();
        let v2 = AggregateVersion::new().set(AggregateId::new("a"), Stamp::new(1));

        assert_eq!(
            v2.changed_since(&v1),
            BTreeSet::from([AggregateId::new("a")]),
        );
    }

    #[test]
    fn changed_since_reports_a_removed_aggregate() {
        let v1 = AggregateVersion::new().set(AggregateId::new("a"), Stamp::new(1));
        let v2 = AggregateVersion::new();

        assert_eq!(
            v2.changed_since(&v1),
            BTreeSet::from([AggregateId::new("a")]),
        );
    }

    #[test]
    fn changed_since_names_both_sides_of_an_add_and_remove_swap() {
        let v1 = AggregateVersion::new().set(AggregateId::new("gone"), Stamp::new(1));
        let v2 = AggregateVersion::new().set(AggregateId::new("new"), Stamp::new(1));

        let forward = v2.changed_since(&v1);
        let backward = v1.changed_since(&v2);

        assert_eq!(
            forward,
            BTreeSet::from([AggregateId::new("gone"), AggregateId::new("new")]),
        );
        assert_eq!(
            backward, forward,
            "both directions name the same two aggregates"
        );
    }

    #[test]
    fn changed_since_is_symmetric_on_overlapping_versions() {
        // Unlike the disjoint-set swap above, v1 and v2 here share both
        // ids — only "b"'s stamp differs — so this pins symmetry on the
        // "bumped" path, not just the "added/removed" path.
        let v1 = AggregateVersion::new()
            .set(AggregateId::new("a"), Stamp::new(1))
            .set(AggregateId::new("b"), Stamp::new(1));
        let v2 = AggregateVersion::new()
            .set(AggregateId::new("a"), Stamp::new(1))
            .set(AggregateId::new("b"), Stamp::new(2));

        assert_eq!(
            v1.changed_since(&v2),
            v2.changed_since(&v1),
            "symmetry must hold on overlapping ids too, not just disjoint ones"
        );
        assert_eq!(
            v1.changed_since(&v2),
            BTreeSet::from([AggregateId::new("b")]),
        );
    }

    // -- WorkspaceState::changed_since — model and layout independently -

    #[test]
    fn workspace_state_changed_since_is_empty_for_two_identical_states() {
        let s = state(&[("t1", 1)], &[("n1", 1)]);

        let diff = s.changed_since(&s);

        assert!(diff.model.is_empty());
        assert!(diff.layout.is_empty());
    }

    #[test]
    fn workspace_state_changed_since_splits_model_and_layout_independently() {
        let previous = state(&[("t1", 1)], &[("n1", 1)]);
        let incoming = state(&[("t1", 2)], &[("n1", 1)]); // only the model bumped

        let diff = incoming.changed_since(&previous);

        assert_eq!(diff.model, BTreeSet::from([AggregateId::new("t1")]));
        assert!(
            diff.layout.is_empty(),
            "the layout aggregate did not change"
        );
    }

    #[test]
    fn workspace_state_changed_since_names_every_aggregate_when_everything_differs() {
        let previous = state(&[("t1", 1), ("t2", 1)], &[("n1", 1)]);
        let incoming = state(&[("t1", 2), ("t2", 2)], &[("n1", 2)]);

        let diff = incoming.changed_since(&previous);

        assert_eq!(
            diff.model,
            BTreeSet::from([AggregateId::new("t1"), AggregateId::new("t2")]),
        );
        assert_eq!(diff.layout, BTreeSet::from([AggregateId::new("n1")]));
    }
}
