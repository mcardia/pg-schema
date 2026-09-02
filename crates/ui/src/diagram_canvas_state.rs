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
//! ## Task 21: viewport-based progressive rendering — what changed here
//!
//! [`DiagramLayoutOutcome`] still carries the *entire* computed node/
//! connector set for one schema diagram — that has not changed. What
//! changed, addressing `specs/diagram-layout/tasks.md` task 21 ("viewport-
//! based progressive rendering for large schemas"), the concern task 19's
//! own original module doc explicitly deferred past its own scope (a prior
//! revision of this section, "Deliberately no viewport culling — deferred
//! to task 21", recorded exactly that deferral): the two sibling model
//! states below ([`TableNodeModelState`], [`ConnectorModelState`]) no
//! longer expose every row `set_rows` was handed immediately — they retain
//! the full set internally but only *reveal* it in bounded batches
//! ([`REVEAL_BATCH_SIZE`], [`TableNodeModelState::next_reveal_range`]/
//! [`TableNodeModelState::advance_reveal`]), driven by a new
//! `crate::diagram_table_model::qobject::DiagramTableModel::reveal_more`/
//! `crate::diagram_connector_model::qobject::DiagramConnectorModel::reveal_more`
//! invokable (QML: `revealMore()`) that `crates/ui/qml/DiagramCanvas.qml`'s
//! own new `revealTimer` calls repeatedly, at a bounded cadence, until every
//! row is exposed.
//!
//! Three mechanisms were investigated; two were built, one was deliberately
//! rejected as unbuildable/unsafe given this project's own real tools and
//! already-shipped design:
//!
//! 1. **Investigated and rejected: a real model-level filtering proxy**
//!    (something `QSortFilterProxyModel`-shaped, dynamically shrinking/
//!    growing which rows these two states report as a *live* viewport
//!    moves). Not buildable with this workspace's actual `cxx-qt` 0.9.1
//!    pin: `crate::workspace_model_state`'s own "Data-shape decision"
//!    section already found this pin exposes no
//!    `QAbstractItemModel::createIndex` from Rust, and `cxx-qt-lib` 0.9.1
//!    carries no ready-made `QSortFilterProxyModel` binding either — there
//!    is no real, available primitive here to build a live filtering proxy
//!    *over* a `cxx-qt` `QAbstractListModel` source, short of hand-written
//!    C++ entirely outside `cxx-qt`'s own generated-binding surface, which
//!    this project's build pipeline does not do anywhere else. Even setting
//!    that aside, wiring a *live* viewport rectangle back into Rust on every
//!    pan/zoom tick would directly reverse `crate::diagram_layout_controller`'s
//!    own already-shipped, explicit design (its own "Why pan and zoom need
//!    no invokable at all" section: pan/zoom is pure Qt Quick view-state
//!    *specifically because* it never crosses back into Rust) — a real
//!    regression risk to spec.md's own "the canvas stays fluid" criterion,
//!    for a benefit (further-reduced delegate count *while actively
//!    panning*, beyond what items 2-3 below already give) that is
//!    speculative, not measured, at this feature's own calibrated
//!    ~200-table target (`crates/core/src/layout/calibration.rs`'s
//!    `large_graph` fixture, tasks 15-17). Deferred, not built — revisit
//!    only if a real measurement at a schema meaningfully larger than this
//!    feature's own target shows items 2-3 insufficient.
//! 2. **Built: a staged/batched reveal of newly (re)loaded rows** — this
//!    module's own [`REVEAL_BATCH_SIZE`]/`next_reveal_range`/
//!    `advance_reveal` below. `set_rows` now exposes only the first
//!    [`REVEAL_BATCH_SIZE`] rows immediately through `row_count()`/`row()`,
//!    even though every row it was handed is retained internally;
//!    `reveal_more` grows the exposed window by one more batch per call,
//!    through a real `beginInsertRows`/`endInsertRows` pair (never a second
//!    reset), so already-instantiated delegates — and any live per-delegate
//!    state an already-revealed table carries, e.g. task 20's own drag
//!    handler/drag-throttle timer — are never torn down and recreated; only
//!    the newly revealed rows ever get a fresh delegate. This is the
//!    literal reading of spec.md's "rendering is progressive... the UI
//!    never freezes" for a large schema's *initial* open: a ~200-table
//!    diagram now instantiates delegates in `REVEAL_BATCH_SIZE`-sized
//!    bursts across several `DiagramCanvas.qml`-owned timer ticks (that
//!    file's own module doc has the QML side of this design), rather than
//!    one synchronous burst of ~200 `Rectangle`+`DragHandler`+`Timer`+`Text`
//!    (and ~200 `Shape`+`ShapePath`+`PathPolyline`) delegate constructions
//!    on the very frame the model resets.
//! 3. **Built, entirely in `crates/ui/qml/DiagramCanvas.qml`, no further
//!    Rust API needed: viewport-based visibility culling of table
//!    delegates** — a pure QML property binding (that file's own module doc
//!    has the full design) over `contentArea`'s live pan/zoom transform,
//!    reading only properties QML already has (`contentArea.x`/`.y`/
//!    `.scale`, `root.width`/`.height`, each delegate's own already-bound
//!    `x`/`y`/`width`/`height`) — no new invokable, no new row shape. This
//!    is "viewport-based" in the task's own title's literal sense, and
//!    addresses the *ongoing*, steady-state pan/zoom cost that item 2's own
//!    one-time initial-open batching does not — critically, without
//!    reopening item 1's own rejected Rust round-trip, since it is pure QML
//!    binding re-evaluation, nothing more.
//!
//! **Deliberately not extended to connector delegates, and no viewport-
//! priority reveal ordering** — `crates/ui/qml/DiagramCanvas.qml`'s own
//! module doc has the full reasoning for both scope-downs (lighter
//! connector delegates plus `Shape`'s own internal scene-graph bounds
//! culling for the first; the chicken-and-egg of needing real viewport
//! geometry this standalone, not-yet-mounted component does not have yet,
//! plus marginal benefit at this feature's own scale, for the second) —
//! recorded here too so this module's own reader is not left wondering why
//! [`ConnectorRow`]'s own reveal mechanism (item 2) has no visibility-
//! culling counterpart (item 3) the way [`TableNodeRow`] does, or why
//! batches reveal in [`outcome_from`]'s own row order rather than by
//! spatial priority.
//!
//! ## Task 21 amendment: preserving the reveal window across a same-schema
//! ## re-route (task 20's own `drag_table`/`commit_table_drag`)
//!
//! Task 21, as first built, had `set_rows` unconditionally restart the
//! reveal window at `min(rows.len(), REVEAL_BATCH_SIZE)` on *every* call —
//! correct for a genuinely fresh load, but a real regression against task
//! 20's own already-shipped drag pipeline: `crate::diagram_layout_controller`'s
//! own `drag_table` (module doc's own "Task 20" section, live tick — every
//! ~80 ms while a drag is active, connector model only) and
//! `commit_table_drag` (once per drag gesture, both models) each call
//! `set_rows` again with the *same* [`LayoutGraph`]'s worth of rows, merely
//! re-routed around a live position. On a schema above [`REVEAL_BATCH_SIZE`]
//! rows, every one of those calls collapsed an already-substantially- (or
//! fully-) revealed model straight back down to one batch, forcing the rest
//! to silently vanish and slowly re-batch back in over the following
//! `revealTimer` ticks — on precisely the large-schema scenario this task
//! exists to serve, and directly contradicting this module's own repeated
//! claim (module doc, item 2 above) that an already-revealed row's own
//! delegate/live per-delegate state is "never disturbed" by the reveal
//! mechanism.
//!
//! [`set_rows`](TableNodeModelState::set_rows) now distinguishes the two
//! cases through [`reveal_window_for_set_rows`]: a call whose new row count
//! equals the *previous* row count is treated as a same-schema re-route
//! (task 20's own drag/commit shape above — the node/edge set is unchanged,
//! only positions and routed connector geometry move) and **preserves** the
//! current `revealed` value (clamped to the new length, which can never
//! shrink it below what was already exposed); a call whose new row count
//! *differs* from the previous one is treated as a genuinely fresh load —
//! `load_graph`'s own first call (`0` rows retained by a fresh, `Default`
//! state, to `N`), or a structurally different schema superseding an
//! already-loaded one — and restarts the window at
//! `min(new_len, REVEAL_BATCH_SIZE)`, exactly [`set_rows`]'s original
//! behavior for that case.
//!
//! **Row-count equality as the proxy, deliberately, and its residual
//! imprecision.** This is a cheap, already-available signal — no new field,
//! no new invokable, no widened [`LayoutJobSubmitter`]/[`DiagramLayoutOutcome`]
//! boundary — and it is exactly right for every real caller this crate
//! actually has: neither `drag_table`/`commit_table_drag` (module doc's own
//! "Task 20" section: a drag never adds or removes a node or edge, only
//! moves one) nor `load_graph`'s own first call (`0` rows retained →
//! nonzero) nor a second `load_graph` over a *different* schema (a distinct
//! row count in virtually every real case — a different set of tables) can
//! plausibly collide. It is not a bulletproof discriminator in the
//! abstract: a second, genuinely fresh `load_graph` call that happens to
//! carry exactly the same row count as the schema it replaces (e.g. the
//! user reconnects and re-imports an unrelated schema with, coincidentally,
//! the identical table count) would be misread as a re-route and would
//! inherit whatever reveal window the prior schema had reached, rather than
//! restarting at [`REVEAL_BATCH_SIZE`] — a UX nicety (that load would simply
//! render fully sooner, or need one fewer batch than a from-scratch reveal
//! would), never a spatial/data-correctness bug: every row [`set_rows`] is
//! handed is still retained in full and still reachable
//! through [`Self::next_reveal_range`]/[`Self::advance_reveal`] regardless
//! of which branch `revealed` took. No real caller in this codebase can
//! trigger that coincidence today (`load_graph` has no live production
//! caller until `specs/diagram-layout/tasks.md` task 23 wires one up,
//! module doc's own "Supersede semantics" section), so this residual
//! imprecision is accepted rather than solved with a heavier mechanism (a
//! real "is this the same schema" identity check would need a stable
//! schema-version/generation counter threaded through
//! [`DiagramLayoutOutcome`] — a wider boundary change than this regression
//! fix warrants).
//!
//! [`ConnectorModelState::set_rows`] applies the identical rule, through the
//! same shared [`reveal_window_for_set_rows`] helper — one definition, not
//! two independently drifting copies, mirroring [`REVEAL_BATCH_SIZE`]'s own
//! "one shared constant" rationale just above.
//!
//! ## Task 22: layout-mode toggle, reset-to-automatic, and `LayoutHistory`
//! ## undo/redo
//!
//! `specs/diagram-layout/tasks.md` task 22 adds four pure functions here,
//! all consumed by `crate::diagram_layout_controller`'s own new
//! `isAutomaticLayoutMode`/`setAutomaticLayoutMode`/`resetNeedsConfirmation`/
//! `resetLayout`/`canUndoLayout`/`undoLayout` invokables (that module's own
//! doc has the full bridge-level design; this section only covers the pure
//! logic that lives here, per this file's own established split):
//!
//! - [`reset_needs_confirmation`] — spec.md's Reset to automatic exception,
//!   "asks confirmation when discarding user-owned positions": `true` iff
//!   at least one stored position is user-owned. A pure, non-mutating
//!   query — the confirm/cancel flow's own correctness (spec.md's paired
//!   exception, "cancelled … no change to the arrangement") ultimately
//!   rests on this query never having a side effect of its own, proven
//!   directly by `crate::diagram_layout_controller`'s own test suite.
//! - [`full_snapshot_for_reset`] — the COMPLETE "current arrangement"
//!   [`LayoutSnapshot`] `reset_layout` commits to `LayoutHistory` as its own
//!   *pre-reset* entry, before submitting the recompute — see this
//!   function's own doc for the completeness defect it exists to close.
//! - [`snapshot_after_reset`] — the [`LayoutSnapshot`] a reset produces
//!   from a freshly computed [`DiagramLayoutOutcome`]: every position
//!   engine-owned (`user_owned = false`, mirroring
//!   `pg_schema_core::layout::mode_policy`'s own `LayoutMode::Automatic`
//!   branch), the *current* `LayoutMode` carried over unchanged — a reset
//!   is a one-time re-placement, orthogonal to the persistent
//!   preserve/automatic policy flag governing *future* model changes
//!   (spec.md's own two, separate functional requirements).
//! - [`compute_outcome_for_snapshot`]/[`submit_outcome_for_snapshot_job`] —
//!   the off-thread compute step a `LayoutHistory` undo/redo restore needs:
//!   routes `snapshot`'s own stored positions verbatim (never a fresh
//!   [`place_packed`] call — the entire point of a restore is reproducing
//!   a *specific* prior arrangement, not computing a new one), reusing
//!   [`outcome_for_placement`], the routing half [`compute_layout`] itself
//!   already uses over its own freshly placed [`Placement`].
//!
//! ## Why the pre-reset history entry cannot simply be `layout_snapshot`
//! ## cloned bare
//!
//! `crate::diagram_layout_controller::DiagramLayoutControllerRust::layout_snapshot`
//! is never, by itself, a complete record of the diagram's own current
//! arrangement: `load_graph`'s own completion never writes to it at all,
//! and `commit_table_drag`'s own completion writes only the one dragged
//! node's own entry into it (that module's own "in-memory-only persistence
//! scope" section). A `reset_layout` that committed `layout_snapshot`
//! cloned bare as its own pre-reset history entry would silently drop every
//! node `layout_snapshot` itself has no entry for from that entry — and
//! `undo_layout` would then just as silently fail to restore any of them,
//! [`compute_outcome_for_snapshot`]'s own [`outcome_for_placement`] call
//! (through [`outcome_from`]'s documented "fail-safe, not fail-closed"
//! stance) simply skipping any node absent from its own [`Placement`]. On a
//! reset with no prior drag at all — `layout_snapshot` still at its default,
//! empty value — that would silently wipe the *entire* diagram on the very
//! next undo. [`full_snapshot_for_reset`] is what `reset_layout` commits
//! instead, closing this gap; see its own doc for exactly how.
//!
//! **Where `LayoutHistory` itself is wired in.** Neither `pg_schema_core::
//! layout::snapshot_history` nor any UI-layer file before this task ever
//! called `LayoutHistory::commit` (that module's own "Not the trigger"
//! scope note) — `crate::diagram_layout_controller` is the first: it holds
//! one `LayoutHistory` per controller instance, commits the pre-reset
//! snapshot immediately before submitting the recompute and the post-reset
//! snapshot once it completes, and `undoLayout` walks that same history
//! back, re-routing and re-applying whatever `LayoutSnapshot` it restores
//! through [`submit_outcome_for_snapshot_job`] above. A table move
//! (`commit_table_drag`, task 20) did **not** commit to `LayoutHistory` at
//! this point — that remained this controller's own in-memory
//! `layout_snapshot` bookkeeping only. `specs/diagram-layout/tasks.md` task
//! 23 closes that gap: `commit_table_drag` now commits its own pre- and
//! post-drag [`LayoutSnapshot`] pair to the same `LayoutHistory`, both
//! synchronously (unlike a reset, a move's own final position needs no
//! engine computation to be known up front, so no async gap separates the
//! two commits) — reusing [`full_snapshot_for_reset`] for the pre-drag
//! entry, for the identical completeness reason named above. `undoLayout`
//! itself needed no change at all: it already restores whatever
//! `LayoutSnapshot` sits on top of `LayoutHistory`, generically, regardless
//! of whether a reset or a move produced it.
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
//! scale; its mitigation is the pair of task 21 mechanisms above (staged
//! reveal for the up-front instantiation cost, viewport culling for the
//! ongoing render cost), not swapping `Repeater` for a list/tree view type
//! that cannot express spatial placement in the first place.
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
    ConnectorKey, ConnectorPath, LayoutGraph, LayoutMode, LayoutSnapshot, ModelChange, NodeChange,
    NodePosition, NodeSize, Placement, Point, Position, RoutedConnector, RoutedConnectorSet,
    apply_layout_mode, build_visibility_graph, place_packed, reroute_incremental,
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
    outcome_for_placement(graph, &placement)
}

