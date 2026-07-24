//! Incremental placement — the *preserve*-mode placement path,
//! `specs/diagram-layout/tasks.md` task 6, the last of the four placement
//! tasks (3-6) and the one spec.md's default layout mode rests on. This is
//! spec.md's Placement engine requirement's second sentence — "In *preserve*
//! mode, only new elements get computed positions, placed near their related
//! tables" — and the acceptance criterion it serves: "Given the default
//! *preserve my layout* mode, when the model gains new tables or relations,
//! then user positions are untouched, new elements are placed intelligently,
//! and lines re-route around the existing arrangement."
//!
//! ## The contract, read literally
//!
//! [`place_incremental`] takes the *current* [`LayoutGraph`] (possibly larger
//! than the one a previous layout ran on) plus the [`Placement`] already known
//! for some subset of its nodes, and returns a placement in which:
//!
//! - **every node present in the input placement keeps its exact prior
//!   `(x, y)`** — bit-for-bit, not approximately, and regardless of whether it
//!   was user-dragged or engine-computed. spec.md's *preserve* rule is about
//!   not disturbing the arrangement the user is looking at; the
//!   `userOwned` marker (`docs/reference/model-files.md`, Node position) is
//!   what a later policy service (task 12) and `LayoutStore` (task 11) consult
//!   to decide *whether* to call this function versus a full re-layout — it is
//!   not this function's concern. This function's job, once called, is to
//!   preserve *all* of what it is given.
//! - **only nodes absent from the input placement get freshly computed
//!   positions**, each placed near its already-known related tables.
//! - **no freshly-placed node coincides with any other node.**
//!
//! ## Why the tasks 3-5 pipeline is not reused wholesale
//!
//! The obvious-looking shortcut — run [`super::packing::place_packed`] (or the
//! [`super::placement::place`] pipeline) over the whole old+new graph and hope
//! it reproduces the old positions for old nodes — does **not** satisfy the
//! contract. A fresh layering is a function of the *whole* graph's topology:
//! adding one new node or edge can legitimately reassign layers, within-layer
//! ranks, and therefore coordinates to nodes that already had positions. The
//! textbook witness is a new node inserted *between* two existing ones in a
//! chain (`a -> c`, already placed, then `a -> b`, `b -> c` added): a
//! from-scratch longest-path layering pushes `c` from layer 1 down to layer 2,
//! moving it — exactly what *preserve* mode must not do. So this phase never
//! re-runs layering/ordering/coordinate assignment on an already-placed node.
//! It copies the input placement verbatim and only *adds* positions for new
//! nodes, which makes bit-for-bit preservation true by construction rather
//! than something to hope a re-layout happens to respect.
//!
//! ## Where new nodes go — anchor near already-placed related tables
//!
//! A new node is "placed near its related tables" by anchoring it at the
//! **centroid of its already-placed FK neighbours** (in either FK direction;
//! `LayoutGraph` edges are undirected for adjacency purposes here, matching
//! [`super::packing`]'s own component reasoning), then nudging it to the
//! nearest free grid spot if that centroid is occupied:
//!
//! - **one placed neighbour** → the centroid is that neighbour's own point,
//!   which is occupied, so the node lands one grid step off it: adjacent to
//!   the table it references.
//! - **several placed neighbours** → the centroid sits among them, the
//!   barycentric "middle of its relations" spot, snapped to a free point.
//! - **a new node whose only neighbours are *other* new nodes** is placed only
//!   after at least one of them has been placed, by a growth loop that repeats
//!   until no still-unplaced new node has a placed neighbour. A new chain
//!   hanging off an existing table therefore grows outward from that table,
//!   node by node.
//! - **a wholly-new node or component with no path to the existing
//!   arrangement at all** (its only edges, if any, are to other equally
//!   disconnected new nodes) cannot be anchored to anything already placed.
//!   These are laid out together by reusing task 5's packing
//!   ([`super::packing::place_packed`] over their induced sub-graph — so
//!   several wholly-new components are themselves packed without mutual
//!   overlap) and the whole packed block is translated clear to the right of
//!   everything placed so far. This is the same situation as calling this
//!   function with an *empty* prior placement, in which case *every* node is
//!   wholly-new and the result is a full packed layout — the natural
//!   degenerate case.
//!
//! ## Overlap semantics
//!
//! [`LayoutGraph`] deliberately carries no node dimensions (that is
//! view/routing state — see its module docs), so, exactly as tasks 4-5, this
//! phase reasons over node *centres* in the diagram's own logical coordinate
//! space. "No overlap" here therefore means what it means for
//! [`super::placement::place`]: no two distinct nodes share a point. This
//! phase guarantees the stronger, directional half the contract names — a
//! freshly-placed node is kept at least [`NEW_NODE_SPACING`] from *every*
//! already-occupied point (existing or previously-placed-new) — so it never
//! coincides with, and is visibly separated from, the arrangement it joins.
//! Pre-existing coincidences in a caller-supplied placement are preserved as
//! given (garbage in, garbage out for the prior); this phase simply never
//! *introduces* a new one. The canvas/routing layer refines against real
//! table rectangles later, the same downstream refinement `place` leaves open.
//!
//! ## Determinism
//!
//! New nodes are considered in ascending [`EntityId`] order (the growth loop
//! always picks the smallest-id eligible node), the free-spot search walks a
//! fixed outward ring order, and the wholly-new block reuses
//! [`super::packing::place_packed`]'s own deterministic layout — so the result
//! depends only on the graph and the prior placement, never on node-insertion
//! order, matching the rest of the layout module.

