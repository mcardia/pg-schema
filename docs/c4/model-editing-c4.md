# C4 code-level analysis — Model editing

Companion to `model-editing-c3.puml` and `model-editing-c4.puml`. It records what
the code-level view captures, why it stops where it does, and how every element
traces to the spec set. It carries no PlantUML.

## Scope of the code view

The C4 view zooms into the `editing` bounded context of `crates/core` — the only
place editing semantics live, since the domain core is pure and the UI is a
driving adapter that contributes no logic (ADR-003, ADR-005). It models the
domain seam types and the free functions the commit calls, not the internal fields of each entity type.

## Elements and their sources

- **`EntityKind`** — the full entity-type set the feature must cover for
  create/edit/delete round-trip parity with import (spec, "In scope"; the FR-002
  coverage list). Schema is included because schema lifecycle is an edit operation.
- **`EntityRef` / `EntityDraft`** — the target identity and the typed payload of a
  create/update operation. Per-entity field inventories are deliberately not
  enumerated: the spec's open-questions section states they belong to the plan's
  editors, not the structural model, so the draft is modelled as a kind-keyed
  carrier rather than a fabricated field list.
- **`EditOperation`** — the "typed create/update/delete payload per entity type"
  applied as validate → apply → commit (plan, technical approach).
- **`ValidationEngine` / `ValidationReport` / `Diagnostic` / `Severity`** — the
  validation engine returning field-level diagnostics; `Severity::Warning` carries
  the reserved-word-via-quoting non-blocking warning (spec, Validation exception;
  plan, technical approach).
- **`ImpactAnalyzer` / `ImpactReport` / `Dependent` / `DependencyKind`** — the
  cross-reference-graph walk producing the dependents list and driving a
  consistent cascade with no dangling references; `external` holds the
  informational out-of-model references (spec, Deletion with impact analysis;
  plan, technical approach). `DependencyKind` lists the dependent relations the
  spec names (FKs, views, triggers, partitions, sequence defaults), including
  local constraints, indexes, triggers, and RLS policies that depend on a
  deleted column (spec.md's own "FKs, views, triggers, partitions" phrasing
  already names triggers explicitly), plus a sibling column whose default or
  generated expression names the deleted column (operator ruling D2,
  mirroring PostgreSQL's own `DROP COLUMN ... CASCADE`).
- **`EditOperationService` / `CommitOutcome`** — the apply seam: a failed
  validation returns the report and never mutates the model; a success yields a
  commit outcome whose `snapshot_id` is the single ADR-011 snapshot and whose
  `changed` set feeds the FR-003 incremental placement/routing contract and the
  model-change notification (plan, technical approach; ADR-011; ADR-007).
  Deleting a schema is a delete operation like any other, plus one step the
  `ImpactAnalyzer` does not own: an extension installed in the deleted schema is
  not a model-internal dependent (extensions are database-scoped, not schema
  content), so the service detaches it to an external install schema in the same
  snapshot and lists it in `changed`; the saved project then keeps the
  extension, and the delete leaves no dangling install-schema reference.

- **`reclassify_external_references` / `reference_target_present`** (free
  functions, not types) — after a create or an
  update is applied to the candidate, every `external` reference whose target now
  resolves is rebuilt as internal in the same commit, so the model never holds an
  external reference to a target it contains (spec, External references). The
  entity rebuild is the one the import assembly already uses, shared in the
  domain model rather than duplicated. Whether a target resolves is decided by
  `reference_target_present`, the project reader's own per-site rule (project-save-load's
  semantic validator), never by a second copy of the namespace rules, so the
  editor and the loader cannot disagree. The references the operation's own draft
  carries are kept as typed, and a foreign key that would resolve to a table
  lacking one of its referenced columns is rejected with a field-less diagnostic.
  The flipped referrers, and the table that owns each flipped foreign key, are
  listed in `changed`.

- **`validate_model`** (a free function) — the project reader's pass 2 (identity uniqueness and
  reference resolution) applied to the in-memory candidate: the commit rejects a
  create, update or delete whose candidate the reader would refuse when the
  current model passes, so every committed state is one a saved project reloads
  from (spec, Validation; plan, technical approach). It is the loader's own
  function, not a second copy of its rules, so the editor and the loader cannot
  disagree. A refusal carries the reader's failure as a diagnostic kind and is
  anchored at the field of the drafted entity the failure lies in; a failure
  anywhere else, a duplicate id and every refusal of a delete carry no field. The
  gate is off while the current model already fails the pass, so an edit of such a
  model is never locked out.

## Deliberately excluded

- **UI/QML types** — the structured editors, shared field components and the
  edit-session bridge are view/adapter concerns held in `crates/ui`; per the
  QML-is-view-only standard they carry no validation or apply logic, so they are
  not part of this code view. They appear in the C3 component view instead.
- **Persistence, DDL, sync and database ports** — editing is model-only by
  definition (spec non-goals; plan data changes). No `storageadapter`,
  `pgadapter` or `postgres` element appears in either the C3 or C4 view.
- **Snapshot and placement engine internals** — owned by ADR-011 and FR-003
  respectively; referenced through `CommitOutcome`, not redefined here.

## Reused platform names

The C3 view connects only to platform containers already in the naming registry —
`ui`, `app`, `core` and the actor `user` — using their canonical aliases and
labels verbatim. This feature introduces no new container, so the registry is
unchanged.
