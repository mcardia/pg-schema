//! Packing — the Sugiyama pipeline's disconnected-component packing phase,
//! `specs/diagram-layout/tasks.md` task 5, the phase that runs *after* the
//! per-component layered placement tasks 3-4 built. This is spec.md's own
//! placement requirement: "Sugiyama-style layered placement (ADR-010) over
//! the FK graph computes initial positions per schema diagram; disconnected
//! components are packed without overlap", and plan.md's own named step
//! ("...runs Sugiyama-style phases (layering, crossing minimization,
//! coordinate assignment), packs disconnected components...") — packing is
//! explicitly a distinct step after the three phases, not folded into them.
//!
//! ## Why a distinct packing phase is needed — the gap this phase closes
//!
//! [`super::layering::assign_layers`] already lays out every disconnected
//! component's layers independently (each component's own sources land at
//! layer 0 with no special handling), and [`super::placement::place`] then
//! assigns `(x, y)` coordinates. But `place` is *not* component-aware: it
//! runs the barycenter crossing-reduction and priority coordinate-assignment
//! over the *whole* layer set at once, and nodes from two different
//! components legitimately share the same layer index (layering.rs's own
//! module docs). The priority method's within-layer separation therefore
//! *interleaves* the two components along the x-axis: it never places two
//! nodes at the exact same point (that invariant `place` holds by
//! construction, and its own property test proves it), but it readily
//! produces two components whose *bounding boxes overlap* — one component's
//! nodes drawn spatially inside another's footprint. A concrete witness: a
//! graph of one isolated node `m` plus a fan `r -> {a, b, c, d, e}` has
//! `place` put `m` at the fan's own layer-0 band, directly above child `a`,
//! so the single-node component's bounding box sits *inside* the fan
//! component's — visually intermingled. Point-overlap-freedom is a strictly
//! weaker property than bounding-box disjointness, and it is the latter that
//! "packed without overlap" requires. This phase closes exactly that gap.
//!
//! ## Approach — lay each component out in isolation, then pack the boxes
//!
//! [`place_packed`] decomposes the graph into its connected components
//! ([`connected_components`]), lays each one out *on its own sub-graph*
//! (`place` over just that component's nodes and edges — so each component's
//! internal arrangement is exactly the tasks 3-4 placement it would get as a
//! standalone diagram, never entangled with a sibling component's
//! within-layer separation), and then translates each whole component's
//! bounding box into a non-overlapping tiling. Packing only ever *translates*
//! a component — it never re-runs layering, crossing reduction, or
//! coordinate assignment on a component's insides — so every component's own
//! internal relative layout is preserved bit-for-bit, only shifted as a unit.
//!
//! ## Connected components — undirected reachability
//!
//! Packing cares about *visual* overlap, not FK direction, so components are
//! defined by **undirected** reachability: two nodes are in the same
//! component when some chain of FK edges (in either direction) connects them.
//! A self-loop (`from == to`) connects a node only to itself and so never
//! merges components; an isolated node (no incident FK edge) is its own
//! single-node component. The decomposition is a plain breadth-first sweep
//! over an undirected adjacency built from [`super::graph::LayoutGraph`]'s own
//! `edges` — the node set is one schema diagram's, small enough that a linear
//! sweep is the right tool over any heavier structure.
//!
//! ## Packing strategy — next-fit decreasing-height shelf packing
//!
//! Arranging axis-aligned rectangles into a compact, overlap-free region is
//! the classic **two-dimensional strip-packing** problem, which is NP-hard,
//! so the literature uses level (shelf) heuristics. This phase uses
//! **next-fit decreasing-height (NFDH)** — the simplest level heuristic
//! Coffman, Garey, Johnson & Tarjan analyse in "Performance bounds for
//! level-oriented two-dimensional packing algorithms", SIAM J. Comput.
//! 9(4):808-826, 1980: sort the component bounding boxes by height descending,
//! then place them left to right onto a single *open* "shelf" (a horizontal
//! level), and the moment the next box would exceed a target width, close that
//! shelf permanently — drop to a fresh shelf below and never revisit it or any
//! earlier one. Keeping only the current shelf open is exactly what
//! distinguishes NFDH from the costlier first-fit and best-fit variants of the
//! same paper, which re-scan every still-open shelf for each box. Each shelf's
//! height is that of its tallest box. A uniform [`COMPONENT_GUTTER`] separates
//! every box from its neighbour within a shelf and every shelf from the next,
//! so no two boxes ever touch, let alone overlap — the packing guarantee this
//! phase owes its callers holds by construction regardless of how many
//! components there are or how their sizes differ. A shelf heuristic is chosen
//! over a single-row arrangement (which is trivially overlap-free but grows
//! unboundedly wide, absurd for a many-component schema) because its
//! level-packing keeps the overall drawing's aspect ratio balanced; the target
//! width is picked (from the total boxed area) to aim at a roughly square
//! envelope. The target width affects only aspect ratio, never correctness: a
//! box wider than the target simply opens — and, as the first box on a fresh
//! shelf, is always placed on — its own shelf.
//!
//! ## Coordinate space
//!
//! Coordinates stay in the schema diagram's own logical space
//! ([`super::placement::Position`], model-files.md's Node position `x`/`y`),
//! the same units tasks 3-4 produce. [`LayoutGraph`] carries no node
//! dimensions (that is view/routing state), so component bounding boxes are
//! taken over node *centres* and the gutter is a nominal logical gap; the
//! canvas/routing layer refines against real table rectangles later, exactly
//! as `place` itself leaves that refinement downstream. Because every
//! component is translated so its bounding box's minimum corner lands on a
//! shelf origin at or right of the origin, a packed placement's coordinates
//! are all non-negative.

