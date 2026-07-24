//! Threshold calibration — `specs/diagram-layout/tasks.md` task 15: run
//! both engines (placement, tasks 3-6; orthogonal routing, tasks 7-10) over
//! the `fixtures/` reference-schema suite (task 14, commit `cbd30c5`) and
//! record the crossing-count/bend-count/total-path-length triple each
//! fixture's own real topology produces. This module's own deliverable is
//! the numbers recorded in "Calibrated values" below, frozen as the
//! [`ACME_CALIBRATED`]/[`MEDIUM_CALIBRATED`]/[`RLS_HEAVY_CALIBRATED`]/
//! [`LARGE_CALIBRATED`] constants, and the tests proving they are
//! trustworthy — reproducible (same graph, same pipeline, same output
//! every time), measured over a graph whose node/edge counts really match
//! the fixture (not a hand-transcription slip), and self-verifying:
//! [`tests::calibration_run_matches_the_recorded_calibrated_values`]
//! asserts a live pipeline run against these exact constants, so any
//! future change to the already-shipped placement/routing/nudging engines
//! that shifts these numbers turns that test red immediately, rather than
//! leaving the recorded table to silently go stale with nothing to catch
//! it. plan.md's test-strategy row — "thresholds fixed by the calibration
//! task and gating regressions" — names two different tasks, and this
//! module now honors that split precisely: **fixing** the thresholds
//! (recording them, freezing them into named constants, and proving
//! today's pipeline still reproduces them exactly) is this task's own job;
//! **gating** — tolerance-based regression assertions, wired into CI as a
//! named gate, run over every future change to the wider engine — is task
//! 16's, not built here.
//!
//! ## Why this module is test-only (`#[cfg(test)]` on its own `mod`
//! ## declaration in `super::super`)
//!
//! The large fixture's topology (below) is built from
//! [`fixtures_generator::topology`] rather than hand-mirrored literals —
//! see that crate's own module doc, "`topology()`", for the live
//! investigation this decision rests on: at ~200 tables, hand-transcribing
//! `fixtures/large.sql` is impractical and error-prone, and parsing its SQL
//! text back into a graph would add a DDL-parsing capability neither this
//! crate nor `fixtures-generator` needs for anything else, since the
//! generator already knows its own structure programmatically. `crates/core`
//! stays free of any *normal* dependency on `fixtures-generator` (the
//! pure-core guard, `docs/standards/CI.md` gate 2, scopes `cargo tree
//! -e normal`, the production dependency edge only) — `fixtures-generator`
//! is a `[dev-dependencies]` entry in `crates/core/Cargo.toml`, reachable
//! only from `#[cfg(test)]` code, which is exactly what this whole module is.
//!
//! ## The four fixture graphs — how each was built
//!
//! [`acme_graph`], [`medium_graph`], and [`rls_heavy_graph`] hand-mirror
//! their `.sql` files literal-by-literal, extending the precedent
//! [`super::graph`]'s own tests already established (search "Mirrors
//! fixtures" there): every `CREATE TABLE`/`CREATE VIEW`/`CREATE MATERIALIZED
//! VIEW` in the file becomes one [`LayoutNode`], every `REFERENCES` clause
//! (including composite and self-referencing ones, and excluding partition
//! membership and view-on-view dependency, neither of which is a foreign
//! key) becomes one [`LayoutGraph::add_edge`] call, read directly off the
//! committed SQL rather than approximated. [`large_graph`] instead builds
//! from [`fixtures_generator::topology`] (module docs above) — the same
//! per-shape FK pattern that generator's own `tests/
//! topology_matches_generated_sql.rs` cross-checks against the real
//! generated SQL's own `CREATE TABLE`/`REFERENCES` substring counts, so its
//! 207 nodes / 184 edges are independently verified there, not just
//! asserted here.
//!
//! Partition child tables (e.g. `sales.orders_2024`,
//! `ops.events_2023`) are included as their own nodes — `docs/
//! reference/model-files.md` models a partition as "a `Table` entry like
//! any other" and states a partitioned parent's constraint is *not*
//! duplicated onto a partition's own `constraints` array — so every
//! partition child in these four fixtures is, correctly, an isolated
//! single-node component here: it carries no FK of its own, matching real
//! introspection of these exact fixtures.
//!
//! ## The [`node_size`] choice — one uniform nominal footprint
//!
//! [`super::visibility`]'s own module docs require a real per-node
//! [`NodeSize`] (obstacle avoidance is meaningless against a fictitious
//! uniform box) but explicitly sanction a caller passing "small hand-picked
//! sizes" until real per-table dimensions exist (task 19+, the UI canvas).
//! None of these four `LayoutGraph`s carry column data (by
//! [`super::graph`]'s own design: "no node dimensions ... those are
//! placement/routing output, not topology"), so deriving a per-node size
//! from column counts here would mean re-reading every fixture a second
//! time to tally columns and hand-maintaining that tally in step with the
//! FK transcription above — real transcription-error surface for a nicety
//! this task does not need. Instead this module follows the same
//! discipline [`super::placement::MIN_NODE_SEPARATION`] and
//! [`super::packing::COMPONENT_GUTTER`] already set: **one reasoned nominal
//! constant**, not per-node data. [`NODE_WIDTH`] and [`NODE_HEIGHT`] are
//! chosen so that two adjacent same-layer nodes (`MIN_NODE_SEPARATION` =
//! 220.0 apart, centre to centre) and two adjacent layers (`LAYER_SEPARATION`
//! = 160.0 apart) each leave exactly 60.0 logical units of clearance between
//! obstacle boundaries on both axes (220.0 - 160.0 = 60.0 = 160.0 - 100.0):
//! a deliberately symmetric choice, not a coincidence. This keeps every
//! obstacle large enough to force genuine detours in a dense region (the
//! whole point of measuring crossing/bend/path-length quality) while
//! leaving a real corridor for the router to use between immediate
//! neighbours, on both axes equally.
//!
//! ## The pipeline each fixture runs through
//!
//! [`run_pipeline`] composes tasks 3-9 exactly as plan.md's technical
//! approach describes: [`place_packed`] (full automatic-mode placement —
//! the natural choice for a from-scratch calibration run, no prior
//! arrangement to preserve), then [`build_visibility_graph`] with every
//! node's [`node_size`], then [`route_connector_or_fallback`] for every FK
//! edge in the graph, then [`nudge_parallel_runs`] over the whole routed
//! set, then [`compute_quality_metrics`] on the final paths.
//!
//! A caveat this run surfaces honestly rather than working around:
//! [`route_connector_or_fallback`]'s own shipped, cascade-reviewed contract
//! (task 9) returns `None` — no connector at all — for a same-node request,
//! by design ("Same-node collapses the distinctness check ... neither
//! yields a fallback"). Every self-referencing FK these four fixtures carry
//! (`hr.employees.manager_id`, `people.team.parent_team_id`,
//! `tracker.issue.parent_issue_id`, and each of the large fixture's ten
//! `%NOUN%_hierarchy.parent_id` edges) is therefore silently absent from the
//! routed connector set these metrics are computed over. This is not a bug
//! task 15 introduces or is chartered to fix — it is the already-shipped
//! engine's real, current behaviour, and this task's job is to record what
//! that engine actually produces over real topology, not to patch it.
//!
//! ## Calibrated values (this run's own recorded output)
//!
//! Reproduced by `cargo test -p pg-schema-core --lib
//! layout::calibration::tests::calibration_run_matches_the_recorded_calibrated_values
//! -- --nocapture` (`tests::*_pipeline_is_deterministic`, below, is the test
//! suite's own proof that a re-run reproduces these exact numbers, not just
//! a plausible approximation of them). This table is not maintained as a
//! second, independent copy of the numbers: it is exactly
//! [`ACME_CALIBRATED`], [`MEDIUM_CALIBRATED`], [`RLS_HEAVY_CALIBRATED`],
//! and [`LARGE_CALIBRATED`] below, restated here as prose for readability —
//! `calibration_run_matches_the_recorded_calibrated_values` asserts a live
//! [`run_pipeline`] run against those constants, not against this table, so
//! the constants are the single source of truth and this table is expected
//! to read identically to them:
//!
//! | Fixture | Nodes | Edges | Routed connectors | Crossings | Bends | Total path length |
//! |---|---|---|---|---|---|---|
//! | `acme.sql` | 16 | 10 | 9 | 0 | 9 | 2824.7965249199824 |
//! | `medium.sql` | 25 | 36 | 34 | 26 | 29 | 25712.890625 |
//! | `rls_heavy.sql` | 13 | 16 | 16 | 11 | 14 | 8990.0 |
//! | `large.sql` | 207 | 184 | 174 | 306 | 173 | 212083.8059613063 |
//!
//! "Edges" is each fixture's own FK-edge count (accuracy-checked against
//! the fixture by this module's own `tests::*_graph_matches_the_fixtures_own_topology`
//! and `tests::*_graph_edges_match_*`/`tests::medium_graph_includes_*`
//! tests, below — the latter two pin every, or every documented, edge's
//! exact endpoints and direction, not just the count); "Routed connectors"
//! is edges minus the self-referencing ones the caveat above excludes
//! (`acme`: 10 - 1; `medium`: 36 - 2; `rls_heavy`: 16 - 0; `large`: 184 -
//! 10) — the connector count [`compute_quality_metrics`] itself measured
//! over, confirmed by [`run_pipeline`]'s own returned count rather than
//! assumed by subtraction.
//!
//! `acme.sql` and `rls_heavy.sql` are both dominated by one wide fan-in hub
//! (`hr.employees`, `clinic.patient`/`clinic.staff`) with few competing
//! parallel runs, which is consistent with `acme`'s zero crossings; `medium.sql`
//! and `large.sql` carry denser fan-in (`people.person`, `core.parties`) at
//! enough scale that some crossings are structurally unavoidable at this
//! calibration's uniform node size — an observation for task 16's own
//! threshold-setting judgement, not a claim this task resolves.

