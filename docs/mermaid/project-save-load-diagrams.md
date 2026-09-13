# Project save/load — behavior diagrams

Behavior and relationship diagrams for the `project-save-load` feature. Structural
(C4) views are owned by the C4 generator and are intentionally absent here.
Participant and entity names follow the platform C4 naming registry verbatim.

## Overview

The user saves the current model and layout as a pg-schema project directory of
canonical JSON files and loads such a directory back into an identical working
state. Saves are atomic (temp-file-plus-rename with the manifest as the commit
point), serialization is canonical (byte-identical resaves, minimal diffs per
change class), and loading is strictly validated in two passes (JSON Schema, then
semantics) with actionable file-plus-path errors. Unsaved changes are tracked as a
version-pointer comparison and protected on close, and a recent-projects list opens
prior projects while tolerating missing or corrupt entries. Serialization is pure
core; file I/O lives behind the Project Storage Adapter and runs on the background
runtime.

## Identified elements

### External flows
- User saves, saves-as, and opens a project through native dialogs (UI).
- External Project Editors write project files that load as supported input.
- The Project Directory holds the manifest, per-schema model files, and layout file.

### Internal processes
- Canonical serialization of model plus layout into an in-memory file set (Domain Core).
- Atomic multi-file write protocol (Project Storage Adapter).
- Two-pass validated loading: JSON Schema validation then semantic validation (Domain Core).
- Format-version handling: newer refused, older migrated forward, unknown fields tolerated.
- Dirty-state derivation by version-pointer comparison (Domain Core).
- Recent-projects list maintenance and missing/corrupt handling (App).

### Behavior variations
- First-time save behaves as save-as; save-as onto a non-empty directory requires confirmation.
- Load refusal on schema, semantic, or unsupported-version failure keeps the current project untouched.
- Older supported versions migrate forward and are reported on the next save.

### Public contracts
- Published JSON Schemas for the project file set (a public contract per ADR-007).
- Connection-by-name-only boundary: no host details or credentials in any file.

## Diagrams

### 1. Save flow (atomic multi-file write)

End-to-end interaction when the user saves a project. The UI requests the save, the
App serializes through the Domain Core into a canonical file set, and hands writing
to the Project Storage Adapter on the background runtime. The adapter writes temp
files, renames the model and layout files first, then renames the manifest as the
commit point. On success the App marks the saved version and the UI clears the dirty
indicator.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant App as App
    participant Core as Domain Core
    participant Store as Project Storage Adapter
    participant Dir as Project Directory

    User->>UI: Save
    UI->>App: Request save
    App->>Core: Serialize model layout
    Core-->>App: Canonical file set
    App->>Store: Write file set
    Store->>Dir: Lock and recover pending transaction
    Store->>Dir: Stage files and publish durable undo journal
    Store->>Dir: Rename model layout
    Store->>Dir: Rename manifest
    Store->>Dir: Retire journal and release lock
    Store-->>App: Save committed
    App->>Core: Mark saved version
    App-->>UI: Clear dirty indicator
    UI-->>User: Save confirmed
```

Notes: writing runs off the UI thread on the ADR-006 background runtime, keeping the
UI responsive even on a 200-table model. First-time save and save-as first select a
target directory via a native dialog; save-as onto a non-empty directory prompts for
confirmation. Serialization is a pure Domain Core function; only the adapter touches
the filesystem.

### 2. Atomic write protocol (crash safety)

Internal logic of the adapter's write protocol, which guarantees that an interrupted
save never corrupts the previously saved state. Files are written as temp files with
fsync, the model and layout files are renamed first, and the manifest rename is the
single commit point. A failure at any step cleans up temp files, aborts, and reports
which step failed, leaving the prior project intact.

```mermaid
flowchart TD
    A[Receive file set] --> R[Lock and validate storage paths]
    R --> Q[Recover pending transaction]
    Q --> B[Stage files and durable undo journal]
    B --> C{Write ok?}
    C -- No --> X[Restore originals from retained journal]
    C -- Yes --> D[Rename model layout]
    D --> E{Rename ok?}
    E -- No --> X
    E -- Yes --> F[Rename manifest commit]
    F --> G{Commit ok?}
    G -- No --> X
    G -- Yes --> H[Retire journal and succeed]
    X --> Y{Restoration succeeded?}
    Y -- Yes --> Z[Retire journal and report original error]
    Y -- No --> W[Keep journal and log secondary recovery error]
