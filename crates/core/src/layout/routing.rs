//! Routing — the orthogonal routing engine's A* search phase,
//! `specs/diagram-layout/tasks.md` task 8, the second of the four routing
//! tasks (7-10). Task 7 ([`super::visibility`]) built the discrete graph of
//! legal right-angle moves; this task searches it for the connector route
//! between two nodes. This is spec.md's Orthogonal routing engine requirement's
//! own second phase — "Obstacle-avoiding right-angle routing (visibility/grid
//! graph + A* + nudging)" — and plan.md's named step: "...finds paths with A*
//! (cost = length + bend penalty), then nudges parallel runs apart...".
//! Parallel-run nudging and the unroutable-connector fallback are task 9;
//! local invalidation and incremental re-route are task 10 — none of which
//! this task reaches ahead of. When A* legitimately finds no route (a fully
//! enclosed target with no reachable attachment vertex), returning `None` is
//! this task's correct behaviour; the shortest-orthogonal-path-with-overlap
//! fallback for that case belongs to task 9.
//!
//! ADR-010 and plan.md name the design paper: Wybrow, Marriott & Stuckey,
//! "Orthogonal Connector Routing", Graph Drawing (GD) 2009, LNCS 5849,
//! pp. 219-231. Its §4 routes each connector by an A* search over the
//! orthogonal visibility graph with a cost that penalises both path length
//! and the number of bends; this module implements exactly that search.
//!
//! ## The state space — `(vertex, incoming orientation)`, not `vertex` alone
//!
//! A bend penalty makes the cost of leaving a vertex depend on *how the path
//! arrived* there: continuing straight is free, turning 90° costs the penalty.
//! A plain per-vertex A* (state = vertex) cannot represent that — the two ways
//! of arriving at a vertex (horizontally or vertically) can lead to different
//! optimal onward costs, so collapsing them onto one state would let a cheaper
//! horizontal arrival mask a more expensive turn that a vertical arrival would
//! have avoided (or vice versa). The standard technique for turn-penalised
//! shortest paths is therefore to expand the state to
//! `(vertex, incoming orientation)`: the search distinguishes "at vertex v
//! having just moved horizontally" from "at vertex v having just moved
//! vertically", and the start vertex carries a third, *no-orientation* state
//! (the first move from the start incurs no bend penalty for itself, since
//! there is no prior direction to turn away from). Each real vertex thus has
//! three search states — [`state_index`] packs them as `vertex * 3 + slot`
//! (slot 0 = no incoming orientation, 1 = horizontal, 2 = vertical) so the
//! per-state best-cost and predecessor arrays are plain `Vec`s indexed in O(1).
//!
//! ## The cost function and the bend-penalty constant
//!
//! Each move's cost is that edge's Euclidean length (which, for the
//! axis-aligned edges the visibility graph only ever contains, equals its
//! Manhattan length) plus [`BEND_PENALTY`] whenever the move's orientation
//! differs from the incoming orientation at that vertex. The penalty is scaled
//! against [`super::placement`]'s `MIN_NODE_SEPARATION` (220.0 logical units,
//! the horizontal gap the placement engine keeps between adjacent node
//! centres): [`BEND_PENALTY`] is half that, 110.0. The reasoning mirrors the
//! discipline `MIN_NODE_SEPARATION`'s own doc comment applies to its value — a
//! 90° bend is discouraged as much as roughly half a node-gap of extra path
//! length, which is enough that between two routes of comparable length the one
//! with fewer turns wins decisively, yet small enough that a genuinely
//! necessary obstacle detour (whose bends are unavoidable) is never rejected in
//! favour of an absurdly longer straight-ish path: the router will accept up to
//! about half a node-gap of extra length to remove one avoidable bend, never
//! more. On this diagram's logical-unit scale that value sits on the same order
//! as a typical inter-node segment, so bends and lengths are weighed on
//! comparable scales rather than one swamping the other.
//!
//! ## The heuristic
//!
//! A* uses the Manhattan distance from a state's vertex to the goal vertex as
//! its heuristic. It is admissible: every real onward move costs at least its
//! Manhattan-length contribution, and bend penalties only add non-negative cost
//! on top, so the estimate never exceeds the true remaining cost. It is also
//! consistent (the Manhattan distance obeys the triangle inequality and every
//! edge costs at least its Manhattan length), so the first time the search pops
//! a goal-vertex state its cost is optimal, and stale heap entries are simply
//! skipped.
//!
//! ## Right angles by construction
//!
//! Every visibility-graph edge is horizontal or vertical (task 7's invariant),
//! so any route assembled from graph edges is axis-aligned by definition and
//! the returned [`ConnectorPath`] is right-angle by construction. The tests
//! nonetheless assert it directly (every consecutive point pair shares an x or
//! a y) rather than relying only on that being structurally true.
//!
//! ## Which side of a table a connector leaves from — the attachment search
//!
//! Task 7 gives every obstacle four boundary-midpoint vertices (top-, bottom-,
//! left-, and right-middle — its centre-x column and centre-y row meeting its
//! boundary). A connector from node A to node B must choose which of A's four
//! to leave from and which of B's four to arrive at. This module makes that
//! choice by *searching*, not by a fixed heuristic: it enumerates the (up to
//! four) attachment vertices actually present for A and for B and runs the A*
//! search from each of A's to each of B's, keeping the overall cheapest result
//! (lowest total cost = length + bend penalty). Trying the candidate
//! combinations and keeping the cheapest is the well-precedented approach the
//! routing literature uses, and it lets an obstacle field make a non-obvious
//! side the right one — if the geometrically nearest side is blocked, the
//! search transparently prefers whichever side yields the cheaper legal route,
//! even the side geometrically *farthest* from the target. The
//! `the_cost_search_leaves_a_blocked_nearest_side_for_a_cheaper_farther_one`
//! test witnesses exactly that: node A's nearest side to B is sealed into a
//! closed pocket with no route out, so the search enumerates A's other present
//! sides and leaves from its far side instead — a nearest-side shortcut would
//! there wrongly report the connector unroutable. At most sixteen searches run
//! per connector over one schema diagram's small graph; a
//! multi-source/multi-goal search would trim that constant but is left to the
//! performance tasks (15-17), not reached here.
//!
//! ## Degenerate connectors
//!
//! - A connector whose source and target are the *same* node is not routed by
//!   this obstacle-avoidance search (a self-referencing FK is drawn as a
//!   self-loop by a later pass, not as an A* route between two distinct
//!   attachment points): [`route_connector`] returns `None`.
//! - A node with a position but *no* registered footprint contributes no
//!   obstacle rectangle (task 7's contract) and therefore has no boundary
//!   attachment vertices to leave from or arrive at; a connector touching such
//!   a node is unroutable here and [`route_connector`] returns `None`.
//! - When A* genuinely finds no path between two present attachment vertices
//!   (a fully enclosed endpoint), that pair contributes no candidate; if no
//!   pair yields a path the connector is unroutable and `None` is returned —
//!   the shortest-path-with-overlap fallback for that case is task 9's.
//!
//! ## Coordinate space and determinism
//!
//! Routes are [`ConnectorPath`]s of [`Point`]s in the schema diagram's own
//! logical space — the same units the visibility graph's [`Position`] vertices
//! use (a [`Point`] is built field-for-field from a vertex [`Position`], the
//! only bridge this module needs between the two structurally-identical types)
//! — feeding straight into the [`super::metrics`] quality vocabulary the layout
//! module was built around. The A* frontier orders equal-cost states by a
//! deterministic tie-break (lower vertex-state index first), so a given graph
//! and endpoint pair always yield the same route regardless of heap internals,
//! keeping the determinism discipline the rest of the layout module holds.

