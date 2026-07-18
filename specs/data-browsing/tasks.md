---
title: Read-only data browsing — Tasks
audience: [engineering, AI agents]
---

# Tasks: Read-only data browsing

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [ ] 1. Core `browse/`: query descriptor types (target, sort spec, filter set, page cursor) + fixed page-size default
- [ ] 2. Core: parameterized query builder — paging bound on every query, identifier quoting from model metadata, values as bound parameters
- [ ] 3. Core: sorting rendering + sortability rules per column type
- [ ] 4. Core: filter rendering (equality, text contains, null checks, AND combination) + type validation with field-level messages
- [ ] 5. Core: approximate-count strategy (planner estimate, no COUNT(*))
- [ ] 6. Adapter: descriptor execution — READ ONLY transactions, cancellation, row-to-display-string conversion with null markers
- [ ] 7. Adapter integration tests (containerized PG 14–17): no unbounded/write statements, permission-denied, timeout, cancellation, large-table paging
- [ ] 8. App: data-view lifecycle — open/close wiring, in-flight query cancellation on close, session-state propagation (disconnect/retry)
- [ ] 9. UI: QAbstractItemModel bridge QObject per data view — pages, sort state, filter state, busy/stale/disconnected states
- [ ] 10. UI: data-view tab QML — TableView grid, header sort cycling, filter row, pager, busy indicator, full-value read-only popup
- [ ] 11. UI: entry points from diagram and entity tree (enabled only with a live session; drift-missing-entity error path)
- [ ] 12. QML smoke tests (no editing affordance; close cancels fetch) + README feature-summary update
