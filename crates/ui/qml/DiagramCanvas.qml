pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Shapes
import PgSchema.ConnectionManagement 1.0

// Renders one schema diagram's already-computed layout
// (`specs/diagram-layout/tasks.md` task 19: "canvas — table scene-graph
// items + connector geometry rendering"): a table box per placed node
// (`tableModel`) and a right-angle connector per routed FK (`connectorModel`),
// the latter rendered with Qt Quick Shapes per docs/standards/QT-QML.md's
// own component-palette mandate — "Qt Quick Shapes for vector geometry
// (relationship edges in the diagram, FR-003/FR-004)" — rather than any
// hand-rolled QSGNode or immediate-mode Canvas item. Purely declarative: no
// business logic in JavaScript anywhere in this file (docs/standards/QT-QML.md);
// every geometry decision (positions, polyline points, the routed/fallback
// distinction) is already-computed data arriving through the two models'
// own roles, per `crate::diagram_canvas_state`'s own module doc.
//
// ## Task 20: pan, zoom, and per-table drag with live re-route
//
// `specs/diagram-layout/tasks.md` task 20 adds three interactions on top of
// task 19's own static rendering, all declared on `root` (the viewport) and
// `contentArea` (the single wrapper `Item` every table/connector now renders
// inside, so one transform pans/zooms the whole diagram as one unit):
//
// - **Pan** — a background `DragHandler` (`panHandler`), declared directly
//   on `root`, targets `contentArea`. No `Flickable`: this canvas already
//   needs a *second*, independent `DragHandler` per table delegate below
//   (task 20's own "table drag" requirement) — a `Flickable` wraps its
//   content in flickable-specific interaction machinery of its own that
//   would compete with those per-table handlers for the same drag gesture,
//   whereas a plain background `DragHandler` on a content wrapper `Item` is
//   just one more pointer handler in the same family as every other one on
//   this canvas, participating in the exact same grab-arbitration Qt Quick
//   already uses to resolve them (below). This is ADR-005's own "custom
//   items on the Qt Quick scene graph" approach applied to interaction, not
//   just rendering.
// - **Zoom** — `pinchHandler` (touch/trackpad pinch, via `PinchHandler`) and
//   `wheelHandler` (mouse wheel, via `WheelHandler`) both scale the same
//   `contentArea`, clamped to `root.minZoom`/`root.maxZoom` (25%–400%: a
//   schema diagram's own reasonable working range — zoomed out enough to
//   see this feature's own ~200-table performance target at a glance,
//   zoomed in enough to read a table's own label comfortably; a plain,
//   local, tunable QML constant, not a value any Rust/Qt contract fixes).
//   `pinchHandler` uses `scaleAxis.minimum`/`maximum` (Qt 6.5+'s own
//   replacement for the deprecated `minimumScale`/`maximumScale` — this
//   project's own "Qt 6.5+ only" floor, docs/standards/QT-QML.md, makes the
//   deprecated pair pure downside) and disables its own translation/rotation
//   axes (`xAxis`/`yAxis`/`rotationAxis`, all `enabled: false`) so a pinch
//   gesture *only* zooms — panning stays `panHandler`'s own, single
//   responsibility, and a two-finger twist never spins a diagram whose
//   connectors are exclusively axis-aligned (spec.md's own "right-angle
//   lines" invariant would look broken under any rotation). `wheelHandler`
//   has no built-in min/max clamp of its own to reuse (`WheelHandler`'s
//   `property`-driven auto-apply has no documented bound), so its own
//   `onWheel` handler multiplies and clamps `contentArea.scale` directly —
//   a few lines of trivial view-state glue, squarely within
//   docs/standards/QT-QML.md's "JavaScript in QML is limited to trivial
//   glue" allowance, not business logic.
// - **Table drag** — each table delegate gets its *own* `DragHandler`
//   (`dragHandler`, `target: tableDelegate`), so dragging updates the
//   delegate's own `x`/`y` directly and immediately: the table visually
//   follows the cursor with no Rust round-trip on the path at all (spec.md's
//   "the canvas stays fluid" criterion) — this deliberately *breaks* the
//   delegate's own `x: tableDelegate.model.x` binding for the duration of
//   the drag (an ordinary QML consequence of `DragHandler` assigning
//   `target.x`/`.y` directly), which self-heals the next time this
//   delegate's own model row is reset with a value that matches (task 19's
//   own `set_rows` semantics: a full `beginResetModel`/`endResetModel`
//   pair recreates every delegate fresh, rebinding it). A per-delegate
//   `dragThrottle` `Timer` (80 ms — roughly 12 updates/second: comfortably
//   perceptible as continuous/live to a human eye while bounding how often
//   `layoutController.dragTable(...)` — and therefore how many background
//   re-route jobs — a single fast drag gesture can ever trigger, regardless
//   of the input device's own raw pointer-move event rate; a local,
//   documented judgment call, tunable later without any interface change)
//   calls `layoutController.dragTable(nodeId, x, y)` while the drag is
//   active, and `layoutController.commitTableDrag(nodeId, x, y)` exactly
//   once, on release — `crate::diagram_layout_controller`'s own module doc
//   has the full drag-to-reroute pipeline, the throttling/coalescing design
//   (cancel-on-supersede on top of this cadence), and the explicit
//   in-memory-only persistence scope boundary; nothing about *how often* to
//   call these two invokables, or *what happens* once a re-route job
//   completes, is decided in this file.
//
// ### Why a background `DragHandler` does not fight a table's own
//
// `panHandler` is declared directly on `root`, covering the *whole* canvas
// area; each table's own `dragHandler` is declared on a *descendant* item
// (`tableDelegate`, nested inside `contentArea`, itself a child of `root`).
// Qt Quick's own pointer-handler grab arbitration gives a handler on a
// descendant item first refusal over the identical point before a handler on
// an ancestor item ever sees it — the standard, idiomatic shape for
// "background pan behind foreground drag targets" this project's own
// research (Qt's own `PointerHandler` documentation and examples) confirms,
// not a hand-rolled workaround: once a table's own `dragHandler` takes the
// exclusive grab for a press that started on it, `panHandler` never also
// starts a competing pan for that same gesture.
//
// ## Task 21: viewport-based progressive rendering
//
// `crate::diagram_canvas_state`'s own "Task 21" module-doc section has the
// full investigation (why a live model-level filtering proxy was
// investigated and rejected as unbuildable with this workspace's own
// `cxx-qt` 0.9.1 pin, and as a regression risk to pan/zoom's own
// zero-Rust-round-trip fluidity) and the two mechanisms it settled on.
// This file owns both halves of the QML side:
//
// - **Progressive reveal** (`revealTimer` below): `tableModel`/
//   `connectorModel` now expose newly (re)loaded rows in bounded batches,
//   not all at once — `revealTimer` calls each model's own `revealMore()`
//   invokable repeatedly, at a fixed cadence, until both report nothing
//   left to reveal, then stops itself. Started two ways, deliberately: once
//   from `Component.onCompleted` (catches a model that already had pending
//   rows *before* this component even existed — the common case, since a
//   real caller populates `tableModel`/`connectorModel` via
//   `DiagramLayoutController::load_graph` before ever mounting a canvas
//   around them), and once more from each model's own `onModelReset`
//   handler below (catches a *fresh* `set_rows` call arriving after this
//   component already exists — e.g. a later re-layout under the same live
//   canvas instance, task 22/23's own eventual concern). This second path
//   has no dedicated test of its own yet: this component has no live caller
//   that reloads an already-mounted canvas until those tasks wire one up —
//   the same "documented, not yet independently tested until a real caller
//   exists" stance `crate::diagram_layout_controller`'s own "Supersede
//   semantics" section already takes for `load_graph`'s cancel-on-supersede
//   path. Restarting an already-running `revealTimer` from a second trigger
//   is harmless
//   (`Timer.start()` on a running timer just keeps it running); this is not
//   the "polling timer" QT-QML.md's Performance section warns against
//   (`revealTimer` never idles indefinitely checking for a change — it
//   drives a bounded, known-finite sequence of reveal batches to
//   completion and explicitly stops itself, the same "do the next step of
//   a multi-step operation with a real yield between steps" role this
//   file's own established `dragThrottle` Timer (task 20, above) already
//   plays).
// - **Viewport-based visibility culling** (`nodeIntersectsViewport`,
//   `tableDelegate.visible` below): a table delegate's own `visible` is
//   bound to a live rectangle-intersection test between its own screen-
//   space rect (its `x`/`y`/`width`/`height`, transformed through
//   `contentArea`'s current pan/zoom) and `root`'s own `0, 0, width,
//   height` viewport rect — a plain QML property binding, re-evaluated
//   automatically whenever any dependency changes (a pan, a zoom, or a
//   live table drag moving `tableDelegate.x`/`y` directly), with no Rust
//   involvement at all. Deliberately scoped to table delegates only, not
//   connectors: a table delegate is the heavier one (`Rectangle` +
//   `DragHandler` + `Timer` + `Text`, vs. a connector's `Shape` +
//   `ShapePath` + `PathPolyline`), Qt Quick's own `Shape` item (especially
//   under `Shape.CurveRenderer`, already used below) already performs its
//   own internal bounds-based scene-graph culling that a plain `Rectangle`
//   has no equivalent of, and a geometrically correct connector-visibility
//   test would need reducing an arbitrary-length `points` array to a
//   bounding box in QML JavaScript — real risk of tipping past
//   docs/standards/QT-QML.md's own "JavaScript in QML is limited to
//   trivial glue" ceiling, unlike a table's fixed, four-comparison rect
//   test.
//
// ## Task 21 amendment: viewport culling must not cull a table mid-drag
//
// Investigated directly against Qt's own real source
// (`qt/qtdeclarative`, `src/quick/items/qquickitem.cpp`,
// `QQuickItemPrivate::setEffectiveVisibleRecur`, and
// `src/quick/util/qquickdeliveryagent.cpp`,
// `QQuickDeliveryAgentPrivate::removeGrabber`) rather than assumed: this is
// a real, confirmed interaction, not merely a theoretical one.
// `setEffectiveVisibleRecur` — which runs whenever an item's *effective*
// `visible` value changes, in either direction — unconditionally calls
// `agent->removeGrabber(q, /*mouse*/ true, /*touch*/ true, /*cancel*/ true)`
// on the item whose visibility just changed; `removeGrabber`'s own doc
// comment states plainly: "It is called in other cases, when the points may
// not be released, but the item nevertheless must lose its grab due to
// becoming disabled, invisible, etc." That `cancel = true` argument reaches
// `QQuickPointerHandler::onGrabChanged` (`src/quick/handlers/
// qquickpointerhandler.cpp`) as a `CancelGrabExclusive` transition, which
// calls `setActive(false)` on the handler that held the grab — for
// `dragHandler` below, exactly the same state change a normal drag release
// produces.
//
// The consequence for this file, before this fix: `tableDelegate`'s own
// `visible` binding culls a table the instant its screen-space rect stops
// intersecting the viewport — including *while* `dragHandler` still holds
// an active grab on it, mid-gesture, if the user drags a table far enough
// (or fast enough, faster than `dragThrottle`'s own 80 ms cadence) to cross
// entirely outside the visible viewport. The moment `visible` flips to
// `false`, the grab is force-cancelled per the mechanism above,
// `dragHandler.active` flips to `false`, and `onActiveChanged` below fires
// its release branch — calling `commitTableDrag` at whatever position the
// table happened to be at the instant it crossed the viewport edge, even
// though the user's pointer is still held down and still moving. Any
// further pointer movement is simply lost: the grab is gone, so nothing
// updates the delegate's `x`/`y` again until the user releases and starts a
// new gesture. This is a real, confusing UX break, not a cosmetic one.
//
// **Mitigation** (`tableDelegate.visible` below): a table currently being
// actively dragged is never culled, regardless of where it sits relative to
// the viewport — `visible: dragHandler.active || root.nodeIntersectsViewport(...)`.
// Referencing `dragHandler` ahead of its own declaration further down this
// same delegate is ordinary QML forward-reference (id-based bindings
// resolve after the whole delegate's object tree is instantiated, the same
// deferred-resolution this file already relies on for every other
// same-document `id` reference). This costs nothing in the common case — a
// table not currently being dragged still culls exactly as before, since
// `dragHandler.active` is `false` — and only ever keeps a delegate rendered
// (never invisible) for the comparatively rare duration of one active drag
// gesture, at this feature's own ~200-table scale a negligible addition to
// the always-fewer-than-200 currently-visible-or-dragged delegate count.
//
// **No dedicated regression test for this specific fix.** Reproducing the
// bug (or proving the fix) needs a *genuine*, held-down pointer gesture
// that physically crosses the viewport edge while still active — this
// crate's own established QML-test philosophy deliberately never
// synthesizes pointer gestures at all (`crates/ui/tests/import_wizard_qml.rs`'s
// own "the real component's own functions... not synthetic clicks"
// precedent, which this file's own module doc already cites for why
// `dragTable`/`commitTableDrag` are tested by calling the controller's real
// invokables directly rather than by driving a synthesized drag — see
// `crates/ui/tests/diagram_canvas_interaction_qml.rs`'s own module doc).
// Qt Quick's own `DragHandler.active` has no QML-writable setter either, so
// there is no way to force this specific grab-cancellation transition from
// a test without a real, held pointer gesture — building that would be a
// new, first-of-its-kind testing capability for this crate, a heavier
// change than this amendment's own scope warrants for one binding-level
// fix already justified directly against Qt's own source above. Accepted,
// documented, matching this crate's own established precedent for a
// behavior that is real and fixed but not independently exercised by an
// automated test until the infrastructure to do so exists (this file's own
// "second path has no dedicated test of its own yet" note, above, for the
// identical reason).
//
// ## Task 22: layout-mode toggle, reset command + confirmation dialog,
// ## corrupt-layout warning
//
// A small overlay toolbar (`overlayToolbar`, top-anchored) adds the
// user-facing surface `crate::diagram_layout_controller`'s own "Task 22"
// module-doc section builds the controller side of: a `Switch`
// (`modeSwitch`) bound to `layoutController.isAutomaticLayoutMode`/
// `setAutomaticLayoutMode(...)`, a `Button` (`resetButton`) that either
// calls `layoutController.resetLayout()` directly (nothing user-owned to
// lose) or opens `resetConfirmDialog` first when
// `layoutController.resetNeedsConfirmation()` is `true` — spec.md's own
// "asks confirmation when discarding user-owned positions" exception, and
// its paired one ("Reset cancelled … no change to the arrangement" — the
// dialog's own `No` button simply closes it, calling nothing) — and a
// `Button` (`undoButton`) that calls `layoutController.undoLayout()`.
// Mirrors `crates/ui/qml/DuplicateConnectionDialog.qml`'s own `Dialog {
// modal: true; standardButtons: … }` shape — this project's own established
// confirmation-dialog precedent — with `Dialog.Yes | Dialog.No` in place of
// `Dialog.Ok | Dialog.Cancel`: `DialogButtonBox`'s own role mapping treats
// `Yes` as an `AcceptRole` (fires `accepted`) and `No` as a `RejectRole`
// (fires `rejected`), the clearer semantic pairing for a yes/no
// confirmation prompt specifically, over Duplicate's own free-text-entry
// `Ok`/`Cancel` pairing.
//
// `recoveryWarningLabel`, top of the same toolbar, surfaces the
// corrupt-layout-data recovery warning: `Component.onCompleted` below reads
// `layoutController.takeRecoveryWarning()` once — the same one-shot
// drain-and-display idiom `ConnectionManager.qml`'s own
// `configRecoveryNotice` already establishes for the identical
// missing-or-corrupt-data recovery shape, applied here directly (`take`,
// not `has`). This component IS now hosted behind a lazy `Loader` —
// `specs/diagram-layout/tasks.md` task 24 mounted it behind
// `SchemaWorkspace.qml`'s own per-tab `diagramTabRepeater` — which reopens
// the identical "might never actually mount" race `ConnectionManager.qml`'s
// own `main.qml` fix (commit `99b6b99`) already solved once for the
// connection-management surface. The one-shot `take` here stays safe
// because task 24 handles the race one layer up, not inside this file:
// each `Loader`'s own `Component.onCompleted` (`SchemaWorkspace.qml`)
// peeks `WorkspaceModel::diagramLayoutControllerHasRecoveryWarning` — the
// `crate::diagram_layout_controller`'s own peek-based `hasRecoveryWarning`
// this paragraph used to describe as unused — and force-activates the
// Loader if a warning is pending on a tab the user hasn't visited yet, so
// by the time this component's own `Component.onCompleted` below ever
// runs and calls `take`, the Loader is guaranteed already active.
//
// ## Task 22 amendment: a real Undo control, and making the mode/undo
// ## surface genuinely reactive
//
// `undoButton` — mirroring `resetButton`'s own style and position in
// `overlayToolbar`'s `RowLayout` — calls `layoutController.undoLayout()`,
// `enabled` bound to `layoutController.canUndoLayout`. This closes a real
// gap the confirmation dialog's own copy already promised
// (`diagram-layout-reset-confirm-message`: "You can undo this afterward")
// but that, until this amendment, no control in this file ever delivered on
// — `undoLayout`/`canUndoLayout` were real, tested invokables/properties on
// the controller with nothing here ever calling either.
//
// Making that binding — and `modeSwitch.checked` above — genuinely live
// needed a second, paired fix: both `isAutomaticLayoutMode` and
// `canUndoLayout` are now genuine `#[qproperty]`s on
// `crate::diagram_layout_controller::qobject::DiagramLayoutController`
// (that file's own doc has the full design), not plain invokables. A plain
// invokable bound into a QML property expression (`checked:
// layoutController.isAutomaticLayoutMode()`) is evaluated once, at
// binding-creation time, and never again — QML's property system only
// re-evaluates a binding when a *property* it references changes; calling a
// plain function inside the expression creates no such dependency. Before
// this amendment that was merely a latent gap (nothing here ever called
// `undoLayout`, so the mode could never actually change through any path
// `modeSwitch`'s own one-shot read would miss) — adding `undoButton` above
// reopens it for real: `undoLayout`'s own restore path can genuinely change
// the effective mode (`crate::diagram_layout_controller`'s own
// `sync_layout_properties` doc has the exact reachable sequence), and with a
// real control now calling it, a stale, one-shot `checked:` binding would go
// visibly wrong in front of a real user. Both bindings below now read
// genuine properties (`layoutController.isAutomaticLayoutMode`/
// `.canUndoLayout`, no parentheses — a property read, not a function call),
// re-evaluating automatically through every path that can change either:
// the switch's own `setAutomaticLayoutMode`, a reset, or an undo.
//
// `undoButton.enabled` needs nothing further: `Button.enabled` is never
// itself written to by user interaction (clicking a button does not assign
// its own `enabled`), so the plain declarative binding above stays alive
// for the component's entire lifetime — the general QML case, and the one
// every other `enabled: bridge.canX`-shaped binding in this crate already
// relies on (`crates/ui/qml/UndoRedoController.qml`'s own `canUndo`/
// `canRedo`-bound `Action`s).
//
// `modeSwitch.checked` is the one genuine exception, and needs the
// `Connections` block declared alongside it below: `Switch.checked` is
// itself user-writable (a real click writes it via `AbstractButton`'s own
// press-handling, exactly like a plain JS assignment would), and Qt Quick's
// property system destroys a declarative `checked: expr` binding the first
// time *anything* writes to `checked` — the user's own first interactive
// toggle included. A bare `checked: layoutController.isAutomaticLayoutMode`
// binding therefore only guarantees the diagram's *initial* switch state;
// after one real toggle it is silently gone, and no later
// `isAutomaticLayoutMode` change (an undo, in particular) would ever reach
// the switch again. The `Connections { function
// onIsAutomaticLayoutModeChanged() { modeSwitch.checked = ...; } }` block on
// `modeSwitch` is what makes that resync permanent instead: a signal
// connection, unlike a property binding, is never destroyed by an unrelated
// property write, so it keeps firing indefinitely.
//
// Not yet mounted inside `SchemaWorkspace.qml`'s own per-tab content area —
// that live wiring (a real imported model's `LayoutGraph` feeding a real,
// composed `DiagramLayoutController` per schema tab) is
// `specs/diagram-layout/tasks.md` task 23's own "import reference DB →
// diagrams in tabs" end-to-end scope, mirroring how `SchemaWorkspace.qml`'s
// own tab-content placeholder already names this feature as the owner of
// "diagram rendering ... a later feature", not this task's.
//
// ## Why `text: tableDelegate.model.label` is exempt from the i18n
// ## no-literal-strings lint
//
// A table's own `label` (its `schema.object` qualified name) is raw catalog
// data read straight off the imported model, never app-authored UI prose —
// the exact same category `crate::workspace_model_state`'s own
// `TreeRow::text` field already documents for `SchemaWorkspace.qml`'s own
// entity-tree/tab-bar delegates. `crates/ui/tests/i18n_no_literal_strings_lint.rs`'s
// own `ALLOWLIST` records this file's `text` binding on exactly that basis,
// alongside `SchemaWorkspace.qml`'s identical entry.
Item {
    id: root

    required property DiagramTableModel tableModel
    required property DiagramConnectorModel connectorModel
    required property DiagramLayoutController layoutController
    required property TranslationBridge translationBridge
    property string schemaName
    property bool editingLocked: false

    signal createTableRequested
    signal createViewRequested
    signal createMaterializedViewRequested
    signal editNodeRequested(string catalogName)
    signal deleteNodeRequested(string catalogName)

    // Zoom bounds shared by pinchHandler's own scaleAxis and wheelHandler's
    // own manual clamp — module doc's own "Zoom" section.
    readonly property real minZoom: 0.25
    readonly property real maxZoom: 4.0

    // Task 22's own one-shot corrupt-layout-data recovery warning — module
    // doc's own "Task 22" section. Empty (and therefore hidden,
    // `recoveryWarningLabel.visible` below) unless `Component.onCompleted`
    // actually drained a pending one.
    property string recoveryWarning: ""

    // Test-observability aliases — mirrors
    // `crates/ui/qml/SchemaWorkspace.qml`'s own identical idiom: a QML `id`
    // is scoped to its own document, so `crates/ui/tests/diagram_canvas_qml.rs`
    // reads the real, rendered `Repeater`s through these rather than any
    // `objectName` lookup.
    readonly property alias tableRepeater: tableRepeater
    readonly property alias connectorRepeater: connectorRepeater
    readonly property alias contentArea: contentArea
    readonly property alias modeSwitch: modeSwitch
    readonly property alias resetButton: resetButton
    readonly property alias undoButton: undoButton
    readonly property alias resetConfirmDialog: resetConfirmDialog
    readonly property alias recoveryWarningLabel: recoveryWarningLabel
    readonly property alias canvasContextMenu: canvasContextMenu
    readonly property alias nodeContextMenu: nodeContextMenu

    // Mirrors `crates/ui/qml/SchemaWorkspace.qml`'s own identical helper —
    // module doc's own "Task 22" section: every new user-facing string this
    // task adds routes through this, never a literal.
    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function catalogNameFromLabel(label) {
        const prefix = root.schemaName.length > 0 ? root.schemaName + "." : "";
        if (prefix.length > 0 && label.startsWith(prefix))
            return label.substring(prefix.length);
        const dot = label.lastIndexOf(".");
        return dot === -1 ? label : label.substring(dot + 1);
    }

    // Task 21's own viewport-culling test (module doc's own "Task 21"
    // section): whether a node's own rect — in contentArea's local
    // coordinate space, exactly what tableDelegate.x/y/width/height already
    // are — currently intersects root's own viewport rect once transformed
    // through contentArea's live pan (x/y) and zoom (scale). Trivial
    // rectangle-intersection glue (docs/standards/QT-QML.md's own "trivial
    // glue" allowance for JavaScript in QML — the same category as
    // wheelHandler's own zoom-clamp math above), no margin: a node exactly
    // at the viewport edge is a deliberately simple boundary case, not a
    // smoothing/visual-polish requirement this task's own scope asks for.
    function nodeIntersectsViewport(nodeX, nodeY, nodeWidth, nodeHeight) {
        const screenX = contentArea.x + nodeX * contentArea.scale;
        const screenY = contentArea.y + nodeY * contentArea.scale;
        const screenWidth = nodeWidth * contentArea.scale;
        const screenHeight = nodeHeight * contentArea.scale;
        return screenX + screenWidth >= 0 && screenX <= root.width && screenY + screenHeight >= 0 && screenY <= root.height;
    }

    clip: true

    // --- Task 21: progressive reveal of newly (re)loaded rows, in small
    // batches, giving the event loop a real yield between each (module
    // doc's own "Task 21" section) -------------------------------------------
    Timer {
        id: revealTimer
        // One frame's own budget at 60 fps, roughly — long enough that the
        // scene graph gets a real chance to actually composite one batch
        // before the next one starts, short enough that a ~200-table
        // schema (this feature's own calibrated target, tasks 15-17) fully
        // reveals in well under a second. A local, tunable QML constant,
        // mirroring dragThrottle's own identical framing above.
        interval: 24
        repeat: true
        running: false
        onTriggered: {
            const moreTables = root.tableModel.revealMore();
            const moreConnectors = root.connectorModel.revealMore();
            if (!moreTables && !moreConnectors) {
                revealTimer.stop();
            }
        }
    }

    // Catches a *fresh* set_rows landing while this component already
    // exists (module doc's own "Task 21" section, second bullet) —
    // Component.onCompleted below already catches the common case of rows
    // that were already pending before this component was even created.
    Connections {
        target: root.tableModel
        function onModelReset() {
            revealTimer.start();
        }
    }

    Connections {
        target: root.connectorModel
        function onModelReset() {
            revealTimer.start();
        }
    }

    Component.onCompleted: {
        revealTimer.start();
        // Task 22's own one-shot corrupt-layout-data recovery-warning drain
        // — module doc's own "Task 22" section.
        root.recoveryWarning = root.layoutController.takeRecoveryWarning();
    }

    // --- Pan: background drag translates the content wrapper --------------
    DragHandler {
        id: panHandler
        target: contentArea
    }

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: canvasContextMenu.popup()
    }

    // --- Zoom: pinch (touch/trackpad) ---------------------------------------
    PinchHandler {
        id: pinchHandler
        target: contentArea
        scaleAxis.minimum: root.minZoom
        scaleAxis.maximum: root.maxZoom
        // Pan is panHandler's own, single responsibility (module doc's own
        // "Zoom" section); this canvas's own connectors are exclusively
        // right-angle, so a pinch-twist rotating the diagram would visibly
        // break that invariant.
        xAxis.enabled: false
        yAxis.enabled: false
        rotationAxis.enabled: false
    }

    // --- Zoom: mouse wheel --------------------------------------------------
    WheelHandler {
        id: wheelHandler
        target: null
        onWheel: event => {
            const factor = event.angleDelta.y > 0 ? 1.1 : 1 / 1.1;
            contentArea.scale = Math.min(root.maxZoom, Math.max(root.minZoom, contentArea.scale * factor));
        }
    }

    // --- The pannable/zoomable content: connectors + table nodes -----------
    Item {
        id: contentArea

        // --- Connectors first, so table boxes paint over any endpoint stub -
        Repeater {
            id: connectorRepeater
            model: root.connectorModel

            Shape {
                id: connectorDelegate

                required property var model

                // Qt 6.6+ (Item.palette itself is Qt 6.0+; CurveRenderer is
                // the newer addition) — still within this project's
                // "Qt 6.5+" floor, per AGENTS.md/QT-QML.md: a floor, not a
                // version pin.
                preferredRendererType: Shape.CurveRenderer

                ShapePath {
                    // `connectorDelegate.palette.*`, not a literal hex color:
                    // `ShapePath` itself is not a `QQuickItem` (no `palette`
                    // of its own), so the enclosing `Shape`'s inherited
                    // `Item.palette` (Qt 6.0+, docs/standards/QT-QML.md's own
                    // "Styling/theming goes through the Controls style and
                    // palette mechanism" rule) is referenced explicitly,
                    // exactly like `connectorDelegate.model.fallback` above.
                    // `mid` is the closest QPalette role to a subtle
                    // connector line; `highlight` (the accent/selection
                    // role — QPalette has no dedicated "error" role)
                    // distinguishes the fallback state, carrying real
                    // information per this file's own module doc.
                    strokeColor: connectorDelegate.model.fallback ? connectorDelegate.palette.highlight : connectorDelegate.palette.mid
                    strokeWidth: 2
                    // Fully transparent regardless of theme (alpha 0) — this
                    // is "no fill", a structural property of a stroke-only
                    // connector outline, not a themed color choice, so it is
                    // exempt from the palette-role treatment above.
                    fillColor: "transparent"
                    joinStyle: ShapePath.MiterJoin
                    capStyle: ShapePath.FlatCap

                    PathPolyline {
                        path: connectorDelegate.model.points
                    }
                }
            }
        }

        // --- Table nodes, one Rectangle per computed placement --------------
        Repeater {
            id: tableRepeater
            model: root.tableModel

            Rectangle {
                id: tableDelegate

                required property var model

                x: tableDelegate.model.x
                y: tableDelegate.model.y
                width: tableDelegate.model.width
                height: tableDelegate.model.height
                // Task 21's own viewport culling (module doc's own "Task
                // 21" section): a live binding, re-evaluated automatically
                // whenever contentArea's pan/zoom or this delegate's own
                // x/y (including a live drag, task 20) change. `visible:
                // false` lets the Qt Quick scene graph skip this delegate
                // at the render pass without destroying it — this
                // delegate's own already-bound model data is never
                // disturbed by leaving/re-entering the viewport. A drag
                // still in progress is *additionally* guarded by the
                // `dragHandler.active ||` clause below — module doc's own
                // "Task 21 amendment" section has the full investigation
                // (Qt's own grab-cancel-on-invisible mechanism, confirmed
                // against Qt's real source) for why an active drag must
                // never be culled mid-gesture, even briefly.
                visible: dragHandler.active || root.nodeIntersectsViewport(tableDelegate.x, tableDelegate.y, tableDelegate.width, tableDelegate.height)
                // `palette.base`/`palette.text`, not literal hex:
                // `Item.palette` (Qt 6.0+) resolves to the current
                // system/Controls palette — `base` is the content-container-
                // background role (paired with `text`, the foreground-on-
                // `base` role for the border), mirroring how every other
                // surface in this crate defers to the default Controls
                // palette rather than hard-coding a color
                // (docs/standards/QT-QML.md's interim-policy carve-out).
                color: palette.base
                border {
                    color: palette.text
                    width: 1
                }
                radius: 4

                // --- Task 20: per-table drag with a throttled live re-route
                DragHandler {
                    id: dragHandler
                    target: tableDelegate
                    onActiveChanged: {
                        if (dragHandler.active) {
                            dragThrottle.start();
                        } else {
                            dragThrottle.stop();
                            root.layoutController.commitTableDrag(tableDelegate.model.nodeId, tableDelegate.x, tableDelegate.y);
                        }
                    }
                }

                TapHandler {
                    acceptedButtons: Qt.RightButton
                    onTapped: {
                        nodeContextMenu.catalogName = root.catalogNameFromLabel(tableDelegate.model.label);
                        nodeContextMenu.popup();
                    }
                }

                Timer {
                    id: dragThrottle
                    interval: 80
                    repeat: true
                    onTriggered: root.layoutController.dragTable(tableDelegate.model.nodeId, tableDelegate.x, tableDelegate.y)
                }

                Text {
                    anchors {
                        fill: parent
                        margins: 6
                    }
                    text: tableDelegate.model.label
                    elide: Text.ElideRight
                    verticalAlignment: Text.AlignTop
                }
            }
        }
    }

    // --- Task 22: layout-mode toggle, reset command, corrupt-layout
    // warning — module doc's own "Task 22" section ---------------------------
    ColumnLayout {
        id: overlayToolbar

        anchors {
            top: parent.top
            left: parent.left
            right: parent.right
            margins: 8
        }
        spacing: 4

        Label {
            id: recoveryWarningLabel

            Layout.fillWidth: true
            visible: root.recoveryWarning.length > 0
            text: root.recoveryWarning
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 8

            Switch {
                id: modeSwitch

                checked: root.layoutController.isAutomaticLayoutMode
                text: root.tr(modeSwitch.checked ? "diagram-layout-mode-automatic-label" : "diagram-layout-mode-preserve-label")
                onToggled: root.layoutController.setAutomaticLayoutMode(modeSwitch.checked)

                // Keeps `checked` in sync with the controller's own
                // isAutomaticLayoutMode property even after the user has
                // interactively toggled this switch at least once — module
                // doc's own "Task 22 amendment" section has the full
                // explanation. Qt Quick's own property system destroys a
                // declarative `checked: expr` binding the first time
                // *anything* writes to `checked` — the user's own first
                // interactive toggle included, since AbstractButton's own
                // press-handling writes `checked` internally exactly like a
                // plain JS assignment would — so the binding declaration
                // above alone only ever guarantees the *initial* value,
                // never a later resync once the user has touched this
                // control. This Connections block is what makes that resync
                // permanent: unlike a property binding, a signal connection
                // is never destroyed by an unrelated property write, so it
                // keeps firing — and therefore keeps `checked` current —
                // through every later isAutomaticLayoutMode change,
                // including one that arrives through undoLayout's own
                // restore path with no interaction of this switch's own at
                // all.
                Connections {
                    target: root.layoutController
                    function onIsAutomaticLayoutModeChanged() {
                        modeSwitch.checked = root.layoutController.isAutomaticLayoutMode;
                    }
                }
            }

            Item {
                Layout.fillWidth: true
            }

            Button {
                id: undoButton

                // R1 fix: the unified paired history (spec.md's "Paired
                // atomic restoration" -- undo/redo always restore the
                // model and layout version together, structurally, never
                // scoped to just one) means a click here can undo a model
                // edit exactly as often as a layout move -- undoLayout()
                // (below, and `crate::diagram_layout_controller`'s own
                // doc) already delegates straight to the same workspace-
                // wide undo the Edit menu's own Undo entry drives
                // (`UndoRedoController.qml`) whenever a real project is
                // open. The label must say so: it reuses that entry's own
                // shared "Undo" catalog key rather than the retired,
                // layout-scoped "diagram-layout-undo-button" wording
                // (`docs/reference/translations.md`: "reuse existing
                // message keys where the same UI text already has one").
                text: root.tr("undo-menu-undo-label")
                enabled: root.layoutController.canUndoLayout && !root.editingLocked
                onClicked: root.layoutController.undoLayout()
            }

            Button {
                id: resetButton

                text: root.tr("diagram-layout-reset-button")
                enabled: !root.editingLocked
                onClicked: {
                    if (root.layoutController.resetNeedsConfirmation()) {
                        resetConfirmDialog.open();
                    } else {
                        root.layoutController.resetLayout();
                    }
                }
            }
        }
    }

    Dialog {
        id: resetConfirmDialog

        anchors.centerIn: parent
        modal: true
        standardButtons: Dialog.Yes | Dialog.No
        title: root.tr("diagram-layout-reset-confirm-title")

        onAccepted: root.layoutController.resetLayout()

        contentItem: Label {
            text: root.tr("diagram-layout-reset-confirm-message")
            wrapMode: Text.WordWrap
        }
    }

    Menu {
        id: canvasContextMenu

        function tr(key) {
            root.translationBridge.revision;
            return root.translationBridge.tr(key);
        }

        MenuItem {
            enabled: !root.editingLocked
            text: canvasContextMenu.tr("edit-context-create-table")
            onTriggered: root.createTableRequested()
        }
        MenuItem {
            enabled: !root.editingLocked
            text: canvasContextMenu.tr("edit-context-create-view")
            onTriggered: root.createViewRequested()
        }
        MenuItem {
            enabled: !root.editingLocked
            text: canvasContextMenu.tr("edit-context-create-materialized-view")
            onTriggered: root.createMaterializedViewRequested()
        }
    }

    Menu {
        id: nodeContextMenu

        property string catalogName: ""

        function tr(key) {
            root.translationBridge.revision;
            return root.translationBridge.tr(key);
        }

        MenuItem {
            enabled: !root.editingLocked
            text: nodeContextMenu.tr("edit-context-edit")
            onTriggered: root.editNodeRequested(nodeContextMenu.catalogName)
        }
        MenuItem {
            enabled: !root.editingLocked
            text: nodeContextMenu.tr("edit-context-delete")
            onTriggered: root.deleteNodeRequested(nodeContextMenu.catalogName)
        }
    }
}
