//! Pure Rust logic behind the diagram canvas bridges (`specs/diagram-layout/tasks.md`
//! task 19: "canvas — table scene-graph items + connector geometry
//! rendering"): converts a [`LayoutGraph`] into the row shapes
//! `crate::diagram_table_model`/`crate::diagram_connector_model` expose to
//! QML, and the off-thread compute path that produces them via
//! `crate::layout_jobs::LayoutJobRunner` (`specs/diagram-layout/tasks.md`
//! task 18). Mirrors `crate::workspace_model_state`/`crate::view_model`'s
//! own shape and rationale (docs/standards/TESTING.md: "logic lives in Rust
//! view-models per CXX-QT.md") — no `cxx-qt`/Qt dependency anywhere in this
//! file except [`LayoutJobSubmitter`]'s own use of
//! [`pg_schema_core::ports::CancellationHandle`] (a plain, `cxx-qt`-free
//! `core` port type already reused across crate boundaries the same way,
//! `crates/app/src/layout_jobs.rs`'s own `LayoutJobRunner::submit`).
//!
//! ## The two model shapes: why a flat row list for each, mirroring
//! ## `DefinitionsModel`
//!
//! [`TableNodeRow`] and [`ConnectorRow`] are both flat, bounded-size row
//! lists — one row per table/view/materialized-view node, one row per
//! routed FK connector — exposed as ordinary `QAbstractListModel`s
//! (`crate::diagram_table_model::qobject::DiagramTableModel`,
//! `crate::diagram_connector_model::qobject::DiagramConnectorModel`),
//! exactly [`crate::definitions_model`]'s own established `QAbstractListModel`
//! precedent applied twice. A schema diagram's own node/connector counts are
//! bounded by the same "a few hundred at most" scale
//! `crate::workspace_model_state`'s own module doc already argues for the
//! entity tree (this feature's own performance target is a ~200-table
//! schema, `specs/diagram-layout/tasks.md` tasks 15-17), so — unlike the
//! entity tree, which chose a flat `QAbstractListModel` specifically as a
//! *workaround* for this workspace's `cxx-qt` 0.9.1 pin lacking
//! `QAbstractItemModel::createIndex` (`crate::workspace_model_state`'s own
//! "Data-shape decision" section) — a flat model here is not a workaround at
//! all: a table/connector diagram has no inherent tree structure to begin
//! with, so `QAbstractListModel` is simply the right, direct shape, not a
//! substitute for a `QAbstractItemModel` this crate cannot build.
//!
//! Two separate models, not one combined one, because QML needs to bind two
//! independent `Repeater`s over two independently-shaped row kinds (a
//! table's own `x`/`y`/`width`/`height`/`label`, a connector's own
//! `sourceId`/`targetId`/`points`/`fallback`) — forcing both into one
//! `QAbstractListModel` would need a `rowKind` discriminant column and a
//! delegate `Loader` switching component per row, exactly the complexity
//! `crate::workspace_model_state`'s own flattened entity tree accepts
//! *because* it has genuine parent/child structure to flatten. A diagram's
//! table set and connector set have no such relationship to each other (a
//! connector is not a "child" of a table) — two independent models is the
//! simpler, more direct shape here, not a complexity trade-off.
//!
//! ## Deliberately no viewport culling — deferred to task 21
//!
//! [`DiagramLayoutOutcome`] carries the *entire* computed node/connector set
//! for one schema diagram; nothing in this module (or the QML this feeds,
//! `crates/ui/qml/DiagramCanvas.qml`) restricts what it returns to whatever
//! is currently visible in a viewport. `specs/diagram-layout/tasks.md` task
//! 21 is explicitly titled "viewport-based progressive rendering for large
//! schemas" and sits *after* this task in the task list — this feature's
//! own established sequencing convention (see e.g.
//! `crate::workspace_model_state`'s own "cheap at this feature's own scale"
//! note, and `crates/app/src/layout_jobs.rs`'s own "What 'apply-when-ready'
//! means at this task's own scope" section) is to build the *correct*
//! rendering first and optimize for scale only once a later, dedicated task
//! owns that concern. `crates/ui/qml/DiagramCanvas.qml`'s own `Repeater`s
//! therefore iterate the full row lists unconditionally — a deliberate,
//! documented scope boundary, not an oversight: task 21 is expected to
//! either cull this module's own output before it reaches the models, or
//! replace the `Repeater`s with a virtualized view, without this module's
//! own row shapes needing to change.
//!
//! ## Explicit ruling: `Repeater` here does not violate QT-QML.md's
//! ## "never `Repeater` over unbounded data" rule
//!
//! `docs/standards/QT-QML.md`'s Performance section reads "Large
//! lists/trees (entity tree, data browsing) use model/view (`ListView`,
//! `TreeView` ...) — never `Repeater` over unbounded data." That rule is
//! scoped to *lists/trees*: linear or hierarchical data with a natural
//! `ListView`/`TreeView` presentation, where a virtualized model/view
//! reduces instantiated delegates to whatever the viewport shows. A schema
//! diagram is neither — it is an arbitrary 2D spatial layout, where every
//! node's own `x`/`y` (this module's own computed [`TableNodeRow`] fields)
//! places it independently of any linear order, and a connector's own
//! polyline spans two arbitrary nodes. Neither `ListView` nor `TreeView` can
//! represent that shape at all, virtualized or not; `Repeater` (over a
//! plain `QAbstractListModel`, exactly what this module's two model states
//! already expose) is the correct, only-viable Qt Quick primitive for
//! rendering it, not a shortcut around the rule. The rule's actual
//! performance concern — instantiating a delegate for every row regardless
//! of what is currently visible — is real at this feature's own ~200-table
//! scale, but its mitigation is viewport-based culling
//! (`specs/diagram-layout/tasks.md` task 21, "Deliberately no viewport
//! culling" section above), not swapping `Repeater` for a list/tree view
//! type that cannot express spatial placement in the first place.
//!
//! ## A nominal, uniform node footprint — not real column-count sizing
//!
//! The routing engine ([`pg_schema_core::layout::build_visibility_graph`])
//! needs *some* rectangle per node to route connectors around; this
//! feature's own placement engine already established the precedent for
//! *why* a nominal, uniform size is the right choice at this layer:
//! `crates/core/src/layout/placement.rs`'s own module doc states plainly
//! that placement "spaces nodes uniformly and the canvas/routing layer
//! refines against real table widths later." This module *is* that
//! canvas/routing layer, and "later" has not arrived yet — sizing a table's
//! box by its real column count or rendered text metrics is a reasonable
//! future refinement (most naturally a QML-side `implicitWidth`/
//! `implicitHeight` computed from a `Text` item's own font metrics, fed back
//! into a re-route — which is exactly the kind of live, drag-adjacent
//! re-layout task 20 owns), not this task's own scope. [`NODE_WIDTH`]/
//! [`NODE_HEIGHT`] are therefore fixed, documented constants applied
//! identically to every node, matching [`crate::diagram_table_model`]'s own
//! `width`/`height` roles exactly.
//!
//! ## Wiring [`LayoutJobRunner`](crate::layout_jobs) in — the crate-boundary
//! ## design fork
//!
//! `crates/app/src/layout_jobs.rs`'s own module doc anticipates this task
//! calling `LayoutJobRunner::submit` directly ("a future `ui`-layer bridge
//! (task 19) can clone a reference into its own `configure(...)` call the
//! same way `ImportWizardBridge::configure` already receives
//! `Arc::clone(&composition.introspector)`"). Read literally that would mean
//! this crate names `crate::layout_jobs::LayoutJobRunner`'s own concrete
//! type — but `LayoutJobRunner` lives in `crates/app`, and `crates/app`
//! already depends on `ui` (`crates/app/Cargo.toml`: `ui = { path =
//! "../ui" }`); the reverse dependency this reading would require
//! (`crates/ui` naming an `app`-crate type) is a hard Cargo cycle, not a
//! style choice, so it cannot be what actually gets built. Unlike
//! `Arc::clone(&composition.introspector)` — which type-checks because
//! `Introspector` is a *trait* defined in `pg_schema_core::ports`, and
//! `composition.introspector` is stored and passed as `Arc<dyn
//! Introspector>`, never as the concrete `adapter_pg::PgIntrospector` `ui`
//! could not otherwise name — `LayoutJobRunner::submit` has no such
//! port-trait indirection today: it is a concrete `app`-crate struct with a
//! generic inherent method, built deliberately outside the port/adapter
//! pattern (`layout_jobs.rs`'s own doc: "Not a port trait object... this is
//! app-internal plumbing over an already-concrete, always-real dependency,
//! not a boundary crossing `pg_schema_core::ports` exists to abstract").
//!
//! [`LayoutJobSubmitter`] resolves this without inventing a new named port
//! in `pg_schema_core::ports` (a heavier, more architecturally-visible
//! change than this task's own scope warrants, and one no ADR asks for):
//! it is a plain, boxed `Fn` closure type over exactly the two boundary
//! types `LayoutJobRunner::submit<T, F>` already uses generically —
//! `Box<dyn FnOnce() -> DiagramLayoutOutcome + Send>` (which itself
//! implements `FnOnce() -> DiagramLayoutOutcome`, satisfying `submit`'s own
//! `F: FnOnce() -> T + Send + 'static` bound directly) and `Box<dyn
//! FnOnce(DiagramLayoutOutcome) + Send>`, returning the exact
//! `Box<dyn CancellationHandle>` `submit` already returns. `crates/app`'s
//! own composition-root code (the one place both `LayoutJobRunner` and
//! `ui`'s new bridge types are simultaneously nameable) is where a real
//! `Arc<LayoutJobRunner>` gets wrapped into this shape —
//! `move |compute, on_complete| layout_jobs.submit(compute, on_complete)`
//! — and handed into [`crate::diagram_layout_controller`]'s own `configure`.
//! [`submit_layout_job`] below is [`LayoutJobRunner::submit`]'s actual,
//! genuine first real consumer: it builds the exact CPU-bound `compute`
//! closure ([`compute_layout`], over a cloned [`LayoutGraph`]) and hands it,
//! alongside the caller's own `on_outcome` callback, straight to whatever
//! [`LayoutJobSubmitter`] the controller was configured with — proven, with
//! the *real* `LayoutJobRunner`, by `crates/app/src/composition.rs`'s own
//! `layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job`
//! test (this task's counterpart to that file's existing task-18 wiring
//! proof).
//!
//! `crate::diagram_layout_controller::qobject::DiagramLayoutController::load_graph`
//! is a thin wrapper over [`submit_layout_job`]: it supplies an `on_outcome`
//! closure that does nothing but `CxxQtThread::queue(...)` the outcome's two
//! halves onto the sibling `DiagramTableModel`/`DiagramConnectorModel`
//! bridges (mirroring `crate::import_wizard`'s own "Thread marshaling"
//! discipline verbatim) — the Qt-thread marshaling itself is deliberately
//! kept out of this pure module, exactly like every other bridge/state-layer
//! split in this crate.
//!
//! ## Task 20: incremental drag re-route, and why the "current arrangement"
//! ## round-trips through [`DiagramLayoutOutcome`]'s own rows rather than
//! ## crossing [`LayoutJobSubmitter`]'s boundary directly
//!
//! `specs/diagram-layout/tasks.md` task 20 ("pan/zoom/drag interaction with
//! live re-route") needs an *incremental* counterpart to [`compute_layout`]:
//! given the diagram's already-computed arrangement and one dragged node's
//! live position, recompute only the connectors
//! [`pg_schema_core::layout::reroute_incremental`]'s own `NodeChange::Moved`
//! invalidates, over the current [`Placement`] with that one node's position
//! replaced — never a from-scratch [`place_packed`]/whole-set re-route. That
//! needs the two engine-level types [`compute_layout`] builds and discards
//! internally, [`Placement`] and [`RoutedConnectorSet`], to survive *between*
//! jobs as the next drag's own starting point — [`DiagramLayoutArrangement`]
//! bundles them for exactly that purpose, retained by
//! `crate::diagram_layout_controller` alongside the cloned [`LayoutGraph`]
//! a drag also needs (node set, labels, edge topology — unchanged by a
//! drag, since only positions move).
//!
//! [`LayoutJobSubmitter`]'s own closure shape is fixed to `T =
//! DiagramLayoutOutcome` (module doc above, "Wiring `LayoutJobRunner` in") —
//! it cannot also carry a [`DiagramLayoutArrangement`] across the job
//! boundary without widening that already-settled seam for a second,
//! task-20-only payload shape, a heavier change than reusing what already
//! crosses it. [`compute_drag_reroute`] therefore returns a plain
//! [`DiagramLayoutOutcome`] — [`submit_drag_reroute_job`] slots directly into
//! [`LayoutJobSubmitter`] unchanged — and [`arrangement_from_outcome`]
//! reconstructs the next [`DiagramLayoutArrangement`] from that outcome's own
//! rows, losslessly (its own doc has the full round-trip argument), on
//! whichever side of the job boundary actually needs it next
//! (`crate::diagram_layout_controller`, once a job's result has been applied
//! to the sibling models). [`compute_layout_with_arrangement`] composes
//! [`compute_layout`] and [`arrangement_from_outcome`] the same way, so
//! `load_graph`'s own first arrangement is built by the identical, already-
//! tested round-trip rather than a second, hand-rolled derivation.
//!
//! ## Throttling and the in-memory-only persistence scope
//!
//! This module's own new functions ([`compute_drag_reroute`],
//! [`submit_drag_reroute_job`]) do not themselves decide *how often* a drag
//! submits a job, or *where* the user-owned marker/final position get
//! recorded — both are `crate::diagram_layout_controller`'s own concern
//! (its module doc has the full throttling/coalescing design and the
//! explicit in-memory-only scope boundary). What this module fixes is only
//! the *shape* of one incremental step: given a baseline and a live
//! position, produce the real, correct recomputed outcome — however often,
//! and by whichever caller, that step ends up invoked.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use pg_schema_core::layout::{
    ConnectorKey, ConnectorPath, LayoutGraph, NodeChange, NodeSize, Placement, Point, Position,
    RoutedConnector, RoutedConnectorSet, build_visibility_graph, place_packed, reroute_incremental,
};
use pg_schema_core::model::EntityId;
use pg_schema_core::ports::CancellationHandle;

