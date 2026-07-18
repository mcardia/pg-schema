---
title: Live synchronization and drift detection — Plan
audience: [engineering, AI agents]
---

# Plan: Live synchronization and drift detection

## Technical approach

The feature is an orchestration over engines that already exist: the FR-006 `ddl` context supplies `diff(introspected, model)` and statement rendering; the FR-002 pipeline supplies read-only introspection and the identity-preserving merge; ADR-011's snapshot service supplies the history-reset rule. What this feature adds to the pure core (`sync/` in `crates/core`) is classification and reporting logic: a destructive-change classifier over the change set (DROP TABLE, DROP COLUMN, lossy type changes with `USING`, and their cascade forms), a transactional-capability classifier (statements PostgreSQL cannot run in a transaction block), and the drift report model (per-entity differences with direction). All pure functions over the change set.

The sync service (in `crates/app`, on the ADR-006 runtime) drives the flow: introspect → diff → classify → hand the preview model to the UI; on confirm, execute the rendered statements through the session port — one transaction where possible, flagged statements outside it, stopping at first failure — then report per statement, and on success call the snapshot service's history clear. Drift detection reuses the same introspect+diff path, presented as a list instead of a preview; drift import calls the FR-002 merge and commits it as one ADR-011 snapshot. A concurrency guard in the application layer serializes sync, drift, import, and edit commits. The UI (ADR-005, per the standards) contributes the preview dialog (ordered statements, destructive highlights, non-transactional flags, history-reset notice), the second destructive confirmation naming the statements, the per-statement result report, and the drift list with its two resolution actions.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/core/` — new `sync/` bounded context: destructive-change classifier, transactional-capability classifier, drift report model; all over the FR-006 change set
- `crates/adapter-pg/` — statement execution through the session port (transaction control, per-statement results); introspection reused unchanged
- `crates/ui/` — sync preview dialog (highlights, flags, history-reset notice), destructive second confirmation, execution report view, drift list with import/sync actions, locked-state UX
- `crates/app/` — sync service orchestration on the background runtime; concurrency guard across sync/drift/import/edit
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/model-files.md` (ADR-007) — referenced; sync does not change file shapes.
- Other contracts: FR-006 change set and statement rendering (consumed as-is — sync never re-derives DDL its own way); FR-002 introspection and identity-preserving merge (drift side and drift import); connection-management session/DbGateway port (execution and read-only introspection); ADR-011 snapshot service (single-snapshot drift import; history clear on successful sync).

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to the model-file shape.
- User databases change only by executing the previewed DDL after explicit confirmation — that is the feature, not a schema registration.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` destructive classifier | Unit tests: every destructive form flagged (DROP TABLE/COLUMN, lossy `USING` changes, cascades); non-destructive never flagged | Criterion 2 |
| `core` transactional classifier | Unit tests: non-transaction-block statements identified; everything else transactional | Criterion 4 |
| `core` drift report | Unit tests: per-entity differences with direction; empty report on equal models | Criteria 8, 9 |
| Integration (containerized PG 14–17) | Sync apply: preview statements executed verbatim; success path; failure path rolls back leaving catalogs unchanged; permission errors per statement | Criteria 1, 4, 5, 6 |
| Integration (containerized PG 14–17) | Post-sync idempotence: sync then drift-check reports none; connection-loss mid-execution leaves database unchanged | Criteria 8, 11 |
| Integration | Drift flow: external change → detected on open and on demand; import merges identity-preservingly without touching the database | Criteria 9, 10 |
| `core`/app snapshot integration | Unit tests: history cleared only on successful sync; drift import is exactly one undoable snapshot | Criteria 7, 10 |
| App concurrency guard | Tests: sync/drift/import/edit mutual exclusion; read-only activities unaffected | Criterion 12 |
| `ui` bridge + QML | Tests: preview shows exact statements; destructive second confirmation gates execution; nothing-to-sync short-circuit; report rendering; cancellable drift | Criteria 1, 2, 3, 12 |
