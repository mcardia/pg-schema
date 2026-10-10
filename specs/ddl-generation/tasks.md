---
title: Forward engineering (DDL generation) — Tasks
audience: [engineering, AI agents]
---

# Tasks: Forward engineering (DDL generation)

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. Core `ddl/`: change-set types — typed create/alter/drop operations per entity with identity carriage + diff API skeleton
- [x] 2. Core diff: schemas, tables, columns
- [x] 3. Core diff: constraints, indexes
- [x] 4. Core diff: views, materialized views, functions, procedures, triggers
- [x] 5. Core diff: sequences, enums, domains, composites, extensions, partitions, RLS policies
- [x] 6. Core diff: rename-vs-drop+add identity handling + explicit warning
- [x] 7. Core: normalization interplay — semantically equal (server-rewritten) states yield an empty change set
- [x] 8. Core ordering: topological sort over the cross-reference graph
- [x] 9. Core ordering: cycle-breaking (deferred closing statements) + unresolvable-conflict diagnostic
- [x] 10. Core emitters (CREATE): schemas, tables, columns
- [x] 11. Core emitters (CREATE): constraints, indexes
- [x] 12. Core emitters (CREATE): views, materialized views, functions, procedures, triggers
- [ ] 13. Core emitters (CREATE): sequences, enums, domains, composites, extensions, partitions, RLS policies
- [ ] 14. Core emitters: ALTER/DROP forms for diff scripts
- [ ] 15. Core: selection filtering + assumed-to-exist notices + empty-selection handling
- [ ] 16. Core: warnings channel — structured warnings, non-expressible states, saved-file comment-header format
- [ ] 17. Integration: containerized PG 14–17 harness scaffolding + round-trip test family (ADR-009)
- [ ] 18. Integration: idempotence test family + model-never-mutated / no-DB-write assertions
- [ ] 19. App: generation service on the background runtime (full / per-schema / selection flows)
- [ ] 20. App: diff flow — read-only introspection reuse, progress, cancel, connection-loss abort
- [ ] 21. UI: script viewer QML (read-only, SQL highlighting) + warnings panel + bridge QObject
- [ ] 22. UI: entry points (menu, tab/tree/diagram context), copy/save byte-identical + save-failure path + README feature-summary update