/// The uniform table-box width every node is given for routing/rendering
/// purposes — module doc's "A nominal, uniform node footprint" section.
pub const NODE_WIDTH: f64 = 200.0;
/// The uniform table-box height every node is given — same rationale as
/// [`NODE_WIDTH`].
pub const NODE_HEIGHT: f64 = 80.0;

/// One table/view/materialized-view node, ready for
/// `crate::diagram_table_model::qobject::DiagramTableModel` to expose as one
/// row. `node_id` matches `docs/reference/model-files.md`'s Node position
/// `nodeId` field (the entity's own merge identity); `label` is the node's
/// own `schema.object` qualified name, verbatim — raw catalog data, not
/// app-authored prose, the same category `crate::workspace_model_state`'s
/// own `TreeRow::text` field already documents, so it is never routed
/// through `tr(...)` (`crates/ui/tests/i18n_no_literal_strings_lint.rs`'s
/// own `ALLOWLIST` records `DiagramCanvas.qml`'s `text` binding on exactly
/// this basis).
#[derive(Debug, Clone, PartialEq)]
pub struct TableNodeRow {
    pub node_id: String,
    pub label: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// One routed FK connector, ready for
/// `crate::diagram_connector_model::qobject::DiagramConnectorModel` to
/// expose as one row. `points` is the connector's own right-angle polyline,
/// in the same logical-unit coordinate space as [`TableNodeRow::x`]/`y`
/// (`pg_schema_core::layout::ConnectorPath`'s own convention); `fallback`
/// mirrors [`pg_schema_core::layout::RoutedConnector::is_fallback`] — an
/// overlap-allowed shortest path for a fully enclosed endpoint (spec.md's
/// Orthogonal routing engine exception), so a future QML revision can style
/// it differently (`crates/ui/qml/DiagramCanvas.qml` colors it distinctly
/// today).
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorRow {
    pub source_id: String,
    pub target_id: String,
    pub points: Vec<(f64, f64)>,
    pub fallback: bool,
}

/// The full result of one layout computation — [`compute_layout`]'s own
/// return type and [`crate::diagram_layout_controller::qobject::DiagramLayoutController::load_graph`]'s
/// `on_complete` payload (module doc's "Wiring `LayoutJobRunner` in"
/// section). Plain data, `Send`-safe by construction (every field is a
/// `String`/`f64`/`bool`/`Vec` of those), so it crosses
/// `crate::layout_jobs::LayoutJobRunner::submit`'s worker-thread boundary
/// with no further conversion needed at either end.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiagramLayoutOutcome {
    pub tables: Vec<TableNodeRow>,
    pub connectors: Vec<ConnectorRow>,
}

