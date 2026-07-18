# C4 Code analysis — Forward engineering (DDL generation)

This note records the code-level structure behind `ddl-generation-c4.puml` and the
provenance of every element. It is analysis only; the diagram is authoritative for
the shapes.

## Why a Code level exists for this feature

`plan.md` describes the diff stage's output as an explicit contract: a "typed change
set — create/alter/drop operations per entity, carrying identity", and states that
"the change set produced by the diff stage is a contract consumed later by FR-007
(apply/sync) — same engine, same output". A durable cross-feature contract with named
operations and identity is code-level detail, which is what justifies emitting C4 here.

## Element provenance

| Element | Source | Notes |
|---|---|---|
| `DdlEngine.diff/filter_selection/order/emit` | plan.md "two pure stages" (diff, emission) + selection filtering + topological ordering | Stage boundaries are explicit; method names are a faithful naming of those stages. |
| `ChangeSet`, `Change`, `ChangeOp{Create,Alter,Drop}` | plan.md "typed change set — create/alter/drop operations per entity" | Operation set is verbatim from the plan. |
| `EntityIdentity` | plan.md "carrying identity so FR-007 can later reuse the exact same output"; spec.md rename-vs-drop+add identity | Field decomposition (schema/kind/name) is inferred from PostgreSQL entity addressing (ADR-008 pg_catalog); not spelled out field-by-field in the plan. |
| `GenerationResult{script, warnings}` | plan.md "rendered into PostgreSQL 14+ DDL text plus a structured warning list" | Two-part result is explicit; field names are inferred. |
| `Warning`, `WarningKind{NonExpressible, AssumedToExist, DropAddAmbiguity}` | spec.md warnings channel ("non-expressible states, assumed-to-exist notices, drop+add ambiguity") | Kind variants map one-to-one to the spec's enumerated warning sources. |
| `OrderingError.cycle` | spec.md "unresolvable ordering conflict aborts generation with a diagnostic naming the entities involved" | Carries the offending entities; shape inferred from that requirement. |
| `Scope{WholeModel, Schema, Selection}` | spec.md generation scopes and entry points | Three scopes are verbatim; enum grouping is inferred. |
| `ScriptViewerBridge` (QObject) fields | plan.md "a bridge QObject exposes script text, warnings, progress, and cancel" | Members are verbatim from the plan; cxx-qt `QObject` per ADR-005/ADR-002. |

## Inference log

- Field-level decomposition of `EntityIdentity`, `GenerationRequest`, and result/warning
  structs is inferred design, not stated in the corpus. It is included at the minimum
  detail needed to show the FR-007 contract and is expected to be refined during
  `tasks.md` authoring and implementation.
- `Model`, `Name`, `EntityKind`, and `Ordered` are placeholder domain types owned by the
  schema model and `docs/reference/model-files.md` (ADR-007); they are referenced, not
  redefined here.
- No database, file, or wire types appear: generation is pure and read-only; the only
  external contact (diff-flow introspection) is owned by the reverse-engineering pipeline.