use super::super::model::EntityId;
use super::metrics::{ConnectorPath, Point};
use super::placement::Position;
use super::visibility::{Orientation, VisibilityGraph};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// The cost added to a route whenever a move turns 90° away from the direction
/// the path arrived with — half [`super::placement`]'s `MIN_NODE_SEPARATION`
/// (220.0), see the module docs for the scaling reasoning.
const BEND_PENALTY: f64 = 110.0;

/// The number of search states per graph vertex: one for each incoming
/// orientation (horizontal, vertical) plus the start's no-orientation state.
const STATES_PER_VERTEX: usize = 3;

/// A routed connector between two nodes, as its ordered vertex indices into the
/// graph together with the total search cost that produced it — the internal
/// currency [`route_connector`] compares across candidate attachment pairs
/// before converting the winner to a [`ConnectorPath`].
struct Route {
    vertices: Vec<usize>,
    cost: f64,
}

/// One entry on the A* frontier: its `f` = g + heuristic priority, the `g` cost
/// so far it was pushed with (used to discard stale entries when a cheaper path
/// to the same state was found later), and the packed `(vertex, orientation)`
/// state ([`state_index`]).
struct Frontier {
    f: f64,
    g: f64,
    state: usize,
}

impl PartialEq for Frontier {
    fn eq(&self, other: &Self) -> bool {
        self.f == other.f && self.state == other.state
    }
}