/// The off-thread compute step itself — the exact CPU-bound closure body
/// [`submit_layout_job`] hands to a [`LayoutJobSubmitter`]. Runs the full
/// placement + routing pipeline over `graph` from scratch (every node is
/// treated as newly added — this task's own scope is an initial layout, not
/// an incremental re-route, which is task 20's live-drag concern): Sugiyama
/// packed placement ([`place_packed`]), a uniform-footprint visibility graph
/// ([`build_visibility_graph`], module doc's "nominal, uniform node
/// footprint" section), then routes every FK edge from an empty prior set
/// ([`reroute_incremental`] — reused rather than the lower-level
/// `route_connector_or_fallback` loop directly, since it already composes
/// routing with task 9's whole-set nudging pass, exactly what an initial
/// layout needs). An empty `graph` yields an empty [`DiagramLayoutOutcome`]
/// (never an error) — [`place_packed`]'s and [`reroute_incremental`]'s own
/// empty-input behavior already guarantees this; no extra empty-case
/// handling is needed here.
pub fn compute_layout(graph: &LayoutGraph) -> DiagramLayoutOutcome {
    let placement = place_packed(graph);

    let sizes = node_sizes(graph);
    let visibility_graph = build_visibility_graph(&placement, &sizes);

    let desired = desired_connector_keys(graph);
    let changes: Vec<NodeChange> = graph
        .nodes()
        .iter()
        .map(|node| NodeChange::Added(node.id().clone()))
        .collect();
    let routes = reroute_incremental(
        &desired,
        &RoutedConnectorSet::new(),
        &visibility_graph,
        &changes,
    );

    outcome_from(graph, &placement, &routes)
}

/// One [`ConnectorKey`] per distinct `(from, to)` pair in `graph`'s own edge
/// set, deduplicated: `pg_schema_core::layout::LayoutGraph::add_edge`
/// deliberately does not deduplicate (real PostgreSQL allows more than one
/// FK constraint between the same pair of tables), but every such pair
/// "would route identically anyway" (`crates/core/src/layout/invalidation.rs`'s
/// own module doc, "Connector identity" section) — routing the same pair
/// twice would only waste an A* search, never change the rendered result,
/// since [`RoutedConnectorSet`] is itself keyed by [`ConnectorKey`] and a
/// second `desired` entry for the same key simply overwrites the first in
/// [`reroute_incremental`]'s own output map.
/// The uniform-footprint size map every node in `graph` gets for
/// routing/rendering purposes (module doc's "A nominal, uniform node
/// footprint" section) — factored out of [`compute_layout`] so
/// [`compute_drag_reroute`] builds the identical map rather than a second,
/// drifting copy of the same one-line collect.
fn node_sizes(graph: &LayoutGraph) -> BTreeMap<EntityId, NodeSize> {
    graph
        .nodes()
        .iter()
        .map(|node| (node.id().clone(), NodeSize::new(NODE_WIDTH, NODE_HEIGHT)))
        .collect()
}

fn desired_connector_keys(graph: &LayoutGraph) -> Vec<ConnectorKey> {
    let mut seen: BTreeSet<(EntityId, EntityId)> = BTreeSet::new();
    let mut desired = Vec::new();
    for edge in graph.edges() {
        let pair = (edge.from().clone(), edge.to().clone());
        if seen.insert(pair) {
            desired.push(ConnectorKey::new(edge.from().clone(), edge.to().clone()));
        }
    }
    desired
}

/// Converts a finished [`Placement`]/[`RoutedConnectorSet`] pair into the
/// two row lists [`DiagramLayoutOutcome`] carries. A node absent from
/// `placement` (never happens through [`compute_layout`]'s own call to
/// [`place_packed`], which places every node `graph` carries — defensive
/// only) is skipped rather than panicking, matching this crate's own
/// "fail-safe, not fail-closed" convention for a caller-side invariant this
/// module cannot itself enforce
/// (`crate::definitions_model::tls_mode_from_i32`'s own identical stance).
/// Self-referencing FK connectors (`source == target`) never appear:
/// `pg_schema_core::layout`'s own routing has no self-loop path — proven by
/// `crates/core/src/layout/invalidation.rs`'s own
/// `a_self_connector_in_the_desired_set_is_simply_absent` test, which
/// exercises exactly the same [`reroute_incremental`] entry point this
/// function calls above — an accepted, upstream gap this module does not
/// paper over, not a bug introduced here.
fn outcome_from(
    graph: &LayoutGraph,
    placement: &Placement,
    routes: &RoutedConnectorSet,
) -> DiagramLayoutOutcome {
    let tables = graph
        .nodes()
        .iter()
        .filter_map(|node| {
            let position = placement.position_of(node.id())?;
            Some(TableNodeRow {
                node_id: node.id().as_str().to_string(),
                label: node.qualified_name().to_string(),
                x: position.x,
                y: position.y,
                width: NODE_WIDTH,
                height: NODE_HEIGHT,
            })
        })
        .collect();

    let connectors = routes
        .iter()
        .map(|(key, connector)| ConnectorRow {
            source_id: key.source().as_str().to_string(),
            target_id: key.target().as_str().to_string(),
            points: connector
                .path()
                .points()
                .iter()
                .map(|point| (point.x, point.y))
                .collect(),
            fallback: connector.is_fallback(),
        })
        .collect();

    DiagramLayoutOutcome { tables, connectors }
}

