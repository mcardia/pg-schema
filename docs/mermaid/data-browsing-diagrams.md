# Read-only data browsing — behavior diagrams

## Overview

These diagrams visualize the behavior and relationships of the read-only data
browsing feature: opening a table's data from the diagram or entity tree and
paging through it in a grid, with server-side sorting and simple filtering,
always through read-only transactions and always with a page bound. They cover
the end-to-end fetch flow, the entry guard, the query builder pipeline, the
sort/filter re-query behavior, the data-view operational states, and the core
type contracts. Structural (container/component) views are intentionally out of
scope and are owned by the C4 generator. Participant and entity names reuse the
platform C4 naming registry verbatim.

---

## Identified Elements

### External Flows
- User opens "browse data" for a table, view, or materialized view from the
  diagram or entity tree.
- UI drives fetches through the PostgreSQL Adapter on the background runtime.
- PostgreSQL Adapter runs each fetch as a read-only transaction against the
  PostgreSQL Server, with bound parameters and cancellation.

### Internal Processes
- Query descriptor assembly and rendering into a parameterized SELECT (paging
  bound always present, ORDER BY when sorted, filters as bound parameters).
- Filter validation against model column types; sortability derived from type.
- Approximate row count from the planner estimate rather than a full scan.
- Busy indication, stale-page marking, cancellation on close, disconnection and
  retry handling.

### Behavior Variations
- Sort cycling: unsorted, ascending, descending — resets paging to the first page.
- Filter apply versus clear; invalid filter value rejected before any query.
- Entry disabled when no live session; drift error when the entity no longer
  exists database-side.

### Public Contracts
- Core browse types: query descriptor, sort spec, filter set, filter, page
  cursor, and the query builder that renders and validates them.
- Session port fetch in read-only transaction mode (connection-management spec).
- Model metadata (column names and types) driving headers, sortability, and
  filter validation (reverse-engineering spec).

---

## Diagrams

### 1. Entry guard for a data view

This flowchart shows the decision gate before a data view opens. The browse
action is offered on every table, view, and materialized view, but two
conditions block it: the absence of a live session and database-side drift where
the entity no longer exists. When both checks pass, the view opens as a
workspace tab and the first page fetch begins. It captures the entry exceptions
without describing the fetch itself.

```mermaid
flowchart TD
    A[Browse data action] --> B{Live session?}
    B -- No --> C[Action disabled<br/>reason shown]
    B -- Yes --> D{Entity exists<br/>database-side?}
    D -- No --> E[Drift error<br/>hint run detection]
    D -- Yes --> F[Open data-view tab]
    F --> G[Fetch first page]
```

Notes
- The tab opens alongside diagram tabs without disturbing them.
- Drift is surfaced with a hint to run drift detection, not a silent failure.

---

### 2. Open data view and fetch first page

This sequence is the end-to-end main flow. The user triggers browse, the Domain
Core builds a first-page descriptor and renders it into a parameterized SELECT,
and the PostgreSQL Adapter executes it on the background runtime inside a read
only transaction. A busy indicator shows while the fetch runs. Rows return as
display strings with null markers, and the first page fills the grid.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant Core as Domain Core
    participant PG as PostgreSQL Adapter
    participant DB as PostgreSQL Server
    User->>UI: Browse table data
    UI->>Core: Build first-page descriptor
    Core-->>UI: Parameterized SELECT
    UI->>PG: Execute on background runtime
    activate PG
    Note over UI: Busy indicator shown
    PG->>DB: Begin read-only transaction
    PG->>DB: SELECT with page bound
    DB-->>PG: Row page
    PG->>DB: Commit
    PG-->>UI: Display strings and null markers
    deactivate PG
    UI-->>User: First page in grid
```

Notes
- The default page size is a fixed value of 100 rows.
- Row values are shown as text; there is no domain typing of cell data.
- If the user lacks SELECT privilege, a clear permission message replaces the grid.

---

### 3. Query builder and validation pipeline

This flowchart clarifies the non-obvious core algorithm that turns a descriptor
into a safe query. Filters are validated against column types and bound as
parameters; an invalid value stops the query with a field-level message.
Sortability is derived from the column type, so an unsortable column skips ORDER
BY. Every rendered query carries a page bound, and the row count comes from a
planner estimate rather than a full scan.

```mermaid
flowchart TD
    A[Query descriptor] --> B{Filters present?}
    B -- Yes --> C{Value valid<br/>for column type?}
    C -- No --> D[Field-level message<br/>query not issued]
    C -- Yes --> E[Bind as parameters]
    B -- No --> E
    E --> F{Column sorted?}
    F -- Yes --> G{Type sortable?}
    G -- No --> H[Sorting disabled<br/>tooltip reason]
    G -- Yes --> I[Add ORDER BY]
    F -- No --> J[No ORDER BY]
    I --> K[Add page bound]
    J --> K
    K --> L[Parameterized SELECT<br/>plus approximate count]
