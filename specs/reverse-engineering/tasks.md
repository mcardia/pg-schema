---
title: Reverse engineering — Tasks
audience: [engineering, AI agents]
---

# Tasks: Reverse engineering

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [ ] 1. Author `docs/reference/model-files.md` — the ADR-007 model shape for all coverage entity types
- [ ] 2. `core`: model entities — tables (incl. partitioning), columns, data types (enums, domains, composites) + validation + unit tests
- [ ] 3. `core`: model entities — constraints and indexes (partial/expression, operator classes) + unit tests
- [ ] 4. `core`: model entities — views, materialized views, functions, procedures, triggers, sequences, extensions, RLS policies + unit tests
- [ ] 5. `core`: cross-reference graph (FKs, trigger→function, index→columns, partition→parent, view dependencies; external-reference notices) + unit tests
- [ ] 6. `core`: `Introspector` port + progress/cancellation/warning/notice types
- [ ] 7. `core`: import orchestration service (selection → extraction → assembly → atomic commit; abort paths) + unit tests against a mock port
- [ ] 8. `core`: merge service with identity rules (OID-anchored; rename → drop+add notice) + unit tests
- [ ] 9. `adapter-db`: server version detection + PG 14–17 version-layer scaffold (unsupported-version refusal) + tests
- [ ] 10. `adapter-db`: schema discovery query (non-system, privilege-aware) + Docker integration test
- [ ] 11. `adapter-db`: tables/columns/types introspection + integration tests vs the reference database
- [ ] 12. `adapter-db`: constraints/indexes introspection + integration tests
- [ ] 13. `adapter-db`: views, matviews, routines, triggers, sequences, extensions, RLS introspection + integration tests
- [ ] 14. `adapter-db`: degraded paths — privilege skips as warnings, single retry on transient errors, connection-loss abort + integration tests
- [ ] 15. `adapter-db`: PG 14/15/16/17 matrix equivalence test
- [ ] 16. Background import job on the runtime: progress event stream, cancellation token, atomic commit/rollback + async tests
- [ ] 17. Performance test: generated ~200-table database, import < 30 s
- [ ] 18. `ui`: import wizard — schema selection, progress, cancel, warnings report
- [ ] 19. `ui`: schema tabs + single collapsible entity tree (view-model, QML, bridge tests)
- [ ] 20. `app`: wiring + end-to-end smoke — import reference DB → tabs and tree populated
- [ ] 21. `README.md` feature summary update
