---
title: Undo history
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Undo history

## Summary

Owns the ADR-011 snapshot service: a capped, session-local history of paired model + layout versions where undo and redo are pointer swaps, cleared when a sync succeeds. Exposes the undo/redo UI triggers (Edit menu and keyboard shortcuts) and the change-detection bridge that lets QML views refresh efficiently when a snapshot is restored. Every feature that makes the model or diagram undoable consumes this service; none of them re-implements history.

---

## Actors and scope

Actors
- User editing a model or diagram in the workspace

In scope
- A generic, capped snapshot history in the pure core: push, undo, redo, clear; redo branch discarded on a new push; oldest entry evicted at the cap
- Paired state: one history entry holds the model version and the layout version together; undo/redo always restores both atomically
- History-reset API for a successful sync (ADR-011 baseline rule), consumed by live-sync
- Undo/redo availability state (can-undo / can-redo) exposed to the UI for menu and shortcut enablement
- Change-detection bridge: version-stamped state so QML views update only what a restore actually changed
- UI triggers: Edit-menu undo/redo entries and Ctrl+Z / Ctrl+Shift+Z shortcuts
- The `im`-vs-`Clone` memory-strategy decision procedure delegated by ADR-011

Non-goals
- Persisting history to disk — history is session-local and dies with the window
- Undoing applied DDL — excluded by ADR-011; a sync is reverted only by another sync
- Delta or per-field undo granularity — entries are whole paired versions
- Text-cursor-level undo inside a focused text field — Qt's built-in editing undo owns that scope

---

## Acceptance criteria

- Given a sequence of committed changes, when the user undoes repeatedly, then each undo restores the exact previous paired model + layout state, and redo walks forward through the same states.
- Given the user has undone one or more steps, when a new change is committed, then the redo branch is discarded and redo becomes unavailable.
- Given the history holds the configured maximum of entries, when a new change is committed, then the oldest entry is evicted and undo depth never exceeds the cap.
- Given a successful sync, then the history is cleared, the synced state is the new baseline, and both undo and redo are unavailable (ADR-011).
- Given undo (or redo) is unavailable, then its menu entry and shortcut are disabled — triggering them does nothing.
- Given the workspace has focus outside an active text-editing control, when the user presses Ctrl+Z (Ctrl+Shift+Z), then workspace undo (redo) triggers; inside an active text field, the field's own editing undo applies instead.
- Given a restore of a large model, then only views bound to entities that differ between the two versions update; unchanged delegates are not re-instantiated.

---

## Functional requirements

### History stack
A capped stack of snapshots with a cursor: committing a change pushes a new entry (discarding any redo branch), undo/redo move the cursor, clear empties the stack. The cap is **100 entries** by default, defined as a single named constant.

**Exceptions**
- Push at the cap evicts the oldest entry silently.
- Undo at the bottom or redo at the top is a no-op; the UI never offers it (enablement state).

### Paired atomic restoration
Each entry pairs the model version with the layout version. A restore swaps both pointers in one operation; observers see one consistent workspace state, never a model from one entry with a layout from another.

**Exceptions**
- None — the pairing is structural (one entry, one value), not coordinated.

### Reset on successful sync
A dedicated reset operation clears the history and establishes the current state as baseline. Live-sync invokes it exactly on successful apply; failed or cancelled syncs never touch history (live-sync spec).

**Exceptions**
- None.

### UI triggers and enablement
Edit-menu entries (Undo, Redo) and shortcuts Ctrl+Z / Ctrl+Shift+Z, enabled from the can-undo / can-redo state, labeled from i18n catalog keys. Shortcut events inside an active text-editing control are left to the control.

**Exceptions**
- During a running sync, undo/redo are disabled (model locked; live-sync spec).

### Change-detection bridge
Restores must not rebuild the whole UI. The bridge exposes the workspace state with per-aggregate version stamps; on restore, QML-facing models diff stamps between the outgoing and incoming versions and emit changes only for aggregates that differ.

**Exceptions**
- A restore where everything differs (e.g., undo of a drift import) degrades to a full refresh — correct, just not incremental.

---

## Backing decisions and standards

- ADRs: ADR-011 — snapshot undo/redo with reset-on-sync (the decision this spec implements; capped depth, pairing, change detection and the `im`-vs-`Clone` procedure are the details it delegates here); ADR-003 — hexagonal architecture (the history is pure core; UI and sync reach it through ports); ADR-005 / ADR-002 — QML menu/shortcut surface via cxx-qt; ADR-009 — sync is the reset point.
- Sibling specs: specs/model-editing/ — each confirmed edit commits exactly one snapshot; specs/diagram-layout/ — moves and arrangement resets are snapshotted; specs/live-sync/ — reset on success, drift import as one snapshot; specs/project-save-load/ — dirty state derived from version pointers; specs/reverse-engineering/ — the workspace shell hosting the Edit menu; specs/i18n/ — menu labels from catalog keys.
- Standards: docs/standards/RUST.md; docs/standards/CXX-QT.md; docs/standards/QT-QML.md; docs/standards/TESTING.md; docs/standards/logging-errors.md.

---

## Open questions

- None — the memory-strategy choice (`im` vs `Clone`) is intentionally deferred to the measurement procedure in `plan.md`, per ADR-011.
