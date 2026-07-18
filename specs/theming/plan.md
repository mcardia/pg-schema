---
title: Theming — Plan
audience: [engineering, AI agents]
---

# Plan: Theming

## Technical approach

Detection rides entirely on Qt: with the Qt 6.5+ baseline, `QStyleHints::colorScheme` reports the system dark/light preference (backed by the XDG desktop portal `color-scheme` key on Wayland, covering both KDE and GNOME) and its change signal delivers live updates — no desktop-specific code. A small theme controller in the UI layer combines that signal with the persisted override (system / dark / light) into one effective scheme: override wins when set; system mode follows the signal; an unknown scheme resolves to light. The controller is exposed to QML as a bridge QObject with the effective scheme and the override as properties.

Presentation is a single QML theme singleton defining semantic color roles (background, surface, text, line, selection, warning, destructive) with one value set per scheme; Qt Quick Controls take the matching style/palette, and every custom surface — diagram canvas nodes and connectors, data grid, dialogs — consumes roles from the singleton, per QT-QML.md's no-hard-coded-colors rule. The override persists via the existing app-level config mechanism (same area as connection definitions, its own file, corrupt-value fallback to system). The settings UI is a three-state control in a settings dialog. Testing pairs unit tests on the controller's resolution logic with the PRD's manual validation matrix (KDE/GNOME × dark/light) for visual coverage.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/ui/` — theme controller bridge QObject (effective-scheme resolution, override property, colorScheme signal subscription); QML theme singleton with semantic roles per scheme; Controls style/palette wiring; settings dialog three-state control; migration of any existing surface to theme roles
- `crates/adapter-config/` (app-level config adapter from connection management) — override persistence, its own file, corrupt-value fallback
- `crates/app/` — startup wiring: read persisted override, initialize controller before first window
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/model-files.md` — untouched; theme choice is app-level, never in project files (ADR-007 boundary).
- Other contracts: app-level config area mechanism from the connection-management spec (reused, separate file); QT-QML.md theme-role rule (every surface, present and future, consumes roles).

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database or model file. The override value lives in the app-level config area; this feature registers the theme-override section in `docs/reference/app-config.md` (authored by connection-management).

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `ui` theme controller | Unit tests: resolution logic — override wins; system follows signal; unknown scheme → light; override round-trip through config | Criteria 1, 3, 4, 5 |
| `ui` controller signal path | Tests with simulated colorScheme changes: live switch in system mode; suppressed while overridden | Criteria 2, 3 |
| Config adapter | Unit tests: persistence round-trip, corrupt/missing value → system mode fallback | Criteria 3 (persistence), settings exception |
| QML theme singleton | Static check/test: all roles defined in both schemes; contrast pairs meet readability thresholds for diagram roles | Criterion 6 |
| Codebase rule | Review/lint gate per QT-QML.md: no literal colors outside the singleton | Criterion 7 |
| Manual validation (PRD matrix) | KDE and GNOME, dark and light, live-switch while running, all surfaces | Criteria 1, 2, 6 |
