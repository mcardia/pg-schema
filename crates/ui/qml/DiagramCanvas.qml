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
// ## Scope boundary — deliberately no pan/zoom/drag, no viewport culling,
// ## no layout-mode UI
//
// This component renders a layout it is handed; it does none of:
// - Pan, zoom, or table-drag interaction (`specs/diagram-layout/tasks.md`
//   task 20, "pan/zoom/drag interaction with live re-route").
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

    // Test-observability aliases — mirrors
    // `crates/ui/qml/SchemaWorkspace.qml`'s own identical idiom: a QML `id`
    // is scoped to its own document, so `crates/ui/tests/diagram_canvas_qml.rs`
    // reads the real, rendered `Repeater`s through these rather than any
    // `objectName` lookup.
    readonly property alias tableRepeater: tableRepeater
    readonly property alias connectorRepeater: connectorRepeater

    // --- Connectors first, so table boxes paint over any endpoint stub ----
    Repeater {
        id: connectorRepeater
        model: root.connectorModel

        Shape {
            id: connectorDelegate

            required property var model

            // Qt 6.6+ (Item.palette itself is Qt 6.0+; CurveRenderer is the
            // newer addition) — still within this project's "Qt 6.5+" floor,
            // per AGENTS.md/QT-QML.md: a floor, not a version pin.
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                // `connectorDelegate.palette.*`, not a literal hex color:
                // `ShapePath` itself is not a `QQuickItem` (no `palette` of
                // its own), so the enclosing `Shape`'s inherited
                // `Item.palette` (Qt 6.0+, docs/standards/QT-QML.md's own
                // "Styling/theming goes through the Controls style and
                // palette mechanism" rule) is referenced explicitly, exactly
                // like `connectorDelegate.model.fallback` above. `mid` is
                // the closest QPalette role to a subtle connector line;
                // `highlight` (the accent/selection role — QPalette has no
                // dedicated "error" role) distinguishes the fallback state,
                // carrying real information per this file's own module doc.
                strokeColor: connectorDelegate.model.fallback ? connectorDelegate.palette.highlight : connectorDelegate.palette.mid
                strokeWidth: 2
                // Fully transparent regardless of theme (alpha 0) — this is
                // "no fill", a structural property of a stroke-only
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

    // --- Table nodes, one Rectangle per computed placement -----------------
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
            // `palette.base`/`palette.text`, not literal hex: `Item.palette`
            // (Qt 6.0+) resolves to the current system/Controls palette —
            // `base` is the content-container-background role (paired with
            // `text`, the foreground-on-`base` role for the border), mirroring
            // how every other surface in this crate defers to the default
            // Controls palette rather than hard-coding a color
            // (docs/standards/QT-QML.md's interim-policy carve-out).
            color: palette.base
            border {
                color: palette.text
                width: 1
            }
            radius: 4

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
