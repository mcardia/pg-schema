//! Visibility graph — the orthogonal routing engine's preprocessing step,
//! `specs/diagram-layout/tasks.md` task 7 and the first of the four routing
//! tasks (7-10). This is spec.md's Orthogonal routing engine requirement's
//! own first phase — "Obstacle-avoiding right-angle routing (visibility/grid
//! graph + A* + nudging)" — and plan.md's named step: "The routing engine
//! builds an orthogonal visibility/grid graph from node rectangles, finds
//! paths with A* (cost = length + bend penalty), then nudges parallel runs
//! apart". This module builds that graph; the A* search over it is task 8,
//! parallel-run nudging is task 9, and local invalidation on change is
//! task 10 — none of which this task reaches ahead of.
//!
//! ## What an orthogonal visibility graph is, and why it is its own phase
//!
//! Orthogonal (right-angle) connector routing needs a discrete graph of
//! candidate horizontal and vertical line segments to search over: an A*
//! pass (task 8) can only find a path if there is a graph of legal moves to
//! find it in. Building that graph is a geometry problem entirely separate
//! from the search that later runs over it — it depends only on where the
//! obstacles (node rectangles) are, not on which pair of nodes a particular
//! connector joins — so it is factored out as its own phase, exactly as the
//! placement pipeline factors layering (task 3) apart from coordinate
//! assignment (task 4). Computing it once and searching it many times (one
//! search per connector, task 8) is the shape the routing literature uses.
//!
//! ## The algorithm — the orthogonal visibility graph of Wybrow, Marriott &
//! ## Stuckey (2009)
//!
//! ADR-010 and plan.md name the design paper: Wybrow, Marriott & Stuckey,
//! "Orthogonal Connector Routing", Graph Drawing (GD) 2009, LNCS 5849,
//! pp. 219-231 (and the libavoid incremental-routing work built on it). Its
//! §3 constructs the *orthogonal visibility graph*: from the boundaries of
//! the obstacle rectangles and from each connection pin, take the set of
//! "interesting" vertical and horizontal lines; the graph's vertices are the
//! points where an interesting vertical line meets an interesting horizontal
//! line without lying inside an obstacle, and its edges join two vertices
//! that are adjacent along one such line with no obstacle interior between
//! them. This module implements exactly that construction, in the equivalent
//! grid-lattice formulation:
//!
//! 1. The interesting vertical positions [`xs`](build_visibility_graph) are
//!    the left and right edges of every obstacle, plus each node's own centre
//!    x (its single connection pin — see the pin note below); the interesting
//!    horizontal positions are the top and bottom edges plus each centre y.
//! 2. A lattice point `(x, y)` drawn from those two coordinate sets is a graph
//!    **vertex** unless it lies strictly inside some obstacle rectangle. A
//!    point on an obstacle's boundary is kept — hugging an edge is legal
//!    right-angle routing (parallel-run separation from those edges is
//!    nudging's concern, task 9, not this phase's).
//! 3. Two vertices adjacent along a row (same y, next x with a vertex) or a
//!    column (same x, next y with a vertex) get an **edge** unless the segment
//!    between them passes through the interior of any obstacle. Because every
//!    obstacle's four edges are themselves interesting coordinates, the only
//!    way an adjacent pair can straddle an obstacle interior is a segment that
//!    runs the full width (or height) of that obstacle at an interior height
//!    (or width); [`segment_enters_interior`] rejects exactly those. This is
//!    the invariant this task exists to guarantee and its tests witness:
//!    **no edge of the constructed graph passes through the interior of any
//!    node's rectangle**, so no connector the A* pass later routes over these
//!    edges can cut through a table.
//!
//! Each node contributes its **centre** as its one connection pin for now:
//! the centre point itself is interior and so is never a vertex, but the
//! centre-x column and centre-y row do produce the boundary-midpoint vertices
//! (top-, bottom-, left-, right-middle of each rectangle) a connector needs
//! to attach to a node. Refining that single centre pin into multiple
//! per-side attachment points is a task-8 concern (where a connector actually
//! chooses which side of a table to leave from); this phase only guarantees
//! the attachment vertices exist.
//!
//! ## Construction cost — known design debt
//!
//! This implementation builds the graph by a direct pairwise/lattice scan: the
//! |xs|×|ys| lattice is itself O(n²) in the obstacle count, an O(n) interior
//! check runs at every lattice point, and each of the O(n²) candidate edges is
//! cleared by an O(n) obstacle scan — so construction is roughly O(n³). The
//! Wybrow-Marriott-Stuckey paper cited above proves the *same* graph is
//! constructible in O(n²) via an O(n log n) sweep-line pass (its Theorem 1);
//! this module does not achieve that bound. That is acceptable for task 7's own
//! scope, which is correctness and tests only — performance calibration and
//! benchmarks are `specs/diagram-layout/tasks.md` tasks 15-17 — and it is
//! recorded here as known design debt to revisit (by replacing the
//! pairwise/lattice scan with the paper's sweep-line construction) if those
//! tasks' measurements at real schema sizes (100+ tables) show it matters.
//!
//! ## The design fork this task resolves — who owns node dimensions
//!
//! A visibility graph needs each node's *rectangle* (width and height), but
//! [`super::graph::LayoutGraph`] deliberately carries no node dimensions (its
//! own module docs: "no coordinates ... no node dimensions"), the placement
//! engine spaces nodes over their *centres* alone
//! ([`super::placement`]: "`LayoutGraph` deliberately carries no node
//! dimensions ... this phase spaces nodes uniformly and the canvas/routing
//! layer refines against real table widths later"), and
//! `docs/reference/model-files.md`'s Node position section persists only a
//! node's `nodeId`, `x`, `y`, and `userOwned` marker — it defines no width or
//! height field and implies none. (That document separately notes that the
//! routing engine's *computed connector paths* are never persisted either: the
//! routing phase "recomputes them locally around whatever positions and
//! obstacles it finds on load" — a statement about connector paths, not node
//! dimensions.) So no node-dimension type exists anywhere yet, and none should
//! be invented at the persistence layer.
//!
//! This task is that routing layer, so it must decide. Two honest options
//! existed: invent one fixed nominal rectangle size (as [`super::placement`]
//! invented nominal *spacing* constants), or take real per-node dimensions
//! from the caller. Obstacle avoidance is meaningless without each table's
//! *real* footprint — a wide table with many columns occupies far more room
//! than a narrow one, and a connector that avoids a fictitious uniform box
//! would still cut through the real table — so this module invents no nominal
//! default. It takes a caller-supplied [`NodeSize`] (width and height) per
//! node and forms that node's obstacle rectangle by centring the size on the
//! node's [`super::placement::Position`], honouring the centre convention the
//! rest of the layout engine already relies on ([`super::packing`] takes its
//! component bounding boxes "over node *centres*"). The size — not the centre
//! — is what the caller supplies, so a node's obstacle can never drift away
//! from where it was placed: the centre has exactly one source of truth, the
//! [`Placement`]. Future callers (the UI canvas, tasks 19+) pass real
//! per-table dimensions derived from actual column counts once those exist;
//! tests pass small hand-picked sizes. Only a node present in *both* the
//! placement and the size map becomes an obstacle: a node with a position but
//! no known size contributes no footprint (it is treated as a bare point a
//! connector may pass), and a size with no placed position has nowhere to be
//! centred, so both are simply skipped — construction never fails, matching
//! every other phase of this engine ([`super::placement::place`],
//! [`super::packing::place_packed`], [`super::incremental::place_incremental`]
//! are all total).
//!
//! ## Coordinate space and determinism
//!
//! Vertices are [`super::placement::Position`]s in the schema diagram's own
//! logical space (model-files.md's Node position `x`/`y` convention, not
//! screen pixels), the same units placement produces, so the routing graph
//! and the positions it routes between share one frame. Interesting
//! coordinates are version-sorted and de-duplicated and vertices are numbered
//! row-major, so the graph depends only on the obstacle set, never on map or
//! insertion order — the determinism discipline the rest of the layout module
//! keeps.