use super::super::model::EntityId;
use super::graph::{LayoutGraph, LayoutNode, NodeKind};
use super::metrics::{ConnectorPath, QualityMetrics, compute_quality_metrics};
use super::nudging::{RoutedConnector, nudge_parallel_runs, route_connector_or_fallback};
use super::packing::place_packed;
use super::visibility::{NodeSize, Rect, build_visibility_graph};
use std::collections::BTreeMap;

/// Half the gap [`super::placement::MIN_NODE_SEPARATION`] (220.0) leaves
/// between two same-layer node centres, minus [`NODE_HEIGHT`]'s own
/// analogous relationship to `LAYER_SEPARATION` — see the module docs'
/// "`node_size`" section for the full reasoning. 160.0 logical units.
const NODE_WIDTH: f64 = 160.0;
/// See [`NODE_WIDTH`]'s own doc and the module docs' "`node_size`" section.
/// 100.0 logical units.
const NODE_HEIGHT: f64 = 100.0;

/// This calibration run's one uniform nominal obstacle size, applied to
/// every node of every fixture (module docs, "`node_size`").
///
/// `pub(super)` (task 17, `specs/diagram-layout/tasks.md`, the performance
/// benchmarks): [`super::performance`] builds its own drag scenario over
/// [`large_graph`] and needs the exact same uniform footprint this
/// calibration run uses, so its obstacle geometry — and therefore its A*
/// routing cost — matches what task 15/16 already calibrated against,
/// rather than a second, independently reasoned nominal size drifting from
/// this one. Same minimal-visibility precedent [`run_pipeline`] and
/// [`CalibratedRun`] already set for [`super::regression_harness`] (task
/// 16's own module docs, "Why `pub(super)`"): visible to `calibration`'s
/// parent module and its descendants, nothing wider.
pub(super) fn node_size() -> NodeSize {
    NodeSize::new(NODE_WIDTH, NODE_HEIGHT)
}

