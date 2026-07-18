---
title: Forward engineering (DDL generation) — Plan
audience: [engineering, AI agents]
---

# Plan: Forward engineering (DDL generation)

## Technical approach

The ADR-009 engine lives in the pure domain core as a `ddl` bounded context with two pure stages. Stage 1 — diff: a pairwise comparison of two models (both already normalized per ADR-008's `pg_get_*` forms) produces a typed change set — create/alter/drop operations per entity, carrying identity so FR-007 can later reuse the exact same output. Full generation is `diff(empty, model)`; the diff script is `diff(introspected, model)`; a selection filters the change set and computes the "assumed to exist" notices from unmet prerequisites. Stage 2 — emission: the change set is topologically ordered over the cross-reference graph (cycle-breaking by deferring closing statements) and rendered into PostgreSQL 14+ DDL text plus a structured warning list. Both stages are pure functions — no I/O, fully unit-testable.

Around the core: a generation service on the background runtime (ADR-006) orchestrates the flows — for diff scripts it drives the reverse-engineering introspection pipeline read-only (with progress and cancellation) and then calls the pure engine. The UI (ADR-005, per the standards) is a read-only script viewer QML component with SQL highlighting, copy-to-clipboard, save-to-file (warning-comment header prepended on save), and a warnings panel; a bridge QObject exposes script text, warnings, progress, and cancel. The two existential test families mandated by ADR-009 — round-trip and idempotence — are built in this feature as an integration harness against real containerized PostgreSQL 14–17.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/core/` — new `ddl/` bounded context: model diff (pairwise comparison, change-set types, identity/rename handling), selection filtering + prerequisite notices, topological ordering with cycle-breaking, DDL emitters per entity type, structured warnings
- `crates/adapter-pg/` (introspection adapter from FR-002) — reused read-only; no changes expected
- `crates/ui/` — script viewer QML (read-only, SQL highlighting), warnings panel, copy/save actions, progress + cancel for the diff flow, generation entry points (menu, tab/tree/diagram context)
- `crates/app/` — generation service wiring on the background runtime
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/model-files.md` (ADR-007) — the model is the engine's input, referenced only.
- Other contracts: the change set produced by the diff stage is a contract consumed later by FR-007 (apply/sync) — same engine, same output; reverse-engineering introspection pipeline (read-only reuse, including its progress/cancel semantics); connection-management session/DbGateway port for the diff flow.

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database (generation is read-only; introspection reads only pg_catalog).
- None to the model-file shape.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` diff | Unit tests per entity type: pairwise comparison, change-set correctness, rename-vs-drop+add warning | Criteria 2, 4 |
| `core` normalization interplay | Unit tests: semantically equal (server-rewritten) states produce an empty change set | Criterion 5 |
| `core` ordering | Unit + property tests: topological validity over the cross-reference graph, cycle-breaking, unresolvable-conflict diagnostic | Criteria 1, 3 |
| `core` emitters | Golden-file unit tests per entity type: exact PostgreSQL 14+ statement text | Criteria 1, 7 (coverage) |
| `core` selection | Unit tests: exact-selection emission, assumed-to-exist notices, empty-selection message | Criterion 2 |
| `core` warnings | Unit tests: non-expressible states become specific warnings; empty-script labeling; saved-file comment header | Criterion 7 |
| Integration (containerized PG 14–17) | Round-trip family (ADR-009 mandate): full script → scratch DB → re-introspect → equals model | Criteria 1, 6 |
| Integration (containerized PG 14–17) | Idempotence family (ADR-009 mandate): apply diff → diff again → empty script | Criterion 5 |
| `ui` bridge + QML | Tests: viewer read-only, copy/save byte-identical, save-failure error path, progress + cancel, abort on connection loss | Criteria 8, 10, 11 |
| Cross-cutting | Assertions: model never mutated; no DB writes ever (statement log inspection in integration runs) | Criterion 9 |
