//! Nudging and the unroutable-connector fallback — the orthogonal routing
//! engine's finishing pass, `specs/diagram-layout/tasks.md` task 9 and the
//! third of the four routing tasks (7-10). Task 7 ([`super::visibility`])
//! built the discrete graph of legal right-angle moves, task 8
//! ([`super::routing`]) searched it with A* for each connector's route, and
//! this task takes the *set* of routed connectors and (1) nudges parallel runs
//! apart so no two different connectors' segments remain collinear-overlapping,
//! and (2) supplies the fallback path spec.md's Orthogonal-routing-engine
//! exception requires for a connector whose target is fully enclosed. Local
//! invalidation and incremental re-route are task 10 — this task does not reach
//! ahead of it.
//!
//! This is spec.md's Orthogonal routing engine requirement's own third phase —
//! "Obstacle-avoiding right-angle routing (visibility/grid graph + A* +
//! nudging) with parallel-segment separation" — and its named exception: "An
//! unroutable connector (fully enclosed target) falls back to the shortest
//! orthogonal path with overlap allowed, flagged in metrics." plan.md's step:
//! "...finds paths with A* (cost = length + bend penalty), then nudges parallel
//! runs apart...". ADR-010 and plan.md name the design authority — Wybrow,
//! Marriott & Stuckey, "Orthogonal Connector Routing", Graph Drawing (GD) 2009,
//! LNCS 5849, pp. 219-231, and the libavoid incremental-routing work built on
//! it, whose pipeline runs a distinct nudging/separation pass *after* routing,
//! which is exactly the precedent this task follows: routing (task 8) and
//! nudging (this task) are separate phases, the second operating on the first's
//! output.
//!
//! ## The "flagged in metrics" design fork — a routing-layer enum, not a
//! ## mutation of [`ConnectorPath`] or [`super::metrics`]
//!
//! spec.md's exception says a fallback route is "flagged in metrics". Two honest
//! options existed: add a flag field to [`ConnectorPath`] (or a new metrics
//! function), or introduce a new wrapping type at the routing layer.
//! [`ConnectorPath`] is already shipped and consumed by tasks 2 and 8 and is the
//! metrics vocabulary the whole [`super::metrics`] module is built around; adding
//! a field to it would ripple into already-passing tests for a concern
//! ([`super::metrics`]) that is deliberately a pure function of routed geometry
//! alone (its own module docs: independent of graph, positions — and, by the same
//! reasoning, independent of *how* a path was routed). So this module introduces
//! [`RoutedConnector`], an enum wrapping a [`ConnectorPath`] and distinguishing an
//! obstacle-avoided [`RoutedConnector::Routed`] route from a
//! [`RoutedConnector::Fallback`] one. A harness or view-model computing quality
//! metrics can then count [`RoutedConnector::is_fallback`] connectors separately
//! (or exclude them from a crossing/overlap budget), which is what "flagged in
//! metrics" needs, without [`ConnectorPath`] or [`super::metrics`] changing at
//! all. This mirrors how task 7 ([`super::visibility`]) and task 8
//! ([`super::routing`]) documented their own design forks rather than reaching
//! into a shipped type.
//!
//! ## Sub-feature 2 — the unroutable-connector fallback
//!
//! [`route_connector`] returns `None` in three cases its own docs enumerate:
//! source and target the same node, a node with no registered footprint, or no
//! path between any attachment pair. Only the third — spec.md's "fully enclosed
//! target" — is the fallback case; the first two are genuinely degenerate and
//! must *not* silently draw a line. [`route_connector_or_fallback`] distinguishes
//! them using only the public [`VisibilityGraph::obstacle`]: a fallback is
//! produced exactly when [`route_connector`] returned `None`, the two ids are
//! distinct, *and both have a registered footprint* (`obstacle(id).is_some()`).
//! Same-node collapses the distinctness check; a footprintless node fails the
//! obstacle check; neither yields a fallback. This reads the enclosure condition
//! off the public API without exposing [`super::routing`]'s private
//! attachment-vertex internals, and covers both the "reachable attachment
//! vertices but no route between them" enclosure and the extreme case where an
//! obstacle field has swallowed every one of the target's own attachment
//! midpoints (also an enclosure — the node is buried).
//!
//! The enclosure test is deliberately *symmetric* in source and target: the
//! fallback fires whenever [`route_connector`] returned `None`, the two ids are
//! distinct, and *both* endpoints carry a footprint — it does not privilege the
//! target side, even though spec.md phrases the exception as a "fully enclosed
//! target". The exception is titled "unroutable connector", not "unroutable
//! target", and an enclosed *source* is exactly as unroutable as an enclosed
//! target (the mutual source-and-target obstruction case equally so). The
//! fallback's whole purpose is "never leave a connector undrawn", so it must
//! rescue either direction identically rather than only the target side;
//! widening the literal wording this way is more correct, not a deviation.
//!
//! The fallback itself is "the shortest orthogonal path with overlap allowed":
//! from the two nodes' boundary attachment midpoints (top/bottom/left/right
//! middles of each obstacle rectangle) this picks the pair minimising Manhattan
//! distance — which for two separated rectangles is their facing sides, the same
//! boundary-midpoint attachment convention every routed connector uses — and
//! joins them with the shortest orthogonal polyline: a single straight segment
//! when the pair is axis-aligned, otherwise one right-angle bend (an L). It is
//! *not* run through the visibility-graph A* search (by construction no
//! obstacle-avoiding route exists), so it is permitted to cross obstacle
//! interiors — the "overlap allowed" escape hatch — and is flagged
//! [`RoutedConnector::Fallback`] so nothing downstream mistakes it for a clean
//! route.
//!
//! ## Sub-feature 1 — parallel-run nudging / separation
//!
//! [`nudge_parallel_runs`] takes the whole set of a diagram's routed connectors
//! and separates their parallel *interior* runs so that, after it returns, **no
//! two interior (corridor) segments belonging to different connectors are
//! collinear and overlapping** (same orientation, same fixed coordinate, and
//! overlapping extent along the run axis). Two such runs drawn on top of each
//! other read as one line; nudging offsets them onto distinct parallel tracks a
//! small perpendicular distance apart, the standard libavoid separation step.
//! The "interior" qualifier is load-bearing, not incidental: a path's first and
//! last segments carry attachment endpoints spec.md forbids moving, so two
//! straight-line or single-bend connectors whose only (boundary) segments are
//! collinear-overlapping are deliberately *not* separated by this pass. The
//! "Right angles, connectivity, and fixed endpoints" subsection below explains
//! why that is a scope boundary rather than a gap.
//!
//! ### How the invariant is guaranteed — coordinate separation
//!
//! Every connector segment lies on a fixed coordinate (a horizontal run at some
//! `y`, a vertical run at some `x`). The engine groups the diagram's segments by
//! `(orientation, fixed coordinate)` — only segments already sharing a line can
//! ever be collinear — and, within a group, forms clusters of segments from
//! *different* connectors whose extents come within one coordinate-grid step of
//! each other. Each distinct connector in a cluster is assigned its own integer
//! *channel*; channel `r` shifts that connector's segments by `r * STEP`
//! perpendicular to the run. Because every distinct connector in a cluster lands
//! on a *distinct* final coordinate, two different connectors that shared a line
//! can never be collinear afterwards — collinearity already fails, so their
//! extents no longer matter. Segments from connectors *not* in any cluster are
//! left on their original coordinate. `STEP` is chosen strictly smaller than half
//! the minimum gap between distinct coordinates in the scene, so a shifted
//! segment can never reach a *different* original line's coordinate (bands around
//! distinct lines stay disjoint) and two connectors that were left un-nudged
//! because their extents were more than a grid step apart cannot be brought into
//! overlap by the small extent changes nudging induces on their perpendicular
//! neighbours. This is the coordinate-separation argument the tests witness on a
//! hand-built scene and fuzz as a property.
//!
//! ### Right angles, connectivity, and fixed endpoints are preserved by
//! ### reconstruction, not stubs
//!
//! Only *interior* segments (neither the first nor the last segment of their
//! path) are relocated; a path's first and last segments carry its attachment
//! endpoints, which spec.md forbids moving. Shifting an interior segment
//! perpendicular moves the two junction points it shares with its neighbours;
//! since a right-angle path's consecutive segments alternate orientation (after
//! collinear-point simplification), each neighbour is perpendicular and simply
//! lengthens or shortens to follow the junction — it never tilts. The path is
//! therefore rebuilt point-by-point from its segments' (possibly shifted) fixed
//! coordinates: each interior junction is the meeting of one horizontal and one
//! vertical segment, so it takes its `y` from the horizontal one and its `x` from
//! the vertical one, and the two path endpoints are pinned to their originals.
//! This keeps every segment axis-aligned and the path connected without inserting
//! any new stub geometry, and — because endpoints are pinned and only interior
//! coordinates move — never disturbs an attachment point. A path with fewer than
//! three segments (a straight run or a single L) has no interior segment and is
//! never nudged; parallel runs in real diagrams are interior corridor segments of
//! longer connectors, which is where separation matters. Two different
//! connectors' *boundary* attachment segments overlapping is out of this pass's
//! scope (relocating one would move an endpoint); it does not arise for the
//! interior corridor runs nudging exists to separate.
//!
//! ### Obstacle avoidance is preserved, best-effort, by the shift direction
//!
//! A [`RoutedConnector::Routed`] segment hugging an obstacle boundary must not be
//! nudged *into* that obstacle. Each cluster picks the one perpendicular
//! direction (sign) that drives the *fewer* of its shifted segments into an
//! obstacle interior (ties preferring the positive direction). This is a
//! best-effort minimisation, not a zero-intrusion guarantee. When one
//! obstacle-free direction exists it is chosen and every shifted segment clears;
//! but a cluster of three or more connectors flanked by obstacles within reach on
//! *both* perpendicular sides cannot clear in either direction — the ranks that
//! shift by `step` and `2*step` fan out the same way whichever sign is picked, so
//! some shifted segment may still enter an obstacle. In that case the heuristic
//! picks the sign yielding the smaller *total* intrusion count across the
//! cluster; it does not promise zero (guaranteeing zero would require rerouting
//! with new bends, beyond this nudging pass's scope). Obstacle rectangles are
//! supplied by the caller (empty when there are none, e.g. when nudging abstract
//! paths); a [`RoutedConnector::Fallback`] segment already overlaps obstacles by
//! design, so this only protects clean routes.
//!
//! ### Composition of the two sub-features
//!
//! Nudging operates on the connector *set* irrespective of each connector's
//! [`RoutedConnector`] flag: separation is purely about two connectors' runs
//! sharing a line, which has nothing to do with whether either was
//! obstacle-avoided or a fallback, so a fallback run is nudged apart from a routed
//! run just as two routed runs are. The flag rides through nudging unchanged
//! (nudging edits geometry, not the routed-versus-fallback classification), so a
//! connector that fell back stays flagged after separation. A caller therefore
//! routes every connector with [`route_connector_or_fallback`], then hands the
//! whole set to [`nudge_parallel_runs`].
//!
//! ## Determinism
//!
//! Groups, clusters, and channels are built in connector-index and coordinate
//! order (coordinates compared with [`f64::total_cmp`]); the fallback's
//! attachment pair is chosen by a deterministic minimum with a stable tie-break.
//! A given connector set and obstacle set therefore always nudge to the same
//! geometry, keeping the determinism discipline the rest of the layout module
//! holds.

