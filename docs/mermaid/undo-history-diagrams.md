# Undo history — Behavior and Relationship Diagrams

## Overview

These diagrams capture the runtime behavior of the undo-history feature: how the capped snapshot stack transitions as changes are pushed and the cursor moves through undo and redo, how a commit discards the redo branch and evicts at the cap, how a successful sync resets the stack to a new baseline, and how a restore rides version stamps so QML views refresh only what changed. Structural (C4) views are intentionally excluded and owned by the C4 generator. Participant names reuse the platform naming registry verbatim (User, Domain Core, UI, App); internal elements of the history module (History stack, paired state, view-models, Edit menu, Live Sync as a consumer) are named descriptively, as they are not registry containers.

---

## Identified Elements

### External Flows
- User commits an edit that becomes one snapshot in the workspace.
- User triggers undo or redo through the Edit menu or the Ctrl+Z / Ctrl+Shift+Z shortcuts.
- Live Sync signals a successful apply, which resets the history to a new baseline.

### Internal Processes
- Commit pushes a paired model + layout version, discarding any redo branch.
- Push at the cap evicts the oldest entry so undo depth never exceeds the cap.
- Undo and redo move the cursor and restore both pointers atomically.
- Reset clears the stack and establishes the synced state as baseline.
- On restore, view-models diff per-aggregate version stamps and emit changes only for aggregates that differ.

### Behavior Variations
- Undo at the bottom or redo at the top is a no-op the UI never offers.
- During a running sync, undo and redo are disabled.
- Ctrl+Z inside an active text field is handled by the field, not the workspace.
- A restore where every aggregate differs degrades to a full refresh.
- Memory strategy is chosen by measurement: plain Clone first, `im` structural sharing if thresholds are exceeded.

### Public Contracts
- A generic capped `History<T>` with push, undo, redo, clear, reset, and can-undo / can-redo queries.
- A paired state value holding the model version and the layout version together.
- Per-aggregate version stamps and the stamp-diff convention consumed by the UI bridge.

---

## Diagrams

### 1. History stack state transitions

State view of the capped stack driven by the can-undo / can-redo enablement it exposes. Baseline is the empty or freshly reset stack with neither operation available. A commit pushes to the top, where undo is available but redo is not; undo walks the cursor back into the middle, where both are available, and down to the bottom, where only redo remains. Any commit from a mid-history position discards the redo branch and returns to the top, and a successful sync reset returns to baseline from anywhere.

```mermaid
stateDiagram-v2
    [*] --> Baseline : new or reset stack
    Baseline --> AtTop : commit change
    AtTop --> Middle : undo
    AtTop --> Bottom : undo to oldest
    Middle --> Middle : undo or redo
    Middle --> AtTop : redo to newest
    Middle --> Bottom : undo to oldest
    Bottom --> Middle : redo
    Bottom --> AtTop : redo to newest
    AtTop --> AtTop : commit at cap evicts oldest
    Middle --> AtTop : commit discards redo branch
    Bottom --> AtTop : commit discards redo branch
    AtTop --> Baseline : sync reset
    Middle --> Baseline : sync reset
    Bottom --> Baseline : sync reset
```

Notes: Baseline exposes can-undo false and can-redo false; AtTop exposes can-undo true and can-redo false; Bottom exposes can-undo false and can-redo true; Middle exposes both true. Undo at the bottom and redo at the top are no-ops the UI never presents, so no transitions leave those states in the wrong direction.

---

### 2. Commit push algorithm

The internal logic run when a confirmed edit commits one snapshot. If the cursor sits below the top, the redo branch above it is discarded first so history stays linear. The new paired entry is appended; if that would exceed the cap the oldest entry is evicted silently. The cursor then moves to the new top and enablement is recomputed, leaving undo available and redo unavailable.

```mermaid
flowchart TD
    Start([Commit confirmed edit]) --> Q1{Redo branch present?}
    Q1 -- Yes --> Discard[Discard redo branch]
    Q1 -- No --> Append
    Discard --> Append[Append paired entry]
    Append --> Q2{Depth over cap?}
    Q2 -- Yes --> Evict[Evict oldest entry]
    Q2 -- No --> Move
    Evict --> Move[Move cursor to top]
    Move --> Enable[Recompute enablement]
    Enable --> Done([Undo available, redo not])
```

Notes: The cap is a single named constant, default 100 entries; eviction is silent and undo depth never exceeds it. Each entry stores whole paired values, not deltas, so ADR-011's pointer-swap semantics fall out of the data structure.

---

### 3. Restore, stamp diff and QML update

End-to-end interaction when the User undoes or redoes. The Edit menu or shortcut reaches the UI bridge, which invokes the history operation on the Domain Core. The core swaps both pointers atomically and returns the incoming paired state. The view-models diff per-aggregate version stamps between the outgoing and incoming versions and emit row or property changes only for aggregates whose stamps differ, so unchanged QML delegates are never re-instantiated.

