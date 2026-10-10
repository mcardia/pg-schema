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

## `rename-and-delete-tokenizer-class`

- **Decision** — whether to schedule a repair of the places where the shared
  SQL-text tokenizer diverges from PostgreSQL's lexer, or to leave them
  unscheduled.
- **How things stand** — `identifiers`
  (`crates/core/src/editing/rename/checks.rs:785-901`) feeds three consumers:
  `Rename::sql`'s refusal scan, `references_column` (`:438-440`; the column
  delete's sibling, index, trigger and policy walk) and
  `references_sequence_default` over `regclass_context` (`:410-434`; the
  sequence delete's default detach). Six divergences are recorded.
  (1) Unquoted identifiers fold with Unicode `to_lowercase` (`:894`);
  PostgreSQL in a UTF-8 database folds ASCII only. A hand-typed unquoted
  `Ärea` naming the column `"Ärea"` is not detected, so a rename is accepted
  and a delete leaves the text dangling, and unquoted `Ärea` is matched
  against `"ärea"`. (2) Punctuation is emitted as one-character tokens
  (`:896`) and `references_column` matches any token equal to the column
  name, so a column named `.`, `(`, `>` or `new` is reported against
  unrelated expressions. (3) Type and function-name tokens match the deleted
  column: deleting a column named `date`, `text`, `length`, `name`, `now`,
  `lower` or `integer` removes sibling defaults and CHECKs that only use that
  type or function, where PostgreSQL 17 keeps them (`DROP COLUMN "date"` keeps
  `DEFAULT '2020-01-01'::date`). The dialog lists the siblings and undo
  restores them. (4) `regclass_context` accepts `to_regclass` (`:415`) and
  any literal that directly follows `nextval(`, so
  `COALESCE(((to_regclass('s.q'::text))::oid)::bigint, (0)::bigint)`, which
  is the form PostgreSQL itself deparses, and `nextval('s.q'::text)` are
  reported and cleared on a sequence delete although PostgreSQL records no
  dependency for them. (5) The hand-typed regclass spellings
  `nextval(('s.q')::regclass)`, `nextval(('s.q'))` and
  `nextval(regclass 's.q')` are not recognised, so the sequence delete
  neither reports nor clears a default PostgreSQL does depend on, and the
  default is left naming a removed sequence; PostgreSQL deparses all three to
  `'s.q'::regclass`, so only hand-typed text reaches this. (6) `U&"..."`
  identifiers and numeric escapes are not decoded: `identifiers` has no
  branch for them.
- **Why they stand that way** — the tokenizer serves rename
  detection, where an over-approximation is safe: a false "may mention"
  refuses and never corrupts. The column-delete walk (operator ruling D2,
  `909e373`) and the sequence-delete detach reuse it, and `909e373` accepted
  its fail-open only for text the tokenizer cannot read. Imported expressions
  are PostgreSQL's deparser output, which quotes non-ASCII names, qualifies
  every object and normalises regclass constants, so divergences (1), (5) and
  (6) need hand-typed text, and (2) needs an exotic column name. Divergences
  (2) to (4) over-report, which the dialog discloses and undo reverses;
  (1), (5) and (6) leave stale text.
- **Recommendation** — KEEP. Nothing changes. The validators group the
  regclass items and the case fold as one question to decide once, not shape
  by shape: whether the detach predicate follows PostgreSQL's parse-time
  regclass-constant rule and whether unquoted identifiers fold ASCII only.
  A change to the shared tokenizer reaches all three consumers, so a proposal
  to schedule one gets its own graded decision; this entry grades none.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification units `editing-rename` (D6),
  `editing-column` (D-5, D-6, D-7) and `editing-sequence` (D2, D3 and both
  missed items). Each reviewer finding was reproduced by its validator on
  inputs the reviewer did not use, and PostgreSQL's behavior was read from a
  disposable PostgreSQL 17 container (unquoted `Ärea` resolves to `"Ärea"` and
  `ärea` is rejected; `DROP SEQUENCE` succeeds for the `to_regclass` and
  `::text` defaults and fails for the three hand-typed spellings). The causes
  were re-read at the lines cited above. The deferral has no remedy to
  verify.

## `malformed-sql-rename-lockout`

- **Decision** — whether to schedule a repair of the refusal that malformed
  SQL text anywhere in the model causes for every table, column and schema
  rename, or to leave it unscheduled.
- **How things stand** — `Rename::sql` returns "possible dependency" when
  `identifiers` cannot read the text (`rename/checks.rs:370-372`), and
  `references_column` does the same (`:438-440`, documented at `:436-437`).
  `identifiers` returns `None` on an unterminated string, quoted identifier,
  block comment or dollar quote (`:815`, `:827`, `:830`, `:859`, `:874`).
  Validation accepts malformed SQL because the model has no SQL parser, so
  one hand-typed CHECK with an unterminated literal in one table refuses
  every table, column and schema rename whose detection lists are non-empty,
  wherever the rename is; the refusal names the unrelated constraint
  (`Unsupported("kB", "expression")` in the validator's probe).
  A `partitionKey` typed as free text with an unbalanced quote reaches the
  same lockout without any rename. The committed driven matrices of the
  schema-rename detection pin the lockout as expected behavior.
- **Why they stand that way** — a rename that cannot read an expression
  cannot rule out that it names the renamed object, so it refuses. This is
  the lockout class that `909e373` kept out of the column-removal guard,
  because one unparseable check would otherwise block every removal on its
  table with no in-app way to remove the blocker; the rename scan applies the
  same conservative reading model-wide, and the model has no way to repair or
  reject the malformed text at authoring time.
- **Recommendation** — KEEP. Nothing changes. Scheduling a repair would
  change the refusal set of every rename (the change that widened the
  schema-rename refusal set was itself graded `moderate`). This entry does
  not grade it: a proposal to schedule it gets its own graded decision.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `editing-rename`, validator
  missed item 1, probe `v12` (rename of `q.other_t` and of its column refused
  by the malformed CHECK in `p.bad`, driven); the unbalanced `partitionKey`
  route driven in the same unit (finding D3). Cause re-read at
  `rename/checks.rs:360-372` and `:436-440`. The deferral has no remedy to
  verify.

## `rename-rewrite-coverage`

- **Decision** — whether to schedule tests for the rename rewrite branches
  that no test pins, and a repair for the precise refusal of a quoted
  partition-key column's rename, or to leave both unscheduled.
- **How things stand** — three rewrite branches in `crates/core/src/editing/
  rename.rs` have no test that fails when they break: the foreign key's
  `ON DELETE SET NULL` and `SET DEFAULT` column list (`:499-508`), the
  primary-key and unique `INCLUDE` list (`:476-482`) and the index `INCLUDE`
  list (`:658`). Removing all three leaves the whole `pg-schema-core` suite
  green; the code handles each correctly, as the reviewer's driven range
  shows. The `dependencies` rewrite
  of views and materialized views (`:336-338`, `:359-361`) is dead code:
  `dependent` (`rename/checks.rs:278`) refuses first whenever a dependency
  name would change, so the mapping is always the identity. Separately, a
  partition-key column whose entry is quoted, which is how import stores a
  name that needs quoting, cannot be renamed: the entry is not an exact raw
  name, so the `None => affected(key)` arm (`rename/checks.rs:170-191`)
  refuses it as `UnsupportedRename partitionKey[i]`. The refusal is precise
  and fail-closed, and asymmetric with bare entries, which are rewritten.
- **Why they stand that way** — the rewrite tests cover the local
  constraint and index families the plan named, and these three sub-lists are
  protected only by a driven range, not by a committed test; the dead branch
  cannot be tested because the refusal in front of it is the contract. Import keeps
  `pg_get_partkeydef` text verbatim, and the rename rewrites only an entry
  that equals the column's raw name; unquoting a quoted entry is a second
  parser the editor does not have.
- **Recommendation** — KEEP. Nothing changes. A test for each branch, the
  removal of the dead mapping and the unquoting of a quoted entry are each
  separate work that gets its own graded decision when proposed.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `editing-rename`, D7 (mutation
  runs by the reviewer, repeated by the validator with all three branches
  removed at once against the whole core suite, 1,223 tests in that run,
  `git diff` empty afterwards) and D9 (driven: renaming
  `"Region"` to `region2` is refused on `partitionKey[0]`). Causes re-read at
  the lines cited above. The deferral has no remedy to verify.

## `column-delete-dependents-not-reported`

- **Decision** — whether to leave unscheduled the repair that would make a
  column delete report and remove the dependents PostgreSQL's
  `DROP COLUMN ... CASCADE` removes and the model does not. This entry
  decides only that deferral; whether to schedule the repair stays open as a
  separate decision, the operator's by weight at the grade stated below.
- **How things stand** — three dependents are missed. (1) A view or
  materialized view whose definition selects the deleted column is neither
  listed nor removed: a view's `dependencies` are relation-level references
  (`docs/reference/model-files.md:911`), so
  `crates/core/src/editing/impact/columns.rs` has no column-level edge for
  it. (2) An RLS policy on another table whose subquery reads the deleted
  column is neither listed nor removed: the policy loop runs only for the
  deleted column's own table (`columns.rs:28`, `:59`, `:84`). (3) Deleting a
  column that appears only in a primary-key or unique `INCLUDE` list removes
  that constraint but keeps the incoming foreign keys that rely on its index,
  because `target_lookup_keys` returns no key for a `Constraint`
  (`impact.rs:1342-1349`), so a removed constraint has no dependents; the
  project still loads and a direct constraint delete has the same gap.
  PostgreSQL 17 refuses each `DROP COLUMN` without `CASCADE` and drops the
  view, the policy and the foreign key with it. No shipped surface invokes a
  column delete (`partition-key-delete-disclosure`); the bridge and Rust
  callers reach it.
- **Why they stand that way** — the walk covers the families the repair plan
  enumerated and the operator's rulings (`5d86026`, `909e373`, `ad5a0c7`)
  widened only to same-table families; a view's column use is SQL text with
  no structured edge, and the loader does not require one.
- **Recommendation** — KEEP the deferral. Nothing changes, and this entry
  schedules nothing: whether to schedule the repair is not decided here and
  stays open as the operator's decision at grade major (below). What a column
  delete removes, and what its dialog lists, is user-visible.
- **Grade** — low for the deferral, because nothing changes. Scheduling the
  repair is graded major and is the operator's by weight, on the register's
  own grade for the sibling change in `partition-column-delete-cascade`: a
  repair that adds dependents to a column delete's dialog has that reach,
  which is above `moderate`.
- **Where verified** — re-verification unit `editing-column` (D-8, missed
  items 2 and 3). The validator drove the view case (`SELECT orders.id AS x
  FROM sales.orders` absent from the report after the delete) and confirmed
  each PostgreSQL 17 behavior in a disposable container (`DROP COLUMN`
  refused with `constraint fk_u ... depends on index orders_pk` and
  `policy p_docs ... depends on column name`, dropped on `CASCADE`). Causes
  re-read at the lines cited above. The deferral has no remedy to verify.

## `delete-coverage-gaps`

- **Decision** — whether to schedule the tests the delete cascade lacks, or
  to leave them unscheduled.
- **How things stand** — (1) No test pins `analyze` equalling `cascade` over a
  chain of removed siblings: a mutant that makes `analyze` follow one hop
  fails only `analyze_discloses_the_same_transitive_closure_cascade_removes_
  and_undo_restores_it`, the view-chain test. (2) No service-level test
  deletes a compound incoming foreign key through `EditOperationService` with
  undo; the compound test drives `analyze` and `cascade` directly. (3) In
  `sequence_defaults::collect` (`impact/sequence_defaults.rs:32-37`), passing
  the sequence's schema instead of the column's schema as the unqualified-name
  scope survives the whole `pg-schema-core` suite, and no committed table, column or schema delete test carries a
  cross-schema `nextval` default; `proptest_validity` generates no sequences.
  Its only effect is an over-report for an unqualified regclass literal,
  which introspection under an empty `search_path` never produces.
- **Why they stand that way** — `analyze` and `cascade` share one walk
  (`transitive_impact`) and undo restores a whole snapshot, so a divergence
  would still be caught by the view-chain test; the two scope computations
  agree for every default introspection can write.
- **Recommendation** — KEEP. Nothing changes. Each missing test is separate
  work that gets its own graded decision when proposed.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification units `editing-column` (D-10: mutation
  M15 run by the reviewer, the missing service-level test confirmed by the
  validator with `grep`) and `editing-sequence` (D6(b): mutant run by the
  validator against the whole core suite, 1,224 tests in that run, tracked
  tree restored afterwards).
  The deferral has no remedy to verify.

## `partition-key-strip-residue`

- **Decision** — whether to schedule a repair of the partition-key entries
  that the column delete's strip leaves in place, or to leave them
  unscheduled.
- **How things stand** — `reconstruct_partitioning`
  (`crates/core/src/editing/impact.rs:702-723`) strips an entry that equals
  the deleted column's raw name or its quoted SQL spelling (`names_column`,
  `:729-731`: exact, case-sensitive, no parsing). Three residues remain.
  (1) An entry decorated with a collation or an operator class (for example
  `col COLLATE "C"`) is not the column's own entry and is kept; how
  `pg_get_partkeydef` renders such an element is unverified here. (2) A
  hand-typed bare entry that differs from the column's name only in case is
  kept, where PostgreSQL would fold an unquoted entry to lower case. (3) A
  table holding a column `x` and a column literally named `"x"` makes the
  entry `"x"` ambiguous between the quoted spelling of the first and the raw
  name of the second; the corpus holds no such pair. Expression entries are
  recorded separately in `partition-key-expression-entry-on-column-delete`.
- **Why they stand that way** — the strip is the operator's ruling
  (`partitionkey-empty-residue`) applied to the column's own entry in the two
  spellings the editor, rename and import write; matching more needs a parser
  for key elements, which the entries named above keep out of scope.
- **Recommendation** — KEEP. Nothing changes. The residues join the unguarded
  `partitionKey` shapes that `partitionkey-empty-residue` routes to
  `specs/ddl-generation/tasks.md` task 13.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `editing-column` (D-4), driven by
  the validator over the raw and deparsed spellings; the residues are read
  from `impact.rs:679-731` and from the unlisted-mutant and ambiguity
  observations of the per-step review of that strip. No remedy is proposed,
  so none is verified.

## `default-trigger-draft-function`

- **Decision** — whether to schedule a different default for a new trigger
  draft's function reference, or to leave the default unscheduled.
- **How things stand** — `default_new_trigger`
  (`crates/ui/src/edit_session_state.rs:6469`) names the function
  `{schema}.fn` (`:6476`) as an internal reference (`external` false) to a
  function no model contains. The editor commits it, and the project reader refuses the
  saved project on load with `MissingInternalReference` at
  `/tables/N/triggers/M/function` (driven by the validator through the
  editing layer). Where the editor's commit gate refuses what the reader
  refuses, an untouched Confirm of the default draft is refused at
  `function`.
- **Why they stand that way** — the field is free text in the editor
  (`TriggerEditor.qml`) and the default is a placeholder name: the draft
  opens before the user has chosen a function. A different default changes
  what the editor offers: an empty field, the first modeled function, or an
  external reference each decide a different behavior.
- **Recommendation** — KEEP. Nothing changes. This entry does not grade a
  different default: a proposal to schedule it gets its own graded decision.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `project` (D3: the default
  trigger draft confirmed, saved and refused on load, driven by the
  validator) and `ui-state` (D8 for the extension counterpart). Cause re-read
  at `edit_session_state.rs:6469` and `:6476`. The deferral has no remedy to
  verify.

## `rename-and-load-message-quality`

- **Decision** — whether to schedule a repair of two refusal messages the
  user cannot act on, or to leave them unscheduled.
- **How things stand** — (1) The `UnsupportedRename` message
  (`crates/ui/resources/i18n/en.ftl:326`, filled at
  `crates/ui/src/edit_session_state.rs:7491`) interpolates the raw entity id,
  which for an imported project is OID-derived (`fn_17421`, `vw_17432`,
  `mvw_17437`, `con_17219`, `col_<oid>_<attnum>`), and the refused entity is
  often not the one being renamed. On imported `acme`, 107 of 377
  rename and delete scenarios are refused, every one as `UnsupportedRename`.
  One refusal is a false positive: renaming `inventory.warehouses` is
  blocked by `mv_stock_summary`, whose only mention is the output alias
  `AS warehouses`. (2) A load-time semantic error renders one generic key,
  `error-project-load-semantic`, with the reader's English text as its detail
  (`crates/app/src/project_wiring.rs:266-277`), so a user of the `pt-BR`
  catalog reads English.
- **Why they stand that way** — the conservative refusal is the documented
  outcome of the rename scan; the message carries the structured diagnostic
  rather than a rendered name. The reader's errors are typed diagnostics
  with English detail, and the catalog maps one key per error family.
- **Recommendation** — KEEP. Nothing changes. This entry does not grade the
  repairs: a proposal to schedule one gets its own graded decision.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — audit defect 5 (driven on imported `acme` in a
  disposable PostgreSQL 17 container) and re-verification unit `editing-rename`
  (missed item 3, the shipped test at `edit_session_state.rs` asserting the id).
  Causes re-read at the lines cited above. The deferral has no remedy to
  verify.

## `reader-invariants-the-reference-does-not-define`

- **Decision** — whether to leave unscheduled the reader checks for
  name-level uniqueness and for a table's own column lists, neither of which
  `docs/reference/model-files.md` defines as a reader invariant. This entry
  decides only that deferral; whether to schedule either check stays open as
  a separate decision, the operator's by weight at the grade stated below.
- **How things stand** — the project reader checks neither.
  `ProjectReferenceIndex` (`crates/core/src/project/semantic.rs:297-304`)
  collapses names into sets, `reference_index` (`:344-`) builds them without a
  uniqueness check, and `validate_assembled_project` (`:724-`) carries no name
  check. On a hand-edited project, two entities with one qualified name make
  every reference that resolves by name ambiguous, and a table's own
  constraint, index or key column list that names a column the table lacks is
  accepted. The reference defines no such invariant: its uniqueness
  invariants are the manifest's and the layout's
  (`docs/reference/model-files.md:1346-1348`, `:1436-1438`).
- **Why they stand that way** — the reader enforces the identity and
  reference contract the reference documents, and name-level uniqueness and
  own-column lists are outside it. Adding either is a change to a published
  file-format contract (`docs/reference/model-files.md`, ADR-007), not a
  reader-local check.
- **Recommendation** — KEEP the deferral. Nothing changes, and this entry
  schedules nothing: whether to schedule either check is not decided here and
  stays open as the operator's decision at the grade stated below.
- **Grade** — low for the deferral, because nothing changes. Scheduling
  either check is graded above `moderate` on reach, because it changes a
  published file-format contract, and is the operator's by weight.
- **Where verified** — re-verification unit `project` (D5): driven by the
  reviewer's probes `f08_names_probe_clean` and
  `f08_names_and_own_column_lists_probe`, and confirmed by the validator by
  reading `semantic.rs` and the reference's invariant lists (the validator did
  not re-drive it). The deferral has no remedy to verify.