use super::super::model::EntityId;
use super::graph::LayoutGraph;
use super::packing::{place_packed, subgraph};
use super::placement::{Placement, Position};
use std::collections::{BTreeMap, BTreeSet};

/// Nominal logical gap (matching [`super::placement`]'s own node-separation
/// scale) used as both the grid step of the free-spot search and the minimum
/// clearance a freshly-placed node keeps from every already-occupied point, so
/// a new node never coincides with the arrangement it joins.
const NEW_NODE_SPACING: f64 = 220.0;

/// Computes a placement for `graph` in *preserve* mode: every node already in
/// `existing` keeps its exact prior position, and every node in `graph` absent
/// from `existing` gets a freshly computed position placed near its already-
/// known related tables (module docs). Never re-places an existing node, never
/// introduces a coincident pair, and never fails (an empty `graph` yields an
/// empty placement, an empty `existing` yields a full packed layout).
pub fn place_incremental(graph: &LayoutGraph, existing: &Placement) -> Placement {
    // Copy the prior placement verbatim — this is the bit-for-bit preservation
    // guarantee, true by construction because these entries are never touched
    // again, only added to.
    let mut positions: BTreeMap<EntityId, Position> =
        existing.iter().map(|(id, &p)| (id.clone(), p)).collect();

    // The new nodes: every graph node with no prior position, in ascending
    // EntityId order (a BTreeSet), so placement is order-independent.
    let mut remaining: BTreeSet<EntityId> = graph
        .nodes()
        .iter()
        .map(|node| node.id().clone())
        .filter(|id| !positions.contains_key(id))
        .collect();

    // Every occupied point, kept alongside `positions` so the free-spot search
    // stays a flat slice scan (the node set of one schema diagram is small).
    let mut occupied: Vec<Position> = positions.values().copied().collect();

    // Growth loop: repeatedly place the smallest-id remaining new node that has
    // at least one already-placed FK neighbour, anchored at their centroid.
    // Placing a node can make its still-new neighbours eligible next round, so
    // a new chain hanging off the existing arrangement grows outward from it.
    loop {
        let chosen = remaining.iter().find_map(|id| {
            neighbour_centroid(graph, id, &positions).map(|anchor| (id.clone(), anchor))
        });
        let Some((id, anchor)) = chosen else { break };
        let spot = find_free_spot(anchor, &occupied);
        positions.insert(id.clone(), spot);
        occupied.push(spot);
        remaining.remove(&id);
    }

    // Whatever remains is disconnected from everything already placed (a node
    // with a placed neighbour would have been taken above): one or more
    // wholly-new components. Lay them out together with task 5's packing over
    // their induced sub-graph, then translate the whole block clear to the
    // right of everything placed so far.
    if !remaining.is_empty() {
        let ids: Vec<EntityId> = remaining.iter().cloned().collect();
        let block = place_packed(&subgraph(graph, &ids));
        place_block_beside(&block, &mut positions);
    }

    Placement::from_positions(positions)
}

