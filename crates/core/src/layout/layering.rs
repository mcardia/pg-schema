//! Layering — the Sugiyama pipeline's cycle-removal (phase 1) and
//! layer-assignment (phase 2) phases, computed over a [`LayoutGraph`]'s FK
//! edges. This is the first placement phase ADR-010's Sugiyama-style
//! layered placement decision (`specs/diagram-layout/tasks.md` task 3)
//! rests on; crossing minimization and coordinate assignment (task 4) and
//! disconnected-component packing (task 5) are later phases that consume
//! this one's output.
//!
//! ## Why cycle removal is not optional
//!
//! The classic Sugiyama framework (Sugiyama, Tagawa & Toda, "Methods for
//! Visual Understanding of Hierarchical System Structures", IEEE SMC-11(2),
//! 1981 — the design paper ADR-010 and plan.md name) assigns each node an
//! integer *layer* such that every edge spans from a lower layer to a
//! higher one. That is only well-defined on a directed *acyclic* graph: a
//! topological layering of a graph containing a directed cycle does not
//! exist. Real PostgreSQL schemas legitimately contain FK cycles — a pair
//! of tables with mutual FKs, a longer cycle through several tables, or a
//! self-referencing FK (`employees.manager_id -> employees`). So phase 1
//! must first make the graph acyclic before phase 2 can layer it.
//!
//! ## Phase 1 — cycle removal via a greedy feedback arc set
//!
//! Making a digraph acyclic by removing (here: reversing, for layering
//! purposes only) the fewest edges is the *minimum feedback arc set*
//! problem, which is NP-hard, so the framework literature uses a heuristic.
//! This module implements the greedy heuristic of **Eades, Lin & Smyth, "A
//! fast and effective heuristic for the feedback arc set problem",
//! Information Processing Letters 47(6):319-323, 1993** (the standard
//! greedy cycle-removal step for Sugiyama-style layout — Di Battista,
//! Eades, Tamassia & Tollis, "Graph Drawing: Algorithms for the
//! Visualization of Graphs", Prentice Hall, 1999, §9.4). It computes a
//! linear vertex sequence by repeatedly peeling off sinks (to the sequence
//! tail) and sources (to the head) and, when neither remains, the vertex
//! maximizing `out-degree - in-degree` (to the head); the edges that run
//! *backward* in the resulting sequence are the feedback arc set. The
//! heuristic is linear-time and comes with a proven quality bound (a small
//! feedback set), which matters because reversing fewer edges yields a more
//! natural layering than a coarser scheme (such as reversing every DFS
//! back edge) would.
//!
//! The feedback edges are only *reversed for the purpose of computing
//! layers*: they are still real FK edges the graph carries, which the
//! routing engine (tasks 7+) will draw a connector for. This module does
//! not mutate the input [`LayoutGraph`]; it reports the feedback edges (in
//! their original orientation) alongside the layer assignment so a later
//! phase can account for them.
//!
//! ## Phase 2 — longest-path layer assignment
//!
//! Over the now-acyclic constraint set (original edges, feedback edges
//! reversed), each node's layer is the length of the longest path to it
//! from a source: a node with no incoming constraint edge is layer 0, and
//! every other node sits one layer below its deepest predecessor. This is
//! the simplest classic Sugiyama layering (Di Battista et al. §9.1, also
//! called longest-path or topological layering); it minimizes the number
//! of layers and needs no tuning, a reasonable default for this task
//! absent a stronger reason to prefer a width- or balance-optimizing
//! variant. Layer 0 is the set of nodes with no incoming FK edge in the
//! acyclified graph; whether that end of the layering is drawn at the top
//! or the bottom is coordinate assignment's concern (task 4), not this
//! phase's.
//!
//! ## Self-loops, parallel edges, disconnected components
//!
//! - A **self-loop** (a self-referencing FK, `from == to`) is its own
//!   trivial one-node cycle. It can never be part of a multi-node cycle and
//!   never constrains a node's own layer, so it is excluded from both the
//!   feedback-arc-set computation and the layering constraints entirely: it
//!   never appears as a feedback edge and never shifts any layer. (It
//!   remains in the graph's edge set for routing to draw later.)
//! - **Parallel edges** (more than one FK between the same ordered pair)
//!   carry no extra layering information — the pair's precedence is the
//!   same whether stated once or twice — so they are collapsed to a single
//!   directed edge for both phases.
//! - **Disconnected components** need no special handling: longest-path
//!   layering is defined per node from its own predecessors, so each
//!   connected component is layered independently and correctly, every
//!   component's sources landing at layer 0. Packing the components apart
//!   without overlap is a separate concern (task 5); this phase only has to
//!   not misbehave when more than one component is present.
//!
//! ## What this phase deliberately does not do
//!
//! No within-layer ordering and no `(x, y)` coordinates: those are crossing
//! minimization and coordinate assignment (task 4). A layer number is an
//! intermediate value that phase consumes, not itself persisted data
//! (`docs/reference/model-files.md` persists only final node positions).

