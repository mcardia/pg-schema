//! Local invalidation and incremental re-route — the orthogonal routing
//! engine's live-drag path, `specs/diagram-layout/tasks.md` task 10 and the
//! last of the four routing tasks (7-10). Task 7 ([`super::visibility`]) built
//! the discrete graph of legal right-angle moves, task 8 ([`super::routing`])
//! searched it with A* for each connector's route, task 9
//! ([`super::nudging`]) separated parallel runs and supplied the enclosed-target
//! fallback; this task takes the *set of connectors already routed for a
//! diagram* plus a description of what just changed and recomputes only the
//! connectors that change touches, reusing every unaffected connector's already
//! computed route instead of rebuilding the whole set from scratch.
//!
//! This is spec.md's Orthogonal routing engine requirement's own final clause —
//! "...recomputes locally around a change, live during drags" — and its
//! acceptance criteria: "Given a 100+ table schema, when the user ... drags a
//! table, then the canvas stays fluid (60 fps target, ADR-005) with lines
//! re-routing live during the drag", and "Given the user drags tables, then
//! those positions become user-owned and connectors re-route around them
//! immediately." plan.md's technical approach names the step: "...changes
//! invalidate only the affected region so drag re-routes stay local and fast",
//! and its test-strategy table names this task's own item: "...local
//! invalidation on change...". ADR-010 and plan.md name the design authority —
//! Wybrow, Marriott & Stuckey, "Orthogonal Connector Routing", GD 2009, and the
//! libavoid incremental-routing work built on it, whose whole point is that a
//! connector already routed need not be re-searched when a distant part of the
//! diagram changes.
//!
//! ## Why this is the routing analogue of `place_incremental`
//!
//! [`super::incremental::place_incremental`] (task 6) is the direct precedent:
//! it preserves every already-placed node's position bit-for-bit *by
//! construction* — seeding the result from the prior [`super::placement::Placement`]
//! and only computing fresh positions for genuinely new nodes — precisely
//! because a from-scratch full re-layout can legitimately move a node that did
//! not need to move (its "why the tasks 3-5 pipeline is not reused wholesale"
//! argument). The exact same argument applies to routing: naively re-running
//! [`route_connector_or_fallback`] over the *whole* connector set on every drag
//! frame would re-search connectors nowhere near the change and, worse, could
//! pick a different equal-cost route for one of them (A* ties are broken
//! deterministically, but a changed obstacle field shifts which candidate is
//! cheapest), making a connector the user was not touching visibly jump. So
//! this phase never re-A*'s a connector the change does not affect: it copies
//! that connector's prior [`RoutedConnector`] verbatim and re-routes only the
//! affected ones — reuse true by construction, not something to hope a full
//! re-route happens to reproduce.
//!
//! ## Honest scope — what this task rebuilds and what it does not
//!
//! This phase takes the **already-rebuilt** current [`VisibilityGraph`] as an
//! input; it does *not* incrementally patch the visibility graph itself. Task 7
//! ([`super::visibility`]) records, as accepted and task-15-17-deferred design
//! debt, that its own construction is roughly O(n^3) rather than the O(n^2) the
//! cited paper proves achievable; making the *graph* incrementally updatable
//! (libavoid's connection-pin/obstacle-tree machinery) is a strictly larger
//! undertaking on the same footing — its own future performance task, not this
//! one's. What *is* this task's own concern, and the only thing it does, is
//! decide **which connectors get re-searched and which get reused**, and how the
//! reused set composes with the whole-set nudging pass. A caller rebuilds the
//! visibility graph (cheap relative to re-A*'ing every connector) and hands it
//! here; the win this task delivers is that only a handful of connectors — those
//! the change actually affects — pay the A* cost, not all of them.
//!
//! One further scene-wide, per-frame cost is *not* scoped by this task and sits
//! on the same accepted, task-17-deferred footing as that graph rebuild:
//! `nudge_whole_set` re-runs task 9's [`nudge_parallel_runs`] over the
//! **entire** recomputed connector set on every [`reroute_incremental`] call —
//! that is, every drag frame — and that pass's clustering step
//! ([`super::nudging`]'s `build_clusters`) is an O(k^2) nested loop over every
//! pair of interior segments in the whole set (k scaling with total FK-edge
//! count), with no pre-grouping to prune comparisons and no scoping to the
//! handful of connectors the change actually touched. Now that this task has
//! made the A* search local, this whole-set nudge re-run is plausibly the
//! *more* significant of the two costs and could dominate the very cost this
//! task was built to shrink; it is flagged here for the task-17
//! performance-benchmark pass to measure and, if warranted, address — e.g. by
//! scoping the nudging to only the clusters that touch affected connectors
//! instead of re-clustering the whole set each frame.
//!
//! ## What "affected by the change" means — endpoint and geometric invalidation
//!
//! A connector is recomputed (re-A*'d) when either half of "affected" holds:
//!
//! - **Endpoint invalidation.** The connector's own `source` or `target` is a
//!   changed node. A dragged/added node's attachment points moved or appeared,
//!   so every connector attached to it must re-route — this is the direct
//!   analogue of `place_incremental` treating a node as "new".
//! - **Geometric invalidation.** The connector's prior route now passes through
//!   the *current* footprint of a changed (moved or added) node. Neither of its
//!   endpoints changed, but the obstacle field under its old route did: a
//!   connector between two untouched tables that the user just dragged a third
//!   table on top of would, if merely preserved, cut straight through that
//!   table — violating the engine's own "no connector crosses a table interior"
//!   guarantee (spec.md criterion 1, [`super::visibility`]'s core invariant). So
//!   such a connector is re-routed around the new obstacle. This is the "affected
//!   region" plan.md's "changes invalidate only the affected region" names: a
//!   preserved route only needs checking against the handful of *changed*
//!   footprints, because every unchanged node's footprint is unchanged and the
//!   prior route already cleared all of them.
//!
//! A move only ever *adds* an obstacle to invalidate against (the node's new
//! footprint); the space it *vacated* holds no obstacle, so a preserved route
//! that used to detour around the old position stays legal (merely suboptimal —
//! this phase preserves valid routes, it does not re-optimise them). Removing a
//! node likewise never invalidates a third-party route: taking an obstacle away
//! can only make a route more legal, never less. So geometric invalidation is
//! tested against present (moved/added) footprints alone.
//!
//! ## The preservation invariant — exactly what is bit-for-bit, and when
//!
//! The honest, provable claim this module's tests witness (stated precisely
//! rather than over-broadly, per task 9's own lesson about not claiming a
//! guarantee wider than the algorithm delivers):
//!
//! > Every connector whose `source` and `target` are both unchanged nodes and
//! > whose prior route crosses no changed node's current footprint is **reused**
//! > — its prior [`RoutedConnector`] (geometry *and* routed/fallback flag) is
//! > carried into the re-route phase byte-for-byte, never re-run through A*.
//!
//! That reuse is bit-for-bit in the **final** output *if and only if* the
//! connector is additionally left untouched by the whole-set nudging pass that
//! finishes this phase — which is the case exactly when none of its interior
//! segments fall into the same parallel-run cluster (same orientation, same
//! coordinate, extents within a grid step) as a re-routed or newly-added
//! connector's interior segments. When a fresh route *does* newly share an
//! interior-run line with a preserved connector, [`nudge_parallel_runs`] may
//! shift the preserved connector onto a parallel track to keep task 9's
//! no-overlap invariant. That shift is **correct** — a re-routed connector
//! colliding with a previously-clean one is exactly what nudging exists to
//! resolve — and it is the *one* way a preserved connector's final geometry can
//! differ from its prior geometry. Even then the shift never moves an attachment
//! endpoint (nudging pins first/last points, task 9), so a nudged preserved
//! connector keeps its endpoints. The tests witness both faces: a preserved
//! connector in a separate region comes out bit-for-bit identical, and a
//! preserved connector whose line a fresh route invades comes out separated (the
//! no-overlap invariant holding across the preserve/re-route boundary).
//!
//! ## Connector identity, and how the connector set changes
//!
//! A connector is identified by its [`ConnectorKey`] — its `(source, target)`
//! [`EntityId`] pair, the same source/target [`super::graph::LayoutEdge`] carries
//! and the same two ids [`route_connector`](super::routing::route_connector)
//! routes between. The caller supplies the **desired** key set (the current FK
//! edge set, one [`ConnectorKey`] per [`super::graph::LayoutEdge`]) alongside the
//! **previous** routed set; the difference between them is how structural change
//! is expressed:
//!
//! - a desired key absent from `previous` is a **new** connector (a new edge, or
//!   an edge onto a newly-added node) — routed fresh;
//! - a `previous` key absent from `desired` is a **deleted** connector (an edge
//!   removed, or an edge onto a removed node) — simply not carried over, because
//!   this phase only ever iterates the desired set;
//! - a [`NodeChange::Removed`] additionally drops any desired key naming the
//!   removed node without attempting to route it, honoured independently of
//!   whether the caller has already rebuilt `graph` without that node — so a
//!   removal never dangles a connector to a vanished endpoint and never panics.
//!
//! Two parallel FK edges between the same ordered pair collapse to one
//! [`ConnectorKey`] (they would route identically anyway); drawing each of two
//! parallel constraints as its own line is a later rendering concern, matching
//! how [`super::graph::LayoutGraph`] keeps its own edge multiplicity but the
//! routing engine keys on the endpoint pair.
//!
//! ## Determinism
//!
//! The output is a [`std::collections::BTreeMap`] keyed by [`ConnectorKey`], so
//! it is ordered by endpoint pair irrespective of the `desired` slice's order;
//! the whole-set nudging pass runs over that same key order, and
//! [`route_connector_or_fallback`] is itself deterministic — so a given
//! `(desired, previous, graph, changes)` always yields the same routed set,
//! keeping the determinism discipline the rest of the layout module holds.

