# Model editing — behavior diagrams

## Overview

This document visualizes the behavior and relationships of the **Model editing** feature: the user creates, edits, and deletes every PostgreSQL entity type in the loaded model through structured editors, never by writing DDL. All editing semantics are pure functions in the `Domain Core` (validate, apply, impact-analyze, snapshot); the `UI` contributes no logic and only drives editors and reflects model-change notifications. The diagrams cover the end-to-end commit flow, the validation-and-apply pipeline, deletion with impact analysis, editor and snapshot lifecycles, the editing domain contracts, and the creation entry-point preconditions. Participant and entity names reuse the platform C4 naming registry verbatim.

---

## Identified elements

### External flows
- User opens a structured editor from the entity tree or the diagram canvas and confirms an edit.
- User deletes an entity and is shown the model-internal dependents before confirming.
- User undoes or redoes a confirmed edit, restoring model and diagram state.
- User creates a schema, gaining a new diagram tab and a new tree section.

### Internal processes
- Edit-operation catalog: typed create/update/delete payload per entity type (including schema lifecycle).
- Validation engine: namespace-aware name uniqueness, PostgreSQL identifier validity with quoting, contradictory-definition checks, field-level diagnostics.
- Impact analyzer and cascade: walks the model cross-reference graph to list dependents and remove them consistently.
- Snapshot commit: one confirmed edit equals one ADR-011 snapshot; undo/redo walks history; reset on live sync.
- Immediate propagation: model-change notification refreshes tree, tab set, and diagram view-models; new and changed nodes flow through the FR-003 incremental placement/routing contract.

### Behavior variations
- Reserved words used as identifiers are accepted via quoting and flagged as a non-blocking warning.
- References from objects outside the model are listed as informational only; deletion proceeds.
- A create or rename that makes the target of an external reference resolve reclassifies that reference as internal in the same commit.
- A create, update or delete whose candidate the project reader's identity and reference rules would refuse is rejected, unless the current model already fails them.
- If an entity disappears from the model while its editor is open, the editor closes with a notice and discards unconfirmed input.
- While an import/merge job is running, edit commands are disabled with a visible reason.

### Public contracts
- Edit operation: validate, then apply to a candidate model, then commit.
- Validation diagnostics: field-level messages surfaced back to the editor.
- ADR-011 snapshot service: commit, undo, redo, reset-on-sync.
- FR-003 incremental placement/routing for new and changed diagram nodes.

---

## Diagrams

### 1. Edit commit flow

End-to-end path of a create or edit action. The user opens a structured editor, which loads entity defaults or current properties from the `Domain Core`. On confirm, the core validates the definition and, only if it passes, applies it to a candidate, reclassifies every external reference whose target the edit made resolve, checks the candidate against the project reader's identity and reference rules, commits a snapshot and emits a model-change notification. The `UI` then refreshes tree and tabs and requests placement of changed nodes before closing the editor. A failed validation returns field diagnostics and leaves the editor open with input preserved.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant Core as Domain Core
    User->>UI: Open structured editor
    UI->>Core: Load entity properties
    Core-->>UI: Prefilled defaults
    User->>UI: Confirm edit
    UI->>Core: Apply edit operation
    Core->>Core: Validate definition
    alt Validation passes
        Core->>Core: Reclassify resolved external references
        Core->>Core: Check the candidate against the reader's rules
        Core->>Core: Commit snapshot
        Core-->>UI: Model changed
        UI->>UI: Refresh tree tabs
        UI->>Core: Place changed nodes
        Core-->>UI: Updated diagram
        UI-->>User: Editor closes
    else Validation fails
        Core-->>UI: Field diagnostics
        UI-->>User: Show messages
    end