use super::super::model::EntityId;
use super::graph::LayoutGraph;
use std::collections::{BTreeMap, BTreeSet};

/// One FK edge the layering treated as reversed to break a cycle (the
/// feedback arc set of phase 1), reported in its *original* orientation:
/// `from` is the referencing table, `to` the referenced table, exactly as
/// the input [`super::graph::LayoutEdge`] recorded it. A self-loop is never
/// a feedback edge (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackEdge {
    from: EntityId,
    to: EntityId,
}

impl FeedbackEdge {
    /// The referencing table's own id (the FK edge's original `from`).
    pub fn from(&self) -> &EntityId {
        &self.from
    }

    /// The referenced table's own id (the FK edge's original `to`).
    pub fn to(&self) -> &EntityId {
        &self.to
    }
}

/// The result of the layering phase: a layer index per node, plus the
/// feedback arc set phase 1 reversed to make the graph acyclic. Layer
/// indices start at 0 (nodes with no incoming FK edge in the acyclified
/// graph) and increase downward through the partial order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layering {
    layer_of: BTreeMap<EntityId, usize>,
    feedback_edges: Vec<FeedbackEdge>,
}

impl Layering {
    /// This node's assigned layer, or `None` if it is not in the graph the
    /// layering was computed over.
    pub fn layer_of(&self, id: &EntityId) -> Option<usize> {
        self.layer_of.get(id).copied()
    }

    /// The number of layers: one more than the highest assigned layer
    /// index, or 0 for an empty graph.
    pub fn layer_count(&self) -> usize {
        self.layer_of.values().max().map(|max| max + 1).unwrap_or(0)
    }

    /// Every node assigned to `layer`, sorted by [`EntityId`] for a stable,
    /// caller-independent order.
    pub fn nodes_in_layer(&self, layer: usize) -> Vec<&EntityId> {
        let mut ids: Vec<&EntityId> = self
            .layer_of
            .iter()
            .filter(|&(_, &node_layer)| node_layer == layer)
            .map(|(id, _)| id)
            .collect();
        ids.sort();
        ids
    }

    /// The number of nodes the layering covers.
    pub fn node_count(&self) -> usize {
        self.layer_of.len()
    }

    /// `true` when the layering covers no nodes (the zero-table case).
    pub fn is_empty(&self) -> bool {
        self.layer_of.is_empty()
    }

    /// The feedback arc set phase 1 reversed to make the graph acyclic —
    /// the FK edges that run "upward" against the layering — sorted by
    /// `(from, to)` for a stable order. Empty for an acyclic input.
    ///
    /// The returned set is deduplicated by unique `(from, to)` pair, not one
    /// entry per real [`super::graph::LayoutEdge`]: parallel FK edges between
    /// the same ordered pair — which [`super::graph::LayoutGraph`]
    /// deliberately keeps distinct (its own `add_edge` does not deduplicate)
    /// — collapse to a single directed edge for layering, so a
    /// feedback-oriented pair appears here exactly once no matter how many
    /// real edges share it. A consumer asking whether a specific real edge
    /// was reversed should therefore test `(from, to)` pair membership, not
    /// assume a 1:1 correspondence with
    /// [`super::graph::LayoutGraph::edges`]'s own count.
    pub fn feedback_edges(&self) -> &[FeedbackEdge] {
        &self.feedback_edges
    }
}

