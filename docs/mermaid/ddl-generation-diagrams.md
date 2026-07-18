# DDL generation — behavior diagrams

Mermaid behavior and relationship diagrams for the forward-engineering (DDL generation) feature. They visualize the two generation flows, the single ADR-009 two-stage engine, dependency-safe ordering, the run lifecycle, and the change-set contract. Participant and entity names follow the C4 platform naming registry.

---

## Overview

DDL generation turns a loaded model into executable, dependency-safe PostgreSQL 14+ scripts. One in-house engine (ADR-009) serves every scope through the same two pure stages: a pairwise **diff** producing a typed change set, and an **emission** stage that topologically orders the change set and renders DDL text plus a structured warning list. Full generation is `diff(empty, model)`; a diff script is `diff(introspected, model)`; a selection filters the change set. Generation is read-only and runs off the UI thread; the diff flow additionally drives the reverse-engineering introspection pipeline with progress and cancellation.

---

## Identified Elements

### External flows
- Full-model, per-schema, and selection-based generation invoked from menu, schema tab/tree, or a tree/diagram selection.
- Diff-script generation comparing the model against a connected database, introspected read-only via the reverse-engineering pipeline.
- Script presentation: read-only viewer with copy-to-clipboard and save-to-file (warning-comment header on save).

### Internal processes
- Stage 1 diff: pairwise model comparison, identity and rename-vs-drop+add handling, change-set production.
- Selection filtering and "assumed to exist" prerequisite notices.
- Stage 2 emission: topological ordering over the cross-reference graph with cycle-breaking, DDL rendering per entity type, warning collection.
- Background orchestration: introspection with progress and cancellation, then a call into the pure engine.

### Behavior variations
- Full vs. selection vs. diff scope, all reduced to diff operations over two models.
- Cycle-breaking by deferring the closing statement; unresolvable ordering aborts with a diagnostic.
- Non-expressible states, ambiguous identity, and unmet prerequisites become warnings rather than silent drops.

### Public contracts
- The typed change set produced by the diff stage, consumed later by FR-007 (apply/sync).
- The generation result: script text plus structured warnings.

---

## Diagrams

### 1. Full-model and selection generation flow

This sequence shows the CREATE-only path from user action to a presented script. The generation service on the App runs the engine off the UI thread so the interface stays responsive. The Domain Core computes `diff(empty, model)`, optionally filters to a selection, then emits ordered DDL and warnings. No database is contacted in this flow. An empty model or empty selection short-circuits to a message instead of an empty script.

```mermaid
sequenceDiagram
    actor User
    participant UI as "UI"
    participant App as "App"
    participant Core as "Domain Core"

    User->>UI: Invoke generation
    UI->>App: Request script
    Note over App: Runs off UI thread
    App->>Core: Diff empty vs model
    Core-->>App: Change set
    opt Selection scope
        App->>Core: Filter selection
        Core-->>App: Filtered change set<br/>plus notices
    end
    App->>Core: Emit ordered DDL
    Core-->>App: Script plus warnings
    App-->>UI: Deliver result
    UI-->>User: Show viewer<br/>and warnings
```

Notes: The "assumed to exist" notices arise from prerequisites outside the selection. The viewer offers copy-to-clipboard and save-to-file; the saved file is byte-identical to the display plus a warning-comment header. The model is never mutated.

---

### 2. Diff-script generation flow

This sequence covers the model-vs-database path. The generation service drives the reverse-engineering introspection pipeline read-only through the PostgreSQL Adapter, reporting progress and honoring cancellation, then feeds the introspected model to the engine as `diff(introspected, model)`. A database identical to the model yields an empty script (idempotence). If the connection is lost or the user cancels during introspection, generation aborts cleanly and no partial script is presented.

```mermaid
sequenceDiagram
    actor User
    participant UI as "UI"
    participant App as "App"
    participant Adapter as "PostgreSQL Adapter"
    participant DB as "PostgreSQL Server"
    participant Core as "Domain Core"

    User->>UI: Request diff script
    UI->>App: Start diff flow
    App->>Adapter: Introspect read-only
    Adapter->>DB: Read pg_catalog
    DB-->>Adapter: Catalog model
    Adapter-->>App: Introspected model
    App-->>UI: Report progress
    alt Connection lost or cancelled
        Adapter--xApp: Abort
        App-->>UI: Abort message<br/>no partial script
    else Introspection complete
        App->>Core: Diff introspected vs model
        Core-->>App: Change set
        App->>Core: Emit ordered DDL
        Core-->>App: Diff script plus warnings
        App-->>UI: Deliver result
    end
```

Notes: The diff script contains only the changes (CREATE/ALTER/DROP) needed to bring the database to the model state. Introspection reuses the reverse-engineering pipeline unchanged and only reads `pg_catalog`; no writes ever occur.

