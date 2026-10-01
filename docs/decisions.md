# Operator decisions that changed nothing

The register `AGENTS.md` "Operator decisions" names. A decision that changes
something is recorded in the commit that carries the change and does not appear
here. A decision that changes nothing — a KEEP, a deferral, a finding left
unscheduled — is recorded here, so that it can be read back without
reconstructing it from a transcript.

Entries are newest last. Each carries the six fields the constitution fixes, and
no shorter form:

- **Decision** — what was being decided, in one sentence.
- **How things stand** — the current state of fact.
- **Why they stand that way** — the reason they are as they are, not the reason
  to change them.
- **Recommendation** — KEEP or CHANGE, with exactly what changes.
- **Grade** — one word from the constitution's scale.
- **Where verified** — where the cause and the remedy were each verified at
  source, and by which pass.

An entry is written only after the gate has run. A finding whose cause and
remedy have not been verified by something other than the pass that produced
them is not a decision yet and does not belong here.

---

## `container-test-hang`

- **Decision** — whether to land a mechanism (a nextest slow-timeout/
  terminate-after policy) against the three Qt-backed, container-backed
  integration tests that never return from `QGuiApplication::exec()`
  after their import succeeds.
- **How things stand** — `crates/app/tests/end_to_end_smoke_integration.rs`,
  `diagram_layout_real_workspace_integration.rs`, and
  `diagram_layout_end_to_end_smoke_integration.rs` each spin up a real
  `postgres:17` container (`testcontainers`), drive a real import through
  `crates/app/src/bootstrap.rs`'s real composition, then call
  `bootstrap.app.pin_mut().exec()` — the real Qt event loop, exited only
  by a `Qt.quit()` the test's own QML wrapper must call once its
  assertions finish recording. Reproduced live: `end_to_end_smoke_integration`'s
  own test logs `import succeeded connection_id=2 schema_count=2 …` and
  then libtest itself reports `has been running for over 60 seconds` —
  `exec()` never returns once the import completes. Killing it under a
  bounded external timeout (`timeout 90 cargo test …`, this verification's
  own reproduction) left one orphaned `postgres:17` container behind,
  confirmed via `docker ps` before/after — the process never reached its
  own `Drop` before the external SIGTERM/SIGKILL. That container was left
  running, not removed; disposing of it is a host action outside this
  record's scope.
- **Why they stand that way** — all three files carry
  `#![cfg(feature = "postgres-integration-tests")]`
  (`end_to_end_smoke_integration.rs:95`,
  `diagram_layout_real_workspace_integration.rs:91`,
  `diagram_layout_end_to_end_smoke_integration.rs:151`), a feature
  `crates/app/Cargo.toml:39-51` and `crates/adapter-pg/Cargo.toml:17-20`
  both declare off by default specifically "so `cargo nextest run
  --workspace` never needs Docker" — confirmed live: neither
  `cargo nextest list -p app` nor a full `cargo nextest run --workspace`
  discovers or runs any test in these three files; `crates/app`'s other
  integration tests (`closed_workspace_integration.rs` and siblings) use
  no container at all, so they carry no such gate and run in a
  Docker-free `cargo nextest` pass by construction. No automated path in
  this repository — CI, the pre-push hook,
  or any documented command — ever passes
  `--features postgres-integration-tests`, so the hang is real but
  unreached by anything that runs unattended; it predates this repair
  cycle and is not a regression any change here introduced.
- **Recommendation** — KEEP. Nothing changes: no `.config/nextest.toml`,
  no per-test timeout, no scheduled investigation. A repo-default
  `slow-timeout` would mark every long-but-legitimate test slow
  (including the numeric performance-regression checks
  `docs/standards/TESTING.md:18` requires to run and fail loudly, which a
  blanket timeout would instead terminate); a `terminate-after` ends in
  SIGKILL, which — reproduced above — skips `testcontainers`' `Drop` and
  orphans the postgres container instead of cleaning it up, trading a
  hang nobody automated ever hits for a leak every future run of these
  opt-in tests would hit. Fixing the underlying hang (the QML wrapper's
  own missing `Qt.quit()` path) is real work, but it is not scoped to
  this gate and is not authorized here.
- **Grade** — minor.
- **Where verified** — cause (the hang itself, and that it starts only
  after import succeeds) verified live by direct reproduction
  (`timeout 90 cargo test -p app --features postgres-integration-tests
  --test end_to_end_smoke_integration`, this session, output captured);
  the feature-gate's off-by-default status and the resulting "no
  automated path reaches it" claim verified live via
  `cargo nextest list -p app` (three files absent) against a full
  `cargo nextest run --workspace` (2290/2290, none of the three among
  them) and by reading `crates/app/Cargo.toml:39-51`,
  `crates/adapter-pg/Cargo.toml:17-20`, and each test file's own
  `#![cfg(...)]` line; the proposed remedy's own cost (orphaned
  containers under `terminate-after`) verified live by the same
  reproduction, not asserted from the panel's finding alone.