/// Submits a [`LayoutGraph`] for off-thread computation through `submit`
/// (module doc's "Wiring `LayoutJobRunner` in" section): builds the
/// [`compute_layout`] closure over a clone of `graph` (`LayoutGraph`
/// derives `Clone`, `crates/core/src/layout/graph.rs`) and hands it,
/// alongside `on_outcome`, straight to `submit` — this function performs no
/// Qt-thread marshaling itself (`crate::diagram_layout_controller`'s own
/// `load_graph` supplies an `on_outcome` that does that); it is pure
/// wiring, testable with a fake [`LayoutJobSubmitter`] exactly like
/// `crate::import_wizard_state`'s own port-facing methods are tested with
/// fakes rather than a real adapter.
pub fn submit_layout_job(
    submit: &LayoutJobSubmitter,
    graph: LayoutGraph,
    on_outcome: Box<dyn FnOnce(DiagramLayoutOutcome) + Send>,
) -> Box<dyn CancellationHandle> {
    submit(Box::new(move || compute_layout(&graph)), on_outcome)
}

/// The boundary shape [`crate::diagram_layout_controller`] depends on to
/// reach `crate::layout_jobs::LayoutJobRunner::submit` without this crate
/// naming that `app`-crate type directly (module doc's "Wiring
/// `LayoutJobRunner` in" section has the full crate-boundary rationale).
/// `Arc<dyn Fn(...) + Send + Sync>` rather than a named trait: this is a
/// single, concrete injection point with one real implementer
/// (`crates/app/src/composition.rs` wraps the real `LayoutJobRunner`) and
/// one fake implementer (this module's own tests), which does not carry its
/// weight as a new named `pg_schema_core::ports` trait — introducing one
/// would be a heavier, more architecturally-visible change than this task's
/// own scope warrants, and no ADR asks for it (YAGNI, mirroring
/// `crates/app/src/layout_jobs.rs`'s own "Which background runtime this
/// reuses" section's identical bias against speculative abstraction ahead
/// of a second real need).
pub type LayoutJobSubmitter = Arc<
    dyn Fn(
            Box<dyn FnOnce() -> DiagramLayoutOutcome + Send>,
            Box<dyn FnOnce(DiagramLayoutOutcome) + Send>,
        ) -> Box<dyn CancellationHandle>
        + Send
        + Sync,
>;

// --- Task 20: incremental drag re-route (module doc's own "Task 20" section) -

/// The engine-level "current arrangement" behind one already-computed
/// diagram layout: [`Placement`] and [`RoutedConnectorSet`], the two engine
/// types a live table drag needs as its own starting point to incrementally
/// re-route around a node's new position, rather than re-running
/// [`place_packed`]/a whole-graph [`reroute_incremental`] pass from scratch
/// (module doc's "Task 20" section has the full design). Retained by
/// `crate::diagram_layout_controller` between jobs — set once a computed
/// result has been applied to the sibling models — never persisted, never
/// exposed to QML.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiagramLayoutArrangement {
    placement: Placement,
    routes: RoutedConnectorSet,
}

impl DiagramLayoutArrangement {
    /// The arrangement's own node positions — every drag's own starting
    /// point, one entry swapped for the dragged node's live position
    /// ([`compute_drag_reroute`]).
    pub fn placement(&self) -> &Placement {
        &self.placement
    }

    /// The arrangement's own last-known routed connectors —
    /// [`reroute_incremental`]'s own `previous` argument for the next
    /// incremental re-route.
    pub fn routes(&self) -> &RoutedConnectorSet {
        &self.routes
    }
}

/// [`compute_layout`]'s own full pipeline, additionally returning the
/// [`DiagramLayoutArrangement`] a later table drag needs as its own
/// baseline — module doc's "Task 20" section. Composes [`compute_layout`]
/// and [`arrangement_from_outcome`] rather than re-deriving the pipeline a
/// second time (DRY): the latter reconstructs the identical
/// [`Placement`]/[`RoutedConnectorSet`] losslessly from the already-computed
/// [`DiagramLayoutOutcome`]'s own rows.
pub fn compute_layout_with_arrangement(
    graph: &LayoutGraph,
) -> (DiagramLayoutOutcome, DiagramLayoutArrangement) {
    let outcome = compute_layout(graph);
    let arrangement = arrangement_from_outcome(&outcome);
    (outcome, arrangement)
}

/// Reconstructs a [`DiagramLayoutArrangement`] from an already-computed
/// [`DiagramLayoutOutcome`] — module doc's "Task 20" section has the full
/// "why round-trip through the outcome's own rows, rather than threading the
/// engine types across [`LayoutJobSubmitter`]'s boundary" rationale.
/// Lossless: every [`TableNodeRow`]'s own `node_id`/`x`/`y` round-trips to
/// exactly the [`Position`] that produced it, and every [`ConnectorRow`]'s
/// own `points`/`fallback` round-trips to exactly the [`RoutedConnector`]
/// variant [`outcome_from`] read them from — the `fallback` flag alone
/// distinguishes [`RoutedConnector::Routed`] from
/// [`RoutedConnector::Fallback`] (`crate::diagram_connector_model`'s own
/// "Encoding a connector's polyline" section documents the identical
/// round-trip at the QML boundary). `node_id`/`source_id`/`target_id` are
/// re-parsed via `EntityId::new` — infallible in practice, since every row's
/// own id string was itself produced from a valid [`EntityId`] by
/// [`outcome_from`]; the `.expect(...)` below documents that invariant
/// rather than threading a `Result` through call sites that can never
/// actually see the error arm.
pub fn arrangement_from_outcome(outcome: &DiagramLayoutOutcome) -> DiagramLayoutArrangement {
    let placement = Placement::from_positions(outcome.tables.iter().map(|row| {
        let id = EntityId::new(row.node_id.clone()).expect(
            "a TableNodeRow's own node_id was already produced from a valid EntityId \
             (outcome_from)",
        );
        (id, Position::new(row.x, row.y))
    }));

    let routes: RoutedConnectorSet = outcome
        .connectors
        .iter()
        .map(|row| {
            let source = EntityId::new(row.source_id.clone()).expect(
                "a ConnectorRow's own source_id was already produced from a valid EntityId \
                 (outcome_from)",
            );
            let target = EntityId::new(row.target_id.clone()).expect(
                "a ConnectorRow's own target_id was already produced from a valid EntityId \
                 (outcome_from)",
            );
            let path =
                ConnectorPath::new(row.points.iter().map(|&(x, y)| Point::new(x, y)).collect());
            let connector = if row.fallback {
                RoutedConnector::Fallback(path)
            } else {
                RoutedConnector::Routed(path)
            };
            (ConnectorKey::new(source, target), connector)
        })
        .collect();

    DiagramLayoutArrangement { placement, routes }
}