use super::super::model::EntityId;
use super::metrics::{ConnectorPath, Point};
use super::routing::route_connector;
use super::visibility::{Orientation, Rect, VisibilityGraph};

/// The outcome of routing one connector over a schema diagram: either the A*
/// engine found an obstacle-avoiding right-angle route, or the target was
/// enclosed and the connector fell back to the shortest orthogonal path with
/// overlap allowed (spec.md's unroutable-connector exception). The
/// [`RoutedConnector::Fallback`] variant is the flag the "flagged in metrics"
/// requirement needs (module docs); both variants carry a [`ConnectorPath`].
#[derive(Debug, Clone, PartialEq)]
pub enum RoutedConnector {
    /// An obstacle-avoiding route the A* search found (the normal case).
    Routed(ConnectorPath),
    /// A shortest-orthogonal-path-with-overlap fallback for a fully enclosed
    /// target (spec.md's exception).
    Fallback(ConnectorPath),
}

impl RoutedConnector {
    /// This connector's polyline geometry, whichever way it was produced.
    pub fn path(&self) -> &ConnectorPath {
        match self {
            RoutedConnector::Routed(path) | RoutedConnector::Fallback(path) => path,
        }
    }

    /// `true` when this connector fell back to an overlap-allowed path because
    /// its target was enclosed — the flag downstream metrics count.
    pub fn is_fallback(&self) -> bool {
        matches!(self, RoutedConnector::Fallback(_))
    }

    /// Consumes the connector, returning just its [`ConnectorPath`].
    pub fn into_path(self) -> ConnectorPath {
        match self {
            RoutedConnector::Routed(path) | RoutedConnector::Fallback(path) => path,
        }
    }

    /// Replaces this connector's path in place, preserving its routed/fallback
    /// classification — the mutation nudging applies without disturbing the flag.
    fn set_path(&mut self, path: ConnectorPath) {
        match self {
            RoutedConnector::Routed(existing) | RoutedConnector::Fallback(existing) => {
                *existing = path;
            }
        }
    }
}

