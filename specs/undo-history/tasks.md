---
title: Undo history — Tasks
audience: [engineering, AI agents]
---

# Tasks: Undo history

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. `core`: generic capped `History<T>` — push, undo, redo, cursor semantics, redo-branch discard on push, cap eviction (named constant, 100), bottom/top no-ops — unit tests over a small test type.
- [x] 2. `core`: can-undo / can-redo queries and the reset-to-baseline API (clear + current state becomes baseline) — unit tests.
- [x] 3. `core`: paired-state convention — a workspace-state value type placeholder pairing model and layout versions with per-aggregate version stamps; atomic-restore tests. (Re-instantiated with the real types by reverse-engineering integration.)
- [x] 4. `core`: clone-vs-`im` benchmark on a synthetic ~200-table-sized state; record figures against the plan's 5 ms / 200 MB thresholds and apply the outcome to the state type. Re-run rides the reverse-engineering performance task.
- [x] 5. `ui`: bridge — can-undo/can-redo properties, undo/redo invokables, stamp-diff change emission on restore — bridge unit tests.
- [x] 6. `ui`: Edit-menu Undo/Redo component and Ctrl+Z / Ctrl+Shift+Z shortcut handling — enablement binding, i18n catalog labels, focused-text-field deferral — QML tests. (Self-contained component; mounted by the workspace shell when reverse-engineering lands.)
- [x] 7. `app`: wiring into the workspace composition + `README.md` feature summary update. (The workspace-composition half landed already, under `specs/reverse-engineering/tasks.md` task 20 — `UndoHistoryBridge` constructed and exposed in `crates/app/src/bootstrap.rs`, Edit-menu component mounted by the workspace shell — and diagram-layout's own tasks wired the real snapshot commits for table moves/resets. This task's own remaining scope, closed here, is solely the `README.md` update.)