## `migration-and-uncalled-code`

- **Decision** — whether to schedule a migration for saved projects the
  reader refuses, and a repair or removal for `merge_schemas`, or to leave
  them unscheduled.
- **How things stand** — (1) A project saved with a trigger function written
  as `external:false` whose only namesake is a procedure stays refused, as
  `MissingInternalReference` on the trigger's `function`, until it is
  re-imported or hand-edited; no migration exists. (2) A project saved after
  deleting a schema that hosts an extension, while the extension's
  `installSchema` stayed internal, is refused with `MissingInternalReference`
  naming `manifest.json /extensions/0/installSchema`. (3) A project saved
  after creating a schema, or a table, over an `external:true` reference is
  refused with `ExternalReferenceTargetsProject` naming the reference's
  pointer, for example `manifest.json /extensions/0/installSchema`. For (2)
  and (3) the refusal names the path, and the exit is to hand-edit that file:
  point the reference at a present target, or set its `external` flag to match
  the project. Nothing is lost; the files are intact. (4) `merge_schemas`
  (re-exported at `crates/core/src/reverse_engineering.rs:61`) can mint
  duplicate ids and has no production caller.
- **Why they stand that way** — the reader's refusals are the documented
  contract: an external reference has no entry anywhere in the project and an
  internal one resolves to an entity (`docs/reference/model-files.md:201`,
  `:1339`). A migration would rewrite a user's saved project, where the
  hand-edit exit is lossless and names the path. `merge_schemas` is unused
  until the re-import merge is wired (`unplanned-items-left-unscheduled`).
- **Recommendation** — KEEP. Nothing changes; accepted with this recorded
  line.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `project` (D1, D3 and missed
  item 1: the refusal variants and their pointers driven by the validator,
  through the editing layer and the importer) and unit `ui-lifecycle` (missed item 1: the validator found no
  production call of `merge_schemas` in `crates/app` or `crates/ui`). The
  duplicate-id minting of `merge_schemas` is recorded from the finding, not
  driven. The deferral has no remedy to verify.

## `load-window-race`

- **Decision** — whether to schedule a repair of the race between a project
  load's background install and its completion hand-off, or to leave it
  unscheduled. This is the explicit deferral that, with the late-placement
  re-stamp repair, closes finding F03 (dirty state follows every confirmed
  change and undo to the saved state clears it).
- **How things stand** — an edit confirmed on the Qt thread after
  `ProjectService::load`'s background install
  (`crates/app/src/project_service.rs:433-446`) and before the queued
  `apply_load_outcome` runs is discarded: `reset_undo_and_slot(true)`
  (`crates/ui/src/project_bridge.rs:537`) marks the current version saved,
  and the queued `set_model` then re-installs the loaded model under a
  different version (`crates/ui/src/workspace_model.rs:628-629`). The unedited project
  then reads dirty after the next refresh. Editing is not gated on
  `ProjectBridge.busy`; only project actions are (`ProjectController.qml:46-74`).
  An edit on an entity missing from the loaded project is refused, because
  confirm re-syncs from `current()` (`edit_session_bridge.rs:3545-3553`).
- **Why they stand that way** — the load installs the loaded model in a
  background task and replaces the confirmed workspace as a whole when the
  completion hand-off runs; an edit confirmed between the two is not carried
  across the replacement, and editing is not held back while a load runs.
- **Recommendation** — KEEP. Nothing changes. The ui-state validator's
  recommendation allows the race to be reported without scheduling or
  recorded as a deferral; this entry is that deferral.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `ui-state` (missed item 2): driven
  by the validator (`window confirm committed=true`, then after the load
  completes the tables read their loaded names, `refreshed_dirty=true`,
  `can_undo=false`; control `v2_load_control_is_clean` clean; the refused
  variant committed false and clean). Causes re-read at the lines cited
  above. The deferral has no remedy to verify.

## `edit-menu-milestone-logging`

- **Decision** — whether to schedule the `restored` signal and the INFO
  milestone on the Edit-menu undo and redo path, or to leave them
  unscheduled.
- **How things stand** — `UndoRedoController.qml:91-95` and `:114-118`
  prefer `editSession.undo()` and `redo()` whenever `editSession.canUndo` or
  `canRedo` holds, and
  `EditSessionBridge` returns `workspace.undo()` and `workspace.redo()` with
  no log and no signal (`crates/ui/src/edit_session_bridge.rs:3599`, `:3617`).
  `UndoHistoryBridge.restored` and the INFO milestone fire only from
  `UndoHistoryBridge::undo` and `redo`, which the QML reaches only when
  `editSession.canUndo` (respectively `canRedo`) is false. `docs/standards/logging-errors.md` wants a
  user-action milestone at INFO in `crates/ui`, and the undo-history spec
  names the bridge as the way views learn of a restore.
- **Why they stand that way** — the only consumer of `restored`
  (`main.qml:376-378`) calls `projectBridge.refreshDirty()`, which the
  confirmed workspace's observer already queues
  (`crates/app/src/project_wiring.rs:56-63`, the call at `:61`), so the
  signal is redundant and
  its absence has no functional effect. The edit-session path emits no
  milestone either.
- **Recommendation** — KEEP. Nothing changes.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — audit defect 4 (read-only trace) and re-verification
  unit `ui-state` (D7: the validator drove an editor undo with a
  `Connections` on `UndoHistoryBridge.restored` and recorded nothing). The
  deferral has no remedy to verify.

## `ui-lifecycle-coverage`

- **Decision** — whether to schedule two tests the confirmed-deletion refresh
  and the shipped construction order lack, or to leave them unscheduled.
- **How things stand** — (1) With `model_changed`
  (`crates/ui/src/workspace_model.rs:594`) forced false, all three
  `confirmed_deletion` tests pass; they fail only when the whole
  `restore_saved_layout` refresh is disabled (`:605-607`), although the doc at
  `:548-566` credits `model_changed` as the mechanism that delivers a
  deletion. The real `EditSessionBridge.confirm_delete` path still removes and
  restores rows, and the integration test
  (`crates/app/tests/confirmed_workspace_integration.rs:199-222`) asserts only
  the confirmed layout, never diagram rows. (2) No test mounts
  `DiagramCanvas` in `main.qml`'s construction order:
  `crates/app/tests/diagram_layout_real_workspace_integration.rs:269-288`
  mounts `SchemaWorkspace` only after the import, where `main.qml:414-422`
  mounts it unconditionally, and that test is one of the three recorded in
  `container-test-hang`.