use super::super::model::EntityId;
use super::placement::{Placement, Position};
use std::collections::BTreeMap;

/// One node's footprint on the diagram — the width and height a caller
/// supplies so this module can treat the node as an obstacle. The rectangle
/// itself is this size centred on the node's [`Position`] (module docs, the
/// design fork): the caller owns the *size*, the [`Placement`] owns the
/// *centre*. Both are in the diagram's own logical units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeSize {
    pub width: f64,
    pub height: f64,
}

impl NodeSize {
    pub fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// An axis-aligned obstacle rectangle in the diagram's logical space, stored
/// as its low/high bounds on each axis (always ordered `min <= max`, so an
/// inverted or zero-extent input is tolerated as a degenerate rectangle with
/// an empty interior rather than a panic). Built by centring a [`NodeSize`]
/// on a node's [`Position`] ([`Rect::from_center`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
}

impl Rect {
    /// The `width` x `height` rectangle centred on `center` — the way a node's
    /// obstacle is formed from its [`Placement`] centre and caller-supplied
    /// [`NodeSize`] (module docs). A negative `width`/`height` is normalised
    /// to its absolute extent so the interior stays well defined.
    pub fn from_center(center: Position, width: f64, height: f64) -> Self {
        let half_width = (width / 2.0).abs();
        let half_height = (height / 2.0).abs();
        Self {
            x_min: center.x - half_width,
            x_max: center.x + half_width,
            y_min: center.y - half_height,
            y_max: center.y + half_height,
        }
    }

