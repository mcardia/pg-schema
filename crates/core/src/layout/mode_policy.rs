//! Layout-mode policy — `specs/diagram-layout/tasks.md` task 12, the layer
//! between the placement engine (tasks 2-6) and `LayoutStore` (task 11)
//! that decides *what a model change does* to a diagram's stored layout.
//! [`layout.rs`](super)'s own module doc already names this task's role:
//! "the policy service that governs when [the engines] run." Concretely:
//! given the [`LayoutSnapshot`] a diagram currently has persisted (its
//! [`LayoutMode`] flag, every node's position, and every node's
//! `userOwned` marker) and the [`LayoutGraph`] the model looks like *after*
//! a change, [`apply_layout_mode`] produces the snapshot's next state —
//! new positions where the mode calls for them, and, just as importantly,
//! the correct `userOwned` marker for every one of them.
//!
//! This is spec.md's Layout-mode flag functional requirement made
//! concrete, read together with its two mode-specific acceptance criteria:
//!
//! - *Preserve* (the default): "user positions are untouched, new elements
//!   are placed intelligently, and lines re-route around the existing
//!   arrangement."
//! - *Automatic*: "the engine may re-place nodes for optimal layout."
//!
//! and its own named exception: "Switching modes never moves nodes by
//! itself; the policy applies from the next model change."
//!
//! ## Reuse, not reimplementation
//!
//! Both engine calls this module makes already exist and are already
//! fully tested: [`place_incremental`] (task 6) is *preserve* mode's own
//! placement path — it already guarantees bit-for-bit preservation of
//! every position it is handed and computes fresh positions only for
//! graph nodes absent from that input (see its own module docs for why a
//! from-scratch re-layout cannot be substituted for it). [`place_packed`]
//! (task 5) is a from-scratch, whole-graph layout — exactly what
//! "automatic ... may re-place nodes" calls for. This module's own job is
//! narrower than either: decide *which* of the two to call, and translate
//! each one's plain [`Placement`] result back into [`NodePosition`]
//! entries with the correct `userOwned` marker — the one fact neither
//! engine function tracks, because neither operates on
//! [`LayoutSnapshot`]'s richer, storage-shaped data at all (module docs,
//! `store.rs`: "Not the mode policy").
//!
//! ## The `userOwned`-marker decision, worked through per mode
//!
//! **Preserve.** [`place_incremental`]'s contract is that every node
//! already in its `existing` input keeps its exact prior position; this
//! module's contract on top of that is that such a node also keeps its
//! exact prior `userOwned` value, whatever it was — `true` (the user
//! dragged it) stays `true`, and `false` (the engine placed it and the
//! user never touched it) stays `false`. Silently flipping either would
//! be a real, user-visible lie: flipping a user's own `true` to `false`
//! would let a later automatic-mode pass discard a placement the user
//! actually cares about (automatic mode's own rule, below, is to discard
//! only *engine*-computed positions); flipping an engine's `false` to
//! `true` would freeze a node the user has never touched as if they had,
//! denying it a future free recompute. A node **absent** from the prior
//! snapshot is, by construction, one [`place_incremental`] has just
//! computed for the first time — nobody has ever dragged it — so its
//! marker is unconditionally `false`.
//!
//! **Automatic.** [`place_packed`] computes a position for *every* node
//! in the current graph from scratch, with no notion of "existing" input
//! at all — there is no partial-preservation mode to ask it for. Taken
//! literally, "the engine may re-place nodes for optimal layout" already
//! licenses discarding the whole prior arrangement on a model change;
//! this module resolves the *permissive* wording ("may", not "must") as
//! "on every invocation this module makes toward automatic mode, the
//! engine fully re-places" — the plain, unqualified reading of *place_packed*'s
//! own contract, and the one that keeps this module's own logic simple
//! and total rather than guessing at a partial-recompute heuristic no
//! task has specified. The direct, headline consequence — not an edge
//! case — is that **every** resulting position's `userOwned` marker is
//! `false`, including for a node the user had previously dragged while
//! preserve mode (or an earlier automatic pass) was in effect: the engine
//! just computed every position in this result, so by [`NodePosition::
//! user_owned`]'s own definition ("false for a position the placement
//! engine computed and the user has never touched"), none of them are
//! user-owned any more. This is exactly what "the user has opted out of
//! manual control" means in automatic mode, and the tests below witness
//! it directly rather than merely asserting it in prose.
//!
//! ## Removed nodes are pruned in both modes
//!
//! A node's stored position that no longer names a node in the current
//! `graph` — the model change removed it — is dropped from the result in
//! *both* modes, never carried forward. For preserve mode this is an
//! explicit step this module takes before calling [`place_incremental`]
//! (which, given `existing` verbatim, does not itself check whether every
//! entry still names a current graph node — that check is this module's
//! own responsibility, since `place_incremental`'s own contract is
//! "preserve everything you are handed", not "reconcile against the
//! graph"). For automatic mode it happens for free: [`place_packed`]
//! only ever emits a position for a node presently in `graph`. Keeping a
//! removed entity's stale position around would be meaningless leftover
//! state — nothing on the diagram would ever read it again — so pruning
//! it here, rather than leaving it for a future caller to notice and
//! clean up, is the simpler and more honest behavior.
//!
//! ## The trigger: `changes` gates *whether* this runs, not *what* it does
//!
//! [`ModelChange`] mirrors [`super::invalidation::NodeChange`]'s own
//! precedent (task 10) — an explicit "what changed" input, so a caller's
//! own API shape makes spec.md's mode-switch exception natural to honor
//! rather than something to remember: [`apply_layout_mode`] takes
//! `changes: &[ModelChange]` and, when it is empty, returns `snapshot`
//! unchanged — a hard, unconditional no-op regardless of `graph` or
//! `snapshot.layout_mode()`. That is spec.md's own exception, tested here
//! by actually calling this module's own entry point with "nothing
//! changed" as the input, not merely documented.
//!
//! Deliberately, `changes`' *content* is never read for correctness —
//! only its emptiness is. Every decision above (which nodes are "new" in
//! preserve mode, which are "removed" in either mode) is re-derived
//! directly by comparing `snapshot`'s stored ids against `graph`'s own
//! current node set, which is the single source of truth for "what the
//! model currently looks like" and is robust to a caller passing an
//! incomplete or slightly stale change list. `changes` is kept as a
//! descriptive, [`EntityId`]-carrying type — not a bare `bool` — for the
//! same reason [`super::invalidation::NodeChange`] carries more precision
//! than its own consuming function strictly switches on: it documents,
//! at the call site and for a future consumer (e.g. task 13's snapshot/
//! undo integration, which may want to describe *what* triggered a
//! recompute), why this call happened, even though today's placement
//! decision does not need to ask.
//!
//! ## Determinism
//!
//! [`place_incremental`] and [`place_packed`] are each independently
//! deterministic (their own module docs), and this module adds no
//! further nondeterminism of its own — the `userOwned` markers are a
//! pure function of `snapshot`'s prior data and which branch ran — so
//! [`apply_layout_mode`] is deterministic: the same `(graph, snapshot,
//! changes)` always yields the same result.
//!
//! ## What this module is deliberately not
//!
//! - **Not the trigger itself.** *Deciding* that a model change happened
//!   and calling [`apply_layout_mode`] in response lives in a future
//!   integration point — plausibly `app`/`ui` wiring — not here; this is
//!   a pure function over data its caller already assembled.
//! - **Not persistence.** Loading and saving a [`LayoutSnapshot`] stays
//!   `LayoutStore`'s job (task 11); this module only ever computes a new
//!   in-memory snapshot value.
//! - **Not snapshot/undo integration.** Capturing this module's output as
//!   an ADR-011 undo step is task 13's.
//! - **Not the UI toggle or reset-confirmation flow.** The user-facing
//!   mode switch and the "full re-layout, are you sure?" confirmation are
//!   task 22's.