impl Eq for Frontier {}

impl Ord for Frontier {
    /// Reversed so a [`BinaryHeap`] (a max-heap) pops the *smallest* `f` first,
    /// with ties broken toward the smaller state index for determinism.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.state.cmp(&self.state))
    }
}

impl PartialOrd for Frontier {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Routes a connector from `source` to `target` over `graph`, returning the
/// cheapest right-angle, obstacle-avoiding [`ConnectorPath`] between the two
/// nodes' boundary attachment points, or `None` when the connector is
/// unroutable (same node, a node with no registered footprint, or no path
/// between any attachment pair). See the module docs for the attachment search
/// and the degenerate cases.
pub fn route_connector(
    graph: &VisibilityGraph,
    source: &EntityId,
    target: &EntityId,
) -> Option<ConnectorPath> {
    if source == target {
        return None;
    }
    let starts = attachment_vertices(graph, source);
    let goals = attachment_vertices(graph, target);
    if starts.is_empty() || goals.is_empty() {
        return None;
    }

    let mut best: Option<Route> = None;
    for &start in &starts {
        for &goal in &goals {
            if let Some(route) = shortest_orthogonal_path(graph, start, goal, BEND_PENALTY)
                && best
                    .as_ref()
                    .is_none_or(|current| route.cost < current.cost)
            {
                best = Some(route);
            }
        }
    }

    best.map(|route| connector_path(graph, &route.vertices))
}

/// The graph-vertex indices of `id`'s present boundary attachment points — the
/// top-, bottom-, left-, and right-middle of its obstacle rectangle, each
/// included only if task 7 actually placed a vertex there (a midpoint swallowed
/// by an overlapping obstacle's interior is not a vertex). Empty when `id` has
/// no registered footprint.
fn attachment_vertices(graph: &VisibilityGraph, id: &EntityId) -> Vec<usize> {
    let Some(rect) = graph.obstacle(id) else {
        return Vec::new();
    };
    let center = rect.center();
    [
        Position::new(center.x, rect.y_min()),
        Position::new(center.x, rect.y_max()),
        Position::new(rect.x_min(), center.y),
        Position::new(rect.x_max(), center.y),
    ]
    .into_iter()
    .filter_map(|point| graph.index_of(point))
    .collect()
}

/// Runs the turn-penalised A* search (module docs) from vertex `start` to
/// vertex `goal` over `graph`, charging `bend_penalty` per 90° turn. Returns
/// the cheapest [`Route`], or `None` if no path exists. `bend_penalty` is a
/// parameter (rather than the [`BEND_PENALTY`] constant directly) so tests can
/// witness that the penalty genuinely changes which route is chosen.
fn shortest_orthogonal_path(
    graph: &VisibilityGraph,
    start: usize,
    goal: usize,
    bend_penalty: f64,
) -> Option<Route> {
    if start == goal {
        return Some(Route {
            vertices: vec![start],
            cost: 0.0,
        });
    }

    let state_count = graph.vertex_count() * STATES_PER_VERTEX;
    let mut best_g = vec![f64::INFINITY; state_count];
    let mut came_from = vec![usize::MAX; state_count];
    let goal_position = graph.vertices()[goal];

    let start_state = state_index(start, None);
    best_g[start_state] = 0.0;
    let mut frontier = BinaryHeap::new();
    frontier.push(Frontier {
        f: manhattan(graph.vertices()[start], goal_position),
        g: 0.0,
        state: start_state,
    });

    while let Some(Frontier { g, state, .. }) = frontier.pop() {
        if g > best_g[state] {
            continue;
        }
        let (vertex, incoming) = decode_state(state);
        if vertex == goal {
            return Some(reconstruct(&came_from, state, start_state, g));
        }

        let from = graph.vertices()[vertex];
        for &next in graph.neighbors(vertex) {
            let to = graph.vertices()[next];
            let move_orientation = orientation_between(from, to);
            let step = (to.x - from.x).hypot(to.y - from.y)
                + turn_cost(incoming, move_orientation, bend_penalty);
            let tentative = g + step;
            let next_state = state_index(next, Some(move_orientation));
            if tentative < best_g[next_state] {
                best_g[next_state] = tentative;
                came_from[next_state] = state;
                frontier.push(Frontier {
                    f: tentative + manhattan(to, goal_position),
                    g: tentative,
                    state: next_state,
                });
            }
        }
    }

    None
}

/// The bend penalty a move into `move_orientation` incurs given the
/// `incoming` orientation: nothing on the first move (no prior direction) or
/// when continuing straight, `bend_penalty` when turning.
fn turn_cost(
    incoming: Option<Orientation>,
    move_orientation: Orientation,
    bend_penalty: f64,
) -> f64 {
    match incoming {
        Some(orientation) if orientation != move_orientation => bend_penalty,
        _ => 0.0,
    }
}

/// Packs a `(vertex, incoming orientation)` state into a single index (module
/// docs): slot 0 = no orientation, 1 = horizontal, 2 = vertical.
fn state_index(vertex: usize, incoming: Option<Orientation>) -> usize {
    let slot = match incoming {
        None => 0,
        Some(Orientation::Horizontal) => 1,
        Some(Orientation::Vertical) => 2,
    };
    vertex * STATES_PER_VERTEX + slot
}

/// The inverse of [`state_index`].
fn decode_state(state: usize) -> (usize, Option<Orientation>) {
    let incoming = match state % STATES_PER_VERTEX {
        0 => None,
        1 => Some(Orientation::Horizontal),
        _ => Some(Orientation::Vertical),
    };
    (state / STATES_PER_VERTEX, incoming)
}

/// Whether the axis-aligned move from `a` to `b` runs down a column (shared x)
/// or along a row. Visibility-graph edges are always one or the other.
fn orientation_between(a: Position, b: Position) -> Orientation {
    if a.x == b.x {
        Orientation::Vertical
    } else {
        Orientation::Horizontal
    }
}

/// The Manhattan distance between two positions — the admissible A* heuristic
/// and, for the axis-aligned edges the graph contains, an edge's exact length.
fn manhattan(a: Position, b: Position) -> f64 {
    (a.x - b.x).abs() + (a.y - b.y).abs()
}

/// Rebuilds the vertex path from the `came_from` predecessor-state chain,
/// walking back from `goal_state` to `start_state` and reversing.
fn reconstruct(came_from: &[usize], goal_state: usize, start_state: usize, cost: f64) -> Route {
    let mut states = vec![goal_state];
    let mut current = goal_state;
    while current != start_state {
        current = came_from[current];
        states.push(current);
    }
    states.reverse();
    let vertices = states
        .iter()
        .map(|&state| state / STATES_PER_VERTEX)
        .collect();
    Route { vertices, cost }
}

/// Converts a vertex-index path into a [`ConnectorPath`], mapping each vertex
/// [`Position`] to a [`Point`] and collapsing redundant collinear points so the
/// path carries only its endpoints and genuine turn points.
fn connector_path(graph: &VisibilityGraph, vertices: &[usize]) -> ConnectorPath {
    let points: Vec<Point> = vertices
        .iter()
        .map(|&vertex| to_point(graph.vertices()[vertex]))
        .collect();
    ConnectorPath::new(simplify(points))
}

/// A vertex [`Position`] as a metrics [`Point`] — the one field-for-field
/// bridge this module needs between the two structurally-identical types.
fn to_point(position: Position) -> Point {
    Point::new(position.x, position.y)
}

/// Drops any interior point collinear with its two neighbours (a straight run
/// needs no waypoint), leaving endpoints and turn points only.
fn simplify(points: Vec<Point>) -> Vec<Point> {
    if points.len() <= 2 {
        return points;
    }
    let mut simplified = vec![points[0]];
    for window in points.windows(3) {
        let (previous, current, next) = (window[0], window[1], window[2]);
        let collinear = (previous.x == current.x && current.x == next.x)
            || (previous.y == current.y && current.y == next.y);
        if !collinear {
            simplified.push(current);
        }
    }
    simplified.push(points[points.len() - 1]);
    simplified
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{NodeSize, Placement, Rect, build_visibility_graph};
    use crate::model::EntityId;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    /// One node fixture: an id, its centre, and its footprint size.
    struct Node {
        id: &'static str,
        center: (f64, f64),
        size: (f64, f64),
    }

    fn node(id: &'static str, center: (f64, f64), size: (f64, f64)) -> Node {
        Node { id, center, size }
    }

    /// Builds a visibility graph from `(id, centre, size)` fixtures via the real
    /// public entry point — the same placement + sizes path production uses.
    fn graph_of(nodes: &[Node]) -> VisibilityGraph {
        let placement = Placement::from_positions(
            nodes
                .iter()
                .map(|n| (id(n.id), Position::new(n.center.0, n.center.1))),
        );
        let sizes: BTreeMap<EntityId, NodeSize> = nodes
            .iter()
            .map(|n| (id(n.id), NodeSize::new(n.size.0, n.size.1)))
            .collect();
        build_visibility_graph(&placement, &sizes)
    }

    /// The points of a routed connector as `(x, y)` pairs.
    fn points(path: &ConnectorPath) -> Vec<(f64, f64)> {
        path.points().iter().map(|p| (p.x, p.y)).collect()
    }

    /// `true` when the axis-aligned segment `a`-`b` passes through `rect`'s open
    /// interior — a local mirror of task 7's own clearance test, used to prove a
    /// routed path never cuts through a table.
    fn segment_enters_interior(a: (f64, f64), b: (f64, f64), rect: &Rect) -> bool {
        // A degenerate zero-width or zero-height rectangle has an empty interior
        // (task 7's `Rect::contains_in_interior` returns false for it), so no
        // segment can cross it — including a simplified run that straddles its
        // degenerate line. Match that semantics before the straddle test.
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return false;
        }
        if a.1 == b.1 {
            let y = a.1;
            let (x_lo, x_hi) = (a.0.min(b.0), a.0.max(b.0));
            rect.y_min() < y && y < rect.y_max() && x_lo < rect.x_max() && x_hi > rect.x_min()
        } else {
            let x = a.0;
            let (y_lo, y_hi) = (a.1.min(b.1), a.1.max(b.1));
            rect.x_min() < x && x < rect.x_max() && y_lo < rect.y_max() && y_hi > rect.y_min()
        }
    }

