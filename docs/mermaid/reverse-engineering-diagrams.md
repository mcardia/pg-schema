# Reverse engineering — behavior and relationship diagrams

## Overview

This document collects the high-value Mermaid diagrams for the reverse-engineering
feature: the application shell that hosts everything and the import of an existing
PostgreSQL 14–17 database into a complete pg-schema model. The diagrams cover the
app-start and pre-import empty state, the shell's menu registration, the end-to-end
import interaction, the import job lifecycle, the degraded-path handling logic, the
identity-preserving merge reconciliation, the ADR-007 domain model coverage, and the
hexagonal ports and services collaboration. Structural container views are owned by
the C4 generator and are intentionally absent here. Participant and entity names
reuse the platform C4 naming registry verbatim (User, UI, Domain Core, PostgreSQL
Adapter, PostgreSQL Server).

---

## Identified Elements

### External Flows
- On app start with no model, the main window shows the menu bar and a pre-import empty state.
- The empty state offers three entry actions: manage connections, import a database, open a project.
- Connection management is re-hosted as the Connections dialog behind the Database menu.
- User starts an import over a live session established by connection management.
- UI import wizard lists non-system schemas, all pre-selected, for deselection.
- Introspection reads pg_catalog only, read-only, through the DbGateway session.
- Progress events stream to the UI per phase and object type during import.
- On success the workspace opens one tab per schema with a single entity tree.

### Internal Processes
- Sibling features register their menu entries into the shared shell structure.
- Schema discovery over pg_catalog with a PG 14–17 version layer.
- Entity extraction into domain objects, preserving cross-references.
- Per-object transient retry, with privilege denial and connection loss both aborting the import.
- Identity-preserving merge against any pre-existing model, OID-anchored.
- Atomic model commit, then handoff to the in-house layout engine.

### Behavior Variations
- Empty state versus loaded workspace depending on whether a model is present.
- Menu entries for features not yet landed are absent, not disabled.
- Clean abort when a pg_catalog relation privilege is denied mid-import.
- Clean cancellation leaving any pre-existing model untouched.
- Connection loss mid-import aborting with no partial model mutation.
- Re-import merge: new added, changed updated, dropped removed, no duplicates.
- Rename handled as drop plus add unless a stable identity is established.

### Public Contracts
- The shell menu structure into which sibling features register their entries.
- The `Introspector` port (implemented by the PostgreSQL Adapter).
- The consumed connection-management `DbGateway` session port.
- The ADR-007 domain model shape as the saveable, handed-off result.

---

## Diagrams

### 1. App start and empty state

This flowchart traces what the user meets when the app launches with no model loaded.
The main window opens with the menu bar, and the absence of a model routes the user to
the pre-import empty state offering the three entry actions. Managing connections opens
the re-hosted Connections dialog and returns to the empty state once a session exists,
importing a database starts the import wizard, and opening a project loads an existing
model. Any path that produces a model leaves the empty state for the loaded workspace.

```mermaid
flowchart TD
    A[App launches] --> B[Main window opens]
    B --> C{Model loaded}
    C -->|No| D[Show empty state]
    C -->|Yes| W[Show workspace]
    D --> E[Manage connections]
    D --> F[Import database]
    D --> G[Open project]
    E --> H[Connections dialog]
    H --> D
    F --> I[Import wizard]
    G --> J[Project loads]
    I --> W
    J --> W
```

Notes: The menu bar is present in both the empty state and the loaded workspace. The
Connections dialog is the connection-management surface re-hosted behind the Database
menu; establishing the session itself is owned by that sibling feature. Importing
requires a live session, so managing connections typically precedes the first import.

---

### 2. Shell menu registration

This flowchart shows how sibling features contribute entries to the shell's menu bar.
The shell owns the main window and the three menus, and reverse engineering owns the
Database menu plus the re-hosted Connections dialog. Project save/load, undo-history,
DDL generation, and live sync register their own entries into the relevant menus rather
than defining shells of their own. An entry whose owning feature has not landed yet is
simply absent, never a disabled placeholder.

```mermaid
flowchart LR
    Shell[Workspace shell] --> Bar[Menu bar]
    Bar --> P[Project menu]
    Bar --> Ed[Edit menu]
    Bar --> Db[Database menu]

    RevEng[Reverse engineering] -- owns --> Db
    Conn[Connection management] -. re-hosted .-> Db
    SaveLoad[Project save-load] -. registers .-> P
    Undo[Undo-history] -. registers .-> Ed
    DDL[DDL generation] -. registers .-> Db
    Sync[Live sync] -. registers .-> Db
```