/// The incremental analogue of [`compute_layout`] a live table drag needs
/// (module doc's "Task 20" section): starts from `arrangement`'s own frozen
/// [`Placement`]/[`RoutedConnectorSet`] baseline, replaces `dragged`'s own
/// position with `new_position`, rebuilds the visibility graph against the
/// result, and re-routes only the connectors a single [`NodeChange::Moved`]
/// invalidates ([`reroute_incremental`]'s own "affected by the change" rule,
/// `crates/core/src/layout/invalidation.rs`) — never a from-scratch
/// [`place_packed`] or whole-set re-route. `graph`'s own node set/labels and
/// [`desired_connector_keys`] are unchanged by a drag (only positions move,
/// no edge is added or removed), so both are simply re-derived from `graph`
/// exactly like [`compute_layout`] itself does.
///
/// `dragged` absent from `arrangement`'s own placement — a caller-side
/// invariant this module cannot itself enforce, and should never happen
/// through the one real caller (`crate::diagram_layout_controller`, which
/// only ever names a node id a prior [`compute_layout_with_arrangement`]/
/// [`compute_drag_reroute`] call itself already placed) — is a silent
/// no-op: [`Placement::iter`] only yields entries already present, so the
/// dragged node simply keeps whatever position `arrangement` already had
/// for it (none, if it was never placed), mirroring [`outcome_from`]'s own
/// "fail-safe, not fail-closed" stance for the same class of caller-side
/// invariant.
///
/// Unconditionally rebuilds the visibility graph on every call — this is a
/// real, currently unmeasured per-drag-tick cost at this feature's own
/// scale, since [`crate::diagram_layout_controller`] calls this on every
/// live tick and on commit; see that module's own "Known limitation,
/// deferred to task 23" section for the full accounting (also covering the
/// separate per-tick clone cost on the calling side) rather than repeating
/// it here.
pub fn compute_drag_reroute(
    graph: &LayoutGraph,
    arrangement: &DiagramLayoutArrangement,
    dragged: &EntityId,
    new_position: Position,
) -> DiagramLayoutOutcome {
    let updated_positions = arrangement.placement.iter().map(|(id, position)| {
        let position = if id == dragged {
            new_position
        } else {
            *position
        };
        (id.clone(), position)
    });
    let updated_placement = Placement::from_positions(updated_positions);

    let sizes = node_sizes(graph);
    let visibility_graph = build_visibility_graph(&updated_placement, &sizes);

    let desired = desired_connector_keys(graph);
    let changes = vec![NodeChange::Moved(dragged.clone())];
    let routes = reroute_incremental(&desired, &arrangement.routes, &visibility_graph, &changes);

    outcome_from(graph, &updated_placement, &routes)
}

/// Submits [`compute_drag_reroute`] for off-thread computation through
/// `submit` — the incremental analogue of [`submit_layout_job`], module
/// doc's "Task 20" section. `graph`/`arrangement`/`dragged` are captured by
/// value into the compute closure so this function, like
/// [`submit_layout_job`], performs no Qt-thread marshaling of its own; the
/// caller's `on_outcome` does that (`crate::diagram_layout_controller`'s own
/// `drag_table`/`commit_table_drag`).
pub fn submit_drag_reroute_job(
    submit: &LayoutJobSubmitter,
    graph: LayoutGraph,
    arrangement: DiagramLayoutArrangement,
    dragged: EntityId,
    new_position: Position,
    on_outcome: Box<dyn FnOnce(DiagramLayoutOutcome) + Send>,
) -> Box<dyn CancellationHandle> {
    submit(
        Box::new(move || compute_drag_reroute(&graph, &arrangement, &dragged, new_position)),
        on_outcome,
    )
}

/// The pure row-storage layer behind
/// `crate::diagram_table_model::qobject::DiagramTableModel` — mirrors
/// `crate::workspace_model_state::WorkspaceModelState`'s own
/// `rows`/`row_count`/`row` shape exactly, applied to [`TableNodeRow`]
/// instead of a flattened tree.
#[derive(Debug, Default)]
pub struct TableNodeModelState {
    rows: Vec<TableNodeRow>,
}