/// A qualified name (`schema.object`) as both a [`LayoutNode`]'s
/// [`EntityId`] and its `qualified_name` — these calibration graphs have no
/// separate synthetic id scheme to keep in sync with the transcription
/// below, so the qualified name plays both roles, same as several of
/// [`super::graph`]'s own tests already do for `LayoutNode` fixtures.
fn id(qualified_name: &str) -> EntityId {
    EntityId::new(qualified_name).expect("a non-blank qualified name is always a valid EntityId")
}

fn add_table(graph: &mut LayoutGraph, qualified_name: &str) {
    graph
        .add_node(LayoutNode::new(
            id(qualified_name),
            qualified_name,
            NodeKind::Table,
        ))
        .unwrap_or_else(|error| panic!("duplicate table node {qualified_name}: {error}"));
}

fn add_view(graph: &mut LayoutGraph, qualified_name: &str) {
    graph
        .add_node(LayoutNode::new(
            id(qualified_name),
            qualified_name,
            NodeKind::View,
        ))
        .unwrap_or_else(|error| panic!("duplicate view node {qualified_name}: {error}"));
}

fn add_materialized_view(graph: &mut LayoutGraph, qualified_name: &str) {
    graph
        .add_node(LayoutNode::new(
            id(qualified_name),
            qualified_name,
            NodeKind::MaterializedView,
        ))
        .unwrap_or_else(|error| {
            panic!("duplicate materialized view node {qualified_name}: {error}")
        });
}

fn add_edge(graph: &mut LayoutGraph, from: &str, to: &str) {
    graph
        .add_edge(id(from), id(to))
        .unwrap_or_else(|error| panic!("edge {from} -> {to} has an unknown endpoint: {error}"));
}

