//! Placement — the Sugiyama pipeline's crossing-reduction (phase 3) and
//! coordinate-assignment (phase 4) phases, computed over a [`Layering`]
//! (`crates/core/src/layout/layering.rs`, task 3) and its source
//! [`LayoutGraph`]. This is `specs/diagram-layout/tasks.md` task 4, the
//! direct continuation of layering: cycle removal and layer assignment
//! (phases 1-2, task 3) fix *which* layer each node sits in; this module
//! fixes the left-to-right *order* within each layer and then the actual
//! `(x, y)` each node lands on. Disconnected-component packing (task 5) and
//! incremental placement (task 6) are separate later phases that consume
//! this one's [`Placement`] output; the routing engine (tasks 7-10) draws
//! connectors between the positions this module computes.
//!
//! Both phases follow the design paper ADR-010 and plan.md name — Sugiyama,
//! Tagawa & Toda, "Methods for Visual Understanding of Hierarchical System
//! Structures", IEEE SMC-11(2), 1981 — and the standard textbook treatment
//! of it, Di Battista, Eades, Tamassia & Tollis, "Graph Drawing: Algorithms
//! for the Visualization of Graphs", Prentice Hall, 1999, §9.
//!
//! ## Proper layering: long edges are split with dummy vertices
//!
//! Longest-path layering (task 3) guarantees every forward edge runs
//! downward and every feedback edge upward, but *not* that an edge only ever
//! spans one layer: a "long" edge can jump from layer 0 straight to layer 3.
//! Crossing reduction, however, is defined between *adjacent* layers — the
//! best order of one layer relative to the next. The classic framework
//! resolves this by making the layering *proper*: every edge that spans more
//! than one layer is subdivided by a chain of **dummy vertices**, one per
//! intermediate layer, so that after subdivision every segment connects two
//! adjacent layers (Di Battista et al. §9.2). Dummy vertices participate in
//! ordering and in coordinate assignment (where they keep the long edge as
//! straight as possible), but they are never real nodes: they carry no
//! [`EntityId`] and never appear in the [`Placement`] this module returns —
//! only the real table/view/materialized-view nodes get persisted positions
//! (`docs/reference/model-files.md`, Node position). Every layer 0..N is
//! guaranteed non-empty of *real* nodes (a longest path realizing the
//! deepest layer touches one real node in every layer along the way), so no
//! layer is dummy-only.
//!
//! ## Feedback edges are accounted for by layer-normalizing every edge
//!
//! Task 3 reverses a small feedback arc set only *for the purpose of
//! computing layers*; it does not mutate the graph, so every one of those
//! edges is still present in [`LayoutGraph::edges`] in its original
//! orientation. This module therefore does not need — and does not consult —
//! [`Layering::feedback_edges`] at all: it iterates every real FK edge from
//! [`LayoutGraph::edges`] and, for each, takes the *lower* and *higher* of
//! its two endpoints' layers (`min`/`max`) rather than trusting the edge's
//! own `from`/`to` direction. A feedback edge running "upward" (its `from`
//! sits in a higher layer than its `to`) is thereby treated exactly like any
//! forward edge running between the same two layers: it still spans those
//! layers, still gets dummy vertices if long, and still crosses whatever it
//! visually crosses. Silently dropping feedback edges here — on the grounds
//! that they are "backward" — would undercount crossings and mis-order
//! layers around cycles, which is exactly the trap task 4's brief warns
//! against. Orientation only matters for drawing an arrowhead, which is the
//! routing engine's concern, not placement's.
//!
//! ## Phase 3 — crossing reduction by the barycenter heuristic
//!
//! Finding a within-layer ordering that minimizes edge crossings is NP-hard
//! even for two layers (Garey & Johnson), so the framework uses a heuristic.
//! This module implements the **barycenter method of Sugiyama, Tagawa & Toda
//! (1981)** — the design paper's own method: repeatedly sweep the layers,
//! and in each sweep reorder one layer by placing every vertex at the
//! average (barycenter) of its neighbours' positions in the already-fixed
//! adjacent layer, then sorting the layer by that value. Sweeps alternate
//! top-down (order each layer by the layer above) and bottom-up (by the
//! layer below); a vertex with no neighbour in the reference layer keeps its
//! current position. A single sweep can occasionally *increase* crossings,
//! so the loop keeps the best full assignment seen across all sweeps
//! (seeded with the initial EntityId-order layering task 3 hands us) and
//! returns that — which makes "crossing reduction never does worse than the
//! placeholder order it started from" true by construction. The barycenter
//! method is O(sweeps · edges) and needs no tuning; the median variant
//! (Eades & Wormald 1994; Gansner et al. 1993) is a common alternative but
//! the barycenter is the paper ADR-010 cites, so it is the on-authority
//! default, the same discipline task 3 used in choosing Eades-Lin-Smyth for
//! cycle removal.
//!
//! Crossings between two adjacent layers are counted combinatorially: two
//! segments cross iff their endpoints appear in the opposite relative order
//! in the two layers (an inversion). Parallel FK edges between the same
//! ordered pair, and a mutual-FK forward/feedback pair between the same two
//! nodes, collapse to one segment for this proxy — they share endpoints and
//! so share every crossing relationship; the routing engine draws each real
//! connector separately later. This placement-time crossing count is a
//! deliberately *different* computation from [`super::metrics::crossing_count`]:
//! that one is the final quality metric over *routed, right-angle connector
//! paths* (axis-aligned segments), whereas this counts inversions of
//! *straight adjacent-layer segments between node ranks* to decide ordering,
//! before any router exists. They share no geometry and no input, so they
//! stay separate types rather than being force-fitted onto one. A companion
//! [`straight_line_crossings`] exposes a geometric straight-line count over a
//! finished [`Placement`], used to demonstrate the ordering actually
//! improved.
//!
//! ## Phase 4 — coordinate assignment by the priority method
//!
//! Turning a `(layer, rank)` pair into an `(x, y)` could be as blunt as
//! `x = rank · spacing`, but that ignores where a node's neighbours sit and
//! produces needlessly wide, poorly aligned drawings. This module instead
//! uses the **priority method of Sugiyama, Tagawa & Toda (1981)** (described
//! cleanly by Bastert & Matuszewski in "Drawing Graphs: Methods and Models",
//! LNCS 2025, 2001, §5): iterate up/down passes that pull each vertex toward
//! the average `x` of its neighbours in the adjacent layer, processing
//! higher-priority vertices first and letting them push lower-priority
//! vertices aside while being blocked by equal-or-higher-priority ones, so a
//! minimum horizontal separation between same-layer nodes is never violated.
//! Dummy vertices get maximum priority, which keeps long edges vertical.
//! `y` is simply the layer index times a fixed vertical gap, so layer 0
//! (nodes with no incoming FK) sits at the top and deeper layers below —
//! whether that reads top-down or bottom-up is a presentation choice with no
//! algorithmic consequence.
//!
//! Coordinates are in the schema diagram's own logical space (not screen
//! pixels), matching `docs/reference/model-files.md`'s Node position `x`/`y`.
//! The separations below are nominal logical units: [`LayoutGraph`]
//! deliberately carries no node dimensions (that is view/routing state), so
//! this phase spaces nodes uniformly and the canvas/routing layer refines
//! against real table widths later. `x` may be negative — a logical
//! coordinate space has no fixed origin, and the canvas translates the scene
//! as needed. The two invariants callers rely on hold regardless: within a
//! layer every node has a distinct `x` (the priority method keeps ranks at
//! least one separation apart), and every layer has a distinct `y`, so no two
//! nodes ever share a point.