impl TableNodeModelState {
    /// Replaces every row wholesale — the bridge's own `setRows` always
    /// brackets this with `beginResetModel`/`endResetModel`
    /// (`crate::diagram_table_model`'s own doc).
    pub fn set_rows(&mut self, rows: Vec<TableNodeRow>) {
        self.rows = rows;
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn row(&self, index: usize) -> Option<&TableNodeRow> {
        self.rows.get(index)
    }
}

/// The pure row-storage layer behind
/// `crate::diagram_connector_model::qobject::DiagramConnectorModel` —
/// mirrors [`TableNodeModelState`] exactly, applied to [`ConnectorRow`].
#[derive(Debug, Default)]
pub struct ConnectorModelState {
    rows: Vec<ConnectorRow>,
}

impl ConnectorModelState {
    pub fn set_rows(&mut self, rows: Vec<ConnectorRow>) {
        self.rows = rows;
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn row(&self, index: usize) -> Option<&ConnectorRow> {
        self.rows.get(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use pg_schema_core::layout::{LayoutNode, NodeKind};

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn graph_with(nodes: &[(&str, &str)], edges: &[(&str, &str)]) -> LayoutGraph {
        let mut graph = LayoutGraph::new();
        for &(node_id, qualified_name) in nodes {
            graph
                .add_node(LayoutNode::new(
                    id(node_id),
                    qualified_name,
                    NodeKind::Table,
                ))
                .unwrap();
        }
        for &(from, to) in edges {
            graph.add_edge(id(from), id(to)).unwrap();
        }
        graph
    }

    // --- compute_layout ----------------------------------------------------

    mod compute_layout_tests {
        use super::*;

        #[test]
        fn an_empty_graph_yields_an_empty_outcome() {
            let outcome = compute_layout(&LayoutGraph::new());
            assert!(outcome.tables.is_empty());
            assert!(outcome.connectors.is_empty());
        }

        #[test]
        fn every_node_gets_a_table_row_with_its_own_qualified_name_as_label() {
            let graph = graph_with(
                &[
                    ("tbl_orders", "sales.orders"),
                    ("tbl_customers", "sales.customers"),
                ],
                &[("tbl_orders", "tbl_customers")],
            );

            let outcome = compute_layout(&graph);

            assert_eq!(outcome.tables.len(), 2);
            let orders = outcome
                .tables
                .iter()
                .find(|row| row.node_id == "tbl_orders")
                .expect("orders must have a row");
            assert_eq!(orders.label, "sales.orders");
            assert_eq!(orders.width, NODE_WIDTH);
            assert_eq!(orders.height, NODE_HEIGHT);
        }

        #[test]
        fn distinct_nodes_never_share_a_position() {
            // Mirrors crates/core/src/layout/placement.rs's own no-overlap
            // invariant, proven here through this module's own real
            // pipeline rather than assumed.
            let graph = graph_with(
                &[("a", "s.a"), ("b", "s.b"), ("c", "s.c")],
                &[("a", "b"), ("b", "c")],
            );

            let outcome = compute_layout(&graph);

            for (i, row_a) in outcome.tables.iter().enumerate() {
                for row_b in &outcome.tables[i + 1..] {
                    assert!(
                        row_a.x != row_b.x || row_a.y != row_b.y,
                        "{:?} and {:?} share a position",
                        row_a.node_id,
                        row_b.node_id
                    );
                }
            }
        }

        #[test]
        fn a_real_fk_edge_produces_a_right_angle_connector_row() {
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);

            let outcome = compute_layout(&graph);

            assert_eq!(outcome.connectors.len(), 1);
            let connector = &outcome.connectors[0];
            assert_eq!(connector.source_id, "a");
            assert_eq!(connector.target_id, "b");
            assert!(
                connector.points.len() >= 2,
                "a routed connector must carry at least two points"
            );
            // Every consecutive pair is axis-aligned (right-angle routing,
            // ADR-010) — either the x or the y coordinate is unchanged.
            for pair in connector.points.windows(2) {
                let (x1, y1) = pair[0];
                let (x2, y2) = pair[1];
                assert!(
                    x1 == x2 || y1 == y2,
                    "segment {:?}-{:?} is not axis-aligned",
                    pair[0],
                    pair[1]
                );
            }
        }

        #[test]
        fn matches_a_direct_pipeline_call_exactly() {
            // The same real pipeline call layout_jobs.rs's own tests use as
            // their own correctness oracle ("delivers the same real X a
            // direct call would") — proving compute_layout is not a
            // reimplementation with its own drift, just this module's own
            // wiring of the same, already-tested engine entry points.
            let graph = graph_with(
                &[("a", "s.a"), ("b", "s.b"), ("c", "s.c")],
                &[("a", "b"), ("b", "c"), ("c", "a")],
            );

            let placement = place_packed(&graph);
            let sizes: BTreeMap<EntityId, NodeSize> = graph
                .nodes()
                .iter()
                .map(|node| (node.id().clone(), NodeSize::new(NODE_WIDTH, NODE_HEIGHT)))
                .collect();
            let visibility_graph = build_visibility_graph(&placement, &sizes);
            let desired = desired_connector_keys(&graph);
            let changes: Vec<NodeChange> = graph
                .nodes()
                .iter()
                .map(|node| NodeChange::Added(node.id().clone()))
                .collect();
            let routes = reroute_incremental(
                &desired,
                &RoutedConnectorSet::new(),
                &visibility_graph,
                &changes,
            );
            let expected = outcome_from(&graph, &placement, &routes);

            assert_eq!(compute_layout(&graph), expected);
        }

        #[test]
        fn a_duplicate_fk_pair_between_the_same_two_tables_yields_one_connector_row() {
            let mut graph = LayoutGraph::new();
            graph
                .add_node(LayoutNode::new(id("a"), "s.a", NodeKind::Table))
                .unwrap();
            graph
                .add_node(LayoutNode::new(id("b"), "s.b", NodeKind::Table))
                .unwrap();
            graph.add_edge(id("a"), id("b")).unwrap();
            graph.add_edge(id("a"), id("b")).unwrap();

            let outcome = compute_layout(&graph);

            assert_eq!(
                outcome.connectors.len(),
                1,
                "two FK constraints between the same ordered pair collapse to one row"
            );
        }

        #[test]
        fn a_self_referencing_fk_produces_no_connector_row() {
            let mut graph = LayoutGraph::new();
            graph
                .add_node(LayoutNode::new(
                    id("employees"),
                    "hr.employees",
                    NodeKind::Table,
                ))
                .unwrap();
            graph.add_edge(id("employees"), id("employees")).unwrap();

            let outcome = compute_layout(&graph);

            assert_eq!(outcome.tables.len(), 1, "the node itself is still placed");
            assert!(
                outcome.connectors.is_empty(),
                "an accepted, upstream gap (crates/core/src/layout/nudging.rs) — not a \
                 regression introduced here"
            );
        }
    }

    // --- submit_layout_job --------------------------------------------------

    mod submit_layout_job_tests {
        use super::*;
        use std::sync::Mutex;
        use std::sync::mpsc;

        /// A trivial [`CancellationHandle`] a synchronous fake submitter can
        /// return — cancellation itself is not this module's own concern to
        /// test (that lives in `crates/app/src/layout_jobs.rs`'s own suite).
        struct NoopHandle;
        impl CancellationHandle for NoopHandle {
            fn cancel(&self) {}
            fn is_cancelled(&self) -> bool {
                false
            }
        }

        /// A synchronous fake [`LayoutJobSubmitter`]: calls `compute` and
        /// `on_complete` inline, on the calling thread — proves
        /// [`submit_layout_job`]'s own wiring (which closure it builds, and
        /// that the real outcome reaches `on_outcome`) without needing any
        /// real background runtime or Qt machinery, mirroring
        /// `crate::import_wizard_state`'s own fake-port test style.
        fn synchronous_submitter() -> LayoutJobSubmitter {
            Arc::new(|compute, on_complete| {
                on_complete(compute());
                Box::new(NoopHandle)
            })
        }

        #[test]
        fn submits_a_compute_closure_that_produces_the_real_outcome_for_the_given_graph() {
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);
            let expected = compute_layout(&graph);
            let (tx, rx) = mpsc::channel();

            let _handle = submit_layout_job(
                &synchronous_submitter(),
                graph,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );

            let delivered = rx.recv().expect("on_outcome must be called");
            assert_eq!(delivered, expected);
        }

        #[test]
        fn a_second_call_can_use_a_fresh_graph_independent_of_the_first() {
            // Proves the closure `submit_layout_job` builds captures its own
            // cloned graph, not a shared/aliased reference that a second
            // call could disturb.
            let graph_a = graph_with(&[("a", "s.a")], &[]);
            let graph_b = graph_with(&[("b", "s.b"), ("c", "s.c")], &[("b", "c")]);
            let results = Arc::new(Mutex::new(Vec::new()));

            let submitter = synchronous_submitter();
            let results_a = Arc::clone(&results);
            let _h1 = submit_layout_job(
                &submitter,
                graph_a,
                Box::new(move |outcome| results_a.lock().unwrap().push(outcome)),
            );
            let results_b = Arc::clone(&results);
            let _h2 = submit_layout_job(
                &submitter,
                graph_b,
                Box::new(move |outcome| results_b.lock().unwrap().push(outcome)),
            );

            let results = results.lock().unwrap();
            assert_eq!(results.len(), 2);
            assert_eq!(results[0].tables.len(), 1);
            assert_eq!(results[1].tables.len(), 2);
        }
    }

    // --- Task 20: compute_layout_with_arrangement / arrangement_from_outcome

    mod arrangement_tests {
        use super::*;

        #[test]
        fn compute_layout_with_arrangement_s_outcome_matches_compute_layout_exactly() {
            let graph = graph_with(
                &[("a", "s.a"), ("b", "s.b"), ("c", "s.c")],
                &[("a", "b"), ("b", "c")],
            );

            let (outcome, _arrangement) = compute_layout_with_arrangement(&graph);

            assert_eq!(outcome, compute_layout(&graph));
        }

        #[test]
        fn compute_layout_with_arrangement_s_placement_and_routes_match_a_direct_pipeline_call() {
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);

            let (_outcome, arrangement) = compute_layout_with_arrangement(&graph);

            let placement = place_packed(&graph);
            let sizes = node_sizes(&graph);
            let visibility_graph = build_visibility_graph(&placement, &sizes);
            let desired = desired_connector_keys(&graph);
            let changes: Vec<NodeChange> = graph
                .nodes()
                .iter()
                .map(|node| NodeChange::Added(node.id().clone()))
                .collect();
            let routes = reroute_incremental(
                &desired,
                &RoutedConnectorSet::new(),
                &visibility_graph,
                &changes,
            );

            assert_eq!(arrangement.placement(), &placement);
            assert_eq!(arrangement.routes(), &routes);
        }

        #[test]
        fn arrangement_from_outcome_round_trips_a_real_outcome_losslessly() {
            let graph = graph_with(
                &[("a", "s.a"), ("b", "s.b"), ("c", "s.c")],
                &[("a", "b"), ("b", "c"), ("c", "a")],
            );
            let (outcome, expected) = compute_layout_with_arrangement(&graph);

            let rebuilt = arrangement_from_outcome(&outcome);

            assert_eq!(rebuilt, expected);
        }

        #[test]
        fn an_empty_outcome_round_trips_to_an_empty_arrangement() {
            let empty = DiagramLayoutOutcome::default();

            let arrangement = arrangement_from_outcome(&empty);

            assert_eq!(arrangement, DiagramLayoutArrangement::default());
        }
    }