use super::super::model::EntityId;
use super::graph::LayoutGraph;
use super::incremental::place_incremental;
use super::packing::place_packed;
use super::placement::Placement;
use super::store::{LayoutMode, LayoutSnapshot, NodePosition};

/// One structural change to the model since the layout was last computed —
/// the explicit trigger [`apply_layout_mode`] takes so that "nothing
/// changed" has a real, testable representation (module docs). Mirrors
/// [`super::invalidation::NodeChange`]'s own shape but is deliberately
/// narrower: there is no `Moved` variant here, because a drag never adds
/// or removes a graph node — it is captured directly by [`LayoutSnapshot::
/// set_position`] and never needs to be routed through this policy at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelChange {
    /// A table, view, or materialized view was added to the model.
    Added(EntityId),
    /// A table, view, or materialized view was removed from the model.
    Removed(EntityId),
}

/// Computes the next [`LayoutSnapshot`] for a diagram given its current
/// `snapshot` and the `graph` the model looks like after `changes`.
/// Dispatches on `snapshot.layout_mode()` — see the module docs for the
/// full reasoning behind each mode's own `userOwned`-marker outcome and
/// for why `changes` gates only *whether* this runs, never *what* it
/// computes. Never fails: an empty `graph` yields an empty snapshot in
/// either mode, matching [`place_incremental`]/[`place_packed`]'s own
/// zero-node behavior.
///
/// `changes` empty is spec.md's own exception, honored literally: this
/// function returns `snapshot` unchanged, byte-for-byte, without
/// consulting `graph` at all.
pub fn apply_layout_mode(
    graph: &LayoutGraph,
    snapshot: &LayoutSnapshot,
    changes: &[ModelChange],
) -> LayoutSnapshot {
    if changes.is_empty() {
        return snapshot.clone();
    }

    let mode = snapshot.layout_mode();
    let result = match mode {
        LayoutMode::Preserve => {
            let existing = existing_placement_within_graph(graph, snapshot);
            place_incremental(graph, &existing)
        }
        LayoutMode::Automatic => place_packed(graph),
    };

    snapshot_from_placement(mode, &result, |id| match mode {
        // Preserve: a node already in `snapshot` keeps its own prior
        // marker; a freshly computed node (absent from `snapshot`) is
        // unconditionally engine-owned.
        LayoutMode::Preserve => snapshot
            .position_of(id)
            .is_some_and(NodePosition::user_owned),
        // Automatic: every position in `result` was just computed by
        // `place_packed`, so every marker is engine-owned, regardless of
        // what it was before (module docs — the headline consequence).
        LayoutMode::Automatic => false,
    })
}

