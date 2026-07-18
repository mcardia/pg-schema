---
title: Theming
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Theming

## Summary

The app follows the system dark/light preference on KDE and GNOME by default, switches live when the preference changes, and lets the user override the theme manually (dark, light, or system) in settings.

---

## Actors and scope

Actors
- User on a KDE or GNOME desktop (Wayland)

In scope
- System preference detection at startup via the Qt 6.5+ color-scheme mechanism (desktop portal backed)
- Live follow: theme switches immediately when the system preference changes, no restart
- Manual override in settings: dark, light, or system (default: system)
- Override persistence across restarts in the app-level config area
- Full-surface coverage: Controls styling, diagram canvas (table nodes, connectors, selection), data grid, dialogs — every surface renders correctly in both themes
- Fallback: undetectable preference defaults to light with the manual override available (PRD hypothesis)

Non-goals
- Custom user themes, accent colors, or per-element color configuration
- X11-specific detection paths (the app is Wayland-only)
- Following desktop accent/highlight colors beyond dark/light
- Icon theme management beyond shipping assets legible in both themes

---

## Acceptance criteria

- Given a system set to dark (or light), when the app starts, then every surface — controls, diagram canvas, data grid, dialogs — renders in that theme.
- Given the app running in system mode, when the desktop preference changes, then the app switches theme live, without restart, on both KDE and GNOME.
- Given the user selects a manual override (dark or light), then the app applies it immediately, ignores system changes while overridden, and restores the override after restart.
- Given the user switches the override back to system, then the app immediately re-applies the current system preference and resumes following it.
- Given an undetectable system preference, then the app defaults to light and the manual override remains available.
- Given either theme, then diagram elements (table nodes, connector lines, selection highlights, warnings) keep sufficient contrast to stay readable — no hard-coded colors that break in one theme.
- Given any newly added UI surface in the codebase, then it derives its colors from the theme system — verified by the standards rule (QT-QML.md: no per-component hard-coded colors).

---

## Functional requirements

### System preference detection and live follow
On startup and continuously while in system mode, the app reads the color scheme via the Qt 6.5+ mechanism (desktop portal backed on Wayland) and applies dark or light accordingly, switching live on change.

**Exceptions**
- Preference undetectable (no portal answer, unknown desktop): default to light, stay in system mode, and keep listening.

### Manual override
A settings control offers system / dark / light. Dark and light apply immediately and suppress system following; system re-enables it. The choice persists in the app-level config area.

**Exceptions**
- A corrupt or missing settings value falls back to system mode silently.

### Theme application surface
One theme definition (palette + derived roles) drives Qt Quick Controls styling, the diagram canvas colors (nodes, connectors, selection, warning accents), the data grid, and all dialogs; components consume theme roles, never literal colors.

**Exceptions**
- None — hard-coded colors are a standards violation (QT-QML.md), caught in review.

---

## Backing decisions and standards

- ADRs: ADR-005 — Qt Quick/QML UI (Controls styling and palette mechanism); ADR-013 — Wayland-only, Qt 6.5+ baseline (provides color-scheme detection and change notification); ADR-002 — Qt via cxx-qt (settings persistence bridged to Rust); ADR-003 — hexagonal architecture (theme choice is app-level state; persistence through a driven adapter).
- Sibling specs: specs/connection-management/ — shares the app-level config area for persistence (same mechanism, different file); specs/diagram-layout/ — canvas rendering consumes theme roles.
- Standards: docs/standards/QT-QML.md (theming through the Controls style and palette; no per-component hard-coded colors — central rule for this feature); docs/standards/RUST.md; docs/standards/CXX-QT.md.

---

## Open questions

- None — the light-on-undetectable fallback follows the PRD hypothesis.
