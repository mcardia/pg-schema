---
title: Read-only data browsing
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Read-only data browsing

## Summary

The user opens a table's data from the diagram or entity tree and browses it in a read-only paged grid with per-column sorting and simple filtering; rows are never editable and no full-table load ever happens.

---

## Actors and scope

Actors
- User (DBA / backend developer) with a loaded model and a live connection session

In scope
- Opening a data view for a table (or view/materialized view) from the diagram or entity tree
- Paged fetching — every query carries a page bound; no full-table loads regardless of table size
- Per-column sorting (ascending/descending, server-side)
- Simple per-column filtering (equals / contains / null checks — grid details are a PRD hypothesis)
- Read-only enforcement: fetches run in read-only transactions; the grid offers no editing affordance
- Responsive fetching: queries run on the background runtime, cancellable, with a busy indicator

Non-goals
- Editing, inserting, or deleting rows (PRD: browsing is read-only)
- SQL editor or free-form query input (PRD out of scope)
- Data export (CSV or otherwise) — not in the PRD
- Browsing without a live session (no offline data cache)
- Query-plan inspection or any DBA tooling beyond browsing

---

## Acceptance criteria

- Given a table in the diagram or entity tree and a live session, when the user opens its data view, then the first page of rows loads and displays in a grid with column headers from the model.
- Given a loaded data view, when the user pages forward or backward, then each page is fetched with an explicit page bound — verifiable in the statement log: no query without a row limit is ever issued.
- Given a column header, when the user sorts by it (ascending or descending), then ordering is applied server-side and paging restarts from the first page.
- Given a simple filter on one or more columns, when applied, then only matching rows are fetched (server-side), and clearing the filter restores the unfiltered view.
- Given any data view, then no UI affordance edits data and every fetch runs in a read-only transaction — no write statement ever appears in the statement log.
- Given a user without SELECT privilege on the table, when the data view opens, then a clear permission message is shown — never a partial or garbled grid.
- Given a very large table, then browsing behaves identically — paged fetches only, the UI stays responsive, and a busy indicator shows during fetches.
- Given a fetch in progress, when the user cancels or closes the view, then the query is cancelled cleanly (ADR-006) and the UI returns to a consistent state.
- Given the connection drops while a view is open, then the view reports the disconnection clearly and offers retry once a session is back — never stale data presented as live.
- Given a cell value too large to display, then the grid truncates it visually with a way to view the full value read-only.

---

## Functional requirements

### Data view entry
Every table, view, and materialized view in the diagram or entity tree offers "browse data" when a live session exists; the view opens as a tab or panel within the workspace without disturbing the diagram.

**Exceptions**
- No live session: the action is disabled with the reason shown.
- The entity no longer exists database-side (drift): a clear error, with a hint to run drift detection.

### Paged fetching
Rows are fetched page by page with an explicit bound; page size is a fixed sensible default. Total-count display is approximate (estimate) to avoid full scans; the exact shape of pagination queries is a plan detail.

**Exceptions**
- A page fetch failing mid-browse keeps previously displayed rows visible, marked stale, with the error shown.

### Sorting
Clicking a column header cycles unsorted → ascending → descending; sorting is server-side and resets to the first page.

**Exceptions**
- Sorting on unsortable column types (per PostgreSQL) is disabled with a tooltip reason.

### Filtering
Per-column simple filters (equality, contains for text, null/not-null) combine with AND semantics; values are always bound parameters — never interpolated into SQL.

**Exceptions**
- A filter value invalid for the column type produces a field-level message; the query is not issued.

### Read-only enforcement
All fetches run through the session port inside read-only transactions; the grid exposes no editing affordance anywhere.

**Exceptions**
- None — the rule is absolute (PRD).

### Responsive fetching
Queries run on the background runtime with a busy indicator; fetches are cancellable; closing the view cancels any in-flight query.

**Exceptions**
- Query timeout produces a clear message with retry, never a frozen grid.

---

## Backing decisions and standards

- ADRs: ADR-006 — tokio-postgres background runtime (read-only transactions, bound parameters, cancellation); ADR-003 — hexagonal architecture (fetching through the session port; grid state as plain data); ADR-005 / ADR-002 — QML grid via cxx-qt (model/view with a QAbstractItemModel bridge); ADR-008 — introspection vocabulary for column metadata (types drive sortability and filter validation).
- Sibling specs: specs/connection-management/ — live session port; specs/reverse-engineering/ — model metadata (columns, types) driving the grid; specs/model-editing/ — none of its editors apply here (data is not model).
- Standards: docs/standards/RUST.md; docs/standards/CXX-QT.md; docs/standards/QT-QML.md (model/view for large data mandated there); docs/standards/logging-errors.md (honored once authored).

---

## Open questions

- None — grid details (page size, filter operator set, count estimation) follow the PRD hypothesis and are fixed in the plan; revisit only if operator feedback during implementation demands it.