---

### 3. Two-stage engine pipeline

This flowchart shows the single ADR-009 engine as two pure functions. Stage 1 compares two normalized models and yields a typed change set; an optional selection filter narrows it and records prerequisite notices. Stage 2 orders the change set and renders DDL text alongside a structured warning list. Both stages are pure and I/O-free, which makes them fully unit-testable and reusable across all scopes.

```mermaid
flowchart TD
    A[Two input models] --> B[Stage 1 diff]
    B --> C[Typed change set]
    C --> D{Selection scope}
    D -- Yes --> E[Filter change set]
    E --> F[Compute notices]
    D -- No --> G[Stage 2 emission]
    F --> G
    G --> H[Topological ordering]
    H --> I[Render DDL text]
    I --> J[Script plus warnings]
```

Notes: Inputs are already normalized to `pg_get_*` forms per ADR-008, so semantically equal states never diff. Prerequisite notices flag entities assumed to exist outside a selection.

---

### 4. One engine, three scopes

This flowchart contrasts how each entry point reduces to the same diff operation, illustrating the ADR-009 decision to serve every flow with one engine. Full generation diffs an empty state against the model; a diff script diffs the introspected database against the model; a selection is the full change set narrowed by a filter. All three converge on the shared emission stage.

```mermaid
flowchart LR
    subgraph Scopes
        S1[Full model] --> D1[Diff empty<br/>vs model]
        S2[Diff script] --> D2[Diff introspected<br/>vs model]
        S3[Selection] --> D3[Filter change set]
    end
    D1 --> E[Emission stage]
    D2 --> E
    D3 --> E
    E --> R[Script plus warnings]
```

Notes: Because all scopes share the diff and emission code, the change set is identical in shape everywhere, which is what lets FR-007 later reuse the exact output.

---

### 5. Dependency-safe ordering and cycle-breaking

This flowchart details the emission-stage ordering algorithm. The change set is topologically ordered over the cross-reference graph so prerequisites always precede dependents. When the graph contains cycles, such as mutual foreign keys, the closing statement is deferred so the script stays applicable. A genuinely unresolvable conflict aborts generation with a diagnostic naming the entities, never a silently reordered or partial script.

```mermaid
flowchart TD
    A[Change set] --> B[Build reference graph]
    B --> C{Cycle present}
    C -- No --> D[Topological order]
    C -- Yes --> E{Breakable by<br/>deferral}
    E -- Yes --> F[Defer closing statement]
    F --> D
    E -- No --> G[Abort with diagnostic]
    D --> H[Ordered statements]
```

Notes: Ordering places types before tables, tables before FKs and views, functions before triggers, and parents before partitions. Deferred closers are emitted as trailing statements such as adding a constraint after both tables exist.

---

### 6. Generation run lifecycle

This state diagram captures a single generation run. Empty inputs never reach the engine — they resolve straight to a message. The diff flow passes through an introspecting state with progress and cancellation; the CREATE-only flows go directly to generating. Cancellation or connection loss transitions to Aborted with no partial output. A successful run reaches Completed, carrying the script and warnings even when the expressible remainder is empty.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Validating: Invoke generation
    Validating --> Message: Empty model<br/>or selection
    Validating --> Introspecting: Diff flow
    Validating --> Generating: Full or selection
    Introspecting --> Generating: Model introspected
    Introspecting --> Aborted: Cancel or<br/>connection lost
    Generating --> Aborted: Ordering conflict
    Generating --> Completed: Script ready
    Message --> Idle
    Aborted --> Idle
    Completed --> Idle: New run
    Completed --> [*]
```

Notes: A run that expresses nothing still reaches Completed, presenting the warnings with a clearly labeled empty script. The model is never mutated in any state.

---

### 7. Change set and result contract

This class diagram describes the typed output shared across the engine. The diff stage produces a ChangeSet of per-entity operations carrying identity, which the emission stage consumes and which FR-007 later reuses unchanged. The emission result pairs the rendered script with a structured warning list. Each warning is a specific, typed reason so nothing is silently dropped.

```mermaid
classDiagram
    class ChangeSet {
        +operations
    }
    class EntityChange {
        +entityIdentity
        +operationKind
    }
    class GenerationResult {
        +scriptText
        +warnings
    }
    class Warning {
        +kind
        +detail
    }
    ChangeSet "1" o-- "many" EntityChange
    ChangeSet ..> GenerationResult : emitted into
    GenerationResult "1" o-- "many" Warning
```

Notes: operationKind is create, alter, or drop; ambiguous identity is emitted as drop+add with a warning. Warning kinds cover non-expressible states, assumed-to-exist notices, and drop+add ambiguity. GenerationResult is what the viewer displays and what the save-to-file header is built from.

---