use super::super::model::EntityId;
use super::graph::{LayoutGraph, LayoutNode};
use super::layering::assign_layers;
use super::placement::{Placement, Position, place};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Nominal logical gap (matching [`super::placement`]'s own node-separation
/// scale) left between two component bounding boxes, both horizontally within
/// a shelf and vertically between shelves — a strictly positive gutter, so
/// packed component boxes never touch.
const COMPONENT_GUTTER: f64 = 220.0;

/// The connected components of `graph` under *undirected* reachability: two
/// nodes share a component when a chain of FK edges (in either direction)
/// connects them. Self-loops connect a node only to itself and never merge
/// components (module docs); an isolated node is its own single-node
/// component. Each component's node ids are returned in ascending
/// [`EntityId`] order, and the components themselves are ordered by their
/// smallest member id, so the decomposition is fully deterministic and
/// independent of node-insertion order. An empty graph yields no components.
pub fn connected_components(graph: &LayoutGraph) -> Vec<Vec<EntityId>> {
    let nodes: Vec<&EntityId> = graph.nodes().iter().map(|node| node.id()).collect();
    if nodes.is_empty() {
        return Vec::new();
    }

    let index_of: BTreeMap<&EntityId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(index, &id)| (id, index))
        .collect();

    // Undirected adjacency, self-loops excluded (they never link two nodes).
    let mut adjacency: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); nodes.len()];
    for edge in graph.edges() {
        let from = *index_of
            .get(edge.from())
            .expect("a layout edge endpoint is always a node in its own graph");
        let to = *index_of
            .get(edge.to())
            .expect("a layout edge endpoint is always a node in its own graph");
        if from != to {
            adjacency[from].insert(to);
            adjacency[to].insert(from);
        }
    }

    let mut component_of: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut components: Vec<Vec<EntityId>> = Vec::new();
    for start in 0..nodes.len() {
        if component_of[start].is_some() {
            continue;
        }
        let this_component = components.len();
        component_of[start] = Some(this_component);
        let mut queue: VecDeque<usize> = VecDeque::from([start]);
        let mut members: Vec<EntityId> = Vec::new();
        while let Some(vertex) = queue.pop_front() {
            members.push(nodes[vertex].clone());
            for &neighbour in &adjacency[vertex] {
                if component_of[neighbour].is_none() {
                    component_of[neighbour] = Some(this_component);
                    queue.push_back(neighbour);
                }
            }
        }
        members.sort();
        components.push(members);
    }

    // Order components by their smallest member so the result does not depend
    // on the order nodes happened to be added to the graph.
    components.sort_by(|a, b| a[0].cmp(&b[0]));
    components
}