Notes: Project carries open, recent projects, save, save as, close, and quit; Edit
carries undo and redo; Database carries Connections, import, and later generate DDL,
sync, and drift check. Standard shortcuts are active for present features only: Ctrl+S
save, Ctrl+O open, Ctrl+Q quit, and Ctrl+Z / Ctrl+Shift+Z from undo-history.

---

### 3. End-to-end import flow

This sequence traces one successful import from the user's action to the open
workspace. The UI wizard requests schema discovery, the user selects schemas, and
the Domain Core drives a background introspection loop over the PostgreSQL Adapter.
Progress events stream back throughout while raw catalog rows are assembled into
model objects and merged. On atomic commit the model is handed to the layout engine
and the workspace opens one tab per schema with the single entity tree.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant Core as Domain Core
    participant Adapter as PostgreSQL Adapter
    participant PG as PostgreSQL Server

    User->>UI: Start import
    UI->>Core: Request import
    Core->>Adapter: List non-system schemas
    Adapter->>PG: Query pg_catalog
    PG-->>Adapter: Schema rows
    Adapter-->>Core: Available schemas
    Core-->>UI: Present schema list
    User->>UI: Select schemas
    UI->>Core: Run introspection

    loop Per phase and type
        Core->>Adapter: Extract entities
        Adapter->>PG: Read pg_catalog
        PG-->>Adapter: Catalog rows
        Adapter-->>Core: Raw entities
        Core-->>UI: Progress event
    end

    Core->>Core: Assemble and merge model
    Core->>Core: Commit atomically
    Core->>Core: Hand off to layout
    Core-->>UI: Open tabs and tree
    UI-->>User: Workspace ready
```

Notes: All catalog reads are read-only through the connection-management session.
Schema pre-selection defaults to every non-system schema; system catalogs are
excluded. The layout engine (ADR-010) and the tree and tab visuals (FR-003) are
downstream of this flow and only receive the committed model.

---

### 4. Import job lifecycle

This state diagram models the background import job and its terminal outcomes. The
happy path advances through discovery, introspection, assembly, merge, and an
atomic commit before handing off to layout. Cancellation and connection loss divert
to terminal states that guarantee any pre-existing model stays intact. A partial
completion is still a successful terminal state that carries skipped-object
warnings.

```mermaid
stateDiagram-v2
    [*] --> Discovering
    Discovering --> Introspecting: Schemas selected
    Discovering --> Blocked: No visible schemas
    Introspecting --> Assembling: Extraction done
    Assembling --> Merging: Objects built
    Merging --> Committing: Reconciled
    Committing --> HandingOff: Commit atomic
    HandingOff --> Completed: Layout received
    Completed --> PartialCompleted: With warnings

    Introspecting --> Cancelled: User cancels
    Assembling --> Cancelled: User cancels
    Introspecting --> Aborted: Connection lost
    Committing --> RolledBack: Commit failed

    Blocked --> [*]
    Cancelled --> [*]
    Aborted --> [*]
    RolledBack --> [*]
    Completed --> [*]
    PartialCompleted --> [*]
```

Notes: Blocked is the zero-visible-schemas outcome (insufficient privileges). Cancel
during the final commit resolves as either Completed or RolledBack, never a partial
model. Aborted and RolledBack both leave any pre-existing model untouched.

---

### 5. Degraded-path handling

This flowchart clarifies the non-obvious error policy applied while extracting each
object. A transient catalog error is retried once before it is classified. A
privilege denial aborts the whole import, the same as connection loss, with no
model mutation, while a reference outside the selected schemas is recorded as
external and merely noticed.

```mermaid
flowchart TD
    A[Extract object] --> B{Result}
    B -->|Success| C[Add to model]
    B -->|Privilege denied| F[Abort import]
    B -->|External reference| E[Record external notice]
    B -->|Connection lost| F
    B -->|Transient error| G{Retried once}
    G -->|No| A
    G -->|Yes still failing| H{Cause}
    H -->|Privilege| F
    H -->|Connection| F
    C --> I[Continue]
    E --> I
    F --> J[No model mutation]