/// Routes and renders `placement` as-is — the shared second half of
/// [`compute_layout`] (whose own `placement` comes from a fresh
/// [`place_packed`] call) and task 22's own [`compute_outcome_for_snapshot`]
/// (whose own `placement` instead comes verbatim from an already-decided
/// [`LayoutSnapshot`] — a `LayoutHistory` undo/redo restore, never a fresh
/// placement). Every node is treated as newly routed ([`NodeChange::Added`])
/// from an empty prior [`RoutedConnectorSet`] — correct whenever `placement`
/// is the caller's own complete, authoritative starting point with no
/// incremental baseline to reuse, true of both callers here (unlike
/// [`compute_drag_reroute`], which genuinely does reuse a prior
/// [`DiagramLayoutArrangement`] for one moved node).
fn outcome_for_placement(graph: &LayoutGraph, placement: &Placement) -> DiagramLayoutOutcome {
    let sizes = node_sizes(graph);
    let visibility_graph = build_visibility_graph(placement, &sizes);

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

    outcome_from(graph, placement, &routes)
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

// --- Task 22: layout-mode toggle, reset-to-automatic, and LayoutHistory
// undo/redo (module doc's own "Task 22" section) ----------------------------

/// Whether an on-demand reset-to-automatic needs the user's confirmation
/// before discarding `snapshot`'s own stored positions — module doc's "Task
/// 22" section has the full rationale. `true` iff at least one stored
/// position is user-owned ([`NodePosition::user_owned`]).
pub fn reset_needs_confirmation(snapshot: &LayoutSnapshot) -> bool {
    snapshot.positions().any(NodePosition::user_owned)
}

/// Builds the COMPLETE "current arrangement" [`LayoutSnapshot`] a
/// reset-to-automatic commits to `LayoutHistory` as its own *pre-reset*
/// entry, before submitting the recompute
/// (`crate::diagram_layout_controller::qobject::DiagramLayoutController::reset_layout`)
/// — module doc's "Why the pre-reset history entry cannot simply be
/// `layout_snapshot` cloned bare" section has the full defect this closes.
///
/// `arrangement` — the controller's own retained
/// [`DiagramLayoutArrangement`], set by `load_graph`'s completion and
/// refreshed by `commit_table_drag`'s completion — is the one place a
/// position for *every* currently rendered node is genuinely available;
/// `layout_snapshot` is the one place [`NodePosition::user_owned`]
/// bookkeeping survives across a drag. This function combines the two:
/// every node in `arrangement`'s own [`Placement`] gets an entry at its own
/// current position, `user_owned` taken from `layout_snapshot`'s own
/// recorded value for that node if one exists, `false` otherwise — a node
/// `layout_snapshot` has no entry for has never been dragged, the correct,
/// engine-owned default (mirroring [`snapshot_after_reset`]'s identical
/// stance for a freshly placed node). `layout_snapshot`'s own [`LayoutMode`]
/// carries over unchanged: this is a read of the *current* arrangement, not
/// a mode change of its own — the identical stance
/// [`snapshot_after_reset`] takes for the *post*-reset entry, applied here
/// to the *pre*-reset one.
///
/// Total over `arrangement`'s own node set: every entry
/// [`Placement::iter`] yields gets a [`LayoutSnapshot`] entry, so a caller
/// that always passes the controller's own current, freshly refreshed
/// `arrangement` (never a stale one) always gets back a snapshot covering
/// every node currently rendered — the completeness property this function
/// exists to guarantee.
pub fn full_snapshot_for_reset(
    arrangement: &DiagramLayoutArrangement,
    layout_snapshot: &LayoutSnapshot,
) -> LayoutSnapshot {
    let mut snapshot = LayoutSnapshot::new();
    snapshot.set_layout_mode(layout_snapshot.layout_mode());
    for (id, position) in arrangement.placement().iter() {
        let user_owned = layout_snapshot
            .position_of(id)
            .is_some_and(NodePosition::user_owned);
        snapshot.set_position(NodePosition::new(id.clone(), *position, user_owned));
    }
    snapshot
}

/// Builds the [`LayoutSnapshot`] a reset-to-automatic produces from a
/// freshly computed [`DiagramLayoutOutcome`] — module doc's "Task 22"
/// section has the full rationale for why every position is marked
/// engine-owned and why `current_mode` carries over unchanged rather than
/// being forced to [`LayoutMode::Automatic`].
pub fn snapshot_after_reset(
    current_mode: LayoutMode,
    outcome: &DiagramLayoutOutcome,
) -> LayoutSnapshot {
    let mut snapshot = LayoutSnapshot::new();
    snapshot.set_layout_mode(current_mode);
    for table in &outcome.tables {
        let id = EntityId::new(table.node_id.clone()).expect(
            "a TableNodeRow's own node_id was already produced from a valid EntityId \
             (outcome_from)",
        );
        snapshot.set_position(NodePosition::new(
            id,
            Position::new(table.x, table.y),
            false,
        ));
    }
    snapshot
}

/// FR-003 new-node handoff (`specs/model-editing/tasks.md` task 22): the
/// next [`LayoutSnapshot`] after a confirmed create/update of diagram-
/// visible nodes (tables, views, materialized views). Delegates to
/// [`apply_layout_mode`] — *preserve* places only nodes absent from
/// `snapshot` and leaves user-owned positions untouched; *automatic*
/// re-places the whole graph. `added_ids` empty is a byte-identical
/// no-op, matching [`apply_layout_mode`]'s own empty-`changes` contract.
pub fn snapshot_after_model_edit(
    graph: &LayoutGraph,
    snapshot: &LayoutSnapshot,
    added_ids: &[EntityId],
) -> LayoutSnapshot {
    let changes: Vec<ModelChange> = added_ids.iter().cloned().map(ModelChange::Added).collect();
    apply_layout_mode(graph, snapshot, &changes)
}

/// The off-thread compute step behind a `LayoutHistory` undo/redo restore
/// (`crate::diagram_layout_controller`'s own `undoLayout`): recomputes full
/// routing for `snapshot`'s own stored positions, taken verbatim — never a
/// fresh [`place_packed`] call. Reuses [`outcome_for_placement`], the exact
/// same routing half [`compute_layout`] itself uses, over a [`Placement`]
/// built straight from `snapshot`'s own positions.
pub fn compute_outcome_for_snapshot(
    graph: &LayoutGraph,
    snapshot: &LayoutSnapshot,
) -> DiagramLayoutOutcome {
    let placement = Placement::from_positions(
        snapshot
            .positions()
            .map(|position| (position.entity_id().clone(), position.position())),
    );
    outcome_for_placement(graph, &placement)
}

/// Submits [`compute_outcome_for_snapshot`] for off-thread computation
/// through `submit` — the `LayoutHistory`-restore analogue of
/// [`submit_layout_job`]/[`submit_drag_reroute_job`],
/// `crate::diagram_layout_controller`'s own `undoLayout`.
pub fn submit_outcome_for_snapshot_job(
    submit: &LayoutJobSubmitter,
    graph: LayoutGraph,
    snapshot: LayoutSnapshot,
    on_outcome: Box<dyn FnOnce(DiagramLayoutOutcome) + Send>,
) -> Box<dyn CancellationHandle> {
    submit(
        Box::new(move || compute_outcome_for_snapshot(&graph, &snapshot)),
        on_outcome,
    )
}

/// Task 21's own progressive-reveal batch size (module doc's "Task 21"
/// section, item 2) — shared by [`TableNodeModelState`] and
/// [`ConnectorModelState`]: the number of additional rows
/// `next_reveal_range`/`advance_reveal` expose per reveal step, and the
/// number `set_rows` exposes synchronously on a fresh load. One shared
/// constant, not two independently tunable ones, deliberately: a table
/// delegate (`Rectangle` + `DragHandler` + `Timer` + `Text`,
/// `crates/ui/qml/DiagramCanvas.qml`) is heavier to instantiate than a
/// connector delegate (`Shape` + `ShapePath` + `PathPolyline`), so sizing
/// both to the *heavier* one's own comfortable per-batch cost is
/// conservative for connectors, not a compromise. `40` is a local,
/// documented judgment call — mirrors `DiagramCanvas.qml`'s own
/// `dragThrottle` interval's identical "a local, tunable QML constant...
/// tunable later without any interface change" framing: small enough that
/// one batch's own delegate-construction burst stays comfortably under a
/// single frame's budget even for the heavier table delegates, large enough
/// that this feature's own ~200-table calibrated target
/// (`crates/core/src/layout/calibration.rs`'s `large_graph` fixture, tasks
/// 15-17) fully reveals in a handful of ticks, not dozens.
pub const REVEAL_BATCH_SIZE: usize = 40;

/// The reveal-window handling every `set_rows` call applies, shared by
/// [`TableNodeModelState::set_rows`] and [`ConnectorModelState::set_rows`] —
/// module doc's "Task 21 amendment" section has the full "same row count =
/// same-schema re-route, preserve; different row count = fresh load,
/// restart" rationale, including this heuristic's documented residual
/// imprecision. `previous_len`/`previous_revealed` are the state's own
/// values immediately *before* this `set_rows` call; `new_len` is the row
/// count the call was just handed. One shared definition rather than two
/// independently drifting copies, mirroring [`REVEAL_BATCH_SIZE`]'s own
/// "one shared constant" rationale above.
fn reveal_window_for_set_rows(
    previous_len: usize,
    previous_revealed: usize,
    new_len: usize,
) -> usize {
    if new_len == previous_len {
        // Same row count as the immediately prior set_rows call — read as a
        // same-schema re-route (task 20's drag/commit shape), never a fresh
        // load: preserve whatever was already revealed, clamped defensively
        // to the new length (never actually shrinks it, since revealed was
        // already <= previous_len == new_len).
        previous_revealed.min(new_len)
    } else {
        // A genuinely different row count — the real "fresh load" signal
        // (module doc's own examples: 0 rows -> N on the very first
        // load_graph, or a structurally different schema superseding an
        // already-loaded one). Restart at one batch.
        new_len.min(REVEAL_BATCH_SIZE)
    }
}

/// The pure row-storage layer behind
/// `crate::diagram_table_model::qobject::DiagramTableModel` — mirrors
/// `crate::workspace_model_state::WorkspaceModelState`'s own
/// `rows`/`row_count`/`row` shape, applied to [`TableNodeRow`] instead of a
/// flattened tree, extended by task 21's own progressive-reveal window
/// (module doc's "Task 21" section, item 2): `rows` always holds every row
/// the last `set_rows` call was handed, but `row_count`/`row` only ever
/// expose the first `revealed` of them. `revealed` is recomputed on every
/// `set_rows` call through [`reveal_window_for_set_rows`] (module doc's
/// "Task 21 amendment" section): a fresh load (a row count different from
/// the immediately prior call) restarts progressive reveal at
/// `min(rows.len(), REVEAL_BATCH_SIZE)`; a same-schema re-route (task 20's
/// own `drag_table`/`commit_table_drag`, always the *same* row count as the
/// call before it) preserves whatever was already revealed instead of
/// collapsing back to one batch. Either way, the window still only ever
/// grows one [`REVEAL_BATCH_SIZE`] step at a time from wherever it starts,
/// through [`Self::next_reveal_range`]/[`Self::advance_reveal`].
#[derive(Debug, Default)]
pub struct TableNodeModelState {
    rows: Vec<TableNodeRow>,
    revealed: usize,
}

impl TableNodeModelState {
    /// Replaces every row wholesale — the bridge's own `setRows` always
    /// brackets this with `beginResetModel`/`endResetModel`
    /// (`crate::diagram_table_model`'s own doc). Recomputes the reveal
    /// window through [`reveal_window_for_set_rows`] — this type's own doc,
    /// module doc's "Task 21 amendment" section.
    pub fn set_rows(&mut self, rows: Vec<TableNodeRow>) {
        self.revealed = reveal_window_for_set_rows(self.rows.len(), self.revealed, rows.len());
        self.rows = rows;
    }

    /// The number of rows currently *exposed* — task 21's own reveal
    /// window, never more than what the last `set_rows` call was handed.
    pub fn row_count(&self) -> usize {
        self.revealed
    }

    /// `None` for any index at or beyond the current reveal window, even
    /// though the underlying row already exists in `rows` — an unrevealed
    /// row is unreachable through this method on purpose, the entire point
    /// of task 21's own progressive-reveal mechanism.
    pub fn row(&self, index: usize) -> Option<&TableNodeRow> {
        if index >= self.revealed {
            return None;
        }
        self.rows.get(index)
    }

    /// The `[first, last]` inclusive row-index range the *next*
    /// [`Self::advance_reveal`] call would newly expose, or `None` if every
    /// row the last `set_rows` call was handed is already revealed. A pure,
    /// read-only query — so `crate::diagram_table_model::qobject::
    /// DiagramTableModel::reveal_more` can call the real `beginInsertRows`
    /// with the correct range *before* mutating `revealed` at all
    /// (`QAbstractItemModel`'s own bracketing contract: `beginInsertRows`
    /// must precede the actual change it announces —
    /// `crate::definitions_model`'s own "Sequencing row-change calls"
    /// section, the identical discipline applied here).
    pub fn next_reveal_range(&self) -> Option<(usize, usize)> {
        if self.revealed >= self.rows.len() {
            return None;
        }
        let first = self.revealed;
        let last = (first + REVEAL_BATCH_SIZE).min(self.rows.len()) - 1;
        Some((first, last))
    }

    /// The mutating half of [`Self::next_reveal_range`]: advances `revealed`
    /// through `last` (inclusive) — called only after the bridge's own
    /// `beginInsertRows` has already fired for the identical range.
    /// `.max(self.revealed)` makes a call with a `last` at or behind the
    /// current `revealed` position a safe no-op rather than ever shrinking
    /// the window; `.min(self.rows.len())` caps it at the real row count —
    /// both defensive against a caller-side misuse this module's own real
    /// caller (`reveal_more`, always fed straight from a
    /// [`Self::next_reveal_range`] result) never actually triggers.
    pub fn advance_reveal(&mut self, last: usize) {
        self.revealed = self.revealed.max(last + 1).min(self.rows.len());
    }
}

/// The pure row-storage layer behind
/// `crate::diagram_connector_model::qobject::DiagramConnectorModel` —
/// mirrors [`TableNodeModelState`] exactly, applied to [`ConnectorRow`],
/// including task 21's own progressive-reveal window (that type's own doc
/// has the full design).
#[derive(Debug, Default)]
pub struct ConnectorModelState {
    rows: Vec<ConnectorRow>,
    revealed: usize,
}

impl ConnectorModelState {
    /// See [`TableNodeModelState::set_rows`].
    pub fn set_rows(&mut self, rows: Vec<ConnectorRow>) {
        self.revealed = reveal_window_for_set_rows(self.rows.len(), self.revealed, rows.len());
        self.rows = rows;
    }

    /// See [`TableNodeModelState::row_count`].
    pub fn row_count(&self) -> usize {
        self.revealed
    }

    /// See [`TableNodeModelState::row`].
    pub fn row(&self, index: usize) -> Option<&ConnectorRow> {
        if index >= self.revealed {
            return None;
        }
        self.rows.get(index)
    }

    /// See [`TableNodeModelState::next_reveal_range`].
    pub fn next_reveal_range(&self) -> Option<(usize, usize)> {
        if self.revealed >= self.rows.len() {
            return None;
        }
        let first = self.revealed;
        let last = (first + REVEAL_BATCH_SIZE).min(self.rows.len()) - 1;
        Some((first, last))
    }

    /// See [`TableNodeModelState::advance_reveal`].
    pub fn advance_reveal(&mut self, last: usize) {
        self.revealed = self.revealed.max(last + 1).min(self.rows.len());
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

        // --- Task 21: progressive reveal (module doc's "Task 21" section,
        // item 2) -----------------------------------------------------------

        fn table_rows(n: usize) -> Vec<TableNodeRow> {
            (0..n)
                .map(|i| TableNodeRow {
                    node_id: format!("t{i}"),
                    label: format!("s.t{i}"),
                    x: i as f64,
                    y: 0.0,
                    width: NODE_WIDTH,
                    height: NODE_HEIGHT,
                })
                .collect()
        }

        fn connector_rows(n: usize) -> Vec<ConnectorRow> {
            (0..n)
                .map(|i| ConnectorRow {
                    source_id: format!("s{i}"),
                    target_id: format!("t{i}"),
                    points: vec![(i as f64, 0.0), (i as f64, 10.0)],
                    fallback: false,
                })
                .collect()
        }

        #[test]
        fn a_table_row_count_at_or_below_the_batch_size_is_fully_revealed_immediately() {
            let mut state = TableNodeModelState::default();
            state.set_rows(table_rows(REVEAL_BATCH_SIZE));

            assert_eq!(state.row_count(), REVEAL_BATCH_SIZE);
            assert!(
                state.next_reveal_range().is_none(),
                "nothing left to progressively reveal when the whole set already fit in one batch"
            );
        }

        #[test]
        fn a_table_row_count_above_the_batch_size_exposes_only_the_first_batch_immediately() {
            let mut state = TableNodeModelState::default();
            let total = REVEAL_BATCH_SIZE * 3 + 7;

            state.set_rows(table_rows(total));

            assert_eq!(
                state.row_count(),
                REVEAL_BATCH_SIZE,
                "set_rows must not expose more than one batch synchronously — this is the \
                 count-based witness that a large schema's initial instantiation is deferred, \
                 not immediate"
            );
            assert!(
                state.row(REVEAL_BATCH_SIZE).is_none(),
                "a row beyond the first batch must not be reachable through row() yet, even \
                 though set_rows was handed the real underlying data for it"
            );
        }

        #[test]
        fn table_next_reveal_range_and_advance_reveal_grow_the_window_batch_by_batch_until_full() {
            let mut state = TableNodeModelState::default();
            let total = REVEAL_BATCH_SIZE * 2 + 5;
            state.set_rows(table_rows(total));

            let (first, last) = state
                .next_reveal_range()
                .expect("a second, partial batch remains beyond the first");
            assert_eq!(first, REVEAL_BATCH_SIZE);
            assert_eq!(last, REVEAL_BATCH_SIZE * 2 - 1);
            state.advance_reveal(last);
            assert_eq!(state.row_count(), REVEAL_BATCH_SIZE * 2);
            assert_eq!(
                state.row(REVEAL_BATCH_SIZE).unwrap().node_id,
                format!("t{REVEAL_BATCH_SIZE}"),
                "a newly revealed row must be reachable through row() immediately after \
                 advance_reveal"
            );

            let (first2, last2) = state
                .next_reveal_range()
                .expect("the final, short batch remains");
            assert_eq!(first2, REVEAL_BATCH_SIZE * 2);
            assert_eq!(
                last2,
                total - 1,
                "the final batch is clamped to the real row count, not a full REVEAL_BATCH_SIZE"
            );
            state.advance_reveal(last2);
            assert_eq!(state.row_count(), total);

            assert!(
                state.next_reveal_range().is_none(),
                "nothing left to reveal once every row set_rows was handed is exposed"
            );
        }

        #[test]
        fn a_fresh_table_set_rows_restarts_progressive_reveal_even_after_a_prior_full_reveal() {
            // The second set_rows call below deliberately carries a
            // *different* row count from the first — the real "fresh load"
            // signal `reveal_window_for_set_rows` restarts on (module doc's
            // "Task 21 amendment" section). A same-count second call is a
            // different scenario entirely (a task-20 same-schema re-route,
            // which must NOT restart) — proven separately by
            // `a_same_row_count_set_rows_call_preserves_the_reveal_window_instead_of_restarting_it`
            // below, so this test's own row counts are chosen to avoid
            // conflating the two.
            let mut state = TableNodeModelState::default();
            let total = REVEAL_BATCH_SIZE + 3;
            state.set_rows(table_rows(total));
            while let Some((_, last)) = state.next_reveal_range() {
                state.advance_reveal(last);
            }
            assert_eq!(state.row_count(), total, "precondition: fully revealed");

            let fresh_total = REVEAL_BATCH_SIZE * 2 + 9; // genuinely different from `total`
            state.set_rows(table_rows(fresh_total)); // a second, fresh load

            assert_eq!(
                state.row_count(),
                REVEAL_BATCH_SIZE.min(fresh_total),
                "a fresh set_rows call (a genuinely different row count) must restart \
                 progressive reveal, not inherit the prior fully-revealed state"
            );
        }

        // --- F1 (cascade-review amendment): a same-row-count set_rows
        // call — task 20's own drag_table/commit_table_drag re-route shape
        // — must preserve the reveal window rather than collapsing it back
        // to REVEAL_BATCH_SIZE (module doc's "Task 21 amendment" section) --

        #[test]
        fn a_same_row_count_set_rows_call_preserves_the_reveal_window_instead_of_restarting_it() {
            // Mirrors crate::diagram_layout_controller's own
            // commit_table_drag, which resets the table model with the same
            // node count every time (only positions move) — before this
            // fix, this collapsed row_count() back to REVEAL_BATCH_SIZE on
            // every drag commit, precisely on a schema large enough to have
            // more than one batch outstanding.
            let mut state = TableNodeModelState::default();
            let total = REVEAL_BATCH_SIZE * 3 + 7;
            state.set_rows(table_rows(total));
            // Reveal well past the first batch, short of full, so a
            // collapse-to-REVEAL_BATCH_SIZE regression is unambiguously
            // distinguishable from "preserved".
            let (_, last) = state
                .next_reveal_range()
                .expect("a second batch remains beyond the first");
            state.advance_reveal(last);
            let revealed_before = state.row_count();
            assert!(
                revealed_before > REVEAL_BATCH_SIZE,
                "precondition: more than one batch already revealed"
            );
            assert!(
                revealed_before < total,
                "precondition: not yet fully revealed"
            );

            // A same-row-count re-route: identical node set, one position
            // changed — exactly what a drag commit hands set_rows.
            let mut rerouted = table_rows(total);
            rerouted[0].x = 999.0;
            rerouted[0].y = 999.0;
            state.set_rows(rerouted);

            assert_eq!(
                state.row_count(),
                revealed_before,
                "a same-row-count set_rows call (a drag re-route) must preserve the current \
                 reveal window, not collapse back to REVEAL_BATCH_SIZE"
            );
        }

        #[test]
        fn a_same_row_count_set_rows_call_on_an_already_fully_revealed_table_state_stays_fully_revealed()
         {
            // The commit_table_drag shape on a schema that had already
            // finished progressively revealing entirely: the fix must not
            // regress this simpler case either.
            let mut state = TableNodeModelState::default();
            let total = REVEAL_BATCH_SIZE + 3;
            state.set_rows(table_rows(total));
            while let Some((_, last)) = state.next_reveal_range() {
                state.advance_reveal(last);
            }
            assert_eq!(state.row_count(), total, "precondition: fully revealed");

            let mut rerouted = table_rows(total);
            rerouted[0].x = 12.0;
            state.set_rows(rerouted);

            assert_eq!(
                state.row_count(),
                total,
                "a same-row-count re-route over an already-fully-revealed state must remain \
                 fully revealed, never re-batch"
            );
        }

        #[test]
        fn a_connector_row_count_above_the_batch_size_exposes_only_the_first_batch_immediately() {
            let mut state = ConnectorModelState::default();
            let total = REVEAL_BATCH_SIZE * 2 + 1;

            state.set_rows(connector_rows(total));

            assert_eq!(state.row_count(), REVEAL_BATCH_SIZE);
            assert!(state.row(REVEAL_BATCH_SIZE).is_none());
        }

        #[test]
        fn connector_next_reveal_range_and_advance_reveal_eventually_reveal_every_row() {
            let mut state = ConnectorModelState::default();
            let total = REVEAL_BATCH_SIZE * 2 + 5;
            state.set_rows(connector_rows(total));

            let mut batches = 0;
            while let Some((_, last)) = state.next_reveal_range() {
                state.advance_reveal(last);
                batches += 1;
            }

            assert_eq!(
                state.row_count(),
                total,
                "no connector is permanently hidden"
            );
            assert_eq!(
                batches, 2,
                "REVEAL_BATCH_SIZE * 2 + 5 total rows, REVEAL_BATCH_SIZE already revealed \
                 synchronously by set_rows, needs exactly two more batches to finish"
            );
        }

        #[test]
        fn a_same_row_count_connector_set_rows_call_preserves_the_reveal_window_instead_of_restarting_it()
         {
            // Mirrors crate::diagram_layout_controller's own drag_table live
            // tick, which resets *only* the connector model, at the same
            // connector count, roughly every 80 ms for as long as a drag
            // lasts — before this fix, a schema with more than one
            // connector batch outstanding would collapse back to
            // REVEAL_BATCH_SIZE on every single tick.
            let mut state = ConnectorModelState::default();
            let total = REVEAL_BATCH_SIZE * 3 + 2;
            state.set_rows(connector_rows(total));
            let (_, last) = state
                .next_reveal_range()
                .expect("a second batch remains beyond the first");
            state.advance_reveal(last);
            let revealed_before = state.row_count();
            assert!(
                revealed_before > REVEAL_BATCH_SIZE,
                "precondition: more than one batch already revealed"
            );
            assert!(
                revealed_before < total,
                "precondition: not yet fully revealed"
            );

            // A same-row-count re-route: identical connector set, geometry
            // changed — exactly what a live drag tick hands set_rows.
            let mut rerouted = connector_rows(total);
            rerouted[0].points = vec![(500.0, 500.0), (600.0, 600.0)];
            state.set_rows(rerouted);

            assert_eq!(
                state.row_count(),
                revealed_before,
                "a same-row-count set_rows call (a live drag tick's re-route) must preserve the \
                 current reveal window, not collapse back to REVEAL_BATCH_SIZE"
            );
        }
    }

    // --- Task 22: reset_needs_confirmation / snapshot_after_reset /
    // compute_outcome_for_snapshot ------------------------------------------

    mod reset_and_undo_tests {
        use super::*;

        fn snapshot_with(entries: &[(&str, f64, f64, bool)]) -> LayoutSnapshot {
            let mut snapshot = LayoutSnapshot::new();
            for &(node_id, x, y, user_owned) in entries {
                snapshot.set_position(NodePosition::new(
                    id(node_id),
                    Position::new(x, y),
                    user_owned,
                ));
            }
            snapshot
        }

        /// A [`DiagramLayoutArrangement`] carrying exactly `entries`' own
        /// positions and no connectors — built through the real
        /// [`arrangement_from_outcome`] round-trip (never a hand-rolled
        /// `Placement`), so these tests exercise
        /// [`full_snapshot_for_reset`] against the same real shape
        /// `crate::diagram_layout_controller`'s own `self.arrangement`
        /// field actually carries.
        fn arrangement_with(entries: &[(&str, f64, f64)]) -> DiagramLayoutArrangement {
            let outcome = DiagramLayoutOutcome {
                tables: entries
                    .iter()
                    .map(|&(node_id, x, y)| TableNodeRow {
                        node_id: node_id.to_string(),
                        label: format!("s.{node_id}"),
                        x,
                        y,
                        width: NODE_WIDTH,
                        height: NODE_HEIGHT,
                    })
                    .collect(),
                connectors: vec![],
            };
            arrangement_from_outcome(&outcome)
        }

        #[test]
        fn an_empty_snapshot_needs_no_confirmation() {
            assert!(!reset_needs_confirmation(&LayoutSnapshot::new()));
        }

        #[test]
        fn a_snapshot_with_only_engine_owned_positions_needs_no_confirmation() {
            let snapshot = snapshot_with(&[("a", 0.0, 0.0, false), ("b", 10.0, 10.0, false)]);
            assert!(!reset_needs_confirmation(&snapshot));
        }

        #[test]
        fn a_snapshot_with_at_least_one_user_owned_position_needs_confirmation() {
            let snapshot = snapshot_with(&[("a", 0.0, 0.0, false), ("b", 10.0, 10.0, true)]);
            assert!(reset_needs_confirmation(&snapshot));
        }

        #[test]
        fn reset_needs_confirmation_never_mutates_its_argument() {
            // A pure-read regression fence: calling this query any number of
            // times must never itself change what a *second* call reports --
            // the property spec.md's own "cancelled ... no change to the
            // arrangement" exception ultimately depends on.
            let snapshot = snapshot_with(&[("a", 0.0, 0.0, true)]);
            let before = snapshot.clone();

            let _ = reset_needs_confirmation(&snapshot);
            let _ = reset_needs_confirmation(&snapshot);

            assert_eq!(snapshot, before);
        }

        // --- full_snapshot_for_reset: the completeness fix (module doc's
        // "Why the pre-reset history entry cannot simply be layout_snapshot
        // cloned bare" section) --------------------------------------------

        #[test]
        fn full_snapshot_for_reset_includes_every_arrangement_node_even_ones_layout_snapshot_has_never_recorded()
         {
            let arrangement = arrangement_with(&[("a", 0.0, 0.0), ("b", 300.0, 0.0)]);
            // layout_snapshot only ever recorded "a" -- "b" was never
            // dragged, and load_graph never writes either node into
            // layout_snapshot at all (module doc's own "Why the pre-reset
            // history entry..." section) -- exactly the real-world shape
            // this function exists to complete.
            let layout_snapshot = snapshot_with(&[("a", 0.0, 0.0, true)]);

            let result = full_snapshot_for_reset(&arrangement, &layout_snapshot);

            assert_eq!(
                result.node_count(),
                2,
                "every node in the arrangement must get an entry, not just the ones \
                 layout_snapshot already knew about"
            );
            assert!(
                result.position_of(&id("b")).is_some(),
                "\"b\" was never dragged and layout_snapshot never recorded it, but it is still \
                 a real node in the current arrangement -- it must not be dropped"
            );
        }

        #[test]
        fn full_snapshot_for_reset_over_an_arrangement_with_no_prior_drag_at_all_marks_every_position_engine_owned()
         {
            // The total-loss scenario: a fresh load, no drag, reset before
            // anything was ever recorded in layout_snapshot.
            let arrangement = arrangement_with(&[("a", 0.0, 0.0), ("b", 300.0, 0.0)]);
            let layout_snapshot = LayoutSnapshot::new();

            let result = full_snapshot_for_reset(&arrangement, &layout_snapshot);

            assert_eq!(result.node_count(), 2);
            for position in result.positions() {
                assert!(!position.user_owned());
            }
        }

        #[test]
        fn full_snapshot_for_reset_preserves_user_owned_from_layout_snapshot_for_recorded_nodes() {
            let arrangement = arrangement_with(&[("a", 111.0, 222.0), ("b", 300.0, 0.0)]);
            let layout_snapshot = snapshot_with(&[("a", 111.0, 222.0, true)]);

            let result = full_snapshot_for_reset(&arrangement, &layout_snapshot);

            assert!(
                result.position_of(&id("a")).unwrap().user_owned(),
                "a node layout_snapshot already recorded as user-owned must stay user-owned"
            );
            assert!(
                !result.position_of(&id("b")).unwrap().user_owned(),
                "a node layout_snapshot never recorded must default to engine-owned, never \
                 user-owned"
            );
        }

        #[test]
        fn full_snapshot_for_reset_uses_the_arrangement_own_current_position_never_a_stale_layout_snapshot_one()
         {
            let arrangement = arrangement_with(&[("a", 999.0, 888.0)]);
            // A stale position layout_snapshot happens to still carry for
            // "a" -- must never leak into the result: only user_owned is
            // ever read from layout_snapshot, never the position itself.
            let layout_snapshot = snapshot_with(&[("a", 1.0, 2.0, true)]);

            let result = full_snapshot_for_reset(&arrangement, &layout_snapshot);

            assert_eq!(
                result.position_of(&id("a")).unwrap().position(),
                Position::new(999.0, 888.0),
                "the arrangement's own current position must win, never a stale \
                 layout_snapshot one"
            );
        }

        #[test]
        fn full_snapshot_for_reset_carries_the_current_layout_mode_over_unchanged() {
            let arrangement = arrangement_with(&[("a", 0.0, 0.0)]);
            let mut layout_snapshot = LayoutSnapshot::new();
            layout_snapshot.set_layout_mode(LayoutMode::Automatic);

            let result = full_snapshot_for_reset(&arrangement, &layout_snapshot);

            assert_eq!(result.layout_mode(), LayoutMode::Automatic);
        }

        #[test]
        fn full_snapshot_for_reset_over_an_empty_arrangement_is_an_empty_snapshot() {
            let arrangement = arrangement_with(&[]);

            let result = full_snapshot_for_reset(&arrangement, &LayoutSnapshot::new());

            assert_eq!(result.node_count(), 0);
        }

        #[test]
        fn snapshot_after_reset_marks_every_position_engine_owned() {
            let outcome = DiagramLayoutOutcome {
                tables: vec![
                    TableNodeRow {
                        node_id: "a".to_string(),
                        label: "s.a".to_string(),
                        x: 0.0,
                        y: 0.0,
                        width: NODE_WIDTH,
                        height: NODE_HEIGHT,
                    },
                    TableNodeRow {
                        node_id: "b".to_string(),
                        label: "s.b".to_string(),
                        x: 300.0,
                        y: 0.0,
                        width: NODE_WIDTH,
                        height: NODE_HEIGHT,
                    },
                ],
                connectors: vec![],
            };

            let result = snapshot_after_reset(LayoutMode::Preserve, &outcome);

            assert_eq!(result.node_count(), 2);
            for position in result.positions() {
                assert!(
                    !position.user_owned(),
                    "a reset's own freshly computed positions must never be marked user-owned, \
                     even for a node that was user-owned before the reset"
                );
            }
        }

        #[test]
        fn snapshot_after_reset_carries_the_current_mode_over_unchanged() {
            let outcome = DiagramLayoutOutcome {
                tables: vec![TableNodeRow {
                    node_id: "a".to_string(),
                    label: "s.a".to_string(),
                    x: 0.0,
                    y: 0.0,
                    width: NODE_WIDTH,
                    height: NODE_HEIGHT,
                }],
                connectors: vec![],
            };

            let preserved = snapshot_after_reset(LayoutMode::Preserve, &outcome);
            assert_eq!(preserved.layout_mode(), LayoutMode::Preserve);

            let automatic = snapshot_after_reset(LayoutMode::Automatic, &outcome);
            assert_eq!(
                automatic.layout_mode(),
                LayoutMode::Automatic,
                "a reset must never silently change the persisted mode flag either way"
            );
        }

        #[test]
        fn compute_outcome_for_snapshot_routes_the_exact_positions_given_never_recomputing_them() {
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);
            let mut snapshot = LayoutSnapshot::new();
            snapshot.set_position(NodePosition::new(id("a"), Position::new(0.0, 0.0), true));
            snapshot.set_position(NodePosition::new(
                id("b"),
                Position::new(900.0, 900.0),
                false,
            ));

            let outcome = compute_outcome_for_snapshot(&graph, &snapshot);

            assert_eq!(outcome.tables.len(), 2);
            let a = outcome
                .tables
                .iter()
                .find(|row| row.node_id == "a")
                .unwrap();
            let b = outcome
                .tables
                .iter()
                .find(|row| row.node_id == "b")
                .unwrap();
            assert_eq!(
                (a.x, a.y),
                (0.0, 0.0),
                "the exact given position must be reproduced, not recomputed by place_packed"
            );
            assert_eq!((b.x, b.y), (900.0, 900.0));
            assert_eq!(
                outcome.connectors.len(),
                1,
                "the single real FK edge must still be routed around the given positions"
            );
        }

        #[test]
        fn compute_outcome_for_snapshot_never_reintroduces_a_node_absent_from_the_snapshot() {
            // A defensive proof that this function is a pure function of
            // `snapshot` alone: a node graph carries but snapshot does not
            // must not appear in the result (mirrors outcome_from's own
            // "fail-safe, not fail-closed" stance for a node absent from
            // Placement).
            let graph = graph_with(&[("a", "s.a"), ("b", "s.b")], &[("a", "b")]);
            let mut snapshot = LayoutSnapshot::new();
            snapshot.set_position(NodePosition::new(id("a"), Position::new(0.0, 0.0), true));

            let outcome = compute_outcome_for_snapshot(&graph, &snapshot);

            assert_eq!(outcome.tables.len(), 1);
            assert_eq!(outcome.tables[0].node_id, "a");
        }
    }

    // --- Task 22 (model-editing): FR-003 new-node handoff -----------------

    mod new_node_placement_tests {
        use super::*;
        use pg_schema_core::layout::{assign_layers, place, place_packed};

        #[test]
        fn preserve_mode_places_a_new_node_without_moving_user_owned_positions() {
            let before = graph_with(&[("a", "s.a"), ("c", "s.c")], &[("a", "c")]);
            let placed = place(&before, &assign_layers(&before));
            let a_before = placed.position_of(&id("a")).unwrap();
            let c_before = placed.position_of(&id("c")).unwrap();

            let mut snapshot = LayoutSnapshot::new();
            snapshot.set_position(NodePosition::new(id("a"), a_before, true));
            snapshot.set_position(NodePosition::new(id("c"), c_before, false));

            let after = graph_with(
                &[("a", "s.a"), ("b", "s.b"), ("c", "s.c")],
                &[("a", "b"), ("b", "c"), ("a", "c")],
            );
            let full = place_packed(&after);
            assert_ne!(
                full.position_of(&id("c")).unwrap().y,
                c_before.y,
                "precondition: a full re-layout is expected to move c"
            );

            let result = snapshot_after_model_edit(&after, &snapshot, &[id("b")]);

            assert_eq!(result.layout_mode(), LayoutMode::Preserve);
            assert_eq!(result.node_count(), 3);
            let a = result.position_of(&id("a")).unwrap();
            assert_eq!(a.position(), a_before);
            assert!(a.user_owned());
            let c = result.position_of(&id("c")).unwrap();
            assert_eq!(c.position(), c_before);
            assert!(!c.user_owned());
            let b = result.position_of(&id("b")).unwrap();
            assert!(!b.user_owned());
        }

        #[test]
        fn empty_added_ids_leave_the_snapshot_byte_identical() {
            let graph = graph_with(&[("a", "s.a")], &[]);
            let mut snapshot = LayoutSnapshot::new();
            snapshot.set_position(NodePosition::new(id("a"), Position::new(10.0, 20.0), true));

            let result = snapshot_after_model_edit(&graph, &snapshot, &[]);

            assert_eq!(result, snapshot);
        }
    }
}