    /// Asserts no segment of `path` enters any obstacle interior in `graph`.
    fn assert_avoids_all_interiors(graph: &VisibilityGraph, path: &ConnectorPath) {
        let pts = points(path);
        for pair in pts.windows(2) {
            for rect in graph.obstacles().values() {
                assert!(
                    !segment_enters_interior(pair[0], pair[1], rect),
                    "segment {:?}-{:?} cuts through obstacle {:?}",
                    pair[0],
                    pair[1],
                    rect
                );
            }
        }
    }

    /// Straight-line (Euclidean) distance between two positions — the sense of
    /// "nearest" a naive fixed-side heuristic would use to pick which side of a
    /// node to leave from.
    fn euclidean(a: Position, b: Position) -> f64 {
        (a.x - b.x).hypot(a.y - b.y)
    }

    /// The cheapest route cost from a single `start` vertex to any vertex in
    /// `goals`, or `None` when `start` can reach none of them — exactly what a
    /// "leave from this one fixed side, then A* from there" shortcut computes.
    fn best_cost_from(graph: &VisibilityGraph, start: usize, goals: &[usize]) -> Option<f64> {
        goals
            .iter()
            .filter_map(|&goal| {
                shortest_orthogonal_path(graph, start, goal, BEND_PENALTY).map(|route| route.cost)
            })
            .reduce(f64::min)
    }