/// Computes a Sugiyama layer assignment for `graph`: breaks any FK cycles
/// with a greedy feedback arc set (phase 1) and assigns each node a layer
/// by longest path (phase 2). See the module docs for the algorithms and
/// their handling of self-loops, parallel edges, and disconnected
/// components. An empty graph yields an empty [`Layering`] (never an
/// error).
pub fn assign_layers(graph: &LayoutGraph) -> Layering {
    // Work with node indices internally; the node set is small (one schema
    // diagram) so `BTreeMap`/`BTreeSet` keep the whole pass deterministic
    // without an index/id round-trip mattering for speed.
    let nodes: Vec<&EntityId> = graph.nodes().iter().map(|node| node.id()).collect();
    if nodes.is_empty() {
        return Layering {
            layer_of: BTreeMap::new(),
            feedback_edges: Vec::new(),
        };
    }

    let index_of: BTreeMap<&EntityId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(index, &id)| (id, index))
        .collect();

    // Collapse the FK edges to unique directed pairs, dropping self-loops:
    // parallel edges add no layering information and a self-loop is a
    // trivial one-node cycle that must not enter the feedback-arc-set
    // computation (module docs).
    let mut unique_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
    for edge in graph.edges() {
        let from = *index_of
            .get(edge.from())
            .expect("a layout edge endpoint is always a node in its own graph");
        let to = *index_of
            .get(edge.to())
            .expect("a layout edge endpoint is always a node in its own graph");
        if from != to {
            unique_edges.insert((from, to));
        }
    }

    let order = greedy_vertex_sequence(&nodes, &unique_edges);
    let mut position = vec![0usize; nodes.len()];
    for (rank, &index) in order.iter().enumerate() {
        position[index] = rank;
    }

    // Phase 1 result applied to phase 2 input: an edge that runs backward
    // in `order` is a feedback edge — reverse it so every layering
    // constraint runs forward (low position to high), which makes `order`
    // itself a topological order of the constraint set.
    let mut predecessors: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut feedback: Vec<(usize, usize)> = Vec::new();
    for &(from, to) in &unique_edges {
        if position[from] < position[to] {
            predecessors[to].push(from);
        } else {
            predecessors[from].push(to);
            feedback.push((from, to));
        }
    }

    // Phase 2: longest-path layering. Processing nodes in `order` visits
    // every predecessor before the node it constrains, so a single forward
    // pass suffices.
    let mut layer = vec![0usize; nodes.len()];
    for &index in &order {
        let deepest = predecessors[index]
            .iter()
            .map(|&pred| layer[pred] + 1)
            .max()
            .unwrap_or(0);
        layer[index] = deepest;
    }

    let layer_of: BTreeMap<EntityId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(index, &id)| (id.clone(), layer[index]))
        .collect();
    let mut feedback_edges: Vec<FeedbackEdge> = feedback
        .into_iter()
        .map(|(from, to)| FeedbackEdge {
            from: nodes[from].clone(),
            to: nodes[to].clone(),
        })
        .collect();
    feedback_edges.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));

    Layering {
        layer_of,
        feedback_edges,
    }
}