/// Computes a placement for `graph` that lays every disconnected component
/// out independently and then packs the components' bounding boxes so no two
/// components ever overlap (module docs). Each component keeps its own tasks
/// 3-4 internal layout, translated as a whole. An empty graph yields an empty
/// [`Placement`] (never an error), matching [`place`]'s own zero-table
/// behaviour.
pub fn place_packed(graph: &LayoutGraph) -> Placement {
    let mut components: Vec<LaidOutComponent> = connected_components(graph)
        .into_iter()
        .map(|ids| LaidOutComponent::lay_out(graph, &ids))
        .collect();

    // NFDH: tallest box first; ties broken deterministically (wider first,
    // then by the component's representative — smallest — id).
    components.sort_by(|a, b| {
        b.height
            .total_cmp(&a.height)
            .then(b.width.total_cmp(&a.width))
            .then(a.representative.cmp(&b.representative))
    });

    let target_width = shelf_target_width(&components);

    let mut placed: Vec<(EntityId, Position)> = Vec::new();
    let mut shelf_x = 0.0f64;
    let mut shelf_y = 0.0f64;
    let mut shelf_height = 0.0f64;
    for component in &components {
        // Open a new shelf below when this box would overrun the target width
        // — but never for the first box on a shelf, so an over-wide component
        // still gets placed (module docs).
        if shelf_x > 0.0 && shelf_x + component.width > target_width {
            shelf_y += shelf_height + COMPONENT_GUTTER;
            shelf_x = 0.0;
            shelf_height = 0.0;
        }
        let dx = shelf_x - component.min_x;
        let dy = shelf_y - component.min_y;
        for (id, position) in &component.positions {
            placed.push((id.clone(), Position::new(position.x + dx, position.y + dy)));
        }
        shelf_x += component.width + COMPONENT_GUTTER;
        shelf_height = shelf_height.max(component.height);
    }

    Placement::from_positions(placed)
}

/// One connected component laid out in isolation: its own [`place`] positions
/// (in the component's own coordinate frame) plus the bounding box over those
/// positions, ready to be translated onto a shelf.
struct LaidOutComponent {
    /// The component's smallest node id — the deterministic tie-break key.
    representative: EntityId,
    /// Every `(node, position)` of the component in its own frame.
    positions: Vec<(EntityId, Position)>,
    min_x: f64,
    min_y: f64,
    width: f64,
    height: f64,
}

impl LaidOutComponent {
    /// Lays `ids` (one connected component of `graph`) out on its own
    /// sub-graph and records its bounding box. `ids` is always non-empty, so
    /// the placement — and therefore the bounding box — is well defined.
    fn lay_out(graph: &LayoutGraph, ids: &[EntityId]) -> Self {
        let sub = subgraph(graph, ids);
        let placement = place(&sub, &assign_layers(&sub));
        let positions: Vec<(EntityId, Position)> = placement
            .iter()
            .map(|(id, &position)| (id.clone(), position))
            .collect();

        let min_x = positions
            .iter()
            .map(|(_, p)| p.x)
            .fold(f64::INFINITY, f64::min);
        let max_x = positions
            .iter()
            .map(|(_, p)| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_y = positions
            .iter()
            .map(|(_, p)| p.y)
            .fold(f64::INFINITY, f64::min);
        let max_y = positions
            .iter()
            .map(|(_, p)| p.y)
            .fold(f64::NEG_INFINITY, f64::max);

        Self {
            representative: ids[0].clone(),
            positions,
            min_x,
            min_y,
            width: max_x - min_x,
            height: max_y - min_y,
        }
    }
}

/// The target shelf width for NFDH (module docs): the larger of the widest
/// component and the square root of the total boxed area (each box grown by
/// one gutter on each axis), aiming the overall envelope at a roughly square
/// aspect ratio. Always strictly positive when any component exists, since a
/// box's boxed area includes the positive gutter even for a zero-size
/// single-node component.
fn shelf_target_width(components: &[LaidOutComponent]) -> f64 {
    let total_boxed_area: f64 = components
        .iter()
        .map(|c| (c.width + COMPONENT_GUTTER) * (c.height + COMPONENT_GUTTER))
        .sum();
    let widest = components.iter().map(|c| c.width).fold(0.0, f64::max);
    widest.max(total_boxed_area.sqrt())
}

/// Builds the sub-graph of `graph` induced by `ids`: those nodes plus every
/// edge with both endpoints among them. Packing calls it with one connected
/// component (which, being closed under undirected adjacency, keeps every
/// incident edge, self-loops included); [`super::incremental`] reuses it —
/// hence `pub(super)` — to lay out the wholly-new region of an incremental
/// placement over just its own nodes.
pub(super) fn subgraph(graph: &LayoutGraph, ids: &[EntityId]) -> LayoutGraph {
    let id_set: BTreeSet<&EntityId> = ids.iter().collect();
    let mut sub = LayoutGraph::new();
    for id in ids {
        let node: &LayoutNode = graph
            .node(id)
            .expect("a component id is always a node in its own graph");
        sub.add_node(node.clone())
            .expect("component ids are unique within the component");
    }
    for edge in graph.edges() {
        if id_set.contains(edge.from()) && id_set.contains(edge.to()) {
            sub.add_edge(edge.from().clone(), edge.to().clone())
                .expect("both endpoints were added to the sub-graph above");
        }
    }
    sub
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutGraph, LayoutNode, NodeKind, assign_layers, place};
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

