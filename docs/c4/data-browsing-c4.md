# C4 Code analysis — Read-only data browsing

Companion to `data-browsing-c4.puml`. This document explains the code-level model
of the `browse/` bounded context in `crates/core` and records which elements are
grounded in the sources and which are inferred.

## Scope

The code diagram zooms into the pure `browse/` module of the Domain Core
(`core` in the naming registry). Only the core owns code-level detail worth a C4
view: the query descriptor, its parameterized query builder, filter validation,
sortability rules and the approximate-count strategy. The adapter, UI bridge and
app lifecycle are structural (shown in the C3 view), not code-level here.

## Element origin

Grounded directly in `plan.md` (Technical approach + Touchpoints):

- `QueryDescriptor` composed of target entity, sort spec, filter set and page
  cursor — plan states the descriptor holds exactly these four parts.
- `QueryBuilder` rendering a parameterized SELECT with quoted identifiers, bound
  parameters, mandatory `LIMIT`/`OFFSET` paging and optional `ORDER BY`.
- `PageCursor` default page size of 100 rows — stated verbatim in the plan.
- `FilterOp` set — `Equals`, `Contains` (text `ILIKE`), `IsNull`, `IsNotNull` —
  matches the plan's filter validation description.
- `FilterValidator` validating filters against model column types.
- `Sortability` deriving sortability from the column type.
- `CountEstimator` / `ApproxCount` using the planner estimate rather than
  `COUNT(*)`.
- `BrowsePort` — the session port through which descriptors execute in read-only,
  cancellable transactions (ADR-006, ADR-003).

Grounded in `spec.md` acceptance criteria and functional requirements:

- Read-only enforcement, mandatory page bound, server-side sorting resetting to
  the first page, AND-combined per-column filters as bound parameters.

Inferred (naming/shape not fixed by the sources; documented per the no-fabrication
rule — field names are illustrative and settle during implementation):

- Concrete field names and Rust types (`schema`, `name`, `EntityKind`,
  `SortDirection`, `BoundValue`, `u32`/`u64`, `Result<…>` signatures).
- The `EntityKind` variants (`Table`, `View`, `MaterializedView`) mirror the spec's
  in-scope entity kinds.
- `ParameterizedQuery { sql, params }`, `Page`, `FilterError` and `BrowseError` as
  the builder output and port result shapes — structural placeholders for the
  parameterized-query and error contracts the plan mandates without naming.

## Backing decisions

- ADR-006 — tokio-postgres background runtime: read-only transactions, bound
  parameters and cancellation shape `BrowsePort`.
- ADR-003 — hexagonal architecture: `browse/` is pure domain; `BrowsePort` is the
  port the PostgreSQL adapter implements.
- ADR-008 — introspection vocabulary: column metadata types drive
  `FilterValidator` and `Sortability`.

## Boundaries

- No cell values are domain-typed; the adapter converts every cell to a display
  string with null markers, so no value classes live in `browse/`.
- The module persists nothing (plan: data browsing reads user data only).
- Editing, SQL editor, export and offline browsing are spec non-goals and appear
  nowhere in the model.