/// Routes a connector from `source` to `target`, falling back to the shortest
/// orthogonal path with overlap allowed when — and only when — the target is
/// enclosed (module docs, sub-feature 2). Returns [`RoutedConnector::Routed`]
/// for a normal obstacle-avoided route, [`RoutedConnector::Fallback`] for the
/// enclosed case, and `None` for the genuinely degenerate cases (same node, or a
/// node with no registered footprint) where drawing any line would be wrong.
pub fn route_connector_or_fallback(
    graph: &VisibilityGraph,
    source: &EntityId,
    target: &EntityId,
) -> Option<RoutedConnector> {
    if let Some(path) = route_connector(graph, source, target) {
        return Some(RoutedConnector::Routed(path));
    }
    // The router found no route. Fall back only for the enclosed case (module
    // docs, sub-feature 2): distinct ids that both carry a registered footprint.
    // Same-node fails the distinctness check; a footprintless node fails the
    // obstacle check; neither is enclosed, so neither draws a line.
    match (graph.obstacle(source), graph.obstacle(target)) {
        (Some(source_rect), Some(target_rect)) if source != target => Some(
            RoutedConnector::Fallback(fallback_path(source_rect, target_rect)),
        ),
        _ => None,
    }
}

/// The shortest orthogonal path with overlap allowed between two node
/// rectangles (module docs, sub-feature 2): the pair of boundary attachment
/// midpoints minimising Manhattan distance, joined by a straight segment when
/// axis-aligned or one right-angle bend otherwise. Obstacle interiors are not
/// avoided — that is the "overlap allowed" escape hatch for an enclosed target.
fn fallback_path(source: &Rect, target: &Rect) -> ConnectorPath {
    let source_midpoints = boundary_midpoints(source);
    let target_midpoints = boundary_midpoints(target);

    // The min-Manhattan attachment pair, tie-broken toward the lower-indexed
    // candidate for determinism.
    let mut best: Option<(f64, Point, Point)> = None;
    for &start in &source_midpoints {
        for &goal in &target_midpoints {
            let distance = (start.x - goal.x).abs() + (start.y - goal.y).abs();
            if best
                .as_ref()
                .is_none_or(|&(current, _, _)| distance < current)
            {
                best = Some((distance, start, goal));
            }
        }
    }

    let (_, start, goal) = best.expect("both rectangles have four boundary midpoints");
    let points = if start.x == goal.x || start.y == goal.y {
        // Already axis-aligned: a single straight segment.
        vec![start, goal]
    } else {
        // One right-angle bend: run horizontally, then vertically.
        vec![start, Point::new(goal.x, start.y), goal]
    };
    ConnectorPath::new(points)
}

/// A rectangle's four boundary attachment midpoints — top, bottom, left, right —
/// the same per-side attachment convention routed connectors use.
fn boundary_midpoints(rect: &Rect) -> [Point; 4] {
    let center = rect.center();
    [
        Point::new(center.x, rect.y_min()),
        Point::new(center.x, rect.y_max()),
        Point::new(rect.x_min(), center.y),
        Point::new(rect.x_max(), center.y),
    ]
}

/// Separates parallel runs so that, after it returns, no two *interior* segments
/// belonging to different connectors are collinear and overlapping (module docs,
/// sub-feature 1). Boundary (first/last) segments carry attachment endpoints and
/// are never relocated, so two straight or single-bend connectors sharing only a
/// boundary line are out of scope. `obstacles` are the diagram's node rectangles
/// a [`RoutedConnector::Routed`] segment must not be nudged into (empty when
/// there are none). Connectors with no parallel-run conflict are left untouched.
pub fn nudge_parallel_runs(connectors: &mut [RoutedConnector], obstacles: &[Rect]) {
    // Work over simplified point lists so consecutive segments strictly
    // alternate orientation (interior segments are then well defined).
    let paths: Vec<Vec<Point>> = connectors
        .iter()
        .map(|connector| simplify(connector.path().points().to_vec()))
        .collect();

    let Some(min_gap) = min_coordinate_gap(&paths) else {
        return;
    };

    // Every interior segment across the whole set — the only segments nudging
    // relocates (module docs). A segment is `(connector, segment index)`.
    let interior: Vec<InteriorSegment> = collect_interior_segments(&paths);
    if interior.is_empty() {
        return;
    }

    // Cluster interior segments that share a line and come within one grid step
    // of a *different* connector's segment on it. Only such clusters need
    // separating; anything else keeps its coordinate.
    let clusters = build_clusters(&interior, min_gap);
    let active: Vec<&Vec<usize>> = clusters
        .iter()
        .filter(|members| distinct_connectors(&interior, members) >= 2)
        .collect();
    if active.is_empty() {
        return;
    }

    // A perpendicular step small enough that a shifted segment never reaches a
    // different original line and never bridges the gap that kept two un-nudged
    // segments apart (module docs). `channels` is the widest cluster's distinct
    // connector count, so the largest offset stays strictly below half `min_gap`.
    let channels = active
        .iter()
        .map(|members| distinct_connectors(&interior, members))
        .max()
        .unwrap_or(0);
    let step = min_gap / (2.0 * (channels as f64 + 1.0));

    // Per-connector, per-segment perpendicular offset (0 unless the segment is
    // an interior member of an active cluster).
    let mut offsets: Vec<Vec<f64>> = paths
        .iter()
        .map(|points| vec![0.0; points.len().saturating_sub(1)])
        .collect();
    let mut touched = vec![false; paths.len()];

    for members in active {
        assign_cluster_offsets(
            &interior,
            members,
            step,
            obstacles,
            &mut offsets,
            &mut touched,
        );
    }

    // Rebuild only the connectors that actually moved, so conflict-free geometry
    // is left byte-for-byte untouched (module docs).
    for (index, connector) in connectors.iter_mut().enumerate() {
        if touched[index] {
            let rebuilt = rebuild_path(&paths[index], &offsets[index]);
            connector.set_path(ConnectorPath::new(simplify(rebuilt)));
        }
    }
}

/// One interior segment of one connector, reduced to what clustering and
/// offsetting need: which connector and segment it is, its orientation, its
/// fixed coordinate, and its extent along the run axis.
struct InteriorSegment {
    connector: usize,
    segment: usize,
    orientation: Orientation,
    coord: f64,
    lo: f64,
    hi: f64,
}

/// Every interior segment (neither the first nor the last segment of its path)
/// across all `paths`. Boundary segments carry attachment endpoints and are
/// never relocated (module docs), so they are excluded here.
fn collect_interior_segments(paths: &[Vec<Point>]) -> Vec<InteriorSegment> {
    let mut out = Vec::new();
    for (connector, points) in paths.iter().enumerate() {
        if points.len() < 4 {
            continue; // Fewer than three segments: no interior segment.
        }
        let last_segment = points.len() - 2;
        for segment in 1..last_segment {
            let (a, b) = (points[segment], points[segment + 1]);
            if let Some(interior) = interior_segment(connector, segment, a, b) {
                out.push(interior);
            }
        }
    }
    out
}