    /// A component's axis-aligned bounding box over the placed node centres,
    /// as `(min_x, max_x, min_y, max_y)`.
    fn bounding_box(placement: &Placement, ids: &[&str]) -> (f64, f64, f64, f64) {
        let points: Vec<Position> = ids
            .iter()
            .map(|n| {
                placement
                    .position_of(&id(n))
                    .expect("every component node is placed")
            })
            .collect();
        (
            points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
            points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
            points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
        )
    }

    /// Whether two `(min_x, max_x, min_y, max_y)` boxes overlap (share any
    /// area or edge/corner). Disjoint boxes are separated on at least one
    /// axis.
    fn boxes_overlap(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
        a.0 <= b.1 && b.0 <= a.1 && a.2 <= b.3 && b.2 <= a.3
    }

    // --- connected_components --------------------------------------------

    #[test]
    fn an_empty_graph_has_no_components() {
        assert!(connected_components(&LayoutGraph::new()).is_empty());
    }

    #[test]
    fn a_single_isolated_node_is_one_component() {
        let graph = graph_with(&["only"], &[]);
        assert_eq!(connected_components(&graph), vec![vec![id("only")]]);
    }

    #[test]
    fn two_disjoint_chains_are_two_components() {
        // a -> b and c -> d share no edge: two components.
        let graph = graph_with(&["a", "b", "c", "d"], &[("a", "b"), ("c", "d")]);
        assert_eq!(
            connected_components(&graph),
            vec![vec![id("a"), id("b")], vec![id("c"), id("d")]]
        );
    }

    #[test]
    fn undirected_reachability_merges_a_reversed_edge() {
        // b -> a and a -> c: undirected, all three are one component even
        // though no directed path visits all of them.
        let graph = graph_with(&["a", "b", "c"], &[("b", "a"), ("a", "c")]);
        assert_eq!(
            connected_components(&graph),
            vec![vec![id("a"), id("b"), id("c")]]
        );
    }

    #[test]
    fn a_self_loop_neither_merges_nor_splits_components() {
        // e has only a self-loop: still its own single-node component, and
        // the separate a -> b chain is untouched.
        let graph = graph_with(&["a", "b", "e"], &[("a", "b"), ("e", "e")]);
        assert_eq!(
            connected_components(&graph),
            vec![vec![id("a"), id("b")], vec![id("e")]]
        );
    }

    #[test]
    fn component_order_is_independent_of_node_insertion_order() {
        // z's chain is added first, but components sort by smallest member,
        // so a's component comes first regardless.
        let graph = graph_with(&["z", "y", "a", "b"], &[("z", "y"), ("a", "b")]);
        assert_eq!(
            connected_components(&graph),
            vec![vec![id("a"), id("b")], vec![id("y"), id("z")]]
        );
    }

    // --- place_packed: the gap this task closes ---------------------------