use super::super::model::EntityId;
use super::metrics::{ConnectorPath, Point};
use super::nudging::{RoutedConnector, nudge_parallel_runs, route_connector_or_fallback};
use super::visibility::{Rect, VisibilityGraph};
use std::collections::{BTreeMap, BTreeSet};

/// Identifies one connector by its FK-edge endpoints — the `(source, target)`
/// pair [`route_connector`](super::routing::route_connector) routes between and
/// [`super::graph::LayoutEdge`] carries as `from`/`to`. Ordered (via the derived
/// [`Ord`]) so a [`RoutedConnectorSet`] keyed by it is deterministic.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConnectorKey {
    source: EntityId,
    target: EntityId,
}

impl ConnectorKey {
    /// A key from a connector's referencing (`source`) and referenced
    /// (`target`) endpoints.
    pub fn new(source: EntityId, target: EntityId) -> Self {
        Self { source, target }
    }

    /// The referencing endpoint (the connector's `from`).
    pub fn source(&self) -> &EntityId {
        &self.source
    }

    /// The referenced endpoint (the connector's `to`).
    pub fn target(&self) -> &EntityId {
        &self.target
    }

    /// `true` when `id` is either endpoint of this connector.
    pub fn touches(&self, id: &EntityId) -> bool {
        &self.source == id || &self.target == id
    }

