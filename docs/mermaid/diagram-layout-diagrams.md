---
title: Diagram rendering and layout — behavior diagrams
audience: [engineering, AI agents]
---

# Diagram rendering and layout — behavior diagrams

## Overview

This document visualizes the runtime behavior of the diagram rendering and layout
feature: how an imported model becomes a rendered per-schema diagram, how the two
pure-Rust engines (placement and orthogonal routing) work internally, how live
dragging re-routes connectors, how the *preserve my layout* vs *accept automatic
changes* policy governs later model changes, how a node's position moves between
automatic and user-owned ownership, and how layout data is restored on load with a
corrupt-data fallback. Participant and entity names reuse the C4 platform naming
registry verbatim (User, UI, App, Domain Core, Project Storage Adapter). All
diagrams are behavior/relationship views only; structural C4 views are owned by the
C4 generator.

---

## Identified elements

### External flows
- User opens a schema diagram tab and sees a progressively rendered layout.
- User pans, zooms and drags tables on the canvas.
- User toggles the layout-mode flag and triggers a full reset with confirmation.
- User undoes a move or a reset.

### Internal processes
- Placement engine: Sugiyama-style layering, crossing minimization, coordinate
  assignment, disconnected-component packing, and incremental placement of new
  nodes near their neighbors in *preserve* mode.
- Routing engine: orthogonal visibility/grid graph, A* search with a bend penalty,
  parallel-run nudging, local invalidation on change, and an unroutable fallback.
- Off-thread execution: layout jobs run on the App background runtime; results are
  applied to the view-model when ready, never blocking the UI thread.
- Snapshot capture for moves and resets (ADR-011).

### Behavior variations
- Layout mode: *preserve my layout* (default) vs *accept automatic changes*.
- Node position ownership: automatically placed vs user-owned.
- Routing outcome: routed path vs unroutable shortest-path fallback.
- Load outcome: exact restore vs corrupt-data automatic fallback with warning.

### Public contracts
- No wire API — desktop feature.
- Reverse-engineering handoff: imported model in, auto-layout out; workspace shell
  (tabs, entity tree) consumed, not modified.
- Layout-data section of `docs/reference/model-files.md`: positions, user-owned
  markers, per-model layout-mode flag (defined there, referenced here).
- ADR-011 snapshot service for undo of moves and resets.

---

## Diagrams

### 1. Handoff to first rendered diagram

End-to-end main flow from the reverse-engineering handoff to the first rendered
diagram. The UI requests an initial layout, which the App runs as jobs on the
background runtime so the UI thread never blocks. The Domain Core runs the
placement engine, then the routing engine, returning plain-data positions and
connector geometry. The UI applies the result and renders tables and connectors
progressively for large schemas.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant App as App
    participant Core as Domain Core
    Note over UI: Model supplied by reverse-engineering handoff
    User->>UI: Open schema tab
    UI->>App: Request initial layout
    App->>Core: Run placement job
    Core-->>App: Node positions
    App->>Core: Run routing job
    Core-->>App: Connector geometry
    App-->>UI: Apply layout result
    UI-->>User: Progressive render
    Note over Core: Off-thread; UI stays interactive
```

Notes: The layout engines are pure data producers in the Domain Core (ADR-003,
ADR-010); the App owns the background runtime that hosts the jobs. A schema with
zero tables renders an empty diagram, not an error. The 60 fps scene-graph canvas
target comes from ADR-005.

### 2. Placement engine pipeline

Internal logic of the placement engine, which computes where tables go. In
*automatic* mode it builds a graph from FK edges and runs the Sugiyama-style phases
before packing disconnected components. In *preserve* mode it keeps existing
user-owned positions and computes coordinates only for new, unplaced nodes,
anchoring them near their related tables. Both paths emit plain-data positions.

```mermaid
flowchart TD
    A[Schema tables] --> B{Layout mode?}
    B -- Preserve --> C[Keep user positions]
    C --> D[Place new nodes]
    D --> E[Anchor near neighbors]
    B -- Automatic --> F[Build FK graph]
    F --> G[Assign layers]
    G --> H[Minimize crossings]
    H --> I[Assign coordinates]
    I --> J[Pack components]
    E --> K[Emit positions]
    J --> K[Emit positions]