use super::super::model::EntityId;
use super::graph::LayoutGraph;
use super::layering::Layering;
use std::collections::{BTreeMap, BTreeSet};

/// Minimum horizontal gap (logical units) between two adjacent node centres
/// in the same layer — the separation the priority method preserves.
const MIN_NODE_SEPARATION: f64 = 220.0;

/// Vertical gap (logical units) between consecutive layers.
const LAYER_SEPARATION: f64 = 160.0;

/// Full top-down + bottom-up barycenter sweeps run during crossing
/// reduction. A handful suffices for the small graphs one schema diagram
/// holds; the best assignment across all sweeps is kept regardless.
const CROSSING_REDUCTION_ROUNDS: usize = 8;

/// Up/down relaxation passes run during coordinate assignment.
const COORDINATE_ITERATIONS: usize = 8;

/// Priority given to a dummy vertex so it outranks every real node and keeps
/// its long edge straight (module docs, phase 4).
const DUMMY_PRIORITY: i64 = i64::MAX;

/// One node's assigned position in the schema diagram's own logical
/// coordinate space (logical units, not screen pixels — matches
/// `docs/reference/model-files.md`'s Node position `x`/`y`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

impl Position {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// The placement phase's output: a computed [`Position`] for every real node
/// (table, view, materialized view) of one schema diagram, keyed by
/// [`EntityId`] so a later `LayoutStore` (task 11) can attach the positions
/// straight to the model's own entities. Dummy vertices introduced for long
/// edges (module docs) are never included.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Placement {
    positions: BTreeMap<EntityId, Position>,
}

