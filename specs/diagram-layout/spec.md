---
title: Diagram rendering and layout
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Diagram rendering and layout

## Summary

Render the model as an interactive per-schema diagram with exclusively right-angle relationship lines, automatically placed to minimize crossings; the user's manual arrangement is persisted with the model and respected by later edits according to the layout-mode flag.

---

## Actors and scope

Actors
- User viewing and arranging schema diagrams

In scope
- Automatic node placement per schema diagram (initial and incremental)
- Orthogonal, obstacle-avoiding connector routing with live re-route during drag
- Canvas interaction: pan, zoom, table drag; progressive rendering for large schemas
- Layout-mode flag UX: *preserve my layout* (default) vs *accept automatic changes*
- Layout persistence with the model, restore on reopen, corrupt-data fallback
- Reset to automatic layout on demand; undo of moves and resets

Non-goals
- Entity editing semantics (FR-005 spec)
- Model import and merge (owned by the reverse-engineering spec)
- Workspace shell creation — tabs and entity tree (owned by the reverse-engineering spec; this spec fills the tab content)
- Defining the model-file shape (registered against `docs/reference/model-files.md`, not defined here)

---

## Acceptance criteria

- Given a loaded model, when a schema diagram renders, then all relationship lines are exclusively right-angle, avoid crossing through tables, and parallel segments are nudged apart — no overlapping runs.
- Given the PRD reference schemas, when auto-layout runs, then quality metrics (crossing count, bend count, total path length) stay within the regression harness thresholds (ADR-010).
- Given a 100+ table schema, when the user pans, zooms, or drags a table, then the canvas stays fluid (60 fps target, ADR-005) with lines re-routing live during the drag.
- Given a very large schema, when its diagram opens, then rendering is progressive, the UI never freezes, and pan/zoom work throughout.
- Given the user drags tables, then those positions become user-owned and connectors re-route around them immediately.
- Given the default *preserve my layout* mode, when the model gains new tables or relations, then user positions are untouched, new elements are placed intelligently, and lines re-route around the existing arrangement.
- Given *accept automatic changes* mode, when the model changes, then the engine may re-place nodes for optimal layout.
- (Cross-feature, verified once project-save-load lands) Given a saved model, then layout data (positions, layout mode, per schema) persists with the model per `docs/reference/model-files.md`; reopening restores the exact arrangement. The `LayoutStore` types and the reference-doc layout section are this feature's; the file round-trip is project-save-load's.
- Given the user triggers a full re-layout, then a fresh automatic layout replaces the current arrangement (confirmation required when it discards user-owned positions).
- Given missing or corrupt layout data on load, then the app falls back to automatic layout with a warning — never a crash.
- Given a table move or a reset, when the user undoes, then the previous arrangement is restored (ADR-011 snapshots).

---

## Functional requirements

### Placement engine
Sugiyama-style layered placement (ADR-010) over the FK graph computes initial positions per schema diagram; disconnected components are packed without overlap. In *preserve* mode, only new elements get computed positions, placed near their related tables.

**Exceptions**
- A schema with zero tables renders an empty diagram, not an error.

### Orthogonal routing engine
Obstacle-avoiding right-angle routing (visibility/grid graph + A* + nudging) with parallel-segment separation; recomputes locally around a change, live during drags.

**Exceptions**
- An unroutable connector (fully enclosed target) falls back to the shortest orthogonal path with overlap allowed, flagged in metrics.

### Canvas interaction
Scene-graph canvas (ADR-005) with fluid pan/zoom and table drag; progressive rendering for large schemas; the UI thread never blocks on layout computation (engine runs off-thread, results applied when ready).

**Exceptions**
- Layout computation still running when the user interacts: the current arrangement stays interactive; results apply when ready.

### Layout-mode flag
User-facing toggle between *preserve my layout* (default) and *accept automatic changes*; one flag per model, stored with the model.

**Exceptions**
- Switching modes never moves nodes by itself; the policy applies from the next model change.

### Layout persistence
Positions, user-owned markers, and the mode flag persist with the model per `docs/reference/model-files.md` (registered, not defined here); reopening restores the exact arrangement.

**Exceptions**
- Missing or corrupt layout data: automatic layout with a warning — never a crash.

### Reset to automatic
On-demand full re-layout; asks confirmation when discarding user-owned positions; the result is undoable.

**Exceptions**
- Reset cancelled at the confirmation prompt: no change to the arrangement.

### Undo integration
Table moves and resets are captured as ADR-011 snapshots; undo restores the previous arrangement.

**Exceptions**
- Undo history reset on live sync (ADR-011): arrangements before the sync point are no longer undoable.

---

## Backing decisions and standards

- ADRs: ADR-010 — in-house layout and orthogonal-routing engine (central authority: algorithms, dual-mode policy, quality-metric regression harness); ADR-005 — Qt Quick/QML scene-graph canvas, 60 fps target; ADR-003 — tactical DDD + hexagonal architecture (engines in the pure Rust core; layout output is plain data); ADR-007 — model file format (layout data persists with the model); ADR-011 — snapshot undo.
- Sibling specs: specs/reverse-engineering/ — supplies the model and the workspace shell (tabs, entity tree); this spec fills the tab content. `docs/reference/model-files.md` (authored by reverse-engineering task 1) — layout-data shape registered there.
- Standards: docs/standards/logging-errors.md (honored once authored by connection-management task 2).

---

## Open questions

- None — metric thresholds are calibrated in the plan's regression harness, not fixed in this spec.