/// The distinct FK neighbours of `id` in `graph` (either direction, self-loops
/// excluded), in ascending [`EntityId`] order.
fn neighbours(graph: &LayoutGraph, id: &EntityId) -> BTreeSet<EntityId> {
    let mut set = BTreeSet::new();
    for edge in graph.edges_from(id) {
        if edge.to() != id {
            set.insert(edge.to().clone());
        }
    }
    for edge in graph.edges_to(id) {
        if edge.from() != id {
            set.insert(edge.from().clone());
        }
    }
    set
}

/// The centroid of `id`'s already-placed neighbours — the anchor a new node is
/// pulled toward — or `None` when none of its neighbours has a position yet.
fn neighbour_centroid(
    graph: &LayoutGraph,
    id: &EntityId,
    positions: &BTreeMap<EntityId, Position>,
) -> Option<Position> {
    let placed: Vec<Position> = neighbours(graph, id)
        .iter()
        .filter_map(|neighbour| positions.get(neighbour).copied())
        .collect();
    if placed.is_empty() {
        return None;
    }
    let count = placed.len() as f64;
    let x = placed.iter().map(|p| p.x).sum::<f64>() / count;
    let y = placed.iter().map(|p| p.y).sum::<f64>() / count;
    Some(Position::new(x, y))
}

/// The first point on an outward square-ring grid centred at `anchor` (step
/// [`NEW_NODE_SPACING`]) that is at least [`NEW_NODE_SPACING`] from every
/// `occupied` point. Ring 0 is the anchor itself; a ring at radius r is scanned
/// in a fixed order. Because `occupied` is finite while the grid is infinite, a
/// free point always exists within a bounded number of rings; a guaranteed-
/// clear far point keeps the function total in the unreachable exhausted case.
fn find_free_spot(anchor: Position, occupied: &[Position]) -> Position {
    let max_ring = occupied.len() + 2;
    for ring in 0..=max_ring {
        for (i, j) in ring_offsets(ring) {
            let candidate = Position::new(
                anchor.x + i as f64 * NEW_NODE_SPACING,
                anchor.y + j as f64 * NEW_NODE_SPACING,
            );
            if is_free(candidate, occupied) {
                return candidate;
            }
        }
    }
    far_right_free_spot(anchor, occupied)
}

/// The integer grid offsets at Chebyshev distance exactly `ring` from the
/// origin, in a fixed (row-major) order. Ring 0 is just the origin.
fn ring_offsets(ring: usize) -> Vec<(i64, i64)> {
    if ring == 0 {
        return vec![(0, 0)];
    }
    let r = ring as i64;
    let mut cells = Vec::new();
    for i in -r..=r {
        for j in -r..=r {
            if i.abs().max(j.abs()) == r {
                cells.push((i, j));
            }
        }
    }
    cells
}

/// Whether `candidate` clears every `occupied` point by at least
/// [`NEW_NODE_SPACING`] — the no-overlap test (module docs).
fn is_free(candidate: Position, occupied: &[Position]) -> bool {
    occupied
        .iter()
        .all(|&p| distance(candidate, p) >= NEW_NODE_SPACING)
}