    // --- direct, unobstructed connection ----------------------------------

    #[test]
    fn two_nodes_with_nothing_between_route_as_a_straight_line_with_no_bends() {
        // `a` left, `c` right, same centre height, nothing between: the cheapest
        // route leaves a's right-middle and enters c's left-middle in one
        // straight horizontal segment — zero bends.
        let graph = graph_of(&[
            node("a", (0.0, 100.0), (40.0, 40.0)),
            node("c", (400.0, 100.0), (40.0, 40.0)),
        ]);
        let path = route_connector(&graph, &id("a"), &id("c")).expect("a direct route exists");

        assert_eq!(path.bend_count(), 0, "a clear straight route has no bends");
        assert_eq!(path.length(), 360.0, "from a's right edge to c's left edge");
        assert_eq!(points(&path), vec![(20.0, 100.0), (380.0, 100.0)]);
    }

    // --- right angles only -------------------------------------------------

    #[test]
    fn every_segment_of_a_routed_path_is_axis_aligned() {
        // A genuine assertion over the returned geometry: every consecutive
        // point pair shares an x or a y, so every segment is horizontal or
        // vertical. Checked over the obstacle-detour scene (which has real
        // bends), not only the trivial straight case.
        let graph = graph_of(&[
            node("a", (0.0, 100.0), (40.0, 40.0)),
            node("b", (200.0, 100.0), (40.0, 200.0)),
            node("c", (400.0, 100.0), (40.0, 40.0)),
        ]);
        let path = route_connector(&graph, &id("a"), &id("c")).expect("a route exists");

        let pts = points(&path);
        assert!(pts.len() >= 2);
        for pair in pts.windows(2) {
            assert!(
                pair[0].0 == pair[1].0 || pair[0].1 == pair[1].1,
                "segment {:?}-{:?} is neither horizontal nor vertical",
                pair[0],
                pair[1]
            );
        }
    }