    /// `true` when any id in `ids` is an endpoint of this connector — the
    /// endpoint half of invalidation (module docs).
    fn touches_any(&self, ids: &BTreeSet<EntityId>) -> bool {
        ids.iter().any(|id| self.touches(id))
    }
}

/// A diagram's routed connectors keyed by their `(source, target)` endpoints —
/// the reusable unit this phase both consumes (the prior routing) and produces
/// (the recomputed routing), so a successive drag re-routes against the last
/// result. Ordered by [`ConnectorKey`] for deterministic nudging.
pub type RoutedConnectorSet = BTreeMap<ConnectorKey, RoutedConnector>;

/// One node-level change since the prior routing, localizing which connectors
/// [`reroute_incremental`] must recompute (module docs). `Moved` and `Added`
/// name a node present in the current `graph` whose footprint invalidates
/// crossing routes; `Removed` names a node whose connectors are dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeChange {
    /// A node's position or footprint changed (a drag or a resize).
    Moved(EntityId),
    /// A node was added to the diagram.
    Added(EntityId),
    /// A node was removed from the diagram.
    Removed(EntityId),
}

impl NodeChange {
    /// The node id this change is about, whichever kind it is.
    fn id(&self) -> &EntityId {
        match self {
            NodeChange::Moved(id) | NodeChange::Added(id) | NodeChange::Removed(id) => id,
        }
    }
}

/// Recomputes a diagram's routed-connector set locally around `changes`: every
/// desired connector the change does not affect is reused from `previous`
/// verbatim, and only the affected ones are re-routed over the current `graph`,
/// with the whole result re-nudged so the no-overlap invariant holds across the
/// preserve/re-route boundary. See the module docs for the "affected" rule
/// (endpoint plus geometric invalidation), the exact preservation invariant, and
/// how the connector set changes. `desired` is the current FK-edge key set (one
/// [`ConnectorKey`] per edge); `previous` is the last routed set; `graph` is the
/// already-rebuilt current visibility graph. Never fails: a degenerate or
/// removed connector simply does not appear in the result.
pub fn reroute_incremental(
    desired: &[ConnectorKey],
    previous: &RoutedConnectorSet,
    graph: &VisibilityGraph,
    changes: &[NodeChange],
) -> RoutedConnectorSet {
    // Partition the changed nodes: those present in the current graph (moved or
    // added), whose footprints invalidate crossing routes, versus removed ones,
    // whose connectors are dropped (module docs, "affected by the change").
    let mut present_changed: BTreeSet<EntityId> = BTreeSet::new();
    let mut removed: BTreeSet<EntityId> = BTreeSet::new();
    for change in changes {
        match change {
            NodeChange::Moved(_) | NodeChange::Added(_) => {
                present_changed.insert(change.id().clone());
            }
            NodeChange::Removed(_) => {
                removed.insert(change.id().clone());
            }
        }
    }

    // The current footprints of the present, changed nodes — the only regions a
    // preserved route must be re-checked against (a footprintless changed node
    // is not an obstacle and contributes none).
    let changed_footprints: Vec<Rect> = present_changed
        .iter()
        .filter_map(|id| graph.obstacle(id).copied())
        .collect();

    // Decide, per desired connector, whether to reuse the prior route or
    // recompute it; drop anything naming a removed node or genuinely degenerate.
    let mut result: RoutedConnectorSet = BTreeMap::new();
    for key in desired {
        // A connector onto a removed node is dropped without routing — honoured
        // independently of whether `graph` still carries that node.
        if removed.contains(key.source()) || removed.contains(key.target()) {
            continue;
        }

        let reusable = previous.get(key).filter(|prior| {
            // Reuse only when neither endpoint changed AND the prior route still
            // clears every changed footprint (else it is stale — module docs).
            !key.touches_any(&present_changed)
                && route_clears_all(prior.path(), &changed_footprints)
        });

        let connector = match reusable {
            Some(prior) => Some(prior.clone()),
            None => route_connector_or_fallback(graph, key.source(), key.target()),
        };
        if let Some(connector) = connector {
            result.insert(key.clone(), connector);
        }
    }

    // Re-nudge the whole recomputed set against the current obstacles so the
    // no-overlap invariant holds across the preserve/re-route boundary (a fresh
    // route can newly collide with a preserved one — module docs).
    nudge_whole_set(&mut result, graph);

    result
}

