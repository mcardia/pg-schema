---
title: Model editing — Tasks
audience: [engineering, AI agents]
---

# Tasks: Model editing

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [ ] 1. Core `editing/`: edit-operation catalog — typed create/update/delete payloads for every entity type including schema lifecycle (data structures + tests)
- [ ] 2. Core: validation engine — PostgreSQL identifier rules, quoting, reserved-word non-blocking warning
- [ ] 3. Core: validation engine — namespace-aware name-uniqueness checks
- [ ] 4. Core: validation engine — contradictory-definition checks + field-level diagnostics type
- [ ] 5. Core: apply functions — schema lifecycle (create/rename; delete deferred to the cascade task)
- [ ] 6. Core: apply functions — tables and columns
- [ ] 7. Core: apply functions — constraints (PK, FK, unique, check, exclusion)
- [ ] 8. Core: apply functions — indexes (including partial/expression, operator classes)
- [ ] 9. Core: apply functions — views and materialized views (SQL body field)
- [ ] 10. Core: apply functions — functions, procedures, triggers
- [ ] 11. Core: apply functions — sequences, enums, domains, composites
- [ ] 12. Core: apply functions — extensions, partitions, RLS policies
- [ ] 13. Core: impact analyzer — dependents from the cross-reference graph
- [ ] 14. Core: cascade deletion — consistent cascade, schema delete as full-content impact, external references informational
- [ ] 15. Core: commit pipeline — validate → apply → commit as one ADR-011 snapshot; undo/redo restore tests; cancel is not a history step
- [ ] 16. Core: property tests — arbitrary valid edit sequences always yield a valid, saveable ADR-007 model
- [ ] 17. UI: shared field components (identifier field, type picker, column picker, SQL body editor) + edit-session bridge QObject base
- [ ] 18. UI: table and column editors + delete-impact dialog
- [ ] 19. UI: constraint and index editors
- [ ] 20. UI: view, materialized-view, function, procedure, and trigger editors
- [ ] 21. UI: sequence, enum, domain, composite, extension, partition, and RLS-policy editors + schema editor
- [ ] 22. UI: context menus on entity tree and diagram; create flows; new-node handoff to FR-003 placement per layout mode
- [ ] 23. App/UI: propagation wiring (model-change notification → tree/tabs/diagram refresh); editing locked during import; editor closes on entity removal
- [ ] 24. QML smoke tests (schema → tab + tree section; no-DB assertion during edits) + README feature-summary update