---

## `data-type-qualification-scope`

- **Decision** — whether to add identifier-quoting composition to the
  model layer, or a `dataType` resolution pass at load, now that
  introspection connects with an empty `search_path` and every non-
  `pg_catalog` type arrives schema-qualified in `dataType` (ADR-008's
  new posture sentence).
- **How things stand** — `crates/core/src/editing/rename/checks.rs`'s
  `retarget_data_type` already refuses, rather than composes, a schema
  rename whose new schema name is not `is_bare_identifier`
  (`checks.rs:309-339`), backed by a 164-entry `NEEDS_QUOTING` table
  sourced from PostgreSQL's own `catcode <> 'U'` keyword list
  (`checks.rs:495-670`) and its own test
  (`bare_identifier_accepts_only_what_format_type_would_leave_unquoted`,
  `checks.rs:975-995`). `crates/core/src/project/semantic.rs` has no
  `dataType` resolution pass at all — confirmed live, its only
  `resolve`-shaped machinery is the existing foreign-key/reference
  validation (`semantic.rs:243-281`), which never touches `dataType`.
  `docs/reference/model-files.md`'s own "References between entities"
  section confirms `dataType` is not reference-shaped: `DataType`
  carries no `external` flag the way `Reference` does.
- **Why they stand that way** — Inverting the refusal into a
  composition rule would promote `NEEDS_QUOTING` from a refuse-list
  into a write-list: an entry this project's table is missing (a
  keyword a later PostgreSQL major adds, or a plain omission) would
  then silently compose a corrupt, unquoted `dataType` instead of
  refusing the rename with a message — worse than today's spurious
  refusal. A `dataType` resolution pass at load would need a rule
  stricter than "a qualified reference must resolve" to be useful, and
  every such rule false-positives on a legitimate partial-schema
  import — a `dataType` naming a schema the user deliberately did not
  select is exactly the case `Reference::external` exists to mark, and
  `DataType` has no equivalent flag for a resolution pass to consult.
- **Recommendation** — KEEP, both: no identifier-quoting composition in
  `crates/core/src/editing/rename/checks.rs`; no `dataType` resolution
  pass in `crates/core/src/project/semantic.rs`. This KEEP corrects a
  premise it would otherwise be argued on: "the editing layer is
  solely responsible for `dataType`'s shape" is false as things stand
  today — the editing layer itself composes and offers unquoted,
  unvalidated qualified `dataType` strings, from
  `crates/ui/src/edit_session_state.rs:857-867`'s `data_types()`
  (`format!("{schema_name}.{}", …)`) into
  `crates/ui/qml/ArgumentEditor.qml:71`'s type picker, and neither call
  site is scheduled to change. The security-surface category this KEEP
  would otherwise engage is not live today only because no DDL emitter
  exists yet to splice `dataType` into SQL applied to a live database;
  it engages the moment `specs/ddl-generation/tasks.md` tasks 10–14
  land.
- **Grade** — minor.
- **Where verified** — the refusal and its keyword table verified live
  at `crates/core/src/editing/rename/checks.rs:297-339,495-670` and its
  own test module; the absence of a `dataType` resolution pass verified
  live via `grep -n "dataType\|data_type\|resolve"
  crates/core/src/project/semantic.rs` (no hits outside the existing
  foreign-key/reference machinery); the editing-layer premise
  correction verified live by reading
  `crates/ui/src/edit_session_state.rs:849-871` and
  `crates/ui/qml/ArgumentEditor.qml:55-90` directly, this session.