/// Eades-Lin-Smyth greedy cycle-removal (module docs): returns a linear
/// vertex ordering (as node indices) whose backward edges form a small
/// feedback arc set. Ties are broken by [`EntityId`] so the ordering — and
/// therefore the feedback set and the layering — are deterministic.
fn greedy_vertex_sequence(nodes: &[&EntityId], edges: &BTreeSet<(usize, usize)>) -> Vec<usize> {
    let count = nodes.len();
    let mut out_adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count];
    let mut in_adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count];
    for &(from, to) in edges {
        out_adj[from].insert(to);
        in_adj[to].insert(from);
    }

    let mut active: BTreeSet<usize> = (0..count).collect();
    let mut head: Vec<usize> = Vec::new();
    let mut tail: Vec<usize> = Vec::new();

    while !active.is_empty() {
        // Peel every current sink (out-degree 0) to the tail.
        loop {
            let sink = active
                .iter()
                .copied()
                .filter(|&u| out_adj[u].is_empty())
                .min_by(|&a, &b| nodes[a].cmp(nodes[b]));
            match sink {
                Some(u) => {
                    remove_vertex(u, &mut out_adj, &mut in_adj, &mut active);
                    tail.push(u);
                }
                None => break,
            }
        }
        // Peel every current source (in-degree 0) to the head.
        loop {
            let source = active
                .iter()
                .copied()
                .filter(|&u| in_adj[u].is_empty())
                .min_by(|&a, &b| nodes[a].cmp(nodes[b]));
            match source {
                Some(u) => {
                    remove_vertex(u, &mut out_adj, &mut in_adj, &mut active);
                    head.push(u);
                }
                None => break,
            }
        }
        // Otherwise take the vertex most source-like by out-minus-in
        // degree, to the head; ties go to the smaller id.
        let pick = active.iter().copied().max_by(|&a, &b| {
            let delta_a = out_adj[a].len() as i64 - in_adj[a].len() as i64;
            let delta_b = out_adj[b].len() as i64 - in_adj[b].len() as i64;
            delta_a.cmp(&delta_b).then_with(|| nodes[b].cmp(nodes[a]))
        });
        if let Some(u) = pick {
            remove_vertex(u, &mut out_adj, &mut in_adj, &mut active);
            head.push(u);
        }
    }

    // The tail was filled sinks-first, so it is reversed to place the
    // earliest-removed sink last.
    head.into_iter().chain(tail.into_iter().rev()).collect()
}