```

Notes: The reclassification resolves each external reference through the project reader's own per-site lookup and keeps the references the confirmed draft itself carries as typed. The candidate check applies to every create, update and delete and is off while the current model already fails the reader's rules. Validation and apply are fast synchronous pure calls on the Qt thread — no background jobs for editing itself. Placement of changed nodes honors the active layout mode via the FR-003 contract; the *preserve* mode does not move user-owned positions.

### 2. Confirm validation and apply pipeline

The non-obvious ordering of checks that gate whether an operation ever touches the model. On confirm, the engine checks name uniqueness within the correct namespace, PostgreSQL identifier validity, and definition consistency. Any hard failure rejects the operation with a specific field-level message while the model stays unchanged and the editor stays open. A reserved-word identifier is not a failure: it is accepted via quoting and produces a non-blocking warning before the flow continues.

```mermaid
flowchart TD
    A[Confirm editor] --> B{Name unique?}
    B -- No --> R[Reject field message]
    B -- Yes --> C{Identifier valid?}
    C -- No --> R
    C -- Reserved word --> W[Warn non-blocking]
    C -- Yes --> D{Definition consistent?}
    W --> D
    D -- No --> R
    D -- Yes --> E[Apply to candidate]
    E --> X[Reclassify external references that now resolve]
    X --> Y{Flipped foreign key columns present?}
    Y -- No --> R
    Y -- Yes --> Z{Reader's pass 2 accepts the candidate?}
    Z -- No --> R
    Z -- Yes --> F[Commit snapshot]
    F --> G[Propagate changes]
    R --> H[Editor stays open]
    H --> I[Model unchanged]
```

Notes: Contradictory definitions include a column both serial and generated, or a foreign key to a missing column. After the candidate is built, an external reference whose target the edit made resolve is rebuilt as internal in the same commit; a foreign key that would then resolve to a table lacking one of its referenced columns is rejected with a message that names no field of the editor, because the foreign key lies outside the drafted entity. After that, the project reader's identity and reference rules run over the candidate: a reference to an absent target, a duplicate id or an external flag on a present target is rejected, at the field of the drafted entity the failure lies in when there is one and with no field otherwise. Validation runs entirely in the `Domain Core`; QML never validates. A committed operation becomes exactly one ADR-011 snapshot.

### 3. Deletion with impact analysis

Deleting an entity is mediated by the impact analyzer so the model never holds dangling references. The `Domain Core` walks the cross-reference graph and returns the list of model-internal dependents, which the `UI` presents in an impact dialog. Confirming removes the entity and cascades over its dependents in a single snapshot; cancelling changes nothing. External references are shown for information only and never block the deletion.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant Core as Domain Core
    User->>UI: Request delete
    UI->>Core: Analyze impact
    Core->>Core: Walk reference graph
    Core-->>UI: Dependents list
    UI-->>User: Show impact dialog
    alt User confirms
        User->>UI: Confirm delete
        UI->>Core: Delete and cascade
        Core->>Core: Remove dependents
        Core->>Core: Commit snapshot
        Core-->>UI: Model changed
        UI-->>User: Tree diagram updated
    else User cancels
        User->>UI: Cancel
        UI-->>User: Nothing changes
    end
```

Notes: Dependents include foreign keys, views, triggers, partitions, and defaults using sequences. Column deletion includes local constraints, indexes, triggers, and RLS policies that name that column, a sibling column whose default or generated expression names it, and incoming foreign keys that name it; the same impact set drives their removal. Deleting a schema follows the same path, with its entire content as the impact list; an extension installed in that schema is not a dependent, so the same commit detaches it to an external install schema and the model keeps it. External-object references are listed as informational and do not stop the cascade.

### 4. Edit-session lifecycle

States a structured editor moves through, including the exception paths. From closed, opening loads the entity into editable properties. Confirm moves to validating; an invalid result returns to editing with input preserved, while a valid result commits and then closes. Cancelling closes without a history step. If the entity is removed from the model while the editor is open, the editor closes with a notice and discards unconfirmed input; during an import or merge, editing is locked with a visible reason.

```mermaid
stateDiagram-v2
    [*] --> Closed
    Closed --> Editing: Open editor
    Editing --> Validating: Confirm
    Validating --> Editing: Invalid input preserved
    Validating --> Committed: Valid
    Committed --> Closed: Editor closes
    Editing --> Closed: Cancel
    Editing --> Closed: Entity removed
    Closed --> Locked: Import running
    Locked --> Closed: Import finished
```

Notes: Cancelling an editor is not an undo step — unconfirmed input never enters history. The entity-removed transition carries a user-facing notice. The locked state disables edit commands while the reason stays visible.

### 5. Undo/redo snapshot history

How ADR-011 snapshots form the undo/redo timeline. Each confirmed edit appends exactly one snapshot, advancing the current position. Undo restores the previous snapshot and redo restores the next, walking the same linear history to reconstruct full model plus diagram state. A successful live sync resets the history to a fresh baseline, discarding prior snapshots.

```mermaid
flowchart LR
    S0[Baseline] --> S1[Snapshot one]
    S1 --> S2[Snapshot two]
    S2 --> S3[Snapshot three]
    S3 -. Undo .-> S2
    S2 -. Redo .-> S3
    S3 == Live sync ==> RS[History reset]
```

Notes: Undo and redo restore the exact previous or next model state, including the diagram. Reset-on-sync is the single authority defined by ADR-011; editing itself never contacts a database.

### 6. Editing domain contracts

Relationships among the pure-core types of the `editing` bounded context. A typed edit operation (create, update, or delete per entity type) is checked by the validation engine, which emits field-level diagnostics. Delete operations consult the impact analyzer to enumerate dependents and produce a cascaded model. The snapshot service commits accepted results and serves undo and redo, keeping every committed state a valid, saveable model.

```mermaid
classDiagram
    class Model {
        +schemas
        +apply(op) Result
    }
    class EditOperation {
        <<interface>>
        +entity_type
    }
    class CreateOp
    class UpdateOp
    class DeleteOp
    class ValidationEngine {
        +validate(op, model) Diagnostics
    }
    class Diagnostic {
        +field
        +message
        +severity
    }
    class ImpactAnalyzer {
        +dependents(entity) List
        +cascade(entity) Model
    }
    class SnapshotService {
        +commit(model)
        +undo() Model
        +redo() Model
    }
    EditOperation <|-- CreateOp
    EditOperation <|-- UpdateOp
    EditOperation <|-- DeleteOp
    ValidationEngine ..> EditOperation
    ValidationEngine ..> Diagnostic
    ImpactAnalyzer ..> Model
    SnapshotService ..> Model
    Model ..> ValidationEngine
    DeleteOp ..> ImpactAnalyzer
```

Notes: All these types live in `crates/core` under the `editing` context (ADR-003). Severity carries the reserved-word warning as non-blocking. The catalog covers every entity type of the FR-002 coverage list, including schema lifecycle, for round-trip parity with import.

### 7. Creation entry points and preconditions

The routing and preconditions before a structured editor opens for a new entity. Creation starts from either the entity tree or the diagram canvas and requires at least one schema; a model with none prompts schema creation first. Table-scoped entities require a parent-table context before the editor opens. After confirm inserts the entity, an entity created from the diagram is placed per the active layout mode, and the tree and tab set update immediately.

```mermaid
flowchart TD
    A[User creates entity] --> B{Entry point}
    B -- Entity tree --> C{Model has schema?}
    B -- Diagram canvas --> C
    C -- No --> D[Prompt create schema]
    D --> C
    C -- Yes --> E{Table-scoped entity?}
    E -- Yes --> F{Parent table set?}
    F -- No --> G[Require parent table]
    F -- Yes --> H[Open editor]
    E -- No --> H
    H --> I[Confirm inserts entity]
    I --> J{Created from diagram?}
    J -- Yes --> K[Place per layout]
    J -- No --> L[Tree tab updated]
    K --> L
```

Notes: Table-scoped entities are columns, constraints, indexes, triggers, policies, and partitions. Creating a schema yields a new diagram tab and a new collapsible tree section. Placement follows the FR-003 incremental placement contract under the active layout mode.