---

## `partitionkey-empty-residue`

- **Decision** — whether the last-entry residue of the operator's
  column-delete ruling — stripping a deleted column's name out of the
  `partitionKey` it names, per candidate (c), leaves a partitioned parent
  declaring `partitionStrategy` over an empty `partitionKey` when that
  column was the key's sole entry — needs its own guard now, beyond
  implementing (c) itself.
- **How things stand** — `crates/core/src/editing/impact.rs`'s
  `reconstruct_table_without` now calls `reconstruct_partitioning`
  (`impact.rs:664,683-704`), which filters the dropped column's name out
  of `Partitioning::key()` and passes `Partitioning::strategy()` through
  unchanged, including when the filtered key is left empty — regression
  tests pin both the multi-entry case (`cascade_of_a_column_named_in_a_multi_entry_partition_key_strips_only_that_entry`,
  `impact.rs:3007-3049`) and the sole-entry case
  (`cascade_of_the_sole_partition_key_column_leaves_the_strategy_with_an_empty_key`,
  `impact.rs:3051-3093`), each round-tripping through undo/redo. A set
  strategy over an empty key is not a shape this change introduces: it was
  already writable, loadable, and schema-valid, by two routes that predate
  it. Writable — the partition editor's remove-key control has no floor
  (`crates/ui/src/edit_session_state.rs:1982-1988`'s `remove_partition_key`
  removes down to zero entries with nothing to stop it, and the draft
  builder that turns the edited fields into a `Partitioning` carries the
  key straight through with no emptiness check,
  `edit_session_state.rs:5713-5718`), and reverse engineering's own
  `to_partitioning` reports an empty key, strategy still set, whenever it
  cannot parse the catalog's partition-key clause
  (`crates/adapter-pg/src/introspection/tables.rs:481-515`, the `None =>`
  arm at `tables.rs:505-513`, with its own `tracing::warn!` saying so).
  Loadable — `crates/core/src/project/model_file.rs`'s `table_from_read`
  accepts any `key` length on the `(Some(strategy), Some(key))` arm
  (`model_file.rs:1426-1430`); no length check exists on that arm. Schema-
  valid — `docs/reference/model-file.schema.json:463`'s `partitionKey`
  schema (`{ "type": ["array", "null"], "items": { "type": "string" } }`)
  carries no `minItems`, so an empty array already validates.
- **Why they stand that way** — three narrower fixes were named and
  verified, then rejected on their own merit, not on cost. Clearing
  `partitionStrategy` alongside the emptied key was rejected because the
  semantic reader's only partitioning-adjacent check is that a
  `partitionOf` target exists (`crates/core/src/project/semantic.rs:643-653`'s
  `validate_reference` on `table.partition_of()`) — it never checks that
  the target itself is still partitioned, so clearing the parent's
  strategy would relocate an invalid shape one level out, into any child
  partition still claiming membership of a now-unpartitioned table; it
  would also destroy the user's own partitioning declaration on a path
  commit `b0aa13c` (`fix(editing): disclose exactly what a delete
  destroys`) established discloses exactly what it destroys — the delete-
  impact dialog labels every row by a fixed `EntityKind` switch
  (`crates/ui/qml/DeleteImpactDialog.qml:27-63`) with no case for "a
  declaration was cleared". Refusing the delete in the last-entry case was
  rejected because it is the candidate the operator did not choose,
  narrowed to one case, and `ImpactReport` has no channel for it to land
  in — `analyze`/`cascade` report `dependents` and `external` only
  (`impact.rs:173-216`), no blocked-entity list, and `columns::collect`
  does not even walk `partitionKey` for a column target
  (`crates/core/src/editing/impact/columns.rs`), so a column named only in
  a partition key produces no dependent entry today, refusal or otherwise.
  Moving the loader's emptiness guard onto the `(Some, Some)` arm was
  rejected because it would make unloadable a shape the shipped editor can
  already write (above) and the JSON Schema already accepts (above) —
  the defect, if any, is upstream of the loader, not in it. The residue
  also does not stand alone: `partitionKey` carries two further,
  identically unguarded shapes — a blank-string entry (the JSON Schema's
  `items` carries no `minLength`, and `semantic.rs` performs no
  `partitionKey` validation at all, confirmed live via `grep -n
  "partitionKey\|partition_key" crates/core/src/project/semantic.rs`,
  zero hits) and an entry naming a column the table does not have (the
  same absence of validation) — so a fix scoped only to emptiness would
  close one of three open doors, not the family.