```

Notes: temporary files use exclusive creation and are fsynced before rename. The
durable journal retains all originals until the manifest-last commit or completed
rollback. Load and save recover under the directory lock before consuming files.
Symlinked storage paths are refused before mutation. Failed rollback retains the
journal for retry and records its own path and source without replacing the original
save error.

### 3. Load flow (two-pass validation)

End-to-end interaction when opening a project. The App reads the directory through
the Project Storage Adapter on the background runtime and hands the file set to the
Domain Core, which validates it against the JSON Schemas and then the semantic rules
before any state is replaced. Only a fully valid project becomes the working state;
any failure refuses the load and leaves the current project untouched.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant App as App
    participant Store as Project Storage Adapter
    participant Core as Domain Core
    participant Dir as Project Directory

    User->>UI: Open project
    UI->>App: Request load
    App->>Store: Read directory
    Store->>Dir: Lock and recover pending transaction
    Store->>Dir: Read complete committed file set
    Dir-->>Store: File set
    Store-->>App: File set
    App->>Core: Validate and assemble
    Core->>Core: Schema validation pass
    Core->>Core: Semantic validation pass
    alt Fully valid
        Core-->>App: Model and layout
        App-->>UI: Replace working state
        UI-->>User: Project loaded
    else Invalid
        Core-->>App: Error file and path
        App-->>UI: Refuse keep current
        UI-->>User: Actionable error
    end
```

Notes: the file set is a supported input regardless of who wrote it, so externally
edited files load like any other. Reading runs off the UI thread. State replacement
happens only after both passes succeed, so a refusal never leaves a partially loaded
project.

### 4. Validated loading and version handling

Internal decision logic of the reader. JSON Schema validation runs first; a
`formatVersion` newer than supported is refused, an older supported version is
migrated forward, and the current version passes through. Unknown fields are captured
and preserved, semantic validation checks that cross-references resolve and
identities are unique, and only then is the working state assembled.

```mermaid
flowchart TD
    A[File set] --> B[Schema validation]
    B --> C{Schema valid?}
    C -- No --> R[Refuse path error]
    C -- Yes --> D{formatVersion}
    D -- Newer --> V[Refuse version message]
    D -- Older supported --> M[Migrate forward]
    D -- Current --> S[Preserve unknown fields]
    M --> S
    S --> E[Semantic validation]
    E --> F{Refs identities ok?}
    F -- No --> R
    F -- Yes --> G[Assemble working state]
```

Notes: refusal keeps the currently open project untouched. Migration of an older
supported version is reported to the user and materializes on the next save. Unknown
fields written by a newer version or external tool are tolerated and round-tripped
per the versioning policy documented in the reference doc.

### 5. Unsaved-changes tracking and close protection

State of the workspace with respect to unsaved changes. Dirty state derives from
comparing the current model-plus-layout version against the last-saved version, so a
save clears it and an undo back to the exact saved version clears it too. Requesting
close while dirty raises a save / discard / cancel prompt.

```mermaid
stateDiagram-v2
    [*] --> Clean: Project loaded or saved
    Clean --> Dirty: Model or layout edited
    Dirty --> Clean: Save succeeds
    Dirty --> Clean: Undo to saved version
    Dirty --> Prompt: Close requested
    Prompt --> Clean: Save then close
    Prompt --> Closed: Discard
    Prompt --> Dirty: Cancel
    Clean --> Closed: Close
    Closed --> [*]
```

Notes: the dirty check is a pointer comparison between ADR-011 snapshot versions, not
a content diff. The workspace shows the dirty state visibly; the indicator clears the
moment the current version equals the last-saved version.

### 6. Recent-projects handling

Logic for the recent-projects list, which stores paths only in the app-level config
area. Opening an entry loads it when the directory exists, or flags it with a remove
option when the directory is missing or moved. Reading the list itself tolerates
corruption by resetting to empty with a warning rather than crashing.

```mermaid
flowchart TD
    A[Open recent entry] --> B{Directory exists?}
    B -- Yes --> C[Load project]
    B -- No --> D[Flag missing entry]
    D --> E[Offer remove entry]
    F[Read recent list] --> G{List valid?}
    G -- Yes --> H[Show entries]
    G -- No --> I[Reset to empty]
    I --> J[Warn user]
```

Notes: the list holds paths only, never project content. It is shown at startup and
in the menu. A missing or moved directory produces a clear message and the option to
drop the entry; a corrupt list file never blocks startup.

### 7. Project file-set composition

Relationship of the files that make up a saved project directory. The directory
contains exactly one manifest, one model file per database schema, and one layout
file; each carries a `formatVersion`. This composition is what enables minimal diffs:
a model edit touches one model file, a table move touches only the layout file.

```mermaid
classDiagram
    class ProjectDirectory
    class Manifest {
        formatVersion
    }
    class ModelFile {
        formatVersion
    }
    class LayoutFile {
        formatVersion
    }
    ProjectDirectory "1" *-- "1" Manifest
    ProjectDirectory "1" *-- "1..*" ModelFile : one per schema
    ProjectDirectory "1" *-- "1" LayoutFile
```

Notes: all files are pretty-printed canonical JSON using PostgreSQL vocabulary. No
connection host details or credentials appear in any file — a project references a
connection by name only. The field-by-field shape of each file is owned by
`docs/reference/model-files.md` and the published JSON Schemas, not by this diagram.