```

Notes
- Identifiers are quoted from model metadata; user values are never interpolated.
- Filter operators are equality for all types, contains for text, and null checks.
- Multiple filters combine with AND semantics.

---

### 4. Sort and filter re-query

This sequence shows the two behavior variations that re-issue a query. Clicking a
header cycles the sort direction and resets paging to the first page, so ordering
is applied server-side from page one. Applying a filter first validates the value
against the column type: an invalid value yields a field-level message and no
query, while a valid value is bound and fetched server-side. Both paths keep
fetches bound and read-only.

```mermaid
sequenceDiagram
    actor User
    participant UI as UI
    participant Core as Domain Core
    participant PG as PostgreSQL Adapter
    participant DB as PostgreSQL Server
    User->>UI: Click column header
    Note over UI: Cycle unsorted, ascending, descending
    UI->>Core: Update sort, reset cursor
    Core-->>UI: First-page descriptor with ORDER BY
    UI->>PG: Execute on background runtime
    PG->>DB: SELECT ordered, first page
    DB-->>PG: Row page
    PG-->>UI: Display rows
    User->>UI: Apply column filter
    UI->>Core: Validate and add filter
    alt Value invalid for type
        Core-->>UI: Field-level message
    else Value valid
        Core-->>UI: Descriptor with bound filter
        UI->>PG: Execute on background runtime
        PG->>DB: SELECT filtered, first page
        DB-->>PG: Matching rows
        PG-->>UI: Display rows
    end
```

Notes
- Clearing a filter restores the unfiltered view.
- Sorting always restarts paging from the first page.

---

### 5. Data view lifecycle

This state diagram clarifies the operational states of an open data view and its
fallback paths. From Opening it reaches Loaded or, without privilege, Permission
denied. Any page, sort, or filter enters Fetching with a busy indicator; a
failure or timeout marks the page Stale while keeping prior rows visible, and a
dropped connection moves to Disconnected with retry once a session returns.
Closing the view cancels any in-flight query cleanly.

```mermaid
stateDiagram-v2
    [*] --> Opening
    Opening --> Loaded: First page arrives
    Opening --> PermissionDenied: No SELECT privilege
    Loaded --> Fetching: Page, sort or filter
    Fetching --> Loaded: Rows arrive
    Fetching --> Loaded: Cancelled cleanly
    Fetching --> Stale: Fetch fails or timeout
    Stale --> Fetching: Retry
    Loaded --> Disconnected: Connection drops
    Fetching --> Disconnected: Connection drops
    Disconnected --> Fetching: Retry after session back
    Loaded --> [*]: Close view
    Fetching --> [*]: Close cancels query
    PermissionDenied --> [*]
```

Notes
- Stale pages keep previously displayed rows visible with the error shown.
- Disconnection never presents stale data as live; it offers retry.
- Cancellation on close follows the background runtime cancellation model.

---

### 6. Browse core contracts

This class diagram shows the pure core types of the browse bounded context and
their relationships. A query descriptor aggregates the sort spec, the filter set,
and the page cursor. The query builder renders a descriptor into a parameterized
SELECT, validates each filter, and reports sortability per column. These types
carry no persistence and no domain typing of cell values.

```mermaid
classDiagram
    class QueryDescriptor {
        +target Entity
        +sort SortSpec
        +filters FilterSet
        +page PageCursor
    }
    class SortSpec {
        +column Column
        +direction Direction
    }
    class FilterSet {
        +combine AND
    }
    class Filter {
        +column Column
        +operator Operator
        +value BoundValue
    }
    class PageCursor {
        +limit int
        +offset int
    }
    class QueryBuilder {
        +render(QueryDescriptor) ParameterizedSelect
        +validate(Filter) Result
        +isSortable(Column) bool
    }
    class ParameterizedSelect {
        +sql String
        +params BoundValueList
    }
    QueryDescriptor --> SortSpec
    QueryDescriptor --> FilterSet
    QueryDescriptor --> PageCursor
    FilterSet "1" --> "many" Filter
    QueryBuilder ..> QueryDescriptor
    QueryBuilder ..> ParameterizedSelect
```

Notes
- Operator covers equality, contains for text, and null or not-null checks.
- The parameterized SELECT always carries a page bound and only bound parameters.
- The builder persists nothing; browsing reads user data only.