impl Placement {
    /// Builds a placement from an explicit set of node positions — used by
    /// callers that already hold positions (e.g. a test's placeholder layout,
    /// or a later phase re-assembling a placement) rather than computing them
    /// with [`place`].
    pub fn from_positions(positions: impl IntoIterator<Item = (EntityId, Position)>) -> Self {
        Self {
            positions: positions.into_iter().collect(),
        }
    }

    /// This node's computed position, or `None` if it is not in the placement.
    pub fn position_of(&self, id: &EntityId) -> Option<Position> {
        self.positions.get(id).copied()
    }

    /// The number of nodes placed.
    pub fn node_count(&self) -> usize {
        self.positions.len()
    }

    /// `true` when no node is placed (the zero-table case).
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// Every `(node id, position)` pair, in [`EntityId`] order.
    pub fn iter(&self) -> impl Iterator<Item = (&EntityId, &Position)> {
        self.positions.iter()
    }
}

/// Computes a placement for `graph` given its `layering`: reduces crossings
/// by ordering nodes within each layer (phase 3) and then assigns each real
/// node an `(x, y)` (phase 4). See the module docs for the barycenter and
/// priority-method algorithms, how long edges are split with dummy vertices,
/// and how feedback edges are accounted for. An empty layering yields an
/// empty [`Placement`] (never an error).
pub fn place(graph: &LayoutGraph, layering: &Layering) -> Placement {
    if layering.is_empty() {
        return Placement::default();
    }
    let proper = ProperLayering::build(graph, layering);
    let layers = proper.reduce_crossings();
    let x = proper.assign_x(&layers);
    proper.build_placement(&x)
}

/// The number of proper crossings among the straight center-to-center
/// segments of every non-self FK edge over `placement` — a placement-quality
/// proxy distinct from [`super::metrics::crossing_count`], which measures
/// routed right-angle connector paths (module docs). Two segments count as
/// crossing only when they meet at a single point interior to both; segments
/// sharing an endpoint node, or lying collinear, never count. An edge whose
/// endpoint has no position in `placement` is skipped.
pub fn straight_line_crossings(graph: &LayoutGraph, placement: &Placement) -> usize {
    let mut segments: Vec<(Position, Position)> = Vec::new();
    for edge in graph.edges() {
        if edge.from() == edge.to() {
            continue;
        }
        let (Some(a), Some(b)) = (
            placement.position_of(edge.from()),
            placement.position_of(edge.to()),
        ) else {
            continue;
        };
        segments.push((a, b));
    }

    let mut count = 0;
    for (i, &first) in segments.iter().enumerate() {
        for &second in &segments[i + 1..] {
            if segments_properly_cross(first, second) {
                count += 1;
            }
        }
    }
    count
}

/// The z-component of the cross product `(a - o) × (b - o)`; its sign gives
/// the orientation of the turn `o -> a -> b`.
fn orientation(o: Position, a: Position, b: Position) -> f64 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

