---
title: Live synchronization and drift detection — Tasks
audience: [engineering, AI agents]
---

# Tasks: Live synchronization and drift detection

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [ ] 1. Core `sync/`: destructive-change classifier over the FR-006 change set (DROP TABLE/COLUMN, lossy `USING` type changes, cascade forms)
- [ ] 2. Core `sync/`: transactional-capability classifier (statements that cannot run in a transaction block)
- [ ] 3. Core `sync/`: drift report model — per-entity differences with direction; empty on equal models
- [ ] 4. Adapter: statement execution through the session port — transaction control, per-statement results, stop-at-first-failure outside transactions
- [ ] 5. App: sync service — introspect → diff → classify → preview model handoff on the background runtime
- [ ] 6. App: confirmed-apply path — transactional execution, rollback on failure, per-statement report assembly
- [ ] 7. App: history clear on successful sync only (ADR-011 snapshot service integration)
- [ ] 8. App: drift detection on model open and on demand — reuse introspect+diff, cancellable, no partial results
- [ ] 9. App: drift import — FR-002 identity-preserving merge committed as one undoable snapshot; database untouched
- [ ] 10. App: concurrency guard — sync/drift/import/edit mutual exclusion with reasons; read-only activities exempt
- [ ] 11. Integration (containerized PG 14–17): sync apply success and rollback-on-failure families, permission-error reporting
- [ ] 12. Integration: post-sync idempotence (no drift after sync) and connection-loss mid-execution leaves database unchanged
- [ ] 13. Integration: drift flow — external change detected on open/on demand; import merges without touching the database
- [ ] 14. UI: sync preview dialog — exact ordered statements, destructive highlights, non-transactional flags, history-reset notice
- [ ] 15. UI: destructive second confirmation naming the statements; nothing-to-sync short-circuit notice
- [ ] 16. UI: execution report view (per-statement results) + drift list with import/sync resolution actions + locked-state UX
- [ ] 17. QML smoke tests (preview gates execution; cancel paths change nothing) + README feature-summary update
