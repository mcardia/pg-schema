# C4 code-level analysis - Reverse engineering

## Decision: no C4 code diagram generated

The C4 code level (interfaces, structs, function signatures) is **not generated** for this
feature. The spec and plan describe the design at the component and service granularity —
new bounded context, an `Introspector` port, an import orchestrator, a merge service, a
model validator, a version-compatibility layer — but they do not fix any code-level
contract: no trait method signatures, struct fields, or type layouts are stated, and the
model shape itself is deferred to a reference doc (`docs/reference/model-files.md`) that is
authored as a task of this feature rather than settled in the plan.

The workspace shell added by the spec (main window, Project/Edit/Database menu bar, standard
shortcuts, pre-import empty state, re-hosted Connections dialog, mounted undo/redo entries) is
likewise specified only at the surface/behavior level: menu structure, shortcut bindings, and
entry-registration rules, with no widget classes, signal signatures, or view-model struct
fields fixed. It raises the component count but adds no code-level contract.

Emitting a code diagram now would require inventing signatures the corpus has not decided,
which the no-fabrication rule forbids. The C3 component diagram (`reverse-engineering-c3.puml`)
is the highest structural level the current sources support.

## Code-level detail present in the sources (for when C4 becomes warranted)

- **`Introspector` port** (`crates/core`): schema discovery plus per-entity-kind catalog
  reads; must be streaming (granular progress) and cancellable. Implemented by the
  introspection adapter in the PostgreSQL adapter container.
- **Import orchestrator** (`crates/core`): sequences phases, emits progress events, honors a
  cancellation token, and performs an atomic model commit or rollback.
- **Merge service** (`crates/core`): reconciles new / changed / dropped objects against the
  existing model using stable, OID-anchored identity; renames degrade to drop + add when
  identity cannot be established.
- **Model validator** (`crates/core`): asserts the assembled result is a valid, saveable
  ADR-007 model before commit.
- **Version-compatibility layer** (PostgreSQL adapter): keyed on `server_version_num`,
  selecting query variants across PG 14-17 and preferring server-side `pg_get_*` functions.

When `docs/reference/model-files.md` and the concrete port signatures are authored, a C4
class diagram over the `Introspector` port and the model aggregate would become the natural
next artifact.

## Backing decisions

ADR-008 (pg_catalog-only introspection, version layer), ADR-003 (tactical DDD + hexagonal,
ports and adapters), ADR-006 (tokio-postgres background runtime, cancellation), ADR-007
(model file format), ADR-010 (in-house layout engine, handoff target), ADR-009 (diff/DDL
engine, identity and compare concepts reused by merge).