/// `snapshot`'s own stored positions, restricted to nodes still present in
/// `graph` — the pruning step that drops a removed node's stale entry
/// before handing the rest to [`place_incremental`] as its `existing`
/// input (module docs, "Removed nodes are pruned in both modes").
fn existing_placement_within_graph(graph: &LayoutGraph, snapshot: &LayoutSnapshot) -> Placement {
    Placement::from_positions(
        snapshot
            .positions()
            .filter(|position| graph.node(position.entity_id()).is_some())
            .map(|position| (position.entity_id().clone(), position.position())),
    )
}

/// Assembles a [`LayoutSnapshot`] from a computed `result`, keeping
/// `mode` and deciding each node's `userOwned` marker via `user_owned_of`
/// (the per-mode rule the module docs work through).
fn snapshot_from_placement(
    mode: LayoutMode,
    result: &Placement,
    user_owned_of: impl Fn(&EntityId) -> bool,
) -> LayoutSnapshot {
    let mut updated = LayoutSnapshot::new();
    updated.set_layout_mode(mode);
    for (id, &position) in result.iter() {
        updated.set_position(NodePosition::new(id.clone(), position, user_owned_of(id)));
    }
    updated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutGraph, LayoutNode, NodeKind, Position, assign_layers, place};
    use crate::model::EntityId;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn graph_with(node_ids: &[&str], edges: &[(&str, &str)]) -> LayoutGraph {
        let mut graph = LayoutGraph::new();
        for &node_id in node_ids {
            graph
                .add_node(LayoutNode::new(
                    id(node_id),
                    format!("s.{node_id}"),
                    NodeKind::Table,
                ))
                .unwrap();
        }
        for &(from, to) in edges {
            graph.add_edge(id(from), id(to)).unwrap();
        }
        graph
    }

    // --- (a) preserve mode: existing untouched, new nodes engine-owned ----

    #[test]
    fn preserve_mode_keeps_every_existing_position_and_its_own_user_owned_marker_and_places_new_nodes_as_engine_owned()
     {
        // The classic incremental.rs witness (task 6): a chain a -> c, then
        // a new node b inserted BETWEEN a and c. A full re-layout would move
        // c to a deeper layer -- proven below as a precondition -- so this
        // test genuinely distinguishes preserve mode from a naive full
        // recompute, not merely from "some function ran".
        let before = graph_with(&["a", "c"], &[("a", "c")]);
        let placed = place(&before, &assign_layers(&before));
        let a_before = placed.position_of(&id("a")).unwrap();
        let c_before = placed.position_of(&id("c")).unwrap();

        let mut snapshot = LayoutSnapshot::new();
        assert_eq!(snapshot.layout_mode(), LayoutMode::Preserve);
        // a was dragged by the user; c was placed by the engine and never
        // touched -- the two markers this test must witness surviving.
        snapshot.set_position(NodePosition::new(id("a"), a_before, true));
        snapshot.set_position(NodePosition::new(id("c"), c_before, false));

        let after = graph_with(&["a", "b", "c"], &[("a", "b"), ("b", "c"), ("a", "c")]);
        let full = place_packed(&after);
        assert_ne!(
            full.position_of(&id("c")).unwrap().y,
            c_before.y,
            "precondition: a full re-layout is expected to move c"
        );

        let result = apply_layout_mode(&after, &snapshot, &[ModelChange::Added(id("b"))]);

        assert_eq!(result.layout_mode(), LayoutMode::Preserve);
        assert_eq!(result.node_count(), 3);

        let a = result.position_of(&id("a")).unwrap();
        assert_eq!(a.position(), a_before, "a's position must be untouched");
        assert!(
            a.user_owned(),
            "a's own true marker must survive preserve mode"
        );

        let c = result.position_of(&id("c")).unwrap();
        assert_eq!(c.position(), c_before, "c's position must be untouched");
        assert!(
            !c.user_owned(),
            "c's own false marker must not flip to true just because it was preserved"
        );

        let b = result.position_of(&id("b")).unwrap();
        assert!(
            !b.user_owned(),
            "a freshly computed node must be marked engine-owned, never user-owned"
        );
    }

    // --- (b) automatic mode: full recompute discards prior ownership ------

    #[test]
    fn automatic_mode_recomputes_every_position_and_discards_every_prior_user_owned_marker() {
        // Same scene as the preserve-mode witness, so the two modes'
        // divergence on the SAME model change is directly comparable: c was
        // user-owned before, and automatic mode must both move it (proving
        // it really recomputed, not merely relabeled) and strip its marker.
        let before = graph_with(&["a", "c"], &[("a", "c")]);
        let placed = place(&before, &assign_layers(&before));
        let a_before = placed.position_of(&id("a")).unwrap();
        let c_before = placed.position_of(&id("c")).unwrap();

        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_layout_mode(LayoutMode::Automatic);
        snapshot.set_position(NodePosition::new(id("a"), a_before, false));
        // c was previously dragged by the user -- automatic mode's whole
        // point is that this opts the user OUT of manual control.
        snapshot.set_position(NodePosition::new(id("c"), c_before, true));

        let after = graph_with(&["a", "b", "c"], &[("a", "b"), ("b", "c"), ("a", "c")]);
        let full = place_packed(&after);
        assert_ne!(
            full.position_of(&id("c")).unwrap().y,
            c_before.y,
            "precondition: a full re-layout is expected to move c"
        );

        let result = apply_layout_mode(&after, &snapshot, &[ModelChange::Added(id("b"))]);

        assert_eq!(result.layout_mode(), LayoutMode::Automatic);
        assert_eq!(result.node_count(), 3);

        let c = result.position_of(&id("c")).unwrap();
        assert_eq!(
            c.position(),
            full.position_of(&id("c")).unwrap(),
            "automatic mode must match a full place_packed recompute"
        );
        assert_ne!(
            c.position(),
            c_before,
            "automatic mode must not preserve c's prior (user-dragged) position"
        );
        assert!(
            !c.user_owned(),
            "automatic mode must discard c's prior user-owned marker"
        );

        let a = result.position_of(&id("a")).unwrap();
        assert!(
            !a.user_owned(),
            "every resulting marker is engine-owned in automatic mode"
        );
    }

    // --- (c) degenerate: the graph has not actually changed ---------------

    #[test]
    fn preserve_mode_is_a_true_no_op_when_the_graph_has_not_actually_changed() {
        // Nothing is genuinely new to place, so place_incremental's own
        // "no new nodes" behavior makes this an exact no-op -- by
        // construction, not by coincidence.
        let graph = graph_with(&["a", "c"], &[("a", "c")]);
        let placed = place(&graph, &assign_layers(&graph));

        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_position(NodePosition::new(
            id("a"),
            placed.position_of(&id("a")).unwrap(),
            true,
        ));
        snapshot.set_position(NodePosition::new(
            id("c"),
            placed.position_of(&id("c")).unwrap(),
            false,
        ));

        // The caller believes something changed elsewhere (a different
        // diagram's own node, say) and invokes this service anyway; this
        // diagram's own graph is unchanged.
        let result = apply_layout_mode(
            &graph,
            &snapshot,
            &[ModelChange::Added(id("elsewhere_unrelated_table"))],
        );

        assert_eq!(
            result, snapshot,
            "preserve mode must be a true no-op when nothing is genuinely new"
        );
    }

    #[test]
    fn automatic_mode_reproduces_the_same_settled_positions_when_the_graph_has_not_actually_changed()
     {
        // Automatic mode does not detect "nothing changed" -- it always
        // recomputes -- but place_packed's own determinism means recomputing
        // an unchanged graph reproduces the identical positions, and the
        // markers were already false from the prior recompute, so the
        // visible result is still a no-op, even though the mechanism
        // differs from preserve mode's no-op above.
        let graph = graph_with(&["a", "b"], &[("a", "b")]);
        let packed = place_packed(&graph);

        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_layout_mode(LayoutMode::Automatic);
        snapshot.set_position(NodePosition::new(
            id("a"),
            packed.position_of(&id("a")).unwrap(),
            false,
        ));
        snapshot.set_position(NodePosition::new(
            id("b"),
            packed.position_of(&id("b")).unwrap(),
            false,
        ));

        let result = apply_layout_mode(
            &graph,
            &snapshot,
            &[ModelChange::Added(id("elsewhere_unrelated_table"))],
        );

        assert_eq!(
            result, snapshot,
            "recomputing an unchanged graph in automatic mode reproduces the settled positions"
        );
    }

    // --- (d) mode switching alone never moves anything --------------------

    #[test]
    fn switching_the_stored_mode_alone_with_no_model_change_never_moves_anything() {
        let graph = graph_with(&["a", "c"], &[("a", "c")]);
        let placed = place(&graph, &assign_layers(&graph));

        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_position(NodePosition::new(
            id("a"),
            placed.position_of(&id("a")).unwrap(),
            true,
        ));
        snapshot.set_position(NodePosition::new(
            id("c"),
            placed.position_of(&id("c")).unwrap(),
            false,
        ));
        // The mode flag alone is switched -- spec.md's own exception is
        // that this, by itself, must never move a node.
        snapshot.set_layout_mode(LayoutMode::Automatic);

        let result = apply_layout_mode(&graph, &snapshot, &[]);

        assert_eq!(
            result, snapshot,
            "switching modes alone, with no model change, must never move anything"
        );
        assert_eq!(result.layout_mode(), LayoutMode::Automatic);
    }

    #[test]
    fn an_empty_changes_slice_short_circuits_even_when_the_graph_itself_differs() {
        // Guards the exact shape the mode-switch exception depends on: this
        // function trusts `changes` as the sole gate and never
        // independently diffs `graph` against `snapshot` to decide whether
        // to run, so an empty slice is a hard no-op regardless of what the
        // graph looks like.
        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_position(NodePosition::new(id("a"), Position::new(0.0, 0.0), true));

        // The graph now has a genuinely new node `b` relative to `snapshot`,
        // yet `changes` reports nothing.
        let new_graph = graph_with(&["a", "b"], &[]);
        let result = apply_layout_mode(&new_graph, &snapshot, &[]);

        assert_eq!(result, snapshot);
        assert!(
            result.position_of(&id("b")).is_none(),
            "b must never be placed without a signaled change"
        );
    }

    // --- removed nodes are pruned in both modes ----------------------------

    #[test]
    fn preserve_mode_drops_a_stale_position_for_a_node_no_longer_in_the_graph() {
        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_position(NodePosition::new(id("gone"), Position::new(0.0, 0.0), true));
        snapshot.set_position(NodePosition::new(id("a"), Position::new(500.0, 0.0), false));

        let graph = graph_with(&["a"], &[]);
        let result = apply_layout_mode(&graph, &snapshot, &[ModelChange::Removed(id("gone"))]);

        assert_eq!(result.node_count(), 1);
        assert!(result.position_of(&id("gone")).is_none());
        assert!(result.position_of(&id("a")).is_some());
    }

    #[test]
    fn automatic_mode_never_carries_forward_a_removed_nodes_position() {
        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_layout_mode(LayoutMode::Automatic);
        snapshot.set_position(NodePosition::new(id("gone"), Position::new(0.0, 0.0), true));
        snapshot.set_position(NodePosition::new(id("a"), Position::new(500.0, 0.0), false));

        let graph = graph_with(&["a"], &[]);
        let result = apply_layout_mode(&graph, &snapshot, &[ModelChange::Removed(id("gone"))]);

        assert_eq!(result.node_count(), 1);
        assert!(result.position_of(&id("gone")).is_none());
    }

    // --- zero-node degenerate case -----------------------------------------

    #[test]
    fn an_empty_graph_yields_an_empty_snapshot_in_either_mode() {
        let empty_graph = LayoutGraph::new();
        let mut snapshot = LayoutSnapshot::new();
        snapshot.set_position(NodePosition::new(id("gone"), Position::new(0.0, 0.0), true));

        let preserved =
            apply_layout_mode(&empty_graph, &snapshot, &[ModelChange::Removed(id("gone"))]);
        assert_eq!(preserved.node_count(), 0);
        assert_eq!(preserved.layout_mode(), LayoutMode::Preserve);

        snapshot.set_layout_mode(LayoutMode::Automatic);
        let automatic =
            apply_layout_mode(&empty_graph, &snapshot, &[ModelChange::Removed(id("gone"))]);
        assert_eq!(automatic.node_count(), 0);
        assert_eq!(automatic.layout_mode(), LayoutMode::Automatic);
    }
}