/// The interior-segment record for the axis-aligned segment `a`-`b`, or `None`
/// for a degenerate pair (which simplification should already have removed).
fn interior_segment(
    connector: usize,
    segment: usize,
    a: Point,
    b: Point,
) -> Option<InteriorSegment> {
    if a.y == b.y && a.x != b.x {
        Some(InteriorSegment {
            connector,
            segment,
            orientation: Orientation::Horizontal,
            coord: a.y,
            lo: a.x.min(b.x),
            hi: a.x.max(b.x),
        })
    } else if a.x == b.x && a.y != b.y {
        Some(InteriorSegment {
            connector,
            segment,
            orientation: Orientation::Vertical,
            coord: a.x,
            lo: a.y.min(b.y),
            hi: a.y.max(b.y),
        })
    } else {
        None
    }
}

/// Groups interior segments into clusters by union-find: two segments join when
/// they belong to *different* connectors, share an orientation and fixed
/// coordinate, and their extents come within `min_gap` of each other. Returned
/// as a list of member-index lists into `interior`.
fn build_clusters(interior: &[InteriorSegment], min_gap: f64) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..interior.len()).collect();
    for i in 0..interior.len() {
        for j in (i + 1)..interior.len() {
            let (a, b) = (&interior[i], &interior[j]);
            if a.connector != b.connector
                && a.orientation == b.orientation
                && a.coord == b.coord
                && extents_within(a.lo, a.hi, b.lo, b.hi, min_gap)
            {
                union(&mut parent, i, j);
            }
        }
    }

    let mut clusters: Vec<Vec<usize>> = vec![Vec::new(); interior.len()];
    for i in 0..interior.len() {
        let root = find(&mut parent, i);
        clusters[root].push(i);
    }
    clusters.retain(|members| !members.is_empty());
    clusters
}

/// The number of distinct connectors among a cluster's member segments.
fn distinct_connectors(interior: &[InteriorSegment], members: &[usize]) -> usize {
    let mut connectors: Vec<usize> = members.iter().map(|&m| interior[m].connector).collect();
    connectors.sort_unstable();
    connectors.dedup();
    connectors.len()
}

/// Assigns each distinct connector in one active cluster a channel and writes
/// the resulting perpendicular offset onto every one of its member segments.
/// The channel-0 connector stays on the original line; the rest shift by
/// `rank * step` in the direction (module docs) that drives fewer segments into
/// obstacle interiors.
fn assign_cluster_offsets(
    interior: &[InteriorSegment],
    members: &[usize],
    step: f64,
    obstacles: &[Rect],
    offsets: &mut [Vec<f64>],
    touched: &mut [bool],
) {
    // Distinct connectors in cluster order → channel rank.
    let mut connectors: Vec<usize> = members.iter().map(|&m| interior[m].connector).collect();
    connectors.sort_unstable();
    connectors.dedup();

    let sign = cluster_sign(interior, members, &connectors, step, obstacles);

    for &m in members {
        let segment = &interior[m];
        let rank = connectors
            .iter()
            .position(|&c| c == segment.connector)
            .expect("a member's connector is in the cluster's connector list");
        let offset = sign * rank as f64 * step;
        offsets[segment.connector][segment.segment] = offset;
        if offset != 0.0 {
            touched[segment.connector] = true;
        }
    }
}

/// The perpendicular direction (+1 or -1) a cluster shifts in: whichever drives
/// fewer of its moved segments into an obstacle interior, ties preferring +1
/// (module docs, obstacle avoidance). Best-effort — it minimises the total
/// intrusion count but cannot reach zero when obstacles flank the cluster on both
/// perpendicular sides.
fn cluster_sign(
    interior: &[InteriorSegment],
    members: &[usize],
    connectors: &[usize],
    step: f64,
    obstacles: &[Rect],
) -> f64 {
    if obstacles.is_empty() {
        return 1.0;
    }
    let entries = |sign: f64| -> usize {
        let mut count = 0;
        for &m in members {
            let segment = &interior[m];
            let rank = connectors
                .iter()
                .position(|&c| c == segment.connector)
                .unwrap_or(0);
            if rank == 0 {
                continue; // Channel 0 does not move.
            }
            let coord = segment.coord + sign * rank as f64 * step;
            if obstacles.iter().any(|rect| {
                enters_interior(segment.orientation, coord, segment.lo, segment.hi, rect)
            }) {
                count += 1;
            }
        }
        count
    };
    if entries(-1.0) < entries(1.0) {
        -1.0
    } else {
        1.0
    }
}

/// `true` when the axis-aligned segment on `coord` over `[lo, hi]` enters
/// `rect`'s open interior.
fn enters_interior(orientation: Orientation, coord: f64, lo: f64, hi: f64, rect: &Rect) -> bool {
    match orientation {
        Orientation::Horizontal => {
            rect.y_min() < coord && coord < rect.y_max() && lo < rect.x_max() && hi > rect.x_min()
        }
        Orientation::Vertical => {
            rect.x_min() < coord && coord < rect.x_max() && lo < rect.y_max() && hi > rect.y_min()
        }
    }
}

/// Rebuilds a path's points from its segments' perpendicular offsets (module
/// docs): the two endpoints are pinned, and each interior junction takes its `y`
/// from its adjacent horizontal segment's shifted coordinate and its `x` from
/// its adjacent vertical segment's, keeping every segment axis-aligned without
/// inserting stub geometry.
fn rebuild_path(points: &[Point], segment_offsets: &[f64]) -> Vec<Point> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let mut result = Vec::with_capacity(n);
    result.push(points[0]);
    for i in 1..n - 1 {
        let before = i - 1;
        let after = i;
        let (x, y) = if points[before].y == points[i].y {
            // Segment `before` is horizontal (gives y); segment `after` vertical.
            let y = points[before].y + segment_offsets[before];
            let x = points[i].x + segment_offsets[after];
            (x, y)
        } else {
            // Segment `before` is vertical (gives x); segment `after` horizontal.
            let x = points[before].x + segment_offsets[before];
            let y = points[i].y + segment_offsets[after];
            (x, y)
        };
        result.push(Point::new(x, y));
    }
    result.push(points[n - 1]);
    result
}

/// Drops any interior point collinear with its two neighbours, so consecutive
/// segments strictly alternate orientation (the same normalisation the routing
/// engine applies to its own output).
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

/// The minimum positive gap between any two distinct coordinate values (across
/// both axes) appearing in `paths` — the grid scale nudging offsets stay below.
/// `None` when there is only one distinct value (no segment to nudge).
fn min_coordinate_gap(paths: &[Vec<Point>]) -> Option<f64> {
    let mut values: Vec<f64> = paths
        .iter()
        .flat_map(|points| points.iter().flat_map(|p| [p.x, p.y]))
        .collect();
    values.sort_by(f64::total_cmp);
    values.dedup();
    values
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|&gap| gap > 0.0)
        .reduce(f64::min)
}