    #[test]
    fn packing_separates_an_isolated_node_that_bare_placement_interleaves() {
        // The live-investigated witness (module docs): an isolated node `m`
        // plus a fan `r -> {a, b, c, d, e}`. Bare `place` over the whole graph
        // puts `m` inside the fan component's bounding box — the two
        // components' boxes overlap. `place_packed` must separate them.
        let graph = graph_with(
            &["m", "r", "a", "b", "c", "d", "e"],
            &[("r", "a"), ("r", "b"), ("r", "c"), ("r", "d"), ("r", "e")],
        );
        let single = ["m"];
        let fan = ["r", "a", "b", "c", "d", "e"];

        // Bare placement interleaves the two components (documents the gap).
        let bare = place(&graph, &assign_layers(&graph));
        assert!(
            boxes_overlap(bounding_box(&bare, &single), bounding_box(&bare, &fan)),
            "bare place is expected to interleave the two components"
        );

        // Packing separates them.
        let packed = place_packed(&graph);
        assert!(
            !boxes_overlap(bounding_box(&packed, &single), bounding_box(&packed, &fan)),
            "packing must leave the two component boxes disjoint"
        );
    }

    #[test]
    fn two_components_of_different_sizes_do_not_overlap() {
        // A depth-4 chain and a depth-2 chain.
        let graph = graph_with(
            &["a1", "a2", "a3", "a4", "b1", "b2"],
            &[("a1", "a2"), ("a2", "a3"), ("a3", "a4"), ("b1", "b2")],
        );
        let packed = place_packed(&graph);
        let big = bounding_box(&packed, &["a1", "a2", "a3", "a4"]);
        let small = bounding_box(&packed, &["b1", "b2"]);
        assert!(!boxes_overlap(big, small));
    }