- **Why they stand that way** — the shipped deletion behavior is correct, so
  (1) is a test and doc accuracy gap. (2) is the consequence of the canvas
  mounting item in `unplanned-items-left-unscheduled`, whose coverage belongs
  with that item's repair.
- **Recommendation** — KEEP. Nothing changes.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `ui-lifecycle` (F11-gap: the
  mutation re-run by the validator, three tests passing, and the real
  delete path driven; missed item 2: read from the test and `main.qml`). The
  deferral has no remedy to verify.

## `undo-history-documentation-drift`

- **Decision** — whether to schedule a documentation repair for the
  undo-history spec, plan, C4 and a code comment, or to leave it unscheduled.
- **How things stand** — `ConfirmedWorkspace` appears in no spec, plan, C4
  or Mermaid file. `docs/c4/undo-history-c4.md:45` cites the plan and the spec
  as sources for `replace_current`, and neither contains it
  (`specs/undo-history/plan.md:10` lists push, undo, redo and clear).
  `docs/c4/undo-history-c4.md:57` says `History<WorkspaceState>` is what the
  workspace composition instantiates, while the paired instantiation,
  `History<ConfirmedSnapshot>`, lives in `crates/ui/src/confirmed_workspace.rs`
  (the history field at `:29`, owned by `ConfirmedWorkspace` at `:36`).
  The load comment at `crates/app/src/project_service.rs:427-432` describes a
  placeholder baseline, `WorkspaceState::new()`, that the wired production path
  does not use (`:433-446`).
- **Why they stand that way** — the undo-history documents describe the
  generic ADR-011 service; the paired-snapshot owner lives in `crates/ui`
  and the documents do not name it.
- **Recommendation** — KEEP. Nothing changes. A repair is documentation and
  one comment, and runs the amendment protocol (docs lint, diagram sync,
  traceability) when it is scheduled.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `ui-state` (D10) and the audit
  (defect 6(a)): the validator ran `grep` for `replace_current` and
  `ConfirmedWorkspace` over `specs`, `docs` and `AGENTS.md` and read the cited
  lines. The deferral has no remedy to verify.

## `recovery-residue`

- **Decision** — whether to schedule the follow-ups of the interrupted-save
  recovery that the re-verification left open, or to leave them unscheduled.
- **How things stand** — (1) No in-tree test makes `recover()` meet a stale
  unpublished `.pg-schema-save-preparing` directory: deleting
  `remove_preparing(dir)?` (`crates/adapter-fs/src/recovery.rs:104`) leaves
  all 32 adapter-fs tests green, and recovery interruption is exercised at one
  restore boundary only (`save.rs:532-570`). The code is correct; the
  validator's chained SIGKILL campaign (4,800 kills) found no mixed or
  unloadable state. (2) Recovery rolls back or finalizes silently: the only
  tracing call in the module is the rollback-failure ERROR (`recovery.rs:249`),
  where `docs/standards/logging-errors.md:22`, `:30` and `:50` ask for WARN on
  degraded paths and corrupt-file recoveries and for adapter file-write
  outcomes. (3) A failure after the manifest commit (retire rename, removal of
  the preparing directory) returns `Err` although the staged file set is committed and
  complete; the UI reports `error-project-write-temp` and keeps the project
  dirty (`crates/app/src/project_service.rs:554` propagates before
  `mark_saved`). A manifest-directory fsync failure is defensibly an `Err`,
  because the commit rename is then unconfirmed. (4) The 200-table
  performance test saves only into an empty directory
  (`project_service.rs:1144-1167`), so it never pays the resave cost: a
  preflight read of every original and a journal that stores the bytes as a
  JSON number array (4.0 times their size). The reviewer measured, in the
  unoptimized profile, a 16 MB resave at 3.9 s against 15.9 ms for a first
  save, and in release 84 ms; the spec target holds for realistic payloads.
  (5) The "Interrupted-save recovery artifacts" section of
  `docs/reference/model-files.md` sits between the
  H1 and the file's scope paragraph (`:3-11` against `:13`), so the
  introduction reads as part of the recovery section. (6) A destination that
  is a directory is reported as a `Rename` error whose `from` is the never-
  created `.pg-schema-save-preparing` path (`recovery.rs:194-199`).
- **Why they stand that way** — the recovery's contract is that the
  directory holds either the whole original file set or the whole staged one,
  which holds in every driven case; these items concern its
  diagnostics, its coverage and its documentation placement, not its
  outcome. `save.rs:145-146` maps every recovery and directory-fsync failure
  to `WriteTemp` deliberately, and its display text is the misleading part.
- **Recommendation** — KEEP. Nothing changes. Item (1) is closed by the test
  that pins the read-only-directory behavior when that pinning lands (step 25
  of `plans/plan-readiness-fixes-reverification.md`, the OD-6 KEEP, if it
  runs: its test of a writable directory with a stale preparing directory
  fails the deletion of `remove_preparing(dir)?` at `recovery.rs:104`);
  otherwise it stays here.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `fs` (D1, D2, D3, D5, D7 and
  missed item 2). The validator drove (1) by deleting the line and running the
  adapter-fs suite (tree restored, `git diff` clean), (3) with a racer thread
  (5 of 5 `WriteTemp`/`ENOTEMPTY`, staged set byte-identical), and (6); (4) is a
  coverage claim, with the timings the reviewer's, not re-measured. The
  deferral has no remedy to verify.

## `connection-residue`

- **Decision** — whether to schedule the follow-ups of the early-disconnect
  delivery, or to leave them unscheduled.
- **How things stand** — (1) Three comments describe a design the code does not use:
  `crates/adapter-pg/src/gateway/session.rs:36-38` names `Inner::client` as
  the discriminator where the driver decides on `Inner::closed`;
  `crates/adapter-pg/src/gateway/test_support.rs:289-296` cites a
  "deliberately unhandled" window in `session.rs`'s module doc that does not
  exist; the `DbGateway::disconnect` doc
  (`crates/adapter-pg/src/gateway.rs:254-260`) says the driver "still finds
  `client` `Some`". (2) The port doc
  (`crates/core/src/ports/db_gateway.rs:213-240`) states only "at most once"
  and "replaces"; the rule that a disconnect detected before registration is
  retained and delivered once, asynchronously, and that a registration after
  delivery is ignored, lives in the adapter
  (`crates/adapter-pg/src/gateway/session.rs:46-50`, `:187-195`).
  (3) `SessionRegistry::connect`'s listener captures an `Arc` clone of
  `entries` (`crates/core/src/session.rs:231-248`) and is stored in a session
  that lives in `entries`: a reference cycle, so dropping a registry that
  still holds a connected session neither drops the session nor closes its
  connection (`SessionRegistry` has no `Drop`). (4) The early notice is
  emitted from the driver thread and can race `ConnectResult::Connected`
  (`crates/ui/src/view_model.rs:894-897`;
  `crates/ui/src/connection_manager.rs:442`, `:466`): in the inverted order the
  editor ends `sessionConnected=true` while the registry is `Disconnected`.
  (5) `registry_observes_disconnect_before_connect_registration`
  (`crates/adapter-pg/src/gateway/session.rs:306-344`) calls
  `registry.connect` unbounded, so if synchronous
  re-entry returned it would deadlock on the non-reentrant `entries` lock and
  hang rather than fail.
- **Why they stand that way** — (1) and (2) are comment-only and
  documentation gaps behind code that is correct. (3) is the registry's
  design and is independent of the early-disconnect delivery. (4) needs a
  drop within tens of microseconds of the handshake completing; the validator
  drove the production placement (inversions: 0 of 300 at 0 µs, 287 of 300 at
  100 µs, 300 of 300 at 2 ms of delay) and a real PostgreSQL death about 1 ms
  after `ReadyForQuery` gave 0 inversions in 80 runs on PostgreSQL 14 and 17;
  the same window exists for drops after registration. (5) is caught
  deterministically by its sibling test's thread-id assertion; the validator's
  recommendation is a local bound like the one at `gateway.rs:730-734`, not
  a repository-wide timeout, which `container-test-hang` settles.
- **Recommendation** — KEEP. Nothing changes.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `connection` (D1 to D5, D3's
  bound, and missed item 1). Items (1), (2) and (3) were read at the cited
  lines, with (3) driven by the validator against the real gateway and a
  hanging-after-handshake fixture (no close within 1.5 s without an explicit
  disconnect); (4) was driven as stated; (5) was verified by reading the lock
  structure, not re-run. The deferral has no remedy to verify.

## `sequence-delete-residue`

- **Decision** — whether to schedule repairs for two residues of the sequence
  delete, or to leave them unscheduled.
- **How things stand** — (1) `collect_outgoing`
  (`crates/core/src/editing/impact.rs:893-906`) lists every column a removed
  sequence owns as a `SequenceDefault` dependent without reading the column's
  default, so a column that `cascade` leaves byte-identical (no default, an
  unrelated default, an identity column, an owner in another schema) is
  listed as "will be affected" (`crates/ui/resources/i18n/en.ftl:292`).
  The module contract at `impact.rs:84-97` says `analyze` discloses exactly
  what `cascade` destroys, and a test pins the listing of a column with no
  default. The reviewer counted 75,880 over-reported-but-unchanged columns in
  122,920 cases and 0 changed-but-unreported. (2) `docs/reference/model-files.md:593`
  says an owned sequence "cannot be dropped independently while the ownership
  holds". Every modeled sequence is an owned one (identity sequences are
  excluded at introspection, `crates/adapter-pg/src/introspection/sequences.rs:81-96`),
  and PostgreSQL 17 drops an owned sequence on its own when no column default
  names it; a serial sequence is blocked only by its column default, which
  `CASCADE` detaches.
- **Why they stand that way** — the cascade clears only a default that
  genuinely names the sequence, while the report lists every column the
  sequence owns; the dialog discloses a superset and undo restores. The
  reference sentence states the ownership lifecycle without the
  default-dependency case.
- **Recommendation** — KEEP. Nothing changes. Item (2) is a one-sentence
  correction on the documentation path when it is scheduled.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification unit `editing-sequence` (D4 and D8):
  the validator drove the over-report (`column_after_equal=true`) and ran the
  PostgreSQL 17 cases in a disposable container. Causes re-read at the lines
  cited above. The deferral has no remedy to verify.

## `corpus-documentation-drift`

- **Decision** — whether to schedule three documentation and comment
  repairs the audit found, or to leave them unscheduled.
- **How things stand** — (1) "Operator ruling D1" and "D2" are cited in
  `docs/c4/model-editing-c4.md:39` and in the `partition-key-delete-disclosure`
  and `partition-column-delete-cascade` entries of this register, but the
  rulings are recorded only in the message of commit `909e373`. (2)
  `docs/decisions.md` is absent from `AGENTS.md`'s repository-structure table;
  the file is named only in the "Operator decisions" section. (3) The comments
  at `crates/ui/resources/i18n/en.ftl:244-245` and `pt-BR.ftl:207` name
  an "undo control" of the diagram that does not exist.
- **Why they stand that way** — the rulings' record is the message of commit
  `909e373`, which the citing documents name only as "D1" and "D2"; the table
  lists the repository's files without the register; and the comments describe
  a control that does not exist.
- **Recommendation** — KEEP. Nothing changes. Item (2) is an `AGENTS.md`
  keep-current edit and items (1) and (3) are a document and a comment; each
  is scheduled, when proposed, by its own decision.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — audit defect 6 (b), (c) and (d), read by the audit
  with `grep` over `docs`, `specs` and `AGENTS.md` and re-read at the cited
  lines. The deferral has no remedy to verify.

## `production-lock-unwrap`

- **Decision** — whether to schedule the replacement of the `unwrap()` calls
  on the session's mutex with `expect` messages that state the invariant, or
  to leave them unscheduled.
- **How things stand** — `drive`
  (`crates/adapter-pg/src/gateway/session.rs:139`, `:149`) calls
  `inner.lock().unwrap()` on a production path, and so do the module's other
  production lock sites (`:182`, `:188`, `:200`).
  `docs/standards/logging-errors.md:20` permits `expect` only for a true
  invariant with a message that states why it holds, and no `unwrap` on a
  production path.
- **Why they stand that way** — the calls are `std::sync::Mutex` locks whose
  only failure is poisoning by a panic inside a critical section, and the
  same call is used at every lock site of the module.
