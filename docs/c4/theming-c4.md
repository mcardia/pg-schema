# C4 analysis — Theming

## Scope and levels

- **Scope:** feature (`specs/theming/`).
- **Language:** English (source corpus is English).
- **Generated:** C3 Component (`theming-c3.puml`).
- **C1 / C2:** skipped — a platform model already exists (`docs/c4/platform/platform-c1.puml`, `platform-c2.puml`, `naming-registry.md`). C3 connects to platform containers and external systems by their canonical registry aliases.
- **C4 Code:** not generated. `plan.md` and the cited contracts stay at component granularity — a bridge QObject with `effectiveScheme` / `override` properties, a QML singleton of semantic roles, and a config-adapter port — with no code-level signatures, structs, or trait definitions to depict. The feature declares no API/wire contract (`plan.md` Contracts: "none — desktop feature, no wire API"). A C4 code view would have to invent interfaces the corpus does not fix, so it is intentionally omitted.

## Container zoomed

The C3 view zooms into the **`ui`** container (`crates/ui`), where the theming feature lives. Its components:

- **Theme Controller** — the cxx-qt bridge QObject that resolves the effective scheme (override wins; system mode follows the `QStyleHints::colorScheme` signal; unknown resolves to light; missing/corrupt override falls back to system) and exposes it to QML.
- **Theme Singleton** — the single QML source of color truth: semantic roles (background, surface, text, line, selection, warning, destructive), one value set per scheme.
- **Controls Style & Palette** — wires `qqc2-desktop-style` and the scheme palette into Qt Quick Controls.
- **Settings Theme Control** — the three-state (system / dark / light) control in the settings dialog.
- **Themed Surfaces** — the diagram canvas, data grid, and dialogs, which consume semantic roles rather than literal colors (QT-QML.md rule).

## Cross-container relationships (registry aliases reused verbatim)

- `user` (Person) → Settings Theme Control.
- `app` (Container) → Theme Controller: startup wiring, initialize before the first window.
- Theme Controller → `portal` (System_Ext): reads the system color scheme and receives change notifications; the registry records that the `ui` container owns the direct `portal` interaction Qt provides.

## Registry gap flagged

The override persists through an **app-level config adapter** (`crates/adapter-config`), introduced by the connection-management feature and reused here (`plan.md` Touchpoints and Contracts). This container is **not present** in `docs/c4/platform/naming-registry.md` (which lists `storageadapter` = `crates/adapter-storage` for the JSON project directory, a different concern). To avoid inventing a divergent canonical name inside a feature diagram, it is drawn as `Container_Ext(configadapter, "App Config Adapter", ...)`. A platform run should add a canonical row for this adapter to the registry, after which this C3 should adopt the registry alias verbatim.

## Backing decisions

- ADR-005 — Qt Quick/QML UI: the Controls styling and palette mechanism; the Qt 6.5+ baseline provides color-scheme detection and change notification.
- ADR-002 — Qt via cxx-qt: settings persistence bridged to Rust; the FFI boundary lives in the `ui` container.
- ADR-003 — hexagonal architecture: theme choice is app-level state persisted through a driven adapter behind a port; the `ui` components hold no literal-color state beyond the singleton.

## Traceability

Every element traces to `specs/theming/spec.md`, `specs/theming/plan.md`, the cited ADRs, or the platform naming registry. Non-goals (custom themes, accent colors, X11 detection, icon-theme management) are absent by design.
