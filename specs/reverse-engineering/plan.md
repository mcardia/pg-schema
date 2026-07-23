---
title: Reverse engineering — Plan
audience: [engineering, AI agents]
---

# Plan: Reverse engineering

## Technical approach

The import is a domain service in a new `reverse-engineering` bounded context (hexagonal, ADR-003). A driven adapter implements introspection behind a new `Introspector` port, issuing read-only `pg_catalog` queries (ADR-008) over the session obtained from connection-management's `DbGateway`. A version layer selects query variants for PG 14–17. Extraction runs as a background job on the tokio runtime (ADR-006), streaming progress events to the UI and honoring a cancellation token. Extracted raw catalog rows are assembled into ADR-007 domain model objects per schema; a merge service reconciles them against any existing model using stable identities (OID-anchored where possible). On success the model is committed atomically, handed to the layout engine (ADR-010), and the workspace opens one tab per schema with the single entity tree on the left, collapsible per schema.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/core/` — new `model/` domain (ADR-007 entities for all coverage types), `reverse_engineering/` domain service (import orchestration, merge service, identity rules), new `Introspector` port
- `crates/adapter-pg/` — `Introspector` implementation: pg_catalog queries, PG 14–17 version layer, progress/cancellation on the existing runtime
- `crates/ui/` — workspace shell (main window, menu bar, standard shortcuts, pre-import empty state; connection manager re-hosted as a dialog), import wizard (schema selection, progress, warnings report), schema tabs, entity tree (cxx-qt bridge + QML)
- `crates/app/` — wiring of the new port/adapter
- `docs/reference/model-files.md` — new reference doc: the ADR-007 model shape, defined there (authored as a task of this feature), referenced by the future save/load spec
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/model-files.md` — the model shape is **defined there** (authored as a task of this feature), referenced here; ADR-007 canonical rules apply.
- Other contracts: `pg_catalog` as the read contract (ADR-008); PostgreSQL server compatibility 14–17 (PRD); connection-management's `DbGateway` port and session registry (sibling spec — consumed, not modified).

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database — introspection is strictly read-only.
- New reference doc `docs/reference/model-files.md` registered above (authored by this feature).

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` model + merge (domain) | Unit tests: entity assembly, cross-references, merge identity rules, model validation | Criteria 2 (assembly), 7 (merge, no duplicates), 9 (valid model) |
| `adapter-pg` introspector | Integration tests against real PostgreSQL in Docker, PG 14/15/16/17 matrix, using the PRD reference database | Criteria 1 (schema discovery), 2 (100% coverage), 8 (version equivalence) |
| `adapter-pg` degraded paths | Integration tests: restricted-privilege role, forced connection drop mid-import | Criteria 5 (privilege-revoked abort), 6 (clean abort) |
| Background job (runtime) | Async tests: progress event stream, cancellation token, atomic commit/rollback | Criteria 3 (visible progress), 4 (clean cancel) |
| Performance | Timed integration run on a ~200-table generated database | Criterion 3 (< 30 s) |
| `ui` bridge + QML | Bridge unit tests for view-model state (tabs list, tree structure, warnings); smoke test for wizard flow | Criterion 10 (tab per schema, single collapsible tree) |