/// A point guaranteed clear of every `occupied` point: one spacing to the right
/// of the rightmost occupied column keeps it at least [`NEW_NODE_SPACING`] from
/// all of them. Falls back to `anchor` only when nothing is occupied.
fn far_right_free_spot(anchor: Position, occupied: &[Position]) -> Position {
    let max_x = occupied
        .iter()
        .map(|p| p.x)
        .fold(f64::NEG_INFINITY, f64::max);
    if max_x.is_finite() {
        Position::new(max_x + NEW_NODE_SPACING, anchor.y)
    } else {
        anchor
    }
}

/// The Euclidean distance between two points.
fn distance(a: Position, b: Position) -> f64 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}

/// Translates the packed `block` of wholly-new components so its left edge sits
/// one spacing to the right of everything already in `positions` (its top edge
/// aligned to the existing top), then adds its nodes. Because every block point
/// then has a strictly greater `x` than every prior point, the block never
/// overlaps the existing arrangement. With nothing placed yet, the block is
/// added at its own origin (the empty-prior full-layout case).
fn place_block_beside(block: &Placement, positions: &mut BTreeMap<EntityId, Position>) {
    if block.is_empty() {
        return;
    }
    let block_min_x = block.iter().map(|(_, p)| p.x).fold(f64::INFINITY, f64::min);
    let block_min_y = block.iter().map(|(_, p)| p.y).fold(f64::INFINITY, f64::min);

    let (dx, dy) = if positions.is_empty() {
        (0.0, 0.0)
    } else {
        let placed_max_x = positions
            .values()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let placed_min_y = positions
            .values()
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min);
        (
            placed_max_x + NEW_NODE_SPACING - block_min_x,
            placed_min_y - block_min_y,
        )
    };

    for (id, p) in block.iter() {
        positions.insert(id.clone(), Position::new(p.x + dx, p.y + dy));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{
        LayoutGraph, LayoutNode, NodeKind, Placement, Position, assign_layers, place,
    };
    use crate::model::EntityId;
    use proptest::prelude::*;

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

    /// A placement over an explicit `(id, x, y)` list.
    fn placement_of(entries: &[(&str, f64, f64)]) -> Placement {
        Placement::from_positions(
            entries
                .iter()
                .map(|&(node, x, y)| (id(node), Position::new(x, y))),
        )
    }

    fn dist(a: Position, b: Position) -> f64 {
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        (dx * dx + dy * dy).sqrt()
    }

    /// Every distinct pair of placed nodes occupies a distinct point.
    fn assert_pairwise_distinct(placement: &Placement) {
        let points: Vec<(&EntityId, Position)> = placement.iter().map(|(id, &p)| (id, p)).collect();
        for (i, (id_a, pa)) in points.iter().enumerate() {
            for (id_b, pb) in &points[i + 1..] {
                assert!(
                    pa.x != pb.x || pa.y != pb.y,
                    "{id_a:?} and {id_b:?} both at ({}, {})",
                    pa.x,
                    pa.y
                );
            }
        }
    }

    // --- the load-bearing preservation guarantee -------------------------

    #[test]
    fn every_existing_position_is_kept_bit_for_bit_even_when_a_new_node_relayers_the_graph() {
        // Prior layout of the chain a -> c: a in layer 0, c in layer 1.
        let before = graph_with(&["a", "c"], &[("a", "c")]);
        let existing = place(&before, &assign_layers(&before));
        let c_before = existing.position_of(&id("c")).unwrap();
        let a_before = existing.position_of(&id("a")).unwrap();

        // The model gains a new table b *between* a and c: a -> b, b -> c
        // (plus the still-present a -> c). A from-scratch layering would push
        // c from layer 1 to layer 2 — moving it. This documents that a naive
        // full re-layout WOULD move an existing node, so the test genuinely
        // distinguishes incremental placement from re-running the pipeline.
        let after = graph_with(&["a", "b", "c"], &[("a", "b"), ("b", "c"), ("a", "c")]);
        let full = place(&after, &assign_layers(&after));
        assert_ne!(
            full.position_of(&id("c")).unwrap().y,
            c_before.y,
            "precondition: a full re-layout is expected to move c"
        );

        let result = place_incremental(&after, &existing);

        // Preserve mode keeps a and c exactly where they were.
        assert_eq!(result.position_of(&id("a")), Some(a_before));
        assert_eq!(result.position_of(&id("c")), Some(c_before));
        // And the new node b gets a computed position.
        assert!(result.position_of(&id("b")).is_some());
        assert_eq!(result.node_count(), 3);
        assert_pairwise_distinct(&result);
    }

    // --- anchoring: near the RELATED table, not just any table -----------

    #[test]
    fn a_new_node_is_placed_near_its_single_related_table_not_an_unrelated_far_one() {
        // Two existing tables: `near` at the origin, `far` a long way off. The
        // new node references only `near`, so it must land beside `near`.
        let existing = placement_of(&[("near", 0.0, 0.0), ("far", 10_000.0, 0.0)]);
        let graph = graph_with(&["far", "near", "fresh"], &[("fresh", "near")]);

        let result = place_incremental(&graph, &existing);
        let fresh = result.position_of(&id("fresh")).unwrap();

        // Existing positions untouched.
        assert_eq!(
            result.position_of(&id("near")),
            Some(Position::new(0.0, 0.0))
        );
        assert_eq!(
            result.position_of(&id("far")),
            Some(Position::new(10_000.0, 0.0))
        );
        // Placed near its related table, not the unrelated far one.
        assert!(
            dist(fresh, Position::new(0.0, 0.0)) < dist(fresh, Position::new(10_000.0, 0.0)),
            "fresh landed nearer the unrelated far table: {fresh:?}"
        );
        // "Near" is one grid step off the related table (its centroid is that
        // table's own occupied point), never coincident with it.
        assert!(dist(fresh, Position::new(0.0, 0.0)) >= NEW_NODE_SPACING);
        assert!(dist(fresh, Position::new(0.0, 0.0)) <= 2.0 * NEW_NODE_SPACING);
    }

    #[test]
    fn a_new_node_with_several_related_tables_is_anchored_among_them() {
        // p and q are the related tables; d is an unrelated decoy far away.
        // The new node references p and q, so it anchors at their centroid.
        let existing = placement_of(&[("p", 0.0, 0.0), ("q", 600.0, 0.0), ("d", 0.0, 10_000.0)]);
        let graph = graph_with(&["d", "p", "q", "r"], &[("r", "p"), ("r", "q")]);

        let result = place_incremental(&graph, &existing);
        let r = result.position_of(&id("r")).unwrap();

        let centroid = Position::new(300.0, 0.0);
        // Anchored among p and q: within a grid step of their centroid, and
        // far nearer that centroid than the unrelated decoy.
        assert!(
            dist(r, centroid) <= NEW_NODE_SPACING,
            "r not anchored among its related tables: {r:?}"
        );
        assert!(dist(r, centroid) < dist(r, Position::new(0.0, 10_000.0)));
        assert_pairwise_distinct(&result);
    }

    // --- wholly-new / disconnected ---------------------------------------

    #[test]
    fn a_wholly_new_disconnected_node_is_placed_clear_of_the_existing_arrangement() {
        // Existing arrangement: a small connected pair. The new node has no FK
        // to anything, existing or new — a wholly-new single-node component.
        let existing = placement_of(&[("x", 0.0, 0.0), ("y", 0.0, 160.0)]);
        let graph = graph_with(&["iso", "x", "y"], &[("x", "y")]);

        let result = place_incremental(&graph, &existing);
        let iso = result.position_of(&id("iso")).unwrap();

        // Existing kept.
        assert_eq!(result.position_of(&id("x")), Some(Position::new(0.0, 0.0)));
        assert_eq!(
            result.position_of(&id("y")),
            Some(Position::new(0.0, 160.0))
        );
        // Placed clear of the existing arrangement (to the right of it) and
        // not coincident with any existing node.
        assert!(
            iso.x >= NEW_NODE_SPACING,
            "iso not cleared to the side: {iso:?}"
        );
        assert!(dist(iso, Position::new(0.0, 0.0)) >= NEW_NODE_SPACING);
        assert!(dist(iso, Position::new(0.0, 160.0)) >= NEW_NODE_SPACING);
    }

    #[test]
    fn a_wholly_new_component_reuses_packing_and_stays_disjoint_from_existing() {
        // A wholly-new two-node component (m -> n), disconnected from the
        // single existing node. Both new nodes are placed, clear of `e`.
        let existing = placement_of(&[("e", 0.0, 0.0)]);
        let graph = graph_with(&["e", "m", "n"], &[("m", "n")]);

        let result = place_incremental(&graph, &existing);
        assert_eq!(result.node_count(), 3);
        assert_eq!(result.position_of(&id("e")), Some(Position::new(0.0, 0.0)));

        let m = result.position_of(&id("m")).unwrap();
        let n = result.position_of(&id("n")).unwrap();
        for p in [m, n] {
            assert!(
                dist(p, Position::new(0.0, 0.0)) >= NEW_NODE_SPACING,
                "new component node {p:?} overlaps the existing arrangement"
            );
        }
        assert_pairwise_distinct(&result);
    }

    // --- the composite case ----------------------------------------------

    #[test]
    fn several_new_nodes_some_chained_to_existing_some_wholly_new_are_all_placed() {
        // e is the single existing table. n1 references e; n2 references n1
        // (so n2 is near existing only transitively). iso1 -> iso2 is a
        // wholly-new component with no path to e at all.
        let existing = placement_of(&[("e", 0.0, 0.0)]);
        let graph = graph_with(
            &["e", "n1", "n2", "iso1", "iso2"],
            &[("n1", "e"), ("n2", "n1"), ("iso1", "iso2")],
        );

        let result = place_incremental(&graph, &existing);

        assert_eq!(result.node_count(), 5);
        assert_eq!(result.position_of(&id("e")), Some(Position::new(0.0, 0.0)));
        for node in ["n1", "n2", "iso1", "iso2"] {
            assert!(
                result.position_of(&id(node)).is_some(),
                "{node} was not placed"
            );
        }

        // n1 grows off e; n2 grows off n1.
        let e = Position::new(0.0, 0.0);
        let n1 = result.position_of(&id("n1")).unwrap();
        let n2 = result.position_of(&id("n2")).unwrap();
        assert!(
            dist(n1, e) <= 2.0 * NEW_NODE_SPACING,
            "n1 not near e: {n1:?}"
        );
        assert!(
            dist(n2, n1) <= 2.0 * NEW_NODE_SPACING,
            "n2 not near n1: {n2:?}"
        );

        // The wholly-new component is placed clear of the e/n1/n2 region.
        let iso1 = result.position_of(&id("iso1")).unwrap();
        let iso2 = result.position_of(&id("iso2")).unwrap();
        let chain_max_x = [e.x, n1.x, n2.x]
            .into_iter()
            .fold(f64::NEG_INFINITY, f64::max);
        for p in [iso1, iso2] {
            assert!(
                p.x > chain_max_x,
                "wholly-new node {p:?} not cleared past the chain (max x {chain_max_x})"
            );
        }
        assert_pairwise_distinct(&result);
    }

    // --- degenerate cases -------------------------------------------------

    #[test]
    fn a_graph_with_no_new_nodes_returns_the_existing_placement_unchanged() {
        let graph = graph_with(&["a", "b"], &[("a", "b")]);
        let existing = place(&graph, &assign_layers(&graph));

        let result = place_incremental(&graph, &existing);
        assert_eq!(result, existing);
    }

    #[test]
    fn an_empty_existing_placement_lays_out_the_whole_graph() {
        // No prior positions: every node is wholly-new, so the result is a
        // full packed layout — every node placed, all distinct.
        let graph = graph_with(&["a", "b", "c", "d"], &[("a", "b"), ("c", "d")]);
        let result = place_incremental(&graph, &Placement::default());

        assert_eq!(result.node_count(), 4);
        for node in ["a", "b", "c", "d"] {
            assert!(result.position_of(&id(node)).is_some());
        }
        assert_pairwise_distinct(&result);
    }

    #[test]
    fn an_empty_graph_and_empty_existing_yield_an_empty_placement() {
        let result = place_incremental(&LayoutGraph::new(), &Placement::default());
        assert!(result.is_empty());
        assert_eq!(result.node_count(), 0);
    }

    // --- property test ----------------------------------------------------

    fn arbitrary_graph_and_membership()
    -> impl Strategy<Value = (usize, Vec<(usize, usize)>, Vec<bool>)> {
        (1usize..=10).prop_flat_map(|node_count| {
            let edges =
                proptest::collection::vec((0..node_count, 0..node_count), 0..=node_count * 2);
            let membership = proptest::collection::vec(any::<bool>(), node_count..=node_count);
            (Just(node_count), edges, membership)
        })
    }

    proptest! {
        /// Property: for ANY FK graph and ANY subset of its nodes given
        /// arbitrary (distinct) prior positions, `place_incremental`
        /// (1) keeps every prior position bit-for-bit, (2) places every graph
        /// node exactly once, and (3) never places two distinct nodes at the
        /// same point. (1) is the *preserve*-mode guarantee this task exists
        /// to make; (3) is the no-overlap invariant, holding across the whole
        /// input space the hand-written cases sample only at points.
        #[test]
        fn place_incremental_preserves_priors_and_never_overlaps(
            (node_count, edges, membership) in arbitrary_graph_and_membership(),
        ) {
            let node_ids: Vec<String> = (0..node_count).map(|i| format!("n{i}")).collect();
            let mut graph = LayoutGraph::new();
            for node_id in &node_ids {
                graph
                    .add_node(LayoutNode::new(
                        id(node_id),
                        format!("s.{node_id}"),
                        NodeKind::Table,
                    ))
                    .unwrap();
            }
            for &(from, to) in &edges {
                graph
                    .add_edge(id(&node_ids[from]), id(&node_ids[to]))
                    .unwrap();
            }

            // A distinct prior position for each "existing" node: x = index
            // times a wide gap guarantees distinctness and generous spread.
            let existing = Placement::from_positions(
                (0..node_count)
                    .filter(|&i| membership[i])
                    .map(|i| (id(&node_ids[i]), Position::new(i as f64 * 1000.0, (i % 3) as f64 * 700.0))),
            );

            let result = place_incremental(&graph, &existing);

            // (1) priors preserved bit-for-bit.
            for i in 0..node_count {
                if membership[i] {
                    prop_assert_eq!(
                        result.position_of(&id(&node_ids[i])),
                        existing.position_of(&id(&node_ids[i]))
                    );
                }
            }

            // (2) every node placed exactly once.
            prop_assert_eq!(result.node_count(), node_count);
            for node_id in &node_ids {
                prop_assert!(result.position_of(&id(node_id)).is_some());
            }

            // (3) no two distinct nodes share a point.
            let points: Vec<Position> = result.iter().map(|(_, &p)| p).collect();
            for i in 0..points.len() {
                for j in (i + 1)..points.len() {
                    prop_assert!(
                        points[i].x != points[j].x || points[i].y != points[j].y,
                        "two nodes overlap at ({}, {})",
                        points[i].x,
                        points[i].y
                    );
                }
            }
        }
    }
}