/// `true` when the two straight segments cross at a single point strictly
/// interior to both — the standard four-orientation test with strict signs,
/// which excludes shared endpoints and collinear overlap.
fn segments_properly_cross(first: (Position, Position), second: (Position, Position)) -> bool {
    let (p1, p2) = first;
    let (p3, p4) = second;
    let d1 = orientation(p3, p4, p1);
    let d2 = orientation(p3, p4, p2);
    let d3 = orientation(p1, p2, p3);
    let d4 = orientation(p1, p2, p4);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// The proper (dummy-augmented) layered graph both phases operate on:
/// internal `usize` vertices, one per real node plus one per intermediate
/// layer a long edge crosses, with up/down adjacency between adjacent layers
/// only. Real vertices carry their [`EntityId`]; dummy vertices carry `None`.
struct ProperLayering {
    /// Layer index of every vertex.
    vertex_layer: Vec<usize>,
    /// `Some(id)` for a real node, `None` for a dummy vertex.
    entity_of: Vec<Option<EntityId>>,
    /// Neighbours of each vertex in the layer above (feeding its position in
    /// a top-down sweep / down-pass).
    up: Vec<Vec<usize>>,
    /// Neighbours of each vertex in the layer below.
    down: Vec<Vec<usize>>,
    /// Initial per-layer vertex order: real nodes in [`EntityId`] order, then
    /// any dummy vertices, in the order the layers appear.
    initial_layers: Vec<Vec<usize>>,
}

impl ProperLayering {
    /// Builds the proper layering: creates a vertex per real node (in
    /// layer/EntityId order), then subdivides every long edge with dummy
    /// vertices and records adjacency. See the module docs for the
    /// feedback-edge normalization and the parallel/mutual-edge collapse.
    fn build(graph: &LayoutGraph, layering: &Layering) -> Self {
        let layer_count = layering.layer_count();
        let mut layers: Vec<Vec<usize>> = vec![Vec::new(); layer_count];
        let mut vertex_layer: Vec<usize> = Vec::new();
        let mut entity_of: Vec<Option<EntityId>> = Vec::new();
        let mut vertex_of_entity: BTreeMap<EntityId, usize> = BTreeMap::new();

        for (layer, layer_slot) in layers.iter_mut().enumerate() {
            for id in layering.nodes_in_layer(layer) {
                let vertex = entity_of.len();
                entity_of.push(Some(id.clone()));
                vertex_layer.push(layer);
                layer_slot.push(vertex);
                vertex_of_entity.insert(id.clone(), vertex);
            }
        }

        // Subdivide edges. Collapse duplicates (parallel FKs and a mutual
        // forward/feedback pair) by the unordered real-endpoint pair, and
        // normalize each edge to run from its lower to its higher layer so a
        // feedback edge is handled identically to a forward one (module docs).
        let mut segments: Vec<(usize, usize)> = Vec::new();
        let mut seen_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
        for edge in graph.edges() {
            if edge.from() == edge.to() {
                continue;
            }
            let from_vertex = *vertex_of_entity
                .get(edge.from())
                .expect("a layout edge endpoint is always a node in its own graph");
            let to_vertex = *vertex_of_entity
                .get(edge.to())
                .expect("a layout edge endpoint is always a node in its own graph");
            let (lower, upper) = if vertex_layer[from_vertex] < vertex_layer[to_vertex] {
                (from_vertex, to_vertex)
            } else {
                (to_vertex, from_vertex)
            };
            if !seen_pairs.insert((lower, upper)) {
                continue;
            }

            let lower_layer = vertex_layer[lower];
            let upper_layer = vertex_layer[upper];
            let mut previous = lower;
            for (layer, layer_slot) in layers
                .iter_mut()
                .enumerate()
                .take(upper_layer)
                .skip(lower_layer + 1)
            {
                let dummy = entity_of.len();
                entity_of.push(None);
                vertex_layer.push(layer);
                layer_slot.push(dummy);
                segments.push((previous, dummy));
                previous = dummy;
            }
            segments.push((previous, upper));
        }

        let vertex_count = entity_of.len();
        let mut up: Vec<Vec<usize>> = vec![Vec::new(); vertex_count];
        let mut down: Vec<Vec<usize>> = vec![Vec::new(); vertex_count];
        for &(lower, upper) in &segments {
            down[lower].push(upper);
            up[upper].push(lower);
        }

        Self {
            vertex_layer,
            entity_of,
            up,
            down,
            initial_layers: layers,
        }
    }

    /// Runs the barycenter sweeps (module docs, phase 3) and returns the
    /// best per-layer vertex ordering found, never worse than the initial
    /// EntityId order it started from.
    fn reduce_crossings(&self) -> Vec<Vec<usize>> {
        let mut layers = self.initial_layers.clone();
        let mut position = self.layer_ranks(&layers);
        let mut best_layers = layers.clone();
        let mut best_crossings = self.total_crossings(&position);

        for _ in 0..CROSSING_REDUCTION_ROUNDS {
            // Top-down: order each layer (skipping layer 0) by the layer above.
            for layer in layers.iter_mut().skip(1) {
                reorder_layer(layer, &self.up, &mut position);
            }
            self.record_best(&layers, &position, &mut best_layers, &mut best_crossings);

            // Bottom-up: order each layer (skipping the last) by the layer below.
            for layer in layers.iter_mut().rev().skip(1) {
                reorder_layer(layer, &self.down, &mut position);
            }
            self.record_best(&layers, &position, &mut best_layers, &mut best_crossings);

            if best_crossings == 0 {
                break;
            }
        }
        best_layers
    }

    /// Records `layers` as the new best if its crossing count improves on the
    /// best seen so far.
    fn record_best(
        &self,
        layers: &[Vec<usize>],
        position: &[usize],
        best_layers: &mut Vec<Vec<usize>>,
        best_crossings: &mut usize,
    ) {
        let crossings = self.total_crossings(position);
        if crossings < *best_crossings {
            *best_crossings = crossings;
            *best_layers = layers.to_vec();
        }
    }

    /// The index (rank) of every vertex within its layer, given a layer
    /// ordering.
    fn layer_ranks(&self, layers: &[Vec<usize>]) -> Vec<usize> {
        let mut position = vec![0usize; self.entity_of.len()];
        for layer in layers {
            for (index, &vertex) in layer.iter().enumerate() {
                position[vertex] = index;
            }
        }
        position
    }

    /// The total number of adjacent-layer crossings for the ordering `position`
    /// describes: summed over every layer pair, two down-segments cross iff
    /// their endpoints invert between the two layers (module docs, phase 3).
    fn total_crossings(&self, position: &[usize]) -> usize {
        let mut total = 0;
        // Group each down-segment under the layer it descends from, so every
        // crossing between an adjacent layer pair is counted exactly once.
        let mut by_layer: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.layer_count()];
        for (vertex, downs) in self.down.iter().enumerate() {
            let layer = self.vertex_layer[vertex];
            for &neighbour in downs {
                by_layer[layer].push((position[vertex], position[neighbour]));
            }
        }
        for segments in &by_layer {
            for (i, &(upper_a, lower_a)) in segments.iter().enumerate() {
                for &(upper_b, lower_b) in &segments[i + 1..] {
                    if (upper_a < upper_b && lower_a > lower_b)
                        || (upper_a > upper_b && lower_a < lower_b)
                    {
                        total += 1;
                    }
                }
            }
        }
        total
    }

    /// The number of layers.
    fn layer_count(&self) -> usize {
        self.initial_layers.len()
    }

    /// Assigns an `x` to every vertex by the priority method (module docs,
    /// phase 4), given a final `layers` ordering.
    fn assign_x(&self, layers: &[Vec<usize>]) -> Vec<f64> {
        let mut x = vec![0.0f64; self.entity_of.len()];
        for layer in layers {
            for (index, &vertex) in layer.iter().enumerate() {
                x[vertex] = index as f64 * MIN_NODE_SEPARATION;
            }
        }

        for _ in 0..COORDINATE_ITERATIONS {
            // Down pass: pull each layer toward its neighbours above.
            for layer in layers.iter().skip(1) {
                self.priority_pass(layer, &self.up, &mut x);
            }
            // Up pass: pull each layer toward its neighbours below.
            for layer in layers.iter().rev().skip(1) {
                self.priority_pass(layer, &self.down, &mut x);
            }
        }
        x
    }

    /// One priority-method pass over a single `layer`, pulling each vertex
    /// toward the mean `x` of its `neighbours` (module docs, phase 4).
    fn priority_pass(&self, layer: &[usize], neighbours: &[Vec<usize>], x: &mut [f64]) {
        let priorities: Vec<i64> = layer
            .iter()
            .map(|&vertex| {
                if self.entity_of[vertex].is_none() {
                    DUMMY_PRIORITY
                } else {
                    neighbours[vertex].len() as i64
                }
            })
            .collect();
        let desired: Vec<Option<f64>> = layer
            .iter()
            .map(|&vertex| {
                let adjacent = &neighbours[vertex];
                if adjacent.is_empty() {
                    None
                } else {
                    Some(adjacent.iter().map(|&n| x[n]).sum::<f64>() / adjacent.len() as f64)
                }
            })
            .collect();

        // Highest priority first; ties by current rank for determinism.
        let mut order: Vec<usize> = (0..layer.len()).collect();
        order.sort_by(|&a, &b| priorities[b].cmp(&priorities[a]).then(a.cmp(&b)));

        for rank in order {
            if let Some(target) = desired[rank] {
                move_within_layer(layer, &priorities, rank, target, x);
            }
        }
    }

    /// Assembles the final [`Placement`] from the real vertices' `x` and their
    /// layer-derived `y`. Dummy vertices are dropped.
    fn build_placement(&self, x: &[f64]) -> Placement {
        let mut positions: BTreeMap<EntityId, Position> = BTreeMap::new();
        for (vertex, entity) in self.entity_of.iter().enumerate() {
            if let Some(id) = entity {
                let y = self.vertex_layer[vertex] as f64 * LAYER_SEPARATION;
                positions.insert(id.clone(), Position::new(x[vertex], y));
            }
        }
        Placement { positions }
    }
}

