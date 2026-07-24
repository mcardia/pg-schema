pragma ComponentBehavior: Bound
import QtQuick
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
// ## Scope boundary — deliberately no viewport culling, no layout-mode UI
//
// This component renders a layout it is handed; it still does none of:
// - Viewport-based culling of off-screen nodes/connectors for very large
//   schemas (task 21) — both `Repeater`s below iterate their model's *full*
//   row count unconditionally, a deliberate, documented choice matching
//   this feature's own task sequencing (`crate::diagram_canvas_state`'s own
//   module doc, "Deliberately no viewport culling" section): build the
//   correct rendering first, optimize for scale later.
// - The layout-mode toggle, reset command, or corrupt-layout warning UI
//   (task 22).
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

    // Zoom bounds shared by pinchHandler's own scaleAxis and wheelHandler's
    // own manual clamp — module doc's own "Zoom" section.
    readonly property real minZoom: 0.25
    readonly property real maxZoom: 4.0

    // Test-observability aliases — mirrors
    // `crates/ui/qml/SchemaWorkspace.qml`'s own identical idiom: a QML `id`
    // is scoped to its own document, so `crates/ui/tests/diagram_canvas_qml.rs`
    // reads the real, rendered `Repeater`s through these rather than any
    // `objectName` lookup.
    readonly property alias tableRepeater: tableRepeater
    readonly property alias connectorRepeater: connectorRepeater
    readonly property alias contentArea: contentArea

    clip: true

    // --- Pan: background drag translates the content wrapper --------------
    DragHandler {
        id: panHandler
        target: contentArea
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
}