    pub fn x_min(&self) -> f64 {
        self.x_min
    }

    pub fn x_max(&self) -> f64 {
        self.x_max
    }

    pub fn y_min(&self) -> f64 {
        self.y_min
    }

    pub fn y_max(&self) -> f64 {
        self.y_max
    }

    pub fn width(&self) -> f64 {
        self.x_max - self.x_min
    }

    pub fn height(&self) -> f64 {
        self.y_max - self.y_min
    }

    /// The rectangle's centre point — the node's own [`Position`].
    pub fn center(&self) -> Position {
        Position::new(
            (self.x_min + self.x_max) / 2.0,
            (self.y_min + self.y_max) / 2.0,
        )
    }

    /// `true` when `(x, y)` lies strictly inside this rectangle — a point on
    /// the boundary is *not* interior, so edge-hugging vertices and segments
    /// (which touch a boundary but never enter it) are legal. A degenerate
    /// zero- or negative-extent rectangle has an empty interior and so
    /// contains nothing.
    pub fn contains_in_interior(&self, x: f64, y: f64) -> bool {
        self.x_min < x && x < self.x_max && self.y_min < y && y < self.y_max
    }
}

/// Whether a routing edge runs along a row or a column — recorded so a later
/// pass (nudging, task 9) can reason about parallel runs by orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

/// One edge of the visibility graph: a legal horizontal or vertical move
/// between two adjacent vertices (`a` and `b` index into
/// [`VisibilityGraph::vertices`]) whose connecting segment enters no
/// obstacle's interior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibilityEdge {
    a: usize,
    b: usize,
    orientation: Orientation,
}

impl VisibilityEdge {
    /// One endpoint's vertex index.
    pub fn a(&self) -> usize {
        self.a
    }

    /// The other endpoint's vertex index.
    pub fn b(&self) -> usize {
        self.b
    }

    pub fn orientation(&self) -> Orientation {
        self.orientation
    }
}

/// The orthogonal visibility graph over one schema diagram's obstacles: the
/// vertices and horizontal/vertical edges an A* pass (task 8) searches for a
/// connector route. See the module docs for the construction and the
/// no-edge-through-any-interior guarantee.
#[derive(Debug, Clone, Default)]
pub struct VisibilityGraph {
    vertices: Vec<Position>,
    edges: Vec<VisibilityEdge>,
    adjacency: Vec<Vec<usize>>,
    obstacles: BTreeMap<EntityId, Rect>,
}

impl VisibilityGraph {
    /// Every vertex, in row-major (ascending y, then ascending x) order.
    pub fn vertices(&self) -> &[Position] {
        &self.vertices
    }

