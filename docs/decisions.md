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