/// `fixtures/acme.sql`'s own 16 nodes (13 tables, 2 views, 1 materialized
/// view) and 10 FK edges, read directly off the committed file — see the
/// module docs' "The four fixture graphs" section.
pub(super) fn acme_graph() -> LayoutGraph {
    let mut graph = LayoutGraph::new();

    add_table(&mut graph, "hr.departments");
    add_table(&mut graph, "hr.employees");
    add_table(&mut graph, "inventory.products");
    add_table(&mut graph, "inventory.warehouses");
    add_table(&mut graph, "inventory.stock");
    add_table(&mut graph, "sales.customers");
    add_table(&mut graph, "sales.orders");
    add_table(&mut graph, "sales.orders_2024");
    add_table(&mut graph, "sales.orders_2025");
    add_table(&mut graph, "sales.orders_default");
    add_table(&mut graph, "sales.order_items");
    add_table(&mut graph, "sales.promotions");
    add_table(&mut graph, "audit.change_log");
    add_view(&mut graph, "sales.v_order_totals");
    add_view(&mut graph, "sales.v_customer_revenue");
    add_materialized_view(&mut graph, "inventory.mv_stock_summary");

    add_edge(&mut graph, "hr.employees", "hr.departments"); // department_id
    add_edge(&mut graph, "hr.departments", "hr.employees"); // head_id (closes the cycle)
    add_edge(&mut graph, "hr.employees", "hr.employees"); // manager_id (self)
    add_edge(&mut graph, "inventory.stock", "inventory.products");
    add_edge(&mut graph, "inventory.stock", "inventory.warehouses");
    add_edge(&mut graph, "sales.customers", "hr.employees"); // account_manager (cross-schema)
    add_edge(&mut graph, "sales.orders", "sales.customers");
    add_edge(&mut graph, "sales.order_items", "sales.orders"); // composite (order_id, order_date)
    add_edge(&mut graph, "sales.order_items", "inventory.products"); // cross-schema
    add_edge(&mut graph, "sales.promotions", "inventory.products"); // cross-schema

    graph
}

/// `fixtures/medium.sql`'s own 25 nodes (22 tables, 2 views, 1 materialized
/// view) and 36 FK edges, read directly off the committed file.
pub(super) fn medium_graph() -> LayoutGraph {
    let mut graph = LayoutGraph::new();

    // people
    add_table(&mut graph, "people.organization");
    add_table(&mut graph, "people.team");
    add_table(&mut graph, "people.person");
    add_table(&mut graph, "people.team_membership");
    add_table(&mut graph, "people.api_key");
    // tracker
    add_table(&mut graph, "tracker.workspace");
    add_table(&mut graph, "tracker.project");
    add_table(&mut graph, "tracker.milestone");
    add_table(&mut graph, "tracker.label");
    add_table(&mut graph, "tracker.project_member");
    add_table(&mut graph, "tracker.issue");
    add_table(&mut graph, "tracker.issue_label");
    add_table(&mut graph, "tracker.issue_comment");
    add_table(&mut graph, "tracker.issue_event");
    add_table(&mut graph, "tracker.attachment");
    add_table(&mut graph, "tracker.webhook");
    add_table(&mut graph, "tracker.issue_watcher");
    // billing
    add_table(&mut graph, "billing.plan");
    add_table(&mut graph, "billing.subscription");
    add_table(&mut graph, "billing.invoice");
    add_table(&mut graph, "billing.invoice_line");
    add_table(&mut graph, "billing.payment");
    // views + materialized view
    add_view(&mut graph, "tracker.v_project_issue_counts");
    add_view(&mut graph, "tracker.v_workspace_issue_counts");
    add_materialized_view(&mut graph, "tracker.mv_person_activity");

    // people
    add_edge(&mut graph, "people.team", "people.organization");
    add_edge(&mut graph, "people.team", "people.team"); // parent_team_id (self)
    add_edge(&mut graph, "people.person", "people.organization");
    add_edge(&mut graph, "people.person", "people.team");
    add_edge(&mut graph, "people.team_membership", "people.team");
    add_edge(&mut graph, "people.team_membership", "people.person");
    add_edge(&mut graph, "people.api_key", "people.person");
    // tracker
    add_edge(&mut graph, "tracker.workspace", "people.organization"); // cross-schema
    add_edge(&mut graph, "tracker.project", "tracker.workspace");
    add_edge(&mut graph, "tracker.project", "people.person"); // owner_id, cross-schema
    add_edge(&mut graph, "tracker.milestone", "tracker.project");
    add_edge(&mut graph, "tracker.label", "tracker.project");
    add_edge(&mut graph, "tracker.project_member", "tracker.project");
    add_edge(&mut graph, "tracker.project_member", "people.person"); // cross-schema
    add_edge(&mut graph, "tracker.issue", "tracker.project");
    add_edge(&mut graph, "tracker.issue", "tracker.milestone");
    add_edge(&mut graph, "tracker.issue", "tracker.issue"); // parent_issue_id (self)
    add_edge(&mut graph, "tracker.issue", "people.person"); // assignee_id, cross-schema
    add_edge(&mut graph, "tracker.issue", "people.person"); // reporter_id, cross-schema
    add_edge(&mut graph, "tracker.issue_label", "tracker.issue");
    add_edge(&mut graph, "tracker.issue_label", "tracker.label");
    add_edge(&mut graph, "tracker.issue_comment", "tracker.issue");
    add_edge(&mut graph, "tracker.issue_comment", "people.person"); // author_id, cross-schema
    add_edge(&mut graph, "tracker.issue_event", "tracker.issue");
    add_edge(&mut graph, "tracker.issue_event", "people.person"); // actor_id, cross-schema
    add_edge(&mut graph, "tracker.attachment", "tracker.issue");
    add_edge(&mut graph, "tracker.attachment", "tracker.issue_comment"); // comment_id
    add_edge(&mut graph, "tracker.attachment", "people.person"); // uploaded_by, cross-schema
    add_edge(&mut graph, "tracker.webhook", "tracker.project");
    add_edge(&mut graph, "tracker.issue_watcher", "tracker.issue");
    add_edge(&mut graph, "tracker.issue_watcher", "people.person"); // cross-schema
    // billing
    add_edge(&mut graph, "billing.subscription", "people.organization"); // cross-schema
    add_edge(&mut graph, "billing.subscription", "billing.plan");
    add_edge(&mut graph, "billing.invoice", "billing.subscription");
    add_edge(&mut graph, "billing.invoice_line", "billing.invoice");
    add_edge(&mut graph, "billing.payment", "billing.invoice");

    graph
}

