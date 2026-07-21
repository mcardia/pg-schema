---
title: Undo history — Plan
audience: [engineering, AI agents]
---

# Plan: Undo history

## Technical approach

The core owns a generic `History<T>` — a capped vector of snapshots plus a cursor — with push/undo/redo/clear and can-undo/can-redo queries, written and tested before any consumer exists (this feature executes before the model types do). The workspace instantiates it with a paired state value (model version + layout version) once reverse engineering introduces those types; because the container is generic, that instantiation is a type argument, not new history code. Push discards the redo branch, evicts at the cap (a named constant, default 100), and stores values, not deltas — ADR-011's pointer-swap semantics fall out of the data structure.

Memory strategy follows ADR-011's delegated decision procedure: implement over plain `Clone` first (KISS); a benchmark task clones a synthetic workspace state sized like the PRD's ~200-table reference model and records time and resident-size figures. If p95 clone time exceeds 5 ms or history at full depth exceeds 200 MB, switch the paired state's collections to the `im` crate (structural sharing) — the swap is internal to the state type; `History<T>` is unaffected. The benchmark is re-run against the real model when the reverse-engineering performance task lands, and the thresholds re-checked.

Change detection for QML rides version stamps: every aggregate (table, view, function, layout node, …) carries a monotonically increasing stamp bumped by the edit that produced it. `core`'s `WorkspaceState::changed_since` compares the outgoing and incoming versions and returns the set of aggregate ids whose stamps differ; on restore, the cxx-qt view-models call it and emit row/property changes only for those ids — unchanged delegates are untouched. The UI surface is small: Edit-menu Undo/Redo entries and Ctrl+Z / Ctrl+Shift+Z registered in the workspace shell (reverse-engineering spec), enabled from bridge properties bound to can-undo/can-redo, labels from i18n keys; shortcut handling defers to any focused text-editing control.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `crates/core/` — `history/` module: generic capped `History<T>`, cursor semantics, reset API, can-undo/can-redo
- `crates/core/` — benchmark harness for the clone-vs-`im` measurement (synthetic workspace-sized state)
- `crates/ui/` — bridge properties (can-undo/can-redo), undo/redo invokables, stamp-diff emission for view-models (consuming `core`'s `WorkspaceState::changed_since`); Edit-menu entries and shortcuts land with the workspace shell and bind to them
- `crates/app/` — wiring the history into the workspace composition
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): none — history is never serialized (session-local by spec); project files are untouched.
- Other contracts: consumers integrate, never re-implement — model-editing commits one snapshot per confirmed edit; diagram-layout snapshots moves and arrangement resets; live-sync calls reset on successful apply only; project-save-load derives dirty state from the version pointers. The depth cap and the stamp convention are defined here and cited by consumers.

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database or file. History is in-memory only.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` `History<T>` | Unit (TDD, pure, over a small test type) | Push/undo/redo/clear, redo-branch discard, cap eviction, bottom/top no-ops, can-undo/can-redo — criteria 1, 2, 3 |
| `core` paired state | Unit: restore yields one consistent pair | Atomic pairing — criterion 1 |
| `core` reset API | Unit: clear-on-success semantics, baseline establishment | Criterion 4 |
| Memory benchmark | Criterion-style measurement on the synthetic ~200-table state; figures recorded against the 5 ms / 200 MB thresholds | ADR-011 delegated decision |
| `ui` bridge | Bridge unit tests: enablement properties track history state; stamp-diff emission fires change signals only for the aggregate ids `core`'s `changed_since` reports | Criteria 5, 7 |
| `ui` shortcuts | QML test: Ctrl+Z routing — workspace vs focused text field; disabled entries inert | Criteria 5, 6 |
