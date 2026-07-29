---
title: Diagram rendering and layout — Tasks
audience: [engineering, AI agents]
---

# Tasks: Diagram rendering and layout

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. Register the layout-data section in `docs/reference/model-files.md` (positions, user-owned markers, per-model mode flag)
- [x] 2. `core/layout`: graph types + quality-metrics module (crossing count, bend count, path length) + unit tests
- [x] 3. `core/layout`: placement — layering phase (Sugiyama) + tests
- [x] 4. `core/layout`: placement — crossing minimization + coordinate assignment + tests
- [x] 5. `core/layout`: placement — disconnected-component packing (no overlap) + tests
- [x] 6. `core/layout`: placement — incremental mode (new nodes near neighbors, user positions untouched) + tests
- [x] 7. `core/layout`: routing — orthogonal visibility/grid graph construction + tests
- [x] 8. `core/layout`: routing — A* with bend penalty; right-angles-only and obstacle-avoidance tests
- [x] 9. `core/layout`: routing — nudging/parallel-run separation + unroutable-connector fallback + tests
- [x] 10. `core/layout`: routing — local invalidation and incremental re-route + tests
- [x] 11. `core`: `LayoutStore` model aspect — save/restore round-trip, user-owned markers, mode flag, corrupt-data fallback + tests
- [x] 12. `core`: layout-mode policy service (*preserve* vs *automatic* applied on model change) + tests
- [x] 13. `core`: snapshot integration — moves and resets snapshotted, undo restores arrangement + tests
- [x] 14. `fixtures/`: reference-schema suite — small (`acme.sql`, existing), medium, large (the ~200-table database from the reverse-engineering generator), and RLS-heavy — committed per the fixtures conventions in AGENTS.md
- [x] 15. `core`: threshold calibration — run both engines over the suite, record crossing/bend/path-length metrics, and fix the calibrated values as the regression thresholds (documented beside the harness)
- [x] 16. `core`: regression harness over the reference-schema suite gating on the calibrated thresholds
- [x] 17. `core`: performance benchmarks — local re-route during simulated drag at 100+ tables; full placement time
- [x] 18. `app`: layout jobs on the background runtime (off-thread compute, apply-when-ready) + async tests
- [x] 19. `ui`: canvas — table scene-graph items + connector geometry rendering
- [x] 20. `ui`: pan/zoom/drag interaction with live re-route
- [x] 21. `ui`: viewport-based progressive rendering for large schemas
- [x] 22. `ui`: layout-mode toggle, reset command + confirmation dialog, corrupt-layout warning + view-model tests
- [x] 23. `app`: end-to-end smoke — import reference DB → diagrams in tabs; arrange, save, reopen, exact restore; wire `commit_table_drag` into `LayoutHistory` so a table move (not just a reset) is undoable, per spec.md's undo-integration acceptance criterion
- [x] 24. `ui`/`app`: mount `DiagramCanvas.qml` into `SchemaWorkspace.qml`'s per-tab content, replacing the placeholder label — derive each schema's `LayoutGraph` from the real imported model and wire a real, per-tab `DiagramLayoutController` so an imported database's diagrams are genuinely visible and interactive in the running app, closing the gap task 23's own smoke test worked around with a synthetic harness rather than the real workspace shell
- [ ] 25. `README.md` feature summary update
