---
title: Model editing
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Model editing

## Summary

The user creates, modifies, and deletes every PostgreSQL entity type in the loaded model — tables, columns, constraints, indexes, views, materialized views, functions, procedures, triggers, sequences, enums, domains, composites, extensions, partitions, and RLS policies — through structured dialogs and panels, never by writing SQL. Edits mutate only the in-memory model; the diagram and entity tree reflect each change immediately, and every edit is undoable.

---

## Actors and scope

Actors
- User (DBA / backend developer) working on a loaded model (imported or built from scratch)

In scope
- Create, edit, delete for the full entity-type coverage of FR-002 (round-trip parity: whatever import produces, editing can produce/change)
- Creating new schemas in the model (greenfield modeling; each new schema gets its tab per the workspace shell)
- Entry points: entity tree and diagram (context menus / double-click), opening structured editors
- Validation before the model accepts a change: duplicate names, invalid identifiers, contradictory constraints — specific messages, invalid states never enter the model
- Model-internal referential integrity on delete (dropping a referenced entity prompts with the impact)
- Undo/redo of every model edit (ADR-011 snapshots)
- Immediate propagation: diagram (via FR-003 incremental placement) and entity tree update on each edit

Non-goals
- DDL generation (FR-006), sync/drift (FR-007) — edits never touch a database
- Diagram rendering/layout mechanics (owned by the diagram-layout spec) and workspace shell (owned by the reverse-engineering spec)
- Project save/load mechanics (owned by specs/project-save-load/)
- Data editing, SQL editor (PRD out of scope)

---

## Acceptance criteria

- Given a loaded model, when the user creates an entity from the entity tree or diagram, then a structured editor opens, and on confirm the entity exists in the model, tree, and diagram immediately.
- Given an entity selected in the tree or diagram, when the user opens it for editing, then all its properties are presented in a structured editor, and confirmed changes reflect in the model, tree, and diagram immediately.
- Given the FR-002 coverage list, then every entity type can be created, edited, and deleted through structured editors — round-trip parity with import (no entity type is import-only).
- Given an invalid definition (duplicate name, invalid identifier, contradictory constraints), when the user confirms the editor, then the model rejects it with a specific message, the editor stays open with the input preserved, and the model is unchanged.
- Given an entity referenced by others (FKs, views, triggers, partitions), when the user deletes it, then the impact list of dependents is shown; confirming removes the entity and cascades consistently within the model; cancelling changes nothing.
- Given any model edit, when the user undoes (redoes), then the exact previous (next) model state is restored, including the diagram — ADR-011 snapshots.
- Given the user creates a schema, then it appears as a new diagram tab and a new collapsible section in the entity tree.
- Given a new table created from a diagram, then it is placed per the active layout mode (FR-003: *preserve* places it intelligently without moving user-owned positions).
- Given any editing session, then no SQL DDL is written by the user and no database is contacted — edits are model-only. Bodies of views, materialized views, functions, procedures, and trigger functions are inherently SQL/PL text and are entered as body text inside the structured editor — "no SQL" means no DDL statements, not no SQL anywhere.
- Given an edited model, then it remains a valid, saveable ADR-007 model at every point — invalid intermediate states never enter the model.
- (Product-level, verified once FR-006/FR-007 exist) Given any edit, then edit → generated DDL → scratch database → re-import matches the model (PRD round-trip criterion).

---

## Functional requirements

### Entity creation
New entities are created from the entity tree (context menu on a schema or entity category) or from the diagram canvas; the structured editor opens pre-filled with sensible defaults, and confirming inserts the entity into the model.

**Exceptions**
- Creating a table-scoped entity (column, constraint, index, trigger, policy, partition) requires the parent table context.
- In a model with no schema, the user is prompted to create a schema first.

### Structured editors
Each entity type has a structured editor exposing all its properties (per the FR-002 coverage list). Bodies of views, materialized views, functions, procedures, and trigger functions are entered as SQL/PL text in a dedicated body field within the editor; everything else is structured fields — the user never writes DDL.

**Exceptions**
- If the entity being edited disappears from the model while its editor is open (e.g., undo), the editor closes with a notice, discarding unconfirmed input.

### Validation
Runs on editor confirm, before the model accepts the change: name uniqueness within the correct namespace, PostgreSQL identifier validity (with quoting support), and contradictory definitions (e.g., a column both serial and generated; an FK to a missing column). Each failure produces a specific, field-level message.

**Exceptions**
- Reserved words used as identifiers are accepted via quoting and flagged as a non-blocking warning.

### External references
Whether a reference is external follows the model: confirming a create or a rename that makes the target of an external reference resolve (a schema, table, partition, view, materialized view, sequence or function created or renamed onto the referenced name, or a column added or renamed for a sequence's `ownedBy` target) reclassifies that reference as internal in the same commit, so the model never holds an external reference whose target it contains. The reclassification is part of the confirmed edit's one snapshot and is undone with it.

**Exceptions**
- A reference the confirmed editor itself carries is kept as typed; the reclassification applies to references held by other entities.
- A foreign key whose referenced columns are not all on the table it would now resolve to is rejected as invalid, with a diagnostic that carries the table and the missing column, and the model is unchanged. The diagnostic names no field of the editor, because the foreign key lies outside the drafted entity.

### Deletion with impact analysis
Deleting an entity shows its model-internal dependents (FKs, views, triggers, partitions, defaults using sequences, …); confirming removes the entity and cascades consistently so the model never holds dangling references.

**Exceptions**
- References from objects outside the model (recorded as external by FR-002) are listed as informational only — the deletion proceeds.

### Undo/redo
Every confirmed edit is exactly one ADR-011 snapshot; undo/redo walks the history restoring full model + diagram state.

**Exceptions**
- History resets on successful live sync (ADR-011).
- Unconfirmed editor input is not in history — cancelling an editor is not an undo step.

### Immediate propagation
On confirm, the model, entity tree, diagram (via FR-003 incremental placement/routing), and tab set update at once; there is no "apply/refresh" step.

**Exceptions**
- While an import/merge is running, editing is locked with a visible reason.

### Schema management
Schemas are created, renamed, and deleted like other entities; each schema's tab and tree section follow its lifecycle.

**Exceptions**
- Deleting a schema follows deletion-with-impact-analysis (its whole content is the impact list).
- A model with zero schemas is valid (empty workspace state).

---

## Backing decisions and standards

- ADRs: ADR-011 — snapshot undo/redo with reset-on-sync (central authority for undo); ADR-003 — tactical DDD + hexagonal architecture (edit operations and validation are pure functions in the domain core; UI is a driving adapter); ADR-005 — Qt Quick/QML (structured editors as QML dialogs/panels); ADR-002 — Qt via cxx-qt; ADR-007 — model file format (the model stays valid and saveable after every edit); ADR-009 — in-house diff/DDL engine (related, not owner: validation semantics stay consistent with the engine so edits round-trip).
- Sibling specs: specs/reverse-engineering/ — entity coverage list, workspace shell, external-reference notion; specs/diagram-layout/ — incremental placement/routing that propagation relies on.
- Standards: docs/standards/RUST.md; docs/standards/CXX-QT.md (QObject/threading rules for editors); docs/standards/QT-QML.md (QML is view-only — validation never in QML); docs/standards/logging-errors.md.

---

## Open questions

- None — per-entity editor field inventories are enumerated in the plan, not the spec.
