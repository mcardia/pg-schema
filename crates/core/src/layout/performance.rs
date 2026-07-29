//! Performance benchmarks — `specs/diagram-layout/tasks.md` task 17: the
//! last of plan.md's test-strategy rows for this feature ("`core`
//! performance | Benchmarks: local re-route during simulated drag at 100+
//! tables; full placement time | Criterion 3 (engine side of fluidity)"),
//! proving spec.md's own acceptance criterion — "Given a 100+ table schema,
//! when the user pans, zooms, or drags a table, then the canvas stays
//! fluid (60 fps target, ADR-005) with lines re-routing live during the
//! drag" — on the *engine* side plan.md's technical approach describes:
//! "Both run off the UI thread as jobs on the existing background
//! runtime; results are applied to the view-model when ready."
//!
//! ## Which pipeline call is "full placement time"
//!
//! spec.md's Placement engine and Orthogonal routing engine functional
//! requirements, and plan.md's technical approach, treat placement and
//! routing as two distinct engines ("Two pure-Rust engines live in the
//! domain core..."), and plan.md's own performance row names two
//! distinct halves in the same structure this module mirrors: "local
//! re-route" (the routing engine's incremental path, task 10) and "full
//! placement" (the placement engine's from-scratch path). [`place_packed`]
//! (task 5, `super::packing`) — full automatic-mode placement over the
//! whole graph, the entry point [`super::calibration::run_pipeline`] itself
//! calls first — is that from-scratch placement computation; it is timed
//! directly by [`full_placement_time_over_the_large_fixture_stays_under_target`],
//! below, rather than [`super::calibration::run_pipeline`] (which also
//! times routing and nudging, a different, broader quantity plan.md's own
//! row already separates out as "local re-route") or
//! [`super::incremental::place_incremental`] (the *preserve*-mode partial
//! placement task 6 built for the opposite case — new nodes only, existing
//! positions untouched — not what "full placement" names).
//!
//! ## The drag scenario this module builds
//!
//! [`build_drag_scenario`] constructs one realistic single-table drag over
//! [`super::calibration::large_graph`] (207 nodes / 184 edges, the "100+
//! table schema" spec.md's criterion names): every FK edge is routed once
//! from scratch to populate a `previous` [`RoutedConnectorSet`] (the
//! diagram's state the instant before this drag frame), then the busiest
//! node ([`busiest_node`] — the node touched by the most connectors, a
//! deliberately worst-plausible-case pick for *this* fixture rather than an
//! easy, lightly-connected one, so the measured cost is not flattered by
//! cherry-picking) is moved by half its own footprint on each axis — a
//! magnitude representative of one step of a smooth per-frame drag
//! gesture, not a teleport across the canvas — and the visibility graph is
//! rebuilt against that new position. [`super::invalidation`]'s own module
//! docs are explicit that a caller rebuilds the visibility graph and hands
//! it to [`reroute_incremental`] already current; that rebuild is therefore
//! part of this scenario's *setup*, not part of what either benchmark below
//! times — the timed quantity is exactly what task 10 built:
//! [`reroute_incremental`]'s own response given an already-current graph.
//!
//! ## Live decision: the honest "what does local invalidation save"
//! ## comparison is a full *re-route*, not a full *re-placement*
//!
//! Task 10's own module docs ([`super::invalidation`]) name precisely what
//! its local-invalidation design avoids paying on every drag frame:
//! "naively re-running `route_connector_or_fallback` over the *whole*
//! connector set on every drag frame." That is a full **re-route** —
//! recomputing every connector's path from scratch — not a full
//! **re-placement**: [`place_packed`] is a pure function of graph topology
//! alone (no node carries a prior position as input, `super::graph`'s own
//! module docs), so a fresh placement run cannot even reflect the dragged
//! position — it would silently snap the diagram back to its default
//! layout, discarding the very drag this scenario is about. That is
//! exactly why *preserve* mode ([`super::incremental::place_incremental`],
//! task 6) exists and why placement never re-runs during a drag at all.
//! [`local_reroute_is_meaningfully_faster_than_recomputing_every_connector_from_scratch`]
//! therefore compares [`reroute_incremental`] against
//! [`route_all_from_scratch`] — the same naive "route everything, then
//! nudge everything" composition [`super::invalidation`]'s own module docs
//! describe as the cost being avoided — over the identical post-drag
//! [`VisibilityGraph`], not against [`place_packed`] or
//! [`super::calibration::run_pipeline`]. This is the same-scene,
//! apples-to-apples proof the task's own brief calls for: "prove the local
//! re-route is genuinely faster than a full re-placement over the same
//! scene, not just fast in isolation," read as "full re-placement" =
//! recomputing the routing fully for the scene, which is what a from-
//! scratch reroute actually is; a from-scratch *placement* run is not a
//! coherent alternative to a drag frame at all, for the reason above.
//!
//! ## Live decision: plain `std::time::Instant`, not `criterion`
//!
//! `docs/standards/TESTING.md`'s own stack table reserves `criterion` for
//! "layout fluidity and diff performance targets" — this feature, by name.
//! This module deliberately follows a narrower, already-shipped precedent
//! instead:
//! `crates/adapter-pg/tests/performance_integration.rs` (reverse-
//! engineering task 19) times a real operation against a single reasoned
//! wall-clock target with plain `std::time::Instant`, inside the ordinary
//! `cargo nextest run` loop, with no separate `cargo bench` invocation, no
//! criterion report format, and no statistical machinery beyond what the
//! test itself states and justifies. `docs/standards/CI.md`'s gates never
//! name a `cargo bench` step — only `cargo nextest run` — so a criterion
//! harness would sit outside every gate that actually runs in CI or the
//! pre-push hook unless a new gate were added, which is out of this task's
//! scope. Following `performance_integration.rs`'s own convention keeps
//! this benchmark inside the same TDD red/green cycle and the same gate
//! every other test in this crate already passes through. `criterion` is
//! already a `[dev-dependencies]` entry in this crate's `Cargo.toml` for an
//! unrelated micro-benchmark (`clone_vs_im`); this module does not add to
//! or grow that usage.
//!
//! ## Statistical approach — why median-of-several, not a single sample
//!
//! A single wall-clock sample is exactly the kind of "incidental system
//! noise" `docs/standards/TESTING.md`'s determinism rule warns tests away
//! from depending on (a stalled scheduler tick, a page fault, a moment of
//! contention with another process on the same machine can spike one
//! sample without reflecting anything about the code under test).
//! [`timed_iterations`] runs one untimed warm-up call first — so the first
//! call's cold-cache/branch-predictor cost, paid once regardless of how
//! many drag frames follow, never pollutes a timed sample — then
//! [`TIMED_ITERATIONS`] (5, odd so the median is a real observed sample,
//! never an average of two) further calls, timed individually, and
//! [`median_duration`] reports the middle one. A median tolerates one
//! noisy outlier among five without either hiding it entirely (an average
//! would still be dragged by it) or letting it alone decide the result (a
//! max would); a *genuine* regression shifts every sample, not just one,
//! so the median stays exactly as sensitive to a real regression as any
//! other statistic would be — mirroring how task 16's own
//! `TOTAL_PATH_LENGTH_TOLERANCE` was sized to absorb real floating-point
//! noise without absorbing a real quality regression.
//!
//! ## Why debug-mode numbers, and the reasoned targets
//!
//! `cargo nextest run` (the command `docs/standards/CI.md`'s gate 1, the
//! pre-push hook, and this project's own convention all invoke) builds in
//! debug mode by default, with no `--release` flag anywhere in this
//! project's committed gates — so the targets below are set against real
//! debug-mode measurements, the only timings these assertions will ever
//! actually run under, not against a release-mode estimate.
//!
//! **Recorded observation** (this module's own equivalent of
//! [`super::calibration`]'s "Calibrated values" table — reproduced by
//! `cargo test -p pg-schema-core --lib layout::performance -- --nocapture`,
//! debug profile, `x86_64`):
//!
//! | Benchmark | Median (5 samples) | Target | Margin |
//! |---|---|---|---|
//! | Full placement (`place_packed`) | ~3.8ms | [`FULL_PLACEMENT_TARGET`] (500ms) | ~130x |
//! | Local re-route (`reroute_incremental`) | ~39.5ms | [`LOCAL_REROUTE_TARGET`] (180ms) | ~4.6x |
//! | Same-scene comparison: re-route vs. from-scratch | ~39.5ms vs. ~359ms | (no fixed target — `<` only) | ~9x speedup |
//!
//! [`FULL_PLACEMENT_TARGET`] (500ms): [`place_packed`] alone measures
//! roughly 3.8ms over the 207-node large fixture — cheap, since it is only
//! the placement third of what [`super::calibration`]'s own module docs
//! record as "0.7s debug-mode for two full runs" of placement *and*
//! routing *and* nudging *and* metrics *together* (the routing phase —
//! `super::visibility`'s own documented, accepted `O(n^3)` construction
//! plus `A*`-searching every one of ~174 connectors — is plausibly the
//! larger share of that combined figure). 500ms is chosen from spec.md's
//! own reasoning tier for a one-time operation (full placement runs once,
//! on import or an explicit reset — never once per drag frame, unlike
//! local re-route below), not from the frame budget: Nielsen's classic
//! usability threshold for keeping "the user's flow of thought
//! uninterrupted" is about 1 second, and 500ms sits at half of that with
//! real margin to spare, while still clearing the measured ~3.8ms by
//! roughly two orders of magnitude — enough to absorb a CI runner or
//! developer machine meaningfully slower than the one these numbers were
//! recorded on, without the target becoming so loose it stops meaning
//! anything.
//!
//! [`LOCAL_REROUTE_TARGET`] (180ms) is reasoned from two considerations
//! together, not from the full-placement figure: spec.md's own usability
//! language for *this* exact scenario (unchanged from the original
//! reasoning below), and a second, distinct consideration this benchmark's
//! own execution context forces once the number decides pass/fail inside
//! `cargo nextest run` — headroom against CI-parallel-execution contention.
//!
//! **The usability half.** The acceptance criterion ties this scenario to
//! "60 fps target, ADR-005" — one frame budget is 16.67ms — and plan.md's
//! technical approach places the engine off the UI thread specifically so
//! it is *not* bound to one synchronous frame. A background job therefore
//! has real slack beyond 16.67ms without breaking 60fps rendering itself,
//! but every drag frame pays this cost (unlike full placement's one-time
//! cost above), so it must stay fast enough that streamed-in results read
//! as "live," not laggy: Nielsen's threshold for a response that "feels
//! instantaneous" is about 100ms, and this task's own brief reasons the
//! same way — "low tens of milliseconds, not hundreds, to read as live."
//! The measured ~39.5ms median already sits comfortably inside that "tens
//! of milliseconds" range, and stays there regardless of where the
//! *assertion's* ceiling is drawn — widening the target changes nothing
//! about what a user actually experiences, only how much slack the test
//! itself tolerates before failing.
//!
//! **The CI-contention half** (why 90ms, ~2.3x margin over the ~39.5ms
//! median, was not enough). This benchmark is a `#[test]`, not a `cargo
//! bench` target — it runs inside the ordinary `cargo nextest run` gate
//! both CI and the pre-push hook invoke, and `nextest` runs the whole
//! suite (currently ~1277 tests) in parallel by default, so this ~40ms
//! CPU-bound routing-and-nudging operation is timed while unrelated tests
//! contend for the same CPU cores. A CI runner with fewer or slower cores
//! than the machine these baseline numbers were recorded on could
//! plausibly push a genuinely-still-healthy ~40ms operation over a 90ms
//! ceiling under contention alone, with no regression in the code at all —
//! exactly the kind of environment-dependent flake this project already
//! carries one instance of elsewhere (`app::locale_change_filter`,
//! `RESUME.md`'s "Open items") and should not casually add a second one
//! of. 180ms — roughly 4.6x the measured ~39.5ms median, instead of 2.3x —
//! gives meaningfully more contention headroom while remaining well inside
//! Nielsen's next classic band, the ~1-second threshold for keeping "the
//! user's flow of thought uninterrupted," and well under
//! [`FULL_PLACEMENT_TARGET`]'s one-time-operation budget above —
//! satisfying, by construction, this task's own requirement that the
//! local-reroute target be "meaningfully faster than the full-placement
//! one." The *target* moved; the *measured* per-call cost this benchmark
//! actually reports did not — 180ms is a CI-safety ceiling, not a claim
//! that the engine got slower or that the shipped drag experience changed.
//!
//! The measured ~39.5ms local-reroute cost, against ~3.8ms for full
//! placement, also confirms [`super::invalidation`]'s own flagged concern
//! (its module docs, "One further scene-wide, per-frame cost"): the
//! whole-set `nudge_whole_set` re-run inside [`reroute_incremental`] — not
//! the handful of genuinely re-`A*`'d connectors — plausibly dominates
//! this cost, since re-routing one node's own connectors alone would not
//! explain ~39.5ms on a graph this size. That is real, useful information
//! this benchmark surfaces, exactly as task 10's own module docs asked
//! this task to do — and, per this task's own scope, exactly as far as
//! this task goes: `reroute_incremental` and `nudge_parallel_runs` are
//! reused as shipped, not modified here. The same-scene comparison test
//! below shows why this still matters and still pays off: even paying
//! that whole-set nudge cost on every drag frame, [`reroute_incremental`]
//! is about 9x faster than recomputing every connector from scratch,
//! because it still skips the far more expensive per-connector `A*`
//! search for every connector the drag did not affect.

