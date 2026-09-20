# C4 code-level analysis — Undo history

Companion to `undo-history-c3.puml` and `undo-history-c4.puml`. It records what the
code-level view captures, why it stops where it does, and how every element traces
to the spec set. It carries no PlantUML.

## Scope and levels

- **Scope:** feature (`specs/undo-history/`).
- **Language:** English (source corpus is English).
- **Generated:** C3 Component (`undo-history-c3.puml`) and C4 Code
  (`undo-history-c4.puml`).
- **C1 / C2:** skipped — a platform model already exists
  (`docs/c4/platform/platform-c1.puml`, `platform-c2.puml`,
  `naming-registry.md`). The C3 connects to platform containers by their canonical
  registry aliases.
- **C4 Code:** generated. `plan.md` fixes a concrete, generic data structure — a
  capped `History<T>` with a cursor, `push` / `undo` / `redo` / `reset_to_baseline` /
  `replace_current` and `can_undo` / `can_redo`, a named capacity constant (default
  100), values-not-deltas storage, and version-stamped paired state — so a code view
  depicts real code-level detail rather than inventing it.

## Container zoomed (C3)

The C3 view zooms into three platform containers this feature touches:

- **`core`** (`crates/core`) — the pure history module. `History (generic)` owns the
  capped stack and cursor; `Paired Snapshot` is the one entry pairing model version
  with layout version, restored atomically; `History Reset` clears and re-baselines
  on a successful sync (ADR-011); `Version Stamps` are the per-aggregate stamps that
  make change detection a diff.
- **`ui`** (`crates/ui`) — `Undo/Redo Bridge` (cxx-qt QObject exposing
  can-undo / can-redo and the invokables), `Edit Menu & Shortcuts` (the Undo/Redo
  entries and Ctrl+Z / Ctrl+Shift+Z bound to the bridge, labels from i18n keys,
  deferring to a focused text-editing control), and `Stamp-Diffing View-Models`
  (emit changes only for aggregates whose stamps differ).
- **`app`** (`crates/app`) — `Workspace Composition` instantiates the generic
  `History` with the paired snapshot type and wires it in; because the container is
  generic, that instantiation is a type argument, not new history code.

## Code elements and their sources

- **`History<T>`** — the generic capped stack plus cursor: `entries: Vec<T>` and a
  `cursor`, with `new` / `default`, `len` / `is_empty` / `current`, `push`, `undo`,
  `redo`, `can_undo` / `can_redo`, `reset_to_baseline` and `replace_current` (plan,
  technical approach; spec, "History stack"). The struct itself carries no trait bound; it derives
  `Clone`, which reflects ADR-011's delegated memory-strategy procedure — implement
  over plain `Clone` first, and only switch the paired state's collections to the
  `im` crate if the benchmark crosses the 5 ms / 200 MB thresholds, a change
  internal to the state type that leaves `History<T>` untouched (plan, technical
  approach).
- **`DEFAULT_CAPACITY = 100`** — the capacity as a single named constant, default
  100; a `push` beyond it evicts the oldest entry (spec, "History stack"; plan,
  technical approach).
- **`WorkspaceState`** — the paired state, the type argument `T` the workspace
  supplies once reverse engineering introduces the real version types.
  `History<WorkspaceState>` is what the workspace composition instantiates. It pairs
  a `model: ModelVersion` field with a `layout: LayoutVersion` field so a restore
  swaps both atomically — one value, one entry (spec, "Paired atomic restoration";
  plan, technical approach). Its `changed_since` returns a `WorkspaceStateDiff`.
- **`WorkspaceStateDiff`** — the result of `WorkspaceState::changed_since`: two
  independent `BTreeSet<AggregateId>` fields (`model`, `layout`) naming the
  aggregates that differ between the outgoing and incoming states — the input the
  task-5 UI bridge turns into targeted change signals (spec, "Change-detection
  bridge"; plan, technical approach).
- **`AggregateVersion`** — a version's stamped aggregates
  (`stamps: BTreeMap<AggregateId, Stamp>`) with `new`, `set`, `stamp_of` and
  `changed_since(previous) -> BTreeSet<AggregateId>`. `changed_since` is the stamp
  convention's operational definition of "differs" — a pure stamp-equality check
  (spec, "Change-detection bridge"; plan, technical approach).
- **`Stamp`** — a monotonically increasing per-aggregate version stamp, an
  immutable newtype over `u64` (`Copy`): `INITIAL`, `new`, `value`, and `next(self)
  -> Self`, which returns a strictly greater stamp. Advancement is by producing a
  new value via `next`, never by mutating in place (spec, "Change-detection bridge";
  plan, technical approach).
- **`AggregateId`** — the opaque aggregate identity keying a version's stamps, a
  newtype over `String` (`new`, `as_str`). A placeholder for whatever identity the
  real model (tables, views, functions) and layout (nodes, edges) end up using
  (plan, technical approach).
- **`ModelVersion` / `LayoutVersion`** — newtype wrappers over `AggregateVersion`
  that share its diffing logic, each with the same `new` / `set` / `stamp_of` /
  `changed_since` surface. Their internal aggregate fields are deliberately not
  enumerated: the plan states they are introduced later by reverse engineering and
  diagram layout, so they are modelled as stamp-bearing seams over the shared
  `AggregateVersion` rather than a fabricated field list.

## Deliberately excluded

- **Persistence of any kind** — history is session-local and never serialized
  (spec non-goals; plan data changes). No `storageadapter`, `configadapter`,
  `filesystem`, `configdir`, `pgadapter` or `postgres` element appears in either
  view.
- **Applied-DDL revert and delta / per-field undo** — excluded by ADR-011 and the
  spec non-goals; entries are whole paired versions and a sync is reverted only by
  another sync.
- **Text-cursor-level undo** inside a focused text field — owned by Qt's built-in
  editing undo (spec non-goals); the C3 records only that the shortcut handler
  defers to the focused control.
- **Consumer commit logic** — model-editing commits one snapshot per confirmed
  edit, diagram-layout snapshots moves, live-sync calls reset on successful apply,
  project-save-load derives dirty state from the version pointers. Those live in the
  consumer features; this feature defines the depth cap and the stamp convention and
  is consumed, never re-implemented (spec, "Backing decisions"; plan, contracts).

## Reused platform names

The C3 connects only to platform containers already in the naming registry — `app`,
`ui`, `core` and the actor `user` — using their canonical aliases and labels
verbatim. This feature introduces no new container and no external system, so the
registry is unchanged.

## Backing decisions

- ADR-011 — snapshot undo/redo with reset-on-sync: the decision this feature
  implements; it delegates the capped depth, the pairing, the change-detection
  convention and the `im`-vs-`Clone` procedure here.
- ADR-003 — hexagonal architecture: the history is pure `core`; `ui` and consumers
  reach it through the bridge and the composition, holding no history logic.
- ADR-005 / ADR-002 — Qt Quick/QML surface via cxx-qt: the Edit-menu entries,
  shortcuts and the bridge QObject.
- ADR-009 — sync is the reset point: the reset operation fires on successful apply
  only.

## Traceability

Every element traces to `specs/undo-history/spec.md`, `specs/undo-history/plan.md`,
the cited ADRs, or the platform naming registry. Non-goals (disk persistence,
undoing applied DDL, delta granularity, text-field undo) are absent by design.