/// `fixtures/rls_heavy.sql`'s own 13 nodes (12 tables, 1 view) and 16 FK
/// edges, read directly off the committed file.
pub(super) fn rls_heavy_graph() -> LayoutGraph {
    let mut graph = LayoutGraph::new();

    add_table(&mut graph, "clinic.tenant");
    add_table(&mut graph, "clinic.staff");
    add_table(&mut graph, "clinic.patient");
    add_table(&mut graph, "clinic.encounter");
    add_table(&mut graph, "clinic.clinical_note");
    add_table(&mut graph, "clinic.prescription");
    add_table(&mut graph, "clinic.invoice");
    add_table(&mut graph, "clinic.appointment");
    add_table(&mut graph, "clinic.consent_form");
    add_table(&mut graph, "clinic.insurance_claim");
    add_table(&mut graph, "clinic.lab_result");
    add_table(&mut graph, "clinic.audit_log");
    add_view(&mut graph, "clinic.v_upcoming_appointments");

    add_edge(&mut graph, "clinic.staff", "clinic.tenant");
    add_edge(&mut graph, "clinic.patient", "clinic.tenant");
    add_edge(&mut graph, "clinic.encounter", "clinic.patient");
    add_edge(&mut graph, "clinic.encounter", "clinic.staff");
    add_edge(&mut graph, "clinic.clinical_note", "clinic.encounter");
    add_edge(&mut graph, "clinic.clinical_note", "clinic.staff");
    add_edge(&mut graph, "clinic.prescription", "clinic.patient");
    add_edge(&mut graph, "clinic.prescription", "clinic.staff");
    add_edge(&mut graph, "clinic.invoice", "clinic.patient");
    add_edge(&mut graph, "clinic.invoice", "clinic.encounter");
    add_edge(&mut graph, "clinic.appointment", "clinic.patient");
    add_edge(&mut graph, "clinic.appointment", "clinic.staff");
    add_edge(&mut graph, "clinic.consent_form", "clinic.patient");
    add_edge(&mut graph, "clinic.insurance_claim", "clinic.invoice");
    add_edge(&mut graph, "clinic.lab_result", "clinic.encounter");
    add_edge(&mut graph, "clinic.lab_result", "clinic.patient");

    graph
}

/// `fixtures/large.sql`'s own 207 nodes and 184 FK edges, built
/// programmatically from [`fixtures_generator::topology`] — module docs,
/// "The four fixture graphs".
pub(super) fn large_graph() -> LayoutGraph {
    let topology = fixtures_generator::topology();
    let mut graph = LayoutGraph::new();

    for node in &topology.nodes {
        let kind = match node.kind {
            fixtures_generator::TopologyNodeKind::Table => NodeKind::Table,
            fixtures_generator::TopologyNodeKind::View => NodeKind::View,
            fixtures_generator::TopologyNodeKind::MaterializedView => NodeKind::MaterializedView,
        };
        graph
            .add_node(LayoutNode::new(
                id(&node.qualified_name),
                node.qualified_name.clone(),
                kind,
            ))
            .unwrap_or_else(|error| {
                panic!(
                    "duplicate large-fixture node {}: {error}",
                    node.qualified_name
                )
            });
    }
    for edge in &topology.edges {
        add_edge(&mut graph, &edge.from, &edge.to);
    }

    graph
}