```mermaid
sequenceDiagram
    actor User as User
    participant Menu as Edit Menu
    participant Bridge as UI Bridge
    participant History as History (Domain Core)
    participant Models as View Models
    participant Views as QML Views

    User->>Menu: Trigger undo or redo
    Menu->>Bridge: Invoke undo or redo
    Bridge->>History: Move cursor
    History->>History: Swap both pointers
    History-->>Bridge: Incoming paired state
    Bridge->>Models: Provide outgoing and incoming versions
    Models->>Models: Diff version stamps
    Models-->>Views: Emit changes for differing aggregates
    Note over Models,Views: Unchanged delegates<br/>are not re-instantiated
    Bridge-->>Menu: Update can-undo and can-redo
```

Notes: The pointer swap restores the model version and the layout version together, so observers never see a mixed pair. A restore where every aggregate differs degrades to a full refresh, which is correct though not incremental.

---

### 4. Reset on successful sync

Behavior at the ADR-011 baseline rule. Live Sync invokes reset exactly when an apply succeeds: the history clears, the synced state becomes the new baseline, and enablement drops to neither undo nor redo. A failed or cancelled sync never touches history, so the existing stack and cursor are preserved for the User to keep undoing.

```mermaid
sequenceDiagram
    participant Sync as Live Sync
    participant History as History (Domain Core)
    participant Bridge as UI Bridge
    participant Menu as Edit Menu

    alt Apply succeeded
        Sync->>History: Reset to baseline
        History->>History: Clear stack
        History->>History: Set synced state as baseline
        History-->>Bridge: can-undo false, can-redo false
        Bridge->>Menu: Disable undo and redo
    else Apply failed or cancelled
        Sync-->>History: No history change
        Note over Sync,History: Existing stack<br/>and cursor preserved
    end
```

Notes: Applied DDL is never undone by history; a sync is reverted only by another sync. Reset is a dedicated operation Live Sync calls only on success, keeping the reset point owned by the sync flow.

---

### 5. Shortcut routing and enablement

The routing the workspace applies to Ctrl+Z and Ctrl+Shift+Z. An active text-editing control keeps the event, so the field's own editing undo applies. Outside a text field, a running sync disables the operation and the shortcut is inert; otherwise availability decides: an available operation triggers the workspace restore, and an unavailable one at the stack boundary does nothing.

```mermaid
flowchart TD
    Start([Ctrl+Z or Ctrl+Shift+Z]) --> Q1{Active text field focused?}
    Q1 -- Yes --> Field[Field editing undo applies]
    Q1 -- No --> Q2{Sync running?}
    Q2 -- Yes --> Locked[Disabled, no-op]
    Q2 -- No --> Q3{Operation available?}
    Q3 -- Yes --> Workspace[Trigger workspace restore]
    Q3 -- No --> Noop[No-op at boundary]
    Field --> Done([Done])
    Locked --> Done
    Workspace --> Done
    Noop --> Done
```

Notes: Menu entries and shortcuts share the same enablement bound to can-undo / can-redo, and labels come from the i18n catalog keys. During a running sync the model is locked, so both operations are disabled from the same state.

---

### 6. Memory strategy decision

The delegated decision procedure for how paired state is stored. The KISS path implements over plain `Clone` first, then a benchmark clones a synthetic workspace state sized like the reference model and records time and resident size. If p95 clone time exceeds the threshold or full-depth history exceeds the memory ceiling, the paired state's collections switch to the `im` crate for structural sharing; otherwise Clone stays. The container itself is unaffected either way.

```mermaid
flowchart TD
    Start([Choose memory strategy]) --> Clone[Implement over plain Clone]
    Clone --> Bench[Benchmark synthetic workspace state]
    Bench --> Q{Over time or memory threshold?}
    Q -- Yes --> Im[Switch collections to im crate]
    Q -- No --> Keep[Keep plain Clone]
    Im --> Done([Strategy fixed])
    Keep --> Done
```

Notes: The thresholds are p95 clone time above 5 ms or full-depth history above 200 MB. The swap is internal to the paired state type, so the generic history container is untouched; the benchmark is re-run against the real model when the reverse-engineering performance task lands.

---

### 7. History contracts and paired state

Contract view of the generic history and the values it holds. `History<T>` is the capped stack with a cursor exposing push, undo, redo, clear, reset, and the availability queries; instantiated over a paired state pairing the model version and the layout version. Each version aggregates entities that carry a monotonic version stamp, and the UI bridge reads availability and invokes the operations, diffing stamps to update the views.

```mermaid
classDiagram
    class History~T~ {
        +int cap
        +int cursor
        +push(value)
        +undo() T
        +redo() T
        +clear()
        +reset(baseline)
        +canUndo() bool
        +canRedo() bool
    }
    class PairedState {
        +Version modelVersion
        +Version layoutVersion
    }
    class Aggregate {
        +Id id
        +Stamp versionStamp
    }
    class UndoBridge {
        +bool canUndo
        +bool canRedo
        +undo()
        +redo()
    }

    History~T~ o-- PairedState : stores entries
    PairedState *-- Aggregate : contains stamped aggregates
    UndoBridge --> History~T~ : invokes and queries
    UndoBridge ..> Aggregate : diffs stamps
```

Notes: The cap defaults to 100 and is a single named constant. Aggregate stands for tables, views, functions, layout nodes and similar entities; its stamp is bumped by the edit that produced it, and the bridge emits changes only where outgoing and incoming stamps differ.