/// Reorders `layer` in place by the barycenter of each vertex's `neighbours`
/// in the fixed adjacent layer, keeping vertices with no neighbour at their
/// current relative position, and updates `position` for the reordered layer.
fn reorder_layer(layer: &mut [usize], neighbours: &[Vec<usize>], position: &mut [usize]) {
    let mut keyed: Vec<(f64, usize, usize)> = layer
        .iter()
        .enumerate()
        .map(|(index, &vertex)| {
            let adjacent = &neighbours[vertex];
            let key = if adjacent.is_empty() {
                index as f64
            } else {
                adjacent.iter().map(|&n| position[n] as f64).sum::<f64>() / adjacent.len() as f64
            };
            (key, index, vertex)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (new_index, &(_, _, vertex)) in keyed.iter().enumerate() {
        layer[new_index] = vertex;
        position[vertex] = new_index;
    }
}

/// Moves the vertex at `rank` within `layer` toward `target`, pushing aside
/// strictly-lower-priority neighbours but blocked by equal-or-higher-priority
/// ones, so consecutive nodes stay at least [`MIN_NODE_SEPARATION`] apart
/// (the priority method's core step, module docs phase 4). `priorities` and
/// the coordinate array `x` are both indexed so that `x[layer[k]]` is the
/// position of the vertex at rank `k`.
fn move_within_layer(layer: &[usize], priorities: &[i64], rank: usize, target: f64, x: &mut [f64]) {
    let current = x[layer[rank]];
    let own_priority = priorities[rank];

    if target > current {
        // Move right: find the first equal-or-higher-priority blocker to the
        // right; it caps how far this vertex may go (leaving room for the
        // lower-priority vertices it pushes ahead of it).
        let mut limit = f64::INFINITY;
        for offset in (rank + 1)..layer.len() {
            if priorities[offset] >= own_priority {
                limit = x[layer[offset]] - (offset - rank) as f64 * MIN_NODE_SEPARATION;
                break;
            }
        }
        let destination = target.min(limit).max(current);
        x[layer[rank]] = destination;
        for offset in (rank + 1)..layer.len() {
            let needed = x[layer[offset - 1]] + MIN_NODE_SEPARATION;
            if x[layer[offset]] < needed {
                x[layer[offset]] = needed;
            } else {
                break;
            }
        }
    } else if target < current {
        // Move left: symmetric, blocked to the left.
        let mut limit = f64::NEG_INFINITY;
        for offset in (0..rank).rev() {
            if priorities[offset] >= own_priority {
                limit = x[layer[offset]] + (rank - offset) as f64 * MIN_NODE_SEPARATION;
                break;
            }
        }
        let destination = target.max(limit).min(current);
        x[layer[rank]] = destination;
        for offset in (0..rank).rev() {
            let needed = x[layer[offset + 1]] - MIN_NODE_SEPARATION;
            if x[layer[offset]] > needed {
                x[layer[offset]] = needed;
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Layering, LayoutGraph, LayoutNode, NodeKind, assign_layers};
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

    /// Every non-self edge, drawn as a straight center-to-center segment over
    /// `placement`, must produce a proper crossing count that a hand check can
    /// reproduce.
    #[test]
    fn crossing_reduction_beats_the_placeholder_ordering_on_a_two_by_two_swap() {
        // Layer 0: a, b (EntityId order). Layer 1: x, y (EntityId order).
        // Edges a -> y and b -> x: with the EntityId placeholder order the two
        // segments cross; the crossing-reduction phase must flip layer 1 to
        // [y, x] so they run parallel instead.
        let graph = graph_with(&["a", "b", "x", "y"], &[("a", "y"), ("b", "x")]);
        let layering = assign_layers(&graph);
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        assert_eq!(layering.layer_of(&id("x")), Some(1));

        // The placeholder (EntityId-sorted) placement drawn with even spacing.
        let placeholder = Placement::from_positions([
            (id("a"), Position::new(0.0, 0.0)),
            (id("b"), Position::new(100.0, 0.0)),
            (id("x"), Position::new(0.0, 100.0)),
            (id("y"), Position::new(100.0, 100.0)),
        ]);
        assert_eq!(straight_line_crossings(&graph, &placeholder), 1);

        let placed = place(&graph, &layering);
        let reduced = straight_line_crossings(&graph, &placed);
        assert_eq!(reduced, 0);
        assert!(reduced < straight_line_crossings(&graph, &placeholder));
    }

    #[test]
    fn an_empty_graph_yields_an_empty_placement() {
        let placement = place(&LayoutGraph::new(), &assign_layers(&LayoutGraph::new()));
        assert!(placement.is_empty());
        assert_eq!(placement.node_count(), 0);
    }

    #[test]
    fn a_single_node_is_placed_exactly_once() {
        let graph = graph_with(&["only"], &[]);
        let placement = place(&graph, &assign_layers(&graph));
        assert_eq!(placement.node_count(), 1);
        assert!(placement.position_of(&id("only")).is_some());
    }

    #[test]
    fn every_node_in_a_layer_gets_a_distinct_horizontal_position() {
        // A fan: root -> a, root -> b, root -> c. a, b, c share layer 1 and
        // must get three distinct x on the same y.
        let graph = graph_with(
            &["root", "a", "b", "c"],
            &[("root", "a"), ("root", "b"), ("root", "c")],
        );
        let placement = place(&graph, &assign_layers(&graph));

        let ys: Vec<f64> = ["a", "b", "c"]
            .iter()
            .map(|n| placement.position_of(&id(n)).unwrap().y)
            .collect();
        assert!(ys.windows(2).all(|w| w[0] == w[1]), "layer 1 shares one y");

        let mut xs: Vec<f64> = ["a", "b", "c"]
            .iter()
            .map(|n| placement.position_of(&id(n)).unwrap().x)
            .collect();
        xs.sort_by(f64::total_cmp);
        assert!(
            xs.windows(2).all(|w| w[0] < w[1]),
            "same-layer nodes need distinct x, got {xs:?}"
        );
    }

    #[test]
    fn layers_are_ordered_along_the_vertical_axis() {
        // orders -> customers -> regions: three layers, strictly increasing y.
        let graph = graph_with(
            &["orders", "customers", "regions"],
            &[("orders", "customers"), ("customers", "regions")],
        );
        let placement = place(&graph, &assign_layers(&graph));
        let y0 = placement.position_of(&id("orders")).unwrap().y;
        let y1 = placement.position_of(&id("customers")).unwrap().y;
        let y2 = placement.position_of(&id("regions")).unwrap().y;
        assert!(y0 < y1 && y1 < y2, "layers must climb: {y0} {y1} {y2}");
    }

    #[test]
    fn no_two_nodes_share_an_identical_position() {
        // A diamond with a long a -> e edge (layer 0 to layer 3) that forces a
        // dummy-vertex chain: the invariant must survive dummy subdivision.
        let graph = graph_with(
            &["a", "b", "c", "d", "e"],
            &[
                ("a", "b"),
                ("a", "c"),
                ("b", "d"),
                ("c", "d"),
                ("d", "e"),
                ("a", "e"),
            ],
        );
        let placement = place(&graph, &assign_layers(&graph));
        assert_no_overlap(&placement);
    }

    #[test]
    fn a_feedback_edge_participates_in_crossing_reduction() {
        // A genuine 3-node FK cycle a -> b -> c -> a. Task 3 breaks it by
        // treating c -> a as the feedback edge, giving a(0), b(1), c(2); the
        // feedback edge therefore runs *upward* from layer 2 to layer 0 and,
        // being long, is subdivided by a dummy vertex in layer 1. It is the
        // sole segment on the (a, c) endpoint pair — there is no forward
        // a -> c twin to mask a dropped-edge bug (unlike a mutual pair, which
        // collapses onto its forward edge). A fourth table p references both
        // b and c and shares layer 0 with a, giving the layout the width that
        // makes the missing dummy chain observable.
        //
        // The load-bearing assertion is the crossing count: because c -> a is
        // carried through placement as a real segment and dummy chain (module
        // docs — this module normalizes every FK edge and never consults
        // Layering::feedback_edges, so it must *not* skip backward ones), the
        // finished drawing has zero straight-line crossings. Silently dropping
        // feedback edges from `build` (a live mutation that skips every
        // upward-normalized edge) turns this 0 into 1 — the endpoints of the
        // dropped edge drift into a crossing — so the assertion below goes red
        // the moment feedback participation is removed.
        let graph = graph_with(
            &["a", "b", "c", "p"],
            &[("a", "b"), ("b", "c"), ("c", "a"), ("p", "b"), ("p", "c")],
        );
        let layering = assign_layers(&graph);
        assert_eq!(layering.feedback_edges().len(), 1);
        assert_eq!(layering.feedback_edges()[0].from(), &id("c"));
        assert_eq!(layering.feedback_edges()[0].to(), &id("a"));
        // c -> a spans two layers, so it genuinely acquires a dummy chain.
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        assert_eq!(layering.layer_of(&id("c")), Some(2));

        let placement = place(&graph, &layering);
        assert_eq!(placement.node_count(), 4);
        assert_no_overlap(&placement);
        assert_eq!(
            straight_line_crossings(&graph, &placement),
            0,
            "the feedback edge must participate in placement, not be dropped"
        );
    }

    #[test]
    fn crossing_reduction_untangles_long_edges_routed_through_dummy_vertices() {
        // Companion to the two-by-two swap above, but every crossing-bearing
        // edge is *long*: a and b sit in layer 0 and x and y in layer 2 (m in
        // layer 1 forces x and y down via m -> x and m -> y), so the swap pair
        // a -> y and b -> x each span two layers and is subdivided by a dummy
        // vertex in layer 1. The initial EntityId ordering (x before y) draws
        // the two long edges crossing; the barycenter phase must reorder
        // layer 2 to [y, x] — carrying the dummy chains with it — to reach a
        // crossing-free drawing. This exercises crossing reduction over a
        // dummy-vertex-mediated long edge, which the two-by-two swap (whose
        // every edge spans a single layer) does not.
        let graph = graph_with(
            &["a", "b", "m", "x", "y"],
            &[("a", "m"), ("m", "x"), ("m", "y"), ("a", "y"), ("b", "x")],
        );
        let layering = assign_layers(&graph);
        assert!(layering.feedback_edges().is_empty());
        assert_eq!(layering.layer_of(&id("a")), Some(0));
        // x and y sit two layers below a, so a -> y and b -> x are long edges.
        assert_eq!(layering.layer_of(&id("x")), Some(2));
        assert_eq!(layering.layer_of(&id("y")), Some(2));

        // The placeholder is the seed ordering the barycenter phase starts
        // from (module docs, phase 3): each layer's nodes in EntityId order,
        // evenly spaced. Its two long edges cross.
        let placeholder = placeholder_placement(&layering);
        assert_eq!(straight_line_crossings(&graph, &placeholder), 2);

        let placed = place(&graph, &layering);
        let reduced = straight_line_crossings(&graph, &placed);
        assert_eq!(reduced, 0);
        assert!(reduced < straight_line_crossings(&graph, &placeholder));
    }

    /// The placeholder placement the barycenter phase is seeded from: every
    /// layer's real nodes in their initial [`EntityId`] order, evenly spaced,
    /// one layer per vertical band. `straight_line_crossings` over it shows
    /// the ordering crossing reduction starts before it improves on it.
    fn placeholder_placement(layering: &Layering) -> Placement {
        let mut positions: Vec<(EntityId, Position)> = Vec::new();
        for layer in 0..layering.layer_count() {
            for (index, node) in layering.nodes_in_layer(layer).iter().enumerate() {
                positions.push((
                    (*node).clone(),
                    Position::new(
                        index as f64 * MIN_NODE_SEPARATION,
                        layer as f64 * LAYER_SEPARATION,
                    ),
                ));
            }
        }
        Placement::from_positions(positions)
    }

    /// No two distinct placed nodes may occupy the same `(x, y)`.
    fn assert_no_overlap(placement: &Placement) {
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

    fn arbitrary_graph() -> impl Strategy<Value = (usize, Vec<(usize, usize)>)> {
        (1usize..=12).prop_flat_map(|node_count| {
            let edges =
                proptest::collection::vec((0..node_count, 0..node_count), 0..=node_count * 3);
            (Just(node_count), edges)
        })
    }

    proptest! {
        /// Property: for ANY directed FK graph — arbitrary nodes, arbitrary
        /// edges including self-loops, parallel edges, and cycles — `place`
        /// never panics, positions every node exactly once, and never places
        /// two distinct nodes at the same point (the no-node-overlap invariant
        /// plan.md's placement test-strategy row names). Distinct positions
        /// hold by construction: each layer gets its own vertical band and
        /// within-layer coordinate assignment keeps nodes separated, so this
        /// property is a regression guard over the whole input space the
        /// hand-written cases sample only at points.
        #[test]
        fn place_never_overlaps_two_nodes(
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
            let placement = place(&graph, &layering);

            prop_assert_eq!(placement.node_count(), node_count);
            for node_id in &node_ids {
                prop_assert!(placement.position_of(&id(node_id)).is_some());
            }

            let points: Vec<Position> = placement.iter().map(|(_, &p)| p).collect();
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