```

Notes: A privilege denial aborts the import with no partial model and no per-object
warning list, the same disposition as connection loss. External references are
informational, not errors. Abort guarantees no corrupt or half-populated model.

---

### 6. Merge reconciliation on re-import

This flowchart shows how a re-import reconciles freshly introspected objects against
an existing model while preserving identity. Objects are matched by stable identity
(OID-anchored where possible); matches update in place and keep saved layout
attachable. Absent objects are dropped and genuinely new ones are added, with no
duplicates. A rename is treated as drop plus add unless identity can be
re-established, and any ambiguity is reported as a notice.

```mermaid
flowchart TD
    A[Incoming object] --> B{Identity match}
    B -->|Matched| C[Update in place]
    C --> D[Keep stable identity]
    B -->|No match| E{Exists by name only}
    E -->|Yes| F{Identity resolvable}
    F -->|Yes| C
    F -->|No| G[Drop plus add]
    G --> H[Report rename notice]
    E -->|No| I[Add as new]
    K[Existing not seen] --> L[Remove dropped]
    D --> M[No duplicates]
    I --> M
    G --> M
    L --> M
```

Notes: Stable identity keeps saved layout positions attachable across re-imports.
Ambiguous rename cases produce an informational notice rather than blocking the
import.

---

### 7. ADR-007 domain model coverage

This class diagram captures the entity coverage the import must produce and the
cross-references it preserves. A Model groups Schemas, each owning the full set of
entity types verified against the reference database. Extension is a Model-level
child, not a Schema-level one: extensions are database-scoped (one `pg_extension`
row per installed extension, independent of which schemas are selected) and are
recorded in the project manifest, not in any per-schema model file — the
model-files reference doc's Extension section explains why. Relationships shown
are the essential ones the acceptance criteria call out: partition-to-parent,
index-to-columns, foreign-key constraints, trigger-to-function, and view
dependencies. The shape itself is canonically defined in the model-files
reference doc.

```mermaid
classDiagram
    Model "1" --> "*" Schema
    Model "1" --> "*" Extension
    Schema "1" --> "*" Table
    Schema "1" --> "*" DataType
    Schema "1" --> "*" View
    Schema "1" --> "*" MaterializedView
    Schema "1" --> "*" Function
    Schema "1" --> "*" Procedure
    Schema "1" --> "*" Sequence
    Schema "1" --> "*" RlsPolicy

    Table "1" --> "*" Column
    Table "1" --> "*" Constraint
    Table "1" --> "*" Index
    Table "1" --> "*" Trigger
    Table "1" --> "*" Table : partition of

    Index "*" --> "*" Column : covers
    Constraint "*" --> "1" Table : references
    Trigger "*" --> "1" Function : calls
    View "*" --> "*" Table : depends on

    class Table {
        +bool partitioned
        +Oid identity
    }
    class DataType {
        +Kind enum_domain_composite
    }
    class Index {
        +bool partial
        +bool expression
    }
```

Notes: DataType covers enums, domains, and composites. Table covers partitioned
tables and their partitions. Every entity carries a stable identity used by the
merge service. Visual rendering of these entities is owned by FR-003.

---

### 8. Ports and services collaboration

This class diagram shows the hexagonal wiring of the reverse-engineering bounded
context (ADR-003). The ImportService orchestrates a background job, delegating
catalog reads to the `Introspector` port and reconciliation to the MergeService.
The port is implemented by the PostgreSQL Adapter, which owns the PG 14–17 version
layer, and the whole flow runs over the consumed connection-management DbGateway
session. This is a domain-collaboration view, not a container structure view.

```mermaid
classDiagram
    class ImportService {
        +run()
        +cancel()
    }
    class Introspector {
        <<port>>
        +listSchemas()
        +extractEntities()
    }
    class MergeService {
        +reconcile()
    }
    class PostgresIntrospector {
        +versionLayer()
    }
    class DbGateway {
        <<port>>
        +session()
    }

    ImportService --> Introspector : reads catalog
    ImportService --> MergeService : reconciles model
    ImportService --> DbGateway : uses session
    PostgresIntrospector ..|> Introspector : implements
    PostgresIntrospector --> DbGateway : queries over
```

Notes: `Introspector` and `DbGateway` are ports defined in the Domain Core;
PostgresIntrospector lives in the PostgreSQL Adapter. The DbGateway session is
consumed from connection-management, not modified here. The runtime that hosts the
background job is the shared tokio runtime (ADR-006).
