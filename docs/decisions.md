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