    /// Every edge (horizontal edges row-major, then vertical edges
    /// column-major).
    pub fn edges(&self) -> &[VisibilityEdge] {
        &self.edges
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// `true` when the graph has no vertices (the zero-obstacle case).
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// The vertex indices adjacent to `vertex` — the legal next moves an A*
    /// (or a connectivity walk) may take from it.
    pub fn neighbors(&self, vertex: usize) -> &[usize] {
        &self.adjacency[vertex]
    }

    /// The index of the vertex located exactly at `point`, if the graph has
    /// one. Vertices sit on the interesting-coordinate lattice, so a caller
    /// that computed `point` from the same obstacle bounds (a boundary
    /// midpoint, say) matches exactly without any tolerance.
    pub fn index_of(&self, point: Position) -> Option<usize> {
        self.vertices
            .iter()
            .position(|v| v.x == point.x && v.y == point.y)
    }

    /// The two endpoint positions of `edge`.
    pub fn edge_endpoints(&self, edge: &VisibilityEdge) -> (Position, Position) {
        (self.vertices[edge.a], self.vertices[edge.b])
    }

    /// The obstacle rectangles the graph was built to avoid, keyed by node id
    /// — the footprints task 8 attaches connectors to and task 9 nudges runs
    /// away from.
    pub fn obstacles(&self) -> &BTreeMap<EntityId, Rect> {
        &self.obstacles
    }

    /// This node's obstacle rectangle, if it was an obstacle in this graph.
    pub fn obstacle(&self, id: &EntityId) -> Option<&Rect> {
        self.obstacles.get(id)
    }

    /// Builds the graph from an already-formed obstacle set — the core
    /// construction the public [`build_visibility_graph`] delegates to once it
    /// has turned a placement and sizes into rectangles.
    fn from_obstacles(obstacles: BTreeMap<EntityId, Rect>) -> Self {
        let rects: Vec<Rect> = obstacles.values().copied().collect();

        // Interesting coordinates: each obstacle's edges plus its centre pin.
        let xs = sorted_unique(rects.iter().flat_map(|r| [r.x_min, r.x_max, r.center().x]));
        let ys = sorted_unique(rects.iter().flat_map(|r| [r.y_min, r.y_max, r.center().y]));

        // Vertices: every lattice point not strictly inside an obstacle,
        // numbered row-major. `grid[yi][xi]` holds a vertex's index or `None`
        // where the point falls inside an obstacle.
        let mut vertices: Vec<Position> = Vec::new();
        let mut grid: Vec<Vec<Option<usize>>> = vec![vec![None; xs.len()]; ys.len()];
        for (yi, &y) in ys.iter().enumerate() {
            for (xi, &x) in xs.iter().enumerate() {
                if rects.iter().any(|r| r.contains_in_interior(x, y)) {
                    continue;
                }
                grid[yi][xi] = Some(vertices.len());
                vertices.push(Position::new(x, y));
            }
        }

        let mut edges: Vec<VisibilityEdge> = Vec::new();
        let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); vertices.len()];

        // Horizontal edges: within each row, join a vertex to the next vertex
        // to its right when the segment between them clears every interior.
        for row in &grid {
            let mut previous: Option<usize> = None;
            for &cell in row {
                let Some(current) = cell else { continue };
                if let Some(prev) = previous
                    && segment_clear(vertices[prev], vertices[current], &rects)
                {
                    push_edge(
                        &mut edges,
                        &mut adjacency,
                        prev,
                        current,
                        Orientation::Horizontal,
                    );
                }
                previous = Some(current);
            }
        }

        // Vertical edges: within each column, join a vertex to the next vertex
        // below it under the same clearance test.
        for xi in 0..xs.len() {
            let mut previous: Option<usize> = None;
            for row in &grid {
                let Some(current) = row[xi] else { continue };
                if let Some(prev) = previous
                    && segment_clear(vertices[prev], vertices[current], &rects)
                {
                    push_edge(
                        &mut edges,
                        &mut adjacency,
                        prev,
                        current,
                        Orientation::Vertical,
                    );
                }
                previous = Some(current);
            }
        }

        Self {
            vertices,
            edges,
            adjacency,
            obstacles,
        }
    }
}

/// Builds the orthogonal visibility graph for one schema diagram from
/// `placement` (the node centres) and `node_sizes` (each node's caller-owned
/// footprint). A node present in both becomes an obstacle rectangle — its
/// [`NodeSize`] centred on its [`Position`] — and the returned graph offers no
/// edge that passes through any such rectangle's interior (module docs). An
/// empty placement (or one whose nodes have no known size) yields an empty
/// graph; construction never fails.
pub fn build_visibility_graph(
    placement: &Placement,
    node_sizes: &BTreeMap<EntityId, NodeSize>,
) -> VisibilityGraph {
    let mut obstacles: BTreeMap<EntityId, Rect> = BTreeMap::new();
    for (id, position) in placement.iter() {
        if let Some(size) = node_sizes.get(id) {
            obstacles.insert(
                id.clone(),
                Rect::from_center(*position, size.width, size.height),
            );
        }
    }
    VisibilityGraph::from_obstacles(obstacles)
}