/// Runs the full placement + routing pipeline over `graph` (module docs,
/// "The pipeline each fixture runs through") and returns how many
/// connectors were actually routed (edge count minus the same-node caveat's
/// exclusions, module docs) alongside the resulting [`QualityMetrics`].
/// Every node gets the same uniform [`node_size`]; every FK edge in `graph`
/// is offered to [`route_connector_or_fallback`], and whatever it returns
/// (or does not) feeds [`nudge_parallel_runs`] and then
/// [`compute_quality_metrics`]. Nudging repositions segments but never adds
/// or removes a connector, so the routed count reported is exactly the
/// connector count [`compute_quality_metrics`] itself measured over.
pub(super) fn run_pipeline(graph: &LayoutGraph) -> (usize, QualityMetrics) {
    let placement = place_packed(graph);

    let node_sizes: BTreeMap<EntityId, NodeSize> = graph
        .nodes()
        .iter()
        .map(|node| (node.id().clone(), node_size()))
        .collect();
    let visibility = build_visibility_graph(&placement, &node_sizes);

    let mut connectors: Vec<RoutedConnector> = Vec::new();
    for edge in graph.edges() {
        if let Some(connector) = route_connector_or_fallback(&visibility, edge.from(), edge.to()) {
            connectors.push(connector);
        }
    }

    let obstacles: Vec<Rect> = visibility.obstacles().values().copied().collect();
    nudge_parallel_runs(&mut connectors, &obstacles);

    let routed_count = connectors.len();
    let paths: Vec<ConnectorPath> = connectors
        .into_iter()
        .map(RoutedConnector::into_path)
        .collect();
    (routed_count, compute_quality_metrics(&paths))
}

/// One fixture's calibrated pipeline output, frozen as the source of truth
/// [`tests::calibration_run_matches_the_recorded_calibrated_values`] (below)
/// asserts a live [`run_pipeline`] run against — module docs, "Calibrated
/// values". Before this struct and the four constants below existed, the
/// "Calibrated values" table was prose only: no test compared a live run
/// against it, so a future change to the already-shipped placement/routing/
/// nudging engines could silently drift these numbers with no red test
/// anywhere to catch it. These constants close that gap: they are the
/// single, code-level source of truth both the doc table and the
/// self-verifying test read from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CalibratedRun {
    /// This fixture's own node count ([`LayoutGraph::node_count`]).
    pub(super) nodes: usize,
    /// This fixture's own FK edge count ([`LayoutGraph::edge_count`]).
    pub(super) edges: usize,
    /// [`run_pipeline`]'s own returned routed-connector count (edges minus
    /// the same-node caveat's exclusions, module docs above).
    pub(super) routed_connectors: usize,
    /// [`run_pipeline`]'s own returned [`QualityMetrics`].
    pub(super) metrics: QualityMetrics,
}

/// `fixtures/acme.sql` — module docs, "Calibrated values".
pub(super) const ACME_CALIBRATED: CalibratedRun = CalibratedRun {
    nodes: 16,
    edges: 10,
    routed_connectors: 9,
    metrics: QualityMetrics {
        crossing_count: 0,
        bend_count: 9,
        total_path_length: 2824.7965249199824,
    },
};

/// `fixtures/medium.sql` — module docs, "Calibrated values".
pub(super) const MEDIUM_CALIBRATED: CalibratedRun = CalibratedRun {
    nodes: 25,
    edges: 36,
    routed_connectors: 34,
    metrics: QualityMetrics {
        crossing_count: 26,
        bend_count: 29,
        total_path_length: 25712.890625,
    },
};

/// `fixtures/rls_heavy.sql` — module docs, "Calibrated values".
pub(super) const RLS_HEAVY_CALIBRATED: CalibratedRun = CalibratedRun {
    nodes: 13,
    edges: 16,
    routed_connectors: 16,
    metrics: QualityMetrics {
        crossing_count: 11,
        bend_count: 14,
        total_path_length: 8990.0,
    },
};

