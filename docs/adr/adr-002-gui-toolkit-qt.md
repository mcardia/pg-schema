---
title: "ADR-002 — GUI toolkit: Qt (open-source edition) via cxx-qt"
status: Accepted
---

# ADR-002 — GUI toolkit: Qt (open-source edition) via cxx-qt

## Context

pg-schema is implemented in Rust (ADR-001) as a native Linux desktop application. The PRD requires the app to respect system widget themes, fonts, native dialogs, and the dark/light preference on both KDE and GNOME. The GUI toolkit determines this almost entirely. The diagram canvas is custom-drawn regardless of toolkit; native fidelity matters for the chrome around it — menus, dialogs, panels, and forms. The operator's tooling policy requires free, OSS-licensed tooling, which restricts Qt to its open-source (non-commercial) edition.

---

## Decision drivers

- Theme fidelity on both KDE and GNOME — hard requirement from the PRD
- Mature canvas/scene layer for the diagram editor
- Accessibility support
- License must be free and OSS — only the non-commercial Qt edition (LGPLv3/GPLv3) is acceptable
- Quality and sustainability of the Rust bindings
- Packaging weight for .deb/.rpm/Flatpak

---

## Considered options

### Qt (open-source edition) via cxx-qt
- **Most Native:** Native on KDE — Qt is KDE's own toolkit (Breeze theme, color schemes, fonts, icons, native dialogs). Good on GNOME — Qt 6.5+ follows dark/light via xdg-desktop-portal, uses portal file dialogs, and the GNOME platform theme blends it with Adwaita.
- **Most Used:** The dominant toolkit for cross-desktop Linux applications; `cxx-qt` is maintained by KDAB, a core Qt company.
- **Future-Proof:** Qt has decades of stability; the open-source edition is safeguarded by the KDE Free Qt Foundation agreement; mature canvas layers (Qt Quick, QGraphicsScene) and mature accessibility.
- **Pros:** Best combined KDE+GNOME theme fidelity; mature canvas and accessibility; strongest ecosystem; Flatpak KDE runtime makes packaging straightforward.
- **Cons:** C++ interop layer (`cxx-qt`) inside a Rust codebase; heavier build and runtime dependency; LGPLv3 requires dynamic linking.

### GTK4 via gtk-rs (+ libadwaita)
- **Most Native:** Perfect on GNOME. Mediocre on KDE — plain GTK4 respects the Breeze-GTK bridge theme, but libadwaita (practically required for modern GTK apps) hardcodes Adwaita styling and only follows dark/light and accent color, ignoring Breeze.
- **Most Used:** First-class Rust bindings — `gtk-rs` is among the best GTK bindings in any language; GTK's community is GNOME-centric.
- **Future-Proof:** Healthy project, but its trajectory (libadwaita) is increasingly GNOME-only, moving away from cross-desktop fidelity.
- **Pros:** Clean, near-pure-Rust API without a C++ glue layer; perfect GNOME integration; lighter than Qt.
- **Cons:** Fails the theme-fidelity driver on KDE; canvas layer (GskRenderer/custom drawing) less mature than Qt's for editor-style apps.

### Rust-native toolkits (iced / Slint / egui)
- **Most Native:** They render their own widgets. Best case they follow the system dark/light preference via the portal; they never respect Breeze or Adwaita widget theming.
- **Most Used:** Growing but small communities; no large-scale desktop applications comparable to pg-schema's chrome complexity.
- **Future-Proof:** Promising trajectory, but native-theme integration is not on any of their roadmaps.
- **Pros:** Pure Rust, no FFI; simple builds; egui/iced are strong for custom canvas rendering.
- **Cons:** Fail the theme-fidelity driver on both desktops; weak accessibility; immature widget sets for form-heavy UIs.

---

## Decision

pg-schema uses **Qt — always the open-source (non-commercial) edition, LGPLv3/GPLv3 — accessed from Rust via `cxx-qt`**.

**Rationale:** Theme fidelity on both KDE and GNOME is the discriminating driver, and Qt is the only option that satisfies it: native on KDE by definition, well-integrated on GNOME via platform themes and the portal. It also brings the most mature canvas layer and accessibility stack, both critical for a diagram editor. GTK4 fails on KDE (libadwaita ignores Breeze); Rust-native toolkits fail on both desktops. The commercial Qt license is excluded by the operator's free/OSS tooling policy; the open-source edition fully covers pg-schema's needs.

---

## Consequences

- **Positive:** Native look and behavior on KDE and near-native on GNOME, including live dark/light switching via the portal; mature canvas (Qt Quick / QGraphicsScene) for the diagram editor; mature accessibility; straightforward Flatpak packaging on the KDE runtime.
- **Negative / trade-offs:** A C++ interop layer (`cxx-qt`) inside the Rust codebase — an unsafe FFI boundary that must be contained and managed; heavier build and runtime dependency on Qt libraries; LGPLv3 compliance requires dynamic linking against Qt (standard practice in deb/rpm/Flatpak); dependency on KDAB's continued maintenance of `cxx-qt`.
- **Follow-ups:** Choose Qt Widgets vs Qt Quick/QML for the UI layer — to be decided in the spec, or in a further ADR if it proves contentious. Contain all `cxx-qt` FFI behind a dedicated UI-boundary module so the domain core stays pure Rust.

---

## Links

- **Research:** None — the comparison lives in this ADR; the KDE/GNOME integration analysis was conducted during the interview.
- **Related ADRs:** ADR-001 (implementation language: Rust)
- **Docs to sync:** `docs/prd.md` (candidate ADR list — this decision is now recorded)