/// Removes `vertex` from the active set, unlinking it from both adjacency
/// maps so every remaining vertex's degree reflects only active neighbours.
fn remove_vertex(
    vertex: usize,
    out_adj: &mut [BTreeSet<usize>],
    in_adj: &mut [BTreeSet<usize>],
    active: &mut BTreeSet<usize>,
) {
    let successors: Vec<usize> = out_adj[vertex].iter().copied().collect();
    for successor in successors {
        in_adj[successor].remove(&vertex);
    }
    let predecessors: Vec<usize> = in_adj[vertex].iter().copied().collect();
    for predecessor in predecessors {
        out_adj[predecessor].remove(&vertex);
    }
    out_adj[vertex].clear();
    in_adj[vertex].clear();
    active.remove(&vertex);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutGraph, LayoutNode, NodeKind};
    use crate::model::EntityId;
    use proptest::prelude::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    /// Builds a graph from bare id lists — every node a table, its
    /// qualified name derived from the id (irrelevant to layering, which
    /// keys on id alone).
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

    /// Asserts the defining property of a proper layering: every FK edge
    /// (self-loops excluded) spans two different layers, and an edge runs
    /// downward (`from < to`) exactly when it is *not* a feedback edge, and
    /// upward (`from > to`) exactly when it is.
    fn assert_proper_layering(graph: &LayoutGraph, layering: &Layering) {
        let feedback: BTreeSet<(EntityId, EntityId)> = layering
            .feedback_edges()
            .iter()
            .map(|edge| (edge.from().clone(), edge.to().clone()))
            .collect();
        for edge in graph.edges() {
            if edge.from() == edge.to() {
                continue;
            }
            let from_layer = layering.layer_of(edge.from()).unwrap();
            let to_layer = layering.layer_of(edge.to()).unwrap();
            assert_ne!(
                from_layer,
                to_layer,
                "edge {:?} -> {:?} stayed within a layer",
                edge.from(),
                edge.to()
            );
            let is_feedback = feedback.contains(&(edge.from().clone(), edge.to().clone()));
            if is_feedback {
                assert!(
                    from_layer > to_layer,
                    "feedback edge {:?} -> {:?} should run upward",
                    edge.from(),
                    edge.to()
                );
            } else {
                assert!(
                    from_layer < to_layer,
                    "forward edge {:?} -> {:?} should run downward",
                    edge.from(),
                    edge.to()
                );
            }
        }
    }

    #[test]
    fn zero_tables_produce_an_empty_layering() {
        let layering = assign_layers(&LayoutGraph::new());
        assert!(layering.is_empty());
        assert_eq!(layering.node_count(), 0);
        assert_eq!(layering.layer_count(), 0);
        assert!(layering.feedback_edges().is_empty());
    }

    #[test]
    fn a_single_isolated_node_is_layer_zero() {
        let graph = graph_with(&["only"], &[]);
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("only")), Some(0));
        assert_eq!(layering.node_count(), 1);
        assert_eq!(layering.layer_count(), 1);
        assert!(layering.feedback_edges().is_empty());
    }

    #[test]
    fn a_linear_chain_layers_sequentially() {
        // orders -> customers -> regions (each references the next).
        let graph = graph_with(
            &["orders", "customers", "regions"],
            &[("orders", "customers"), ("customers", "regions")],
        );
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("orders")), Some(0));
        assert_eq!(layering.layer_of(&id("customers")), Some(1));
        assert_eq!(layering.layer_of(&id("regions")), Some(2));
        assert_eq!(layering.layer_count(), 3);
        assert!(layering.feedback_edges().is_empty());
        assert_proper_layering(&graph, &layering);
    }

    #[test]
    fn a_diamond_places_the_shared_child_below_both_parents() {
        // a -> b, a -> c, b -> d, c -> d: b and c share layer 1, d is 2.
        let graph = graph_with(
            &["a", "b", "c", "d"],
            &[("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")],
        );
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        assert_eq!(layering.layer_of(&id("b")), Some(1));
        assert_eq!(layering.layer_of(&id("c")), Some(1));
        assert_eq!(layering.layer_of(&id("d")), Some(2));
        assert_eq!(layering.layer_count(), 3);
        assert_eq!(layering.nodes_in_layer(1), vec![&id("b"), &id("c")]);
        assert!(layering.feedback_edges().is_empty());
        assert_proper_layering(&graph, &layering);
    }

    #[test]
    fn a_two_node_cycle_reverses_exactly_one_edge() {
        // Mutual FK: tbl_a <-> tbl_b. Exactly one of the two edges is the
        // feedback edge; the other lays out downward.
        let graph = graph_with(
            &["tbl_a", "tbl_b"],
            &[("tbl_a", "tbl_b"), ("tbl_b", "tbl_a")],
        );
        let layering = assign_layers(&graph);
        assert_eq!(layering.feedback_edges().len(), 1);
        assert_eq!(layering.feedback_edges()[0].from(), &id("tbl_b"));
        assert_eq!(layering.feedback_edges()[0].to(), &id("tbl_a"));
        assert_eq!(layering.layer_of(&id("tbl_a")), Some(0));
        assert_eq!(layering.layer_of(&id("tbl_b")), Some(1));
        assert_eq!(layering.layer_count(), 2);
        assert_proper_layering(&graph, &layering);
    }

    #[test]
    fn a_three_node_cycle_is_broken_into_a_valid_layering() {
        // a -> b -> c -> a: one feedback edge breaks the cycle, leaving a
        // clean chain a(0) -> b(1) -> c(2).
        let graph = graph_with(&["a", "b", "c"], &[("a", "b"), ("b", "c"), ("c", "a")]);
        let layering = assign_layers(&graph);
        assert_eq!(layering.feedback_edges().len(), 1);
        assert_eq!(layering.feedback_edges()[0].from(), &id("c"));
        assert_eq!(layering.feedback_edges()[0].to(), &id("a"));
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        assert_eq!(layering.layer_of(&id("b")), Some(1));
        assert_eq!(layering.layer_of(&id("c")), Some(2));
        assert_eq!(layering.layer_count(), 3);
        assert_proper_layering(&graph, &layering);
    }

    #[test]
    fn a_self_loop_alone_is_layer_zero_and_never_a_feedback_edge() {
        // A single table with only a self-referencing FK.
        let graph = graph_with(&["employees"], &[("employees", "employees")]);
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("employees")), Some(0));
        assert_eq!(layering.layer_count(), 1);
        assert!(
            layering.feedback_edges().is_empty(),
            "a self-loop must never be treated as a multi-node cycle"
        );
    }

    #[test]
    fn a_self_loop_does_not_disturb_the_layering_of_its_neighbours() {
        // a has a self-loop and also references b: the self-loop is ignored
        // and a -> b lays out normally.
        let graph = graph_with(&["a", "b"], &[("a", "a"), ("a", "b")]);
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        assert_eq!(layering.layer_of(&id("b")), Some(1));
        assert!(layering.feedback_edges().is_empty());
        assert_proper_layering(&graph, &layering);
    }

    #[test]
    fn disconnected_components_are_layered_independently() {
        // Two separate chains, a -> b and c -> d, share no edges: both
        // start at layer 0 and layer to 1 independently.
        let graph = graph_with(&["a", "b", "c", "d"], &[("a", "b"), ("c", "d")]);
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        assert_eq!(layering.layer_of(&id("b")), Some(1));
        assert_eq!(layering.layer_of(&id("c")), Some(0));
        assert_eq!(layering.layer_of(&id("d")), Some(1));
        assert_eq!(layering.layer_count(), 2);
        assert_eq!(layering.nodes_in_layer(0), vec![&id("a"), &id("c")]);
        assert_eq!(layering.nodes_in_layer(1), vec![&id("b"), &id("d")]);
        assert!(layering.feedback_edges().is_empty());
        assert_proper_layering(&graph, &layering);
    }

    #[test]
    fn parallel_edges_do_not_change_the_layering() {
        // Two FK constraints between the same pair collapse to one edge.
        let graph = graph_with(&["a", "b"], &[("a", "b"), ("a", "b")]);
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        assert_eq!(layering.layer_of(&id("b")), Some(1));
        assert_eq!(layering.layer_count(), 2);
        assert!(layering.feedback_edges().is_empty());
        assert_proper_layering(&graph, &layering);
    }

    #[test]
    fn a_cycle_mixed_with_a_tree_stays_a_proper_layering() {
        // A 3-cycle a -> b -> c -> a, plus a tree hanging off it:
        // c -> d -> e and b -> e. The proper-layering invariant must hold
        // for every non-self edge regardless of the exact layers chosen.
        let graph = graph_with(
            &["a", "b", "c", "d", "e"],
            &[
                ("a", "b"),
                ("b", "c"),
                ("c", "a"),
                ("c", "d"),
                ("d", "e"),
                ("b", "e"),
            ],
        );
        let layering = assign_layers(&graph);
        assert_eq!(layering.node_count(), 5);
        // Exactly the one cycle edge is fed back; the tree edges are all
        // forward.
        assert_eq!(layering.feedback_edges().len(), 1);
        assert_proper_layering(&graph, &layering);
    }

    /// A random directed graph as a node count plus an edge list of
    /// `(from, to)` index pairs — deliberately admitting self-loops
    /// (`from == to`) and parallel edges (a repeated pair), the exact
    /// adversarial input space cycle removal must survive.
    fn arbitrary_graph() -> impl Strategy<Value = (usize, Vec<(usize, usize)>)> {
        (1usize..=12).prop_flat_map(|node_count| {
            let edges =
                proptest::collection::vec((0..node_count, 0..node_count), 0..=node_count * 3);
            (Just(node_count), edges)
        })
    }

    proptest! {
        /// Property: for ANY directed graph — arbitrary node count, arbitrary
        /// edge set including self-loops and parallel edges — `assign_layers`
        /// never panics, covers every node exactly once, never reports a
        /// self-loop as a feedback edge, and produces a proper layering: every
        /// original non-self edge is accounted for as either a forward edge
        /// running strictly downward or a feedback edge running strictly
        /// upward. This is the invariant `assign_layers` holds by
        /// construction — the greedy vertex sequence makes the constraint set
        /// acyclic, then longest-path layering adds one layer per constraint
        /// hop — so the property is a regression guard over the whole input
        /// space the hand-written cases sample only at points.
        #[test]
        fn assign_layers_always_produces_a_proper_layering(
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

            let layering = assign_layers(&graph);

            // Every node the graph carries is covered exactly once.
            prop_assert_eq!(layering.node_count(), node_count);

            // A self-loop is a trivial one-node cycle and must never be
            // reported as a feedback edge (module docs).
            for edge in layering.feedback_edges() {
                prop_assert_ne!(edge.from(), edge.to());
            }

            // Every original non-self edge is accounted for: forward edges run
            // strictly downward, feedback edges strictly upward. Because that
            // strict monotonicity holds edge by edge, it holds transitively
            // along every non-feedback edge chain too.
            assert_proper_layering(&graph, &layering);
        }
    }
}