    // --- obstacle avoidance ------------------------------------------------

    #[test]
    fn an_intervening_obstacle_forces_the_route_to_detour_around_it() {
        // `a` (left) and `c` (right) share centre height 100; `b` sits between
        // them and is strictly taller (y in [0, 200]), so its interior blocks
        // the straight a->c line. The A* route must climb over b's top (y <= 0)
        // or drop under its bottom (y >= 200) — proven by the path reaching one
        // of those bands and by at least two bends — and never cut through b.
        let graph = graph_of(&[
            node("a", (0.0, 100.0), (40.0, 40.0)),
            node("b", (200.0, 100.0), (40.0, 200.0)),
            node("c", (400.0, 100.0), (40.0, 40.0)),
        ]);
        let path = route_connector(&graph, &id("a"), &id("c")).expect("a detour route exists");

        assert!(
            path.bend_count() >= 2,
            "routing around b needs at least two turns, got {}",
            path.bend_count()
        );
        let pts = points(&path);
        let min_y = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let max_y = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        assert!(
            min_y <= 0.0 || max_y >= 200.0,
            "the route must reach b's top (<=0) or bottom (>=200) band; got y in [{min_y}, {max_y}]"
        );
        assert_avoids_all_interiors(&graph, &path);

        // The endpoints are boundary attachment midpoints of a and of c (which
        // exact side is chosen is free here — climbing over b from a's top or
        // from a's right costs the same — so we assert membership, not a side).
        let a_midpoints = [(0.0, 80.0), (0.0, 120.0), (-20.0, 100.0), (20.0, 100.0)];
        let c_midpoints = [
            (400.0, 80.0),
            (400.0, 120.0),
            (380.0, 100.0),
            (420.0, 100.0),
        ];
        assert!(
            a_midpoints.contains(pts.first().unwrap()),
            "the route must start at one of a's attachment midpoints, got {:?}",
            pts.first()
        );
        assert!(
            c_midpoints.contains(pts.last().unwrap()),
            "the route must end at one of c's attachment midpoints, got {:?}",
            pts.last()
        );
    }

    // --- the bend penalty genuinely changes the chosen route ---------------

    #[test]
    fn the_bend_penalty_makes_the_router_trade_length_to_remove_bends() {
        // Two offset baffles force an S/Z-shaped channel between s and g:
        //   baffle1 x[200,240] y[-120,40]  (pass below it, at y>=40)
        //   baffle2 x[300,340] y[-40,200]  (pass above it, at y<=-40)
        // The length-shortest route threads the channel (short, but four bends);
        // a route climbing over both baffles' tops is longer but has only two
        // bends. With no bend penalty A* takes the short, bendy channel; with
        // the real BEND_PENALTY it pays extra length to take the straighter,
        // two-bend route. Proving the constant is load-bearing: change it (to 0)
        // and the chosen route changes.
        let graph = graph_of(&[
            node("s", (0.0, 0.0), (40.0, 40.0)),
            node("baffle1", (220.0, -40.0), (40.0, 160.0)),
            node("baffle2", (320.0, 80.0), (40.0, 240.0)),
            node("g", (540.0, 0.0), (40.0, 40.0)),
        ]);
        let start = graph
            .index_of(Position::new(20.0, 0.0))
            .expect("s right-mid vertex");
        let goal = graph
            .index_of(Position::new(520.0, 0.0))
            .expect("g left-mid vertex");

        let without_penalty =
            shortest_orthogonal_path(&graph, start, goal, 0.0).expect("a channel route exists");
        let with_penalty = shortest_orthogonal_path(&graph, start, goal, BEND_PENALTY)
            .expect("a straighter route exists");

        let bendy = connector_path(&graph, &without_penalty.vertices);
        let straight = connector_path(&graph, &with_penalty.vertices);

        assert!(
            straight.bend_count() < bendy.bend_count(),
            "the penalty must reduce bends: penalised {} vs unpenalised {}",
            straight.bend_count(),
            bendy.bend_count()
        );
        assert!(
            straight.length() > bendy.length(),
            "the penalised route trades length for fewer bends: penalised {} vs unpenalised {}",
            straight.length(),
            bendy.length()
        );
    }

    // --- attachment-point selection ---------------------------------------