    // --- Task 20: compute_drag_reroute --------------------------------------

    mod compute_drag_reroute_tests {
        use super::*;

        #[test]
        fn dragging_a_node_updates_its_own_table_row_to_the_new_position() {
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);
            let (_, arrangement) = compute_layout_with_arrangement(&graph);

            let outcome =
                compute_drag_reroute(&graph, &arrangement, &id("a"), Position::new(500.0, 250.0));

            let dragged_row = outcome
                .tables
                .iter()
                .find(|row| row.node_id == "a")
                .expect("the dragged node must still have a table row");
            assert_eq!(dragged_row.x, 500.0);
            assert_eq!(dragged_row.y, 250.0);
        }

        #[test]
        fn a_connector_unrelated_to_the_dragged_node_is_preserved_bit_for_bit() {
            // Mirrors crates/core/src/layout/invalidation.rs's own
            // `a_connector_unrelated_to_the_change_is_preserved_bit_for_bit`,
            // exercised through this module's own compute_drag_reroute entry
            // point instead of calling reroute_incremental directly.
            let graph = graph_with(
                &[
                    ("u1", "s.u1"),
                    ("u2", "s.u2"),
                    ("c1", "s.c1"),
                    ("c2", "s.c2"),
                ],
                &[("u1", "u2"), ("c1", "c2")],
            );
            let start_placement = Placement::from_positions([
                (id("u1"), Position::new(0.0, 0.0)),
                (id("u2"), Position::new(0.0, 800.0)),
                (id("c1"), Position::new(4000.0, 0.0)),
                (id("c2"), Position::new(4400.0, 0.0)),
            ]);
            let sizes = node_sizes(&graph);
            let visibility_graph = build_visibility_graph(&start_placement, &sizes);
            let desired = desired_connector_keys(&graph);
            let changes: Vec<NodeChange> = graph
                .nodes()
                .iter()
                .map(|node| NodeChange::Added(node.id().clone()))
                .collect();
            let routes = reroute_incremental(
                &desired,
                &RoutedConnectorSet::new(),
                &visibility_graph,
                &changes,
            );
            let arrangement = DiagramLayoutArrangement {
                placement: start_placement,
                routes,
            };
            let before = arrangement
                .routes()
                .get(&ConnectorKey::new(id("u1"), id("u2")))
                .expect("U must have routed")
                .clone();

            // c1 dragged well away from U's own region.
            let outcome = compute_drag_reroute(
                &graph,
                &arrangement,
                &id("c1"),
                Position::new(4000.0, 300.0),
            );

            let u_row = outcome
                .connectors
                .iter()
                .find(|row| row.source_id == "u1" && row.target_id == "u2")
                .expect("U must still be present");
            let before_points: Vec<(f64, f64)> =
                before.path().points().iter().map(|p| (p.x, p.y)).collect();
            assert_eq!(
                u_row.points, before_points,
                "the unrelated connector must be preserved bit-for-bit"
            );
            assert_eq!(u_row.fallback, before.is_fallback());
        }

        #[test]
        fn a_connector_touching_the_dragged_node_reflects_its_new_position() {
            let graph = graph_with(&[("c1", "s.c1"), ("c2", "s.c2")], &[("c1", "c2")]);
            let start_placement = Placement::from_positions([
                (id("c1"), Position::new(0.0, 0.0)),
                (id("c2"), Position::new(400.0, 0.0)),
            ]);
            let sizes = node_sizes(&graph);
            let visibility_graph = build_visibility_graph(&start_placement, &sizes);
            let desired = desired_connector_keys(&graph);
            let changes: Vec<NodeChange> = graph
                .nodes()
                .iter()
                .map(|node| NodeChange::Added(node.id().clone()))
                .collect();
            let routes = reroute_incremental(
                &desired,
                &RoutedConnectorSet::new(),
                &visibility_graph,
                &changes,
            );
            let arrangement = DiagramLayoutArrangement {
                placement: start_placement,
                routes,
            };
            let before = arrangement
                .routes()
                .get(&ConnectorKey::new(id("c1"), id("c2")))
                .expect("must have routed")
                .clone();
            assert_eq!(
                before.path().bend_count(),
                0,
                "precondition: the prior route is straight"
            );

            let outcome =
                compute_drag_reroute(&graph, &arrangement, &id("c1"), Position::new(0.0, 300.0));

            let connector = outcome
                .connectors
                .iter()
                .find(|row| row.source_id == "c1" && row.target_id == "c2")
                .expect("the connector must still route");
            let before_points: Vec<(f64, f64)> =
                before.path().points().iter().map(|p| (p.x, p.y)).collect();
            assert_ne!(
                connector.points, before_points,
                "the stale straight route must not be reused once c1 has moved"
            );
        }