- **Recommendation** — KEEP: implement candidate (c) exactly (done, above)
  and accept the empty-key residue rather than guard it here. The place
  that must actually reject or report all three unguarded `partitionKey`
  shapes — empty, blank-entry, nonexistent-column — is the DDL emitter
  that renders `CREATE TABLE ... PARTITION BY`, not yet built
  (`specs/ddl-generation/tasks.md:22`'s task 13, "Core emitters (CREATE):
  sequences, enums, domains, composites, extensions, partitions, RLS
  policies"). This is recorded as a constraint that task must satisfy
  when it lands, not as new, separately scheduled work.
- **Grade** — minor; none of the constitution's four reserved axes
  (a substantive AGENTS.md amendment, money, undecided product behavior,
  the security surface) is engaged.
- **Where verified** — the fix and its regression coverage verified live
  by editing `crates/core/src/editing/impact.rs` and running
  `cargo nextest run -p pg-schema-core -E 'test(partition_key)'`, red
  against the unpatched `reconstruct_table_without` (both new behavioral
  tests failing) then green after the patch, this session. Every "how
  things stand" and "why" citation above was read directly from its named
  file and line range this session — the panel's claims were treated as
  claims, not facts, until confirmed at source, per
  `docs/standards/VERIFICATION.md` principle 1 and AGENTS.md's "verify
  the CAUSE and the REMEDY at source... by something other than the pass
  that produced them."

## `partition-key-delete-disclosure`

- **Decision** — whether `columns::collect` should report a column's own
  partitioned table as a dependent, so the delete dialog discloses the
  `partitionKey` entry that `reconstruct_partitioning` strips, or whether
  that disclosure waits for the column-delete surface FR-005 requires and
  the application does not yet have.
- **How things stand** — the mechanism is as described: the column-dependent
  walk in `crates/core/src/editing/impact/columns.rs` reads constraints,
  incoming foreign keys, indexes, triggers and RLS policies, and never
  `table.partitioning()`, so a column named only in its own table's
  partition key yields an empty dependent list while the cascade strips the
  key anyway. Its reachability is not: no shipped surface can invoke a
  column *delete*. The entity tree offers Delete for nine top-level kinds and
  `RowKind` carries no column row; the diagram offers table, view and
  materialized view. The dialog with an empty list is therefore something no
  user can open against a column target — the path exists for the bridge and
  for Rust tests. This is true of the delete operation specifically and
  stays true after operator ruling D1: the table editor's Remove-column
  button removes a column through a plain `EditOperation::Update`, never
  through `EditOperation::Delete`/`cascade` — a different code path this
  walk is never consulted from — so a user-reachable *column removal* now
  exists without making this entry's *column delete* premise false. D1
  gates that Update path with its own, separate check
  (`crates/core/src/editing/validation/contradictions.rs`'s
  `check_incoming_references`) against two unrelated dependency families —
  an incoming foreign key and a sequence's `ownedBy` — neither of which is
  the `partitionKey` case this entry is about; the residue this entry KEEPs
  (an empty dependent list, an unstripped disclosure gap) is unaffected and
  unclosed by that ruling.
- **Why they stand that way** — every row the walk emits goes through one
  closure that hardcodes `EntityRef::with_parent_table`, so by construction
  it can emit only table-scoped siblings of the deleted column, never the
  column's own container. The container is what the strip mutates. The walk
  was widened twice in this cycle, each time to a sibling shape the closure
  could already express, which is why a parent-table row was never reached.
- **Recommendation** — KEEP. Do not add the partition-key branch now. The
  disclosure becomes work in the same stage that lands a column-delete
  control, because the row's label and its wording can only be chosen
  together with the surface that opens the dialog. Recorded with that
  condition so a later session inherits the reason rather than re-deriving
  it. Three traps the panel verified, for whoever lands it: reusing
  `DependencyKind::Partition` would emit a row byte-identical to a genuine
  child-partition removal, because a table may be both a partition and
  partitioned; a `Table` dependent pushed through the ordinary path is
  removed and cascaded through rather than disclosed, so the branch must
  precede the dedupe and touch neither the removal set nor the frontier;
  and the validity property test fails a surviving `Table` dependent, so its
  filter must key on the dependency kind rather than on the entity kind.
- **Grade** — major, on the undecided-product-behavior axis. Ruled KEEP by
  the operator.
- **Where verified** — `od-gate` panel, three adversarial lenses and a
  critic. Cause traced at source through `impact/columns.rs` in full,
  `impact.rs`'s `reconstruct_partitioning` and `transitive_impact`,
  `catalog.rs`'s rejection of `Table` in `with_parent_table`,
  `model/table.rs` on partitioning and membership being combinable,
  `workspace_model_state.rs`'s nine tree kinds, `EntityEditorHost.qml`'s
  three diagram kinds, and `proptest_validity.rs`'s survived-cascade
  assertion. The panel states plainly that it ran no build and no test —
  it is read-only and the sandbox denies writes — so every verdict in it is
  a source trace rather than a compiled result, and is recorded here as
  such.

## `partition-column-delete-cascade`

- **Decision** — whether the column-delete cascade should reach the
  same-named column, and its dependents, on every partition of a partitioned
  parent, as PostgreSQL's `DROP COLUMN` does, or whether today's behavior is
  kept until a column-delete surface exists.
- **How things stand** — `columns::collect`
  (`crates/core/src/editing/impact/columns.rs:26-123`) computes `local` per
  table and never reads `partition_of()`. Deleting a partitioned parent's
  column through the bridge or a Rust test removes it from the parent only;
  every partition keeps the column and its partition-local CHECKs, indexes
  and policies. The project saves and reloads, because the reader checks only
  that `partitionOf` names an existing table (`semantic.rs:646-654`). A
  partition-direct column delete is accepted where PostgreSQL 17 refuses it
  ("cannot drop inherited column"); `ImpactReport` has no refusal channel
  (`impact.rs:162-178`). No shipped surface invokes a column delete (see
  `partition-key-delete-disclosure`). The table editor's Remove-column button
  is a plain `EditOperation::Update` and diverges identically, under the
  operator's ruling D1 (`909e373`: "Those two families and no others"). Import
  keeps each partition's full column set (`tables.rs:165-190`), and
  `fixtures/acme.sql:147-161` partitions `sales.orders` three ways. Nothing
  consumes the diverged model yet: `ddl-generation` tasks 5 and 13 and
  `live-sync` are unchecked.
- **Why they stand that way** — the walk covers the families the repair plan
  enumerated, widened by the operator's rulings only to same-table families
  (`5d86026`, `909e373`, `ad5a0c7`). The model carries no inherited-versus-
  local column distinction. `specs/model-editing/spec.md:43` and `:75`
  ("cascades consistently") concern dependents of a deleted entity and never
  name a partition's column set; a partition keeping its own copy is not a
  dangling reference.
- **Recommendation** — KEEP, and record the constraint. `ddl-generation`
  (tasks 5 and 13) and `live-sync` must not assume a partition's column set
  equals its parent's, in either direction. The cascade becomes work in the
  same stage that lands a column-delete control, the condition
  `partition-key-delete-disclosure` already carries, because the dialog rows
  it would add can only be worded together with the surface that opens them.
  Refused remedies: refusing a parent delete while partitions exist; refusing
  the partition-direct delete; adding an `attislocal` field to the model-file
  shape, a published file-format change that this entry does not size and that
  is outside its scope. The CHANGE design, for
  whoever lands the control, is one branch in `columns::collect` outside the
  `if local` block: a table whose non-external `partitionOf` equals the
  target's parent and which has a same-named column contributes that column
  as a dependent, and the shared transitive walk recurses. It needs a
  partition-forest strategy in `proptest_validity.rs`, which does not exist.
  Reaching a partition's column is an `EntityKind::Column` row, so
  `DependencyKind::Partition` is not byte-identical to a partition removal
  here, and is not a trap in this design. Choosing CHANGE, when the control
  exists, is the operator's by weight: it adds dialog rows and wording, and
  the Grade below places it at major, above `moderate`.
- **Grade** — minor, weighing what KEEP changes: one register entry and no
  code. The CHANGE alternative would be major.
- **Where verified** — `od-gate` panel, three lenses and a critic. Cause read
  at source in `columns.rs`, `semantic.rs:643-654`, `tables.rs:165-190`,
  `impact.rs:126-139,262-305`, `proptest_validity.rs` (no partition
  strategy) and the `QML` callers of `openDelete`. PostgreSQL 17's refusal of
  a partition-direct drop rests on a disposable-container run recorded in the
  re-verification and on recall, and is not driven by this record; the
  recursion of `ATTACH`-created partitions is recalled, not driven. The panel
  ran no build and no test, so every verdict is a source trace.

## `partition-key-expression-entry-on-column-delete`

- **Decision** — whether a column delete should also strip a `partitionKey`
  expression entry that names the deleted column, such as
  `date_trunc('day'::text, created)`, given that operator ruling (c)
  (`ad5a0c7`) covers only "the column's entry".
- **How things stand** — `reconstruct_partitioning`
  (`crates/core/src/editing/impact.rs:693-712`) filters by exact string
  equality on the entry, so an expression entry that contains the column's
  name is kept and the strategy is passed through unchanged. The model still
  reloads, because the reader does no `partitionKey` validation. The delete
  dialog says nothing about the key (`partition-key-delete-disclosure`). No
  user can reach the path today: the entity tree has no column row, and the
  table editor's Remove-column button is a plain update that never calls the
  cascade. It surfaces only when the `ddl-generation` `CREATE TABLE ... PARTITION
  BY` emitter (task 13) renders the stale expression, or when a server rejects
  it with a missing-column error.
- **Why they stand that way** — ruling (c) says to strip "the column's entry
  from the key", and the implementation applies that literally. Matching an
  expression entry needs a fail-closed tokenizer variant, because
  `references_column` (`rename/checks.rs:414-416`) is fail-open, and it would
  act inside a mutation the dialog does not disclose. The shape extends the
  `partitionkey-empty-residue` family (an empty, blank or nonexistent-column
  entry) with a fourth, expression-shaped entry: it is not already inside it.
- **Recommendation** — KEEP. The constraint `partitionkey-empty-residue`
  routes to `ddl-generation` task 13 widens to cover expression entries that
  name a column the table does not have: the emitter must either tokenise the
  expression text or defer to the server's error. Revisit in the stage that
  lands a column-delete control, per `partition-key-delete-disclosure`. The
  preserved CHANGE design is a fail-closed sibling of `references_column` in
  `rename/checks.rs` used by the strip. Graded by what it changes, that CHANGE
  is moderate: one new fail-closed function and one strip branch in two
  production files, with tests, and no dialog row, no format change and no
  spec exception. Choosing it alone is therefore the session's. Choosing it
  together with the dialog disclosure that `partition-key-delete-disclosure`
  carries, which that entry grades major, is the operator's by weight, and
  the strip is a new strip inside a mutation the dialog does not disclose
  until that disclosure lands. PostgreSQL's refusal to drop any
  partition-key column is recalled from its source, not driven.
- **Grade** — minor. No reserved category is engaged: the recommendation
  changes no shipped behavior, and the sibling KEEP
  `partitionkey-empty-residue` carries the same grade for the same family.
- **Where verified** — `od-gate` panel, three lenses and a critic. Cause read
  at `impact.rs:677-714` and `rename/checks.rs:412-416`; scope read in full
  from `partitionkey-empty-residue` and `partition-key-delete-disclosure`;
  the `ddl-generation` task 13 checkbox read in
  `specs/ddl-generation/tasks.md`. The panel ran no build and no test, so
  every verdict is a source trace.