/// Whether `path` crosses none of `footprints`' interiors — the geometric
/// half of invalidation. An empty footprint set (no present change) trivially
/// clears, so a pure endpoint-only change never re-checks geometry.
fn route_clears_all(path: &ConnectorPath, footprints: &[Rect]) -> bool {
    let points = path.points();
    for pair in points.windows(2) {
        for rect in footprints {
            if segment_enters_interior(pair[0], pair[1], rect) {
                return false;
            }
        }
    }
    true
}

/// `true` when the axis-aligned segment `a`-`b` passes through `rect`'s open
/// interior — a local mirror of [`super::visibility`]'s own clearance test, used
/// to decide whether a preserved route now cuts through a changed table. A
/// degenerate zero-extent rectangle has an empty interior and is never crossed.
fn segment_enters_interior(a: Point, b: Point, rect: &Rect) -> bool {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return false;
    }
    if a.y == b.y {
        let y = a.y;
        let (x_lo, x_hi) = (a.x.min(b.x), a.x.max(b.x));
        rect.y_min() < y && y < rect.y_max() && x_lo < rect.x_max() && x_hi > rect.x_min()
    } else if a.x == b.x {
        let x = a.x;
        let (y_lo, y_hi) = (a.y.min(b.y), a.y.max(b.y));
        rect.x_min() < x && x < rect.x_max() && y_lo < rect.y_max() && y_hi > rect.y_min()
    } else {
        false
    }
}