/// `fixtures/large.sql` — module docs, "Calibrated values".
pub(super) const LARGE_CALIBRATED: CalibratedRun = CalibratedRun {
    nodes: 207,
    edges: 184,
    routed_connectors: 174,
    metrics: QualityMetrics {
        crossing_count: 306,
        bend_count: 173,
        total_path_length: 212083.8059613063,
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    // --- accuracy: each hand-mirrored graph matches its own fixture -------
    //
    // A real check, not trust in the transcription above: each fixture's
    // node/edge counts are independently re-derived from the committed
    // `.sql` file in these tests' own doc comments, so a slipped transcription
    // in the `*_graph` functions above shows up as a test failure here.

    #[test]
    fn acme_graph_matches_the_fixtures_own_topology() {
        // fixtures/acme.sql: 13 tables (hr.departments, hr.employees,
        // inventory.{products,warehouses,stock}, sales.{customers,orders,
        // orders_2024,orders_2025,orders_default,order_items,promotions},
        // audit.change_log) + 2 views + 1 materialized view = 16 nodes; 10
        // REFERENCES clauses (module docs table).
        let graph = acme_graph();
        assert_eq!(graph.node_count(), 16);
        assert_eq!(graph.edge_count(), 10);
    }

    #[test]
    fn medium_graph_matches_the_fixtures_own_topology() {
        // fixtures/medium.sql: 5 people + 12 tracker + 5 billing = 22 tables
        // + 2 views + 1 materialized view = 25 nodes; 36 REFERENCES clauses.
        let graph = medium_graph();
        assert_eq!(graph.node_count(), 25);
        assert_eq!(graph.edge_count(), 36);
    }

    #[test]
    fn rls_heavy_graph_matches_the_fixtures_own_topology() {
        // fixtures/rls_heavy.sql: 12 tables + 1 view = 13 nodes; 16
        // REFERENCES clauses.
        let graph = rls_heavy_graph();
        assert_eq!(graph.node_count(), 13);
        assert_eq!(graph.edge_count(), 16);
    }

    #[test]
    fn large_graph_matches_the_fixtures_own_topology() {
        // fixtures/large.sql, independently verified against the generated
        // SQL's own substring counts by fixtures-generator's
        // tests/topology_matches_generated_sql.rs: 207 nodes, 184 edges.
        let graph = large_graph();
        assert_eq!(graph.node_count(), 207);
        assert_eq!(graph.edge_count(), 184);
    }

    // --- accuracy: exact edge endpoints and direction, not just counts ----
    //
    // The node/edge-count tests above would not catch a transposed
    // hand-mirrored edge (`add_edge(A, B)` written for a real FK `B -> A`):
    // the counts stay right, but the crossing/bend/path-length numbers a
    // real router derives from the wrong direction would be silently
    // wrong. These tests re-verify every edge's exact `(from, to)` pair
    // directly against each fixture's own `REFERENCES` clauses: acme and
    // rls_heavy (small enough to fully enumerate) get every edge; medium
    // gets every edge belonging to the fixture's own documented "Topology
    // map" features (module doc in fixtures/medium.sql) — the chain, both
    // fan-out hubs, both self-references, and the parallel-edge case.

    /// `graph`'s own edges as `(from, to)` qualified-name pairs, in
    /// recording order. Every calibration graph's [`id`] helper uses the
    /// qualified name as the node's [`EntityId`] value, so
    /// `EntityId::as_str` recovers it directly — no separate lookup table
    /// to keep in sync.
    fn edge_pairs(graph: &LayoutGraph) -> Vec<(&str, &str)> {
        graph
            .edges()
            .iter()
            .map(|edge| (edge.from().as_str(), edge.to().as_str()))
            .collect()
    }

    /// How many of `graph`'s own edges are exactly `(from, to)`. More than
    /// one is legitimate — [`LayoutGraph::add_edge`]'s own contract does
    /// not deduplicate, matching real PostgreSQL's own multiple-FK-
    /// constraints-between-the-same-pair case (`tracker.issue ->
    /// people.person` below, via both `assignee_id` and `reporter_id`) —
    /// so a plain "contains" check would not catch a dropped duplicate.
    fn count_edge(graph: &LayoutGraph, from: &str, to: &str) -> usize {
        edge_pairs(graph)
            .into_iter()
            .filter(|&pair| pair == (from, to))
            .count()
    }

    #[test]
    fn acme_graph_edges_match_the_fixtures_own_references_exactly() {
        // Every `REFERENCES` clause in fixtures/acme.sql, in the file's own
        // order, re-verified directly against the committed SQL — `from`
        // is always the table carrying the FK column, `to` the table it
        // references.
        let graph = acme_graph();
        assert_eq!(
            edge_pairs(&graph),
            vec![
                ("hr.employees", "hr.departments"), // department_id
                ("hr.departments", "hr.employees"), // head_id (closes the cycle)
                ("hr.employees", "hr.employees"),   // manager_id (self)
                ("inventory.stock", "inventory.products"),
                ("inventory.stock", "inventory.warehouses"),
                ("sales.customers", "hr.employees"), // account_manager (cross-schema)
                ("sales.orders", "sales.customers"),
                ("sales.order_items", "sales.orders"), // composite (order_id, order_date)
                ("sales.order_items", "inventory.products"), // cross-schema
                ("sales.promotions", "inventory.products"), // cross-schema
            ]
        );
    }

    #[test]
    fn rls_heavy_graph_edges_match_the_fixtures_own_references_exactly() {
        // Every `REFERENCES` clause in fixtures/rls_heavy.sql, in the
        // file's own order, re-verified directly against the committed SQL.
        let graph = rls_heavy_graph();
        assert_eq!(
            edge_pairs(&graph),
            vec![
                ("clinic.staff", "clinic.tenant"),
                ("clinic.patient", "clinic.tenant"),
                ("clinic.encounter", "clinic.patient"),
                ("clinic.encounter", "clinic.staff"),
                ("clinic.clinical_note", "clinic.encounter"),
                ("clinic.clinical_note", "clinic.staff"),
                ("clinic.prescription", "clinic.patient"),
                ("clinic.prescription", "clinic.staff"),
                ("clinic.invoice", "clinic.patient"),
                ("clinic.invoice", "clinic.encounter"),
                ("clinic.appointment", "clinic.patient"),
                ("clinic.appointment", "clinic.staff"),
                ("clinic.consent_form", "clinic.patient"),
                ("clinic.insurance_claim", "clinic.invoice"),
                ("clinic.lab_result", "clinic.encounter"),
                ("clinic.lab_result", "clinic.patient"),
            ]
        );
    }

    #[test]
    fn medium_graph_includes_the_fixtures_documented_topology_edges() {
        // fixtures/medium.sql's own "Topology map" module doc names four
        // features by name; this test re-verifies each one's exact edge(s)
        // directly against the committed SQL, rather than the full 36-edge
        // enumeration acme/rls_heavy get above (not needed to protect this
        // fixture's own documented design at its own scale).
        let graph = medium_graph();
        let pairs = edge_pairs(&graph);

        // Chain (4 tables / 3 links): workspace -> project -> issue ->
        // issue_comment.
        assert!(pairs.contains(&("tracker.project", "tracker.workspace")));
        assert!(pairs.contains(&("tracker.issue", "tracker.project")));
        assert!(pairs.contains(&("tracker.issue_comment", "tracker.issue")));

        // Fan-out hub 1: tracker.project's five children (its own edge
        // from tracker.issue is the chain assertion above; the other four
        // are here).
        assert!(pairs.contains(&("tracker.milestone", "tracker.project")));
        assert!(pairs.contains(&("tracker.label", "tracker.project")));
        assert!(pairs.contains(&("tracker.project_member", "tracker.project")));
        assert!(pairs.contains(&("tracker.webhook", "tracker.project")));

        // Fan-out hub 2: tracker.issue's five children (its own edge from
        // tracker.issue_comment is the chain assertion above; the other
        // four are here).
        assert!(pairs.contains(&("tracker.issue_label", "tracker.issue")));
        assert!(pairs.contains(&("tracker.issue_event", "tracker.issue")));
        assert!(pairs.contains(&("tracker.attachment", "tracker.issue")));
        assert!(pairs.contains(&("tracker.issue_watcher", "tracker.issue")));

        // Self-references (2).
        assert!(pairs.contains(&("people.team", "people.team"))); // parent_team_id
        assert!(pairs.contains(&("tracker.issue", "tracker.issue"))); // parent_issue_id

        // The documented parallel-edge case: tracker.issue -> people.person
        // via both assignee_id and reporter_id — a legitimate duplicate a
        // naive uniqueness check (e.g. a `HashSet` of pairs) would wrongly
        // collapse to one.
        assert_eq!(count_edge(&graph, "tracker.issue", "people.person"), 2);
    }

    // --- determinism: the same graph always calibrates to the same metrics

    #[test]
    fn acme_pipeline_is_deterministic() {
        let graph = acme_graph();
        assert_eq!(run_pipeline(&graph), run_pipeline(&graph));
    }

    #[test]
    fn medium_pipeline_is_deterministic() {
        let graph = medium_graph();
        assert_eq!(run_pipeline(&graph), run_pipeline(&graph));
    }

    #[test]
    fn rls_heavy_pipeline_is_deterministic() {
        let graph = rls_heavy_graph();
        assert_eq!(run_pipeline(&graph), run_pipeline(&graph));
    }

    #[test]
    fn large_pipeline_is_deterministic() {
        let graph = large_graph();
        assert_eq!(run_pipeline(&graph), run_pipeline(&graph));
    }

    // --- the calibration run itself: asserts a live run against the
    // --- frozen constants above, so the "Calibrated values" doc table can
    // --- never silently drift from what the shipped engines actually
    // --- produce. Still not a gate (task 16's own tolerance-based
    // --- regression harness is a different, still-unbuilt job) — this is
    // --- exact-equality self-verification of THIS task's own recorded
    // --- baseline against a live run on the same machine/toolchain within
    // --- one test, not a cross-platform/cross-change CI gate.

    #[test]
    fn calibration_run_matches_the_recorded_calibrated_values() {
        for (name, graph, calibrated) in [
            ("acme", acme_graph(), ACME_CALIBRATED),
            ("medium", medium_graph(), MEDIUM_CALIBRATED),
            ("rls_heavy", rls_heavy_graph(), RLS_HEAVY_CALIBRATED),
            ("large", large_graph(), LARGE_CALIBRATED),
        ] {
            assert_eq!(
                graph.node_count(),
                calibrated.nodes,
                "{name}: node count drifted from the recorded calibration"
            );
            assert_eq!(
                graph.edge_count(),
                calibrated.edges,
                "{name}: edge count drifted from the recorded calibration"
            );

            let (routed_count, metrics) = run_pipeline(&graph);
            println!(
                "{name}: nodes={} edges={} routed_connectors={routed_count} crossings={} \
                 bends={} total_path_length={}",
                graph.node_count(),
                graph.edge_count(),
                metrics.crossing_count,
                metrics.bend_count,
                metrics.total_path_length,
            );
            assert_eq!(
                routed_count, calibrated.routed_connectors,
                "{name}: routed connector count drifted from the recorded calibration"
            );
            assert_eq!(
                metrics, calibrated.metrics,
                "{name}: quality metrics drifted from the recorded calibration"
            );
        }
    }
}
