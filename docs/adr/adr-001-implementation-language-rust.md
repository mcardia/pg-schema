---
title: "ADR-001 — Implementation language: Rust"
status: Accepted
---

# ADR-001 — Implementation language: Rust

## Context

pg-schema is a new native Linux desktop application for visualizing and editing PostgreSQL databases (see the PRD at `docs/prd.md`). The product must feel native on both KDE and GNOME, render large schema diagrams fluidly (target: 60 fps with up to 100 tables on screen), and ship as .deb, .rpm, and Flatpak packages. The implementation language gates every later decision — GUI toolkit, PostgreSQL driver, packaging — so it must be decided before any other technical work. C and C++ were excluded up front by the operator.

---

## Decision drivers

- Native KDE/GNOME integration capability: access to production-grade Qt and/or GTK4 bindings
- Rendering performance for large diagrams: no GC pauses, low overhead
- Memory safety without a managed runtime
- Quality of the PostgreSQL driver ecosystem
- Packaging simplicity for .deb/.rpm/Flatpak: self-contained binaries, minimal runtime dependencies
- Long-term viability and community momentum

---

## Considered options

### Rust
- **Most Native:** Best native-toolkit access outside C/C++: `gtk-rs` is a first-class GTK4 binding, and `cxx-qt` (maintained by KDAB) provides production-grade Qt access. System dark/light detection available via the freedesktop portal.
- **Most Used:** Large and fast-growing systems/desktop ecosystem; mature PostgreSQL drivers (`tokio-postgres`, `sqlx`); repeatedly the most admired language in developer surveys.
- **Future-Proof:** Strong momentum, corporate and community backing, no runtime to be deprecated; compiles to self-contained binaries ideal for all three packaging targets.
- **Pros:** Native performance without GC; memory safety; best-in-class packaging story; both Qt and GTK4 paths open for ADR-002; excellent PostgreSQL drivers.
- **Cons:** Steeper learning curve; slower initial development pace; long compile times; GUI ecosystem younger than Qt/GTK in C++.

### Go
- **Most Native:** No serious Qt or GTK bindings; available GUI toolkits (Fyne, Gio) draw their own widgets and integrate poorly with KDE/GNOME.
- **Most Used:** Very popular for services and CLIs; desktop GUI usage is marginal.
- **Future-Proof:** Language is stable and well-backed, but its desktop GUI ecosystem shows no trajectory toward native integration.
- **Pros:** Simple language; fast builds; good PostgreSQL libraries; easy static binaries.
- **Cons:** Fails the native-integration driver outright; GC pauses; large binaries; immature canvas/diagram tooling.

### C# / .NET (Avalonia)
- **Most Native:** Avalonia renders its own widgets via Skia — it mimics themes but is never truly native on KDE or GNOME.
- **Most Used:** Mature framework with solid tooling and a sizable community; Linux desktop remains a secondary audience.
- **Future-Proof:** Microsoft-backed runtime; Native AOT improving but with caveats; open-source (MIT).
- **Pros:** Productive; good canvas performance; mature GUI framework; solid PostgreSQL driver (Npgsql).
- **Cons:** Non-native look and feel on both target desktops; runtime dependency or AOT caveats; heavier .deb/.rpm/Flatpak packaging.

Rejected without full evaluation: **Python/PySide** (first-class Qt integration but performance ceiling for large diagrams and painful distro packaging), **Vala** (GNOME-only bias, tiny community), **Dart/Flutter** (own renderer, never native on Linux desktops).

---

## Decision

pg-schema is implemented in **Rust**.

**Rationale:** Rust is the only candidate that satisfies the two discriminating drivers simultaneously: genuinely native KDE/GNOME integration (via `gtk-rs` or `cxx-qt`, deferred to ADR-002) and GC-free rendering performance for large diagrams. It adds memory safety, mature PostgreSQL drivers, and the simplest packaging story for .deb/.rpm/Flatpak. Go and C#/Avalonia both fail the native-integration driver; the early-rejected options each fail performance, packaging, or desktop-coverage drivers.

---

## Consequences

- **Positive:** Native performance and memory safety without a runtime; both Qt and GTK4 integration paths remain open for ADR-002; self-contained binaries simplify all three packaging targets; strong PostgreSQL driver ecosystem.
- **Negative / trade-offs:** Steeper learning curve and slower initial development pace than Go or C#; long compile times; the Rust GUI ecosystem is still maturing, so the toolkit decision (ADR-002) carries real risk.
- **Follow-ups:** ADR-002 (GUI toolkit selection) is the immediate next decision and depends on this one. No exit path is planned — changing language later means a rewrite; this is accepted.

---

## Links

- **Research:** None — the comparison is small enough to live in this ADR.
- **Related ADRs:** ADR-002 (GUI toolkit selection, to be authored)
- **Docs to sync:** `docs/prd.md` (candidate ADR list — this decision is now recorded)