/// Records an undirected edge between `a` and `b` and its two adjacency links.
fn push_edge(
    edges: &mut Vec<VisibilityEdge>,
    adjacency: &mut [Vec<usize>],
    a: usize,
    b: usize,
    orientation: Orientation,
) {
    edges.push(VisibilityEdge { a, b, orientation });
    adjacency[a].push(b);
    adjacency[b].push(a);
}

/// The ascending, de-duplicated coordinate set — version-sorted by
/// [`f64::total_cmp`] and stripped of exact duplicates, matching the
/// determinism the rest of the layout module keeps.
fn sorted_unique(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut values: Vec<f64> = values.collect();
    values.sort_by(f64::total_cmp);
    values.dedup();
    values
}

/// `true` when the axis-aligned segment `a`-`b` enters no obstacle's interior
/// — the clearance test every edge must pass (module docs).
fn segment_clear(a: Position, b: Position, rects: &[Rect]) -> bool {
    !rects.iter().any(|rect| segment_enters_interior(a, b, rect))
}

/// `true` when the axis-aligned segment `a`-`b` passes through `rect`'s open
/// interior. A horizontal segment does so iff its height is strictly inside
/// the rectangle's vertical span and its horizontal span overlaps the
/// rectangle's open horizontal span (and symmetrically for a vertical
/// segment); a segment merely running along a boundary never enters.
fn segment_enters_interior(a: Position, b: Position, rect: &Rect) -> bool {
    if a.y == b.y {
        let y = a.y;
        let x_lo = a.x.min(b.x);
        let x_hi = a.x.max(b.x);
        rect.y_min < y && y < rect.y_max && x_lo < rect.x_max && x_hi > rect.x_min
    } else {
        let x = a.x;
        let y_lo = a.y.min(b.y);
        let y_hi = a.y.max(b.y);
        rect.x_min < x && x < rect.x_max && y_lo < rect.y_max && y_hi > rect.y_min
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EntityId;
    use proptest::prelude::*;
    use std::collections::{BTreeMap, VecDeque};

    /// A vertex position reduced to its exact `(x, y)` bit pattern — the unit
    /// of the insertion-order-independent set comparisons below.
    type CanonicalPoint = (u64, u64);
    /// An edge reduced to its two direction-ordered endpoints plus an
    /// orientation discriminant (`0` horizontal, `1` vertical).
    type CanonicalEdge = (CanonicalPoint, CanonicalPoint, u8);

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

    /// Builds a graph from a list of `(id, centre, size)` node fixtures via
    /// the real public entry point — the same placement + sizes path
    /// production uses.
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

    /// Whether the graph has any path between `from` and `to` visiting only
    /// vertices `allowed` accepts — the connectivity witness the routing tests
    /// use in place of the not-yet-built A* pass. With an always-true `allowed`
    /// it is plain reachability; restricted to a band it proves a route must
    /// leave that band.
    fn path_exists(
        graph: &VisibilityGraph,
        from: usize,
        to: usize,
        allowed: impl Fn(Position) -> bool,
    ) -> bool {
        if !allowed(graph.vertices()[from]) || !allowed(graph.vertices()[to]) {
            return false;
        }
        let mut seen = vec![false; graph.vertex_count()];
        seen[from] = true;
        let mut queue: VecDeque<usize> = VecDeque::from([from]);
        while let Some(vertex) = queue.pop_front() {
            if vertex == to {
                return true;
            }
            for &next in graph.neighbors(vertex) {
                if !seen[next] && allowed(graph.vertices()[next]) {
                    seen[next] = true;
                    queue.push_back(next);
                }
            }
        }
        false
    }

    /// The vertex at exactly `(x, y)`, which the fixtures place on the
    /// interesting-coordinate lattice (a boundary midpoint or corner).
    fn vertex_at(graph: &VisibilityGraph, x: f64, y: f64) -> usize {
        graph
            .index_of(Position::new(x, y))
            .unwrap_or_else(|| panic!("expected a vertex at ({x}, {y})"))
    }

    /// Asserts the core invariant: no edge of the graph passes through the
    /// interior of any obstacle rectangle.
    fn assert_no_edge_through_any_interior(graph: &VisibilityGraph) {
        for edge in graph.edges() {
            let (a, b) = graph.edge_endpoints(edge);
            for rect in graph.obstacles().values() {
                assert!(
                    !segment_enters_interior(a, b, rect),
                    "edge {a:?}-{b:?} cuts through obstacle {rect:?}"
                );
            }
        }
    }

    /// The orientation the graph tagged onto the edge joining vertices `a` and
    /// `b` (in either direction), if such an edge exists.
    fn orientation_between(graph: &VisibilityGraph, a: usize, b: usize) -> Option<Orientation> {
        graph
            .edges()
            .iter()
            .find(|e| (e.a() == a && e.b() == b) || (e.a() == b && e.b() == a))
            .map(|e| e.orientation())
    }

    /// The graph's vertex positions as an insertion-order-independent canonical
    /// set: exact `(x, y)` bit patterns sorted into one total order, so two
    /// graphs with the same vertex set compare equal regardless of numbering.
    fn canonical_vertices(graph: &VisibilityGraph) -> Vec<CanonicalPoint> {
        let mut vertices: Vec<CanonicalPoint> = graph
            .vertices()
            .iter()
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .collect();
        vertices.sort_unstable();
        vertices
    }

    /// The graph's edges as an insertion-order-independent canonical set: each
    /// edge reduced to its two endpoint positions (ordered within the pair so
    /// direction does not matter) plus its orientation discriminant, then the
    /// whole collection sorted.
    fn canonical_edges(graph: &VisibilityGraph) -> Vec<CanonicalEdge> {
        let mut edges: Vec<CanonicalEdge> = graph
            .edges()
            .iter()
            .map(|edge| {
                let (a, b) = graph.edge_endpoints(edge);
                let pa = (a.x.to_bits(), a.y.to_bits());
                let pb = (b.x.to_bits(), b.y.to_bits());
                let (lo, hi) = if pa <= pb { (pa, pb) } else { (pb, pa) };
                let orientation = match edge.orientation() {
                    Orientation::Horizontal => 0u8,
                    Orientation::Vertical => 1u8,
                };
                (lo, hi, orientation)
            })
            .collect();
        edges.sort_unstable();
        edges
    }

    // --- degenerate cases -------------------------------------------------

    #[test]
    fn an_empty_graph_has_no_vertices_or_edges() {
        let graph = graph_of(&[]);
        assert!(graph.is_empty());
        assert_eq!(graph.vertex_count(), 0);
        assert_eq!(graph.edge_count(), 0);
    }

    #[test]
    fn a_single_node_constructs_without_error_and_never_enters_its_interior() {
        // One 40x40 node at the origin. It has no connector to route (a single
        // node), but the graph must still build: its eight boundary vertices
        // (four corners + four edge midpoints) exist, its centre does not, and
        // no edge crosses its interior.
        let graph = graph_of(&[node("solo", (0.0, 0.0), (40.0, 40.0))]);

        assert!(!graph.is_empty());
        // The centre is interior, so it is never a vertex...
        assert!(graph.index_of(Position::new(0.0, 0.0)).is_none());
        // ...but the four edge midpoints and four corners are.
        for (x, y) in [
            (-20.0, -20.0),
            (0.0, -20.0),
            (20.0, -20.0),
            (-20.0, 0.0),
            (20.0, 0.0),
            (-20.0, 20.0),
            (0.0, 20.0),
            (20.0, 20.0),
        ] {
            assert!(
                graph.index_of(Position::new(x, y)).is_some(),
                "expected a boundary vertex at ({x}, {y})"
            );
        }
        assert_eq!(graph.vertex_count(), 8);
        assert_no_edge_through_any_interior(&graph);
    }

    // --- the no-interior invariant on hand scenes -------------------------

    #[test]
    fn no_edge_passes_through_an_obstacle_interior() {
        // Three separated nodes: the invariant must hold across all of them.
        let graph = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)),
            node("b", (200.0, 0.0), (60.0, 80.0)),
            node("c", (100.0, 200.0), (40.0, 40.0)),
        ]);
        assert_no_edge_through_any_interior(&graph);
    }

    #[test]
    fn no_vertex_lies_strictly_inside_any_obstacle() {
        let graph = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)),
            node("b", (200.0, 0.0), (60.0, 80.0)),
        ]);
        for &vertex in graph.vertices() {
            for rect in graph.obstacles().values() {
                assert!(
                    !rect.contains_in_interior(vertex.x, vertex.y),
                    "vertex {vertex:?} sits inside obstacle {rect:?}"
                );
            }
        }
    }

    #[test]
    fn a_boundary_hugging_edge_is_allowed_while_interior_crossing_ones_are_not() {
        // A single node: the four segments along its top/bottom/left/right
        // edges must exist as edges (hugging a boundary is legal), proving the
        // graph is not so conservative it forbids routing beside a table.
        let graph = graph_of(&[node("solo", (0.0, 0.0), (40.0, 40.0))]);

        let top_left = vertex_at(&graph, -20.0, -20.0);
        let top_mid = vertex_at(&graph, 0.0, -20.0);
        // The top edge runs left-corner -> top-middle along y = -20 (the
        // rectangle's top boundary), which is not interior, so the edge exists.
        assert!(
            graph.neighbors(top_left).contains(&top_mid),
            "the segment hugging the top boundary should be an edge"
        );
        assert_no_edge_through_any_interior(&graph);
    }

    // --- two nodes, nothing between: a direct connection ------------------

    #[test]
    fn two_nodes_with_nothing_between_them_connect_directly() {
        // `a` on the left, `c` on the right, same centre height, nothing
        // between: their facing boundary midpoints must be joined by a single
        // direct horizontal edge (no detour needed).
        let graph = graph_of(&[
            node("a", (0.0, 100.0), (40.0, 40.0)),
            node("c", (400.0, 100.0), (40.0, 40.0)),
        ]);
        assert_no_edge_through_any_interior(&graph);

        // a's right-middle and c's left-middle, both at y = 100.
        let a_right = vertex_at(&graph, 20.0, 100.0);
        let c_left = vertex_at(&graph, 380.0, 100.0);

        assert!(
            graph.neighbors(a_right).contains(&c_left),
            "with nothing between them the two nodes should share a direct edge"
        );
        assert!(path_exists(&graph, a_right, c_left, |_| true));
    }

    // --- an intervening obstacle forces a detour -------------------------

    #[test]
    fn an_intervening_obstacle_forces_the_graph_to_route_around_it() {
        // `a` (left) and `c` (right) share centre height 100; `b` sits between
        // them and is strictly taller, so its interior blocks the straight
        // line joining a and c. The graph must (1) never offer an edge through
        // b's interior, (2) still connect a and c (a detour exists), and
        // (3) offer NO route that stays inside b's vertical band — the honest
        // obstacle-avoidance witness: any a->c route must climb over or drop
        // under b, never punch through it.
        let graph = graph_of(&[
            node("a", (0.0, 100.0), (40.0, 40.0)), // a: x[-20,20], y[80,120]
            node("b", (200.0, 100.0), (40.0, 200.0)), // b: x[180,220], y[0,200]
            node("c", (400.0, 100.0), (40.0, 40.0)), // c: x[380,420], y[80,120]
        ]);
        assert_no_edge_through_any_interior(&graph);

        let a_right = vertex_at(&graph, 20.0, 100.0);
        let c_left = vertex_at(&graph, 380.0, 100.0);

        // (2) a and c are still connected: routing is possible.
        assert!(
            path_exists(&graph, a_right, c_left, |_| true),
            "a and c must remain connected via a detour around b"
        );

        // The two nodes are NOT directly adjacent — the straight line is gone.
        assert!(
            !graph.neighbors(a_right).contains(&c_left),
            "the straight a->c edge must be absent, blocked by b"
        );

        // (3) No route stays strictly inside b's vertical band: to cross b's
        // x-span at any interior height would enter b's interior, which no
        // edge does, so a and c are unreachable without leaving the band.
        let within_bs_band = |p: Position| p.y > 0.0 && p.y < 200.0;
        assert!(within_bs_band(graph.vertices()[a_right]));
        assert!(within_bs_band(graph.vertices()[c_left]));
        assert!(
            !path_exists(&graph, a_right, c_left, within_bs_band),
            "no a->c route may stay inside b's band; it must detour over or under"
        );
    }

    // --- edge orientation tagging -----------------------------------------

    #[test]
    fn edges_are_tagged_with_their_run_orientation() {
        // Two nodes side by side sharing centre height: the segment joining
        // their facing midpoints runs along a row, so its edge is Horizontal.
        let horizontal = graph_of(&[
            node("a", (0.0, 100.0), (40.0, 40.0)),
            node("c", (400.0, 100.0), (40.0, 40.0)),
        ]);
        let a_right = vertex_at(&horizontal, 20.0, 100.0);
        let c_left = vertex_at(&horizontal, 380.0, 100.0);
        assert_eq!(
            orientation_between(&horizontal, a_right, c_left),
            Some(Orientation::Horizontal),
            "an edge along a shared row must be tagged Horizontal"
        );

        // Two nodes stacked sharing centre x: the segment joining their facing
        // midpoints runs down a column, so its edge is Vertical.
        let vertical = graph_of(&[
            node("top", (100.0, 0.0), (40.0, 40.0)),
            node("bottom", (100.0, 400.0), (40.0, 40.0)),
        ]);
        let top_bottom = vertex_at(&vertical, 100.0, 20.0);
        let bottom_top = vertex_at(&vertical, 100.0, 380.0);
        assert_eq!(
            orientation_between(&vertical, top_bottom, bottom_top),
            Some(Orientation::Vertical),
            "an edge along a shared column must be tagged Vertical"
        );
    }

    // --- determinism / insertion-order independence -----------------------

    #[test]
    fn the_graph_depends_only_on_the_obstacle_set_not_insertion_order() {
        // The module doc claims the graph "depends only on the obstacle set,
        // never on map or insertion order". Building the same three-node scene
        // in two different node orderings must yield the same vertex set and
        // the same edge set (compared order-independently).
        let forward = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)),
            node("b", (200.0, 0.0), (60.0, 80.0)),
            node("c", (100.0, 200.0), (40.0, 40.0)),
        ]);
        let reversed = graph_of(&[
            node("c", (100.0, 200.0), (40.0, 40.0)),
            node("b", (200.0, 0.0), (60.0, 80.0)),
            node("a", (0.0, 0.0), (40.0, 40.0)),
        ]);

        assert_eq!(
            canonical_vertices(&forward),
            canonical_vertices(&reversed),
            "the vertex set must not depend on insertion order"
        );
        assert_eq!(
            canonical_edges(&forward),
            canonical_edges(&reversed),
            "the edge set must not depend on insertion order"
        );
    }

    // --- property test ----------------------------------------------------

    fn arbitrary_nodes() -> impl Strategy<Value = Vec<(i32, i32, u32, u32)>> {
        // Small integer centres and sizes keep coordinates exact and cases
        // legible while still producing overlaps, alignments, and enclosures.
        proptest::collection::vec((-30i32..=30, -30i32..=30, 0u32..=40, 0u32..=40), 0..=6)
    }

    proptest! {
        /// Property: for ANY set of obstacle rectangles — arbitrary centres and
        /// sizes, including zero-size, overlapping, aligned, and fully
        /// enclosing ones — the constructed graph never offers an edge that
        /// passes through any obstacle's interior, and never places a vertex
        /// strictly inside one. This is the invariant task 7 exists to
        /// guarantee, checked across the whole obstacle space the hand-written
        /// scenes sample only at points.
        #[test]
        fn no_constructed_edge_ever_crosses_an_obstacle_interior(
            raw in arbitrary_nodes(),
        ) {
            let placement = Placement::from_positions(
                raw.iter().enumerate().map(|(i, &(cx, cy, _, _))| {
                    (id(&format!("n{i}")), Position::new(cx as f64, cy as f64))
                }),
            );
            let sizes: BTreeMap<EntityId, NodeSize> = raw
                .iter()
                .enumerate()
                .map(|(i, &(_, _, w, h))| {
                    (id(&format!("n{i}")), NodeSize::new(w as f64, h as f64))
                })
                .collect();

            let graph = build_visibility_graph(&placement, &sizes);

            for edge in graph.edges() {
                let (a, b) = graph.edge_endpoints(edge);
                for rect in graph.obstacles().values() {
                    prop_assert!(
                        !segment_enters_interior(a, b, rect),
                        "edge {:?}-{:?} crosses obstacle {:?}", a, b, rect
                    );
                }
            }
            for &vertex in graph.vertices() {
                for rect in graph.obstacles().values() {
                    prop_assert!(
                        !rect.contains_in_interior(vertex.x, vertex.y),
                        "vertex {:?} inside obstacle {:?}", vertex, rect
                    );
                }
            }
        }
    }
}
