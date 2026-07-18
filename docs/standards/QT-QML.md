# QT-QML.md — Qt Quick / QML standard

How QML is written in this project. Applies to all `.qml` files (planned home: `crates/ui`). Sources of authority: Qt 6 official documentation (<https://doc.qt.io/qt-6/>) and the Qt Declarative module. Baseline: **Qt 6.5+ only** — no compatibility code for older Qt, no Qt 5 idioms. Platform: **Wayland only** — no X11-specific code or fallbacks.

## Role of QML in the architecture

- QML is a **view layer only**. Business logic, validation, and state transitions live in Rust behind the CXX-Qt bridge (`docs/standards/CXX-QT.md`); QML binds to QObject properties and calls invokables.
- Prefer declarative bindings over imperative JavaScript. JavaScript in QML is limited to trivial glue (formatting a label, choosing an icon); anything more moves to Rust.
- No `context property` injection; types are exposed to QML as registered elements (`#[qml_element]`) with explicit module/namespace.

## Coding conventions (per Qt's QML Coding Conventions)

- Attribute order inside an object: `id` → property declarations → signal declarations → JavaScript functions → object properties → child objects → states/transitions.
- Use **group notation** when setting multiple properties of a group:
  `font { bold: true; pixelSize: 20 }` instead of repeated `font.` dot notation.
- One component per file; file name is the component name in PascalCase (`EntityTree.qml`). `id` values are camelCase.
- Required data is declared with `required property`; avoid unqualified lookups into outer scopes.

## Modules and tooling

- All QML lives in declared QML modules with versioned URIs, compiled into resources — never loaded loose from disk.
- `qmlformat` is the mandatory formatter; `qmllint` is the mandatory linter. Both ship with Qt (free, satisfies the tooling policy) and run clean before any commit of QML code.
- Where build integration allows, QML is compiled (Qt Quick Compiler / `qmlsc`) rather than interpreted.

## Component palette

- **Qt Quick Controls** for standard widgets (dialogs, buttons, trees, tabs) — no hand-rolled controls where a Control exists.
- **Qt Quick Layouts** (`RowLayout`, `ColumnLayout`, `GridLayout`) for arrangement; anchors for simple pinning; never fixed pixel positioning of dialog content.
- **Qt Quick Shapes** for vector geometry (relationship edges in the diagram, FR-003/FR-004).
- Styling/theming goes through the Controls style and palette mechanism (FR-009), never per-component hard-coded colors.
- No hard-coded user-visible text: every user-facing string renders from an i18n catalog key through the translation bridge (ADR-012); literal UI strings in QML are a defect. Non-user-visible strings (log messages, object names, keys themselves) are exempt.
- **Interim policy before the enabling features land** (execution order in AGENTS.md): connection-management (position 1) may ship English literal strings, migrated to catalog keys by the i18n migration task at position 2; every surface uses the default Qt Quick Controls style and palette — no custom colors anywhere — until theming lands last and migrates surfaces to theme roles. These are the only two sanctioned exceptions to the rules above.

## Performance

- Large lists/trees (entity tree, data browsing) use model/view (`ListView`, `TreeView` with a QAbstractItemModel from the bridge) — never `Repeater` over unbounded data.
- Local images load with `asynchronous: true` when responsiveness matters; large images set `sourceSize` and `cache: false` (per Qt Image docs) so they don't evict small UI-element images.
- Keep bindings cheap and non-cyclic; no polling timers where a property change signal exists.

## Sources

- QML Coding Conventions: <https://doc.qt.io/qt-6/qml-codingconventions.html>
- Best Practices for QML and Qt Quick: <https://doc.qt.io/qt-6/qtquick-bestpractices.html>
- Qt Quick Tools and Utilities (qmlformat, qmllint, qmlsc): <https://doc.qt.io/qt-6/qtquick-tools-and-utilities.html>
- Qt Declarative repository (Quick, Controls, Layouts, Shapes): <https://github.com/qt/qtdeclarative>