/// Runs the whole-set parallel-run nudging pass over `result` in place: the
/// connectors are separated onto distinct tracks where their interior runs
/// collide, keeping task 9's no-overlap invariant across preserved and freshly
/// routed connectors alike. `result`'s [`BTreeMap`] key order is stable and
/// nudging preserves the slice's order and length, so the nudged connectors
/// re-pair with their keys exactly.
///
/// `pub(super)` (task 17, `specs/diagram-layout/tasks.md`, the performance
/// benchmarks): [`super::performance`]'s own `route_all_from_scratch` — the
/// "naive full re-route" comparison baseline this task's own module docs
/// name above ("Live decision") — needs the exact same whole-set nudging
/// pass this function already runs at the end of [`reroute_incremental`],
/// rather than a second, independently written copy of the same
/// obstacles-collect/nudge/zip-back logic drifting from this one. Same
/// minimal-visibility precedent `calibration::node_size` already set for
/// this exact task (`calibration.rs`'s own module docs, "The `node_size`
/// choice"): visible to `invalidation`'s parent module and its
/// descendants, nothing wider.
pub(super) fn nudge_whole_set(result: &mut RoutedConnectorSet, graph: &VisibilityGraph) {
    let obstacles: Vec<Rect> = graph.obstacles().values().copied().collect();
    let mut connectors: Vec<RoutedConnector> = result.values().cloned().collect();
    nudge_parallel_runs(&mut connectors, &obstacles);
    for (slot, connector) in result.values_mut().zip(connectors) {
        *slot = connector;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{NodeSize, Orientation, Placement, Position, build_visibility_graph};
    use crate::model::EntityId;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn key(source: &str, target: &str) -> ConnectorKey {
        ConnectorKey::new(id(source), id(target))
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

    /// A [`RoutedConnector::Routed`] wrapping a path from `(x, y)` pairs — a
    /// synthetic prior connector for the composition tests.
    fn routed(points: &[(f64, f64)]) -> RoutedConnector {
        RoutedConnector::Routed(ConnectorPath::new(
            points.iter().map(|&(x, y)| Point::new(x, y)).collect(),
        ))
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

    /// Routes one connector over `graph` via the real routing+fallback entry
    /// point — the same call the incremental pass makes for an affected
    /// connector, used here to build a realistic `previous` set.
    fn route(graph: &VisibilityGraph, source: &str, target: &str) -> RoutedConnector {
        route_connector_or_fallback(graph, &id(source), &id(target))
            .expect("the fixture connector routes")
    }

    /// Every *interior* segment of a connector (neither the first nor the last
    /// segment of its simplified path) reduced to `(orientation, fixed coord,
    /// lo, hi)` — the exact scope of task 9's no-overlap guarantee, so the
    /// cross-connector check below matches what nudging actually promises.
    fn interior_segments(connector: &RoutedConnector) -> Vec<(Orientation, f64, f64, f64)> {
        let points: Vec<(f64, f64)> = pts(connector);
        if points.len() < 4 {
            return Vec::new();
        }
        let last = points.len() - 2;
        let mut out = Vec::new();
        for i in 1..last {
            let (a, b) = (points[i], points[i + 1]);
            if a.1 == b.1 && a.0 != b.0 {
                out.push((Orientation::Horizontal, a.1, a.0.min(b.0), a.0.max(b.0)));
            } else if a.0 == b.0 && a.1 != b.1 {
                out.push((Orientation::Vertical, a.0, a.1.min(b.1), a.1.max(b.1)));
            }
        }
        out
    }

    /// Two extents overlap in a segment of positive length (a shared endpoint
    /// alone does not count).
    fn extents_overlap(lo1: f64, hi1: f64, lo2: f64, hi2: f64) -> bool {
        lo1.max(lo2) < hi1.min(hi2)
    }

    /// `true` when some *interior* segment of one connector is collinear and
    /// overlapping with an interior segment of a different connector — the
    /// parallel-run overlap task 9's nudging must eliminate, scoped exactly to
    /// interior segments (its own guarantee's scope).
    fn cross_connector_interior_overlap(connectors: &[RoutedConnector]) -> bool {
        let all: Vec<Vec<(Orientation, f64, f64, f64)>> =
            connectors.iter().map(interior_segments).collect();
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

    /// The result set's connectors as a plain vector (key order).
    fn values(set: &RoutedConnectorSet) -> Vec<RoutedConnector> {
        set.values().cloned().collect()
    }

    // --- (a) an unrelated connector is preserved bit-for-bit ---------------

    #[test]
    fn a_connector_unrelated_to_the_change_is_preserved_bit_for_bit() {
        // Two connectors in far-apart regions: U is a vertical pair on the left,
        // C is a horizontal pair on the right. previous holds a real route for
        // each. The change moves C's own endpoint c1 downward. U's endpoints are
        // untouched and its route is nowhere near c1's new footprint, and no
        // nudging line is shared across the two regions, so U must come out
        // exactly — geometry and flag — as it went in.
        let before = graph_of(&[
            node("u1", (0.0, 0.0), (40.0, 40.0)),
            node("u2", (0.0, 400.0), (40.0, 40.0)),
            node("c1", (2000.0, 0.0), (40.0, 40.0)),
            node("c2", (2400.0, 0.0), (40.0, 40.0)),
        ]);
        let previous: RoutedConnectorSet = BTreeMap::from([
            (key("u1", "u2"), route(&before, "u1", "u2")),
            (key("c1", "c2"), route(&before, "c1", "c2")),
        ]);

        // c1 dragged down; the graph is rebuilt with its new position.
        let after = graph_of(&[
            node("u1", (0.0, 0.0), (40.0, 40.0)),
            node("u2", (0.0, 400.0), (40.0, 40.0)),
            node("c1", (2000.0, 300.0), (40.0, 40.0)),
            node("c2", (2400.0, 0.0), (40.0, 40.0)),
        ]);
        let desired = vec![key("u1", "u2"), key("c1", "c2")];

        let result =
            reroute_incremental(&desired, &previous, &after, &[NodeChange::Moved(id("c1"))]);

        // U is reused verbatim — the load-bearing preservation guarantee.
        assert_eq!(
            result.get(&key("u1", "u2")),
            previous.get(&key("u1", "u2")),
            "the unrelated connector must be preserved bit-for-bit"
        );
    }

    // --- (b) a connector touching the change is genuinely re-routed --------

    #[test]
    fn a_connector_touching_the_changed_node_reflects_the_new_position() {
        // c1 and c2 start at the same height, so previous holds a straight
        // horizontal route. c1 is then dragged down, so the fresh route must
        // become an L (a bend) reflecting the new position — never the stale
        // straight line reused.
        let before = graph_of(&[
            node("c1", (0.0, 0.0), (40.0, 40.0)),
            node("c2", (400.0, 0.0), (40.0, 40.0)),
        ]);
        let stale = route(&before, "c1", "c2");
        assert_eq!(stale.path().bend_count(), 0, "the prior route is straight");
        let previous: RoutedConnectorSet = BTreeMap::from([(key("c1", "c2"), stale.clone())]);

        let after = graph_of(&[
            node("c1", (0.0, 300.0), (40.0, 40.0)),
            node("c2", (400.0, 0.0), (40.0, 40.0)),
        ]);
        let fresh = route(&after, "c1", "c2");
        assert_ne!(
            fresh, stale,
            "precondition: the new position yields a different route"
        );

        let result = reroute_incremental(
            &[key("c1", "c2")],
            &previous,
            &after,
            &[NodeChange::Moved(id("c1"))],
        );

        let got = result
            .get(&key("c1", "c2"))
            .expect("the connector is re-routed, not dropped");
        assert_eq!(
            got, &fresh,
            "the re-routed connector must reflect c1's new position"
        );
        assert_ne!(got, &stale, "the stale prior route must not be reused");
    }

    // --- (b') geometric invalidation: a table dragged onto a route ---------

    #[test]
    fn a_node_dragged_onto_an_untouched_route_forces_that_route_to_re_route() {
        // U runs straight between u1 and u2 at y = 0. A new obstacle `blk` is
        // added straddling that line (its interior spans y in (-100, 100) over
        // x in (180, 220)), so U's prior straight route now cuts through blk's
        // interior even though neither of U's endpoints changed. Geometric
        // invalidation must re-route U around blk.
        let after = graph_of(&[
            node("u1", (0.0, 0.0), (40.0, 40.0)),
            node("u2", (400.0, 0.0), (40.0, 40.0)),
            node("blk", (200.0, 0.0), (40.0, 200.0)),
        ]);
        // The prior straight route (as it was before blk existed).
        let straight = routed(&[(20.0, 0.0), (380.0, 0.0)]);
        let previous: RoutedConnectorSet = BTreeMap::from([(key("u1", "u2"), straight.clone())]);

        let result = reroute_incremental(
            &[key("u1", "u2")],
            &previous,
            &after,
            &[NodeChange::Added(id("blk"))],
        );

        let got = result
            .get(&key("u1", "u2"))
            .expect("U is re-routed, not dropped");
        assert_ne!(
            got, &straight,
            "the stale route through blk must not be reused"
        );
        assert!(
            got.path().bend_count() >= 2,
            "the re-routed connector must detour around blk (>= 2 bends), got {}",
            got.path().bend_count()
        );
        // And the new route clears blk's interior entirely.
        let blk = *after.obstacle(&id("blk")).unwrap();
        let points = pts(got);
        for pair in points.windows(2) {
            assert!(
                !seg_enters_interior(pair[0], pair[1], &blk),
                "segment {:?}-{:?} still cuts through blk",
                pair[0],
                pair[1]
            );
        }
    }

    /// Local mirror of the interior-crossing test used by the routing tests.
    fn seg_enters_interior(a: (f64, f64), b: (f64, f64), rect: &Rect) -> bool {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return false;
        }
        if a.1 == b.1 {
            let y = a.1;
            let (x_lo, x_hi) = (a.0.min(b.0), a.0.max(b.0));
            rect.y_min() < y && y < rect.y_max() && x_lo < rect.x_max() && x_hi > rect.x_min()
        } else if a.0 == b.0 {
            let x = a.0;
            let (y_lo, y_hi) = (a.1.min(b.1), a.1.max(b.1));
            rect.x_min() < x && x < rect.x_max() && y_lo < rect.y_max() && y_hi > rect.y_min()
        } else {
            false
        }
    }

    // --- (c) a node addition integrates alongside preserved connectors -----

    #[test]
    fn a_node_addition_routes_its_new_connector_and_preserves_the_rest() {
        // previous holds U between u1 and u2. A new node n is added far above u1
        // with a new edge (n -> u1). The new connector must be routed and appear
        // in the result, while U — untouched and clear of n's footprint — is
        // preserved bit-for-bit.
        let after = graph_of(&[
            node("u1", (0.0, 0.0), (40.0, 40.0)),
            node("u2", (400.0, 0.0), (40.0, 40.0)),
            node("n", (0.0, -400.0), (40.0, 40.0)),
        ]);
        // Prior route for U over the pre-addition geometry (u1, u2 only).
        let before = graph_of(&[
            node("u1", (0.0, 0.0), (40.0, 40.0)),
            node("u2", (400.0, 0.0), (40.0, 40.0)),
        ]);
        let previous: RoutedConnectorSet =
            BTreeMap::from([(key("u1", "u2"), route(&before, "u1", "u2"))]);

        let desired = vec![key("u1", "u2"), key("n", "u1")];
        let result =
            reroute_incremental(&desired, &previous, &after, &[NodeChange::Added(id("n"))]);

        assert_eq!(
            result.len(),
            2,
            "both the preserved and the new connector are present"
        );
        assert_eq!(
            result.get(&key("u1", "u2")),
            previous.get(&key("u1", "u2")),
            "the pre-existing connector is preserved"
        );
        assert!(
            result.contains_key(&key("n", "u1")),
            "the new node's connector must be routed and present"
        );
    }

    // --- (d) a node removal drops its connectors without dangling ----------

    #[test]
    fn a_node_removal_drops_its_connectors_even_if_the_graph_still_carries_it() {
        // previous holds U (u1 -> u2) and R (u1 -> rem). rem is removed. The
        // `graph` here deliberately STILL carries rem's footprint (a caller may
        // signal removal via `changes` before rebuilding geometry), so if the
        // Removed marker were ignored, R would route successfully and wrongly
        // survive. Honoring Removed must drop R while preserving U — no dangling
        // connector, no panic.
        let graph = graph_of(&[
            node("u1", (0.0, 0.0), (40.0, 40.0)),
            node("u2", (400.0, 0.0), (40.0, 40.0)),
            node("rem", (0.0, 400.0), (40.0, 40.0)),
        ]);
        let previous: RoutedConnectorSet = BTreeMap::from([
            (key("u1", "u2"), route(&graph, "u1", "u2")),
            (key("u1", "rem"), route(&graph, "u1", "rem")),
        ]);
        // The caller still lists R among desired edges; Removed must override.
        let desired = vec![key("u1", "u2"), key("u1", "rem")];

        let result = reroute_incremental(
            &desired,
            &previous,
            &graph,
            &[NodeChange::Removed(id("rem"))],
        );

        assert!(
            result.contains_key(&key("u1", "u2")),
            "U survives the removal"
        );
        assert!(
            !result.contains_key(&key("u1", "rem")),
            "the connector onto the removed node must be dropped, not dangling"
        );
        assert_eq!(result.len(), 1);
    }

    // --- (e) the no-overlap invariant holds across the preserve/fresh line -

    #[test]
    fn a_fresh_route_colliding_with_a_preserved_one_is_still_nudged_apart() {
        // The composition witness. A detour scene (m_src, blocker, m_tgt) forces
        // connector M to route with an interior horizontal run over the blocker;
        // its coordinate is read from the real route, then a synthetic preserved
        // connector P is built with an interior run overlapping M's on that same
        // line. P's endpoints are untouched by the change and P does not cross
        // m_src's footprint, so P is preserved verbatim into the re-route phase —
        // yet M, re-routed because m_src changed, lands its fresh run collinear
        // with P's. Nudging must separate the two so no cross-connector interior
        // overlap survives, proving the invariant holds across the boundary
        // between a preserved connector and a freshly-routed one.
        let graph = graph_of(&[
            node("m_src", (0.0, 100.0), (40.0, 40.0)),
            node("blocker", (200.0, 100.0), (40.0, 200.0)),
            node("m_tgt", (400.0, 100.0), (40.0, 40.0)),
        ]);
        let m_route = route(&graph, "m_src", "m_tgt");
        // Read M's interior horizontal run (coord c over x in [lo, hi]).
        let (c, lo, hi) = interior_segments(&m_route)
            .into_iter()
            .find_map(|(orientation, coord, lo, hi)| match orientation {
                Orientation::Horizontal => Some((coord, lo, hi)),
                Orientation::Vertical => None,
            })
            .expect("the detour has an interior horizontal run");

        // A preserved connector P whose interior run at y = c overlaps M's,
        // with legs dropping to y = c - 140 (clear of m_src's y in [80, 120]),
        // and legs at distinct x so only the horizontal runs collide.
        let (px0, px1) = (lo + 20.0, hi - 20.0);
        assert!(px0 < px1, "P must have a positive-length interior run");
        let preserved = routed(&[(px0, c - 140.0), (px0, c), (px1, c), (px1, c - 140.0)]);
        let previous: RoutedConnectorSet = BTreeMap::from([
            (key("p1", "p2"), preserved.clone()),
            (key("m_src", "m_tgt"), m_route.clone()),
        ]);

        // Precondition: the preserved run and M's fresh run genuinely collide.
        assert!(
            cross_connector_interior_overlap(&[preserved.clone(), m_route.clone()]),
            "the preserved and fresh runs must overlap before nudging"
        );

        let desired = vec![key("p1", "p2"), key("m_src", "m_tgt")];
        let result = reroute_incremental(
            &desired,
            &previous,
            &graph,
            &[NodeChange::Moved(id("m_src"))],
        );

        // Both connectors are present, and the interior overlap is resolved.
        assert_eq!(result.len(), 2);
        assert!(
            !cross_connector_interior_overlap(&values(&result)),
            "nudging must separate the fresh route from the preserved one"
        );
    }

    // --- degenerate connectors are dropped, not panicked on ----------------

    #[test]
    fn a_self_connector_in_the_desired_set_is_simply_absent() {
        // A self-referencing FK (source == target) is unroutable by the routing
        // engine (drawn as a self-loop later); it must be silently absent, never
        // a panic.
        let graph = graph_of(&[node("a", (0.0, 0.0), (40.0, 40.0))]);
        let result = reroute_incremental(
            &[key("a", "a")],
            &BTreeMap::new(),
            &graph,
            &[NodeChange::Added(id("a"))],
        );
        assert!(
            result.is_empty(),
            "a self-connector yields no routed connector"
        );
    }

    #[test]
    fn an_empty_desired_set_yields_an_empty_result() {
        let graph = graph_of(&[node("a", (0.0, 0.0), (40.0, 40.0))]);
        let result = reroute_incremental(&[], &BTreeMap::new(), &graph, &[]);
        assert!(result.is_empty());
    }

    // --- property test -----------------------------------------------------

    /// One generated scene: `(node centres/sizes, FK edges, index of the node to
    /// move, its new centre)`.
    type Scene = (
        Vec<(i32, i32, u32, u32)>,
        Vec<(usize, usize)>,
        usize,
        (i32, i32),
    );

    /// A random scene: node centres/sizes plus FK edges among them, an index of
    /// the node to move, and its new centre.
    fn arbitrary_scene() -> impl Strategy<Value = Scene> {
        proptest::collection::vec((-30i32..=30, -30i32..=30, 10u32..=40, 10u32..=40), 2..=5)
            .prop_flat_map(|nodes| {
                let n = nodes.len();
                let edges = proptest::collection::vec((0..n, 0..n), 0..=n * 2);
                let move_index = 0..n;
                let move_to = (-30i32..=30, -30i32..=30);
                (Just(nodes), edges, move_index, move_to)
            })
    }

    proptest! {
        /// Property: for ANY random scene, after moving one node and running the
        /// incremental re-route, no two different connectors' interior segments
        /// are collinear and overlapping. This is task 9's no-overlap invariant
        /// (interior-scoped) fuzzed over the preserve/re-route/nudge composition,
        /// regardless of which node changed — the composition never leaves an
        /// interior parallel-run overlap behind.
        #[test]
        fn the_recomputed_set_never_leaves_an_interior_overlap(
            (nodes, edges, move_index, move_to) in arbitrary_scene(),
        ) {
            let fixtures: Vec<Node> = nodes
                .iter()
                .enumerate()
                .map(|(i, &(cx, cy, w, h))| Node {
                    id: Box::leak(format!("n{i}").into_boxed_str()),
                    center: (cx as f64, cy as f64),
                    size: (w as f64, h as f64),
                })
                .collect();
            let before = graph_of(&fixtures);

            let desired: Vec<ConnectorKey> = edges
                .iter()
                .map(|&(a, b)| key(&format!("n{a}"), &format!("n{b}")))
                .collect();

            // Build a realistic previous set: route every desired connector over
            // the initial graph, then nudge the whole set.
            let mut previous: RoutedConnectorSet = BTreeMap::new();
            for k in &desired {
                if let Some(connector) =
                    route_connector_or_fallback(&before, k.source(), k.target())
                {
                    previous.insert(k.clone(), connector);
                }
            }
            let obstacles: Vec<Rect> = before.obstacles().values().copied().collect();
            let mut prior_vec: Vec<RoutedConnector> = previous.values().cloned().collect();
            nudge_parallel_runs(&mut prior_vec, &obstacles);
            for (slot, connector) in previous.values_mut().zip(prior_vec) {
                *slot = connector;
            }

            // Move one node and rebuild the graph.
            let mut moved = nodes.clone();
            moved[move_index].0 = move_to.0;
            moved[move_index].1 = move_to.1;
            let moved_fixtures: Vec<Node> = moved
                .iter()
                .enumerate()
                .map(|(i, &(cx, cy, w, h))| Node {
                    id: Box::leak(format!("n{i}").into_boxed_str()),
                    center: (cx as f64, cy as f64),
                    size: (w as f64, h as f64),
                })
                .collect();
            let after = graph_of(&moved_fixtures);

            let result = reroute_incremental(
                &desired,
                &previous,
                &after,
                &[NodeChange::Moved(id(&format!("n{move_index}")))],
            );

            prop_assert!(
                !cross_connector_interior_overlap(&values(&result)),
                "an interior parallel-run overlap survived the recompute"
            );
        }
    }
}