    #[test]
    fn three_components_are_pairwise_disjoint() {
        // A diamond, a chain, and an isolated node.
        let graph = graph_with(
            &["d1", "d2", "d3", "d4", "c1", "c2", "iso"],
            &[
                ("d1", "d2"),
                ("d1", "d3"),
                ("d2", "d4"),
                ("d3", "d4"),
                ("c1", "c2"),
            ],
        );
        let packed = place_packed(&graph);
        let boxes = [
            bounding_box(&packed, &["d1", "d2", "d3", "d4"]),
            bounding_box(&packed, &["c1", "c2"]),
            bounding_box(&packed, &["iso"]),
        ];
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                assert!(
                    !boxes_overlap(boxes[i], boxes[j]),
                    "components {i} and {j} overlap: {:?} vs {:?}",
                    boxes[i],
                    boxes[j]
                );
            }
        }
    }

    #[test]
    fn a_mix_of_single_node_and_multi_node_components_do_not_overlap() {
        // Two isolated nodes and one fan — the exact mix task 5 names.
        let graph = graph_with(&["p", "q", "f", "g", "h"], &[("f", "g"), ("f", "h")]);
        let packed = place_packed(&graph);
        let boxes = [
            bounding_box(&packed, &["p"]),
            bounding_box(&packed, &["q"]),
            bounding_box(&packed, &["f", "g", "h"]),
        ];
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                assert!(!boxes_overlap(boxes[i], boxes[j]));
            }
        }
    }

    // --- place_packed: internal layout is preserved -----------------------

    #[test]
    fn packing_preserves_each_components_internal_relative_layout() {
        // Two components. For each, the packed positions must equal the
        // component's own standalone `place` positions plus a single constant
        // offset — i.e. a pure translation, never a reshape.
        let graph = graph_with(
            &["a", "b", "c", "d", "p", "q", "r"],
            &[
                ("a", "b"),
                ("a", "c"),
                ("b", "d"),
                ("c", "d"),
                ("p", "q"),
                ("q", "r"),
            ],
        );
        let packed = place_packed(&graph);

        for ids in connected_components(&graph) {
            let sub = subgraph(&graph, &ids);
            let standalone = place(&sub, &assign_layers(&sub));

            // The offset measured from the first node must hold for all.
            let anchor = &ids[0];
            let packed_anchor = packed.position_of(anchor).unwrap();
            let standalone_anchor = standalone.position_of(anchor).unwrap();
            let dx = packed_anchor.x - standalone_anchor.x;
            let dy = packed_anchor.y - standalone_anchor.y;

            for node in &ids {
                let p = packed.position_of(node).unwrap();
                let s = standalone.position_of(node).unwrap();
                assert_eq!(
                    (p.x, p.y),
                    (s.x + dx, s.y + dy),
                    "node {node:?} is not a pure translation of its standalone layout"
                );
            }
        }
    }

    #[test]
    fn a_single_component_graph_is_placed_the_same_as_place_up_to_translation() {
        // With one component, packing must not reshape anything: the packed
        // layout equals `place` up to a constant offset.
        let graph = graph_with(
            &["orders", "customers", "regions"],
            &[("orders", "customers"), ("customers", "regions")],
        );
        let packed = place_packed(&graph);
        let direct = place(&graph, &assign_layers(&graph));

        let anchor = id("orders");
        let dx = packed.position_of(&anchor).unwrap().x - direct.position_of(&anchor).unwrap().x;
        let dy = packed.position_of(&anchor).unwrap().y - direct.position_of(&anchor).unwrap().y;
        for node in ["orders", "customers", "regions"] {
            let p = packed.position_of(&id(node)).unwrap();
            let d = direct.position_of(&id(node)).unwrap();
            assert_eq!((p.x, p.y), (d.x + dx, d.y + dy));
        }
    }

    // --- place_packed: coverage and edge cases ---------------------------

    #[test]
    fn an_empty_graph_yields_an_empty_packed_placement() {
        let packed = place_packed(&LayoutGraph::new());
        assert!(packed.is_empty());
        assert_eq!(packed.node_count(), 0);
    }

    #[test]
    fn packing_places_every_node_exactly_once() {
        let graph = graph_with(&["a", "b", "c", "d", "e"], &[("a", "b"), ("c", "d")]);
        let packed = place_packed(&graph);
        assert_eq!(packed.node_count(), 5);
        for node in ["a", "b", "c", "d", "e"] {
            assert!(packed.position_of(&id(node)).is_some());
        }
    }

    #[test]
    fn a_packed_placement_has_only_non_negative_coordinates() {
        let graph = graph_with(&["a", "b", "iso"], &[("a", "b")]);
        let packed = place_packed(&graph);
        for (_, position) in packed.iter() {
            assert!(position.x >= 0.0 && position.y >= 0.0);
        }
    }

    // --- property test ----------------------------------------------------

    fn arbitrary_graph() -> impl Strategy<Value = (usize, Vec<(usize, usize)>)> {
        (1usize..=14).prop_flat_map(|node_count| {
            // Deliberately sparse (at most `node_count` edges) so random
            // inputs frequently split into several components — the exact
            // regime this phase must pack.
            let edges = proptest::collection::vec((0..node_count, 0..node_count), 0..=node_count);
            (Just(node_count), edges)
        })
    }

    proptest! {
        /// Property: for ANY sparse random FK graph — arbitrary nodes and
        /// edges including self-loops, parallel edges, and cycles —
        /// `place_packed` never panics, places every node exactly once, and
        /// leaves every pair of distinct connected components' bounding boxes
        /// disjoint. Bounding-box disjointness is the "packed without overlap"
        /// invariant plan.md's placement test-strategy row names; it is
        /// strictly stronger than the point-overlap-freedom `place`'s own
        /// property test already guarantees, and it is the guarantee this
        /// phase exists to add.
        #[test]
        fn place_packed_never_overlaps_two_components(
            (node_count, edges) in arbitrary_graph(),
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

            let components = connected_components(&graph);
            let packed = place_packed(&graph);

            prop_assert_eq!(packed.node_count(), node_count);
            for node_id in &node_ids {
                prop_assert!(packed.position_of(&id(node_id)).is_some());
            }

            // Every pair of distinct components has disjoint bounding boxes.
            let boxes: Vec<(f64, f64, f64, f64)> = components
                .iter()
                .map(|ids| {
                    let refs: Vec<&str> = ids.iter().map(|i| i.as_str()).collect();
                    bounding_box(&packed, &refs)
                })
                .collect();
            for i in 0..boxes.len() {
                for j in (i + 1)..boxes.len() {
                    prop_assert!(
                        !boxes_overlap(boxes[i], boxes[j]),
                        "components {} and {} overlap: {:?} vs {:?}",
                        i, j, boxes[i], boxes[j]
                    );
                }
            }
        }
    }
}