/// Two extents on one line come within `min_gap` of each other — overlapping, or
/// separated by strictly less than `min_gap`. Beyond that distance the small
/// extent changes nudging induces cannot bring them into overlap (module docs).
fn extents_within(lo1: f64, hi1: f64, lo2: f64, hi2: f64, min_gap: f64) -> bool {
    lo2 - hi1 < min_gap && lo1 - hi2 < min_gap
}

/// Union-find find with path compression.
fn find(parent: &mut [usize], mut node: usize) -> usize {
    while parent[node] != node {
        parent[node] = parent[parent[node]];
        node = parent[node];
    }
    node
}

/// Union-find union of the two nodes' roots.
fn union(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        parent[ra] = rb;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{NodeSize, Placement, Position, build_visibility_graph};
    use crate::model::EntityId;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    /// A connector path from `(x, y)` pairs.
    fn path(points: &[(f64, f64)]) -> ConnectorPath {
        ConnectorPath::new(points.iter().map(|&(x, y)| Point::new(x, y)).collect())
    }

    /// A [`RoutedConnector::Routed`] wrapping a path from `(x, y)` pairs.
    fn routed(points: &[(f64, f64)]) -> RoutedConnector {
        RoutedConnector::Routed(path(points))
    }

    /// The `(x, y)` pairs of a connector's path.
    fn pts(connector: &RoutedConnector) -> Vec<(f64, f64)> {
        connector
            .path()
            .points()
            .iter()
            .map(|p| (p.x, p.y))
            .collect()
    }

    /// One axis-aligned segment reduced to `(orientation, fixed coord, lo, hi)`
    /// along its run axis — the shape the collinear-overlap check compares.
    fn segments(connector: &RoutedConnector) -> Vec<(Orientation, f64, f64, f64)> {
        let points = connector.path().points();
        let mut out = Vec::new();
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.y == b.y && a.x != b.x {
                out.push((Orientation::Horizontal, a.y, a.x.min(b.x), a.x.max(b.x)));
            } else if a.x == b.x && a.y != b.y {
                out.push((Orientation::Vertical, a.x, a.y.min(b.y), a.y.max(b.y)));
            }
        }
        out
    }

    /// Two extents `[lo1, hi1]` and `[lo2, hi2]` overlap in a segment of
    /// positive length (a shared endpoint alone does not count).
    fn extents_overlap(lo1: f64, hi1: f64, lo2: f64, hi2: f64) -> bool {
        lo1.max(lo2) < hi1.min(hi2)
    }

    /// `true` when some segment of one connector is collinear (same orientation
    /// and fixed coordinate) and overlapping with a segment of a *different*
    /// connector — the parallel-run overlap nudging must eliminate.
    fn cross_connector_overlap_exists(connectors: &[RoutedConnector]) -> bool {
        let all: Vec<Vec<(Orientation, f64, f64, f64)>> = connectors.iter().map(segments).collect();
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                for &(oa, ca, loa, hia) in &all[i] {
                    for &(ob, cb, lob, hib) in &all[j] {
                        if oa == ob && ca == cb && extents_overlap(loa, hia, lob, hib) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Asserts every segment of every connector is horizontal or vertical.
    fn assert_all_axis_aligned(connectors: &[RoutedConnector]) {
        for connector in connectors {
            let points = connector.path().points();
            for pair in points.windows(2) {
                assert!(
                    pair[0].x == pair[1].x || pair[0].y == pair[1].y,
                    "segment {:?}-{:?} is neither horizontal nor vertical",
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    /// Asserts each connector's first and last points are unchanged from before.
    fn assert_endpoints_preserved(before: &[RoutedConnector], after: &[RoutedConnector]) {
        assert_eq!(before.len(), after.len());
        for (b, a) in before.iter().zip(after) {
            let bp = pts(b);
            let ap = pts(a);
            assert_eq!(bp.first(), ap.first(), "start point moved");
            assert_eq!(bp.last(), ap.last(), "end point moved");
        }
    }

    /// `true` when the axis-aligned segment on `coord` over `[lo, hi]` enters
    /// `rect`'s open interior (the obstacle-crossing check).
    fn seg_enters(orientation: Orientation, coord: f64, lo: f64, hi: f64, rect: &Rect) -> bool {
        match orientation {
            Orientation::Horizontal => {
                rect.y_min() < coord
                    && coord < rect.y_max()
                    && lo < rect.x_max()
                    && hi > rect.x_min()
            }
            Orientation::Vertical => {
                rect.x_min() < coord
                    && coord < rect.x_max()
                    && lo < rect.y_max()
                    && hi > rect.y_min()
            }
        }
    }

    /// Asserts no segment of any connector enters any obstacle interior.
    fn assert_avoids_obstacles(connectors: &[RoutedConnector], obstacles: &[Rect]) {
        for connector in connectors {
            for (orientation, coord, lo, hi) in segments(connector) {
                for rect in obstacles {
                    assert!(
                        !seg_enters(orientation, coord, lo, hi, rect),
                        "segment ({orientation:?}, {coord}, [{lo}, {hi}]) enters {rect:?}"
                    );
                }
            }
        }
    }

    /// One node fixture for the fallback graph builder: id, centre, footprint.
    struct Node {
        id: &'static str,
        center: (f64, f64),
        size: (f64, f64),
    }

    fn node(id: &'static str, center: (f64, f64), size: (f64, f64)) -> Node {
        Node { id, center, size }
    }

    /// A visibility graph from `(id, centre, size)` fixtures via the real public
    /// entry point — the same path production uses.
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

    // --- nudging: parallel-run separation ---------------------------------

    #[test]
    fn two_overlapping_horizontal_runs_are_separated() {
        // A and B each have an interior horizontal run at y = 100 whose x-ranges
        // overlap over [50, 300]; their vertical legs sit at distinct x. Before
        // nudging the two runs are collinear-overlapping; after, they must sit on
        // distinct parallel tracks with the overlap gone, endpoints unmoved.
        let mut connectors = vec![
            routed(&[(0.0, 0.0), (0.0, 100.0), (300.0, 100.0), (300.0, 0.0)]),
            routed(&[(50.0, 0.0), (50.0, 100.0), (350.0, 100.0), (350.0, 0.0)]),
        ];
        let before = connectors.clone();
        assert!(
            cross_connector_overlap_exists(&connectors),
            "the two runs must overlap before nudging"
        );

        nudge_parallel_runs(&mut connectors, &[]);

        assert!(
            !cross_connector_overlap_exists(&connectors),
            "no two different connectors' segments may remain collinear-overlapping"
        );
        assert_all_axis_aligned(&connectors);
        assert_endpoints_preserved(&before, &connectors);
    }

    #[test]
    fn two_overlapping_vertical_runs_are_separated() {
        // The vertical analogue: A and B each have an interior vertical run at
        // x = 100 overlapping over y = [50, 250]; their horizontal legs sit at
        // distinct y. Nudging must move them onto distinct x tracks.
        let mut connectors = vec![
            routed(&[(0.0, 0.0), (100.0, 0.0), (100.0, 300.0), (0.0, 300.0)]),
            routed(&[(0.0, 50.0), (100.0, 50.0), (100.0, 250.0), (0.0, 250.0)]),
        ];
        let before = connectors.clone();
        assert!(cross_connector_overlap_exists(&connectors));

        nudge_parallel_runs(&mut connectors, &[]);

        assert!(!cross_connector_overlap_exists(&connectors));
        assert_all_axis_aligned(&connectors);
        assert_endpoints_preserved(&before, &connectors);
    }

    #[test]
    fn connectors_without_conflict_are_left_untouched() {
        // Two connectors whose runs sit on clearly different lines (y = 100 vs
        // y = 400): no parallel-run conflict, so nudging must not perturb them.
        let mut connectors = vec![
            routed(&[(0.0, 0.0), (0.0, 100.0), (300.0, 100.0), (300.0, 0.0)]),
            routed(&[(0.0, 300.0), (0.0, 400.0), (300.0, 400.0), (300.0, 300.0)]),
        ];
        let before = connectors.clone();

        nudge_parallel_runs(&mut connectors, &[]);

        assert_eq!(
            connectors, before,
            "conflict-free connectors must be left exactly as they were"
        );
    }

    #[test]
    fn three_overlapping_runs_all_end_on_distinct_tracks() {
        // Three interior horizontal runs on y = 100 all overlapping over
        // [60, 240]; all three must be separated onto distinct coordinates.
        let mut connectors = vec![
            routed(&[(0.0, 0.0), (0.0, 100.0), (240.0, 100.0), (240.0, 0.0)]),
            routed(&[(20.0, 0.0), (20.0, 100.0), (260.0, 100.0), (260.0, 0.0)]),
            routed(&[(60.0, 0.0), (60.0, 100.0), (280.0, 100.0), (280.0, 0.0)]),
        ];
        assert!(cross_connector_overlap_exists(&connectors));

        nudge_parallel_runs(&mut connectors, &[]);

        assert!(!cross_connector_overlap_exists(&connectors));
        assert_all_axis_aligned(&connectors);
    }

    #[test]
    fn two_bridges_at_the_same_height_one_grid_unit_apart_are_separated() {
        // The `arbitrary_bridges` property's tightest scene, pinned as a
        // deterministic regression: two connectors both running at y = 40, with
        // legs one unit apart (x = 0/100 and x = 1/101) so the minimum
        // coordinate gap is a single unit and the perpendicular step is
        // sub-unit. The overlap must still be resolved with endpoints preserved.
        let mut connectors = vec![
            routed(&[(0.0, 0.0), (0.0, 40.0), (100.0, 40.0), (100.0, 0.0)]),
            routed(&[(1.0, 0.0), (1.0, 40.0), (101.0, 40.0), (101.0, 0.0)]),
        ];
        let before = connectors.clone();
        assert!(cross_connector_overlap_exists(&connectors));

        nudge_parallel_runs(&mut connectors, &[]);

        assert!(!cross_connector_overlap_exists(&connectors));
        assert_all_axis_aligned(&connectors);
        assert_endpoints_preserved(&before, &connectors);
    }

    #[test]
    fn nudging_does_not_introduce_a_new_obstacle_crossing() {
        // Two overlapping interior runs at y = 100; an obstacle sits directly
        // above (interior y in (100, 120)) so nudging upward would drive a run
        // into it. The engine must pick the downward direction and leave every
        // segment clear of the obstacle while still resolving the overlap.
        let mut connectors = vec![
            routed(&[(0.0, 0.0), (0.0, 100.0), (300.0, 100.0), (300.0, 0.0)]),
            routed(&[(50.0, 0.0), (50.0, 100.0), (350.0, 100.0), (350.0, 0.0)]),
        ];
        // Rect x[0,400] y[100,120] via centre (200,110), size (400,20).
        let obstacle = Rect::from_center(Position::new(200.0, 110.0), 400.0, 20.0);
        assert!((obstacle.y_min(), obstacle.y_max()) == (100.0, 120.0));
        let obstacles = [obstacle];

        assert!(cross_connector_overlap_exists(&connectors));
        assert_avoids_obstacles(&connectors, &obstacles);

        nudge_parallel_runs(&mut connectors, &obstacles);

        assert!(!cross_connector_overlap_exists(&connectors));
        assert_avoids_obstacles(&connectors, &obstacles);
        assert_all_axis_aligned(&connectors);
    }

    #[test]
    fn a_single_straight_or_l_connector_is_never_nudged() {
        // Neither a single straight segment nor a lone L has an interior segment,
        // so even sharing a line they are left untouched (out of nudging scope).
        let mut connectors = vec![
            routed(&[(0.0, 100.0), (300.0, 100.0)]),
            routed(&[(0.0, 100.0), (200.0, 100.0), (200.0, 300.0)]),
        ];
        let before = connectors.clone();

        nudge_parallel_runs(&mut connectors, &[]);

        assert_eq!(connectors, before);
    }

    #[test]
    fn nudging_separates_a_fallback_run_from_a_routed_run() {
        // Composition: a Fallback connector and a Routed connector whose interior
        // runs overlap must be separated all the same — nudging is flag-agnostic
        // — and each keeps its own classification through the pass.
        let mut connectors = vec![
            RoutedConnector::Routed(path(&[
                (0.0, 0.0),
                (0.0, 100.0),
                (300.0, 100.0),
                (300.0, 0.0),
            ])),
            RoutedConnector::Fallback(path(&[
                (50.0, 0.0),
                (50.0, 100.0),
                (350.0, 100.0),
                (350.0, 0.0),
            ])),
        ];
        assert!(cross_connector_overlap_exists(&connectors));

        nudge_parallel_runs(&mut connectors, &[]);

        assert!(!cross_connector_overlap_exists(&connectors));
        assert!(!connectors[0].is_fallback(), "the routed one stays routed");
        assert!(
            connectors[1].is_fallback(),
            "the fallback one stays flagged"
        );
    }

    #[test]
    fn nudging_is_deterministic_for_a_fixed_connector_and_obstacle_set() {
        // The determinism claim (module docs, "Determinism"): a given connector
        // set and obstacle set always nudge to the same geometry. Two
        // independent passes over the identical scene must therefore produce
        // byte-for-byte identical connectors — geometry and routed/fallback
        // classification alike — the same witness discipline task 7's
        // insertion-order test holds for the visibility graph.
        let scene = || {
            vec![
                routed(&[(0.0, 0.0), (0.0, 100.0), (300.0, 100.0), (300.0, 0.0)]),
                routed(&[(20.0, 0.0), (20.0, 100.0), (320.0, 100.0), (320.0, 0.0)]),
                routed(&[(40.0, 0.0), (40.0, 100.0), (340.0, 100.0), (340.0, 0.0)]),
            ]
        };
        // An obstacle above the shared run so the sign choice is exercised too.
        let obstacles = [Rect::from_center(Position::new(200.0, 110.0), 400.0, 20.0)];

        let mut first = scene();
        let mut second = scene();
        nudge_parallel_runs(&mut first, &obstacles);
        nudge_parallel_runs(&mut second, &obstacles);

        assert_eq!(
            first, second,
            "the same connector and obstacle set must nudge to identical geometry"
        );
    }

    #[test]
    fn a_double_flanked_cluster_minimises_but_may_not_zero_obstacle_intrusions() {
        // The honest, best-effort contract of `cluster_sign` (module docs,
        // obstacle avoidance): three connectors share an interior run at y = 100
        // and are flanked by an obstacle within reach on BOTH perpendicular
        // sides, so no shift direction can clear every moved segment. The step is
        // min_gap / (2 * (channels + 1)) = 20 / 8 = 2.5, so the rank-1 and rank-2
        // connectors land at y = 100 +- 2.5 and y = 100 +- 5. Shifting up puts
        // two segments inside the above obstacle (interior y in (101, 106));
        // shifting down puts one segment inside the below obstacle (interior y in
        // (94, 96)). The heuristic must pick the down direction (one intrusion,
        // fewer than two) and thus leave exactly one residual intrusion — proving
        // it minimises the total count without guaranteeing zero.
        let mut connectors = vec![
            routed(&[(0.0, 0.0), (0.0, 100.0), (300.0, 100.0), (300.0, 0.0)]),
            routed(&[(20.0, 0.0), (20.0, 100.0), (320.0, 100.0), (320.0, 0.0)]),
            routed(&[(40.0, 0.0), (40.0, 100.0), (340.0, 100.0), (340.0, 0.0)]),
        ];
        // Obstacles sit in the middle (x interior (150, 250)) where no vertical
        // leg runs, so only the horizontal runs can enter them.
        let above = Rect::from_center(Position::new(200.0, 103.5), 100.0, 5.0);
        let below = Rect::from_center(Position::new(200.0, 95.0), 100.0, 2.0);
        assert!((above.y_min(), above.y_max()) == (101.0, 106.0));
        assert!((below.y_min(), below.y_max()) == (94.0, 96.0));
        let obstacles = [above, below];

        let count_intrusions = |connectors: &[RoutedConnector]| -> usize {
            let mut total = 0;
            for connector in connectors {
                for (orientation, coord, lo, hi) in segments(connector) {
                    for rect in &obstacles {
                        if seg_enters(orientation, coord, lo, hi, rect) {
                            total += 1;
                        }
                    }
                }
            }
            total
        };

        assert!(
            cross_connector_overlap_exists(&connectors),
            "the three runs must overlap before nudging"
        );
        assert_eq!(
            count_intrusions(&connectors),
            0,
            "the shared run at y = 100 is clear of both obstacles before nudging"
        );

        nudge_parallel_runs(&mut connectors, &obstacles);

        assert!(
            !cross_connector_overlap_exists(&connectors),
            "the parallel-run overlap must still be resolved"
        );
        assert_all_axis_aligned(&connectors);
        assert_eq!(
            count_intrusions(&connectors),
            1,
            "the heuristic picks the fewer-intrusion sign (1, not 2) yet cannot \
             reach zero when obstacles flank both sides"
        );
    }

    // --- unroutable-connector fallback ------------------------------------

    #[test]
    fn an_enclosed_target_falls_back_to_an_orthogonal_overlap_path() {
        // `t` sits in a cavity fully ringed by four walls (inner boundary at
        // +-40, outer at +-60, overlapping at the corners), so no lattice route
        // leaves the cavity; `s` is far outside. route_connector must genuinely
        // return None first, then the fallback must supply SOME right-angle path.
        let graph = graph_of(&[
            node("t", (0.0, 0.0), (40.0, 40.0)),
            node("wall_left", (-50.0, 0.0), (20.0, 120.0)),
            node("wall_right", (50.0, 0.0), (20.0, 120.0)),
            node("wall_top", (0.0, -50.0), (120.0, 20.0)),
            node("wall_bottom", (0.0, 50.0), (120.0, 20.0)),
            node("s", (300.0, 0.0), (40.0, 40.0)),
        ]);

        assert!(
            route_connector(&graph, &id("s"), &id("t")).is_none(),
            "the enclosed target must be genuinely unroutable via A*"
        );

        let connector = route_connector_or_fallback(&graph, &id("s"), &id("t"))
            .expect("the enclosed case must produce a fallback, not None");
        assert!(
            connector.is_fallback(),
            "the enclosed route must be flagged"
        );

        let points = connector.path().points();
        assert!(points.len() >= 2, "a fallback path has at least two points");
        for pair in points.windows(2) {
            assert!(
                pair[0].x == pair[1].x || pair[0].y == pair[1].y,
                "the fallback path must be right-angle"
            );
        }
        assert!(
            connector.path().bend_count() <= 1,
            "the shortest orthogonal path is a straight line or a single L"
        );
    }

    #[test]
    fn an_enclosed_source_falls_back_to_an_orthogonal_overlap_path() {
        // The mirror of the enclosed-target case: here the *source* `s` sits in a
        // cavity fully ringed by four walls, and the target `t` is far outside.
        // The fallback is symmetric in source/target (module docs, sub-feature
        // 2), so an enclosed source is just as unroutable and must still produce
        // a flagged Fallback — never a silent None and never a panic.
        let graph = graph_of(&[
            node("s", (0.0, 0.0), (40.0, 40.0)),
            node("wall_left", (-50.0, 0.0), (20.0, 120.0)),
            node("wall_right", (50.0, 0.0), (20.0, 120.0)),
            node("wall_top", (0.0, -50.0), (120.0, 20.0)),
            node("wall_bottom", (0.0, 50.0), (120.0, 20.0)),
            node("t", (300.0, 0.0), (40.0, 40.0)),
        ]);

        assert!(
            route_connector(&graph, &id("s"), &id("t")).is_none(),
            "the enclosed source must be genuinely unroutable via A*"
        );

        let connector = route_connector_or_fallback(&graph, &id("s"), &id("t"))
            .expect("an enclosed source must produce a fallback, not None");
        assert!(
            connector.is_fallback(),
            "the enclosed-source route must be flagged"
        );

        let points = connector.path().points();
        assert!(points.len() >= 2, "a fallback path has at least two points");
        for pair in points.windows(2) {
            assert!(
                pair[0].x == pair[1].x || pair[0].y == pair[1].y,
                "the fallback path must be right-angle"
            );
        }
        assert!(
            connector.path().bend_count() <= 1,
            "the shortest orthogonal path is a straight line or a single L"
        );
    }

    #[test]
    fn a_real_fallback_is_boundary_only_and_left_unnudged_beside_routed_runs() {
        // The TRUE composition behavior a synthetic 4-point fallback fixture
        // cannot show: a fallback the real function produces is always
        // boundary-only (a straight line or single L — fewer than three
        // segments), so it has no interior segment and nudging can never move it,
        // by the same mechanism that leaves any straight/L connector untouched.
        let graph = graph_of(&[
            node("t", (0.0, 0.0), (40.0, 40.0)),
            node("wall_left", (-50.0, 0.0), (20.0, 120.0)),
            node("wall_right", (50.0, 0.0), (20.0, 120.0)),
            node("wall_top", (0.0, -50.0), (120.0, 20.0)),
            node("wall_bottom", (0.0, 50.0), (120.0, 20.0)),
            node("s", (300.0, 0.0), (40.0, 40.0)),
        ]);
        let fallback = route_connector_or_fallback(&graph, &id("s"), &id("t"))
            .expect("the enclosed case must produce a fallback");
        assert!(fallback.is_fallback(), "the enclosed route must be flagged");

        // (b) The real fallback is boundary-only: fewer than three segments, so
        // no interior segment exists for nudging to relocate (Fix 1's finding).
        assert!(
            fallback.path().bend_count() <= 1,
            "a real fallback is a straight line or a single L"
        );
        assert!(
            fallback.path().points().len() < 4,
            "a real fallback has fewer than three segments — no interior segment"
        );
        // This enclosed scene yields a straight horizontal fallback on y = 0,
        // which two routed runs can be laid over to force the composition.
        let fallback_points = pts(&fallback);
        assert_eq!(
            fallback_points.len(),
            2,
            "a straight fallback has two points"
        );
        assert!(
            fallback_points.iter().all(|&(_, y)| y == 0.0),
            "the fallback segment lies on y = 0"
        );

        // (c) Two routed connectors whose interior runs overlap each other (and
        // the fallback's line) on y = 0. Nudging separates the routed pair but
        // must leave the boundary-only fallback exactly where it is. Slice order
        // fixes indices: 0, 1 routed; 2 the fallback.
        let mut connectors = vec![
            routed(&[(60.0, -100.0), (60.0, 0.0), (240.0, 0.0), (240.0, -100.0)]),
            routed(&[(80.0, -100.0), (80.0, 0.0), (260.0, 0.0), (260.0, -100.0)]),
            fallback,
        ];
        assert!(
            cross_connector_overlap_exists(&connectors[0..2]),
            "the two routed runs must overlap each other before nudging"
        );

        nudge_parallel_runs(&mut connectors, &[]);

        assert!(
            !cross_connector_overlap_exists(&connectors[0..2]),
            "the routed pair must be separated — nudging did real work"
        );
        assert_eq!(
            pts(&connectors[2]),
            fallback_points,
            "the boundary-only fallback's geometry must be left unchanged"
        );
        assert!(
            connectors[2].is_fallback(),
            "the fallback keeps its classification through the pass"
        );
    }

    #[test]
    fn a_routable_connector_does_not_use_the_fallback() {
        // Two nodes with nothing between them: the real router succeeds, so the
        // result must be Routed, never a silently-taken Fallback.
        let graph = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)),
            node("b", (300.0, 0.0), (40.0, 40.0)),
        ]);

        let connector =
            route_connector_or_fallback(&graph, &id("a"), &id("b")).expect("a clear route exists");
        assert!(
            !connector.is_fallback(),
            "a routable connector must not fall back"
        );
    }

    #[test]
    fn degenerate_connectors_yield_no_fallback() {
        // Same node, and a node without a registered footprint, are genuinely
        // degenerate (not enclosed): they must yield None, never a drawn line.
        let graph = graph_of(&[
            node("a", (0.0, 0.0), (40.0, 40.0)),
            node("b", (300.0, 0.0), (40.0, 40.0)),
        ]);
        assert!(
            route_connector_or_fallback(&graph, &id("a"), &id("a")).is_none(),
            "a self-connector is degenerate, not enclosed"
        );

        // `ghost` has a position but no size, so it has no obstacle footprint.
        let placement = Placement::from_positions([
            (id("ghost"), Position::new(0.0, 0.0)),
            (id("real"), Position::new(300.0, 0.0)),
        ]);
        let mut sizes = BTreeMap::new();
        sizes.insert(id("real"), NodeSize::new(40.0, 40.0));
        let footprintless = build_visibility_graph(&placement, &sizes);
        assert!(
            route_connector_or_fallback(&footprintless, &id("ghost"), &id("real")).is_none(),
            "a footprintless node is degenerate, not enclosed"
        );
    }

    // --- property test ----------------------------------------------------

    /// Random bridge connectors: connector `i` runs a horizontal segment at
    /// height `y_i` between vertical legs at the distinct x-coordinates `i` and
    /// `100 + i`, down to a common anchor line at y = 0. Distinct leg x's mean
    /// the only collinear-overlap candidates are the horizontal runs, so a
    /// y-collision between two connectors is a genuine parallel-run conflict the
    /// engine must resolve; runs all overlap in x, so equal `y_i` always
    /// conflict.
    fn arbitrary_bridges() -> impl Strategy<Value = Vec<i32>> {
        proptest::collection::vec(prop::sample::select(vec![40i32, 60, 80]), 2..=5)
    }

    proptest! {
        /// Property: for ANY set of bridge connectors, after nudging no two
        /// distinct connectors' segments are collinear and overlapping, every
        /// segment stays axis-aligned, and no endpoint moves. This is the
        /// no-parallel-run-overlap invariant fuzzed over many random y-collision
        /// and x-overlap combinations, holding by the coordinate-separation
        /// construction (module docs).
        #[test]
        fn no_cross_connector_overlap_after_nudging(heights in arbitrary_bridges()) {
            let mut connectors: Vec<RoutedConnector> = heights
                .iter()
                .enumerate()
                .map(|(i, &y)| {
                    let (xa, xb) = (i as f64, 100.0 + i as f64);
                    routed(&[(xa, 0.0), (xa, y as f64), (xb, y as f64), (xb, 0.0)])
                })
                .collect();
            let before = connectors.clone();

            nudge_parallel_runs(&mut connectors, &[]);

            prop_assert!(!cross_connector_overlap_exists(&connectors));
            assert_all_axis_aligned(&connectors);
            assert_endpoints_preserved(&before, &connectors);
        }
    }
}