```

Notes: The phases follow the Sugiyama framework cited in ADR-010. Disconnected
components are packed without overlap. Output is plain data with assertable quality
metrics (crossing, bend and path-length counts) enforced by the regression harness.

### 3. Orthogonal routing engine pipeline

Internal logic of the routing engine, which draws right-angle connectors between
placed tables. It builds an orthogonal visibility/grid graph from the node
rectangles, searches paths with A* using a cost of length plus a bend penalty, then
nudges parallel runs apart. A connector whose target is fully enclosed falls back
to the shortest orthogonal path with overlap allowed and is flagged in metrics.

```mermaid
flowchart TD
    A[Placed rectangles] --> B[Build visibility graph]
    B --> C[Search paths]
    C --> D{Path found?}
    D -- Yes --> E[Nudge parallel runs]
    E --> F[Emit connectors]
    D -- No --> G[Shortest orthogonal path]
    G --> H[Flag in metrics]
    H --> F[Emit connectors]
```

Notes: All connectors are exclusively right-angle. A change invalidates only the
affected region so drag re-routes stay local and fast (ADR-010). The search uses A*
with a length-plus-bend cost function.

### 4. Table drag with live local re-route

Non-obvious interaction: dragging a table makes its position user-owned and
re-routes connectors live without a global re-layout. While the drag is in
progress, the UI repeatedly requests a local re-route of the affected region on the
background runtime, and results are applied continuously. On drop, the move is
captured as a snapshot for undo.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant App as App
    participant Core as Domain Core
    User->>UI: Drag table
    UI->>UI: Mark position user-owned
    loop During drag
        UI->>App: Request local re-route
        App->>Core: Route affected region
        Core-->>App: Updated connectors
        App-->>UI: Apply locally
    end
    User->>UI: Drop table
    UI->>UI: Capture undo snapshot
```

Notes: Only the region around the change is recomputed, keeping the canvas fluid at
the 60 fps target (ADR-005) even at 100+ tables. If a layout job is still running
when the user interacts, the current arrangement stays interactive and results
apply when ready. The drop snapshot uses the ADR-011 snapshot service.

### 5. Model change under layout-mode policy

Architectural decision made visible: the dual-mode policy that governs what happens
when the model gains tables or relations. In the default *preserve* mode, user
positions are untouched, new elements are placed intelligently, and lines re-route
locally around the existing arrangement. In *accept automatic* mode, the engine may
re-place nodes for an optimal layout and re-route fully.

```mermaid
flowchart TD
    A[Model gains elements] --> B{Layout mode?}
    B -- Preserve default --> C[Keep user positions]
    C --> D[Place new elements]
    D --> E[Re-route locally]
    B -- Accept automatic --> F[Recompute placement]
    F --> G[Full re-route]
    E --> H[Update canvas]
    G --> H[Update canvas]
```

Notes: One flag per model, stored with the model. Switching modes never moves nodes
by itself; the chosen policy applies from the next model change onward (ADR-010).

### 6. Node arrangement ownership lifecycle

State of a schema diagram's arrangement as ownership of positions changes.
It starts fully automatic on first render; dragging any table moves it into the
user-arranged state. Subsequent model changes keep it user-arranged in *preserve*
mode or keep it automatic in *automatic* mode. A confirmed reset returns it to
automatic, and undo can move it back the other way.

```mermaid
stateDiagram-v2
    [*] --> AutoLayout: First render
    AutoLayout --> UserArranged: User drags table
    UserArranged --> UserArranged: Model change preserve
    AutoLayout --> AutoLayout: Model change automatic
    UserArranged --> AutoLayout: Reset confirmed
    AutoLayout --> UserArranged: Undo reset
    UserArranged --> UserArranged: Undo move
```

Notes: A reset that would discard user-owned positions requires confirmation;
cancelling at the prompt leaves the arrangement unchanged. Moves and resets are
undoable via ADR-011 snapshots. A live sync resets the undo history, so
arrangements before the sync point are no longer undoable.

### 7. Layout restore on load with fallback

Persistence behavior on reopening a saved model. Layout data (positions, user-owned
markers, and the per-model mode flag) is read through the Project Storage Adapter
per `docs/reference/model-files.md` and validated. Valid data restores the exact
arrangement; missing or corrupt data falls back to a fresh automatic layout with a
warning, never a crash.

```mermaid
flowchart TD
    A[Open saved model] --> B[Read layout data]
    B --> C{Data valid?}
    C -- Yes --> D[Restore positions]
    D --> E[Restore mode flag]
    E --> F[Render exact arrangement]
    C -- Missing or corrupt --> G[Run automatic layout]
    G --> H[Show warning]
    H --> I[Render fallback]
```

Notes: The layout-data shape is defined in `docs/reference/model-files.md` and only
referenced here (ADR-007 canonical rules apply). The fallback path guarantees the
app never crashes on bad layout data.
