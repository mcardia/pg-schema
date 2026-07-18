---
title: Diagram rendering and layout — Plan
audience: [engineering, AI agents]
---

# Plan: Diagram rendering and layout

## Technical approach

Two pure-Rust engines live in the domain core (ADR-003, ADR-010), both operating on plain data and covered by metric-based tests. The placement engine builds a graph from the schema's tables and FK edges, runs Sugiyama-style phases (layering, crossing minimization, coordinate assignment), packs disconnected components, and in *preserve* mode computes positions only for unplaced nodes, anchored near their neighbors. The routing engine builds an orthogonal visibility/grid graph from node rectangles, finds paths with A* (cost = length + bend penalty), then nudges parallel runs apart; changes invalidate only the affected region so drag re-routes stay local and fast. Both run off the UI thread as jobs on the existing background runtime; results are applied to the view-model when ready. The QML canvas (ADR-005) renders tables as scene-graph items and connectors as generated geometry, with viewport-based progressive rendering for large schemas. A `LayoutStore` aspect of the model carries positions, user-owned markers, and the per-model mode flag — persisted per `docs/reference/model-files.md`, validated on load with fallback to auto-layout. Moves and resets go through the ADR-011 snapshot service. A regression harness runs both engines over the PRD reference schemas and asserts crossing/bend/path-length thresholds. Per ADR-010, the implementation follows the published literature: Sugiyama-style layered placement (Sugiyama, Tagawa & Toda, "Methods for Visual Understanding of Hierarchical System Structures", 1981) and the Wybrow–Marriott orthogonal connector routing papers (Wybrow, Marriott & Stuckey — "Orthogonal Connector Routing", GD 2009, and the libavoid incremental-routing work), which serve as the design documents for the two engines.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/core/` — new `layout/` bounded context: placement engine (Sugiyama phases, component packing, incremental placement), routing engine (visibility graph, A*, nudging, local invalidation), quality metrics, `LayoutStore` model aspect (positions, user-owned markers, mode flag), snapshot integration (ADR-011)
- `crates/ui/` — diagram canvas QML (table items, connector geometry, viewport-based progressive rendering), pan/zoom/drag interaction, layout-mode toggle, reset command + confirmation dialog, corrupt-layout warning
- `crates/app/` — wiring of layout jobs onto the background runtime
- `docs/reference/model-files.md` — register the layout-data section (positions, user-owned markers, per-model mode flag); the doc is authored by reverse-engineering task 1, this feature registers its layout section there
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/model-files.md` — the layout-data shape is **defined there**, referenced here; ADR-007 canonical rules apply.
- Other contracts: reverse-engineering handoff (imported model in → auto-layout out; workspace shell of tabs/tree consumed, not modified); ADR-011 snapshot service for undo of moves and resets.

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database.
- Layout-data section added to `docs/reference/model-files.md` (positions, user-owned markers, per-model layout-mode flag) — registered above.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` placement engine | Unit + property tests: layering, crossing minimization, no node overlap, component packing, incremental placement near neighbors | Criteria 6 (preserve mode), 7 (automatic mode) |
| `core` routing engine | Unit tests: right-angles only, obstacle avoidance, parallel-run nudging, local invalidation on change, unroutable fallback | Criteria 1 (orthogonal rendering), 5 (re-route around user positions) |
| `core` regression harness | Metric assertions (crossing count, bend count, path length) over the `fixtures/` reference-schema suite (small/medium/large/RLS-heavy, built by this feature's tasks), thresholds fixed by the calibration task and gating regressions | Criterion 2 (layout quality) |
| `core` performance | Benchmarks: local re-route during simulated drag at 100+ tables; full placement time | Criterion 3 (engine side of fluidity) |
| `core` `LayoutStore` | Unit tests: save/restore round-trip, user-owned markers, mode flag, corrupt-data fallback path | Criteria 8 (persistence), 10 (fallback) |
| `core` snapshot integration | Unit tests: move and reset produce snapshots; undo restores the arrangement | Criteria 9 (reset undoable), 11 (undo) |
| `ui` bridge + QML | View-model tests: mode toggle, reset confirmation flow, corrupt-layout warning; smoke test: open large schema, progressive render, pan/zoom/drag responsiveness | Criteria 3 (canvas side), 4 (progressive), 9 (confirmation UX) |