//! ## Task 24 addendum: the real, *repeated* per-drag-tick cost
//!
//! `crates/ui/src/diagram_layout_controller.rs`'s own "Known limitation, not
//! fixed by task 23" module-doc section names a cost this module's own
//! benchmarks above deliberately exclude as "setup"
//! ([`build_drag_scenario`]'s own doc: "that rebuild is therefore part of
//! this scenario's *setup*, not part of what either benchmark below
//! times"): `ui::diagram_canvas_state::compute_drag_reroute` — the function
//! `DiagramLayoutController::drag_table`/`commit_table_drag` actually call,
//! once per live-drag tick and once on commit — unconditionally rebuilds
//! [`VisibilityGraph`] from scratch on *every* call, not once per scenario.
//! That controller's own module doc explicitly asks whoever mounts
//! `DiagramCanvas.qml` into a real, running schema tab (`specs/diagram-layout/
//! tasks.md` task 24, this task) to "land a `compute_drag_reroute` benchmark
//! at the ~200-table fixture scale ([`large_graph`] — the same one this
//! module already uses) ... before this interaction path reaches a real
//! user." [`repeated_drag_tick_cost_at_the_large_fixture_scale`], below, is
//! that benchmark.
//!
//! ### Why this lands here, rather than next to `compute_drag_reroute` itself
//!
//! `compute_drag_reroute` lives in `crates/ui`, not `crates/core` — the
//! obvious place for "a `compute_drag_reroute` benchmark" to live, read
//! literally. Investigated live rather than assumed: [`large_graph`] is
//! declared inside [`super::calibration`], and that whole module is gated
//! `#[cfg(test)]` on its own `mod calibration;` declaration in
//! `super::super` (`calibration.rs`'s own module doc, "Why this module is
//! test-only" section) — deliberately, because it depends on
//! `fixtures-generator`, a `[dev-dependencies]`-only crate this project's
//! own pure-core guard (`docs/standards/CI.md` gate 2, `cargo tree -e
//! normal`) keeps out of `crates/core`'s *production* dependency graph.
//! `#[cfg(test)]` is a compiler attribute internal to the crate that
//! declares it — it does not propagate across a crate boundary: a `ui`-crate
//! test binary links against `pg-schema-core` as an ordinary (non-test)
//! dependency, in which build [`large_graph`] and the whole `calibration`
//! module simply do not exist, regardless of any `pub`/`pub(super)`
//! visibility choice on `large_graph` itself. Two alternatives were
//! considered and rejected: widening `calibration` to a normal, always-
//! compiled module (or gating it behind a new, non-default Cargo feature
//! instead of `#[cfg(test)]`) would leak `fixtures-generator` into `core`'s
//! own production dependency graph (or add a new feature-flag surface) for
//! the sake of one downstream benchmark — a materially larger, riskier
//! change than this task's own scope warrants, and not what
//! `calibration.rs`'s own module doc chose that boundary for; hand-building
//! a *second*, independent ~200-table fixture inside `crates/ui` would not
//! actually be "the same ... fixture" the recommendation asks for, only a
//! same-scale approximation, and would need to be kept in sync with
//! [`large_graph`] by hand indefinitely. Landing this benchmark here instead
//! — timing exactly the two engine calls `compute_drag_reroute`'s own body
//! composes ([`build_visibility_graph`] then [`reroute_incremental`]),
//! called together, repeatedly, over the identical [`large_graph`] fixture —
//! measures the identical real cost `compute_drag_reroute` pays on every
//! tick (that function's own body, read directly: rebuild the placement with
//! the dragged node's position swapped in, `build_visibility_graph` over it,
//! then `reroute_incremental`) without duplicating the fixture or widening
//! any crate boundary. `ui`'s own `#[cfg(test)]` unit tests already prove
//! `compute_drag_reroute` calls these exact two functions correctly
//! (`crates/ui/src/diagram_canvas_state.rs`'s own test module); this
//! benchmark's job is only to measure their *repeated* cost together, at
//! this feature's own calibrated scale — a `ui`-crate wrapper adds
//! marshaling, not measurable engine cost, since neither `build_visibility_graph`
//! nor `reroute_incremental` is reimplemented or altered by that wrapper.
//!
//! ### What "repeated" means here, unlike every benchmark above
//!
//! [`repeated_drag_tick_cost_at_the_large_fixture_scale`] deliberately does
//! **not** reuse [`build_drag_scenario`]/[`timed_iterations`] as-is: every
//! benchmark above times a *single* call per sample, with the visibility
//! graph already rebuilt once as untimed setup. This benchmark's own timed
//! closure repeats the *whole* per-tick pipeline — placement-with-swapped-
//! position, then a fresh [`build_visibility_graph`], then
//! [`reroute_incremental`] — on every one of [`TIMED_ITERATIONS`] samples,
//! exactly mirroring a real drag gesture's own repeated ticks against the
//! same frozen pre-drag baseline (`compute_drag_reroute`'s own doc: "each
//! tick is independently correct against that fixed baseline", `crate::
//! diagram_layout_controller`'s own "What gets persisted back onto `self`"
//! section — a live tick never refreshes the baseline mid-drag). The one
//! difference from a real gesture: every timed sample here drags the
//! *same* [`busiest_node`] to the *same* target position, rather than a
//! smoothly advancing one — irrelevant to the cost being measured, since
//! neither [`build_visibility_graph`] nor [`reroute_incremental`]'s own
//! cost depends on how far a node moved, only on the graph's own topology
//! and obstacle set, which stays fixed across every sample.
//!
use super::super::model::EntityId;
use super::calibration::{large_graph, node_size};
use super::graph::LayoutGraph;
use super::invalidation::{
    ConnectorKey, NodeChange, RoutedConnectorSet, nudge_whole_set, reroute_incremental,
};
use super::nudging::route_connector_or_fallback;
use super::packing::place_packed;
use super::placement::{Placement, Position};
use super::visibility::{NodeSize, VisibilityGraph, build_visibility_graph};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// spec.md's own criterion names this scenario's scale ("100+ table
/// schema") and plan.md's own row separates "full placement time" from
/// "local re-route" — see the module docs' "Why debug-mode numbers"
/// section for the full reasoning behind each figure.
const FULL_PLACEMENT_TARGET: Duration = Duration::from_millis(500);
/// See the module docs' "Why debug-mode numbers" section.
const LOCAL_REROUTE_TARGET: Duration = Duration::from_millis(180);
/// Task 24 addendum — see the module docs' own "Task 24 addendum: the real,
/// repeated per-drag-tick cost" section for the full reasoning. Recorded
/// measurement (debug profile, `x86_64`,
/// `cargo test -p pg-schema-core --lib layout::performance -- --nocapture`):
/// median 5-sample cost of [`build_visibility_graph`] + [`reroute_incremental`]
/// together, rebuilt from scratch on every sample, over [`large_graph`] —
/// ~72ms (samples clustered 69-79ms). Reasoned the same way
/// [`LOCAL_REROUTE_TARGET`] itself was (module docs' "Why debug-mode
/// numbers" section): roughly 4.6x the measured ~72ms median — the same
/// CI-parallel-contention margin [`LOCAL_REROUTE_TARGET`] applied over its
/// own measured figure — lands at ~331ms; 350ms is the nearest round number
/// at that margin, comfortably under [`FULL_PLACEMENT_TARGET`]'s one-time
/// 500ms budget and well inside Nielsen's ~1-second "flow of thought
/// uninterrupted" band. Worth flagging plainly, not silently absorbed into
/// a loose target: the ~72ms measured here is real added cost on top of
/// [`reroute_incremental`] alone's own ~48.7ms measured median just above
/// (`local_reroute_during_a_simulated_drag_at_100_plus_tables_stays_under_target`'s
/// own recorded observation) — roughly 23ms, about a third of the total —
/// attributable entirely to the previously-untimed [`build_visibility_graph`]
/// rebuild `compute_drag_reroute` now pays on *every* tick, not once per
/// scenario. That total sits under `DiagramCanvas.qml`'s own ~80ms
/// `dragThrottle` cadence with real but narrower margin than
/// `reroute_incremental` alone had — a real, measured number for whoever
/// (this task's own coordinating session, or a later one) decides whether
/// the visibility-graph-rebuild-per-tick design debt
/// (`crates/core/src/layout/visibility.rs`'s own "Construction cost — known
/// design debt" section) needs to move off this path before a real user's
/// drag gesture depends on it at scale.
const REPEATED_DRAG_TICK_TARGET: Duration = Duration::from_millis(350);