    #[test]
    fn the_cheapest_route_leaves_from_a_non_default_side() {
        // `a`'s right, top, and left are walled off; only its bottom is open,
        // and `b` sits straight below, so a's bottom-middle is both the only
        // routable side AND — b being due south — the geometrically nearest one.
        // This is a sanity check that the attachment search finds that single
        // open side and drops straight down with no bends; it does NOT witness a
        // farther side beating a nearer one (the winning side here is also the
        // nearest). For that genuine case — nearest side blocked, route leaving
        // from the far side — see
        // `the_cost_search_leaves_a_blocked_nearest_side_for_a_cheaper_farther_one`.
        let graph = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)),
            node("wall_right", (60.0, 0.0), (40.0, 400.0)),
            node("wall_top", (0.0, -60.0), (400.0, 40.0)),
            node("wall_left", (-60.0, 0.0), (40.0, 400.0)),
            node("b", (0.0, 400.0), (40.0, 40.0)),
        ]);
        let path = route_connector(&graph, &id("a"), &id("b")).expect("the open side routes");

        let pts = points(&path);
        assert_eq!(
            pts.first(),
            Some(&(0.0, 20.0)),
            "must leave from a's bottom-middle, the only unobstructed side"
        );
        assert_eq!(
            pts.last(),
            Some(&(0.0, 380.0)),
            "must arrive at b's top-middle"
        );
        assert_eq!(path.bend_count(), 0, "the open route is a straight drop");
        assert_avoids_all_interiors(&graph, &path);
    }

    #[test]
    fn the_cost_search_leaves_a_blocked_nearest_side_for_a_cheaper_farther_one() {
        // The genuine "nearest side blocked, farther side cheaper" witness the
        // module docs point at (the test above is only a sanity check — its
        // winning side is also its nearest). `b` sits directly to the right of
        // `a`, so a's geometrically nearest side to `b` is unambiguously its
        // right-middle (Euclidean distance 380, versus 400.5 for the top/bottom
        // midpoints and 420 for the left). But `a` is boxed: two walls overlap
        // its top and bottom edges — swallowing those two attachment midpoints
        // entirely — and a right-hand wall seals its right-middle into a closed
        // pocket with no exit. The only attachment vertex of `a` that reaches
        // `b` at all is its LEFT-middle, the side geometrically FARTHEST from
        // `b`. A router taking the naive "leave from the nearest side, then A*
        // from there" shortcut would start at the right-middle, find no path,
        // and wrongly declare the connector unroutable; the real multi-candidate
        // cost search enumerates all of a's present sides and routes out the far
        // left side and around. This test fails if the search is ever regressed
        // to a fixed nearest-side choice.
        let graph = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)), // a: x[-20,20], y[-20,20]
            // Two walls overlap a's top and bottom edges, swallowing a's
            // top-middle (0,-20) and bottom-middle (0,20) attachment vertices.
            node("cap_top", (0.0, -30.0), (120.0, 40.0)), // x[-60,60], y[-50,-10]
            node("cap_bottom", (0.0, 30.0), (120.0, 40.0)), // x[-60,60], y[10,50]
            // A right-hand wall seals a's right-middle (20,0) into a closed
            // pocket (bounded by a, the two caps, and this wall) with no exit.
            node("wall_right", (45.0, 0.0), (30.0, 100.0)), // x[30,60], y[-50,50]
            node("b", (400.0, 0.0), (40.0, 40.0)),          // b: x[380,420], y[-20,20]
        ]);

        // a offers exactly two present attachment vertices — its left- and
        // right-middles; the caps swallowed its top- and bottom-middles.
        let left_mid = graph.index_of(Position::new(-20.0, 0.0)).unwrap();
        let right_mid = graph.index_of(Position::new(20.0, 0.0)).unwrap();
        let mut a_starts = attachment_vertices(&graph, &id("a"));
        a_starts.sort_unstable();
        let mut expected = vec![left_mid, right_mid];
        expected.sort_unstable();
        assert_eq!(
            a_starts, expected,
            "the caps must swallow a's top/bottom sides, leaving only left and right"
        );

        // The geometrically nearest of a's present sides to b's centre is the
        // right-middle — the side a naive fixed-side heuristic would leave from.
        let b_center = graph.obstacle(&id("b")).unwrap().center();
        let nearest = *a_starts
            .iter()
            .min_by(|&&p, &&q| {
                euclidean(graph.vertices()[p], b_center)
                    .total_cmp(&euclidean(graph.vertices()[q], b_center))
            })
            .unwrap();
        assert_eq!(
            nearest, right_mid,
            "b sits due right, so a's right side is the geometrically nearest"
        );

        // A nearest-side shortcut finds NO route: the right-middle is sealed in.
        let b_goals = attachment_vertices(&graph, &id("b"));
        assert!(
            best_cost_from(&graph, right_mid, &b_goals).is_none(),
            "a's nearest side is walled into a closed pocket, so a nearest-side \
             shortcut would wrongly report the connector unroutable"
        );
        // ...while a's farther left side does reach b — so the connector is not
        // truly unroutable, only unroutable via the nearest side.
        assert!(
            best_cost_from(&graph, left_mid, &b_goals).is_some(),
            "a's far left side must yield a legal route the search can take"
        );

        // The real multi-candidate search routes the connector — out the far
        // LEFT side, never the sealed-in nearest right side.
        let path = route_connector(&graph, &id("a"), &id("b")).expect("the far side routes");
        let pts = points(&path);
        assert_eq!(
            pts.first(),
            Some(&(-20.0, 0.0)),
            "the cost search must leave from a's left-middle, the side farthest from b"
        );
        assert_ne!(
            pts.first(),
            Some(&(20.0, 0.0)),
            "the sealed-in nearest side must not be chosen"
        );
        assert_avoids_all_interiors(&graph, &path);
        for pair in pts.windows(2) {
            assert!(
                pair[0].0 == pair[1].0 || pair[0].1 == pair[1].1,
                "segment {:?}-{:?} must be axis-aligned",
                pair[0],
                pair[1]
            );
        }
    }

    // --- degenerate connectors --------------------------------------------

    #[test]
    fn routing_a_node_to_itself_is_unroutable() {
        let graph = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)),
            node("b", (300.0, 0.0), (40.0, 40.0)),
        ]);
        assert!(route_connector(&graph, &id("a"), &id("a")).is_none());
    }

    #[test]
    fn a_node_without_a_registered_footprint_is_unroutable() {
        // `ghost` has a position but no size, so task 7 registers no obstacle
        // rectangle and thus no attachment vertices: routing to or from it is
        // unroutable (a task-9 fallback concern, not this task's).
        let placement = Placement::from_positions([
            (id("ghost"), Position::new(0.0, 0.0)),
            (id("real"), Position::new(300.0, 0.0)),
        ]);
        let mut sizes = BTreeMap::new();
        sizes.insert(id("real"), NodeSize::new(40.0, 40.0));
        let graph = build_visibility_graph(&placement, &sizes);

        assert!(route_connector(&graph, &id("ghost"), &id("real")).is_none());
        assert!(route_connector(&graph, &id("real"), &id("ghost")).is_none());
    }

    // --- property test -----------------------------------------------------

    fn arbitrary_scene() -> impl Strategy<Value = Vec<(i32, i32, u32, u32)>> {
        proptest::collection::vec((-40i32..=40, -40i32..=40, 0u32..=50, 0u32..=50), 2..=6)
    }

    proptest! {
        /// Property: for ANY obstacle scene, a route the engine returns between
        /// two nodes never passes through any obstacle's interior. This holds by
        /// construction (the path is assembled from visibility-graph edges, none
        /// of which enter an interior), and this test guards it across the whole
        /// obstacle space the hand-written scenes sample only at points. An
        /// unroutable pair (None) is vacuously fine.
        #[test]
        fn a_routed_path_never_crosses_an_obstacle_interior(raw in arbitrary_scene()) {
            let placement = Placement::from_positions(
                raw.iter().enumerate().map(|(i, &(cx, cy, _, _))| {
                    (id(&format!("n{i}")), Position::new(cx as f64, cy as f64))
                }),
            );
            let sizes: BTreeMap<EntityId, NodeSize> = raw
                .iter()
                .enumerate()
                .map(|(i, &(_, _, w, h))| (id(&format!("n{i}")), NodeSize::new(w as f64, h as f64)))
                .collect();
            let graph = build_visibility_graph(&placement, &sizes);

            let first = id("n0");
            let second = id(&format!("n{}", raw.len() - 1));
            if let Some(path) = route_connector(&graph, &first, &second) {
                let pts = points(&path);
                for pair in pts.windows(2) {
                    for rect in graph.obstacles().values() {
                        prop_assert!(
                            !segment_enters_interior(pair[0], pair[1], rect),
                            "segment {:?}-{:?} crosses obstacle {:?}",
                            pair[0], pair[1], rect
                        );
                    }
                }
            }
        }
    }
}
