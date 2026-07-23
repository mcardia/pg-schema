---
title: Reverse engineering — Tasks
audience: [engineering, AI agents]
---

# Tasks: Reverse engineering

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. Author `docs/reference/model-files.md` — the ADR-007 model shape for all coverage entity types
- [x] 2. `core`: model entities — tables (incl. partitioning), columns, data types (enums, domains, composites) + validation + unit tests
- [x] 3. `core`: model entities — constraints and indexes (partial/expression, operator classes) + unit tests
- [x] 4. `core`: model entities — views, materialized views, functions, procedures, triggers, sequences, extensions (manifest-scoped, tracked separately), RLS policies + unit tests
- [x] 5. `core`: cross-reference graph (FKs, trigger→function, index→columns, partition→parent, view dependencies; external-reference notices) + unit tests
- [x] 6. `core`: `Introspector` port + progress/cancellation/warning/notice types
- [x] 7. `core`: import orchestration service (selection → extraction → assembly → atomic commit; abort paths) + unit tests against a mock port
- [x] 8. `core`: merge service with identity rules (OID-anchored; rename → drop+add notice) + unit tests
- [x] 9. `adapter-pg`: server version detection + PG 14–17 version-layer scaffold (unsupported-version refusal) + tests
- [x] 10. `adapter-pg`: schema discovery query (non-system, privilege-aware) + Docker integration test
- [x] 11. `adapter-pg`: tables/columns/types introspection + integration tests vs the reference database
- [x] 12. `adapter-pg`: constraints/indexes introspection + integration tests
- [x] 13. `adapter-pg`: views, materialized views, functions and procedures introspection + integration tests
- [x] 14. `adapter-pg`: triggers, sequences, extensions (manifest-scoped, tracked separately), RLS-policies introspection + integration tests
- [x] 15. `adapter-pg`: degraded paths — privilege skips as warnings, single retry on transient errors, connection-loss abort + integration tests
- [x] 16. `adapter-pg`: PG 14/15/16/17 matrix equivalence test
- [ ] 17. Background import job on the runtime: progress event stream, cancellation token, atomic commit/rollback + async tests
- [ ] 18. `fixtures/`: reference-database generator — deterministic script producing the PRD's ~200-table acceptance database (full FR-002 entity-type coverage), committed with its generated `.sql` per the fixtures conventions in AGENTS.md
- [ ] 19. Performance test: the generated ~200-table database, import < 30 s
- [ ] 20. `ui`: workspace shell — main window, menu bar (Project / Edit / Database), standard shortcuts, pre-import empty state; connection manager re-hosted as the Connections dialog; undo-history's Edit-menu component mounted — QML tests
- [ ] 21. `ui`: import wizard — schema selection, progress, cancel, warnings report
- [ ] 22. `ui`: schema tabs + single collapsible entity tree (view-model, QML, bridge tests)
- [ ] 23. `app`: wiring + end-to-end smoke — import reference DB → tabs and tree populated; cold-start measurement: launch → pre-import empty state in under 2 s (PRD target, owned here)
- [ ] 24. `README.md` feature summary update