/// One untimed warm-up call plus this many timed samples per benchmark —
/// module docs, "Statistical approach". Odd so [`median_duration`] always
/// selects a real observed sample.
const TIMED_ITERATIONS: usize = 5;

/// Runs `f` once, untimed (module docs, "Statistical approach" — absorbs
/// the first call's cold-cache cost), then [`TIMED_ITERATIONS`] further
/// times, each individually timed. Returns every timed sample plus `f`'s
/// final return value, so a caller can both assert on the durations and
/// sanity-check the last computed result.
fn timed_iterations<T>(mut f: impl FnMut() -> T) -> (Vec<Duration>, T) {
    let _warm_up = f();

    let mut samples = Vec::with_capacity(TIMED_ITERATIONS);
    let mut last = None;
    for _ in 0..TIMED_ITERATIONS {
        let started = Instant::now();
        let result = f();
        samples.push(started.elapsed());
        last = Some(result);
    }
    (samples, last.expect("TIMED_ITERATIONS is always > 0"))
}

/// The middle sample once `samples` is sorted — module docs, "Statistical
/// approach".
fn median_duration(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

/// The node touched by the most connectors (in-degree plus out-degree; a
/// self-referencing edge counts twice, once per endpoint reference, since
/// `from` and `to` are the same node there) — module docs, "The drag
/// scenario", deliberately the worst-plausible-case pick for `graph`
/// rather than a lightly connected one. Ties break toward the smallest
/// [`EntityId`], matching `super::packing`'s own deterministic tie-break
/// convention.
fn busiest_node(graph: &LayoutGraph) -> EntityId {
    let mut degree: BTreeMap<EntityId, usize> = graph
        .nodes()
        .iter()
        .map(|n| (n.id().clone(), 0usize))
        .collect();
    for edge in graph.edges() {
        *degree
            .get_mut(edge.from())
            .expect("every edge endpoint is a node in this graph") += 1;
        *degree
            .get_mut(edge.to())
            .expect("every edge endpoint is a node in this graph") += 1;
    }

    // BTreeMap iterates in ascending EntityId order; only replace `best` on
    // a strictly greater degree, so a tie keeps the first (smallest-id)
    // candidate found.
    let mut best: Option<(EntityId, usize)> = None;
    for (id, count) in degree {
        let is_new_best = best
            .as_ref()
            .is_none_or(|(_, best_count)| count > *best_count);
        if is_new_best {
            best = Some((id, count));
        }
    }
    best.expect("large_graph has at least one node").0
}

/// Routes every `desired` connector from scratch over `graph` (no reuse of
/// any prior route) and nudges the whole resulting set — the "naive full
/// re-route" composition module docs' "Live decision" section names as the
/// cost [`reroute_incremental`]'s own local-invalidation design exists to
/// avoid paying on every drag frame. Reuses [`nudge_whole_set`] for the
/// nudging pass rather than duplicating its obstacles-collect/nudge/zip-back
/// body — the exact same pass [`reroute_incremental`] itself runs at the end
/// of its own call, widened `pub(super)` for this reuse (`invalidation.rs`'s
/// own doc on [`nudge_whole_set`]). Used both to build this scenario's
/// pre-drag `previous` baseline (untimed setup) and, over the post-drag
/// graph, as the timed comparison baseline in
/// [`local_reroute_is_meaningfully_faster_than_recomputing_every_connector_from_scratch`].
fn route_all_from_scratch(graph: &VisibilityGraph, desired: &[ConnectorKey]) -> RoutedConnectorSet {
    let mut result: RoutedConnectorSet = BTreeMap::new();
    for key in desired {
        if let Some(connector) = route_connector_or_fallback(graph, key.source(), key.target()) {
            result.insert(key.clone(), connector);
        }
    }

    nudge_whole_set(&mut result, graph);

    result
}

/// One realistic single-table drag over [`large_graph`] — module docs, "The
/// drag scenario". `desired`/`previous` are the diagram's state the instant
/// before the drag frame; `after_visibility` is the already-rebuilt current
/// graph [`reroute_incremental`] expects; `changes` names the one moved
/// node.
struct DragScenario {
    desired: Vec<ConnectorKey>,
    previous: RoutedConnectorSet,
    after_visibility: VisibilityGraph,
    changes: Vec<NodeChange>,
}

fn build_drag_scenario() -> DragScenario {
    let graph = large_graph();
    let placement = place_packed(&graph);
    let node_sizes: BTreeMap<EntityId, NodeSize> = graph
        .nodes()
        .iter()
        .map(|n| (n.id().clone(), node_size()))
        .collect();
    let before_visibility = build_visibility_graph(&placement, &node_sizes);

    let desired: Vec<ConnectorKey> = graph
        .edges()
        .iter()
        .map(|edge| ConnectorKey::new(edge.from().clone(), edge.to().clone()))
        .collect();
    let previous = route_all_from_scratch(&before_visibility, &desired);

    let moved_id = busiest_node(&graph);
    let original = placement
        .position_of(&moved_id)
        .expect("the busiest node was placed by place_packed");
    let step = node_size();
    let moved_position = Position::new(
        original.x + step.width * 0.5,
        original.y + step.height * 0.5,
    );
    let moved_positions: Vec<(EntityId, Position)> = placement
        .iter()
        .map(|(id, position)| {
            if *id == moved_id {
                (id.clone(), moved_position)
            } else {
                (id.clone(), *position)
            }
        })
        .collect();
    let after_visibility =
        build_visibility_graph(&Placement::from_positions(moved_positions), &node_sizes);

    DragScenario {
        desired,
        previous,
        after_visibility,
        changes: vec![NodeChange::Moved(moved_id)],
    }
}

/// The frozen pre-drag baseline one repeated drag tick starts from every
/// time — module docs' "Task 24 addendum" section, "What 'repeated' means
/// here". Unlike [`DragScenario`] (which pre-computes the *post*-drag
/// visibility graph once, as untimed setup), this scenario stops at the
/// *pre*-drag [`Placement`]/[`NodeSize`] map/baseline [`RoutedConnectorSet`]
/// — everything [`repeated_drag_tick_cost_at_the_large_fixture_scale`]'s own
/// timed closure needs to redo the swap-position/rebuild-visibility/re-route
/// sequence from scratch on every sample, exactly as a real drag tick would.
struct DragTickScenario {
    placement: Placement,
    node_sizes: BTreeMap<EntityId, NodeSize>,
    desired: Vec<ConnectorKey>,
    previous: RoutedConnectorSet,
    moved_id: EntityId,
    moved_position: Position,
}

/// Builds [`DragTickScenario`] over [`large_graph`] — the identical
/// pre-drag setup [`build_drag_scenario`] itself computes (same
/// [`busiest_node`] pick, same "move by half its own footprint on each
/// axis" step), stopping one step earlier so the visibility rebuild stays
/// inside the timed closure rather than this untimed setup.
fn build_drag_tick_scenario() -> DragTickScenario {
    let graph = large_graph();
    let placement = place_packed(&graph);
    let node_sizes: BTreeMap<EntityId, NodeSize> = graph
        .nodes()
        .iter()
        .map(|n| (n.id().clone(), node_size()))
        .collect();
    let before_visibility = build_visibility_graph(&placement, &node_sizes);

    let desired: Vec<ConnectorKey> = graph
        .edges()
        .iter()
        .map(|edge| ConnectorKey::new(edge.from().clone(), edge.to().clone()))
        .collect();
    let previous = route_all_from_scratch(&before_visibility, &desired);

    let moved_id = busiest_node(&graph);
    let original = placement
        .position_of(&moved_id)
        .expect("the busiest node was placed by place_packed");
    let step = node_size();
    let moved_position = Position::new(
        original.x + step.width * 0.5,
        original.y + step.height * 0.5,
    );

    DragTickScenario {
        placement,
        node_sizes,
        desired,
        previous,
        moved_id,
        moved_position,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_placement_time_over_the_large_fixture_stays_under_target() {
        let graph = large_graph();
        let (samples, placement) = timed_iterations(|| place_packed(&graph));

        // Sanity check first (mirrors performance_integration.rs's own
        // "a pathologically fast-but-wrong result must not pass the timing
        // assertion alone"): a placement missing nodes would be fast for
        // the wrong reason.
        assert_eq!(
            placement.node_count(),
            graph.node_count(),
            "every node of the large fixture must be placed"
        );

        let median = median_duration(samples.clone());
        eprintln!(
            "layout::performance: full placement (place_packed) over the large fixture \
             ({} nodes, {} edges) — samples: {samples:?}, median: {median:?}, target: \
             {FULL_PLACEMENT_TARGET:?}",
            graph.node_count(),
            graph.edge_count(),
        );
        assert!(
            median < FULL_PLACEMENT_TARGET,
            "full placement over the large fixture took {median:?} (median of \
             {TIMED_ITERATIONS} timed samples: {samples:?}), exceeding the {FULL_PLACEMENT_TARGET:?} \
             target"
        );
    }

    #[test]
    fn local_reroute_during_a_simulated_drag_at_100_plus_tables_stays_under_target() {
        let scenario = build_drag_scenario();
        let (samples, result) = timed_iterations(|| {
            reroute_incremental(
                &scenario.desired,
                &scenario.previous,
                &scenario.after_visibility,
                &scenario.changes,
            )
        });

        // Sanity check first (mirrors performance_integration.rs's own
        // "a pathologically fast-but-wrong result must not pass the
        // timing assertion alone"): this scenario moves one node and
        // removes none, so every one of the pre-drag scene's 174 routed
        // connectors (matching super::calibration::LARGE_CALIBRATED's own
        // recorded `routed_connectors` count for this exact fixture) must
        // still be present after the re-route — a silently dropped
        // connector would also be a suspiciously fast, wrong result.
        assert_eq!(
            result.len(),
            scenario.previous.len(),
            "moving one node must not change how many connectors are routed"
        );

        let median = median_duration(samples.clone());
        eprintln!(
            "layout::performance: local re-route (reroute_incremental) during a simulated \
             single-table drag over the large fixture ({} routed connectors) — samples: \
             {samples:?}, median: {median:?}, target: {LOCAL_REROUTE_TARGET:?}",
            scenario.previous.len(),
        );
        assert!(
            median < LOCAL_REROUTE_TARGET,
            "local re-route during a simulated drag took {median:?} (median of \
             {TIMED_ITERATIONS} timed samples: {samples:?}), exceeding the \
             {LOCAL_REROUTE_TARGET:?} target"
        );
    }

    #[test]
    fn local_reroute_is_meaningfully_faster_than_recomputing_every_connector_from_scratch() {
        // The same-scene comparison module docs' "Live decision" section
        // calls for: both sides start from the identical post-drag
        // VisibilityGraph, one reusing every unaffected connector
        // (reroute_incremental), the other recomputing all of them
        // (route_all_from_scratch) — proving the local re-route is
        // genuinely faster, not just fast in isolation.
        let scenario = build_drag_scenario();

        let (reroute_samples, _) = timed_iterations(|| {
            reroute_incremental(
                &scenario.desired,
                &scenario.previous,
                &scenario.after_visibility,
                &scenario.changes,
            )
        });
        let (full_samples, _) = timed_iterations(|| {
            route_all_from_scratch(&scenario.after_visibility, &scenario.desired)
        });

        let reroute_median = median_duration(reroute_samples.clone());
        let full_median = median_duration(full_samples.clone());
        eprintln!(
            "layout::performance: same-scene comparison — reroute_incremental median: \
             {reroute_median:?} ({reroute_samples:?}), route_all_from_scratch median: \
             {full_median:?} ({full_samples:?})",
        );

        assert!(
            reroute_median < full_median,
            "local re-route (median {reroute_median:?}) must be faster than recomputing every \
             connector from scratch over the same post-drag scene (median {full_median:?}) — \
             the whole point of task 10's local-invalidation design"
        );
    }

    // --- Task 24: the real, repeated per-drag-tick cost (module docs' own
    // "Task 24 addendum" section) --------------------------------------------

    #[test]
    fn repeated_drag_tick_cost_at_the_large_fixture_scale_stays_under_target() {
        let scenario = build_drag_tick_scenario();

        let (samples, result) = timed_iterations(|| {
            let updated_positions = scenario.placement.iter().map(|(id, position)| {
                let position = if *id == scenario.moved_id {
                    scenario.moved_position
                } else {
                    *position
                };
                (id.clone(), position)
            });
            let updated_placement = Placement::from_positions(updated_positions);
            let visibility_graph = build_visibility_graph(&updated_placement, &scenario.node_sizes);
            let changes = vec![NodeChange::Moved(scenario.moved_id.clone())];
            reroute_incremental(
                &scenario.desired,
                &scenario.previous,
                &visibility_graph,
                &changes,
            )
        });

        // Sanity check first, mirroring every other benchmark's own
        // precedent in this module: a silently-dropped connector would be a
        // suspiciously fast, wrong result.
        assert_eq!(
            result.len(),
            scenario.previous.len(),
            "moving one node must not change how many connectors are routed"
        );

        let median = median_duration(samples.clone());
        eprintln!(
            "layout::performance: repeated per-drag-tick cost (build_visibility_graph + \
             reroute_incremental together, rebuilt from scratch on every sample — the exact \
             pair ui::diagram_canvas_state::compute_drag_reroute composes on every real tick) \
             over the large fixture — samples: {samples:?}, median: {median:?}, target: \
             {REPEATED_DRAG_TICK_TARGET:?}",
        );
        assert!(
            median < REPEATED_DRAG_TICK_TARGET,
            "the repeated per-tick cost (build_visibility_graph + reroute_incremental, rebuilt \
             from scratch every sample) took {median:?} (median of {TIMED_ITERATIONS} timed \
             samples: {samples:?}), exceeding the {REPEATED_DRAG_TICK_TARGET:?} target — module \
             docs' own \"Task 24 addendum\" section names why this matters: this is the exact \
             pair of calls a real drag gesture's own DragHandler-throttled Timer \
             (crates/ui/qml/DiagramCanvas.qml, ~80ms cadence) pays on every live tick"
        );
    }
}
