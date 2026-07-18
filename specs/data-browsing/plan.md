---
title: Read-only data browsing — Plan
audience: [engineering, AI agents]
---

# Plan: Read-only data browsing

## Technical approach

The core (`browse/` in `crates/core`) owns the pure parts: a query descriptor (target entity, sort spec, filter set, page cursor) and a query builder that renders it into a parameterized SELECT — identifiers quoted from model metadata, every user value a bound parameter, every query carrying `LIMIT`/`OFFSET` paging with a fixed default page size (100 rows) and an `ORDER BY` when sorted. Filter validation runs against model column types (equality for all, `ILIKE` contains for text, `IS [NOT] NULL`), and sortability is derived from the column type. Row counts use the planner estimate (`pg_class.reltuples`-based) rather than `COUNT(*)`, displayed as approximate.

The adapter executes descriptors through the session port on the ADR-006 runtime, each fetch inside a `READ ONLY` transaction, cancellable, with values arriving as display strings plus null markers (no domain typing of cell data — the grid shows text). The UI (ADR-005, per QT-QML.md's model/view mandate) is a `TableView` over a QAbstractItemModel exposed by a bridge QObject per open data view: page navigation, header sort cycling, per-column filter row, busy indicator, stale-page marking, cell full-value popup (read-only), and the disconnection/retry state. Data views open as workspace tabs alongside schema diagram tabs without disturbing them.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/core/` — new `browse/` bounded context: query descriptor, parameterized query builder (paging, sorting, filters), filter validation against column types, sortability rules, approximate-count strategy
- `crates/adapter-pg/` — descriptor execution through the session port: read-only transactions, bound parameters, cancellation, row-to-display-string conversion
- `crates/ui/` — data-view tab QML (`TableView` grid, header sort cycling, filter row, pager, busy/stale/disconnected states, full-value popup), QAbstractItemModel bridge QObject per view
- `crates/app/` — data-view lifecycle wiring (open/close cancels in-flight queries; session-state propagation)
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/model-files.md` (ADR-007) — untouched; data browsing persists nothing.
- Other contracts: connection-management session/DbGateway port (all fetches; read-only transaction mode); model metadata from the reverse-engineering spec (column names/types drive headers, sortability, filter validation); workspace shell (data views are tabs beside diagram tabs, shell not modified).

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None — the feature reads user data only and persists nothing.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` query builder | Unit tests: every rendered query carries a page bound; identifier quoting; values only as bound parameters; sort and filter rendering | Criteria 2, 3, 4, 5 (query side) |
| `core` filter validation | Unit tests: type-valid filters accepted, invalid rejected with field-level message; sortability per column type | Criteria 3, 4 |
| Adapter (containerized PG 14–17) | Integration: fetches run in READ ONLY transactions (write attempt fails); statement log shows no unbounded and no write queries; cancellation mid-fetch; permission-denied path; timeout path | Criteria 2, 5, 6, 8 |
| Adapter | Integration: approximate count behavior; large-table paging stays bounded | Criteria 2, 7 |
| `ui` bridge | View-model tests: page navigation, sort cycling resets paging, filter apply/clear, stale-page marking on fetch failure, disconnection/retry state, full-value popup | Criteria 1, 3, 4, 9, 10 |
| `ui` QML smoke | Open data view from tree and diagram; busy indicator during fetch; no editing affordance present; close cancels in-flight query | Criteria 1, 5, 7, 8 |
