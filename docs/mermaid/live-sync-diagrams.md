# Live synchronization and drift detection — Behavior diagrams

## Overview

This document captures the behavior and relationships of the live-sync feature:
applying model changes to a connected database after an explicit DDL preview,
detecting drift between model and database, and importing drift back into the
model. All diagrams are behavior/relationship views (sequence, flowchart, state,
class); structural container views are owned by the C4 generator and are not
reproduced here. Participant and entity names reuse the platform C4 naming
registry verbatim (User, UI, App, Domain Core, PostgreSQL Adapter, PostgreSQL
Server).

## Identified Elements

### External Flows
- User requests a sync of the loaded model against the live session.
- User confirms the preview, and separately confirms destructive statements.
- User requests drift detection on demand, or it runs automatically on opening a
  connected model.
- User resolves detected drift by importing the database state into the model.

### Internal Processes
- Introspect the connected database (read-only, FR-002 pipeline).
- Compute the change set via the FR-006 engine (`diff(introspected, model)`).
- Classify destructive statements and non-transactional statements over the
  change set.
- Build the preview model and the per-statement execution report.
- Execute confirmed statements through the session port, transactionally where
  PostgreSQL allows.
- Clear undo history on successful sync (ADR-011 baseline rule).
- Serialize sync, drift, import and edit through a concurrency guard.

### Behavior Variations
- Empty change set short-circuits to a "nothing to sync" notice.
- Destructive content requires a second, separate confirmation.
- Statements that cannot run inside a transaction block execute outside it, after
  being flagged, and stop at first failure.
- Drift is resolved by import or by sync, mutually exclusive per run.

### Public Contracts
- The FR-006 change set and rendered statements, consumed as-is.
- The destructive-change classifier, transactional-capability classifier, and
  drift report model in the core `sync/` context.
- The session port (execution and read-only introspection).
- The ADR-011 snapshot service (single-snapshot import, history clear on sync).

---

## Diagrams

### 1. End-to-end sync flow

This sequence shows the guided sync flow from request to report. The App
orchestrates introspection, diffing and classification, then hands a preview
model to the UI; nothing executes until the User confirms, with a separate
confirmation for destructive statements. On confirmation the App applies the
rendered statements through the session port and assembles a per-statement
report. A successful apply triggers the ADR-011 history clear, making the synced
state the new baseline.

```mermaid
sequenceDiagram
    actor user as User
    participant ui as UI
    participant app as App
    participant core as Domain Core
    participant pg as PostgreSQL Adapter
    participant db as PostgreSQL Server

    user->>ui: Request sync
    ui->>app: Start sync
    app->>pg: Introspect database
    pg->>db: Read catalogs
    db-->>pg: Catalog snapshot
    pg-->>app: Introspected schema
    app->>core: Diff and classify
    core-->>app: Change set and flags

    alt Empty change set
        app-->>ui: Nothing to sync
    else Changes present
        app-->>ui: Preview model
        ui-->>user: Show ordered DDL
        user->>ui: Confirm preview
        opt Destructive statements
            ui-->>user: Second confirmation
            user->>ui: Confirm destructive
        end
        ui->>app: Execute confirmed
        app->>pg: Apply statements
        pg->>db: Run DDL
        db-->>pg: Per-statement results
        pg-->>app: Execution results
        app->>core: Clear undo history
        app-->>ui: Result report
        ui-->>user: Show report
    end
```

Notes:
- Introspection and diffing reuse the FR-002 pipeline and FR-006 engine; sync
  never re-derives DDL its own way.
- The preview shows the exact statements that run, in order, with destructive
  highlights and non-transactional flags.
- The history clear happens only on a successful apply (ADR-011); a failed or
  cancelled sync never touches the history.

---

### 2. Sync pipeline decision logic

This flowchart traces the internal decisions from the computed change set to the
point of execution. An empty change set short-circuits immediately; otherwise the
preview is built with destructive and non-transactional flags. Destructive
content adds a second confirmation gate that names the affected statements.
Cancelling at any gate executes nothing and changes nothing.

```mermaid
flowchart TD
    start([Sync requested]) --> session{Live session?}
    session -- No --> disabled[Entry disabled<br/>reason shown]
    session -- Yes --> diff[Compute change set]
    diff --> empty{Any changes?}
    empty -- No --> nothing[Nothing to sync]
    empty -- Yes --> classify[Classify statements]
    classify --> preview[Build preview]
    preview --> confirm{Confirm preview?}
    confirm -- No --> cancel[Nothing executed]
    confirm -- Yes --> destructive{Destructive present?}
    destructive -- Yes --> second{Confirm destructive?}
    second -- No --> cancel
    second -- Yes --> apply([Execute apply])
    destructive -- No --> apply
```

Notes:
- The preview flags both destructive statements and statements that cannot run in
  a transaction block, before any confirmation.
- The history-reset consequence is stated in the confirmation dialog before the
  User confirms.
- Read-only browsing of the diagram and data remains available throughout.

---

### 3. Transactional apply and rollback semantics

This flowchart details how confirmed statements execute: transactional statements
run inside one transaction, and any failure rolls it back, leaving the database
unchanged. Statements flagged as non-transactional run outside the transaction and
stop at the first failure, reporting exactly what was applied. Connection loss
mid-execution is treated as a failure whose server-side rollback leaves the
database unchanged, never a silent partial apply.

