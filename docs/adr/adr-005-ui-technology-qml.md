---
title: "ADR-005 — Qt UI technology: Qt Quick/QML"
status: Accepted
---

# ADR-005 — Qt UI technology: Qt Quick/QML

## Context

ADR-002 fixed Qt (open-source edition) via `cxx-qt` as the GUI toolkit. Within Qt there are two UI technologies — classic Qt Widgets and Qt Quick/QML — and the choice shapes everything downstream: how the diagram canvas is rendered, how form-heavy editors are built, and how the Rust↔Qt boundary works in practice. This was flagged as a follow-up in ADR-002 and blocks the first feature spec.

---

## Decision drivers

- Theme fidelity on KDE and GNOME (hard requirement inherited from the PRD and ADR-002)
- Canvas performance: fluid pan/zoom at 60 fps with 100+ tables on screen (PRD target)
- Quality of the `cxx-qt` integration path — the FFI boundary must stay small and idiomatic
- Suitability for form-heavy editors (table, column, and RLS-policy property panels)
- Long-term Qt direction

---

## Considered options

### Qt Quick / QML
- **Most Native:** Qt's modern UI layer; KDE builds Plasma and its Kirigami applications on QML — `qqc2-desktop-style` gives QML controls the real Breeze look on KDE; dark/light follows the portal on GNOME.
- **Most Used:** The actively developed Qt UI layer; new Qt tooling and KDE development target it.
- **Future-Proof:** Qt's strategic direction; investment flows here while Widgets is stable maintenance.
- **Pros:** `cxx-qt` is QML-first — its integration model is exposing Rust types as QML properties and invokables, making this the natural Rust path; GPU scene graph is ideal for the diagram canvas (smooth pan/zoom at scale); declarative UI with live theming.
- **Cons:** Embeds a JS engine — runtime dynamism and less compile-time safety at the UI edge; complex desktop furniture (docking panels, dense data tables) needs more custom work than Widgets; requires discipline to keep all logic in Rust.

### Qt Widgets
- **Most Native:** The classic QStyle pipeline — pixel-perfect Breeze on KDE; decades of desktop conventions built in.
- **Most Used:** Still the majority of existing Qt desktop applications; an enormous body of examples.
- **Future-Proof:** Stable but effectively frozen — no significant new investment from Qt.
- **Pros:** Best-in-class for form-heavy editors (item views, dock widgets, dialogs out of the box); `QGraphicsScene` is the classic node/diagram canvas.
- **Cons:** Poor fit for `cxx-qt` — substantial hand-written C++ UI code would be required, exactly the boundary ADR-002 wants contained; CPU-based rendering makes the 60 fps large-canvas target harder; legacy trajectory.

---

## Decision

pg-schema's UI is built with **Qt Quick/QML**, using `qqc2-desktop-style` on KDE for Breeze-faithful controls. The diagram canvas is implemented as custom items on the Qt Quick scene graph.

**Rationale:** QML wins on the two structural drivers. First, `cxx-qt` is designed around QML — Rust types exposed as properties/invokables keep the FFI boundary small and idiomatic, whereas Widgets would force hand-written C++ UI code, violating the containment goal of ADR-002. Second, the GPU scene graph directly serves the 60 fps large-canvas target that CPU-rendered Widgets would strain to meet. Theme fidelity on KDE is preserved via `qqc2-desktop-style`, the same mechanism KDE's own QML applications use. Widgets' remaining advantage — richer built-in desktop furniture — is a cost worth paying, recorded below.

---

## Consequences

- **Positive:** UI declared in QML while all logic stays in Rust behind exposed properties and invokables — reinforcing the pure domain core of ADR-003; GPU scene graph delivers the canvas performance target; Breeze-faithful controls on KDE; live dark/light switching.
- **Negative / trade-offs:** A JS engine ships inside the app; less compile-time safety at the QML edge; docking layouts and dense data grids (e.g., the FR-008 data browser) require more custom QML work than Widgets would provide out of the box; a standing discipline rule — QML stays declarative, zero business logic in JS.
- **Follow-ups:** The spec defines QML↔Rust interface conventions (which types are exposed, naming); verify `qqc2-desktop-style` availability inside the Flatpak KDE runtime; the diagram canvas is built on Qt Quick scene-graph custom items, not QGraphicsScene.

---

## Links

- **Research:** None — the comparison lives in this ADR.
- **Related ADRs:** ADR-002 (Qt via cxx-qt — this resolves its follow-up), ADR-003 (logic-in-Rust rule reinforced here)
- **Docs to sync:** None beyond the ADR references in `docs/prd.md`.
