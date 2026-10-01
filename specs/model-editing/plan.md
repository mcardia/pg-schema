---
title: Model editing — Plan
audience: [engineering, AI agents]
---

# Plan: Model editing

## Technical approach

All editing semantics live in the pure domain core (ADR-003) as an `editing` bounded context operating on plain model data. Each user action is an edit operation — a typed create/update/delete payload per entity type — applied by a pure function: validate → apply to a candidate model → commit. The validation engine checks namespace-aware name uniqueness, PostgreSQL identifier rules (with quoting; reserved words produce a non-blocking warning), and contradictory definitions, returning field-level diagnostics; an operation that fails validation never touches the model. The impact analyzer walks the model's cross-reference graph (the same identity concepts ADR-009 relies on) to produce the dependents list for deletions and drive a consistent cascade — no dangling references by construction. A committed operation becomes exactly one ADR-011 snapshot, giving undo/redo and keeping every committed state a valid, saveable ADR-007 model.

The UI (ADR-005, per docs/standards/CXX-QT.md and docs/standards/QT-QML.md) contributes no logic: each entity type gets a QML structured editor built from shared field components (identifier field, type picker, column picker, SQL body editor), driven by an edit-session bridge QObject that loads the entity into properties, exposes a confirm invokable, and surfaces validation diagnostics per field. Validation and apply are fast pure calls, invoked synchronously through the bridge on the Qt thread — no background jobs for editing itself. On commit, a model-change notification refreshes the entity tree, tab set, and diagram view-models; new and changed nodes flow through the FR-003 incremental placement/routing contract under the active layout mode. While an import/merge job is running, edit commands are disabled with a visible reason.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/core/` — new `editing/` bounded context: edit-operation catalog (per entity type, including schema lifecycle), validation engine, impact analyzer + cascade, snapshot commit integration (ADR-011)
- `crates/ui/` — QML structured editors per entity type + shared field components; edit-session bridge QObjects; context menus (tree, diagram); delete-impact dialog; editing-locked state; editor-closes-on-entity-removal behavior
- `crates/app/` — wiring the commit/notification pipeline
- `README.md` — feature summary update
- `docs/reference/model-files.md` — referenced only; editing introduces no file-shape change

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/model-files.md` (ADR-007) — referenced; editing produces only states already expressible there.
- Other contracts: ADR-011 snapshot service (one confirmed edit = one snapshot; reset-on-sync); FR-003 incremental placement/routing contract (new/changed nodes placed per active layout mode); workspace shell from the reverse-engineering spec (tabs/tree consume model-change notifications; shell not modified).

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database (editing is model-only by definition).
- None to the model-file shape — nothing to register against `docs/reference/model-files.md`.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` edit operations | Unit tests per entity type: create/update/delete apply correctly; edit round-trip parity with the FR-002 coverage list | Criteria 1, 2, 3 |
| `core` validation engine | Unit tests: duplicate names per namespace, identifier rules + quoting, reserved-word warning, contradictory definitions; field-level diagnostics | Criterion 4 |
| `core` impact analyzer + cascade | Unit tests: dependents listed completely, cascade leaves no dangling references, external references informational, schema delete = full-content impact, an extension installed in the deleted schema is detached to an external install schema and reported as changed | Criterion 5, schema management |
| `core` snapshot integration | Unit tests: one confirmed edit = one snapshot; undo/redo restores exact model + diagram state; cancel is not a history step | Criterion 6 |
| `core` model validity | Property tests: arbitrary valid edit sequences always yield a valid, saveable ADR-007 model | Criterion 10 |
| `ui` bridge view-models | Tests: edit-session load/confirm/error surfacing per field, editor closes on entity removal, editing locked during import | Criteria 1, 2, 4 (UX side) |
| `ui` QML smoke | Create schema → new tab + tree section; create table from diagram → placed per layout mode; no-DB assertion (no connection activity during edits) | Criteria 7, 8, 9 |
| Cross-feature (deferred) | Round-trip harness edit → DDL → scratch DB → re-import, activated when FR-006/FR-007 land | Criterion 11 |