        #[test]
        fn dragging_a_node_onto_an_existing_route_forces_that_route_to_detour_around_it() {
            // Mirrors crates/core/src/layout/invalidation.rs's own
            // `a_node_dragged_onto_an_untouched_route_forces_that_route_to_re_route`
            // (geometric invalidation), exercised through compute_drag_reroute.
            let graph = graph_with(
                &[("u1", "s.u1"), ("u2", "s.u2"), ("blk", "s.blk")],
                &[("u1", "u2")],
            );
            let start_placement = Placement::from_positions([
                (id("u1"), Position::new(0.0, 0.0)),
                (id("u2"), Position::new(800.0, 0.0)),
                (id("blk"), Position::new(400.0, 2000.0)),
            ]);
            let sizes = node_sizes(&graph);
            let visibility_graph = build_visibility_graph(&start_placement, &sizes);
            let desired = desired_connector_keys(&graph);
            let changes: Vec<NodeChange> = graph
                .nodes()
                .iter()
                .map(|node| NodeChange::Added(node.id().clone()))
                .collect();
            let routes = reroute_incremental(
                &desired,
                &RoutedConnectorSet::new(),
                &visibility_graph,
                &changes,
            );
            let straight = routes
                .get(&ConnectorKey::new(id("u1"), id("u2")))
                .expect("U must have routed")
                .clone();
            assert_eq!(
                straight.path().bend_count(),
                0,
                "precondition: U starts as a straight route"
            );
            let arrangement = DiagramLayoutArrangement {
                placement: start_placement,
                routes,
            };

            // blk dragged squarely into the gap between u1 and u2, straddling
            // U's own straight-line y coordinate -- geometric invalidation
            // (neither of U's own endpoints changed) must still force it to
            // recompute rather than reuse the now-stale straight route.
            // Whether the fresh route adds a bend or merely shifts to a
            // still-straight line that clears blk's *own* footprint at this
            // module's uniform node size (both are legitimate, obstacle-
            // avoiding outcomes the routing engine itself already proves
            // exhaustively, `crates/core/src/layout/routing.rs`) is not this
            // test's own concern -- only that the stale route was not reused
            // verbatim is.
            let outcome =
                compute_drag_reroute(&graph, &arrangement, &id("blk"), Position::new(400.0, 0.0));

            let connector = outcome
                .connectors
                .iter()
                .find(|row| row.source_id == "u1" && row.target_id == "u2")
                .expect("U must still be present");
            let straight_points: Vec<(f64, f64)> = straight
                .path()
                .points()
                .iter()
                .map(|p| (p.x, p.y))
                .collect();
            assert_ne!(
                connector.points, straight_points,
                "the stale route through blk's new footprint must not be reused verbatim"
            );
        }

        #[test]
        fn dragging_a_node_id_absent_from_the_arrangement_is_a_safe_no_op() {
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);
            let (before, arrangement) = compute_layout_with_arrangement(&graph);

            let outcome = compute_drag_reroute(
                &graph,
                &arrangement,
                &id("does-not-exist"),
                Position::new(999.0, 999.0),
            );

            assert_eq!(outcome.tables.len(), before.tables.len());
            for row in &before.tables {
                let same = outcome
                    .tables
                    .iter()
                    .find(|candidate| candidate.node_id == row.node_id)
                    .expect("every originally placed node must still have a row");
                assert_eq!(same.x, row.x);
                assert_eq!(same.y, row.y);
            }
        }

        #[test]
        fn matches_a_direct_pipeline_call_exactly() {
            // The same real pipeline call this module's own compute_layout
            // tests use as their own correctness oracle -- proving
            // compute_drag_reroute is not a reimplementation with its own
            // drift, just this module's own wiring of the same, already-
            // tested engine entry points.
            let graph = graph_with(
                &[("a", "s.a"), ("b", "s.b"), ("c", "s.c")],
                &[("a", "b"), ("b", "c"), ("c", "a")],
            );
            let (_, arrangement) = compute_layout_with_arrangement(&graph);
            let dragged = id("a");
            let new_position = Position::new(999.0, -50.0);

            let got = compute_drag_reroute(&graph, &arrangement, &dragged, new_position);

            let updated_positions = arrangement.placement().iter().map(|(id, position)| {
                let position = if *id == dragged {
                    new_position
                } else {
                    *position
                };
                (id.clone(), position)
            });
            let updated_placement = Placement::from_positions(updated_positions);
            let sizes = node_sizes(&graph);
            let visibility_graph = build_visibility_graph(&updated_placement, &sizes);
            let desired = desired_connector_keys(&graph);
            let changes = vec![NodeChange::Moved(dragged.clone())];
            let routes =
                reroute_incremental(&desired, arrangement.routes(), &visibility_graph, &changes);
            let expected = outcome_from(&graph, &updated_placement, &routes);

            assert_eq!(got, expected);
        }
    }

    // --- Task 20: submit_drag_reroute_job -----------------------------------

    mod submit_drag_reroute_job_tests {
        use super::*;
        use std::sync::mpsc;

        /// See `submit_layout_job_tests::NoopHandle`'s own doc -- duplicated
        /// per this file's own established "each nested test module owns its
        /// own local fixtures" convention.
        struct NoopHandle;
        impl CancellationHandle for NoopHandle {
            fn cancel(&self) {}
            fn is_cancelled(&self) -> bool {
                false
            }
        }

        fn synchronous_submitter() -> LayoutJobSubmitter {
            Arc::new(|compute, on_complete| {
                on_complete(compute());
                Box::new(NoopHandle)
            })
        }

        #[test]
        fn submits_a_compute_closure_that_produces_the_real_drag_reroute_outcome() {
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);
            let (_, arrangement) = compute_layout_with_arrangement(&graph);
            let dragged = id("a");
            let new_position = Position::new(120.0, 40.0);
            let expected = compute_drag_reroute(&graph, &arrangement, &dragged, new_position);
            let (tx, rx) = mpsc::channel();

            let _handle = submit_drag_reroute_job(
                &synchronous_submitter(),
                graph,
                arrangement,
                dragged,
                new_position,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            );

            let delivered = rx.recv().expect("on_outcome must be called");
            assert_eq!(delivered, expected);
        }
    }

    // --- TableNodeModelState / ConnectorModelState --------------------------

    mod model_state_tests {
        use super::*;

        #[test]
        fn table_node_model_state_starts_empty() {
            let state = TableNodeModelState::default();
            assert_eq!(state.row_count(), 0);
            assert!(state.row(0).is_none());
        }

        #[test]
        fn table_node_model_state_set_rows_replaces_wholesale() {
            let mut state = TableNodeModelState::default();
            state.set_rows(vec![TableNodeRow {
                node_id: "a".to_string(),
                label: "s.a".to_string(),
                x: 1.0,
                y: 2.0,
                width: NODE_WIDTH,
                height: NODE_HEIGHT,
            }]);
            assert_eq!(state.row_count(), 1);

            state.set_rows(vec![]);
            assert_eq!(
                state.row_count(),
                0,
                "a later set_rows fully replaces the prior rows"
            );
        }

        #[test]
        fn connector_model_state_starts_empty() {
            let state = ConnectorModelState::default();
            assert_eq!(state.row_count(), 0);
            assert!(state.row(0).is_none());
        }

        #[test]
        fn connector_model_state_set_rows_replaces_wholesale() {
            let mut state = ConnectorModelState::default();
            state.set_rows(vec![ConnectorRow {
                source_id: "a".to_string(),
                target_id: "b".to_string(),
                points: vec![(0.0, 0.0), (10.0, 0.0)],
                fallback: false,
            }]);
            assert_eq!(state.row_count(), 1);
            assert_eq!(state.row(0).unwrap().points.len(), 2);

            state.set_rows(vec![]);
            assert_eq!(state.row_count(), 0);
        }
    }
}
