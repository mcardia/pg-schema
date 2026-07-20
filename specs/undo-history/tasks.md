---
title: Undo history — Tasks
audience: [engineering, AI agents]
---

# Tasks: Undo history

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. `core`: generic capped `History<T>` — push, undo, redo, cursor semantics, redo-branch discard on push, cap eviction (named constant, 100), bottom/top no-ops — unit tests over a small test type.
- [x] 2. `core`: can-undo / can-redo queries and the reset-to-baseline API (clear + current state becomes baseline) — unit tests.
- [ ] 3. `core`: paired-state convention — a workspace-state value type placeholder pairing model and layout versions with per-aggregate version stamps; atomic-restore tests. (Re-instantiated with the real types by reverse-engineering integration.)
- [ ] 4. `core`: clone-vs-`im` benchmark on a synthetic ~200-table-sized state; record figures against the plan's 5 ms / 200 MB thresholds and apply the outcome to the state type. Re-run rides the reverse-engineering performance task.
- [ ] 5. `ui`: bridge — can-undo/can-redo properties, undo/redo invokables, stamp-diff change emission on restore — bridge unit tests.
- [ ] 6. `ui`: Edit-menu Undo/Redo component and Ctrl+Z / Ctrl+Shift+Z shortcut handling — enablement binding, i18n catalog labels, focused-text-field deferral — QML tests. (Self-contained component; mounted by the workspace shell when reverse-engineering lands.)
- [ ] 7. `app`: wiring into the workspace composition + `README.md` feature summary update.