- **Recommendation** — KEEP. Nothing changes.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — audit defect 7, read at the cited lines. The deferral
  has no remedy to verify.

## `unplanned-items-left-unscheduled`

- **Decision** — whether to schedule a repair of any of the thirteen items
  below, each adjacent to the repairs of the re-verification findings and
  outside the findings those repairs address, or to leave them unscheduled.
- **How things stand** — (1) **Canvas mounting.** `workspace_model.rs:648`
  publishes `schemaNames` before `rebuild_diagram_tabs` (`:653`), and the
  Loader binding at `SchemaWorkspace.qml:319` short-circuits on
  `hasDiagramTab`, so it never gains a dependency on `currentIndex` or
  `everActivated`: no `DiagramCanvas` mounts after a live import. After a
  replacement the tab-0 canvas binds once to the retired controller
  (`SchemaWorkspace.qml:357`, `:359`;
  `diagram_layout_controller.rs:852-853`) and renders the old project's
  diagram with every drag dropped. Driven on the shipped `main.qml`; the
  validators grade it major. (2) **Import over an open saved project.**
  `set_working` (`crates/app/src/project_service.rs:274-285`) keeps the
  open project's directory, `notify_imported` clears `hasDirectory` and
  `refresh_dirty` sets it again (`project_bridge.rs:451`, `:403`), and
  Database > Import is always enabled (`main.qml:281`), so a plain Save
  writes the imported model into the old project's directory with no prompt
  (driven: the old directory then loads as the imported schema). (3)
  **Re-import never merges.** `merge_schemas` has no production caller
  (`crates/core/src/reverse_engineering.rs:61`), and the import sink passes an
  empty layout (`crates/app/src/bootstrap.rs:425-431`), against
  `specs/reverse-engineering/spec.md:47`: re-importing an identical schema
  replaces the saved positions (driven). (4) **A layout missing one table's
  position** loads with that table undrawn
  (`diagram_layout_controller.rs:1263-1269`,
  `diagram_canvas_state.rs:972-982`), against `specs/diagram-layout/spec.md:47`
  and `:82` (driven). (5) **The namespace-blind impact graph.**
  `target_lookup_keys` (`impact.rs:1300-1331`) and the trigger-function arm of
  `dependents_for_incoming` (`:1418-1429`) match on `schema.name` alone, so
  deleting a function removes a same-named relation's foreign keys and views,
  and deleting a table or sequence removes the triggers of a same-named
  trigger function (driven; the comment at `:1312-1326` records only the
  routine-to-relation half). (6) **The renaming-refusal class**: a column
  named by its own table's primary key, unique constraint, index or
  self-foreign-key is refused on a table-draft rename with
  `MissingParentColumn` or `MissingReferencedColumn` (`909e373`; driven).
  (7) **The dotted-identifier class.** `qualifiedName` is an unescaped dot
  join (`docs/reference/model-files.md:200`) and several sites split at the
  first `.`: `impact.rs:1114-1126`, `:1279-1289`, `:1355`, `:1504`;
  `validation/contradictions.rs:551`, `:561`;
  `edit_session_state.rs:5027`; `Rename::table`'s shared table-and-column key
  map; the importer's `Relation` namespace; and the collision-world residue of
  the schema rename's detection (224 committed-but-unloadable apply-side
  rewrite mismatches). A column delete in a schema named `a.b` commits and the
  project does not reload (driven). The choice is to escape the format, which
  is a shape change, to forbid `.`, or to accept it. (8) **A schema name with
  `/` or `\`** is accepted on rename and create
  (`crates/core/src/editing/validation.rs:173-183`) and refused by
  `write_project` (`crates/core/src/project/manifest.rs:123-129`) (driven).
  (9) **A schema name with a newline** saves and fails the manifest path
  pattern on load (`docs/reference/manifest.schema.json:37`; driven).
  (10) **The Partition entry point** requires the parent in the partition's own
  schema (`apply.rs:1480-1501`); a table draft updates it (read, not
  driven). (11) **`DROP SEQUENCE ... CASCADE`** drops the domains, columns,
  functions and constraints that name the sequence, where the model detaches
  only column defaults (`impact/sequence_defaults.rs:19-56`), so a domain
  default or CHECK, a function argument default, a table CHECK, a policy
  expression, a trigger `WHEN` and a view text keep naming it and the model
  still loads; whether to detach is undecided product behavior. (12) **Three
  introspection defects.** `routines::split_default_expressions`
  (`routines.rs:313-360`) mis-splits defaults that call a quoted function name
  holding a comma or parenthesis (3 parts for 2 defaults);
  `triggers::extract_when_expression` (`triggers.rs:308-311`) searches for
  ` WHEN (` without regard to quotes and drops the real `WHEN` of a trigger
  whose quoted name contains it; `reconstruct_partitioning` compares raw
  entries, whose quoted half `names_column` covers and whose residue is
  `partition-key-strip-residue`. (13) **Routine-comment drift**
  (`routines.rs:71-90`, `:311-312`) quotes a passage of `paren_text`
  that `paren_text` does not carry and calls it not quote-aware; comment-only.
  Not recorded here: the symbolic-link refusal, the free-text `partitionKey`
  authoring and the model-file string-literal convention, which are the
  operator's (the security surface, or
  graded above `moderate`) and are recorded when ruled; the inherited-column
  rename on a partition and a parent column rename that leaves its partitions'
  columns, which belong to `partition-column-delete-cascade`; and the entries
  this register already holds.
- **Why they stand that way** — each lies outside the findings that the
  re-verification repairs address; several are product behavior (1, 2, 3, 11) or a file-format choice (7)
  that no ruling covers.
- **Recommendation** — KEEP. Nothing changes: every item stays unscheduled.
  This entry grades none of their repairs. A proposal to schedule one gets its
  own graded decision: the session's at `moderate` or below, the operator's
  above it or where the repair touches the security surface, money or
  `AGENTS.md`. Item (13) is comment-only.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — re-verification units `ui-state` (D1, D2, missed item
  1), `ui-lifecycle` (ADJ-1, ADJ-2, F04-b, missed item 1), `editing-column`
  (D-1, D-3, D-9, missed item 4), `editing-sequence` (D1, D5, D7),
  `editing-rename` (D5, D10, D12, D13, D14, the inherited-column rename),
  `fs` (D6) and `introspection` (F12-A1, F12-A2, F12-A3, F12-D1), each
  reproduced by a validator on inputs the reviewer did not use, except where
  the validator read the code without driving it (item 10 and the
  dotted-name splits of `editing-rename` D12 and `editing-column` missed
  item 4). The string-literal convention and the other operator items are not
  verified here. The deferral has no remedy to verify.

## `function-rename-onto-an-overload-family`

- **Decision** — whether to schedule a repair for a function rename onto a
  name that already has an overload family in the same schema, which can
  change which function a name-only trigger reference binds to, or to leave
  it unscheduled.
- **How things stand** — a trigger's function reference carries a schema and
  a name only (`docs/reference/model-files.md:1206-1213`), and the loader
  resolves it by name against the set of function names
  (`crates/core/src/project/semantic.rs:301`, `:675`). PostgreSQL binds a
  trigger to the overload that takes no input arguments, else to the sole
  function of that name. `Rename::function`
  (`crates/core/src/editing/rename.rs:199-210`) rebinds a reference only when
  the renamed function is the one the reference binds to, judged against the
  schema as it stands before the rename applies; it does not consider that the
  target name may already belong to an overload family. Renaming a function onto a family's name can
  therefore change which function an existing name-only reference binds to.
  Measured on 10,000 generated colliding-name worlds, not committed: 763
  mismatches in 3,443 completed renames to `notify` and 723 in 3,463 to
  `audit`. The result loads, because a name-only reference cannot say which
  overload it means.
- **Why they stand that way** — the remedy needs one of three things: a
  signature-carrying trigger reference, which changes the published model-file
  shape; a signature-aware loader, which a name-only reference cannot feed; or
  a new refusal of every such rename, which over-refuses the cases the guard
  can decide. The guard in `Rename::function` implements none of them, and its
  driven range renames to a fresh name only.
- **Recommendation** — KEEP. Nothing changes. Scheduling a repair is graded
  in its own decision; its weight is not sized here, and the shape-change
  option touches a published contract.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — the measurement is the executor's of the function
  rename guard, which lists the three remedies above as refused for that
  change; the cause was re-read at the lines cited above. No second pass
  re-drove the measurement. The deferral has no remedy to verify.

## `schema-rename-and-external-references`

- **Decision** — whether to schedule the rewrite of an `external:true`
  reference qualified by the old schema when a schema is renamed, or to leave
  it unscheduled.
- **How things stand** — `mapped_reference`
  (`crates/core/src/editing/rename.rs:604-613`) maps a reference only when it
  is not external, so a schema rename leaves an `external:true` reference
  qualified by the old schema as it was. An external reference names an object
  the project has no entry for; one that names an object of the renamed
  schema, such as an extension-member trigger function or a trigger function
  that only a procedure names (the importer records both as external), points
  after the rename at a schema qualifier PostgreSQL has moved. The result
  loads, and the stored qualifier is stale. The schema rename's detection
  scans SQL text and modeled references and does not rewrite structured
  external references. The finding is real and minor.
- **Why they stand that way** — the structured rewrite is keyed on internal
  references, which the model can resolve to an entity; an external reference
  is outside the project and the rename has no entry for its target.
- **Recommendation** — KEEP. Nothing changes. Scheduling a repair gets its own
  graded decision.
- **Grade** — low: the deferral changes nothing; the finding itself is minor.
- **Where verified** — the reviewer and the validator of the schema-rename
  detection change reported it and ruled it real, minor and outside that
  change; the cause was re-read at `rename.rs:604-613`. Neither pass drove a
  schema rename over an external reference. The deferral has no remedy to
  verify.

## `minor-review-items-left-unscheduled`

- **Decision** — whether to schedule the minor items the per-step reviews of
  the repairs raised that map to no other entry, or to leave them
  unscheduled. Steps are those of
  `plans/plan-readiness-fixes-reverification.md`.
- **How things stand** — by step.
  Step 2, a trigger's `constraintTable`: doc comments at
  `crates/core/src/model/trigger.rs:63`, `:83` and `:458` call it the "second"
  constraint table; PostgreSQL also accepts a composite type (relkind `c`) or an index
  after `CREATE CONSTRAINT TRIGGER ... FROM`, while the reference sentence and
  the oracle list five relkinds.
  Step 3, a trigger's function in the importer: a doc comment says procedures
  are registered (the `register_columns` doc lists view, sequence, function and
  procedure, and a module-doc sentence reads awkwardly); the plan asked for at
  least 20 randomized name sets and the executor enumerated a two-name
  alphabet exhaustively (384 cases).
  Step 4, the loader's negative regressions: one named-examples test asserts
  accept or refuse only, not the variant or path; the `file_path` assertions
  of the identity tests cannot catch a wrong-file report for any family except
  `Schema`, because all 15 nested families sit in `schemas/alpha.json`.
  Step 5, the full-fixture round trip: the `round_trip` call-site equality and
  the per-family id checks (indexes, triggers, `rlsPolicies`, functions,
  procedures) have no negative test of their own; the oracle resolves view
  and materialized-view dependencies against relations, wider than
  `docs/reference/model-files.md:911` ("table or view"), which is itself
  narrower than the importer and loader (sequence dependencies); the `\`
  literals in the synthetic CHECK and WHEN text are decoration; a cross-schema
  `ownedBy` is unsatisfiable in PostgreSQL, so the plan's input does not
  exist. The `serde_json` dev-dependency of `adapter-pg` is covered by that
  step's commit body. The plan text that says "No step adds a dev-dependency"
  (its Style paragraph) and that "no `Cargo.toml` or `Cargo.lock` changed" (its
  closeout check) is corrected by a plan-text documentation stage, the
  follow-up that amends `plans/plan-readiness-fixes-reverification.md`; that
  stage tracks the correction.
  Step 6, draft-id seeding: `draft_suffix` caps at `u32`, so seeding is not
  monotone above `u32::MAX` (reachable only by a hand-edited id, since
  `draft_seq` is `u64`); the driven range omits the partition create; the
  oracle is a hand-rolled walk because `ui` has no `serde_json`.
  Step 7, a partition's copied columns: the committed driven range is 336
  generated tables, not the imported fixtures (the 510-table fixture run was
  scratch); the `col_draft_{seq}` literal is written in two places; the
  per-family seed test's partition row follows that step's minting order.
  Step 8, the extension draft's flag: the reviewer did not drive `ui-state`
  test `t19` through the bridge Save path (the validator did); the step edited
  two step-6 test generators. Its interim reach, a stale flag when a modeled
  schema is typed over a model without `public` (80 of 448 driven cases), is
  covered by the external-flag and commit-gate repairs of steps 20 to 22.
  Step 9, the function-rename guard: the committed driven test drives 3,826 of
  5,000 generated worlds (floor 2,500, below the plan's 5,000) and renames to a
  fresh name only; the executor used Python for several edits and mutation
  runs, a deviation from the editing rules with no effect on the tree. The
  colliding-name case is `function-rename-onto-an-overload-family`.
  Step 10, the partition-key rename refusal: the `None => affected(key)` arm
  of the partition-key loop (`rename/checks.rs:183`, an expression entry naming
  a renamed column) is pinned by no test. The malformed-key
  lockout is `malformed-sql-rename-lockout`. The driven test takes about 13 s
  in the debug profile.
  Step 11, the schema rename's detection: the committed driven matrices pin
  the malformed-text lockout as expected behavior; 40 unqualified-mention
  false negatives inside routines of other schemas occur with and without the
  step's change; a few early read-only commands of the executor ran in the
  primary tree and wrote nothing. The stale external
  references are `schema-rename-and-external-references`.
  Step 12, the removal guard: its driven range (194,256 cases) ran as a
  scratch harness, not a committed test; collision worlds, where a joined
  `schema.table.column` string is shared by distinct entities, show apply-side
  rewrite mismatches that the step does not cause (224
  committed-but-unloadable).
  Step 13, the quoted partition-key strip: an unlisted mutant, which also
  accepts `entry.replace("\"\"", "\"") == name`, survives the driven range
  because its decoys never pair a name containing a double quote with its own
  doubled raw form; the quoted-versus-raw ambiguity is
  `partition-key-strip-residue`.
  Step 14, the confirmed save's layout half: plain save (Ctrl+S to the known
  directory) is never driven by that step's tests (mutant M15 survives, outside the
  `save_as` scope); the deterministic halves use a test-side copy of
  `save_as`'s capture-then-save sequence; the seeded test takes about 8 s in
  the app lib loop.
  Step 15, the observer notification on install: the integration test takes
  about 35 s in the default workspace loop (offscreen Qt, no container, so the
  gating rule of `TESTING.md` for container-backed tests does not apply);
  `restore=true` and the lock and ordering mutants are killed by the unit test
  only.
  Step 16, the loaded-edits regression: the matrix is 218 cases (208
  distinct); the module header claims no `InMemoryProject` while the recents
  port uses it; two further equivalent mutants skip `captureLayout` and
  `publish_live_layout`; the equivalent mutant M-c
  (`reset_undo_and_slot(false)` in `apply_load_outcome`) is covered by that
  step's commit body, and the plan's mutation list is wrong on that item.
  Step 17, the late initial placement: the partial-layout reopen leg is
  omitted, on the premise that adding a table places the whole schema, with no
  named probe test pinning the premise; the baseline re-stamp mutant is killed
  only by the seeded walk; `initialize_layout` notifies no observer, so the
  bridge's dirty property is not re-derived after a late placement until
  `refresh_dirty`; `bump_schema_revisions` inside `ConfirmedWorkspace::restore`
  sees no revision change for a restored entry whose layout was filled in
  late. Before the late placement, a clean state could differ from an empty
  saved layout (5,182 clean states in 20,000 seeds; reopen auto-places), which
  is covered by that step's commit body.
- **Why they stand that way** — each is a test-gap, wording, runtime,
  driven-range-scope or equivalent-mutant item, or a deviation in file scope,
  that a per-step reviewer or validator raised, that no validator ruled
  over-flagged, and that was rated minor; none changes shipped behavior, and
  the arm named under step 10 is not part of that step's change. Items a
  validator ruled over-flagged get no entry, and for an item a validator ruled
  half true only the true half is recorded.
- **Recommendation** — KEEP. Nothing changes: every item stays unscheduled.
- **Grade** — low: the deferral changes nothing.
- **Where verified** — the per-step review cascade of each step: a fresh
  reviewer on the step's diff and a fresh validator re-driving its inputs, the
  coordinating session synthesising. The evidence of each item is the
  reviewer's or validator's own (counts, runtimes, mutants and line cites
  above); no item was re-driven for this entry. The deferral has no remedy to
  verify.

## `no-save-time-semantic-gate`

- **Decision** — whether Save runs the project reader's semantic validation
  and refuses to overwrite the last loadable state on disk with a model the
  reader would refuse.
- **How things stand** — `save_blocking`
  (`crates/app/src/project_service.rs:537-565`) calls `write_project`
  (`:553`) and then `adapter_fs::save_project` (`:554`), with no semantic
  pass between them; a model that fails the reader's checks therefore
  overwrites the last loadable state, and the next load refuses it. The
  editor does not produce such a model through its operations: the commit
  gate (`EditOperationService::apply`, `crates/core/src/editing/commit.rs:275`;
  `refuse_what_the_reader_would_refuse`, `:303-319`) runs every candidate, for
  every operation kind, through the reader's pass 2 (identities and
  references: `validate_model`, `crates/core/src/project/semantic.rs:914-919`,
  over `validate_assembled_project`, `:891-898`, the same function
  `load_project` calls at `:1027`) and refuses a candidate that pass refuses
  when the current model passes. The reclassification of the `external` flag
  closes the routes that make an external reference's target resolve, and the
  identity, partition-key, rename and removal-guard producers are closed at
  their source. The reader refuses states outside pass 2 that no gate
  reuses: a schema name containing a newline saves and fails the manifest
  path pattern on load (`docs/reference/manifest.schema.json:37`), and a
  JSON-Schema pass-1 or layout failure that an edit could produce is
  unmeasured. A schema name containing `/` or `\` is refused at Save by
  `write_project` (`crates/core/src/project/writer.rs:165`, over
  `crates/core/src/project/manifest.rs:123-128`), not by any gate.
- **Why they stand that way** — a save gate would call the same pass 2 the
  commit gate already enforces on every commit, so on every model the editor
  produces it adds no refusal. Its only added refusals fall on a model that
  already fails pass 2. Such a model does not come only from the commit
  gate's lazy guard being off (the guard commits whatever it is given while
  the current model is already invalid, so that a model that does not load
  stays editable); it also enters as an initial, imported model the gate
  never saw (`EditOperationService::new`, `commit.rs:173`, takes the initial
  model with no gate), and the lazy guard then keeps it editable. On either
  route a save gate would make that model unsaveable. States the reader
  refuses outside pass 2 stay unchecked with or without a save gate, because
  a save gate reuses pass 2 only. The operator ruled the joint OD-1/OD-7
  question of what the editor may commit that the reader refuses: half 1
  option (C), half 2 option (a), a refusal at commit and no other
  mechanism, on the coordinating session's recommendation
  (`plans/plan-readiness-fixes-reverification.md`, the joint OD block,
  "Ruled by the operator"). Option (a) does not name Save; the save-time
  gate is the separate option (c).
- **Recommendation** — KEEP. Save runs no semantic gate. The CHANGE design is
  refused for the reason above: a public `validate_model` re-exported from
  the `project` module, a `ProjectSaveError::Semantic` variant, an
  exhaustive arm in `map_save_result` and a key in `PROJECT_ERROR_KEYS`,
  two catalog keys, and a third exception in the Save exception list of
  `specs/project-save-load/spec.md` with its plan, diagrams and traceability
  synced, about 13 files. A full adapter-level load after writing is also
  refused as a remedy. What KEEP changes: one register entry.
- **Grade** — low: nothing changes beyond the entry.
- **Where verified** — the cause was re-read at `project_service.rs:537-565`
  (the two calls at `:553-554`, nothing between them), `writer.rs:165` and
  `manifest.rs:123-128` (the `/` and `\` refusal), `manifest.schema.json:37`
  (the path pattern), `semantic.rs:891-919` and `:1027`, and
  `commit.rs:275-279` and `:303-319` (the gate and its lazy guard). The
  remedy's premise, that the commit gate covers every operation kind, is
  the driven range of commit `a7a15e1` (52,660 inputs per build over 33
  fixture-derived models, built with the gate on and neutralized against an
  independent JSON walk: no disagreement, no gate-only refusal, every
  committed state loads, no delete refused) and the cascade of that step,
  whose reviewer and validator are independent of the pass that wrote this
  entry. Not run: a save over a model that already fails pass 2, a save of a
  schema name containing a newline followed by a load, and any edit that
  produces a JSON-Schema pass-1 or layout failure. The CHANGE design's file
  count is the plan's estimate and was not built.

## `readonly-recovery-artifact`

- **Decision** — whether `load_project` must open a non-writable project
  directory whose public file set is complete but which still holds a private
  recovery artifact that recovery cannot remove: a stale
  `.pg-schema-save-preparing` directory, or a committed but unretired
  `.pg-schema-save-pending` journal.
- **How things stand** — `load_project` locks the directory and runs recovery
  before its first read, and maps a recovery failure to
  `LoadProjectError::ReadFile` (`crates/adapter-fs/src/load.rs:107-109`).
  Recovery discards an unpublished preparing directory
  (`crates/adapter-fs/src/recovery.rs:104` into `:37-44`, where only
  `NotFound` is tolerated) and retires a committed journal by rename (`:159`
  into `:46-51`); both mutate the directory, so on a non-writable directory
  the permission error propagates and the project does not open. A clean
  non-writable directory with no artifact still loads. Measured on a
  directory made non-writable with `chmod 0555` as an unprivileged user:
  - a stale preparing directory is refused naming that path; copied to a
    writable location, the copy loads the ORIGINAL set;
  - a committed unretired journal is refused naming `.pg-schema-save-pending`;
    copied to a writable location, the copy loads the OLD set, not the new
    one, because recovery decides commit by comparing the manifest inode with
    the journal's recorded inode (`recovery.rs:131-132`) and a copied
    directory has new inodes, so the copy is read as uncommitted and rolled
    back to the previous save, with no notice.

  The rendered dialog shows the artifact path: `map_read_error`
  (`crates/app/src/project_wiring.rs:265-277`) builds the detail as
  `path: source` and `error-project-load-read`
  (`crates/ui/resources/i18n/en.ftl:49`) interpolates it. Driven through the
  production composition (a real `ProjectService` behind `ProjectBridge`, the
  shipped `ProjectController.qml` and `ProjectMessageDialog.qml`, offscreen
  Qt) on a `0555` directory as an unprivileged user, the dialog's message
  reads "The project directory could not be read:" followed by the path of
  the artifact and "Permission denied (os error 13)", for a stale preparing
  directory (`.pg-schema-save-preparing`) and for a committed unretired
  journal (`.pg-schema-save-pending`).

  The refusal does not leave the directory untouched. `remove_preparing` may
  already have deleted staged children of the preparing directory before the
  final `rmdir` fails, and an uncommitted journal on a partly writable tree
  may already have restored `schemas/*` before the failure at the root; in
  that case the refusal names the first destination recovery cannot write (a
  public file at the project root), not the journal. What
  holds is that no file of the committed public set is lost and a retry is
  safe. The heal is to make the directory writable in place (`chmod`, or a
  read-write remount where the media allows it) and then open it. Copying a
  directory that holds a pending journal rolls the copy back to the previous
  save with no notice (for a first save there is no previous save, so the copy
  recovers to no project and its load fails with `NotFound`), on writable
  media too (a git checkout, a backup restore, any file-level copy). Deleting `.pg-schema-save-pending` by hand is
  not an exit: the user cannot tell a committed journal from an uncommitted
  one, and deleting an uncommitted one leaves a hybrid file set. On media that
  cannot be made writable (read-only archives, optical or hard read-only
  devices) the project has no in-app exit: the newest set is stranded, not
  lost. The loader before commit `5f4532d` (the recovery rewrite) read
  only the files the manifest names and opened such a directory, so the
  refusal is a regression for read-only media. Saving onto such a directory is
  impossible either way.
- **Why they stand that way** — only recovery-before-read is decided
  (`specs/project-save-load/plan.md:18`; `docs/reference/model-files.md:7`).
  The outcome for a complete set on a directory recovery cannot write is not
  decided anywhere. The refusal is the recovery-failure sentence of
  `docs/reference/model-files.md:9` (recovery failures retain the journal and
  refuse to consume the file set, reporting the exact failing path) applied to
  a directory recovery cannot write, and it stands in tension with
  `specs/project-save-load/spec.md:43` ("remains fully loadable"): the two
  approved documents disagree for exactly this case. A load-only tolerance
  would reopen a recovery path that the recovery campaigns drove over about
  13,900 fault scenarios and 5,400 real kills (the reviewers' reported
  figures, not re-driven), and would need the uncommitted-journal and symlink
  guards re-proved. The trigger is narrow: a crash during a save, followed
  later by a read-only mount of the same directory. No product requirement
  or specification sentence requires a read-only project directory to open
  (`specs/project-save-load/spec.md:61` and `plan.md:58` cover the
  not-writable case for save only). The KEEP is a tier-1 accept resting on
  that rarity and on the absence of such a requirement; it is not a claim
  that read-only media is supported.
- **Recommendation** — KEEP the refusal, with no production code change,
  graded minor. The plan's re-derivation clause was triggered by the
  measurement that the copy of a committed-journal directory rolls back to the
  old set, and it resolved as KEEP. The CHANGE arm, a load-only tolerance, does
  not remove that rollback: the inode-based commit proof makes any file-level
  copy of such a directory roll back under both arms. It costs eight files and
  the uncommitted F02 campaign harness, and it reopens a verified recovery path
  for a rare trigger. What KEEP changes, in one stage:
  - this entry;
  - `docs/reference/model-files.md:9`: the refusal sentence is narrowed to
    state that recovery needs write access and that a non-writable directory
    which still holds an artifact is refused naming it, and it states the
    inode-based commit proof and the rollback of a file-level copy; `:7` is
    unchanged;
  - `specs/project-save-load/spec.md:43`: one qualifying clause, so the
    criterion holds once the directory is writable and recovery can run;
  - three tests in the `crates/adapter-fs/src/save.rs` test module: a
    non-writable directory holding a stale preparing directory is refused with
    `ReadFile` naming it and loads the original set once writable; a
    non-writable directory holding a committed unretired journal is refused
    naming it and loads the new set once writable; a writable directory
    discards a stale preparing directory and loads. Mutation proofs: deleting
    `remove_preparing(dir)?` at `recovery.rs:104` fails the first and the
    third; swallowing `PermissionDenied` in `remove_preparing` fails the
    first; ignoring the error of the `retire(dir)` call at `recovery.rs:159`
    fails the second.

  The diagrams (`docs/c4/project-save-load-c3.puml`,
  `docs/mermaid/project-save-load-diagrams.md`) depict recovery before every
  read, which stays true for a writable directory, so they are not
  regenerated; the traceability matrix carries no row for criterion 4 of that
  specification. Reported, not scheduled, each outside this stage and each
  the coordinating session's to grade and schedule:
  - the copy rollback caused by the inode-based commit proof, a defect of its
    own that affects any file-level copy of a directory holding a committed
    journal; its remedy is a change to recovery, graded moderate;
  - the dialog hint: one clause in the generic `error-project-load-read` text
    (`en.ftl` and `pt-BR.ftl`) saying that a read-only directory must be made
    writable in place and must not be copied; graded minor (a catalog edit).

  The first two tests pin accidental behavior, not a decision about read-only
  media, and invert if a load-only tolerance ever lands. Reopening trigger:
  opening read-only archives becomes a supported product input. The decision
  is then re-derived toward the load-only tolerance, which needs
  `specs/project-save-load/spec.md:43` as a further changed file, the third
  test above kept as it stands, tests that load mode
  still refuses an uncommitted journal and a symlinked `schemas` directory on
  a `0555` directory, a mutation proof that the symlink validation is skipped
  in load mode, and the recovery fault campaigns re-authored.
- **Grade** — minor: documentation that qualifies one approved acceptance
  criterion, plus three tests in an existing module, and no production code.
- **Where verified** — the cause was read at `load.rs:104-111`,
  `recovery.rs:37-51`, `:100-106`, `:131-136` and `:155-159`, and at
  `project_wiring.rs:265-277` and `en.ftl:49`. The refusal of each artifact
  kind on a `0555` directory, the original set loaded by the copy of a stale
  preparing directory, and the old set loaded by the copy of a committed
  journal were measured by the stage's executor, and the three mutation
  proofs above were run against the three tests. The rendered dialog was
  driven in the heal verification, with the shipped `ProjectController.qml`
  and `ProjectMessageDialog.qml` over the real `en` catalog, and shows the
  artifact path for both artifact kinds: "The project directory could not be
  read: " followed by `.pg-schema-save-preparing` or
  `.pg-schema-save-pending` and "Permission denied (os error 13)". That
  measurement is not committed as a test. An independent pass re-derived the
  decision from the measured heal state: an od-gate panel of three
  adversarial lenses and a critic verified the cause (`recovery.rs`,
  `load.rs`, `save.rs`, `project_wiring.rs`) and the remedy (the three tests
  and their mutation proofs). It read the code, the plan and the recorded
  measurements and did not run them. Not driven: the reported dialog hint.

## `minor-review-items-of-steps-19-23-left-unscheduled`

- **Decision** — whether to schedule the minor items the per-step reviews of
  steps 19 to 23 of `plans/plan-readiness-fixes-reverification.md` raised that
  map to no other entry, or to leave them unscheduled; and which grade step 22
  carries.
- **How things stand** — by step.
  Step 19, the detached extension: the extension's explanatory comment is not
  pinned by a test (the code keeps it); the first regression is red at the
  in-memory assertion, not at write-then-load; only 500 of the 2,916 driven
  deletes start from a model the reader accepts, because the `ExternalNamed`
  host puts `external: true` on a present schema. One item is a real gap: the
  schema-delete dialog does not list the detached extension, so the user
  confirms a delete whose effect on the extension is not disclosed before
  confirm; the extension is listed in the commit's `changed` set and the
  detach is exact under undo and redo. The step's commit body accepts it; it
  is not an item of step 19's repair.
  Step 20, the external-flag reclassification: three lossy-rebuild mutants
  outside the step's list survive (a trigger's `constraintTable` when only the
  function flips, a sequence's `min_value`, a sequence's `data_type`), because
  the lossless fixture uses the substituted values; no committed test drives
  more than one flipped foreign key in a single commit, so the de-duplication
  mutant and the first-flip-only column-check mutant survive;
  `rewrite_schema` deep-clones every schema when nothing flips (O(model), +0.55
  ms p95 measured); the mutant `self.flips.clear()` is equivalent. The
  code-level C4 naming two seam types the code does not have is resolved by
  the documentation commit that carries this entry, so it has no item here.
  Step 21, the commit gate: a mutant that skips Delete candidates is not
  pinned, because no Delete witness can be built through `apply`; a gate
  refusal anchored at a rendered field of a Partition or Table Update also
  raises the generic banner `error-edit-invalid-elsewhere`; the lazy
  current-state guard is silent on test fixtures that already hold a duplicate
  id; the edit-commit flowchart's new gate node hangs on a terse decision.
  Step 22, the specific banners: the table-like Update fallback ignores the
  diagnostic kind, so a refusal of `ExternalReferenceResolves` anchored at an
  unrendered field of the drafted table shows the generic key; the field-less
  Warning and `confirm_delete` mutants are equivalent (no field-less Warning
  producer exists, no Delete refusal is constructible);
  `error-edit-external-resolves-elsewhere` is reached only by the mapping unit
  test, because under the ruling that reclassifies the flag no driven input
  produces such a refusal.
  Step 23, the property test: the plan's mutation "drop step 6's seeding"
  cannot be killed from `crates/core`, because the seeding lives in
  `crates/ui`; no probe drives an Update that carries a reference field, so a
  gate that skips Update candidates is killed only by a `commit.rs` unit test;
  no generator arm makes a foreign key's referenced column absent; the
  property raised from 32 to 256 cases (about 0.5 s to 5.5-7.3 s) and the new
  exhaustive test (6.5 s standalone, about 29 s under the full workspace run)
  leave the core suite's wall time unchanged; `docs/decisions.md:620` still
  says the generator creates no sequences (a statement of an earlier entry,
  left as it stands). One item is a real weakening:
  since step 21's gate refuses a colliding create,
  `every_session_over_a_reloaded_model_mints_unique_ids_over_a_seeded_range`
  (step 6) now tallies the refusals and no longer detects lost seeding. Its
  guard of the seeding is gone, and the seeding itself is unchanged.
  File-scope deviations, content correct: the commit of step 20 (the external
  flag's reclassification) also edits `docs/c4/model-editing-c3.puml`, which
  step 21's file list owns (three added lines: a component, a relation and a
  note bullet naming the reclassification); the commit of step 21 edits
  `crates/ui/src/edit_session_bridge.rs`, which step 21's file list omits (one
  added line in its test module, which ticks the trigger function external
  where a test had committed a refused state).
  The step 22 grade: the commit body of step 22 records "minor"; the plan's
  step 22 reads "moderate".
- **Why they stand that way** — each minor item is a test-gap, wording,
  runtime, mutant-equivalence or file-scope item that a per-step reviewer or
  validator raised, that no validator ruled over-flagged, and that was rated
  minor; none changes shipped behavior. The two real items are not test gaps.
  The undisclosed extension in the delete dialog is a disclosure gap of a
  behavior the step shipped. The lost seeding detection is a guard that the
  next step's gate disarmed: the property still passes when seeding is
  removed. Neither is repaired by the step that raised it, and neither was
  scheduled by a decision since. For the grade of step 22: the commit body
  grades by the reach of the change as built, the plan by its estimate before
  it was built. The change as built is one function widened and one assignment
  in one existing branch of `crates/ui/src/edit_session_state.rs`, two
  catalog keys in two locales, and tests; no bridge property, no QML file, no
  production crate other than `ui`, no persisted shape and no behavior of the
  commit changes, because the gate's refusals already existed. `confirm_delete`
  now sets a banner on a refused delete where it set none before; that path is
  unreachable through `apply`, since no Delete refusal is constructible.
- **Recommendation** — KEEP every minor item above at grade low: nothing
  changes, and each stays unscheduled. For the two real items: they are real;
  scheduling their repair is a separate graded decision not taken here, and
  KEEP is not a claim that either is harmless. Their grades are given by what
  a repair would change. Restoring the seeding detection is test-only in
  `crates/ui` (a seeded range that tallies commits or asserts the minted ids
  over a path the gate does not refuse, with the mutation proof that removing
  the seeding fails it): minor. Listing the detached extension in the delete
  dialog adds a disclosed-effects list to the delete impact report, the
  bridge property and invokable, the dialog, catalog keys in two locales, the
  spec and its diagrams and tests: moderate, a size estimate not built. The
  file-scope deviations are KEEP, grade low: the content is correct. For the
  step 22 grade: KEEP the commit body's "minor" as the grade of the change as
  built, which this entry verifies; the plan's "moderate" is its estimate
  before the build. Both grades are at or below the threshold at which the
  session decides, so no authority changes, and the plan text is not edited
  by this entry.
- **Grade** — low: the deferral of the minor items and the keeping of step
  22's label change nothing; the change step 22 made is minor, as verified
  above.
- **Where verified** — the per-step review cascade of each step: a fresh
  reviewer on the step's diff and a fresh validator, the coordinating session
  synthesising; the evidence of each item is the reviewer's or validator's own
  (counts, runtimes, mutants above) and was not re-driven for this entry. The
  file-scope deviations were read from `git show --stat` of the commits of
  steps 20 and 21 against the file lists of steps 20, 21 and 22 in the plan
  (`docs/c4/model-editing-c3.puml` appears in step 21's list only;
  `edit_session_bridge.rs` in none). The grade of step 22 was read from the
  diff of its commit: four files (`en.ftl`, `pt-BR.ftl`,
  `edit_session_state.rs`, `model_editing_entry_points_qml.rs`), the
  production change confined to `unrendered_invalid_key`, a new
  `fieldless_refusal_key` and one assignment in `confirm_delete`. The remedies'
  grades are estimates and were not built.

## `import-wizard-cancel-race-flake`

- **Decision** — whether to schedule the repair of an intermittent failure of
  `the_wizard_flow_covers_success_blocked_cancel_and_step0_fallback_scenarios`
  in `crates/ui/tests/import_wizard_qml.rs`, or to leave it unscheduled.
- **How things stand** — the cancel scenario asserts that `resultKind` is
  `cancelled` after `cancelImport()` and a late outcome. In one of three
  full-workspace nextest runs it read `success`; in eight isolated runs it
  passed every time. The failure is a real race in the product, not only in
  the test. No entry records it, and the test is unchanged.
- **Why they stand that way** — the cancellation guard is a per-attempt token
  checked in `ImportWizardState::start_import` at
  `crates/ui/src/import_wizard_state.rs:382`, on the thread that delivers the
  outcome. `ImportWizardBridge::cancel_import`
  (`crates/ui/src/import_wizard.rs:523`) invalidates the token on the Qt
  thread. Between the two sits the closure that `on_complete` queues onto the
  Qt thread (`crates/ui/src/import_wizard.rs:455-456`), and that closure does
  not re-check the token. An outcome that passes the check before the cancel
  and runs after it therefore emits `importSucceeded`, and
  `ImportWizard.qml`'s `onImportSucceeded` (line 255) overwrites the
  `cancelled` result that `cancelTheImport` (line 210) set, and the retained
  workspace model is replaced by the late import. A user can reach this
  window by pressing Cancel as the extraction finishes. The test widens the
  window: its background thread delivers after a fixed 60 ms sleep, and the
  cancel runs through `Qt.callLater`, so on a loaded machine the two land on
  either side of the token check. The unit tests in `import_wizard_state.rs`
  cannot see it, because they drive the token on one thread.
- **Recommendation** — KEEP: nothing changes, and the repair is not scheduled
  here; scheduling it is a separate graded decision not taken here. KEEP is
  not a claim that the race is harmless: it is a product defect with a narrow
  window. The repair is to re-check the attempt token inside the queued
  closure on the Qt thread, before it touches the bridge or the workspace
  model, with a regression test that queues the outcome, cancels, then runs
  the queue and asserts no `importSucceeded` and an untouched workspace model.
  Its grade is minor: one guard in one closure in `crates/ui`, plus a test,
  with no persisted shape, no QML file, no other crate and no spec change.
  That grade is an estimate and was not built.
- **Grade** — low: leaving the flake unscheduled changes nothing.
- **Where verified** — read at source in `crates/ui/tests/import_wizard_qml.rs`
  (`scenario_cancel`, `FakeIntrospector::drain_extract`),
  `crates/ui/src/import_wizard_state.rs` (`start_import`,
  `invalidate_import_attempt`), `crates/ui/src/import_wizard.rs`
  (`start_import`, `cancel_import`) and `crates/ui/qml/ImportWizard.qml`
  (`cancelTheImport`, `onImportSucceeded`). The interleaving was derived from
  the code and the observed 1-of-3 failure and was not reproduced
  deterministically; the grade of the repair is an estimate.

## `deps-currency-residue`

- **Decision** — whether to schedule the dependency-currency residue that no
  change inside this repository can clear, or to leave it unscheduled.
- **How things stand** — `scripts/check-deps-currency.sh` exits 1. It prints
  no patch line; each of its 82 failing lines is a minor or major bump
  released more than 30 days ago, one line per locked copy of a crate. (a)
  One is a direct dependency: `testcontainers` 0.27.3 -> 0.28.0, which the
  latest `testcontainers-modules` (0.15.0) holds back by requiring
  `testcontainers ^0.27.0`; both crates are dev-dependencies of `adapter-pg`
  and `app`. (b) The other 81 are transitive and clear only when their
  parents release. Five properties of the script add to or distort the
  output: (c) it
  skips a dependency only when the locked version equals the latest, so the
  locked prerelease `bollard-stubs` 1.52.1-rc.29.1.3 is compared with the
  latest non-prerelease 1.41.0 and reported as a bump to a lower version;
  (d) it dates only the latest release, so a dependency whose latest release
  is inside the 30-day window is reported as a note even when an older
  release outside the window exists, so the gate never asks for the newest
  release outside the window; the repository adopts that release by hand
  (`jsonschema` 0.55.1, whose latest release is inside the window and stays
  a note); (e) it reports any `cargo audit --deny
  warnings` failure as "an advisory", though a yanked crate fails the same
  way; (f) its skip notes say "CI enforces this", while the repository holds
  no CI configuration (no `.github/`); (g) it writes the audit output to
  `/tmp/cargo-audit-out.$$`.
- **Why they stand that way** — (a) is a ceiling set by another crate: the
  repository cannot move `testcontainers` without `testcontainers-modules`
  releasing a version that accepts it. (b) is the same ceiling one level
  down. Items (c) to (g) are defects of the script, and changing the gate is
  not a repository bump. The gate stays red as it stands: it is never edited
  past, allowlisted or widened, because relaxing the dependency policy is the
  operator's.
- **Recommendation** — KEEP: nothing changes, and none of (a) to (g) is
  scheduled here. Fixing (c) to (g) is a separate graded decision not taken
  here; (a) and (b) clear when upstream releases.
- **Grade** — low: leaving the residue unscheduled changes no code and no
  persisted shape, and the dependencies it concerns are not security
  advisories.
- **Where verified** — the lines of `scripts/check-deps-currency.sh` that
  hold the equality-only skip (`[ "$latest" = "$version" ] && continue`), the
  audit failure message, the "CI enforces this" notes and the
  `/tmp/cargo-audit-out.$$` redirect; `Cargo.lock` for the locked
  `bollard-stubs`; the crates.io index for the `testcontainers-modules`
  dependency requirement and for the `jsonschema` release dates;
  the repository root for the absent `.github/`. The gate was run through a
  copy whose scratch path was redirected out of `/tmp`.

## `edited-expression-text-compared-as-stored`

- **Decision** — whether to leave unscheduled the remedy for the gap left by
  the DDL diff comparing user-edited expression text as stored. This entry
  decides only that deferral; whether to schedule a remedy stays open as a
  separate decision, the operator's by weight at the grade stated below.
- **How things stand** — the diff (`crates/core/src/ddl/change.rs`, `diff`)
  compares every expression field as text and never parses or rewrites it.
  Introspected and imported models hold those fields in PostgreSQL's deparsed
  `pg_get_*` form (ADR-008; `docs/reference/model-files.md`, `dataType`
  convention), so two states the server renders alike diff empty, and lists
  whose order PostgreSQL gives no meaning compare as multisets. An expression
  the user edits is stored as typed (`crates/core/src/editing/apply.rs`,
  "Expressions are not parsed"), and no component renders it in server form.
  The affected class is every field recorded in a server-deparsed form once
  the user has edited it: CHECK and domain check expressions, column defaults
  and generated expressions, a domain's default expression (`typdefault`,
  `crates/adapter-pg/src/introspection/domain_types.rs:23-27` and `:109`),
  index expressions and predicates, RLS `USING` and `WITH CHECK` clauses,
  trigger `WHEN` conditions, view and materialized-view queries, routine
  argument defaults, SQL-standard routine bodies
  (`pg_get_function_sqlbody`, `routines.rs:121-126`), partition keys and
  partition bounds, and every `dataType` field — a column's, a domain's base
  type, a composite attribute's, a routine argument's or return type, a
  sequence's (`docs/reference/model-files.md:96-104` for the first four and
  `:585` for the sequence; `format_type` at
  `crates/adapter-pg/src/introspection/sequences.rs:71`).
  `DataType::new` accepts any non-blank text
  (`crates/core/src/model/data_type.rs:31-38`) and the type picker is an
  editable combo box writing its edit text (`crates/ui/qml/TypePicker.qml:29`
  and `:58`), so `int` or `varchar(20)` is stored as typed. Such a field
  written `amount >= 0` diffs against the database's `amount >= 0::numeric`,
  and `int` against `integer`, as one Alter of its entity. The criteria
  it touches are `specs/ddl-generation/spec.md:43-44` (idempotence and
  round-trip), `docs/prd.md:347` (edit round-trip),
  `docs/adr/adr-009-diff-ddl-engine-own.md:59` and `:66` (normalization of
  server-rewritten expressions as an engine concern, via ADR-008),
  `specs/model-editing/spec.md:49` (edit round-trip) and
  `specs/live-sync/spec.md:46` (no drift right after a sync).
- **Why they stand that way** — the core holds no SQL parser, and a pure-core
  parser is refused; ADR-008 places normalization in introspection, which
  only the database side passes through. `specs/ddl-generation/tasks.md`
  task 7 closes on its literal scope, semantically equal server-rewritten
  states, pinned by
  `server_form_states_diff_empty_and_an_edited_spelling_alters`. The options
  weighed: narrowing the criteria above to server-form text; live-sync merging
  the server forms back into the model after a sync, consistent with its
  re-introspection and its history reset (ADR-011); a server round-trip
  renderer, rejected because it writes user SQL to the database; and a
  parser, refused.
- **Recommendation** — KEEP. Nothing changes; no remedy is scheduled. The
  `diff` doc comment states the input contract and this limit. Whether to
  schedule a remedy is not decided here and stays open as the operator's
  decision at the grade stated below.
- **Grade** — low for the deferral, because nothing changes: no code and no
  persisted shape. Scheduling any remedy is graded major and is the
  operator's by weight: every remedy either narrows accepted criteria of the
  PRD, an ADR and three specs, or adds a mechanism across live-sync or the
  edit path.
- **Where verified** — `od-gate` panel, adversarial lenses and a judge,
  for the cause and the deferral; the remedies were weighed, not driven.
  `crates/core/src/ddl/change.rs` (`diff` and its test
  `server_form_states_diff_empty_and_an_edited_spelling_alters`);
  `crates/core/src/editing/apply.rs:60` and `:75-80`;
  `docs/reference/model-files.md:119-127`; `routines.rs` and `tables.rs` under
  `crates/adapter-pg/src/introspection/` for argument defaults
  (`pg_get_expr(proargdefaults, 0)`) and partition keys and bounds; each cited
  criterion line read at source. The cascade validator re-read the affected
  class at the sources cited in How things stand.

## `routine-text-dependencies-unordered`

- **Decision** — whether to leave unscheduled the remedy for the ordering gap
  left by dependencies the DDL ordering cannot see, which sit only in
  expression or routine-body text. This entry decides only that deferral;
  whether to schedule a remedy stays open as a separate decision, the
  operator's by weight at the grade stated below.
- **How things stand** — the ordering (`crates/core/src/ddl/order.rs`,
  `order`) builds its graph from the model's structured references only. A
  dependency held only in text is not an edge: a CHECK, a column default, an
  index expression, an RLS policy, or a view that calls a function of the
  model keeps the diff's relative order, and the diff creates a schema's
  routines after its relations and drops them before
  (`crates/core/src/ddl/change.rs`, `push_schema_create` and its drop
  counterpart). Such a user is therefore created before the function it
  calls, and the function is dropped while its user still exists, so the
  generated script fails for such a model and
  `specs/ddl-generation/spec.md:39` (whole-model script applies to an empty
  database in dependency-safe order) does not hold for it. PostgreSQL
  resolves a SQL-standard (`BEGIN ATOMIC`) routine body at creation, so
  routine-to-routine and routine-to-relation references in such bodies are
  missing edges too, and the model holds no dependency list for a routine
  (`docs/reference/model-files.md`, functions and procedures) to supply
  them. A related limit of the same graph raises the opposite failure: a
  constraint, index, trigger, policy, or view depends on every column of the
  table it reads, a superset of the columns it names, because view
  dependencies are recorded at relation level only
  (`docs/reference/model-files.md:911`). A valid diff can therefore raise an
  `OrderingError` it does not need. A materialized view `m` that reads table
  `t` must follow every column of `t`, including a column `t.cx` typed by
  `m` that `m` never reads, while `t.cx` must follow `m`; the two form a
  false cycle, and a materialized view has no closing statement to defer.
  The `order` doc comment states the text limit and the column superset.
- **Why they stand that way** — no edge source exists for text: the core
  holds no SQL parser and a pure-core parser is refused, and the model files
  carry no routine dependency list. `specs/ddl-generation/tasks.md` task 8
  closes on the structured references the corpus defines. The options
  weighed: (a) routines before relations in the diff's kind order, plus
  `SET check_function_bodies = off` in the script header, as `pg_dump`
  does — partial, because it covers neither `BEGIN ATOMIC` bodies nor
  functions whose signatures use the model's own types, which must follow
  those types; (b) a routine dependency list in the model, a model-files
  amendment that introspection and the editor would then fill; (c) accept
  the limit and warn in the warnings channel of
  `specs/ddl-generation/tasks.md` task 16.
- **Recommendation** — KEEP / defer. Nothing changes; no remedy is
  scheduled. The `order` doc comment states the limit. Whether to schedule
  a remedy is not decided here and stays open as the operator's decision at
  the grade stated below.
- **Grade** — low for the deferral, because nothing changes: no code and no
  persisted shape. Scheduling any remedy is graded major and is the
  operator's by weight: every remedy either changes the shape of the
  generated script or needs a dependency source the corpus lacks.
- **Where verified** — `crates/core/src/ddl/order.rs` (`order` doc comment,
  "What no edge sees", and `collect_schema` for the edges a routine and a
  view carry); `crates/core/src/ddl/change.rs` for the per-schema kind order
  of creates and drops; `specs/ddl-generation/spec.md:39`;
  `docs/reference/model-files.md:911` for relation-level view dependencies.

## `generated-column-forward-reference`

- **Decision** — whether `specs/ddl-generation/tasks.md` task 10 renders a
  table created with its columns as one `CREATE TABLE` listing them, so that
  a generated column whose expression reads a column after it applies, or
  defers that form to task 13 and records the limit.
- **How things stand** — the emitter (`crates/core/src/ddl/emit.rs`, `emit`)
  renders a table the change set creates as one `CREATE TABLE` listing its
  columns (task 13), and a column added to a table that exists as its own
  `ALTER TABLE … ADD COLUMN`, in the order `ddl::order` gives, which keeps
  the model's column order (`attnum`, `docs/reference/model-files.md`,
  Table `columns`). A generated column may read a column after it:
  `CREATE TABLE d (gen numeric GENERATED ALWAYS AS (later * 2) STORED,
  later numeric)` applies on PostgreSQL 14 and 17, so a full script of such
  a model applies. As an `ADD COLUMN` before `later` exists it fails with
  `column "later" does not exist`, and so does one `ALTER TABLE` adding both
  with `gen` first; adding `later` first applies but gives `later` the
  lower `attnum`. A diff script that adds both columns to an existing table
  therefore has no form that keeps the model's order at all: no statement
  adds a column before an existing one. The test
  `a_generated_column_reading_a_later_column_added_beside_it_is_added_first`
  in `emit.rs` pins that output; the `emit` doc comment states the limit.
- **Why they stand that way** — the dependency sits only in the generated
  expression's text, which the core does not parse (a pure-core SQL parser
  is refused), so no ordering edge sees it, and per-column `ADD COLUMN` is
  the form the task 8 and 9 ordering contract gives every column. The
  remedy for a table created with its columns is the inline column list: an
  emitter and ordering change (the table's create then follows the types
  and sequences its columns need, and its column creates render nothing),
  touching no persisted shape and no corpus document. Task 13 needs that
  same form regardless: a partitioned parent cannot be created without its
  key columns (`CREATE TABLE p () PARTITION BY RANGE (k)` fails with
  `column "k" named in partition key does not exist`, and no `ALTER` makes
  a table partitioned), and a partition rejects `ADD COLUMN`. Building the
  form here and again for partitions would design it twice.
- **Recommendation** — KEEP / defer. Nothing changes in task 10 beyond the
  pinning test and the doc comment. Task 13 renders a table created with
  its columns as one `CREATE TABLE` listing them, so a full script of such
  a model applies and the round-trip family of task 17 need not exclude
  it. The diff-script case stays inexpressible: a generated column and a
  later column it reads, both added to a table that exists. It is a
  warning case of task 16, and task 17 excludes it explicitly, citing this
  entry; no fixture may depend on it silently.
- **Grade** — low for the deferral, because nothing changes: no code path
  and no persisted shape. The inline form task 13 takes is moderate:
  emitter and ordering only.
- **Where verified** — cause: the task 10 executor reproduced the failing
  `ADD COLUMN` and the applying `CREATE TABLE` in disposable PostgreSQL 14
  and 17 containers, together with the single `ALTER TABLE` in each column
  order and the resulting `attnum`; `emit.rs` (`create_table`,
  `add_column`). Remedy: the task 10 executor reproduced the
  partitioned-parent statement and a partition's refused `ADD COLUMN`
  (`cannot add column to a partition`) in the same disposable containers;
  `crates/core/src/ddl/order.rs` (`collect_table_members`, the column needs
  a table create would take on).

## `deferred-view-column-collation`

- **Decision** — whether `specs/ddl-generation/tasks.md` task 12 changes the
  model so that a deferred view's placeholder columns carry their collation,
  or defers that remedy and records the limit.
- **How things stand** — a view in a cycle is created in two statements
  (`crates/core/src/ddl/emit.rs`, `emit`, Views): an opening `CREATE VIEW
  name AS SELECT NULL::type AS column, …` and a closing `CREATE OR REPLACE
  VIEW` with the real query. The model's View and MaterializedView `columns`
  carry a name, a data type and a comment, and no collation
  (`docs/reference/model-files.md:909`, `:948`), so each placeholder column
  takes its type's default collation. When a real output column has another
  collation, PostgreSQL 15, 16 and 17 refuse the closing with `cannot change
  collation of view column "n" from "default" to "C"`; PostgreSQL 14 accepts
  the same pair. A full script of such a model therefore fails on 15+
  (`specs/ddl-generation/spec.md:39`). The `emit` doc comment states the
  limit. A view that is not deferred is created once with its real query and
  is unaffected.
- **Why they stand that way** — the opening can only spell what the model
  records, and the model records no collation for a view's column; the core
  does not parse the query to recover one (a pure-core SQL parser is
  refused). The remedy is a model-shape change: a collation field on view
  columns in `docs/reference/model-files.md`, which introspection
  (`pg_attribute.attcollation` against the type's `typcollation`), the model
  and the emitter would then carry, so that the placeholder is written
  `NULL::type COLLATE name`.
- **Recommendation** — KEEP / defer. Nothing changes in task 12 beyond the
  doc comment. Scheduling the remedy is left to the operator. Until then task
  16 warns on every deferred view that has columns, since the model cannot
  tell whether a column's collation differs and `emit` takes no target
  version, and the round-trip family of task 17
  excludes a model holding a deferred view with a non-default-collation
  column explicitly, citing this entry; no fixture may depend on it silently.
- **Grade** — low for the deferral, because nothing changes: no code path and
  no persisted shape. The remedy is estimated major and is the operator's: it
  amends a persisted model shape that introspection, the model and the editor
  carry.
- **Where verified** — cause: the task 12 executor reproduced the refused
  closing on disposable PostgreSQL 15, 16 and 17 containers and its
  acceptance on 14; the first stage of the cascade review reproduced it on
  disposable PostgreSQL 14, 15 and 17 containers, which refused the closing
  on 15 and 17 and accepted it on 14. `emit.rs` (`create_view`, the opening's
  placeholders). Remedy: `docs/reference/model-files.md:909` and `:948` for
  the column shape lacking a collation; `crates/adapter-pg/src/introspection/views.rs`
  for the view column read the field would extend.

## `partition-inherited-items-introspected`

- **Decision** — whether `specs/ddl-generation/tasks.md` task 13 changes how
  a partition's inherited checks and index clones reach the model, so that
  the model matches `docs/reference/model-files.md`, or keeps the shape the
  introspection gives and records the mismatch.
- **How things stand** — `docs/reference/model-files.md:253-269` says a
  partition's `constraints` and `indexes` hold only its own items
  (`conislocal = true`, or an index with no `pg_inherits` parent).
  Introspection keeps more: it drops a constraint row only where
  `conparentid` is set (`constraints_and_indexes.rs:1333`), which an
  inherited CHECK's is not (`conislocal` false, `coninhcount` 1), and its
  index query (`INDEXES_QUERY_*`, `:392-435`) has no `pg_inherits` filter,
  so a partition's index clones are kept. The emitter
  (`crates/core/src/ddl/emit.rs`, `emit`, Partitions) follows the shape
  introspection gives: `inherited_check` emits nothing for a partition's
  check named as a check of its parent, and `cloned_index` emits nothing
  for as many of a partition's indexes defined alike a parent index as the
  parent holds. Under the shape `model-files.md` describes, the index rule
  would leave out an index the partition declares on its own alike one of
  its parent's. Under the shape introspection gives, a partition index
  clone whose name is not the one PostgreSQL generates (an index the
  partition held before `ATTACH PARTITION`, attached under its own name,
  or a clone renamed by `ALTER INDEX … RENAME`) is skipped by
  `cloned_index`, PostgreSQL re-creates it under the generated name, and
  re-introspection reads a Drop plus a Create. That case is task 16's
  warning (a partition index alike a parent index, under a name other than
  the generated one, is created under the generated name) and task 17's
  explicit exclusion (no round-trip fixture holds such an index), citing
  this entry. A partition whose parent the target model does not hold is
  matched against nothing, so its inherited checks, index clones, and
  row-trigger clones are stated again and fail (`constraint … already
  exists`, `relation … already exists`); that case is likewise task 16's
  warning and task 17's exclusion.
- **Why they stand that way** — the introspection filter was written
  against the constraint rows that carry `conparentid` (UNIQUE, PRIMARY
  KEY, FOREIGN KEY clones), and a CHECK never sets it; the index clones
  were never filtered. Both are introspection's, not the emitter's. The
  options: (a) an introspection filter on `conislocal` and on a
  `pg_inherits` index parent, which changes what a resave persists for
  every model with partitions; (b) a `model-files.md` amendment stating the
  shape introspection gives.
- **Recommendation** — KEEP / defer. Nothing changes beyond the emitter's
  two skips and the `emit` doc comment, which cites this entry. Choosing
  (a) or (b) is the operator's.
- **Grade** — low for the deferral, because nothing changes: no persisted
  shape and no introspection code. Either remedy is estimated at least
  moderate and possibly major, since (a) changes what a resave persists and
  (b) amends a persisted-shape reference, and is left to the operator.
- **Where verified** — cause: the task 13 executor read
  `crates/adapter-pg/src/introspection/constraints_and_indexes.rs:1333`
  and the index queries at `:392-435` (`INDEXES_QUERY_V15_PLUS` and
  `INDEXES_QUERY_V14`), and read back on disposable PostgreSQL 14 and 17
  containers a partition's inherited check (`conislocal = f`,
  `coninhcount = 1`) and its parent's index clones attached under
  generated names; the cascade's stage-2 validation re-read both sources
  and `docs/reference/model-files.md:253-269`. Remedy: the same
  sources, and `emit.rs` (`inherited_check`, `cloned_index`) for the
  emitter's dependence on the shape.

## `partitioning-change-not-rebuilt`

- **Decision** — whether to leave unscheduled any remedy for a table whose
  partitioning strategy or key changes, or which becomes or stops being
  partitioned. This entry decides only that deferral; whether to schedule a
  remedy stays open as a separate decision, the operator's by weight at the
  grade stated below.
- **How things stand** — the diff reads such a table as changed
  (`crates/core/src/ddl/change.rs`, `attrs_differ`), and the emitter's
  table alter (`crates/core/src/ddl/emit/alter.rs`, `Alter::table`) emits
  nothing for the change. The `emit` doc comment states it, and
  `specs/ddl-generation/tasks.md` task 16 warns about it. The diff script
  therefore does not bring the database to the model state for this class,
  and a second diff against the database the script produced is not empty,
  so `specs/ddl-generation/spec.md:42-43` (diff completeness and
  idempotence) is unmet for it. The case is expressible only destructively.
- **Why they stand that way** — PostgreSQL has no in-place form: no
  `ALTER TABLE` makes a table partitioned, plain, or otherwise partitioned.
  The only form is dropping and re-creating the table, and `DROP TABLE`
  takes the partitions with their rows and the sequences the table owns,
  and is refused while a foreign key references the table (checked on a
  live PostgreSQL 17). The change set carries no Change for a partition
  that did not change itself, so a rebuild must reach the partitions on its
  own. A key that differs only in text, a column renamed through
  `crates/core/src/editing/rename.rs` (the key remap around `:426-427`) or
  an expression key spelled another way, would then trigger a destructive
  rebuild. This revises, for this class and for these reasons, the
  "rebuild with a warning" note in the "Context for later tasks" of commit
  `9eb1221`. The options weighed: (a) a full table rebuild, which suppresses
  the table's member changes, recurses into its partitions, re-owns its
  sequences, and adds ordering edges and a table deferral — major; (b) a
  narrow rebuild for a table with no partitions and no referrers, whose
  predicate keeps growing (owned sequences, readers, row-type users,
  renamed keys, expression keys) and which would still need this entry for
  the remainder; (c) accept the limit and warn.
- **Recommendation** — KEEP / defer. Nothing changes; no remedy is
  scheduled. Task 16 warns on the case, and the round-trip family of task 17
  excludes it explicitly, citing this entry; no fixture may depend on it
  silently.
- **Grade** — low for the deferral, because nothing changes: no code path
  and no persisted shape. Scheduling any remedy is graded major and is the
  operator's by weight: every remedy rebuilds the table, drops partition
  rows, and changes the shape and ordering of the generated script.
- **Where verified** — `crates/core/src/ddl/change.rs` (`attrs_differ`,
  around `:1066-1069`); `crates/core/src/ddl/emit/alter.rs`
  (`Alter::table`); `crates/core/src/ddl/emit.rs` (`emit` doc comment,
  Partitions and Rebuilds); `crates/core/src/ddl/emit/tests/alter_and_drop.rs`
  (`a_changed_partition_strategy_has_no_statement`);
  `crates/core/src/ddl/order.rs` (`order` doc comment, Edges); the live
  check on PostgreSQL 17; the operator-decision panel (lenses, synthesiser,
  critic).