```mermaid
flowchart TD
    start([Confirmed apply]) --> begin[Begin transaction]
    begin --> runtx[Run transactional statements]
    runtx --> txok{All succeeded?}
    txok -- No --> rollback[Rollback transaction]
    rollback --> report[Report failing statement<br/>and server error]
    txok -- Yes --> commit[Commit transaction]
    commit --> nontx{Non-transactional flagged?}
    nontx -- No --> success[Report per-statement success]
    nontx -- Yes --> runnon[Run outside transaction]
    runnon --> nonok{Statement failed?}
    nonok -- Yes --> stop[Stop immediately<br/>report applied statements]
    nonok -- No --> success
    success --> clear[Clear undo history]
```

Notes:
- On rollback the database is left unchanged and the report names the failing
  statement and the server error.
- Permission errors are reported per statement with a clear message.
- Undo history is cleared only after a fully successful apply; the synced state
  becomes the new baseline (ADR-011).

---

### 4. Drift detection and resolution

This sequence covers drift detection on opening a connected model and on demand,
followed by the two mutually exclusive resolutions. Detection reuses the same
read-only introspect and diff path, presented as a list of per-entity differences
with their direction. Importing merges the database state into the model
identity-preservingly (FR-002) as a single undoable snapshot without touching the
database; choosing sync instead routes to the apply flow. After either resolution
drift is recomputed.

```mermaid
sequenceDiagram
    actor user as User
    participant ui as UI
    participant app as App
    participant core as Domain Core
    participant pg as PostgreSQL Adapter
    participant db as PostgreSQL Server

    Note over app: On connected open or on demand
    app->>pg: Introspect database
    pg->>db: Read catalogs
    db-->>pg: Catalog snapshot
    pg-->>app: Introspected schema
    app->>core: Diff against model
    core-->>app: Drift report

    alt No differences
        app-->>ui: No drift
    else Differences found
        app-->>ui: Drift list
        ui-->>user: Show differences
        alt Import drift
            user->>ui: Import into model
            ui->>app: Apply merge
            app->>core: Identity-preserving merge
            core-->>app: Single undoable snapshot
            app-->>ui: Model updated
        else Sync database
            user->>ui: Resolve by sync
            ui->>app: Start sync
        end
        app-->>ui: Recompute drift
    end
```

Notes:
- Drift detection is never continuous; it runs on open with a connected session
  and on user request only.
- Drift computation is cancellable and leaves no partial results when cancelled.
- Import never modifies the database; it is exactly one undoable model change.

---

### 5. Application activity states

This state diagram models the concurrency guard that serializes the mutually
exclusive activities. From Idle the application enters exactly one of syncing,
drift running, importing or editing, and each locks the others with a visible
reason. Cancelling a drift run or completing any activity returns to Idle. A
successful sync additionally clears the undo history as it settles the new
baseline.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Syncing: Start sync
    Idle --> DriftRunning: Detect drift
    Idle --> Importing: Import drift
    Idle --> Editing: Edit model

    Syncing --> Idle: Report and clear
    Syncing --> Idle: Failure rolled back
    DriftRunning --> Idle: List ready
    DriftRunning --> Idle: Cancelled
    Importing --> Idle: Snapshot committed
    Editing --> Idle: Commit edit

    note right of Syncing
        Others locked
        with visible reason
    end note
    note right of DriftRunning
        Read-only browsing
        stays available
    end note
```

Notes:
- Sync, drift, import and model editing are mutually exclusive; whichever is
  active locks the others.
- Read-only activities (browsing the diagram, viewing data) remain available in
  every state.
- The history clear on the successful-sync transition is the ADR-011 baseline
  rule.

---

### 6. Sync core contracts

This class diagram shows the pure-core `sync/` types this feature adds over the
FR-006 change set. The change set is the shared input to both classifiers and to
the preview model; the drift report is the parallel output of the detection path.
All are pure functions and value types over the change set, with no dependency on
the database adapter or the UI.

```mermaid
classDiagram
    class ChangeSet {
        +orderedStatements
        +isEmpty
    }
    class DestructiveClassifier {
        +flagDestructive(ChangeSet)
    }
    class TransactionalClassifier {
        +flagNonTransactional(ChangeSet)
    }
    class PreviewModel {
        +orderedStatements
        +destructiveFlags
        +nonTransactionalFlags
        +historyResetNotice
    }
    class ExecutionReport {
        +perStatementResults
        +failingStatement
        +serverError
    }
    class DriftReport {
        +entityDifferences
        +direction
        +isEmpty
    }

    DestructiveClassifier ..> ChangeSet : classifies
    TransactionalClassifier ..> ChangeSet : classifies
    PreviewModel --> ChangeSet : renders
    PreviewModel --> DestructiveClassifier : uses flags
    PreviewModel --> TransactionalClassifier : uses flags
    ExecutionReport ..> PreviewModel : reports on
    DriftReport ..> ChangeSet : summarizes
```

Notes:
- The change set and rendered statements come from the FR-006 engine and are
  consumed as-is.
- The classifiers and the drift report model live in `crates/core` as pure
  functions over the change set.
- The execution report names the failing statement and server error on failure
  and lists per-statement results on success.
