# Re-verification repair plan

## Scope and authority

This plan repairs the defects that keep F03, F04, F05, F06, F08 and F12 of `plans/plan-readiness-fixes-code-quality.md` short of CLOSED, the regressions the repair of F01–F13 introduced, and the regression gaps the validators placed in must-fix. It is corrective work under the owning feature specifications, ADR-003, ADR-006, ADR-007, ADR-008, ADR-011 and ADR-012. It does not execute pending DDL, live-sync, data-browsing or theming tasks.

**Authorization.** Execution starts on a live operator instruction that names this plan, and that instruction is sufficient. The Session authorization paragraph of `AGENTS.md` makes every implementation grant a live one that is reconciled in each session; its standing text names `plans/plan-readiness-fixes-code-quality.md` and does not extend to this plan by itself. This plan does not amend `AGENTS.md`. Rewriting that paragraph to name this plan is a substantive `AGENTS.md` amendment that the operator makes or orders separately, as an exact diff; no step depends on it.

**Working tree.** The uncommitted ddl-generation work (`crates/core/src/ddl.rs`, `crates/core/src/ddl/change.rs`, `specs/ddl-generation/tasks.md`) and the untracked `.cursor/mcp.json` and `.cursor/skills/` are never staged, edited or reverted by any step. Stage paths explicitly and never use `git add -A` or `git commit -a`. No push, no tags.

**Evidence sources.** Every cause below was read at HEAD in the primary tree. The reproductions live in `tmp/reverification/<unit>.json` (the stage-1 review and stage-2 validation per verification unit: `project`, `ui-state`, `ui-lifecycle`, `editing-rename`, `editing-column`, `editing-sequence`, `introspection`, `fs`, `connection`, `audit`). The exact repro inputs live under `/home/mario/Projects/pg-schema-rv/<unit>/`. Treat both as read-only inputs. The "count to beat" figures in each step are the baseline case counts recorded in those files.

**How each step is written.** Each numbered step is one commit and one red-green-refactor cycle. It carries:

- the findings it closes and the owning contracts;
- the cause at `file:line`;
- the sizing tiers in cost order (1 accept it; 2 product or UX makes the case unreachable; 3 one line in something that already exists; 4 a new mechanism), with the reason each cheaper tier fails;
- the remedy and the remedies refused;
- the regression written first and proven red against the defect;
- the driven-range check, with its independent oracle and the case count to beat;
- the mutations the tests must kill;
- the documentation changes the amendment protocol requires;
- the grade, and what the review before merge must confirm.

**Refused remedies.** A refused remedy is not implemented. If the executor believes a refused remedy is right, it stops, reports the evidence to the coordinating session, and does not apply it. The same holds for any change outside the step's listed files.

**Grades.** Every change is graded per `AGENTS.md` "Operator decisions". At `moderate` or below the coordinating session executes the step and records the six-field decision in the commit body. Above `moderate`, or where the change is one of the three things the operator owns at every grade (a substantive amendment to `AGENTS.md`, money, the security surface), the step is the operator's until the operator rules. Steps 1–19 and 25 execute autonomously once the plan is authorized: step 19 executes OD-2 option (ii) and step 25 executes the OD-6 KEEP, each as the session's decision under the threshold sentence, and each records its six-field decision in its commit body. Step 26 (the OD-6 CHANGE) is graded moderate and is also the session's, and it runs only if the OD-6 decision is re-derived to CHANGE. Steps 20–24 execute the operator's ruling of the joint OD-1/OD-7 question, which each quotes in its commit body. A step that reaches a stated stop condition stops without committing and returns its measured state to the coordinating session; where the stop condition is a measured reach above `moderate`, the decision returns to the operator.

**Style.** Rust follows `docs/standards/RUST.md`; bridge code follows `docs/standards/CXX-QT.md`; QML follows `docs/standards/QT-QML.md`; tracing and error types follow `docs/standards/logging-errors.md`; tests follow `docs/standards/TESTING.md`. Property tests commit their persisted failure seeds. No remaining step adds a dependency or changes a `Cargo.toml` or `Cargo.lock`. `proptest` is a dev-dependency of `crates/core` only (`crates/core/Cargo.toml:36`), and outside `crates/core` a driven generator is a seeded in-test enumeration over a local deterministic generator with committed seeds. `serde_json` is a dependency of `crates/core`, `crates/adapter-fs` and `crates/adapter-config`, and, as `serde_json = { workspace = true }`, a dev-dependency of `crates/adapter-pg` (a `Cargo.lock` edge only, no new crate; the step 5 round-trip test is its one reader). `crates/ui` and `crates/app` do not have it, so an oracle that reads written project files with `serde_json` lives in `crates/core` or in the `crates/adapter-pg` tests.

### Ordering and shared contracts

The coordinating session applies these integration rules. Independent steps may be prepared concurrently in disjoint files, but each commits separately and in the numbered order. The one exception is the OD-6 step (25 or 26), which lands as soon as step 18 has landed.

- **Order.**
  - Step 1 (lexer) comes first, so that step 5's fixture round trip imports through the lexer as step 1 leaves it.
  - Steps 2–5 settle the importer/loader contract before steps 6–8 change what the editor produces.
  - The rename steps (9–11) and the deletion steps (12–13) land before the commit-time reader gate (step 21). Step 21's equivalence run measures false refusals, and over-refusals still left in those paths would pollute it. Steps 9–11 also edit the same `EditOperationService::apply` flow that step 21 extends.
  - Steps 14–17 touch no core file.
  - Step 18 appends to `docs/decisions.md` after steps 1–17 have landed.
  - The OD-2 decision (step 19) and the external-flag half of the joint OD-1/OD-7 ruling (step 20) are applied before the gate (steps 21–23). The gate is therefore built once, against decided rules, and carries no interim refusal that a later decision would remove.
  - Step 24 runs after steps 21–23 when they run, and after step 18 in every case.
  - Steps 25 and 26 (OD-6) depend on step 18 and on no other decision, so the OD-6 step does not wait for the joint question. Every `docs/decisions.md` append is added at the end of the file in the order the appending steps land, so the register stays newest last.
- **Who decides what.** The joint OD-1/OD-7 question is ruled by the operator, by weight (graded Major): half 1 option (C), half 2 option (a). OD-6 (graded Minor, KEEP) and OD-2 (graded Moderate, option (ii)) are the session's decisions under the threshold sentence of `AGENTS.md` "Operator decisions": the session executes the recommendation and reports it as done. Half 1 fixes what re-creating `public` does after an OD-2 option (ii) detach: under (C), the ruled outcome, the editor reclassifies the detached extension in the same commit, so the re-create commits and loads (under (A) without the atomic edit the re-create would be refused at commit, the (A) deadlock exited in three edits; under (A) with the atomic edit it would reclassify the extension; under (B) the reader would tolerate it). OD-2's recommendation is (ii) under every half-1 outcome, and its re-create behavior follows the ruled half 1 (C). Step 19 (OD-2) lands before step 20 (half 1), in numbered order. The per-route gate option (d) and the Delete gating derive from OD-2's answer; with (ii) the Delete gate is inert on the driven range; OD-2 option (iii) is one branch in `apply_delete` and does not wait for the gate.
- **One rule source.** After step 21, `crates/core/src/project/semantic.rs` is the single rule source for both the project reader's pass-2 families (identities and references) and the editor's commit refusals. A later step that changes a function body in that file re-runs step 21's equivalence check and step 4's mutation table in the same step. Step 4's mutation table is the mutant list of step 4, killed by the `negative_regressions` tests in the `semantic.rs` test module (`cargo nextest run -p pg-schema-core -E 'test(project::semantic)'`). A visibility-only change (a `pub` widening and a re-export, with no body change) does not trigger the re-run; the review confirms that the diff is visibility and re-export only.
- **Serialized files.** Steps that share a file run in the order listed, and each re-runs the named check.
  - `crates/core/src/editing/impact.rs`: steps 13, 19. Each re-runs the analyze-equals-cascade invariant. Step 20 does not edit this file under any option, because its reads of the `external` flag go through impact's own recomputed graph.
  - `crates/core/src/project/semantic.rs`: steps 2, 4, 6, 20 (options (B) and (C), and (A) with the atomic edit), 21, 24. Step 6 re-runs step 4's identity-family mutants against the extracted visitor. Step 20 re-runs step 4's mutation table with the external rows as ruled. Step 24's change is visibility-only when step 21 has run.
  - `crates/core/src/editing/commit.rs`: steps 19, 20, 21. Step 20 adds its regressions to the `commit.rs` tests under every option, and changes production code there under (C) and under (A) with the atomic edit.
  - `crates/core/src/editing/validation.rs` and `crates/core/src/project.rs`: steps 20 (under (C) and under (A) with the atomic edit: a `pub(super)` diagnostic constructor, and the `pub(crate)` lookup re-export), 21 (the new `DiagnosticKind` variants, reusing or adding the field-less constructor, and `validate_model`'s re-export), 24 (visibility only).
  - `crates/core/src/reverse_engineering/orchestrator.rs`: steps 3, 20 (options (C) and (A) with the atomic edit). Step 20's change there is behavior-preserving for the importer: the orchestrator tests and step 5's round trip pass unmodified.
  - `crates/core/src/editing/rename.rs`: steps 9, 11, 20 (option (B) only). `crates/core/src/editing/rename/checks.rs`: steps 10, 11, 20 (option (B) only). Step 11 re-runs step 10's driven matrix; step 20 under (B) re-runs the step 9, step 10 and step 11 driven matrices.
  - `crates/core/src/editing/validation/contradictions.rs`: steps 12 (the `owned_by_parts` production change), 20 (under (C) only, the module doc at `:15-20`), 21 (the module doc). Step 12 re-runs its own driven matrix; steps 20 and 21 are comment-only there and re-run the module's tests.
  - `crates/ui/src/edit_session_state.rs`: steps 6, 7, 8, 11 (a comment), 19 (one call), 20 (under (C) and (A) with the atomic edit: the generic field-less clause in `unrendered_invalid_key`; option (A) also its disclosure surface), 21 (exhaustive diagnostic arms), 22.
  - `crates/ui/src/confirmed_workspace.rs`: steps 15, 17.
  - `crates/app/src/project_service.rs`: steps 14 (tests), 24.
  - `crates/ui/resources/i18n/en.ftl` and `pt-BR.ftl`: steps 21, 22, 24 (its CHANGE arm). Each re-runs the i18n completeness gate.
  - Shared documents: `docs/reference/model-files.md` (steps 2, 3 when it edits `:1113`, 20 under (B), 25 or 26); `specs/project-save-load/spec.md` (steps 24 under its CHANGE arm, 25); `specs/project-save-load/plan.md` (steps 5, 24 under its CHANGE arm, 26). Each step edits the file as it stands at its parent and runs `scripts/check-docs.sh --full`.
  - `docs/decisions.md`: steps 18, 20 (the KEEP arm of option (A) without the atomic edit), 24 (its KEEP arm), 25. Every append runs alone, one commit each, added at the end of the file in the order the steps land, with `scripts/check-docs.sh --full` run clean before each commit.
- **Shared tokenizer.** No step changes `identifiers()` or `references_column` in `crates/core/src/editing/rename/checks.rs`. Delete cascades (F06) and rename refusals (F05) share them. Step 11 adds a necessary-condition pre-filter that runs before `identifiers()` and leaves it unchanged.
- **Lexical conventions.** After step 1, both the adapter scanner and the core rename tokenizer read ordinary string literals in standard-conforming form. Neither may gain a backslash-escape or a two-reading mode.
- **One external-rule predicate.** The expected verdict for an `external:true` reference is expressed through one named test function per file, `external_reference_accepted(target_present: bool) -> bool`, whose body states the standing rule (`!target_present`): in the `semantic.rs` test module (`crates/core/src/project/semantic.rs:1474`, step 4) and in `crates/adapter-pg/tests/project_fixture_round_trip_integration.rs` (`:406`, step 5). Only a step-20 ruling of option (B) changes the rule, in exactly those bodies; steps 21 and 23 write their oracles against the ruled rule.

Integration rulings, with reasons:

- **Step 12 stays although step 21 would also refuse the unloadable commit.** Three reasons. First, the over-refusal step 12 removes (a sequence owned by a dotted namesake refuses every update of table `t`) happens inside the ruling-D1 guard, before step 21 runs, so only step 12 can remove it. Second, deleting the guard's sequence family in favor of step 21 would change operator ruling D1 (commit 909e373), and that is the operator's call. Third, step 21 depends on step 12 and lands after it, so step 12's driven matrix is measured before the gate exists.
- **Step 21's field anchoring is kept.** The generic banner key `error-edit-invalid-elsewhere` states that the cause lies outside the editor. For a reference on the drafted entity itself that statement is false, so those refusals are anchored at the field the editor already renders. The anchoring converts a JSON pointer suffix, and it adds no rule. For the same reason a field-less refusal whose cause the generic text misstates (a duplicate id, or an external reference that now resolves) renders its own static banner key (step 22), not the generic one.
- **The loader-side namespace fixes (steps 2 and 3) go in opposite directions.** The loader widens `constraintTable`, and the importer narrows the trigger function. In each half, the side that disagrees with PostgreSQL is the side that changes.
- **`validate_model` must be public if step 24 runs its CHANGE arm.** Step 21 makes it `pub(crate)`. Step 24 calls it from `crates/app`, so it widens it to `pub` and re-exports it from the `project` module. If step 21 has not run (half 2 ruled (c)), step 24 adds `validate_model` directly as `pub`.

## Accepted findings

| ID | Owner | Severity | Evidence at HEAD (input; observed vs expected) | Required behavior | Steps |
|---|---|---|---|---|---|
| F12-R1 | F12 | Major (regression) | `crates/adapter-pg/src/introspection/paren_text.rs:197-214`: when the standard reading is `Ok(Some)` and the legacy reading is `Ok(None)`, the result is `None`. Input on PG 14/16/17 (default `standard_conforming_strings=on`): `CHECK ("right"(name, 1) <> '\'::text AND name !~ '--'::text) NOT VALID`. Observed: stored with its `CHECK (` wrapper and ` NOT VALID` suffix, and the partition key is `[]` with its strategy kept. Expected: the inner expression, and the exact key list | Exact extraction of real deparser text under either string setting | 1 |
| F12-M1 | F12 | Major | Same resolution, plus the tail scan past the balancing parenthesis (`paren_text.rs:176-179`), reaches `triggers.rs:308-311`. At `:374` a WHEN clause is passed as `None`. Input: `... WHEN (new.name <> '\'::text AND new.name !~ '--'::text) EXECUTE FUNCTION rv.audit()`. Observed: an unconditional trigger, with no warning. Expected: the WHEN expression | Conditional triggers import with their condition | 1 |
| F08-M1a | F08 | Major | `crates/core/src/project/semantic.rs:682-692` resolves `constraintTable` against tables only. PostgreSQL 17 accepts `CREATE CONSTRAINT TRIGGER ... FROM` a view or a sequence, and the importer writes `external:false` for it (`orchestrator.rs:744`). The load is then refused with `MissingInternalReference` | Fresh imports of legal databases reopen | 2, 5 |
| F08-M1b | F08 | Major | `crates/core/src/reverse_engineering/orchestrator.rs:449-456` registers procedures in the trigger-function namespace. A trigger bound to an unmodeled extension function that shares its name with a user procedure is written `external:false`, and the load is refused | Same | 3, 5 |
| F08-D4 | F08 | Major | 23 of 28 per-check mutants of `semantic.rs` survive the suite, and a combined mutant leaves 1256/1256 tests green. No tracked test pairs `fixtures/*.sql` with `load_project` | Every loader check and the import-to-load contract are regression-guarded | 4, 5, 23 |
| F08-D2 | F08 | Major | Draft ids restart at `*_draft_0` in every app session (`crates/ui/src/edit_session_state.rs:647`, `:671`, `:689-692`). Session 2 over a saved model re-mints `tbl_draft_1`, and the load is refused with `DuplicateEntityId` at `/tables/1/id` | Minted ids never collide with loaded ids | 6; 21 (residual guard) |
| F08-P | F08 (D2 class) | Major | `load_create_partition` copies the parent's columns with their ids (`edit_session_state.rs:1591-1594`, `:4492-4496`, `:7088-7090`, `:7126-7128`; `crates/core/src/editing/apply.rs:1271-1280`). Established by reading; step 7's red run is its first reproduction | A created partition carries fresh column ids | 7 |
| UI-D8 | F08 | Major (regression) | The default extension draft sets `installSchema` to `public` with `external:false` (`edit_session_state.rs:6513-6521`, `:304-305`). Over a project without `public`, the save succeeds and the load is refused at `manifest.json /extensions/0/installSchema` | The default draft is a loadable state | 8 |
| F08-D3 | F08 | Major | The default trigger draft names the function `{schema}.fn`, which is absent (`edit_session_state.rs:6476`); a typed `installSchema`, `function` or `constraintTable` can name any absent target. Deleting a schema that hosts an extension leaves `installSchema` dangling: 6 of 976 deletes (`crates/core/src/editing/impact.rs:187-225`, `crates/core/src/editing/commit.rs:479-502`). The commit is accepted, and the saved project is refused on reopen | No commit produces a state the reader refuses | 19 (OD-2); 21, 22 (joint OD-1/OD-7, gate) |
| F08-D1 | F08 | Major | An editor commit leaves an `external:true` reference whose target resolves in the project: create schema `public` over citext `external:public`, or create `hr.employees` over an external FK. The reader refuses it (`semantic.rs:401-411`) | Editor and reader agree on the `external` flag | 20 (joint OD-1/OD-7); 21 for the tick-external route under options (A) and (C) |
| F05-D2 | F05 | Major | `crates/core/src/editing/rename.rs:242-256` maps `schema.old` to `schema.new` unconditionally. Renaming overload `notify(text)` repoints every trigger bound to the zero-argument `notify()` | Triggers stay bound to the overload PostgreSQL binds | 9 |
| F05-D3 | F05 | Major | `rename.rs:398-400` and `:590-595` write a new partition-key column name unquoted, and `rename/checks.rs:170-179` exempts it from every gate. A rename to `CreatedOn` stores a bare entry that reads back as `createdon`. A name with an unbalanced quote then blocks every unrelated rename | Refuse a new name PostgreSQL would quote | 10 |
| F05-D1/D4 | F05 | Major | `rename.rs:57-127` and `rename/checks.rs:297-383` detect only modeled names. Renaming `public` (which holds only extension objects) leaves `public.citext` column types and `util.next_code()` defaults unchanged | A schema rename retargets or precisely refuses every reference qualified by the old schema | 11 |
| F06-D2 | F06 | Major | `crates/core/src/editing/validation/contradictions.rs:342-348` splits `ownedBy` on the first two dots, so the ruling-D1 guard (`:252-259`) fails open for schema `a.b` or table `t.x`. It also over-refuses when `t` and `t.x` coexist | The guard compares the whole joined string, as the loader does | 12 |
| F06-D4 | F06 | Major | `impact.rs:708` strips a partition-key entry only when it equals the raw name. Import stores `"Order Date"`, so deleting the column leaves the entry | The ruled strip also matches PostgreSQL's quoted spelling | 13 (quoted half). The expression half is recorded in `docs/decisions.md` as `partition-key-expression-entry-on-column-delete` (commit d96eb71) |
| F06-M1 | F06 | Major | `crates/core/src/editing/impact/columns.rs:26-123` never reads `partitionOf`. Deleting a partitioned parent's column leaves the same-named column, and its partition-local CHECKs, on every partition (`tmp/reverification/editing-column.json` MISSED-1) | KEEP recorded in `docs/decisions.md` as `partition-column-delete-cascade` (commit 4672753), with its constraint on ddl-generation tasks 5 and 13 and live-sync. F06's MISSED-1 closes on that recorded KEEP. The entry preserves the CHANGE design for the stage that lands a column-delete control, where choosing it is the operator's by weight (the entry grades the CHANGE major) | None |
| F01-D3 | F01 | Major (regression gap) | Mutant M7 at `crates/app/src/project_service.rs:241` (layout capture made a no-op) leaves all 597 ui+app tests green | The layout half of the confirmed save is regression-guarded | 14 |
| F03-D4 | F03 | Minor (ground for PARTIAL) | `crates/ui/src/confirmed_workspace.rs:143-145` re-stamps the history entry that `initialize_layout` amends. Undo back to the saved entry after a late placement reads dirty. The ui-state validator names a second, narrower dirty defect, the load-window race (missed item 2), and its recommendation allows that race to be reported or recorded as a deferral; step 18 records it as an explicit F03 deferral (entry E11). F03 closes on step 17 plus that recorded deferral | Undo to the exact saved version clears dirty (`specs/project-save-load/spec.md:93`) | 17; 18 (E11) |
| REG-1 | F03/F09 | Minor (regression) | `ConfirmedWorkspace::install` (`confirmed_workspace.rs:68-87`) notifies no observer, and `crates/ui/src/project_bridge.rs:269-272` returns early. After a load or import, Edit-menu Undo/Redo stays enabled over an empty history. In scope through the ui-lifecycle must-fix list | Availability follows the history (`specs/undo-history/spec.md:43`) | 15 |
| F04-c | F04 | Minor (ground for PARTIAL) | Every `crates/ui/tests/project_save_load_qml.rs` test reaches dirty through `notify_imported`. The plan-named "loaded edits" regression is missing | A real load plus a confirmed edit drives the replacement prompt | 16 |
| F02-RO | F02 | Minor (regression) | `crates/adapter-fs/src/recovery.rs:37-51`, `:102-104`, `:159`; `crates/adapter-fs/src/load.rs:106-109`. A non-writable directory holding a complete set plus a stale `.pg-schema-save-preparing` or a committed `.pg-schema-save-pending` is refused | Session decision (OD-6, graded Minor) | 25 or 26 (OD-6) |

The `RUST_LOG` sensitivity of the default-logging test is unchanged: every verification run clears inherited `RUST_LOG`.

## Decisions before execution

Each block below is a record in the six fields `AGENTS.md` "Operator decisions" fixes, with the cost of each way forward inside it. The gate routes each by its grade: at `moderate` or below the session executes the recommendation and reports it as done; above `moderate` the decision is the operator's. The three things the operator owns at every grade (a substantive `AGENTS.md` amendment, money, the security surface) are engaged by none of the three blocks.

| Block | Grade | Whose | Status |
|---|---|---|---|
| OD-2, deleting a schema that hosts an extension | Moderate | The session's | Recommendation (ii); step 19 executes it, and its commit body carries the six-field record |
| Joint OD-1/OD-7, external references whose target enters the project, and what the editor may commit that the reader refuses | Major | The operator's, by weight | Ruled: half 1 option (C), half 2 option (a); steps 20–24 are unblocked and execute that ruling |
| OD-6, a read-only project directory holding a recovery artifact | Minor | The session's | Recommendation KEEP; step 25 executes it, and its commit body carries the six-field record |

No block is an open question to the operator. A session decision returns to the operator only if its measured reach exceeds `moderate`, as each block states. The execution order is the numbered order: steps 19, 20 and 21 edit the same `commit.rs` and land in it.

Steps 1–19 and 25 execute without operator input once the plan is authorized; steps 20–24 execute the ruled joint question.

### OD-2 — Deleting a schema that hosts an extension (`F08-OD2-schema-delete-hosted-extension`)

- **Decision.** When a schema is deleted, whether an extension whose `installSchema` is internal and names that schema is (i) cascade-removed with the schema, undo restoring it; (ii) detached to `external:true`; or (iii) whether the delete is refused.
- **How things stand.**
  - A user imports acme with `public` selected; the manifest carries citext, pgcrypto and btree_gist with `installSchema` `{public, external:false}`. Deleting `public` shows the schema's content in the impact dialog and no extension. The editor commits, the save succeeds, and the next open is refused with `MissingInternalReference` at `manifest.json /extensions/0/installSchema`.
  - Extensions are not on `SchemaModel`, so the delete cascade never visits them (`crates/core/src/editing/impact.rs:187-225`; the doc at `:201-203` states that an extension target is a no-op).
  - `apply_delete` handles an extension only as a direct target (`crates/core/src/editing/commit.rs:479-502`); every other target goes to `cascade(schemas, target)`, which never touches `extensions`.
  - Schema rename already retargets a hosted extension's `installSchema` (`commit.rs:517-525`), so the lifecycle is handled for rename and not for delete.
  - Reproduced in `tmp/reverification/project.json` D3 E4: 976 deletes, all committed, 970 reload and 6 do not (`public` in acme14, acme17, medium17 and rls17; `c` in syn14 and syn17).
- **Why they stand that way.**
  - The cascade was specified over schema content: `specs/model-editing/tasks.md` task 14, "schema delete as full-content impact".
  - The reader's resolution of `installSchema` (`crates/core/src/project/semantic.rs:618-628`) came later, with plan step 8 of `plans/plan-readiness-fixes-code-quality.md`.
  - The specification excludes the status quo and, without a new exception, (iii); it does not choose between (i) and (ii). `specs/model-editing/spec.md:48` ("a valid, saveable ADR-007 model at every point") and `:75` ("cascades consistently so the model never holds dangling references") exclude the dangling `installSchema`; `:43` and `:75` exclude a refusal, whose only exception (`:78`) covers external references. `:43`, `:75` and `:97` ("its whole content is the impact list") name FKs, views, triggers, partitions and sequence defaults, and never an extension. Both (i) and (ii) leave no dangling reference.
  - `docs/reference/model-files.md:466-480` states that extensions are database-scoped, not schema-scoped, and explains why extension recording exists: a surviving object's extension dependency must not be left "unrepresented anywhere in the project" when an install schema is deselected. That passage is the rationale for import deselection, not a rule for an editor delete. `:1339` defines `external` by state (`false` when the schema has its own entry in `schemas`, `true` when it does not).
  - Operator ruling D2 (commit 909e373, `impact.rs:135-138`) already chose PostgreSQL `DROP COLUMN ... CASCADE` mirroring, unconditionally, for a sibling column expression. It covers column expressions only, so it favors (i) without deciding it.
  - No ADR and no `docs/decisions.md` entry decides it.
  - PostgreSQL refuses `DROP SCHEMA` while an extension depends on the schema, and with CASCADE drops the extension. This is stated from PostgreSQL semantics and has not been driven.
- **Recommendation.** CHANGE: option (ii) under every half-1 outcome. Half 1 fixes what re-creating the deleted schema does once (ii) has detached its extension, and half 1 is ruled (C), so the re-create reclassifies the detached extension in the same commit. The session executes the recommendation (see the Grade), and step 19 carries it out.
  - What a re-create of `public` does after (ii) (citext `{public, external:true}`, the state the model had before `public` existed), per half-1 outcome:
    - (A) without the atomic edit: the re-create is refused at commit, because the reader rule stands (`semantic.rs:401-409`, `ExternalReferenceTargetsProject`) and (A) requires a commit gate. No unloadable project results. This is the deadlock that (A) already accepts for every external reference, exited in three edits (delete the extension, create `public`, recreate the extension as internal, which gives it a fresh id; or retarget `installSchema` to a present schema, create `public`, retarget back).
    - (A) with the atomic edit: the re-create reclassifies the detached extension in the same commit.
    - (B): the reader tolerates an `external:true` reference whose target is present, so the re-create commits and loads.
    - (C): the editor reclassifies citext to internal in the same commit.
  - Why (ii) under (A) without the atomic edit, weighed against (i):
    - (i) removes the extension row, so the domain `sales.email_address AS citext` and the columns typed with it keep depending on citext with no extension row anywhere in the project. That is the unrepresented-dependency case `model-files.md:466-480` names. The removal is also not recoverable once the session ends, because undo history is session-local (`specs/undo-history/spec.md:30`). Its one advantage is that re-creating `public` commits without a refusal.
    - (ii) keeps the dependency recorded, as `external:true` exactly as before `public` existed (the state an import with `public` deselected writes), and accepts the (A) deadlock on a re-create. That deadlock is the price of ruling (A) without the atomic edit, and it applies identically to every other external reference; it is not a new harm introduced by (ii). While the session lasts, undo restores the model.
    - The recommendation is (ii). (i) is the alternative if an editor-made deadlock on re-create is weighed above a dropped dependency record, and (iii) is the alternative if a refusal is preferred; either alternative is a change of the decision and is graded again before it runs.
  - Under (A) with the atomic edit, (B) and (C), which includes the ruled (C): (ii) is contract-literal (`model-files.md:1339` defines `external` by state), round-trip-exact (citext returns to `{public, external:true}`, which the reader accepts, `semantic.rs:410`) and the cheaper arm, 1 production file (`commit.rs`; see the alternatives). (i) remains available, with the counter-consideration below.
  - (i), the option with the most files, is specified in full because it is the PostgreSQL `DROP SCHEMA ... CASCADE` mirror; (i) and (iii) are both uncoupled from half 1:
    - `crates/core/src/editing/impact.rs`: Rust has no overloading, so the extension-aware pair takes new names, for example `analyze_with_extensions(schemas, extensions, target)` and `cascade_with_extensions(schemas, extensions, target)` (`&[Extension]` for analyze, `&mut Vec<Extension>` for cascade). The existing two-argument `analyze` (`:183`) and `cascade` (`:212`) stay as thin wrappers with unchanged call shape, so the existing impact tests keep it. A helper `hosted_extensions(extensions, schema_name)` matches `!install_schema().external() && install_schema().qualified_name() == target.name()`. The extensions are threaded through `Walk` (`:233`) and `transitive_impact` (`:262`), so analyze and cascade remain one computation, the module invariant. `apply_removals` (`:496`) filters schemas only, so the extension retain lives in `cascade_with_extensions`. The hook is for schema targets only: the extension ref does not go through `target_exists` (`:373`, false for `Extension`) or `one_hop`.
    - The row kind: `DependencyKind` has nine variants (`impact.rs:124-138`: `ForeignKey`, `Constraint`, `Index`, `View`, `Trigger`, `Partition`, `SequenceDefault`, `RlsPolicy`, `ColumnExpression`) and none describes an extension. Step 19 adds a tenth, for example `HostedExtension`, with the one-line enum edit in `docs/c4/model-editing-c4.puml` (the `DependencyKind` enum, `:64-74`). No `match` over `DependencyKind` exists at HEAD (`via()` is compared by equality in `impact.rs` only, and `impact/columns.rs` and `impact/sequence_defaults.rs` only construct variants), so a tenth variant breaks no arm. The row label and locale strings already exist (`DeleteImpactDialog.qml:59`, `en.ftl:311`, `pt-BR.ftl:273`), and the row label comes from the entity-kind slug (`edit_session_state.rs:7069-7076`).
    - `crates/core/src/editing.rs:53`: re-export the new names.
    - `crates/core/src/editing/commit.rs` `apply_delete` (`:479-502`): call the extension-aware cascade and report the removed extensions in the returned `changed`; undo restores them through the snapshot, which carries schemas and extensions (ADR-011).
    - `crates/ui/src/edit_session_state.rs:3989`: call the extension-aware analyze with `self.service.extensions()`. It is the only production caller of `analyze`.
    - `crates/core/src/editing/proptest_validity.rs`: the oracle has `EntityKind::Extension => false` at `:566`, and the generator never creates extensions (`run_script` starts from `EditOperationService::new(Vec::new(), Vec::new())`, `:835`), so an extension-aware oracle needs an extension-create step hosted in a generated schema and the extensions threaded through `entity_exists` (`:470`).
  - Cost of (i): 4 production files (`impact.rs`, `commit.rs`, `editing.rs`, `edit_session_state.rs`), about 60–130 production lines; tests in `impact.rs`, `commit.rs` and `edit_session_state.rs`, plus about 30–60 lines in `proptest_validity.rs`; 3–4 documents (`specs/model-editing/plan.md:49`, `docs/c4/model-editing-c4.md`, `docs/mermaid/model-editing-diagrams.md` at the dependents note, and `docs/c4/model-editing-c4.puml` for the variant); about 8–9 distinct files. The independent guard against this defect is a re-run of D3 E4 that loads each project, which lives in gitignored `tmp/` and is run by step 19.
  - Counter-consideration for (i), stated for the ruling: under (i) the extension row is removed while a domain and the columns typed with it keep depending on citext (`fixtures/acme.sql:60` has `CREATE DOMAIN sales.email_address AS citext`). That is the "surviving object's extension dependency unrepresented anywhere in the project" case that `model-files.md:466-480` names as the harm extension recording exists to prevent; the passage is rationale for import deselection, not a rule. Today the extension also stays on a schema delete, so the model still represents the dependency; (i) gives that up. Under (ii) the model keeps citext `{public, external:true}`, the exact state before `public` was created, which the reader accepts (`semantic.rs:410`). The D2 precedent favors (i) and does not decide it.
  - Alternatives:
    - (ii) detach to `external:true` in `apply_delete`, reported in `changed` (tier 3, one branch: each hosted extension's `installSchema` is rebuilt with `external:true`). 1 production file: `commit.rs`, where `apply_delete` holds the branch and rebuilds each hosted `Extension` with `Extension::new` over its public accessors and `Reference::with_external(true)`, the pattern `rename::schema_extensions` already uses (`rename.rs:590-602`, unchanged). No other production file is identified at source: `impact.rs` is not touched because `cascade` never visits extensions, and the two UI consumers of `changed` (`retain_committed`, `edit_session_state.rs:4112-4123`; `diagram_node_ids_for`, `:6720`) are kind-generic, and a direct extension delete already reports an extension ref there. The documents are the same as (i) except the C4 enum edit, which (ii) does not need. The delete dialog has no row kind for a detached entity, the gap `docs/decisions.md` records as `partition-key-delete-disclosure`. What a re-create of the schema does afterwards depends on half 1: see the Recommendation.
    - (iii) refuse the delete. It contradicts `specs/model-editing/spec.md:43` and `:75`, whose only exception (`:78`) covers external references, so it needs a new exception in the list under `:77` ("a schema delete that would leave an extension installed in the deleted schema is refused"), with its C4, Mermaid and traceability sync. It does not depend on the commit-time gate: `apply_delete` already returns `Result<_, CommitError>` with a `DeleteNoOp` precedent (`commit.rs:479-503`), and `confirm_delete` renders any non-`Invalid` error through `error-edit-apply-failed` (`edit_session_state.rs:4049-4062`, `error_mapping.rs:226-227`). A standalone (iii) is one branch in `apply_delete` and one new `CommitError` variant (about 10–20 production lines in `commit.rs`), a test, and the spec exception with its C4, Mermaid and traceability sync; it needs neither step 21 nor step 22. The cost is UX: the dialog invites a confirm that ends in the generic apply-failed banner, unless a specific message key is added.
- **Grade.** Moderate, on the weight of (i) (about 8–9 files, 60–130 production lines, against the 10 files and 1,126 insertions of D2, graded major); (ii), the recommendation, weighs less: 1 production file (`commit.rs`), tests, and the same documents as (i) minus the C4 enum edit, with no new mechanism, no format change and no spec exception. The change whole, (ii), sits at or below `moderate`, so the route is the session's: it executes (ii) and reports it as done, and step 19 carries it out. What the delete dialog lists and what survives a schema delete are user-visible, and that is weighed in the grade, not a separate route. If step 19's measured reach exceeds `moderate` (a production file beyond `commit.rs`, a spec exception, or a model-file change), the step stops and the decision returns to the operator. The alternatives (i) and (iii) are changes of the decision and are graded again before either runs; (iii) needs a spec exception, and (i) is graded on its own weight above.
- **Where verified.**
  - Cause and remedy verified by an independent `od-gate` panel, a pass other than the one that produced them.
  - Cause read at HEAD: `impact.rs:124-138`, `:183`, `:187-225`, `:233`, `:262`, `:373`, `:496`; `commit.rs:479-503`, `:517-525`, `:682-685`; `semantic.rs:401-410`, `:618-628`; `edit_session_state.rs:3989`, `:4049-4062`, `:7069-7076`; `error_mapping.rs:224-228`; `proptest_validity.rs:470`, `:566`, `:835`; `editing.rs:53`.
  - Contract read: `specs/model-editing/spec.md:42`, `:43`, `:48`, `:75`, `:77-78`, `:97`; `specs/model-editing/tasks.md:23` (task 14); `docs/reference/model-files.md:466-480`, `:1339`; `fixtures/acme.sql:60`.
  - Reproduced in `project.json` D3 E4.
  - The remedies' touch points and counts were read at HEAD; none was compiled or run.
- **Blocks.** Step 19 carries out the decision. Under (iii) the Delete leg of steps 21 and 22 is not needed; under (i) and (ii) the Delete gate is inert on the driven range. Independent of OD-6.

### OD-1 and OD-7 (joint) — External references whose target enters the project, and what the editor may commit that the reader refuses (`F08-OD1-external-flag-authority`, `F08-OD7-commit-time-reader-gate`)

- **Decision.** One question with two halves: what happens when an edit creates the target of an external reference (half 1, which fixes what re-creating a deleted schema does under OD-2 option (ii)), and what may the editor commit that the reader would refuse (half 2, whose Delete gating depends on OD-2's answer)?
  - **Ruled by the operator:** half 1 option (C), half 2 option (a). This block is a record, not an open question. Steps 20–24 are unblocked and execute that ruling: step 20 applies (C), steps 21–23 build the gate of (a), and step 24 takes its KEEP arm. The alternatives below record what was weighed and are not executed.
  - Half 1, the `external` flag, when an edit makes the target of an `external:true` reference resolve (a create, a rename onto the target, or a column add or rename for a column target):
    - (A) the reader rule stands and the commit is refused; the deadlock below is closed only by an atomic create-and-reclassify edit;
    - (B) the reader tolerates an `external:true` reference whose target is present, and the downstream consumers that trust the flag are changed;
    - (C) the reader rule stands, and the editor re-derives the flag on every Create and Update that makes a target resolve, with FK column checks.
  - Half 2, what the editor may commit that the reader refuses:
    - (a) refuse at commit: every operation's candidate runs through the reader's assembled-project validation, and a failing candidate is refused when the current state passes (steps 21–23);
    - (b) producer fixes only: steps 6–8, 19 and 20, and no gate;
    - (c) a save-time gate only (step 24's CHANGE arm);
    - (d) per-route choices, for example gate Create and Update but not Delete; the operator names whether Save is gated. Offered under OD-2 (i) or (ii), where no Delete candidate is refused in the driven range. Under OD-2 (iii) taken standalone, (d) also applies, because the Delete refusal is one branch in `apply_delete` and needs no gate.
- **How things stand.**
  - The reader refuses an `external:true` reference whose qualified name resolves in the assembled project, with `ExternalReferenceTargetsProject` (`crates/core/src/project/semantic.rs:401-411`; variant at `:278-288`). An absent external target passes (`:410`); an absent internal target fails with `MissingInternalReference` (`:413-422`).
  - The flag is defined as a truthful biconditional: `false` when the target has its own entry in the project, `true` when it has none (`docs/reference/model-files.md:201`, `:1339`). The import derivation implements it literally (`crates/core/src/model/cross_reference.rs:45-52`).
  - Downstream code reads the STORED `external` flag and treats it as truthful at seven sites in four files: `crates/core/src/layout/graph.rs:350` draws no diagram edge; `crates/core/src/editing/impact/columns.rs:49` skips an incoming FK on column delete; `crates/core/src/editing/rename.rs:492` and `:605` leave the reference unrenamed; `crates/core/src/editing/rename/checks.rs:138` (a trigger's function), `:280` and `:302` (a view's or materialized view's dependency references) skip an external reference in the rename refusal checks. `impact.rs:903` and `:1514` read `ResolvedReference` from impact's own `CrossReferenceGraph`, whose `external` is recomputed at query time (`cross_reference.rs:384-386`, `external = !known_set(namespace).contains(..)`), so they are independent of the stored flag.
  - Two further reads of the stored flag sit in the editor's ruling-D1 incoming-reference guard, `crates/core/src/editing/validation/contradictions.rs:231` (`referenced_table.external() || ...`, an incoming FK is skipped) and `:253` (`owned_by.external()`, a sequence's `ownedBy` is skipped). They are not among the seven consumers, because they mirror the reader: the reader tests an external reference only for the presence of its name (`validate_reference`, `semantic.rs:394-411`), never the referenced columns of an external FK (`:434-442`) and never the column of an external `ownedBy` (`:631-641`), and the guard exists to refuse only what the reader refuses (commit 909e373). Under (B) the reader tolerates an external reference whose target is present, so these two reads stay correct and are left unchanged; under (C) the flag is kept truthful and they stay correct as well. They are not counted in (B)'s cost.
  - The editor treats the flag as user input: `crates/core/src/editing/validation/contradictions.rs:15-20` and `:531-533` skip the lookup; seven editors expose a free external checkbox (`TriggerEditor.qml:251-258`, `ExtensionEditor.qml:128-135`, `ConstraintEditor.qml:298-306`, and the Sequence, Partition, View and MaterializedView editors); no create or rename reclassifies the flag.
  - `EditOperationService::apply` composes identifier, uniqueness and contradiction reports only (`crates/core/src/editing/commit.rs:190-197`). The contradiction checks resolve FK targets (`contradictions.rs:378-465`, `:526-548`), skip external references, and return an empty report for Delete (`:74`).
  - Routes that commit a state the reader refuses, driven at HEAD (`tmp/reverification/project.json` D1–D4, `ui-state.json` D8, `editing-rename.json` D11):
    - external-present routes: creating schema `public` over citext `external:public`; creating `hr.employees` over an external FK; renaming a schema onto an externally referenced name; ticking `external` on a present target; and adding a column that an external `ownedBy` names (established by reading `semantic.rs:631-641`, not driven);
    - free-text references naming an absent target: the default trigger function `{schema}.fn` (`crates/ui/src/edit_session_state.rs:6476`), and a typed `installSchema`, `function` or `constraintTable`;
    - a schema delete hosting an extension (OD-2);
    - duplicate ids, closed at the producer by steps 6 and 7.
  - Save writes whatever is committed (`crates/app/src/project_service.rs:551-554`). The reader's semantic pass is private (`validate_assembled_project`, `semantic.rs:724-731`) and is called only from `load_project` (`:839`); no `validate_model` exists.
  - `confirm_delete` sets `apply_error_key = None` on `CommitError::Invalid` (`edit_session_state.rs:4049-4054`), so a refused Delete renders no message today.
  - The deadlock under the reader rule plus a commit-time refusal: no sequence of two single edits lets a user add a table an external reference points at. Creating the target is refused with `ExternalReferenceTargetsProject`; unticking `external` first is refused with `MissingInternalReference`. A refusal message cannot name a remedy that is itself refused. Creating schema `public` while citext's `installSchema` is external `public` deadlocks the same way, and so does adding column `c` to table `sales.t` while a sequence's `ownedBy` is external `sales.t.c` (`ownedBy` resolves against column names, `semantic.rs:631-641`).
  - Exits from the deadlock, per route. Each referring entity's reference field is a free text field in its own editor (`ExtensionEditor.qml:110-116` for `installSchema`, `ConstraintEditor.qml:273-278` for `referencedTable`, `SequenceEditor.qml:188-192` for `ownedBy`), so two exits exist, each in three edits: (1) delete the referring entity (the FK constraint, the extension or the sequence), create the target, recreate the reference as internal, which gives the recreated entity a fresh id; or (2) retarget the reference field, with `external` cleared, to a target that is present, create the target, and retarget the field back, which keeps the entity and its id.
  - On those routes the offending pointer lies outside the drafted entity (E1: `manifest.json /extensions/0/installSchema`; E2: the referring FK in another table), so a commit-time refusal carries no field. The only rendering that exists for a refusal without a field is `error-edit-invalid-elsewhere`, raised today for table-like Updates only (`crates/ui/src/edit_session_state.rs:7288-7307`), and its text ("would leave something outside this editor pointing at what changed", `en.ftl:324`) names no exit.
- **Why they stand that way.**
  - The reader rule enforces the `model-files.md:201` biconditional. It was added by commit 2335791 under plan step 8 of `plans/plan-readiness-fixes-code-quality.md`, whose text (`:79`) says only "External references remain legal"; `specs/project-save-load/spec.md:77` names "cross-references resolve, identities unique".
  - The editing validators were built against a reader that resolved no references, and the editor was never pointed at the reader.
  - `specs/model-editing/spec.md:42` requires an invalid definition to be rejected "with a specific message", `:48` requires the model to remain "a valid, saveable ADR-007 model at every point", and `specs/model-editing/plan.md:10` says an operation that fails validation never touches the model. These decide the outcome for Create and Update. No corpus sentence chooses among refusing at commit, tolerating on load, or re-deriving on edit, and the user observes something different in each: a refusal, a missing diagram edge, or a flag that flips.
  - Commit 909e373 rules the column-removal walk only: "Those two families and no others, because they are precisely the two the loader hard-fails on", and "A refusal broader than the loader's would lock a user out of a table they could previously save." It sets the principle that the editor's refusals are a subset of the loader's; it is not a cap on editor refusals and does not decide this gate.
- **Recommendation.** CHANGE: half 1 option (C) with half 2 option (a).
  - Why half 1 (C): it keeps the reader rule and the published contract (`model-files.md:201`, `:1339`) true as written, and the flag stays truthful for the seven stored-flag consumers without touching them. Every user journey that makes an external reference's target resolve completes in single edits, and the ticking route becomes a refusal anchored at the reference field that one edit fixes. (B)+(a) closes the same committed routes to a state the reader's pass-2 families (identities and references) refuse, because under (B) the reader no longer refuses an external reference whose target is present. (C) is chosen for contract preservation, not cost: (B) is about 10 production lines (the early return, plus about 7 guard removals where a name lookup already decides) against about 150–300 for (C), most of (C)'s lines moved code. The price of (B) is a changed published file-format invariant (`model-files.md:201`, `:1339` become a one-way rule) and a stored `external:true` on a present target. (B)+(a) is the real alternative to (C)+(a), offered to the operator at that price below. States the reader refuses outside pass 2 stay unchecked under every option (residual risk below).
  - Sizing, in cost order, for the pairing:
    1. Accept — refused: no decision prices the harm, and `specs/model-editing/spec.md:48` and `plan.md:10` require the opposite.
    2. Product or UX — refused as a whole remedy: disabling the external checkbox closes only the ticking route, and replacing the free-text reference fields with pickers touches seven editors and leaves the create, rename, column and schema-delete routes open.
    3. One line in something that exists — refused for (C), priced for (B). Option (B)'s bare early return is one line, but alone it leaves a stale flag that the seven stored-flag consumers trust, turning a loud load refusal into silent diagram, rename and delete defects: an accept with a number on it, priced at tier 1 with new harm. (B) with the consumer guards removed is about 10 production lines in existing functions plus two contract-document edits, a genuine tier-3 candidate that removes the disagreement by amending a published file-format invariant, which carries (B) above `moderate`. The save gate protects only the disk. Per-field validators in `contradictions.rs` would duplicate the reader's rules in a second place.
    4. New mechanisms — required for (C) and (a): the reclassification pass of (C) and the commit gate of (a), each at its smallest form. A cheaper form of (C) (a local flip rebuild inside `editing/`, about 160 duplicated lines, no importer change) duplicates the importer's rebuild and is refused for that reason.
  - Half 1 (C), step 20, as read at source:
    - Trigger: every Create and Update. Those are the only operations that can make a target resolve: a create; a rename of a schema, table, partition, view, materialized view, sequence or function; and a column add or rename, which can make a sequence's `ownedBy` target resolve. A Delete only removes names. Limiting the pass to creates and renames would leave the column route deadlocked.
    - Rule: after `apply_to_candidate`, every `external:true` reference whose target resolves in the candidate, under the reader's own rule for its site, becomes `external:false` in the same commit. The references the operation's own draft carries are excepted: the drafted entity's own, and for a table or partition draft that table's constraints and triggers. They are the user's input, so an explicit tick on a present target is left to the gate rather than silently undone. Applying the exception needs the resolver to receive the top-level drafted entity id as well as the leaf owner id (a table draft's constraints and triggers carry their own ids, so the leaf id alone does not identify them as the draft's), and a new match from each `EntityDraft` variant to the entity ids it owns, placed next to `entity_ref_for_draft` (`commit.rs:547-679`; one arm per variant, 17 at HEAD, `catalog.rs:248-317`).
    - Resolution: the reader's `ProjectReferenceIndex` holds name sets only, with no locations (`semantic.rs:298-304`, `:344-392`), and `validate_references` returns the first failure and exposes no walk (`:611-722`). The step extracts the per-site lookup out of `validate_references` into one `pub(crate)` function keyed by a reference-site enum (install schema, owned-by column, partition parent, FK table, trigger function, constraint table, view dependency, materialized-view dependency); `validate_references` then calls it at every site, and step 4's mutation table re-runs against it. No location-returning walk over the reader is needed: flipping a flag means rebuilding immutable entities, and the rebuild below walks the entities itself.
    - Rebuild: the model is made of immutable value types. The only existing rebuild path is `Reference::with_external` (`crates/core/src/model/reference.rs:63`) inside the importer's fold-back functions `corrected_extension`, `corrected_table`, `corrected_constraint`, `corrected_trigger`, `corrected_partition_membership`, `corrected_view`, `corrected_materialized_view` and `corrected_sequence` (`crates/core/src/reverse_engineering/orchestrator.rs:382-837`). The step moves them into one per-entity rebuild over a per-site resolver closure, in a new `crates/core/src/model/reference_rewrite.rs`. The importer passes its graph resolution unchanged; the editor passes the one-way flip over the reader's lookup. The entity rebuild then exists once.
    - Not reused: the importer's resolution itself. `resolved` (`orchestrator.rs:648-655`) re-derives the flag in both directions against `CrossReferenceGraph`'s `EntityNamespace` sets, which are wider than the reader's for relations: where the reader resolves FK `referencedTable` and `partitionOf` against tables (and `constraintTable` against relations), the importer's `Relation` set also holds views, materialized views, sequences and column keys; its `Routine` set holds functions only, as the reader's function namespace does. Over an edited model it would turn every typed dangling internal reference (the `{schema}.fn` default) into an accepted external one, and it would flip an FK whose name matches a newly created view to internal, which the reader then refuses.
    - The namespace rules exist in four places at HEAD: the reader's `reference_index` (`semantic.rs:344-392`); the importer's `register_relations_and_routines` (`orchestrator.rs:419`); a copy of the importer's registration in `editing/impact.rs:933-1093`, which still registers procedures in the `Routine` namespace, as the importer no longer does; and the editor's tables-only `lookup_table` (`contradictions.rs:550`). The editor's reclassification and the commit gate share the reader's rules. The importer and the reader agree on the trigger-function and constraint-table namespaces, and step 5 guards the fixtures. (C) leaves `impact.rs` on its own, wider namespace, so a view named like an external FK's target leaves the FK `external:true` (the reader says external; impact's graph resolves it internal). The disagreement is recorded, and a test pins it (step 20).
    - FK column check: the reader's external FK rule checks only the table (`semantic.rs:434-442`). An FK that would flip while the resolved table lacks one of its `referencedColumns` is refused with `MissingReferencedColumn`, with model and history unchanged; the user adds the column in the same draft when the draft creates the table, or in the table before the rename that makes it resolve. The diagnostic as it exists carries only the referenced qualified name and the column (`validation.rs:89-92`) and cannot name the referring constraint, and `Diagnostic::at` and `Diagnostic::error` are private to `validation.rs` (`:108-118`), so the check needs a `pub(super)` constructor there and a decision on the field anchor. `unrendered_invalid_key` covers table-like Updates only (`edit_session_state.rs:7288-7307`), so without a field-less clause the refusal is silent on a table Create. Step 21 depends on step 20 and step 22 depends on step 21, so step 20 lands the generic field-less clause in `unrendered_invalid_key` itself and step 22 extends it with kind-specific keys. A field anchor is unavailable for a referrer outside the drafted entity, so the same generic clause renders the refusal when half 2 is ruled (b) or (c) and step 22 does not run. Under (a) the gate would refuse the same state with a field-less diagnostic; the check keeps (C) safe under every half-2 option.
    - Flipped referrers are reported in `CommitOutcome.changed` (`commit.rs:53-66`), and undo is exact through the snapshot (ADR-011). A flipped FK draws a new diagram edge (`layout/graph.rs:350` stops skipping it). `changed_diagram_node_ids` (`edit_session_state.rs:961`, over `diagram_node_ids_for` at `:6720`) keeps only table, view, materialized-view and partition refs, so a flipped FK reported only as a constraint ref never reaches the placement handoff. Step 20 therefore also reports the flipped FK's owning table in `changed`, and a test asserts that table's id is in `changed_diagram_node_ids`. The step-4 and step-5 predicates keep `!target_present`, and mutant X-01 stays live.
    - Two costs of the pass itself. It builds the reader's index over the candidate and walks every entity on every Create and Update, O(model); step 20 measures the added p95 of `apply` on the 200-table model against step 21's 5 ms threshold and stops above it. The rebuild touches only entities with at least one flipped reference, and an identity-resolver equality test proves every unflipped entity is rebuilt losslessly.
    - Cost: about 13–14 files (the new `model/reference_rewrite.rs`, `model.rs`, `orchestrator.rs`, `semantic.rs`, `project.rs`, `commit.rs` with its tests, `validation.rs`, `crates/ui/src/edit_session_state.rs` for the generic field-less clause, the `contradictions.rs` module doc, `specs/model-editing/spec.md`, `specs/model-editing/plan.md`, `docs/c4/model-editing-c4.md`, `docs/c4/model-editing-c4.puml`, `docs/mermaid/model-editing-diagrams.md`), plus 7 further files that only carry comments naming the moved `corrected_*` functions and would go stale: `crates/adapter-pg/src/introspection/tables.rs:27`, `constraints_and_indexes.rs:17-18` and `:1387`, `triggers.rs:11`; `crates/core/src/reverse_engineering/merge.rs:163` and `:803`; `crates/core/src/layout/graph.rs:295`; `crates/adapter-pg/tests/import_orchestrator_integration.rs:419`; `crates/adapter-pg/tests/constraints_and_indexes_integration.rs:39`. The orchestrator module doc (`orchestrator.rs:58`) is in `orchestrator.rs`, already counted. That is about 20–21 files for (C) in all, 7 of them comment-only. About 150–300 production lines, about 160 of them moved out of the orchestrator rather than added. Marginal over half 2 (a), about 12 files (`reference_rewrite.rs`, `model.rs`, `orchestrator.rs`, `contradictions.rs`, `specs/model-editing/spec.md`, and the 7 comment-only files); the two sets overlap in about 9 (`semantic.rs`, `project.rs`, `commit.rs`, `validation.rs`, `edit_session_state.rs`, `plan.md`, `model-editing-c4.md`, `model-editing-c4.puml`, the Mermaid file), and the union of (C)+(a) is about 27–30 files. The new dependency from the commit path into `project::semantic` first appears in step 20 (the `pub(crate)` re-export in `project.rs`).
  - Half 2 (a), steps 21–23: a `pub(crate) validate_model` over `validate_assembled_project`; one refusal branch in `apply`; a diagnostic mapping; pointer-to-field anchoring; static per-kind banner keys for refusals that carry no field; the property oracle. Cost:
    - about 16–18 files: core `semantic.rs`, `project.rs`, `commit.rs`, `validation.rs`; UI `crates/ui/src/i18n/error_mapping.rs` and `edit_session_state.rs`; catalogs `en.ftl` and `pt-BR.ftl`; documents `specs/model-editing/plan.md`, three C4 files, one Mermaid file, possibly `docs/reference/translations.md`; tests `proptest_validity.rs`, its persisted-seed file, a QML smoke test;
    - a new dependency from the commit path into `project::semantic`, which step 20 introduces first under (C) (the `pub(crate)` re-export in `project.rs`) and step 21 introduces under (B);
    - an unmeasured p95 on the 200-table model, bounded by step 21's +5 ms stop condition;
    - unmeasured test fallout over 190 `EditOperationService::new` call sites and 158 `.confirm()` calls (textual counts at HEAD).
  - Residual risk, stated in the ruling: the lazy current-state guard keeps an already-invalid model editable, and because the reader returns only its first failure it turns the gate off for every later edit of that model, including edits that add new dangling references. The gate's refusal set equals the reader's only for the pass-2 families (identities and references); `load_project` (`semantic.rs:747-839`) also runs migration, the schema-id and schema-name cross-checks, JSON-Schema pass 1 and the layout checks, which the gate does not reuse. States refused there stay committable under every option: a schema name containing a newline saves and fails the manifest path pattern on load (fs D6), and any JSON-Schema pass-1 or layout failure an edit could produce (unmeasured); a schema name containing `/` or `\` is refused by `write_project` at Save (F05-D10), not by the gate. The gate avoids the 909e373 lockout because it reuses only `validate_assembled_project`, which parses no SQL; the guard is not what avoids it.
  - Half 1 alternatives, with their cost:
    - (A) Reader KEEP plus commit refusal. It requires half 2 option (a), or (d) gating Create and Update.
      - Without a further mechanism the deadlock above stands. Its exits take three edits each and are stated per route in the deadlock paragraph above: delete the referring entity, create the target and recreate the reference as internal (the recreated entity gets a fresh id), or retarget the reference field to a present target, create the target and retarget back. The refusal on a deadlock route is field-less, so step 22 renders a field-less `ExternalReferenceResolves` refusal with its own static banner key, whose text does not assert a single exit: it states the cause and that the reference must first stop pointing at the name being created, by editing the referring entity's reference field or by deleting and recreating that entity. The generic text would name none. Cost beyond half 2 (a): one `docs/decisions.md` entry by step 20 recording the KEEP, the deadlock and its exits, and the one banner key, which step 22 adds whenever the kind exists (under (A) and (C)).
      - Closing the deadlock needs an atomic create-and-reclassify edit: a create or rename draft that lists the referring external references and makes them internal in the same commit, disclosed before confirm, as the delete dialog discloses dependents. That is (C)'s core pass (about 13–14 files, plus its 7 comment-only files) plus a disclosure surface: a preview call in core, a bridge property and invokable (`crates/ui/src/edit_session_bridge.rs`, `edit_session_state.rs`), a disclosure list in each editor that can create or rename a target (about 7 QML files), catalog keys in both locales and a QML smoke test. About 31–34 files, 7 of them comment-only, and 500–900 production lines, estimated from those touch points and not compiled.
    - (B) Reader tolerates. The code change is an early return, `if reference.external() { return Ok(()); }`, in `validate_reference`, never a deletion of the external branch: deleting the branch at `semantic.rs:401-411` makes every legitimately absent external reference fall through to `MissingInternalReference` (`:413-422`), which breaks every absent external reference in the fixture imports (a count recorded at planning time as 996 and not re-derived at source). The FK external arm (`:434-442`) collapses with it, and the variant is dropped. Unless the seven stored-flag consumer sites are also changed to resolve the target instead of trusting the flag, the project loads and the model is wrong with no error: no diagram edge, an FK skipped when its target or its column is deleted, and a stale name after a rename or a missed rename refusal. Cost: about 10 production lines (the early return, plus about 7 guard removals in `graph.rs`, `columns.rs`, `rename.rs` and `rename/checks.rs` where a name lookup already decides), two contract-document edits (`model-files.md:201` and `:1339` rewritten as a one-way rule; the `cross_reference.rs:45-52` module doc), and tests (`semantic.rs`, `commit.rs`, the step-5 test file `crates/adapter-pg/tests/project_fixture_round_trip_integration.rs`, one per consumer site); `impact.rs` is not touched, because its reads are flag-independent. It changes a published file-format invariant and persists `external:true` on a present target. (B)+(a) closes every committed route to a pass-2 refusal that (C)+(a) closes, and is the real alternative to (C)+(a); with (B), `model-files.md:1339`'s one-way rule is also what makes OD-2 option (ii) trivial, and the flag never needs re-deriving.
  - Half 2 alternatives, with their cost:
    - Half 2's outcome for Create and Update is already decided: `specs/model-editing/spec.md:42` (a specific message on rejection), `:48` (a valid, saveable model at every point) and `plan.md:10` (an operation that fails validation never touches the model) rule out (b) and (c) as outcomes for those two operations. The operator's real half-2 choice is the mechanism and scope of the refusal, (a) versus (d), and whether Delete is gated, which depends on OD-2.
    - (b) Producer fixes only. The typed free-text `function`, `installSchema`, `constraintTable`, `ownedBy` and `partitionOf` fields, and the `{schema}.fn` default, keep committing unloadable states: an accept priced at tier 1. Step 24 records a KEEP of no Save gate and no commit gate.
    - (c) Save gate only, step 24's CHANGE arm. About 13 files: a new public `validate_model` when step 21 has not run; a `ProjectSaveError` variant; a new arm in the exhaustive `map_save_result` (`crates/app/src/project_wiring.rs:204`); `PROJECT_ERROR_KEYS` and its count assertion (`crates/ui/src/project_ops.rs:131`, `:526`); two locale keys; a new exception in the Save exception list (`specs/project-save-load/spec.md:60-62`) with plan, C4, Mermaid and traceability sync. It protects the disk only: invalid states stay in memory against `specs/model-editing/spec.md:48`, the message arrives at Save and names no edit against `:42`, and on an already-invalid model the project cannot be saved at all.
    - (d) Per-route. It is derived from OD-2. Under OD-2 (i) or (ii) no Delete candidate is refused in the driven range, so a uniform gate is inert on Delete and (d) is offered. Under OD-2 (iii) taken standalone, the Delete refusal is one branch in `apply_delete` (`commit.rs:479-503`, with a new `CommitError` variant; OD-2), so (iii) does not depend on the gate, and (d) applies as a Create/Update gate plus that branch. A Create/Update-only gate is about 3 lines narrower than (a), at the same file count, and drops the backstop for unknown cascade defects.
  - If half 2 is ruled (a), step 24 records a KEEP of no Save gate in `docs/decisions.md`.
- **Grade.** Major, on reach and cost: the gate spans Create, Update and Delete, about 16–18 files, a new dependency on the commit path, an unmeasured 200-table p95 and unmeasured test fallout; (C) adds about 20–21 files (7 of them comment-only) and touches the importer's assembly, about 27–30 files for the pairing. The block is the operator's by weight (above `moderate`), and on that basis only. It is ruled: half 1 option (C), half 2 option (a). For half 2, `spec.md:42`, `:48` and `plan.md:10` decide its outcome for Create and Update; the choice that was the operator's is the mechanism and scope of the refusal.
- **Where verified.**
  - Cause read at HEAD: `semantic.rs:278-288`, `:394-423`, `:434-442`, `:724-731`, `:747`, `:839`; the seven stored-flag consumers `graph.rs:350`, `impact/columns.rs:49`, `rename.rs:492`, `:605`, `rename/checks.rs:138`, `:280`, `:302`; the flag-independent reads `impact.rs:903`, `:1514` and `cross_reference.rs:384-386`; the reader-mirroring stored-flag reads `contradictions.rs:231`, `:253`; the namespace copies `semantic.rs:344-392`, `orchestrator.rs:419`, `impact.rs:933-1093`, `contradictions.rs:550`; `validation.rs:89-92`, `:108-118`; `ExtensionEditor.qml:110-116`, `ConstraintEditor.qml:273-278`, `SequenceEditor.qml:188-192`; `edit_session_state.rs:961`, `:6720-6773`, `:7288-7307`; `catalog.rs:248-317` and `commit.rs:547-679` (17 draft variants and arms); `cross_reference.rs:45-52`; `contradictions.rs:15-20`, `:74`; `commit.rs:190-197`; `edit_session_state.rs:4049-4054`, `:6476`; `project_service.rs:551-554`; `project_wiring.rs:204`; `project_ops.rs:131`, `:526`; the QML checkbox lines.
  - Contract read: `model-files.md:201`, `:1339`; `specs/model-editing/spec.md:42`, `:48`, `:78`; `specs/model-editing/plan.md:10`; `specs/project-save-load/spec.md:60-62`, `:77`; `plans/plan-readiness-fixes-code-quality.md:79`; the 909e373 commit body (`git show 909e373 -s`).
  - Reproduced in `project.json` D1–D4, `ui-state.json` D8 and `editing-rename.json` D11.
  - (C) touch points read at HEAD: `semantic.rs:298-304`, `:344-392` (the index holds name sets only), `:611-722` (`validate_references`, first failure, no walk), `:631-641` (`ownedBy` against column names), `:434-442` (the external FK arm checks the table only); `crates/core/src/model/reference.rs:63` (`with_external`); `orchestrator.rs:347-377` (assembly), `:382-837` (the `corrected_*` rebuild functions), `:648-655` (`resolved`, two-way); `crates/core/src/editing/catalog.rs:371-378` (`EditOperation::{Create, Update, Delete}`), with column, constraint and index operations routed by `apply_create_or_update` (`commit.rs:505-530`); `commit.rs:53-66` (`CommitOutcome.changed`), `:190-240` (the `apply` flow).
  - Banner surface read at HEAD: every editor's `applyErrorLabel` and `DeleteImpactDialog.qml:143-156` render `tr(session.applyErrorKey)` with no arguments (`DeleteImpactDialog.qml:24`), and `apply_error_key` holds a static key, so a static per-kind key needs no QML or bridge change.
  - Counts: `grep -rn 'EditOperationService::new' crates | wc -l` gives 190 and `grep -rn '\.confirm()' crates | wc -l` gives 158.
  - The remedies were read, not compiled. The 200-table p95, whether any editor output fails JSON-Schema pass 1, fresh-import reloadability on PG 14–17 (step 5), and the production-line estimates for (B) and (C) are unmeasured.
- **Unblocks.** Step 20 (half 1, ruled (C)); steps 21, 22 and 23 (half 2, ruled (a)); step 24 (its KEEP arm under (a); its CHANGE arm would run under (c), or (d) naming Save, and does not run). Steps 19, 20 and 21 all edit `commit.rs` and land in that order.

### OD-6 — Read-only project directory holding a recovery artifact (`readonly-recovery-artifact`)

- **Decision.** Whether `load_project` must open a non-writable project directory whose public file set is complete but which still holds a private recovery artifact that recovery cannot remove: a stale `.pg-schema-save-preparing`, or a committed but unretired `.pg-schema-save-pending`.
- **How things stand.**
  - A save is killed after the new manifest is renamed into place but before the journal is retired, or while the preparing directory is still staged. The public files are complete and valid. The directory later becomes non-writable (chmod 0555, a read-only btrfs snapshot, read-only media). Opening it fails with `ReadFile` naming the private path; the project does not open.
  - `crates/adapter-fs/src/load.rs:108-109` locks and recovers before the first read at `:111`, and maps both failures to `ReadFile` (`:107`).
  - Recovery removes an unpublished preparing directory (`crates/adapter-fs/src/recovery.rs:104` into `:37-44`, where only `NotFound` is tolerated) and retires a committed journal by rename (`:159` into `:46-51`). Both mutate the directory, so the permission error propagates.
  - A clean non-writable directory with no artifact loads. Made writable again, the same directory loads with its files intact.
  - The loader that preceded the F02 repair (commit 5f4532d) read only manifest-named files and opened such a directory, so the refusal is a regression for read-only media. Saving there is impossible either way.
  - By reading, the UI message carries the path: `map_read_error` (`crates/app/src/project_wiring.rs:265-277`) builds the detail as `path: source`, and `error-project-load-read` (`crates/ui/resources/i18n/en.ftl:49`) interpolates it. The rendered dialog has not been driven.
- **Why they stand that way.**
  - Only recovery-before-read is decided: `specs/project-save-load/plan.md:18` ("Save and load hold an advisory lock on the project directory and recover pending work first") and `docs/reference/model-files.md:7` ("On load or save, pending recovery compares..."). The outcome for a complete set on a non-writable directory is not decided.
  - `docs/reference/model-files.md:9` already states the refusal: "Recovery failures retain the journal and refuse to consume a partial file set, reporting the exact failing path through the adapter's existing I/O errors." The observed behavior is that sentence applied to a directory recovery cannot write, and it is the existing basis for KEEP. The sentence says "partial file set" where these cases are complete sets, and `:7` says a preparing directory "can always be discarded", silently assuming write access.
  - `specs/project-save-load/spec.md:43` promises that after an interrupted save "the previously saved project state remains fully loadable". The real tension is between two approved documents: `model-files.md:9` (recovery failures refuse, naming the path) and `spec.md:43` (the previous state remains loadable). The tension between two approved documents is what makes this an operator decision under the definition in `AGENTS.md` (a question the session cannot settle from the corpus alone); the gate then routes it by its grade, which is Minor.
  - `specs/project-save-load/spec.md:61` and `plan.md:58` cover the not-writable case for save only. No `docs/decisions.md` entry and no note in commit 5f4532d decides it. The refusal is an emergent side effect of F02, not a ruled consequence.
- **Recommendation.** KEEP the refusal, with no production code change; step 25 executes it as one documentation-and-test stage (4 files: `docs/decisions.md`, `docs/reference/model-files.md`, `specs/project-save-load/spec.md`, the `crates/adapter-fs/src/save.rs` test module):
  1. a `docs/decisions.md` entry `readonly-recovery-artifact`, appended last, with the six fields, stating the tension between `model-files.md:9` and `specs/project-save-load/spec.md:43` and the heal as verified by step 25;
  2. `docs/reference/model-files.md:9`: narrow "refuse to consume a partial file set", so that the kept case is stated rather than contradicted: recovery, including discarding an unpublished preparing directory and retiring a committed journal, needs write access, and a non-writable directory that still holds a private artifact is refused with the artifact's path until it is writable again. The wording is conditional on an artifact remaining, because a clean read-only directory still loads; `:7` is unchanged;
  3. `specs/project-save-load/spec.md:43`: one qualifying clause so the acceptance criterion holds for a directory recovery can write. The qualification of an approved acceptance criterion is part of the decision, not only the dialog, and it runs the amendment protocol (`scripts/check-docs.sh --full`);
  4. three pinning tests, with mutation proofs.
  - Diagrams. `docs/c4/project-save-load-c3.puml:61`, `:69` and `docs/mermaid/project-save-load-diagrams.md:69` (Save sequence), `:115` (the notes sentence "Load and save recover under the directory lock before consuming files") and `:140` (Load sequence) depict recovery before every read. They stay true under KEEP, because recover-before-read is unchanged for writable directories, so they are not regenerated. This is a decision, stated in the step and in its commit body.
  - Dialog copy. The one line of dialog copy (`en.ftl:49`, `error-project-load-read`) at the point of failure is the only place the heal is reachable to the user. It is out of scope of KEEP and is recorded as a reported-not-scheduled item inside the `readonly-recovery-artifact` entry, unless a later decision brings it in.
  - The heal. Read-only media and read-only btrfs snapshots cannot be chmod'ed. Commit detection for a committed journal compares the manifest inode with the journal's recorded inode (`recovery.rs:131-132`), and a copied directory has new inodes, so recovery on a copy rolls back to the previous save. Step 25 therefore verifies the heal per artifact kind before any text is written (see the step). If the committed-journal copy rolls back to the old set, the heal is written as "make the directory writable (chmod or a read-write remount)", the entry states that copying a directory that holds a committed journal rolls the copy back to the previous save, and the decision is re-derived from that measured state and graded again: read-only media then has no lossless exit, which is the CHANGE arm's case. The CHANGE arm (step 26) is graded moderate, so the session may execute it once an independent pass has verified it and its reach is confirmed at or below `moderate`; above `moderate` the decision returns to the operator.
  - Reasons: no public file is lost and the retry is safe, the error names the path, the trigger is narrow, and a tolerance branch reopens a recovery path the F02 re-verification drove over about 13,900 fault scenarios and 5,400 real SIGKILLs (reviewers' reported figures, not re-driven). The refused load does not leave the directory untouched: `remove_preparing` (`recovery.rs:37-44`) may already have deleted staged children of the preparing directory before the rmdir fails, and an uncommitted journal may already have restored `schemas/*` before the failure at the root. "No data is lost" holds for the original directory's public files only.
  - CHANGE alternative: a load-only tolerance (step 26, moderate). A `RecoveryMode::{Save, Load}` parameter threaded through `recover`, WARN events naming the path, an uncommitted-journal guard, and a rerun of the F02 recovery campaigns, whose harness is not committed in the repository and is re-authored as a scratch harness inside that step. Cost: about 7 files (`crates/adapter-fs/src/recovery.rs` with its tests, `load.rs:109`, `save.rs:54` and the rollback call at `recovery.rs:248`; `docs/reference/model-files.md`; `specs/project-save-load/plan.md`; `docs/c4/project-save-load-c3.puml`; `docs/mermaid/project-save-load-diagrams.md`), about 40–100 production lines, and the re-authored campaigns, which are not committed. Under CHANGE the C3 edge and the Mermaid recovery statements at `:115` and `:140` become false and are regenerated. `validate_storage_paths` (`recovery.rs:66-77`, called first in `recover`) stays unconditional in Load mode: symlink containment is not relaxed.
- **Grade.** Minor, for what KEEP changes: 4 files (`docs/decisions.md`, `docs/reference/model-files.md`, `specs/project-save-load/spec.md`, a test module) and no production code. The change whole, documentation that qualifies one approved acceptance criterion (`spec.md:43`) plus three pinning tests, sits at or below `moderate`, so the route is the session's: it executes the KEEP and reports it as done, and step 25 carries it out. CHANGE is moderate, also the session's by the threshold; the recommendation is KEEP. The reachable harm, an unopenable project on HEAD, is named in the entry. If step 25's measured reach exceeds `moderate` (any production code under `crates/adapter-fs`, or a change beyond the four files), the step stops and the decision returns to the operator.
- **Where verified.**
  - Cause read at HEAD: `load.rs:104-111`; `recovery.rs:37-51`, `:100-106`, `:131-132`, `:155-159`; `project_wiring.rs:265-277`; `en.ftl:49`. The other `recover` callers, for the CHANGE estimate: `save.rs:54` and the rollback at `recovery.rs:248`. The copy-heal inode rollback is established by reading `recovery.rs:131-136`, not driven.
  - Contract read: `docs/reference/model-files.md:5-11`; `specs/project-save-load/plan.md:18`, `:58`; `specs/project-save-load/spec.md:43`, `:61`; `docs/c4/project-save-load-c3.puml:61`, `:69`; `docs/mermaid/project-save-load-diagrams.md:69`, `:115`, `:140`; `docs/traceability.md`, which carries no row citing that spec's criterion 4 (`:43`).
  - Reproduced in `tmp/reverification/fs.json` (missed item 1, chmod 0555 as uid 1000).
  - Test helpers read at `crates/adapter-fs/src/save.rs:457-458` (`interrupt_after_replacement` inside `catch_unwind`), `:760` (`running_as_root`), `:794`, `:802`, `:839`, `:843` (the 0555-then-0755 pattern), and `recovery.rs:301` (`interrupt_after_replacement`, `pub(super)`; its checkpoints fire only after the journal rename). `crates/adapter-fs` has no `tests/` directory; the F02 crash harness lives only in the re-verification run.
  - The dialog text, the copy-heal and the remedy were read, not driven or compiled.
  - Cause and remedy verified by an independent `od-gate` panel, a pass other than the one that produced them.
- **Blocks.** Steps 25 and 26 carry out the decision. Exactly one of them runs; step 25 (KEEP) is the recommendation.

## Ordered repair steps

### 1. Read ordinary string literals in standard-conforming form only and stop scanning at the balancing parenthesis

**Findings:** F12-R1, F12-M1; F12 closure. **Owning contracts:** reverse-engineering tasks 11, 12, 14 and 16 (`specs/reverse-engineering/tasks.md`); ADR-008.

**Cause at source** (`crates/adapter-pg/src/introspection/paren_text.rs`):

- `:29-38` states the design premise: the session setting is not available, so the reader accepts whichever lexical mode is valid.
- The mode is carried at `:45`, `:57` and `:115`.
- `:197-206` `resolve_ordinary_string_mode` maps `(Ok(Some), Ok(None))` to `None`. `matching_close_paren` (`:208-214`) flattens that result, and `split_top_level_commas` (`:280-286`) returns one unsplit part.
- `:176-179` keeps lexing after the balancing `)`, so trigger arguments and `NOT VALID` suffixes take part in the vote.
- Consumers of the `None`:
  - `tables.rs:503-513`: empty key, warning, strategy kept;
  - `constraints_and_indexes.rs:1081-1088` and `domain_types.rs:229-236`: the full definition is stored;
  - `triggers.rs:308-311` and `:374`: `None` is passed as "no WHEN clause";
  - index and exclusion lists at `constraints_and_indexes.rs:950`, `:975` and `views.rs:718`.
- The connection pins only `-c search_path=` (`crates/adapter-pg/src/gateway/config.rs:53`).
- PostgreSQL 14–17 (`ruleutils.c` `simple_quote_literal`, `SQL_STR_DOUBLE` in `c.h`) renders every deparsed literal with `'` doubled, and with `\` doubled when `standard_conforming_strings=off`. Under `off`, the standard reading therefore finds the same token boundaries as the backslash-escape reading. The standard reading is exact under either setting. The legacy reading is never the only correct one, and it is the one that produces the regression.

**Sizing tiers.**

1. Accept — refused. The two-mode resolver mis-extracts real deparser text that the a3b9e75~1 lexer extracted correctly, and a conditional trigger silently becomes unconditional.
2. Product or UX — refused. The input is database content.
3. One line — the one-line resolver tweak (refused remedy a) is insufficient. What suffices is a narrowing of existing code:
   - delete the legacy reading, the `_with_mode` variants, `resolve_ordinary_string_mode` and the `ordinary_string_backslash_escapes` flag;
   - delete the tail continuation, so `matching_close_paren` returns at the balancing `)`.

   The PostgreSQL source guarantee proves this closes the defect.
4. A new mechanism — not reached.

**Remedy.** In `paren_text.rs`:

- (a) Remove the flag (`:45`, `:57-62`) and read ordinary `'...'` strings with backslash escapes off (`:114-115`). Keep the `E'...'` branch (`:111-113`) exactly.
- (b) Replace `:169-214` with one `matching_close_paren(rest) -> Option<usize>`. It returns `Some(offset)` when the delimiter stack empties on `)`. It returns `None` on a scanner error, a mismatched `)` or `]`, or end of input with a non-empty stack.
- (c) Replace `:241-286` with one `split_top_level_commas` with the same public signature and the same error fallback (one unsplit part).
- (d) Rewrite the module doc (`:29-38`) and the function docs (`:159-168`, `:233-240`) to state the invariant and its PostgreSQL 14–17 source basis, and that text after the balancing parenthesis is not read.
- (e) Convert the legacy-only unit tests instead of deleting them:
  - `legacy_regular_strings_keep_check_delimiters_quoted` (`:336-344`) and `legacy_regular_strings_keep_top_level_commas_quoted` (`:346-352`) take their `scs=off`-rendered equivalents;
  - the first input of `ambiguous_or_unbalanced_keys_are_preserved_without_partial_splitting` (`:360-364`) moves to a standard-reading test expecting three parts;
  - the two unbalanced inputs stay.

No change to callers, `gateway/config.rs`, `docs/reference/model-files.md`, ADRs or `docs/decisions.md`.

**Refused remedies.**

- (a) The one-line resolver preference. It keeps a reading that is never needed, keeps the `Some`/`Some` disagreement path, and keeps trigger arguments inside WHEN extraction.
- (b) Pinning `-c standard_conforming_strings=on` in `gateway/config.rs:53`. Correctness does not need it, and it changes recorded model text and the setting for every session on the shared client. It is graded major under "Unplanned items" (the string-literal convention), so it is the operator's by weight.
- (c) Querying `SHOW standard_conforming_strings` and threading a mode through five modules. That is tier-4 plumbing.
- (d) Reverting to a3b9e75~1. It reintroduces the F12 baseline defect.
- (e) A warning at `triggers.rs:374`. After this step that path is reachable only by the adjacent F12-A2 case.
- (f) Unifying `routines::split_default_expressions`. Adjacent (F12-A1).
- (g) A `proptest` dev-dependency for adapter-pg. A bounded enumeration suffices.

**Regression test first.** Run every test below at HEAD and record the red output, naming each failing input. All deparser texts are captured from disposable `postgres:14` and `postgres:17` containers under the default setting, and the capture command is recorded in the test comment.

1. `paren_text.rs` unit test `standard_conforming_deparser_output_is_extracted`:
   - `unwrap_after_prefix` over `CHECK (POSITION(('\'::text) IN (name)) = 0 AND name !~~ '%--%'::text)`;
   - the `NOT VALID` and `NO INHERIT` variants;
   - the domain text `CHECK (strpos(VALUE, '\'::text) = 0 AND VALUE <> '--'::text)`;
   - `CHECK (path ~~ '%\'::text AND note !~~ '%--%'::text)`;
   - the key clauses `RANGE (replace(a, '\'::text, '/'::text), ((b || '--'::text)))`, `RANGE (((a || '\'::text)), b, ((b || '-- x'::text)))`, `HASH (((a <> '\'::text)), ((b <> '--'::text)))` and `RANGE (((a || '\'::text)), ((b || '--'::text)), a)`, each unwrapped and split into its exact parts.

   Red at HEAD (`None`).
2. `session_setting_independent_rendering_is_read_exactly`, a bounded exhaustive enumeration:
   - every literal content of length 0–3 over `{a, \, ', -, (, ), ',', space, $, ", /, *}` (1,885 contents);
   - rendered by an in-test port of `simple_quote_literal` under both settings;
   - paired with the hazard contents `{--, /*, ), ',', ', \, a}`;
   - placed into `CHECK (x <> <L1>::text AND y <> <L2>::text) NOT VALID`, `<L1>, <L2>` and `WHEN (new.a <> <L1>::text) EXECUTE FUNCTION s.f(<L2>)`;
   - about 79,000 scans. The renderer's spans are the oracle.

   Red at HEAD for every L1 ending in an odd number of backslashes under the `on` rendering with L2 `'--'`.
3. `triggers.rs` unit tests:
   - `extract_when_expression` over the captured PG 17 texts `... FOR EACH ROW WHEN (POSITION(('\'::text) IN (new.name)) > 0) EXECUTE FUNCTION rv.audit('--strict')` and `... WHEN (new.name <> '\'::text AND new.name !~ '--'::text) EXECUTE FUNCTION rv.audit()` returns the inner text;
   - `when_extraction_ignores_text_after_the_balancing_paren`: a WHEN clause followed by an unterminated quote in the arguments returns `Some`.

   Both red at HEAD.
4. Caller-level unit tests over captured texts:
   - `tables.rs` `to_partitioning`: the key is non-empty and exact;
   - `constraints_and_indexes.rs` `to_check_kind`: no `CHECK (` prefix, no suffix, `notValid`/`noInherit` consistent;
   - `domain_types.rs` `to_check_constraint`.
5. `crates/adapter-pg/tests/pg_version_matrix_integration.rs` test `backslash_terminated_literals_import_exactly_under_both_string_settings_on_pg_14_through_17`, behind the `postgres-integration-tests` feature. It uses `start_bare_container("14"|"15"|"16"|"17")` and a `Control`-created schema `rv` holding:
   - a table CHECK, a NOT VALID CHECK and a NO INHERIT CHECK;
   - a domain CHECK;
   - RANGE, HASH and LIST keys with several elements;
   - a two-expression index and a matview expression index;
   - a trigger WHEN with `--` both in the clause and in the argument;
   - the original F12 classes: `"a,b"` and `"c)d"` key columns, and `)` and `,` literals.

   Every literal pairs a trailing backslash with a later `--`.
   - Legs: `on` (the default), and `off` via `ALTER DATABASE postgres SET standard_conforming_strings = off` plus a new session.
   - Extraction runs through `open_session` and `run_extract`.
   - Assertions:
     - every CHECK or domain-check expression equals `pg_get_expr(conbin, conrelid, true)`;
     - every key has its constructed element count and recreates to a byte-identical `pg_get_partkeydef`;
     - every `when_expression` is `Some` and round-trips through a clone trigger.

   Red at HEAD on the `on` leg of all four majors. The `off` leg is green before and after.

Then apply the remedy and record green.

**Driven-range check.** Run in a scratch worktree with its own `CARGO_TARGET_DIR`. Every oracle is independent of `paren_text`.

- **(A) Lexer against `scan.l`.** An independent Python re-implementation of PostgreSQL `scan.l` in standard mode:
  - exhaustive over `{' " ( ) , \ $ E a}` up to length 7 (5,380,840 inputs);
  - exhaustive up to length 5 over two 14-character alphabets (579,195 each);
  - three seeded random runs of about 3.33M inputs up to length 14.

  Target: 0 divergences. Baseline: 70 divergences, all legacy-mode artefacts.
- **(B) Rendered corpus.** Every literal content up to length 6 over the 12-character alphabet (3,257,437 contents), rendered under both settings into the CHECK, key-list, index-list and trigger templates. Target: 0 boundary errors. Baseline: a 200,000-case synthetic corpus.
- **(C) Real PostgreSQL.**
  - Disposable `postgres:14`–`postgres:17` containers (named `rv-f12-pgNN`, data directory on tmpfs, removed afterwards).
  - Each with `on`, database-level `off`, and role-level `off`.
  - Driven through the real `tables::discover`, `constraints_and_indexes::discover`, `domain_types::discover`, `triggers::discover` and `views::discover` over a client carrying `-c search_path=`.
  - Per major and per setting: at least 9,000 CHECK or domain checks, 3,000 keys, 1,500 index-expression lists and 3,000 trigger WHEN definitions.
  - Oracles: `pg_get_expr`, round-trip re-creation, and per-column `pg_get_indexdef(indexrelid, n, false)`.
  - Target: 0 mismatches. Baseline failures: PG 17 `on` 49/8,999 CHECK and 9/3,000 keys; PG 14 11/2,250 and 2/750; the t4 and t5 triggers on PG 16/17.
- **(D) Non-reintroduction.** A harness built from `git show a3b9e75~1:crates/adapter-pg/src/introspection/paren_text.rs` must fail the original F12 classes on (A) and (C), and HEAD with this step applied must pass them.

**Mutations to kill.**

- M1: ordinary strings read with backslash escapes.
- M2: the `E'...'` branch disabled (`:111` prefixed with `false &&`). The existing `check_extraction_ignores_quoted_delimiters` kills it; the review confirms this.
- M3: tail continuation restored.
- M4: early return on any `)` without checking the stack.
- M5: `]` not matched against `[`.
- M6: the whole a3b9e75~1 scanner substituted.

Doubled-quote handling inside `quoted()` is a known equivalent mutant; report it, it is not required.

**Documentation.** Code docs only, plus the `pg_version_matrix_integration.rs` module doc naming the new test. No spec, ADR, reference, diagram, traceability, `AGENTS.md` or README change: nothing in `specs/reverse-engineering`, ADR-008 or `docs/reference/model-files.md` binds a lexical mode.

**Grade:** moderate. Executed by the session.

**Review must confirm:**

1. No `ordinary_string_backslash_escapes`, `resolve_ordinary_string_mode` or `*_with_mode` symbol remains; the `E'...'` branch is intact.
2. The red output for tests 1–5 was recorded at HEAD.
3. The texts were captured from containers.
4. The legacy tests were converted, not dropped.
5. The original F12 regressions pass, and the a3b9e75~1 harness fails them.
6. (A)–(D) meet their counts with 0 mismatches.
7. M1–M6 are killed.
8. fmt, clippy (`-p adapter-pg --all-targets -D warnings`) and adapter-pg nextest pass with `RUST_LOG` unset.
9. Only the listed files changed.
10. Only disposable containers were used.

**Unverified at planning time:** the byte identity of `pg_get_expr(conbin, conrelid, true)` with the inner text of `pg_get_constraintdef(oid, true)`, and the per-column `pg_get_indexdef` oracle. Confirm both on a sample first, and fall back to the round-trip oracle otherwise. Role-level `off` and PG 15 have never been driven.

### 2. Loader: resolve a trigger's `constraintTable` against every modeled relation

**Findings:** F08-M1a. **Owning contracts:** `specs/project-save-load/spec.md:44`, `:77`; project-save-load task 7; `docs/reference/model-files.md`; ADR-007.

**Cause at source.**

- `crates/core/src/project/semantic.rs:682-692` checks `constraintTable` with `index.table_columns.contains_key`, and `table_columns` holds tables only (`:352-364`).
- The importer resolves the same field in `EntityNamespace::Relation` (`crates/core/src/reverse_engineering/orchestrator.rs:744`), which holds tables, views, matviews and sequences (`:412-440`), and also column keys (`register_columns`, `:420`; `:561-571`).
- Introspection joins `tgconstrrelid` with no relkind filter (`crates/adapter-pg/src/introspection/triggers.rs:156`).
- `docs/reference/model-files.md:1123` says "the second table".

The loader is the side that disagrees with PostgreSQL.

**Sizing tiers.**

1. Accept — refused: a fresh import of a legal database cannot reopen (spec `:44`).
2. Product or UX — refused: database content is input.
3. One line — sufficient: resolve against the existing `relation_names` (`semantic.rs:366-382`) with target kind `"relation"`, plus a one-sentence reference correction.
4. Not reached.

**Remedy.** At `semantic.rs:682-692`, resolve against `index.relation_names` and report target kind `"relation"`. Leave FK `referencedTable` and `partitionOf` table-only. Amend `docs/reference/model-files.md:1123`: `constraintTable` names "the relation (table, partitioned table, view, materialized view or sequence) given in `CREATE CONSTRAINT TRIGGER ... FROM`".

**Refused remedies.**

- Narrowing the importer to tables: it contradicts `model-files.md:201` and trips `semantic.rs:401-411`.
- Deleting the check: spec `:77` requires resolution.

**Regression test first.**

- `a_constraint_trigger_from_a_view_a_materialized_view_or_a_sequence_resolves_internally`: three cases, each expecting `load_project` Ok. Red at HEAD with `MissingInternalReference` at `/tables/0/triggers/0/constraintTable`.
- `an_internal_constraint_table_naming_no_relation_is_refused`: an absent target, and a name held only by a function. Asserts the variant, target kind `"relation"`, `file_path` and `json_path`. Red at HEAD on the target kind.

**Driven-range check.**

- Loader level: target kind in {table, partitioned table, view, matview, sequence, function name only, procedure name only, enum/domain/composite name only, a `schema.table.column` string, absent} × external in {false, true} × {same schema, other selected schema, unselected schema}: 60 cases. The oracle is written from relkind semantics: internal is accepted iff the relkind is r/p/v/m/S; external is accepted iff `external_reference_accepted(target_present)` (step 4's predicate, `!target_present` while the rule at `semantic.rs:401-411` stands).
- Live, on disposable `postgres:14`–`postgres:17`: a constraint trigger FROM each accepted relkind, with the target schema selected and unselected. At least 40 imports, each through import, `write_project`, `validate_project_file` and `load_project`. Target: 0 refusals. Baseline: 3 refusals in 5 selections.

**Mutations to kill:** revert to `table_columns`; resolve against `column_names`; resolve against `function_names`; delete the branch; negate the existence test; keep target kind `"table"`.

**Documentation.**

- `docs/reference/model-files.md:1123`.
- `scripts/check-docs.sh --full`.
- Grep `docs/c4/project-save-load-c4.md` and `docs/mermaid/project-save-load-diagrams.md` for a `constraintTable` namespace statement, and update them only if one exists.
- No traceability, `AGENTS.md` or README change.

**Grade:** minor.

**Review must confirm:**

- The loader namespace equals the importer's `Relation` set minus column keys: tables, partitioned tables, views, matviews and sequences. The column-key overlap of the importer's `Relation` namespace belongs to the dotted-identifier class, which no step schedules (see "Unplanned items").
- No other reference field was widened.
- Every test or message pinning `"table"` for this field is updated.
- The live repro s1/s2 reloads.

**Unverified at planning time:** PG 14–16 accepting FROM a view, matview or sequence (driven only on PG 17). The live check confirms it before the reference wording is final.

### 3. Importer: resolve a trigger's function against modeled functions only

**Findings:** F08-M1b. **Owning contracts:** ADR-008; `docs/reference/model-files.md:1113`; `specs/project-save-load/spec.md:44`.

**Cause at source.**

- `orchestrator.rs:449-456` registers procedures in `EntityNamespace::Routine` next to functions (`:441-448`).
- `TriggerFunction` is the only kind that targets `Routine` (`crates/core/src/model/cross_reference.rs:125-133`).
- `corrected_trigger` resolves the trigger function there (`orchestrator.rs:754`).
- PostgreSQL binds a trigger to a function only (`pg_trigger.tgfoid`).
- The loader resolves against functions only (`semantic.rs:383-388`, `:673-681`), and `semantic.rs:1317` pins exactly that.

Here the importer is the side that is wrong.

**Sizing tiers.**

1. Accept — refused: the import cannot reopen.
2. Product or UX — refused.
3. One line — sufficient: delete the procedure loop. Nothing else targets `Routine`.
4. Not reached.

**Remedy.** Remove the procedure loop from `register_relations_and_routines`, and update its doc comment and the module docs (`:82-83`). Leave `EntityNamespace`, `cross_reference.rs` and `crates/core/src/editing/impact.rs:903-957` unchanged. The last is part of the namespace-blind impact graph, which no step schedules (see "Unplanned items").

**Refused remedies.**

- Widening the loader's `function_names` to procedures: PostgreSQL never binds a trigger to a procedure, and it would invert `semantic.rs:1317`.
- A Function-only namespace variant: tier 4 for a result the deletion already gives.
- Editing `impact.rs`'s registration: out of scope.

**Regression test first.** In the orchestrator's `FakeIntrospector` tests:

- `trigger_function_named_only_by_a_procedure_is_recorded_external`: `x.p` is a procedure, and a trigger's function is `x.p`. Expect `external:true`, and `write_project` then `load_project` Ok. Red at HEAD.
- Control `trigger_function_named_by_a_modeled_function_is_internal`.

**Driven-range check.**

- `FakeIntrospector` level. Scenarios:
  - a function `f` in the same selected schema;
  - only a procedure `f`;
  - both;
  - neither;
  - a function in an unselected schema;
  - the same shapes cross-schema.

  At least 20 randomized name sets each, 200 cases or more. Oracle: external iff no function named `f` exists in the selection; load Ok for every case.
- Live, on disposable `postgres:14` and `postgres:17`: the tcn-plus-same-named-procedure repro `x` and the moddatetime control `y`. Both reload.

**Mutations to kill:** re-add the procedure loop; register functions under `Relation`; resolve the trigger function in `Relation`.

**Documentation.** Code doc comments. Optionally `docs/reference/model-files.md:1113` ("a function; PostgreSQL never binds a trigger to a procedure"); if edited, run `scripts/check-docs.sh --full`. No diagram, traceability or README change.

**Grade:** minor.

**Review must confirm:**

- Only the orchestrator registration changed.
- `semantic.rs:1317` passes unmodified.
- The x/y repros reload.

### 4. Loader: one negative regression per identity family and per reference field

**Findings:** F08-D4 (per-family half). **Owning contracts:** project-save-load task 7; `plans/plan-readiness-fixes-code-quality.md:79`. **Depends on:** 2.

**Cause at source.** Only four in-tree negative tests reach the new checks (`semantic.rs:1317`, `:1423`, `:1455`, `:1488`). The stage-1 mutation run (`tmp/reverification/project.json` D4) neutralized 28 per-check mutants; 5 were killed (table own id, column id, trigger function, the whole FK check, procedures in the function namespace) and 23 survived.

**Sizing tiers.**

1. Accept — refused: the checks can be deleted silently.
2. Product or UX — not applicable.
3. One line — refused: one example cannot kill 23 independent mutants.
4. A table-driven test set — required. It adds no production code.

**Remedy.** Table-driven tests in the `semantic.rs` test module, using `real_project_files`.

- **Identity.** For each of the 17 id-bearing families (extension, schema, sequence, enum, domain, composite, table, column, constraint, table index, trigger, rlsPolicy, view, materialized view, matview index, function, procedure): a cross-family duplicate and a same-family duplicate. Where a manifest invariant fires first, assert that variant instead (`DuplicateSchemaId`, `DuplicateExtensionId`). Each case asserts the exact variant, `file_path`, `json_path`, `first_file_path` and `first_json_path`.
- **References.** For each of `installSchema`, `ownedBy`, `partitionOf`, FK `referencedTable`, FK `referencedColumns[k]`, trigger `function`, `constraintTable`, view `dependencies` and matview `dependencies`:
  - a missing internal target;
  - a wrong-namespace target: a procedure for `function`; a view for `partitionOf`; a view for FK `referencedTable`; a table name for `installSchema`; a sequence for view `dependencies` (accepted); a view for `constraintTable` (accepted);
  - an external target that is present, and an external target that is absent. Both compute their expected verdict through `fn external_reference_accepted(target_present: bool) -> bool`, one named function in the test module whose body is `!target_present` while the rule at `semantic.rs:401-411` stands.

**Refused remedies.** Pinning only the reported examples.

**Regression test first.** No production change, so red is proven by mutation. Neutralize each check under the mutation list one at a time, and show that at least one new test fails for each. Put the kill table in the commit body.

**Driven-range check.** Against `cargo nextest run -p pg-schema-core -E 'test(project::semantic)'`, run every mutant listed below, then one combined mutant that applies all 30 per-check mutants at once. Required: every listed mutant killed. Baseline: 5 of the 28 stage-1 per-check mutants killed. Restore `semantic.rs` byte-identically afterwards and show `git diff` empty.

**Mutations to kill.** The 28 stage-1 per-check mutants, by id:

- I-01 to I-17: the duplicate-id record removed, per family: extensions, schema, sequences, enumTypes, domainTypes, compositeTypes, tables, columns, constraints, table indexes, triggers, rlsPolicies, views, materializedViews, matview indexes, functions, procedures.
- R-01 to R-08: the reference check forced true, per check: installSchema, ownedBy, partitionOf, the whole FK check (table and columns together), trigger function, constraintTable, view dependencies, matview dependencies.
- X-01: the external branch disabled.
- N-01: sequences dropped from `relation_names`.
- N-02: procedures added to `function_names`.

That is 17 + 8 + 3 = 28. Added beyond the stage-1 set:

- R-09: the FK `referencedTable` check forced true with the column check intact.
- R-10: the FK `referencedColumns[k]` check forced true with the table check intact.
- C-01, C-02: the coarse mutants (drop the `validate_entity_ids` call; drop the `validate_references` call).
- Step 2's mutants.
- The combined mutant.

**Documentation.** None.

**Grade:** low.

**Review must confirm:**

- Every assertion checks the exact pointer and variant, not only `is_err()`.
- Every listed mutant is killed, by id, in the commit body's kill table.
- The external cases go through `external_reference_accepted` and nowhere restate the rule.

### 5. Full-fixture import, save and load round trip on PostgreSQL 14–17

**Findings:** F08-D4 (full-fixture half); F08-M1 end-to-end proof. **Owning contracts:** `plans/plan-readiness-fixes-code-quality.md:79`; project-save-load criterion 5 and task 7; `docs/standards/CI.md` gate 1. **Depends on:** 1, 2, 3.

**Cause at source.** No tracked test pairs `fixtures/*.sql` with `load_project`. The callers are `crates/core/src/project/*`, `crates/adapter-fs`, `crates/app/src/project_service.rs` and `crates/app/tests/confirmed_workspace_integration.rs:191`, and none of them consumes a fixture.

**Sizing tiers.**

1. Accept — refused: F08-M1 shows the gap bites.
2. Product or UX — not applicable.
3. One line — refused: the orchestrator tests stop at `ImportOutcome`.
4. One new integration file — required. It follows the pattern of `crates/adapter-pg/tests/import_orchestrator_integration.rs` and uses core's in-memory `write_project`, `validate_project_file` and `load_project`, which `adapter_fs::load_project` delegates to (`crates/adapter-fs/src/load.rs:89-113`). The one manifest change is `serde_json = { workspace = true }` as a dev-dependency of `crates/adapter-pg`, which the independent walk needs to read the written files: a `Cargo.lock` edge only, no new crate.

**Remedy.** Add `crates/adapter-pg/tests/project_fixture_round_trip_integration.rs`, gated by `postgres-integration-tests` and parameterized with rstest over `postgres:14`/`15`/`16`/`17`.

- Inputs:
  - the full selection of acme, medium, rls_heavy and large;
  - an inline synthetic schema: constraint triggers FROM a view, a matview and a sequence; tcn's trigger function plus a same-named procedure; the moddatetime control; cross-schema partitions; cross-schema `ownedBy`; view-on-view-on-matview across schemas; an external FK to an unselected schema.
- Pipeline: `ImportOrchestrator::import`, then `write_project`, then `validate_project_file` per file, then `load_project`.
- Asserts: schemas and extensions equal, and a byte-identical re-write.
- The file's independent JSON reference walk (below) is committed in the file, and its external rule is one local `fn external_reference_accepted(target_present: bool) -> bool` with body `!target_present` while the rule at `semantic.rs:401-411` stands.

**Refused remedies.**

- (a) An adapter-fs dev-dependency: no semantic gain, and it touches `Cargo.lock` and the dependency-currency gate.
- (b) Committed golden project directories: they go stale with every introspection change.

**Regression test first.** Prove red two ways, and state both runs in the commit body:

- run the test on the parent of step 2, where the synthetic s1/s2/x selections are refused;
- revert step 2 and step 3 separately in a scratch build; each revert turns its own cases red.

The fixture cases themselves must be green.

**Driven-range check.**

- Every non-empty selection: acme 31, medium 15, rls_heavy 3, large 51 (full, each single, each all-but-one, 24 seeded random), synthetic 15. That is 115 per major on PG 14 and PG 17 (230 imports or more), plus the full selection of every fixture on PG 15 and PG 16.
- Independent oracle: a `serde_json` walk over the written files that is not core's reader. Ids are unique across all files; every `external:false` reference resolves in the namespace `docs/reference/model-files.md` assigns its field; every `external:true` reference satisfies `external_reference_accepted(target_present)`. Also: load Ok, model equality, and a byte-identical re-save.
- Target: 0 refusals on four majors. Baseline: 161 imports on 2 majors.

**Mutations to kill:** revert step 2; revert step 3; the equality assertion reduced to schema names; the walk's id check removed (a constructed duplicate-id file set).

**Documentation.**

- `specs/project-save-load/plan.md`, test-strategy table: add the row "containerized PG 14–17: full-fixture import → write → load round trip (criterion 5)".
- `scripts/check-docs.sh --full`.
- `docs/traceability.md`: criterion 5 maps to task 7, so verify it and do not edit.
- No diagram or README change.

**Grade:** minor.

**Review must confirm:**

- The test is feature-gated, so the fast loop stays Docker-free.
- Only disposable testcontainers are used.
- The only dependency change is the `serde_json` dev-dependency edge of `crates/adapter-pg` (no new crate).
- The plan row names PG 14–17.
- The walk resolves references from `docs/reference/model-files.md`, not by calling core's reader.

### 6. Editor: seed draft-id minting from the loaded model

**Findings:** F08-D2. **Owning contracts:** `docs/reference/model-files.md:166-179` (stable opaque ids); `specs/model-editing/spec.md:48`; project-save-load task 7. **Serialized after:** 4 (same file).

**Cause at source.**

- `EditSessionState::new` sets `draft_seq` to 0 (`crates/ui/src/edit_session_state.rs:647`, `:671`).
- `apply_live_model` swaps the service and keeps the counter (`:689-692`).
- Production builds `EditSessionState::default()` (`crates/ui/src/edit_session_bridge.rs:1508`) and feeds models through `apply_live_model` (`:1657`, `:1670`, `:1733`, `:3512`, `:3552`).
- Ids are minted as `{prefix}_draft_{seq}` (`edit_session_state.rs:6344-6351`, `:3658-3663`, `:7048-7050`, and the `default_new_*` functions).
- Editing validation checks names only (`crates/core/src/editing/validation/uniqueness.rs:67-79`), and the loader refuses duplicate ids (`semantic.rs:314-338`).

**Sizing tiers.**

1. Accept — refused: create, save, restart and create again makes the project unloadable.
2. Product or UX — refused.
3. One line — sufficient: in `new()` and `apply_live_model()`, set `draft_seq = draft_seq.max(highest draft suffix in the model)`. The only helper is an id visitor, extracted from the loader's own walker (`semantic.rs:466-610`), so the family list exists once.
4. Not reached.

**Remedy.**

- In `semantic.rs`, extract the 17-family walk inside `validate_entity_ids` into `pub fn visit_entity_ids(schemas, schema_file_labels, extensions, visitor(&EntityId, file, json_path))`. Re-export it from `crates/core/src/project.rs`, and make `validate_entity_ids` a caller of it.
- In `edit_session_state.rs`, add `fn highest_draft_suffix(schemas, extensions) -> u64` over the visitor. It covers every `_draft_` prefix, including `tbl_part_draft_N`, and parses the numeric suffix after the last `_draft_`.
- Apply `draft_seq = draft_seq.max(highest_draft_suffix(..))` in `new()` and in `apply_live_model()`.

**Refused remedies.**

- Random or UUID ids: a new dependency and nondeterministic tests.
- A duplicate-id validator without the minting change: every second-session create would be refused.
- Re-minting ids on load: breaks id stability.
- Persisting the counter: a model-file format change, outside this step. This plan does not grade it; a proposal to schedule it gets its own graded decision.

**Regression test first.** `a_second_session_over_a_saved_model_mints_ids_the_model_does_not_hold`:

- Session 1 over `[sales]`: `load_create_table_in`, confirm; add a column (`col_draft_2`), confirm.
- Session 2: a fresh `EditSessionState::default()` plus `apply_live_model(session-1 model)`; create a table and confirm.
- Assert that every id is unique by an independent `HashSet` over the written JSON, and that `write_project` then `load_project` is Ok.

Red at HEAD: `DuplicateEntityId` at `/tables/1/id`.

**Driven-range check.**

- At least 1,000 seeded scripts, each of 2–5 sessions. Every session is a fresh `default()` plus `apply_live_model(loaded model)`, and performs at least 10 random creates across every create kind, plus `add_column`, undo and redo.
- `write_project` then `load_project` between sessions; 20,000 creates or more in total.
- Oracle: a `serde_json` walk over every `id` key in the written files (not core's visitor) finds no duplicate, and load is Ok.
- Re-run step 4's identity-family mutants I-01 to I-17 against the extracted visitor: every one is still killed.

**Mutations to kill:** seeding only in `new()`; seeding from table ids only; ignoring extension ids (add an `ext_draft_N` case); seed = max − 1; parsing the first digit run.

**Documentation.** None; ids stay opaque.

**Grade:** minor.

**Review must confirm:**

- Loader error output is unchanged: the step 4 tests and the existing semantic tests pass unmodified, and I-01 to I-17 are killed against the extracted visitor.
- The seed never lowers the counter.
- Every draft prefix is covered.

### 7. Editor: a partition create draft mints fresh ids for the columns it copies

**Findings:** F08-P. **Owning contracts:** `specs/model-editing/spec.md:41` (partition round-trip parity); `docs/reference/model-files.md:166-179`. **Depends on:** 6.

**Cause at source.**

- `load_create_partition` copies the parent's columns (`edit_session_state.rs:1591-1594`, via `table_columns_of` at `:4120-4129`).
- `ColumnDraft::from_column` keeps `column.id` (`:4492-4496`, `:7088-7090`), and `to_column` reuses it (`:7126-7128`).
- Core appends the partition verbatim (`crates/core/src/editing/apply.rs:1271-1280`).
- The loader refuses the duplicates (`semantic.rs:525-531`).

Established by reading.

**Sizing tiers.**

1. Accept — refused.
2. Product or UX — refused: partition creation is specified.
3. One line — sufficient: in `load_create_partition`, rebuild each copied column with a freshly minted `col_draft_{seq}`, incrementing per column.
4. Not reached.

**Remedy.** As tier 3. Keep name, type, nullability, default, generation and comment. Extend `load_create_partition_copies_the_parent_table_columns` (`:10749`) to assert that the ids differ from the parent's.

**Refused remedies.** Re-minting inside core `apply_partition`: it changes core create semantics for every caller and hides the producer defect.

**Regression test first.** `a_created_partition_carries_column_ids_distinct_from_its_parent`: over `session_with_orders`, run `load_create_partition("sales","orders")`, `set_name`, and confirm (Committed). Assert unique ids by an independent JSON walk, and that write then load is Ok. Red at HEAD with `DuplicateEntityId` at `/tables/0/columns/0/id`. This red run is the first reproduction of the defect.

**Driven-range check.** For every table of the imported acme, medium, rls_heavy and large models (250 tables or more, including partitioned parents and tables with 0 to N columns): partition create, confirm, then write and load. Oracle: the independent id walk finds no duplicate, and load is Ok. Target: 0 failures.

**Mutations to kill:** keep the parent id for column 0; one id shared by all copied columns; mint without incrementing `draft_seq`.

**Documentation.** None.

**Grade:** minor.

**Review must confirm:**

- The partition update path (`load_partition`) still preserves ids.
- The red run reproduced the defect.

### 8. Editor: the default extension draft's install-schema flag follows the model

**Findings:** UI-D8. **Owning contracts:** `docs/reference/model-files.md:1339`; `specs/model-editing/spec.md:48`.

**Cause at source.**

- `default_new_extension` builds `installSchema` as `Reference::new("public", false)` (`edit_session_state.rs:6513-6521`), and the extra-field defaults repeat it (`:304-305`).
- `load_create_extension` (`:1556-1559`) never consults the model.
- The flag is `false` iff the schema is modeled (`model-files.md:1339`), and the loader refuses otherwise (`semantic.rs:619-628`).

**Sizing tiers.**

1. Accept — refused: the default flow writes an unreopenable project.
2. Product or UX — removing the default is a UX change, and under the commit-time gate (step 21, if ruled) the untouched default would become a refused confirm.
3. One line — sufficient: `external = !schemas.any(name == "public")`.
4. Not reached.

**Remedy.** Pass the derived flag into `default_new_extension(seq, public_is_modeled)`. The checkbox then opens checked when `public` is not modeled. No QML change.

**Refused remedies.** Defaulting to the first project schema: it picks a schema that differs from PostgreSQL's default.

**Regression test first.**

- `the_default_extension_draft_marks_public_external_when_public_is_not_modeled`: over `[hr]`, create `pgcrypto` and confirm. Assert `install_schema_external()`, and that write then load is Ok. Red at HEAD.
- Control `the_default_extension_draft_is_internal_when_public_is_modeled`: over `[public]`, the flag is false.

**Driven-range check.** Every subset of {public, sales, inventory, hr, audit} (32): default create, confirm, write, load. Oracle: `external == !subset.contains("public")`, and load Ok. Step 20 re-runs it under the ruled half-1 option.

**Mutations to kill:** constant false; constant true; case-insensitive comparison.

**Documentation.** None; `model-files.md:1339` already states the rule.

**Grade:** minor.

**Review must confirm:**

- Only the create default changed.
- ui-state t19 reproduces clean.

### 9. Rename: rebind triggers only when the renamed function is the overload they are bound to

**Findings:** F05-D2. **Owning contracts:** model-editing tasks 5–12; `specs/model-editing/spec.md:41`, `:43`, `:48`; `docs/reference/model-files.md:1113`, `:1206-1213`.

**Cause at source.**

- `Rename::function` delegates to `routine_rename`, and `crates/core/src/editing/rename.rs:242-256` inserts `routines["schema.old"] = "schema.new"` unconditionally.
- `rename.rs:533` rewrites every trigger whose function reference equals that key, in every schema (`:280-297`).
- The caller (`crates/core/src/editing/apply.rs:874-876`) passes only the renamed function.
- Overloads are legal (`crates/core/src/editing/validation/uniqueness.rs:31-34`, `:573-584`). A trigger function takes no arguments, so at most one overload per name can be bound.
- The loader resolves by name only (`semantic.rs:671-679`).

**Sizing tiers.**

1. Accept — refused: the trigger silently rebinds to a function PostgreSQL would not bind.
2. Product or UX — refused: renaming any overload is specified.
3. One guard in `Rename::function` — sufficient. It uses the sibling list the caller already holds (`apply.rs:868-875`) and the existing `input_argument_types` with its visibility widened.
4. Not reached.

**Remedy.** `Rename::function(schema, old, new, functions)` inserts the routines mapping only when:

- (a) no other function in the pre-edit slice (`id != old.id()`) is named `old.name()`; or
- (b) `input_argument_types(old.arguments())` is empty.

Keep the `sql_names` push, so SQL mentions stay fail-closed. Widen `uniqueness.rs:573` `input_argument_types` to `pub(in crate::editing)` and reuse it; do not copy it. Rewrite the rustdoc of `Rename::function` (`rename.rs:187-189`).

**Refused remedies.**

- (1) Refuse every rename of an overloaded, trigger-referenced function: it over-refuses a determinable case.
- (2) Signature-carrying trigger references: a model-file shape change, outside this step. This plan does not grade it; a proposal to schedule it gets its own graded decision.
- (3) A signature-aware loader: a name-only reference cannot express it.

**Regression test first.** In the `apply.rs` tests, through `EditOperationService::apply`, with the round-trip pattern at `apply.rs:2632-2650` and exact undo/redo:

- (a) `rename_function_overload_keeps_triggers_bound_to_the_no_argument_overload`: `notify()` returns trigger, `notify(text)` returns void; a plain trigger, a constraint trigger, and a trigger in a second schema all reference `app.notify`. Rename `notify(text)` to `notify_text`: all three stay `app.notify`. Red at HEAD.
- (b) `rename_the_trigger_overload_rebinds_triggers_while_a_sibling_keeps_the_name`: green at HEAD.
- (c) `rename_the_sole_function_with_arguments_still_rebinds_its_triggers`: green at HEAD.
- (d) `zero_input_overload_is_identified_by_input_arguments_not_all_arguments`: `audit(OUT r integer)` and `audit(IN x integer)`. Renaming the OUT-only overload rebinds; renaming the IN overload does not (red at HEAD).

**Driven-range check.**

- At least 5,000 generated worlds: 1–4 functions over 1–2 names, 0–3 arguments of modes In/Out/InOut/Variadic/Table, filtered through `validate_name_uniqueness`; 1–3 triggers per name (plain and constraint, same and other schema); one random function renamed.
- Independent oracle: each trigger's bound function by PostgreSQL's rule — the unique zero-input overload with that name, else the sole function with that name, else unbound. Bound ids are identical before and after; unbound references are unchanged and still resolve.
- Every commit passes write then load, and exact undo/redo.
- Cross-check at least 50 worlds on disposable `postgres:17` with `ALTER FUNCTION ... RENAME`, comparing `tgfoid::regproc`.
- A committed proptest over the same generator (core already carries `proptest`).
- Target: 0 mismatches.

**Mutations to kill:** unconditional insert; arity test inverted; drop branch (a); `arguments().is_empty()` in place of input arguments; the sibling check not excluding `old.id()`.

**Documentation.** Rustdoc only. No spec, reference, diagram, traceability or README change.

**Grade:** minor.

**Review must confirm:**

- The tests were red at HEAD.
- `Reference`, the model-file shape and `semantic.rs` are unchanged.
- `input_argument_types` has one definition.
- Cross-schema and constraint triggers are covered.
- The driven count and the PG sample are recorded.

### 10. Rename: refuse a partition-key column rename whose new name PostgreSQL would quote

**Findings:** F05-D3. **Owning contracts:** model-editing plan step 5; `docs/reference/model-files.md:119-128`; `docs/decisions.md` data-type-qualification-scope.

**Cause at source.**

- `rename.rs:398-400` rebuilds the key with `mapped_columns` (`:590-595`), which substitutes the raw new name.
- `crates/core/src/editing/rename/checks.rs:170-179` exempts those entries from every check.
- Introspection stores `pg_get_partkeydef` text verbatim (`crates/adapter-pg/src/introspection/tables.rs:502-504`).
- An unbalanced-quote name makes `identifiers()` return `None` (`checks.rs:803-808`), and `sql()` then refuses every later rename (`:349-351`).
- The same class is closed for `dataType` by refusal (`checks.rs:329-333`, `is_bare_identifier` at `:485-493`).
- All three entry points use `Rename::table`: `apply.rs:581`, `:1376`, `:1508`.

**Sizing tiers.**

1. Accept — refused: the entry names a different column, and the lockout is created by the rename itself.
2. Product or UX — refused: quoted identifiers are required (`specs/model-editing/spec.md:69-72`).
3. One condition in the existing partition-key loop, reusing `is_bare_identifier` — sufficient. The refusal flows through the existing `UnsupportedRename` path (`rename.rs:352-366`; `commit.rs:198-236`).
4. Not reached.

**Remedy.** In the partition-key loop of `checks.rs`, for an entry at index `i` that is contained in `names`, look up the new name in `self.columns[table.id()]`. Return `Some((table.id(), format!("partitionKey[{i}]")))` when `!is_bare_identifier(new_name)`. Leave the bare rewrite unchanged. Update the rustdoc of `is_bare_identifier` (`:460-484`) to name both callers.

**Refused remedies.**

- (1) Composing a quoted identifier: `docs/decisions.md` data-type-qualification-scope (KEEP).
- (2) Refusing every partition-key column rename: pinned by `apply.rs:2865`.
- (3) Treating untokenizable text as no dependency: that fails open.
- (4) Unquote-and-rewrite of quoted entries: minor, not must-fix.

**Regression test first.**

- (a) `rename_partition_key_column_refuses_a_new_name_that_would_need_quoting`: key `["region","created_on"]`; new names `CreatedOn`, `with space`, `select`, `between`, `a.b`, `--dash`, `semi;colon`, `quo"te`, `abc$def`, `ünï`, `x), (SELECT 1`, through the Column and Table drafts. Each gives `CommitError::Invalid` with `UnsupportedRename{entity, "partitionKey[1]"}`, schemas unchanged and `!can_undo()`. Red at HEAD.
- (b) `refused_partition_key_rename_leaves_unrelated_renames_possible`: red at HEAD.
- (c) `rename_partition_key_column_to_a_bare_name_rewrites_the_entry`: green at HEAD.
- Cover the Partition draft if the helpers can build a sub-partitioned partition. Otherwise record the by-construction argument (`apply.rs:1508`).

**Driven-range check.**

- At least 12,000 cases. Baseline: 11,803.
  - New names: every `pg_get_keywords()` word in every category; generated names of 1–63 bytes over `{a-z, A-Z, 0-9, _, $, space, ", ', ., ;, -, /, *, (, )}` plus ß, İ, Ω, ǅ and CJK.
  - Crossed with key position (sole, first, middle, last of 1–3) and the three entry points.
- Oracle: disposable `postgres:17`, where `quote_ident(n) = n` decides the verdict. For at least 200 names, run `ALTER TABLE ... RENAME COLUMN` and compare `pg_get_partkeydef`.
- Every refusal leaves the model byte-identical with no history entry. Every commit passes write then load, and undo/redo.
- After every case, an unrelated table rename commits.
- Target: 0 mismatches.

**Mutations to kill:** remove the gate; gate on the old name; `RESERVED_WORDS` in place of `is_bare_identifier` (killed by `between`); gate only entry 0; allow `$` in the predicate; silently skip the rewrite.

**Documentation.** Rustdoc only.

**Grade:** minor.

**Review must confirm:**

- Red before green for (a) and (b).
- `is_bare_identifier` and `NEEDS_QUOTING` are unchanged, and no quoting is composed.
- D9 is unchanged.
- The step does not claim to close the lockout reachable by typing a malformed key directly.
- All three entry points reach the gate.

### 11. Rename: a schema rename detects every reference qualified by the renamed schema, modeled or not

**Findings:** F05-D1, F05-D4; F05-D15 (the test comment whose scope this step changes). **Owning contracts:** `docs/reference/model-files.md:96-128`; model-editing plan step 5; `specs/model-editing/spec.md:48`, `:94`; `docs/decisions.md` data-type-qualification-scope. **Depends on:** 10.

**Cause at source.**

- `rename.rs:57-127` derives detection from modeled entities only: `sql_names` at `:68-83` and `:100-113`, `type_names` at `:114-125`.
- `checks.rs:297-307` `data_type()` matches only modeled pairs.
- `:329-339` `retarget_data_type` retargets only a modeled `type_names` entry.
- `:341-383` `sql()` returns early when every list is empty (`:342-348`), so renaming a schema with no modeled entities scans nothing. When any list is non-empty, a text `identifiers()` cannot tokenize refuses the rename (`:349-351`).
- `:181-232` apply the same predicate to domain, composite and routine signatures.
- `commit.rs:510-525` moves the extension's `installSchema` in the same edit.
- The tokenizer (`checks.rs:718-827`) transforms a mention only by lowercasing an unquoted identifier (`str::to_lowercase`), collapsing `""` inside a quoted identifier, collapsing `''` inside a literal, and dropping the `\` of an `E'...'` escape. It decodes neither `U&` identifiers nor numeric escapes.

**Sizing tiers.**

1. Accept — refused: the committed model names a schema that does not exist in it.
2. Product or UX — refused: schema rename is specified.
3. Small changes to three existing predicates — sufficient. `Rename::schema` records the old name beside the new one (`rename.rs:48-53`, `:64-67`). `data_type()`, `retarget_data_type()` and `sql()` key on "qualified by the old schema", and the early return counts the pair behind a necessary-condition pre-filter, so that the malformed-text refusal does not reach texts that cannot name the old schema. The existing branches still decide retarget versus precise refusal, with diagnostics identical to 151a3a5 and fd391b8. This also deletes the schema path's `type_names` population (`:114-125`).
4. Not reached.

**Remedy.**

- (1) A schema-rename pair (old, new) set only by `Rename::schema`.
- (2) `data_type(text)`: when the pair is set, true if the text's leading schema segment equals `old`, bare or quoted. Reuse the `segment` helper inside `qualified_type_name_start` (`checks.rs:691-703`). This path does not call `identifiers()`.
- (3) `retarget_data_type`: when the pair is set and `is_bare_identifier(new)`, retarget a leading `old` segment to `new.` followed by the verbatim remainder. A non-bare new name still refuses.
- (4) `sql()`: count the pair in the early-return guard, with the pre-filter `may_name(text, old)`:
  - `may_name` is true iff every maximal non-empty segment of `old` between `"`, `'` and `\` characters occurs in `text` under a per-character fold (`char::to_lowercase`, then `ς` mapped to `σ`) applied to both sides. An old name with no such segment always passes.
  - It is consulted only when `sql_names`, `column_sql_names` and `columns` are all empty, that is, when every remaining detection is qualified by the old schema. A text for which it is false returns `false` before `identifiers()` runs.
  - Otherwise match the adjacent tokens (`old`, `.`) anywhere. Inside the regclass-literal branch (`:361-374`), also match when `identifiers(literal)` starts with [`old`, `.`]. Only schema renames do this.
  - Why the pre-filter misses nothing the tokenizer sees: each tokenizer transformation listed under the cause only lowercases characters or deletes `"`, `'` or `\` characters, so a text in which `identifiers()` can produce a token or literal-derived identifier equal to `old` contains every segment of `old` under the fold. The `ς`→`σ` mapping absorbs `str::to_lowercase`'s final-sigma choice. `U&` identifiers and numeric escapes are not decoded by the tokenizer itself (entry E1), so the pre-filter adds no miss the tokenizer lacks.
- (5) Delete `rename.rs:114-125`. Keep `sql_names`, `relations` and `routines`.
- (6) Refactor: rustdoc of `retarget_data_type` (`checks.rs:309-328`) and `Rename::schema`, and the comment at `crates/ui/src/edit_session_state.rs:7584-7589`. Its assertion is unchanged.

**Refused remedies.**

- (1) Rewriting SQL text: plan step 5 forbids blind substitution.
- (2) Retargeting domain, composite and routine signatures instead of refusing: pinned by `apply.rs:2347`.
- (3) Composing a quoted schema name: data-type-qualification-scope (KEEP).
- (4) A load-time resolution pass: data-type-qualification-scope (KEEP).
- (5) A raw, case-sensitive substring pre-filter: it misses uppercase unquoted spellings and doubled quotes, so it fails open.
- (6) Exempting routine bodies: a separate product question.
- (7) Counting the pair in the guard without a pre-filter: it extends the malformed-text refusal to every schema rename, the lockout class the 909e373 ruling kept out of the column-removal walk.

**Regression test first.** Round trips through the `apply.rs:2632-2650` pattern.

- (a) `schema_rename_retargets_extension_typed_columns_of_an_otherwise_empty_schema`: `public` is empty; citext is installed in `public`; `app.users(email public.citext, tags public.citext[])`; a view column typed `public.citext`. Rename `public` to `extensions`: the types become `extensions.citext` and `extensions.citext[]`, `installSchema` is `extensions`, and it round-trips with exact undo/redo. Red at HEAD.
- (b) `schema_rename_refuses_unmodeled_types_it_cannot_retarget`, each refusing at its exact field with the model unchanged. Red at HEAD:
  - domain `baseType`;
  - composite `attributes[0].dataType`;
  - function `arguments[0].dataType` and `returnType`;
  - procedure argument;
  - a table column under the new names `Extensions`, `select` and `with space`.
- (c) `schema_rename_refuses_sql_qualifying_an_unmodeled_object_of_the_renamed_schema`. Schema `util` is empty, with one world per field:
  - default `util.next_code()`;
  - a generated expression;
  - `CHECK (code OPERATOR(util.~) 'x'::text)`;
  - `CHECK ((code)::util.t IS NOT NULL)`;
  - RLS USING and WITH CHECK;
  - an index predicate and an index expression;
  - an exclusion predicate;
  - a trigger WHEN;
  - a partition-key expression;
  - a domain default and check;
  - a function argument default;
  - function and procedure bodies;
  - a view definition;
  - a matview index predicate;
  - `nextval('util.seq'::regclass)`;
  - `"util".f()` and `UTIL.f()`;
  - `"My Util".f()` for schema `My Util`;
  - `"a""b".f()` for schema `a"b`;
  - `ΣΣ.f()` for schema `σς`.

  Each refuses at its field, with the fd391b8 names. Red at HEAD.
- (d) Controls that commit unchanged (green at HEAD):
  - `utilx.f()`;
  - `'util.f()'`;
  - `-- util.f`;
  - `$$util.f$$`;
  - `"util.f"`;
  - `util + 1`;
  - a table rename inside `app` whose expressions mention `util.next_code()`.
- (e) `schema_rename_of_an_empty_schema_ignores_malformed_text_that_cannot_name_it`: a CHECK elsewhere in the model with an unterminated block comment and no `util` segment; renaming empty `util` commits. Green at HEAD; it kills the pre-filter-removed mutant.
- (f) `schema_rename_refuses_malformed_text_that_may_name_the_old_schema`: an unterminated block comment in a text that contains `UTIL.f(`; renaming empty `util` refuses at that field. Red at HEAD.
- (g) `schema_rename_scans_unqualified_mentions_when_the_schema_has_modeled_objects`: schema `util` holds function `f`, and a table of `util` has default `f()`; the rename refuses at that default, as at HEAD. Green at HEAD; it kills the pre-filter-applied-unconditionally mutant.

**Driven-range check.**

- At least 5,000 SQL cases and 3,000 dataType cases. Baseline: 2,106 and 2,610.
  - Old spellings: `public`, `util`, `Util` (quoted), `my util`, `select`, `a.b`, `ünï`, `a"b`, `a'b`, `σς`, a 63-byte name.
  - New names: the 29 recorded spellings.
  - Mention shapes: call, `OPERATOR()`, the casts `::s.t` and `::s.t[]`, regclass literals (nextval, CAST, `::regclass`), `FROM s.t` subquery, quoted, uppercase unquoted.
  - Non-mention shapes: string literal, line comment, block comment, dollar quote, quoted dotted identifier, unqualified same-name column, prefix-sharing schema.
  - Malformed shapes: an unterminated comment, string, dollar quote or quoted identifier, each with and without a mention of the old schema.
  - Crossed with all 17 scanned SQL field kinds and every dataType site, with `[]` and `[][]`.
- For introspection-reachable forms the oracle is disposable `postgres:17`: capture `format_type`, `pg_get_expr`, `pg_get_viewdef` and `pg_get_partkeydef` before and after `ALTER SCHEMA RENAME`.
  - Every field whose text PostgreSQL changed is refused, or, for a table, view or matview column with a bare new name, retargeted to exactly PostgreSQL's text.
  - Every unchanged field commits unchanged, except the enumerated fail-closed classes (malformed text that may name the old schema; routine bodies; an alias spelled like the old schema).
- For hand-typed forms, a lexical oracle written independently of `identifiers()`.
- Pre-filter oracle: for every generated mention shape, `may_name` is true (0 misses; the generator's own construction is the oracle).
- Lockout count: over every world in which a schema with no modeled entities is renamed and malformed text elsewhere in the model contains no segment of the old name, the refusals caused by that text. Target: 0.
- Report per class: 0 stale commits, 0 corrupt dataTypes, every over-refusal attributed.
- Re-run step 10's driven matrix, and the recorded scratch matrices (`/home/mario/Projects/pg-schema-rv/editing-rename/crates/core/src/editing/scratch_*.rs`, read-only inputs). Only the D1 and D4 cells may change verdict.

**Mutations to kill:** widening reverted to modeled names only; detection widened but retarget modeled-only; early-return guards not updated; qualifier match without the following `.`; raw substring match; regclass qualifier omitted; the `is_bare_identifier` gate dropped from retarget; the rule applied to table renames; the deleted `type_names` population restored while the widening is removed; the pre-filter removed (killed by e); the pre-filter case-sensitive (killed by `UTIL.f(` in f); the pre-filter without the segment split (killed by `"a""b".f()`); the `ς`→`σ` mapping dropped (killed by `ΣΣ.f()`); the pre-filter applied unconditionally (killed by g). The 151a3a5 tests (`apply.rs:2347`, `:2479`, `:2522`, `:2572`) stay green unmodified.

**Documentation.** Rustdoc and the UI comment. No spec, reference, diagram, traceability or README change.

**Grade:** moderate. It changes the refusal set of every schema rename, toward the contract already decided, and the pre-filter keeps the malformed-text refusal from reaching texts that cannot name the old schema. Executed by the session.

**Review must confirm:**

- Red before green for (a)–(c) and (f).
- `commit.rs:510-525` is unchanged, and `identifiers()` is unchanged.
- No SQL is rewritten and no quoting is composed.
- The diagnostic fields match 151a3a5 and fd391b8, and no new i18n key was added (`crates/ui/resources/i18n/en.ftl:326` is reused).
- The schema-path `type_names` population is deleted.
- `unsupported_rename_confirm_exposes_localized_diagnostic_and_keeps_input` is green with only its comment changed.
- The over-refusal classes are attributed, and the lockout count is 0.

**Unverified at planning time:**

- Whether a ui or app test expects a schema rename to commit over unmodeled qualified text. Grep `crates/ui` and `crates/app` before the red run.
- The size of the new refusal set on real imports; the driven check measures it.

### 12. Ruling-D1 removal guard: compare the whole `OWNED BY` string with each committed column

**Findings:** F06-D2. **Owning contracts:** model-editing tasks 13–14; operator ruling D1 (commit 909e373); `semantic.rs:352-363`, `:632-641`.

**Cause at source.**

- `contradictions.rs:342-348` `owned_by_parts` runs `splitn(3, '.')`.
- `:252-259` then skips the sequence whenever the split owner differs from the committed table: for schema `a.b` the split yields (`a`, `b`, `orders.id`).
- The doc at `:335-341` calls dotted names impossible. `validate_identifier` accepts `.` (`crates/core/src/editing/validation.rs:171-197`), `ObjectName::new` and `Reference::new` reject only blanks (`crates/core/src/model/name.rs:26-33`, `crates/core/src/model/reference.rs:33-43`), and introspection joins unescaped (`crates/adapter-pg/src/introspection/sequences.rs:173`).
- The loader resolves by whole-string membership.
- The same split over-refuses every update of `t` when a sequence is owned by `sales.t.x.id` (traced, not run).

**Sizing tiers.**

1. Accept — refused: ruling D1 exists to stop this commit.
2. Product or UX — refused: forbidding `.` changes which names a user may enter and is part of the dotted-identifier item, which no step schedules (see "Unplanned items").
3. One line — sufficient: compare `format!("{target_qualified}.{name}")` with `owned_by.qualified_name()` over the committed columns (`target_qualified` exists at `:211`), and delete `owned_by_parts`.
4. Not reached.

The commit-time gate (step 21) would also refuse the under-refusal, but not the over-refusal; removing the guard changes ruling D1; and step 21 lands after step 12 and executes the ruled joint OD-1/OD-7 question.

**Remedy.** In `check_incoming_references` (`:245-269`), after the `external()` skip:

- resolve the owned column as the first committed column whose joined string equals the `ownedBy` string;
- if none matches, `continue` (the M2 principle at `:165-175`);
- otherwise call the unchanged `column_identity_preserved`.

Delete `owned_by_parts` and its comment (`:335-348`). Rewrite part (b) of the function doc (`:194-198`).

**Refused remedies.**

- (a) Prefix-strip: keeps the over-refusal.
- (b) Escaping segments: a model-file shape change.
- (c) Rejecting `.`: it changes which names a user may enter, outside this step (the dotted-identifier item of "Unplanned items").
- (d) Routing through the delete cascade: refused in 909e373.
- (e) A collision-world clause: refusal there is the safe direction.
- (f) SQL-text families: excluded by ruling D1.

**Regression test first.** In the `contradictions.rs` tests, with the existing helpers:

- (1) `update_of_a_table_in_a_dotted_schema_that_drops_a_sequence_owned_column_is_rejected`: error at `ownedBy`, `MissingReferencedColumn{"a.b.orders","id"}`.
- (2) `update_of_a_dotted_table_that_drops_a_sequence_owned_column_is_rejected`.
- (3) `update_of_a_dotted_table_that_renames_itself_and_drops_the_sequence_owned_column_is_rejected`.
- (4) `update_of_a_table_is_valid_when_a_sequence_is_owned_by_a_column_of_a_dotted_namesake`.

All four red at HEAD. The existing D1 tests (`:1467-1777`) stay green.

**Driven-range check.**

- In an isolated worktree and target. Generator: schemas {`sales`, `Sales`, `my schema`, `a.b`, `public`, `sel"ect`, `x.y.z`} × tables {`orders`, `Orders`, `my table`, `t.x`, `select`, `ünï`, `a"b`, `p.q.r`} × the 55 recorded column names × families {fk, seq, both} × routes {Remove, ReAdd, Rename, RenameTable, RenameTable+Remove, Reorder, AddColumn, TypeChange}, through `EditOperationService::apply(Update)`. Each world carries a namesake whose joined name prefixes or extends the target's.
- Oracles:
  - (i) every committed case passes write then load, and an independent dangling-reference walk;
  - (ii) every refused case names a committed column that is absent from the draft, found by enumerating triples, never by splitting;
  - (iii) outside collision worlds, the refusal verdict equals "the loader rejects the model with the table replaced by the draft".
- Collision worlds are tallied separately.
- Target: 0 mismatches outside collision worlds, over at least 36,080 cases (the recorded baseline), including the 990 dotted cases and the namesake worlds.
- Pre- and post-change verdicts are identical on the non-dotted, non-namesake subset.

**Mutations to kill:** restore the split; prefix-strip; match against the draft's name; drop the `continue`; remove the sequence walk.

**Documentation.** Code docs only. No spec, reference, diagram, traceability or README change. The commit body carries the six-field record.

**Grade:** minor.

**Review must confirm:**

- Tests 1–4 were red at HEAD.
- No split of `ownedBy` remains in the guard.
- The FK half and the acceptance routes are unchanged.
- The driven range ran isolated, and no new refusal appears on the non-dotted subset.

### 13. Partition-key strip: also match the column's quoted SQL spelling

**Findings:** F06-D4 (quoted half). **Owning contracts:** model-editing tasks 13–14; `specs/model-editing/spec.md:75`; `docs/decisions.md` partitionkey-empty-residue, partition-key-delete-disclosure and partition-key-expression-entry-on-column-delete.

**Cause at source.**

- `impact.rs:693-712` keeps an entry unless it equals the raw name (`:708`).
- Import stores the verbatim `pg_get_partkeydef` elements (`crates/adapter-pg/src/introspection/tables.rs:502-504`), with PostgreSQL quoting and embedded quotes doubled. 48 of 54 recorded names need quoting.
- The raw comparison must stay, because the editor and rename write raw names (`rename.rs:398-400`, `:590-595`).

**Sizing tiers.**

1. Accept — refused: the ruling is strip.
2. Product or UX — refused: no surface ships, but F06 stays PARTIAL.
3. One line — sufficient: `entry == name || entry == quoted(name)`, where `quoted` wraps the name in `"` and doubles embedded `"`.
4. A general element parser — not scheduled.

**Remedy.** A private `names_column(entry, name)` replaces the equality at `:708`. Guard, strategy pass-through (including an empty key) and disclosure are unchanged. Expression entries are untouched: their KEEP is recorded in `docs/decisions.md` as `partition-key-expression-entry-on-column-delete`. Update the function doc (`:679-692`): it names the quoted spelling, and it lists the expression-shaped residue beside the unguarded shapes, citing that entry.

**Refused remedies.**

- (a) The shared tokenizer: fail-open, punctuation tokens, Unicode fold.
- (b) Case-insensitive comparison.
- (c) Trimming quotes without unescaping.
- (d) Normalizing entries at import: contradicts F12's faithful preservation.
- (e) Clearing the strategy or refusing: already refused in partitionkey-empty-residue.
- (f) A disclosure row: KEEP ruled in partition-key-delete-disclosure.
- (g) Parsing COLLATE/opclass decorations: unverified.
- (h) Stripping expression entries: KEEP recorded in partition-key-expression-entry-on-column-delete.

**Regression test first.** In `impact.rs` tests (`:3138-3284` pattern), with undo/redo:

- (1) `cascade_of_a_column_strips_its_quoted_partition_key_entry_and_undo_restores`;
- (2) `cascade_strips_the_doubled_quote_spelling_of_a_name_containing_a_double_quote`;
- (3) `cascade_of_the_sole_quoted_partition_key_column_leaves_the_strategy_with_an_empty_key`;
- (4) `cascade_keeps_quoted_entries_of_a_different_column_that_differs_only_in_case_or_suffix`.

Tests 1–3 are red at HEAD; test 4 is green.

**Driven-range check.**

- 55 names × {raw, always-quoted, PostgreSQL-canonical} × {sole, first, middle, last of 3}, with decoys: another column's canonical spelling, a case-variant or suffix namesake, and an expression naming another column.
- Delivered through `apply(Delete column)`.
- Oracle: canonical spellings captured once from disposable `postgres:17` (`pg_get_partkeydef`); expected key = pre-key minus the entries built from the deleted column.
- Asserts: strategy unchanged, other fields byte-identical, write then load, undo/redo; analyze equals cascade.
- Target: at least 1,320 cases with 0 mismatches. Baseline: 108 spellings.

**Mutations to kill:** remove the quoted clause; quote without doubling; `eq_ignore_ascii_case`; `trim_matches('"')`; `contains`/`starts_with`; drop the kind/schema/parent guard.

**Documentation.** Function doc only. `docs/reference/model-files.md:632` already covers both spellings. No diagram, traceability or README change. The commit body carries the six-field record.

**Grade:** minor.

**Review must confirm:**

- Red at HEAD for tests 1–3.
- The raw contract and guard are unchanged.
- No disclosure row and no expression stripping.
- Nothing in adapter-pg or the tokenizer changed.

### 14. Pin the confirmed save's layout half: save writes the layout captured at call time, and later moves or undos stay dirty

**Findings:** F01-D3. **Owning contracts:** `specs/project-save-load/plan.md`; `plans/plan-readiness-fixes-code-quality.md:37`; ADR-011.

**Cause at source.**

- `crates/app/src/project_service.rs:228-251` `capture_confirmed` copies schemas, extensions and layout (`:241`) plus the version at call time. `save_blocking` (`:537-565`) writes it and marks the captured version saved (`:561`).
- The only disk assertions check a schema name (`crates/app/tests/confirmed_workspace_integration.rs:191-192`; `crates/app/src/project_wiring.rs:380`).
- `small_working()` (`project_wiring.rs:286-305`) has no table.

**Sizing tiers.**

1. Accept — refused: a regression at `:241` would silently discard every move on save.
2. Product or UX — not applicable.
3. Two unit tests in the existing `project_service.rs` test module — sufficient. They drive a pure-Rust `ConfirmedWorkspace` through `configure_confirmed_workspace`.
4. Not needed.

**Remedy.** Test-only commit. A fixture `two_table_project()` (schema `sch_hr` with tables `t_a` and `t_b` at non-default positions, `user_owned=false`), and:

- (a) `save_writes_the_confirmed_layout_and_mode_captured_at_call_time`:
  - configure, `set_working`, commit layout L1 (moving `t_a` to (321.0, 654.0), user-owned), and commit the other layout mode;
  - capture `saved` and run `save_as_ok`;
  - assert that the disk `LayoutSnapshot` equals `saved.layout` (positions, `user_owned` flags, mode), and that the project is not dirty.
- (b) `a_move_or_undo_after_the_save_call_is_not_saved_and_stays_dirty`:
  - call `save_as`, then commit L2 before receiving the callback: the disk holds the pre-L2 snapshot and the project is dirty; undo makes it clean;
  - re-commit L2, call `save_as`, then undo before awaiting: the disk holds L2 and the project is dirty; redo makes it clean.
- (c) `seeded_save_sequences_write_the_layout_captured_at_each_call`: the seeded enumeration below, committed at 64 sequences.

**Refused remedies.**

- (1) Extending `confirmed_edit_is_saved_by_the_real_project_service`: its fixture drops positions, and a shared fixture would change.
- (2) One assertion in `confirmed_workspace_integration.rs:191`: M7 survives it.
- (3) A new Qt binary: the contract needs no event loop.
- (4) A `proptest` dev-dependency for `crates/app`: it changes `Cargo.lock` and the dependency-currency gate, and a seeded enumeration drives the same space.

**Regression test first.** Apply M7 (`project_service.rs:241` becomes `let _ = snapshot.layout;`) and run `RUST_LOG= cargo nextest run -p app --lib -E 'test(save_writes_the_confirmed_layout) | test(a_move_or_undo_after_the_save_call) | test(seeded_save_sequences)'`: all three fail. Revert: all pass. Put both runs in the commit body.

**Driven-range check.**

- A seeded in-test enumeration over a local deterministic generator (for example an xorshift64 written in the test module) with a committed seed list. No new dev-dependency.
- Space: two schemas × 3 tables. Sequences of 1–40 operations from {drag, toggle mode, rename, create table, delete table, undo, redo, save followed by 0–3 operations before awaiting}.
- Independent oracle: a test-side stack of `OracleState` with a cursor and fresh entry ids. After every save completion:
  - the disk table set equals the oracle state at the save call;
  - oracle-set positions and mode equal the disk values;
  - `is_dirty == (cursor id != id at the last completed save call)`.
- The committed test runs 64 sequences. The verifier runs the same generator over 2,000 seeds in a scratch copy (about 40,000 operations, at least 10,000 save/load round trips). Baseline: 20 seeds (about 2,040 operations) against the implementation's own capture.

**Mutations to kill:** M7; M4 (mark the latest version saved instead of the captured one); M1 (save `inner.working`).

**Documentation.** None.

**Grade:** low.

**Review must confirm:**

- (a) and (c) fail under M7 and M1, and (b) fails under M4.
- Whole `LayoutSnapshot` values are compared.
- The later changes happen before the save callback.
- No production file, `Cargo.toml` or `Cargo.lock` changed.

### 15. Notify observers when `ConfirmedWorkspace::install` replaces the workspace

**Findings:** REG-1. **Owning contracts:** `specs/undo-history/spec.md:24`, `:43`; ADR-011.

**Cause at source.**

- `confirmed_workspace.rs:68-87` `install` notifies no observer, while `clear` (`:106-118`), `push` (`:241-264`), `restore` (`:313-338`) and `reset_to_baseline` (`:273-282`) do. The doc of `clear` (`:89-105`) says `install` uses the same restore signal, which contradicts the code.
- `UndoHistoryBridge` refreshes only through the observer (`project_wiring.rs:62`; `crates/ui/src/undo_bridge.rs:216-218`, `:376-387`).
- `project_bridge.rs:269-272` returns early, and `notify_imported` (`:442-451`) never resyncs.
- `UndoRedoController.qml:82-87`, `:105-110` keep Undo/Redo enabled over an empty history.
- There are three install call sites: `project_service.rs:274-285` (import), `:433-445` (load), and `workspace_model.rs:628-634`.

**Sizing tiers.**

1. Accept — refused: a regression that violates spec `:43`.
2. Product or UX (bind enablement to `editSession.canUndo` only) — refused: `UndoHistoryBridge.canUndo` is the spec's surface (`:24`), and `main.qml:379-384` reads it.
3. A few lines in `install` — sufficient: clone the observer under the lock, release the lock, call `observer(false)`, mirroring `clear`. One site at the cause covers all three callers.
4. Not needed.

**Remedy.**

- Wrap the body of `install` so that the observer is cloned inside the lock scope and invoked after it with `restore=false`.
- Correct the `clear` doc (`:89-105`), which this change makes false: `clear` notifies with `restore=true`; `install` notifies with `restore=false`, because `set_model` and the binder rebuild the views.
- Correct the comment at `project_bridge.rs:269`, which this change makes false.

**Refused remedies.**

- (1) Deleting the early return and restoring the queued undo commit: it misses import and `set_model`.
- (2) Queueing refreshes from two call sites: symptoms, not the cause.
- (3) `restore=true`: it would re-configure retired diagram controllers into the new generation.
- (4) Binding QML to the edit session only.
- (5) Correcting the load comment at `crates/app/src/project_service.rs:427-432` in this step: that comment is not made false by this change (ui-state D10, entry E14).

**Regression test first.**

- (a) `install_notifies_the_observer_without_restore_after_releasing_the_lock`. The observer records its flag and reads `ws.can_undo()` from a spawned thread with `recv_timeout(1s)`, recording a failure on timeout. Expect exactly one record, `restore == false`, and a read that succeeded and returned false. Red at HEAD (zero records).
- (b) New `crates/app/tests/undo_availability_after_replacement_integration.rs` (one `#[test]`), shapes t07/t08 (`/home/mario/Projects/pg-schema-rv/ui-state/crates/app/tests/zz_ui_state_verify.rs:412-448`):
  - load leg: import, `save_as`, rename, load, settle; Undo and Redo are unavailable on both bridges;
  - import leg: rename, undo, import another schema; both unavailable.

  Red at HEAD.

**Driven-range check.** In the integration binary, seeded: at least 100 seeds × 60 operations (import one of 3 schema sets, `save_as`, load, close, rename, create table, undo and redo through both entry points). Oracle: test-side undo and redo depth counters. After every operation plus settle, both bridges' `canUndo`/`canRedo` match. Baseline: 96 operations.

**Mutations to kill:** remove the call; `restore=true`; invoke while holding the lock (killed by the timed read, without hanging); notify before the history is replaced.

**Documentation.** The two code comments above. No spec, plan, diagram or traceability change: `specs/undo-history/spec.md:43` already states the behavior.

**Grade:** minor.

**Review must confirm:**

- The observer is invoked after the guard drops, with `restore=false`, exactly once per install.
- All three call sites resync.
- A freshly loaded project reads clean.
- The closed-workspace, confirmed-workspace, load-generation and `project_save_load_qml` suites are green.
- No code relied on a silent install (grep `.observe(`).
- Only the comments this change makes false were edited.

### 16. Add the "loaded edits" regression for project replacement

**Findings:** F04-c. **Owning contracts:** `specs/project-save-load/spec.md` (unsaved-work protection); `plans/plan-readiness-fixes-code-quality.md:55`. **Depends on:** 15.

**Cause at source.**

- Every `project_save_load_qml.rs` test reaches dirty through `notify_imported` (`:181`, `:327`, `:416`, `:447`, `:627`), which forces dirty (`project_bridge.rs:448-449`) and bypasses the observer-driven `refresh_dirty` (`project_wiring.rs:61`; `project_bridge.rs:393-400`).
- `InMemoryProject::is_dirty` ignores the version (`crates/ui/src/project_ops.rs:353-355`).
- `ProjectController.requestClose` gates on `bridge.dirty` (`crates/ui/qml/ProjectController.qml:95-102`).

**Sizing tiers.**

1. Accept — refused: F04 stays PARTIAL on exactly this ground.
2. Product or UX — not applicable.
3. A leg in `project_save_load_qml.rs` — refused: `InMemoryProject` would make the test hand-set the state under test.
4. A new integration binary in `crates/app/tests` — required as a test artifact. No production mechanism.

**Remedy.** Test-only. New `crates/app/tests/project_replacement_loaded_edits_integration.rs`, one `#[test]`. It hosts the shipped `ProjectController.qml` as `project_save_load_qml.rs:51-150` does, over `ProjectServicePort(real ProjectService)` with `wire_confirmed_workspace`, a real `EditSessionBridge` and a `LayoutJobRunner`.

- Setup: save A and B; load A (clean); confirm a rename (dirty).
- Legs:
  - (1) `openRecent(dirB)`: a prompt; cancel keeps the edit, dirty state and undo; discard loads B, clean, with undo unavailable.
  - (2) Save then load: disk A holds the edit.
  - (3) `requestClose("open")`: a prompt, and no picker before the decision; after discard, the picker fires; simulate `onAccepted` (`main.qml:507-509`).
  - (4) Failed save on a 0555 `dirA` (skipped as root, as `crates/adapter-fs/src/save.rs:773-780` does): no load, and still dirty.

**Refused remedies.**

- (1) An `InMemoryProject` leg.
- (2) Driving `main.qml` through `bootstrap`: the canvas mounting defect (ADJ-1) makes it fragile.

**Regression test first.** Prove the bite by mutation:

- M-a: `openRecent` loads directly — leg 1 fails.
- M-b: remove the observer's `refresh_dirty` queue at `project_wiring.rs:61` — leg 1 fails. The import-based tests cannot kill this mutation.

Revert each: green. Put the runs in the commit body.

**Driven-range check.** An enumerated in-test matrix: edit kind {rename schema, create table, table drag via `commit_table_drag`} × edits 0–3 × undos 0..edits × {open, recent} × {cancel, discard, save-ok, save-fail}. About 240 cases, deduplicated.

Oracle:

- a prompt appears iff `edits − undos > 0`;
- cancel keeps the pre-request snapshot;
- discard loads B;
- save-ok writes the pre-request snapshot, then loads B;
- save-fail loads nothing and stays dirty.

Baseline: about 10 scenarios.

**Mutations to kill:** M-a; M-b; M-c (`reset_undo_and_slot(false)` in `apply_load_outcome`); M-d (`finishClose("replace")` keeps `pendingOpenPath`).

**Documentation.** None.

**Grade:** low.

**Review must confirm:**

- Dirty is reached only through a real load plus a real edit (no `notify_imported` before the edit legs).
- M-a and M-b turn it red.
- One `#[test]`; read-only legs skip under root.
- No production change.
- `--stress-count 10` is deterministic.

### 17. Keep the history entry's version when a late initial placement amends it

**Findings:** F03-D4. **Owning contracts:** `specs/project-save-load/spec.md:90`, `:93`; `specs/project-save-load/plan.md:12`, `:56`; `specs/diagram-layout/spec.md:47`, `:82`; `plans/plan-readiness-fixes-code-quality.md:37`; ADR-011. **Depends on:** 14, 15 (same file as 15).

**Cause at source.**

- In `crates/ui/src/confirmed_workspace.rs:131-157` (`initialize_layout`), the history branch re-stamps the entry it amends (`:143-145`: `state.serial += 1`, `let serial = state.serial`, `snapshot.version = version(&snapshot, Some(&current), serial)`) before `replace_current` (`:146`). The baseline branch (`:149-156`) does not. The doc at `:119-130` says placement "completes the baseline, not an undo step".
- `version()` (`:388`) reuses a per-schema layout stamp only when the layout is unchanged, so an amendment always issues a new version, and dirty is a version comparison (`crates/ui/src/project_bridge.rs:220`; `crates/app/src/project_service.rs:303-304`).
- `restore_confirmed_workspace` re-runs `load_graph` for a tab whose confirmed layout is empty (`crates/ui/src/workspace_model.rs:599-604`). The placement completion then calls `initialize_layout` (`crates/ui/src/diagram_layout_controller.rs:736-744`), which re-stamps the saved entry.
- As a result, undo back to the saved entry after a late placement reads dirty (`tmp/reverification/ui-state.json` D4: t03 dirty; control t04 clean; keeping `current.version` turns t03 green).

**Why this is the session's.** `specs/project-save-load/spec.md:90` defines dirty as a comparison of the current version with the last-saved version ("a pointer comparison"), `:93` says "Undo back to the exact last-saved version clears the dirty state", and `plan.md:12` and `:56` repeat it. No corpus sentence makes the dirty indicator truthful to disk content. The behavior is decided, the change is graded moderate, and the commit body carries the six-field record.

**Consequence stated in the record.** The change ends the self-heal of a pre-placement save that has history. Today such a save reads dirty once the late placement lands, and the next Save writes the full layout. After the change it reads clean, and the saved directory keeps lacking the late positions until another change is saved. On reopen, a schema whose saved layout is empty is placed automatically, because `restore_saved_layout` returns early on an empty snapshot (`diagram_layout_controller.rs:1263-1269`, check at `:1267`); a schema whose saved layout lacks some of its tables loads with those tables undrawn (ui-lifecycle ADJ-2), which is the stop condition below.

**Sizing tiers.**

1. Accept — refused: no decision prices it, and accepting would knowingly leave `spec.md:93` violated and need its own `docs/decisions.md` entry.
2. Product or UX (gate edits or saves on placement completion) — refused: it would change when a user may edit or save, and it does not cover the undo-triggered re-placement.
3. Delete three lines — sufficient. No consumer needs the version to change on an amendment: `restore_confirmed_workspace` compares values (`workspace_model.rs:575-607`); version consumers are dirty (`project_bridge.rs:220`, `:260`; `project_service.rs:244`, `:443`) and the undo bridge log (`undo_bridge.rs:263-311`); `initialize_layout` bumps no revision. It leaves ADJ-2 standing; as a remedy for undrawn tables it would be priced at tier 1, so ADJ-2 stays out of this step.
4. Not needed.

**Remedy.** Remove `state.serial += 1;`, `let serial = state.serial;` and the `snapshot.version = version(...)` line at `:143-145`. Keep the `changed` guard and `replace_current`. Update the doc (`:119-130`): an amendment keeps the entry's version in both branches.

**Refused remedies.**

- (1) Gating on placement.
- (2) Backfilling entries or tracking lineage.
- (3) Teaching the `DirtyState` in `crates/core` to ignore automatic stamps: it would hide user resets.
- (4) A `proptest` dev-dependency for `crates/ui`: it changes `Cargo.lock` and the dependency-currency gate, and a seeded enumeration drives the same space.
- (5) Repairing ADJ-2 in this step: it is a separate item against `specs/diagram-layout/spec.md:47`, `:82`, reached only through the stop condition below, graded there by the coordinating session, and never folded in.

**Before the red run.** Establish by a unit probe whether `commit_model` with an added table places only the new node when its schema's layout is empty (`confirmed_workspace.rs:159-196` calls `snapshot_after_model_edit`, `crates/ui/src/diagram_canvas_state.rs:957-964`, whose preserve mode places nodes absent from the snapshot). The answer decides whether a partial saved layout is reachable through add-table; record it in the commit body.

**Regression test first.**

- (a) `a_late_placement_amending_the_saved_entry_keeps_its_version`: two-schema baseline, commit a mode change, undo, then `initialize_layout` placing `table2`. Assert: the version equals the saved version; the position is present; `!can_undo()` and `can_redo()`. Red at HEAD.
- (b) `a_late_placement_on_the_current_entry_keeps_its_version`: red at HEAD.
- (c) New `crates/app/tests/late_placement_undo_to_saved_integration.rs` (one `#[test]`, one `QGuiApplication`), using the recorded t03 shape (`/home/mario/Projects/pg-schema-rv/ui-state/crates/app/tests/zz_ui_state_verify.rs:266-284`) with the real `ProjectService`, `LayoutJobRunner` and `wire_confirmed_workspace`:
  - import four tables, `save_as` immediately, rename `hr` to `staff`, settle: dirty;
  - undo, settle: clean (red at HEAD); the layout has 4 nodes;
  - empty-layout reopen leg: load the saved directory into a freshly wired workspace and settle; assert that every table of the loaded model appears in its tab's diagram table model rows;
  - partial-layout reopen leg: save a partial saved layout, undo to the saved entry, then reopen and settle; assert that every table appears in its tab's rows. The leg uses the add-table shape (save after an add-table commit and before that schema's late placement), or, when the probe shows add-table cannot produce a partial layout, the shortest sequence the driven enumeration below found that saves one. The leg is omitted only when the probe shows add-table cannot produce a partial saved layout and the driven enumeration saved none;
  - control leg t04 (`:286-306`).

  Record each reopen leg's measured outcome in the commit body. A table missing from the rows in any reopen leg is a stop condition: stop without committing and report the measured state, together with ADJ-2, to the coordinating session, which grades the repair by what it changes. The repair is the session's at `moderate` or below; above `moderate`, it is the operator's.

**Driven-range check.**

- A seeded in-test enumeration in the `confirmed_workspace` test module (`crates/ui`), over a local deterministic generator with a committed seed list and no new dev-dependency. The committed test runs 256 sequences; the verifier runs 20,000 seeds in a scratch copy (sequences of up to 60 operations, about 600,000 operations).
- Operations: `commit_model` rename; `commit_model` add-table (the new table in `changed`); `commit_layout`; mode toggle; undo; redo; `initialize_layout` of unplaced nodes; save (`mark_saved`, capturing the layout written to disk).
- Independent oracle: an entry-id stack with a cursor. Invariants:
  - `is_dirty == (cursor id != saved id)`;
  - `can_undo`/`can_redo` match;
  - a position set by `commit_layout` is never overwritten by `initialize_layout`;
  - every node placed while current and unplaced has a position;
  - entries amended only in layout keep their per-schema revisions.
- Disk oracle: after every save, classify each schema's saved layout as empty (no positions), partial (some but not all of its tables) or full. After every save, undo and redo, count the states that read clean while the layout captured at the last save differs from the current layout, and tally them by the saved classification of each differing schema. The reopen outcome follows the load rule read at `diagram_layout_controller.rs:1263-1269`: empty is placed automatically; partial leaves tables undrawn; full is drawn. Report the three counts, and separately the number of saves that wrote a partial classification for any schema, clean or dirty afterwards; that number, with the probe, decides whether leg (c)'s partial-layout reopen leg runs. Target: 0 clean states whose saved classification is partial; any such state is a stop condition as in leg (c).
- Stay below the history cap of 100, or model eviction.
- Baseline: 20 seeds against the implementation's own stamps, which cannot see a re-stamp.

**Mutations to kill:** reinstate the re-stamp; re-stamp the baseline branch too; overwrite existing positions; push instead of `replace_current`.

**Documentation.** Code doc only. No spec, ADR, diagram or traceability change: `specs/project-save-load/spec.md:93` already states the behavior.

**Grade:** moderate. Executed by the session; the commit body carries the six-field record, including the ended self-heal.

**Review must confirm:**

- Only the three lines were removed, and the doc was updated.
- (a)–(c) are red at HEAD and green after, and every reopen leg's outcome is recorded.
- The probe's answer and the count of partial saves are recorded; the partial-layout reopen leg ran, or its omission is justified by both the probe and a zero count of partial saves in the driven enumeration.
- The disk-oracle counts are recorded, with 0 clean states of the partial class.
- The existing late-layout tests pass.
- No consumer relies on a version change after an amendment (grep `.version` over `crates/ui/src` and `crates/app/src`).
- The integration binary holds one `#[test]`.
- No `Cargo.toml` or `Cargo.lock` changed.
- The full ui+app nextest passes, excluding the three container-test-hang binaries.

### 18. Record every unscheduled finding in `docs/decisions.md`

**Findings:** every entry E1–E20 of "Reported, not scheduled". **Authority:** `AGENTS.md` "Operator decisions", paragraph "Every decision is written down": a decision that changes nothing — a KEEP, a deferral, a finding left unscheduled — is recorded as an entry in `docs/decisions.md` carrying the six fields. That rule, which binds this repository, is why the appendix items receive this recording step although they receive no repair step. Documentation-only. **Depends on:** 17; it is the first `docs/decisions.md` append of this plan.

**Sizing tiers.**

1. Accept — refused: the recording is mandatory.
2. Product or UX — not applicable.
3. Entries in the existing file — sufficient.
4. Not applicable.

**Remedy.** Append one six-field entry to `docs/decisions.md` per appendix entry E1–E20, in that order, after the existing entries, using the heading given in the appendix. Every entry is a session deferral: a finding left unscheduled is a decision that changes nothing, and the gate routes it by the grade of what the recommendation changes.

- **Session deferral.** The session decides it. The recommendation field is KEEP or deferral, with its reason. The grade is that of what the recommendation changes, which for a deferral is nothing: Low, or the grade the appendix entry states.
- **Scheduling is a separate decision.** The entry decides only the deferral and schedules nothing. Where the appendix entry states a grade above `moderate` for scheduling the repair (E4 and E9), the entry records that grade and its basis beside the recommendation, and that scheduling is the operator's by weight. Where the appendix entry states that its repair is not graded here (E2, E7, E8 and E20), the entry records that a proposal to schedule it gets its own graded decision.

The mapping is one-to-one and is complete:

| Entry | Kind | Appendix items |
|---|---|---|
| E1 | Session deferral | F05-D6, F06 D-5, F06 D-6, F06 D-7; editing-sequence D2, D3 and missed items |
| E2 | Session deferral; repair not graded here | Malformed-SQL rename lockout |
| E3 | Session deferral | F05-D7, F05-D9 |
| E4 | Session deferral; scheduling graded major, the operator's by weight | F06 D-8, F06 MISSED-3, F06 MISSED-2 |
| E5 | Session deferral | F06 D-10; editing-sequence D6(b) |
| E6 | Session deferral | Partition-key residue of step 13 |
| E7 | Session deferral; repair not graded here | Default trigger draft function |
| E8 | Session deferral; repair not graded here | Raw entity id in the rename message; English detail in load-time semantic errors |
| E9 | Session deferral; scheduling graded above `moderate`, the operator's by weight | project D5 |
| E10 | Session deferral | Projects saved with a procedure-shadowed trigger function; projects saved after deleting a schema that hosts an extension or after creating a schema over an external reference; `merge_schemas` |
| E11 | Session deferral (F03) | Load-window race |
| E12 | Session deferral | ui-state D7 |
| E13 | Session deferral | ui-lifecycle F11-gap; ui-lifecycle missed item 2 |
| E14 | Session deferral | DOC-a (ui-state D10) |
| E15 | Session deferral | fs D1, D2, D3, D5, D7, fs missed item 2 |
| E16 | Session deferral | connection (F13) minors, including connection D3 |
| E17 | Session deferral | editing-sequence D4, D8 |
| E18 | Session deferral | Documentation drift (b), (c), (d) |
| E19 | Session deferral | audit defect 7 |
| E20 | Session deferral; repair not graded here | The items of "Unplanned items" that the section leaves to the session's deferral |

Items that receive no entry, with the reason:

- project D6, ui-state D6, ui-state D9, ui-lifecycle F04-a: the validators ruled them over-flagged, so there is no finding to decide.
- F05-D15: step 11 corrects the comment.
- F06 MISSED-1 and the F06-D4 expression half: already recorded as `partition-column-delete-cascade` and `partition-key-expression-entry-on-column-delete`.
- The items of "Unplanned items" that the section keeps with the operator (security surface, or graded above `moderate`), and the items it points to an existing entry: they are recorded when the operator rules them, or already.

E11 is the explicit F03 deferral: it cites the ui-state validator's recommendation that the load-window race may be reported without scheduling or recorded as a deferral, and it names F03 in its decision field, so that F03's closure does not rest on an unstated assumption.

**Refused remedies.** Folding any repair into this commit; scheduling the repair of any appendix entry, which is a separate decision graded when it is proposed (E4 and E9 state a grade above `moderate`, hence the operator's by weight).

**Regression test first.** Not applicable. The check is the mapping table above, reproduced in the commit body. The commit body also carries the six-field record of each entry E1–E20 (`AGENTS.md` "Operator decisions": the documentation commit that lands an entry carries the record too), not only its heading.

**Driven-range check.** `scripts/check-docs.sh --full` is clean.

**Mutations to kill.** None.

**Documentation.** `docs/decisions.md` only.

**Grade:** low.

**Review must confirm:**

- Every appendix item maps to exactly one entry, and every unmapped item is one of those named above with its reason.
- Every entry has the six fields.
- Every entry decides only its deferral, at the grade of what the recommendation changes, and schedules no repair: E4 and E9 each state their grade above `moderate` for scheduling and that it is the operator's by weight; E2, E7, E8 and E20 each state that their repair is not graded here.
- The entries were appended after the existing ones, and nothing else in the file changed.

### 19. Apply the OD-2 decision on deleting a schema that hosts an extension

**Decision:** OD-2, the session's (graded Moderate), executing the recommendation: option (ii). **Findings:** F08-D3 (schema-delete route). **Depends on:** 13 (same `impact.rs`), 18. Step 20 follows it in numbered order, and the re-create behavior of (ii) follows the ruled half 1 (C). **Stop condition:** if the measured reach exceeds `moderate` (a production file beyond `commit.rs`, a spec exception, or a model-file change), stop without committing and return the decision to the operator.

**Cause at source.** `impact.rs:187-225` (the cascade walks `&mut Vec<SchemaModel>` only; the doc at `:199-203`); `commit.rs:479-502`.

**Sizing tiers.**

1. Accept — refused: the saved project is unloadable (6 of 976 deletes), and `specs/model-editing/spec.md:48` requires a valid, saveable model at every point.
2. Product or UX: refusing the delete (option iii) needs a spec exception under `:77` with its diagram and traceability sync, one branch and one `CommitError` variant in `apply_delete` (about 10–20 production lines), and a message; it needs no commit-time gate. It is a genuine tier-2 option, priced in OD-2.
3. Detach (option ii): one branch in `apply_delete` (1 production file, `commit.rs`), but the model keeps an extension installed in a schema it drops. What re-creating the schema does afterwards depends on half 1, which is ruled (C): the re-create reclassifies the extension. (Under (A) without the atomic edit it would be refused at commit, the (A) deadlock with three-edit exits; under (A) with the atomic edit it would reclassify the extension; under (B) the reader would tolerate it.)
4. Cascade (option i): an extension of the existing walk, cascade and delete commit, reusing the snapshot, the dialog and the row label; 4 production files.

**Remedy.** Execute exactly the decided option, (ii). Options (i) and (iii) stay specified below for the case the decision is changed, and each is graded again before it runs.

- **CHANGE (i):** as the OD-2 block specifies it:
  - `crates/core/src/editing/impact.rs`: new `analyze_with_extensions` and `cascade_with_extensions`; the existing two-argument `analyze` and `cascade` become thin wrappers with unchanged signatures (they pass an empty extension slice); a `hosted_extensions` helper; the extensions threaded through `Walk` and `transitive_impact`; the retain in `cascade_with_extensions`, because `apply_removals` filters schemas only; a tenth `DependencyKind` variant, for example `HostedExtension`. Schema targets only: not `target_exists`, not `one_hop`.
  - `crates/core/src/editing.rs:53`: re-export the new names.
  - `crates/core/src/editing/commit.rs` `apply_delete`: call `cascade_with_extensions` and report the removed extensions in the returned `changed`.
  - `crates/ui/src/edit_session_state.rs:3989`: call `analyze_with_extensions` with `self.service.extensions()`.
  - `crates/core/src/editing/proptest_validity.rs`: an extension-create step hosted in a generated schema, and the extensions threaded through `entity_exists` (`:470`), so the oracle's `EntityKind::Extension => false` (`:566`) is replaced by a real lookup.
  - `docs/c4/model-editing-c4.puml`: the tenth variant in the `DependencyKind` enum (`:64-74`).
- **CHANGE (ii):** in `apply_delete` (`commit.rs`, the only production file), rebuild each hosted extension with its `installSchema` flipped to `external:true` and report it in `changed`. Step 20 carries the re-create regression whose expected outcome depends on half 1 (commit and reload under (B) and (C), reclassification under (A) with the atomic edit, a refusal under (A) without it).
- **(iii), refusal, standalone:** in `apply_delete`, before the cascade, for a schema target that hosts an extension (`!install_schema().external()` and the install schema's qualified name equal to the target's name), return a new `CommitError` variant, for example `SchemaHostsExtension { schema, extension }`, with model and history untouched. The existing generic mapping renders it (`confirm_delete` sets `commit_error_message_key` for any non-`Invalid` error, `edit_session_state.rs:4049-4062`; `error_mapping.rs:226-227` maps it to `error-edit-apply-failed`), so the variant needs no catalog key unless the decision asks for a specific message. About 10–20 production lines in `commit.rs` and a test. This step amends `specs/model-editing/spec.md` with the new exception in the list under `:77`, worded as the changed OD-2 decision records it, regenerates the model-editing C4 and Mermaid, and checks `docs/traceability.md`. It needs neither step 21 nor step 22.

**Refused remedies.** Any option other than the decided one; under (i), routing the extension through `target_exists` or `one_hop`, and adding a variant other than the tenth `DependencyKind`.

**Regression test first.**

- (i): `delete_of_a_schema_hosting_an_extension_lists_and_removes_the_extension`: analyze lists citext; confirm commits; write then load is Ok; undo restores citext exactly. Red on the parent. Also `an_externally_flagged_extension_survives_the_delete_of_a_same_named_schema`, green on the parent. The wrappers keep the existing impact tests unmodified.
- (ii): `delete_of_a_schema_hosting_an_extension_detaches_it_to_external`: write then load is Ok; undo restores `external:false`. Red on the parent.
- (iii): `delete_of_a_schema_hosting_an_extension_is_refused`: `apply` returns the new `CommitError` variant, and schemas, extensions and history are unchanged; a delete of a schema that hosts only an `external:true` extension with the same name commits. The UI test: `confirm_delete` returns Rejected with `apply_error_key == Some("error-edit-apply-failed")`. Red on the parent.

**Driven-range check (CHANGE i or ii).** Re-run E4 over the 7 fixture models (976 or more deletes): all committed, 0 loader refusals. Every hosted extension appears in `analyze_with_extensions()` (i) or is flipped (ii). Undo restores byte-identically after a write. Oracle: hosted extensions computed from the manifest JSON. Analyze equals cascade. The E4 harness loads each project through `load_project`; it lives in gitignored `tmp/` and is re-run by this step. **(iii):** the same 976 deletes: each delete of a schema that hosts an extension is refused and every other delete commits, 0 loader refusals.

**Mutations to kill (CHANGE i):**

- the cascade removes the extension but analyze does not list it;
- analyze lists it but the cascade keeps it;
- externally flagged extensions are also removed.

**Documentation.** CHANGE (i): `specs/model-editing/plan.md:49` test-strategy row "impact analyzer + cascade"; `docs/c4/model-editing-c4.md` prose; `docs/c4/model-editing-c4.puml` (the tenth variant); `docs/mermaid/model-editing-diagrams.md` (the dependents note at `:120`); `scripts/check-docs.sh --full`. No traceability move. CHANGE (ii): the same, without the C4 enum edit. (iii): the spec exception, C4, Mermaid, traceability, and `scripts/check-docs.sh --full`.

**Grade:** moderate (the session's, executed at the threshold; see OD-2). The commit body carries the six-field record.

**Review must confirm:**

- Only the decided option was implemented, and the OD-2 record is quoted.
- Externally flagged extensions are untouched.
- The dialog discloses every removed extension (i).
- Undo is exact.
- The analyze-equals-cascade invariant holds over the driven range.
- Under (i), the two-argument functions are wrappers and the tenth variant is the only `DependencyKind` change.

### 20. Apply the joint ruling's external-flag half

**Ruling:** the joint OD-1/OD-7 ruling, half 1, ruled (C); the step is unblocked. **Findings:** F08-D1; editing-rename D11. **Depends on:** 3 (same `orchestrator.rs`, under (C) and (A) with the atomic edit), 4, 5, 8, 19 (same `commit.rs`). Step 21 depends on this step and step 22 depends on step 21, so this step lands the generic field-less clause of the banner itself, under (C) and (A) with the atomic edit (the UI remedy below), and step 22 extends it with kind-specific keys.

**Cause at source.** `semantic.rs:401-411` (variant at `:278-288`); the editor treats the flag as user input (`contradictions.rs:15-20`, `:531-533`) and no create, rename or column edit reclassifies it; seven sites in four files read the stored flag and trust it (`layout/graph.rs:350`; `impact/columns.rs:49`; `rename.rs:492`, `:605`; `rename/checks.rs:138`, `:280`, `:302`). `impact.rs:903` and `:1514` do not: they read impact's own recomputed graph.

**Sizing tiers.**

1. Accept — the routes commit unloadable states (`project.json` D1). Refused, except where the ruling is (A) without the atomic edit, which records the deadlock as a KEEP.
2. Product or UX — disabling the external checkbox closes only the ticking route; the create, rename and column routes remain. Refused as a whole remedy.
3. One line — (B)'s early return alone leaves the stale flag that seven consumer sites trust and moves the failure from a loud load refusal to silent diagram, rename and delete defects: an accept with a number on it. (B) as ruled therefore includes the consumer changes, about 10 production lines in all.
4. New mechanism — (C)'s reclassification pass, or (A)'s atomic create-and-reclassify edit, reached only as ruled.

**Remedy.** Execute exactly the ruling.

- **(C) re-derive on every Create and Update**, as the joint block's recommendation specifies it:
  - `crates/core/src/model/reference_rewrite.rs` (new, declared in `crates/core/src/model.rs`): a `ReferenceSite` enum (install schema, owned-by column, partition parent, FK table, trigger function, constraint table, view dependency, materialized-view dependency) and one per-entity rebuild over a resolver closure that receives the site, the top-level entity id being rebuilt, the owning entity's id and the reference, moved out of the orchestrator's `corrected_*` functions (`orchestrator.rs:382-837`). The rebuild is applied only to an entity with at least one flipped reference; every other entity is left as is.
  - `crates/core/src/reverse_engineering/orchestrator.rs`: the `corrected_*` functions become calls to the shared rebuild with the importer's existing graph resolution. Behavior-preserving: the orchestrator tests and step 5's round trip pass unmodified, and the written files are byte-identical. The orchestrator module doc (`orchestrator.rs:58`) and the comments that name the moved functions are updated, comment-only, in these 7 further files: `crates/adapter-pg/src/introspection/tables.rs:27`; `crates/adapter-pg/src/introspection/constraints_and_indexes.rs:17-18` and `:1387`; `crates/adapter-pg/src/introspection/triggers.rs:11`; `crates/core/src/reverse_engineering/merge.rs:163` and `:803`; `crates/core/src/layout/graph.rs:295`; `crates/adapter-pg/tests/import_orchestrator_integration.rs:419`; `crates/adapter-pg/tests/constraints_and_indexes_integration.rs:39`. A final `grep -rn 'corrected_' crates` finds no comment naming a function that the step moved away.
  - `crates/core/src/project/semantic.rs`: the per-site lookup extracted from `validate_references` into one `pub(crate)` function keyed by `ReferenceSite`, re-exported `pub(crate)` from `crates/core/src/project.rs` (this re-export is the commit path's first dependency on `project::semantic`); `validate_references` calls it at every site, with its error output unchanged.
  - `crates/core/src/editing/commit.rs`: after `apply_to_candidate`, for every Create and Update, rebuild the candidate through the shared rebuild with the one-way flip: an `external:true` reference whose target resolves under the reader's lookup becomes `external:false`, unless the operation's own draft carries it (the drafted entity's own references, and for a table or partition draft that table's constraints and triggers). The exception is applied through a match from each `EntityDraft` variant to the entity ids it owns (17 arms, next to `entity_ref_for_draft`, `:547-679`), and the resolver receives the top-level drafted entity id. Report the rebuilt referring entities, and the owning table of each flipped FK, in `CommitOutcome.changed`; undo is exact through the snapshot.
  - FK column check: when a flipped FK's referenced columns are not all on the resolved table, refuse with `CommitError::Invalid` carrying `MissingReferencedColumn`, with the model and history unchanged. The diagnostic carries the referenced qualified name and the column only (`validation.rs:89-92`) and cannot name the referring constraint; `crates/core/src/editing/validation.rs` adds a `pub(super)` constructor for it (`Diagnostic::at` and `Diagnostic::error` are private, `:108-118`) and the step decides the field anchor. The referring FK lies outside the drafted entity on a table Create, so the diagnostic carries no field there.
  - `crates/ui/src/edit_session_state.rs`, `unrendered_invalid_key` (`:7288-7307`): the generic clause. For any operation, the first Error diagnostic with no field raises `error-edit-invalid-elsewhere`, so the FK column refusal is not silent on a table Create. Step 22 extends this clause with kind-specific keys. A field anchor is unavailable for a referrer outside the drafted entity, so the same clause renders the refusal when half 2 is ruled (b) or (c) and step 22 does not run.
  - The `contradictions.rs:15-20` module doc names the reclassification.
  - Performance: an identity-resolver test proves that every entity with no flipped reference is rebuilt losslessly (`==` to the input) and that an identity resolver leaves a whole model unchanged. The index build and the entity walk cost O(model) per Create and Update. Measure p95 of `apply` on the large-fixture model (about 200 tables), release build, over at least 100 Creates and Updates, against the same model without the pass. Stop condition: if the pass adds more than 5 ms at p95 (the threshold of step 21, sourced from `specs/undo-history/plan.md:12`), stop and report to the coordinating session without committing.
- **(B) tolerate:**
  - `validate_reference`: `if reference.external() { return Ok(()); }`, collapsing the FK external arm (`:434-442`); drop the `ExternalReferenceTargetsProject` variant. The external branch is never deleted, because a deletion sends every absent external reference to `MissingInternalReference` (`:413-422`).
  - The seven stored-flag consumer sites resolve the target instead of trusting the flag: an external reference whose target is present is treated as internal by `graph.rs:350`, `impact/columns.rs:49`, `rename.rs:492`, `:605`, and `rename/checks.rs:138`, `:280`, `:302`. `impact.rs` is not touched: its reads at `:903` and `:1514` come from its own recomputed graph. `contradictions.rs:231` and `:253` are not touched either: they mirror the reader, which never checks an external reference's columns, and stay correct under (B).
  - `external_reference_accepted` becomes `true` in the `semantic.rs` test module (`crates/core/src/project/semantic.rs:1474`, step 4) and in `crates/adapter-pg/tests/project_fixture_round_trip_integration.rs` (`:406`, step 5).
  - Amend `docs/reference/model-files.md:201`, `:1339` (the writer derives the flag at import; a reader accepts an `external:true` reference whose name also resolves; `external:false` must still resolve) and the `cross_reference.rs:45-52` module doc.
- **(A) with the atomic create-and-reclassify edit:** the create and rename drafts carry the reclassification that (C) computes, disclosed before confirm and applied in the same commit. The ruling names the disclosure surface; the coordinating session writes this remedy against the quoted ruling before execution, and the executor does not improvise.
- **(A) without the atomic edit:** no code change. A six-field `docs/decisions.md` entry, appended alone, records the KEEP of the reader rule, the deadlock, its two exits per route (delete the referring entity, create the target and recreate the reference as internal; or retarget the referring entity's free-text reference field to a present target, create the target and retarget back), and how the exits reach the user: on the deadlock routes the refusal carries no field, and step 22's static banner key for a field-less `ExternalReferenceResolves` refusal states the cause and both exits without asserting a single one.

**Refused remedies.** Any option other than the ruled one; deleting the external branch of `validate_reference`.

**Regression test first.** In `commit.rs` tests, each writes and reloads the result:

- E1: create schema `public` over citext `external:true`;
- E2: create `hr` and `hr.employees` over an external FK, with the referenced columns present; and, under (C), without one of them, expecting the refusal naming it;
- D11: rename `crm` to `legacy` over an external FK to `legacy.customers`;
- E3 (column route): a sequence whose `ownedBy` is `sales.t.c` with `external:true` while table `sales.t` lacks `c`; add column `c` through a Column Create, and in a second world through a Table Update;
- route (a): tick `external` on a present target.

Under (C) and (B), E1, E2, D11 and E3 commit and reload, and are red on the parent. Route (a) reloads under (B); under (C) the flag the draft itself carries is not flipped, so it stays refused by the reader and is closed by step 21. Under (C), a control: a Create of a view whose name equals an FK's `external:true` target leaves the FK external, and the result reloads. The same test records the disagreement with `impact.rs`: the reader resolves the FK as external, and impact's graph, on its own wider relation namespace (`impact.rs:933-1093`), resolves it as internal. Further (C) tests: the identity-resolver equality test (an identity resolver rebuilds every entity of a fixture model equal to its input, and only entities with a flipped reference are rebuilt); a flipped FK's owning table is in `changed` and its id is in `changed_diagram_node_ids`; a table Create over an external FK lacking a referenced column returns Rejected with `apply_error_key == Some("error-edit-invalid-elsewhere")`; and, for the draft exception, a table Create whose own constraint ticks `external` on a present target is refused by the reader, not flipped, with a nested constraint id that differs from the top-level drafted table id. If OD-2 is decided (ii), one further test: deleting `public` over a hosted citext (detached to `external:true`) and then re-creating `public` commits and reloads under (C) and (B) (under (C), citext is internal again after the re-create). Under (A) without the atomic edit, step 21's gate refuses that re-create and step 22's test covers the refusal, so this step carries no re-create test there; under (A) with the atomic edit, the ruling's remedy text names it. Under (B), add one test per consumer site: the diagram draws the edge, a delete of the target lists the FK, a column delete lists the incoming FK, a rename follows the reference, and a rename refusal check (`rename/checks.rs:138`, `:280`, `:302`) sees the present target.

**Driven-range check.**

- Every Create and Update whose result makes an existing external reference's target resolve in the 7 fixture models: a create or rename of a schema, table, partition, view, matview, sequence or function onto the referenced name, and a column add or rename onto an external `ownedBy` target. Oracle: the independent `serde_json` walk of step 5 (`walk_project` in `crates/adapter-pg/tests/project_fixture_round_trip_integration.rs`, which reads the written files and not core's reader), under the ruled rule. Target: 0 load failures, and every `external:true` reference absent from the project under (C).
- Under (C), the importer's output is unchanged: step 5's round trip re-runs and every written file is byte-identical to the output before the refactor.
- Re-run step 4's mutation table (under (B), X-01 mutates the early return; under (C), the R- and N- mutants mutate the extracted lookup), the step 5 round-trip test with `walk_project` and `external_reference_accepted` under the ruled rule, and step 8's 32-subset check.
- Under (B), also re-run the step 9, step 10 and step 11 driven matrices (`rename.rs`, `rename/checks.rs`).
- Under (C), report the added p95 of `apply` on the large-fixture model against the 5 ms stop condition above.

**Mutations to kill.**

- (C): flip without the column check; flip only FKs; flip a reference whose target is still absent; omit the flipped referrers from `changed`; omit a flipped FK's owning table from `changed` (killed by the `changed_diagram_node_ids` test); run the pass on Creates only (killed by D11 and E3); flip a reference the draft itself carries (killed by route (a)); except only the leaf owner id and not the top-level drafted id (killed by the nested-constraint test); rebuild an entity with no flipped reference lossily (killed by the identity-resolver equality test); resolve through the importer's namespace instead of the reader's lookup (killed by the view control); drop the generic clause in `unrendered_invalid_key` (killed by the table-Create banner test).
- (B): re-add the refusal (killed by E1); remove the early return (killed by step 4's external-absent cases); revert any one consumer site (killed by its consumer test).

**Documentation.**

- (C): `specs/model-editing/spec.md` (one behavior line: a create or rename that makes the target of an external reference resolve reclassifies that reference as internal in the same commit; without it `plan.md`-only edits leave no spec sentence authorizing the cross-entity flip); `specs/model-editing/plan.md` (the commit reclassifies external references whose target enters the model); `docs/c4/model-editing-c4.md` and `docs/c4/model-editing-c4.puml` (the relation from the edit operation service to the project reader's lookup, with the aliases of `docs/c4/platform/naming-registry.md` verbatim); `docs/mermaid/model-editing-diagrams.md`; grep the reverse-engineering C4 and Mermaid for the fold-back functions and update them only if they name them; `scripts/check-docs.sh --full`.
- (B): `docs/reference/model-files.md:201`, `:1339`, the `cross_reference.rs:45-52` module doc, `scripts/check-docs.sh --full`; grep the project-save-load C4 and Mermaid for the rule and regenerate them if it is stated there.
- (A) without the atomic edit: the `docs/decisions.md` entry and check-docs.
- No traceability change.

**Grade:** major (the operator's by weight, ruled; see OD-1 and OD-7).

**Review must confirm:**

- The implemented option matches the quoted ruling.
- Under (C), the reclassification resolves only through the reader's extracted lookup, the entity rebuild exists once and is shared with the importer, the importer's written files are byte-identical, the draft exception receives the top-level drafted id, the added p95 is reported against the 5 ms stop condition, and the stale comments in the 7 comment-only files (`adapter-pg` sources and tests, `merge.rs`, `layout/graph.rs`) and the orchestrator module doc are updated.
- Under (B), the external rule changed only in the two `external_reference_accepted` bodies and the reader, and all seven stored-flag consumer sites resolve the target.
- The importer still writes derived flags, and step 5 stays green.
- The reference text and the reader agree.

### 21. Commit-time reader gate, core: refuse a commit the project reader would refuse

**Ruling:** the joint OD-1/OD-7 ruling, half 2, ruled (a); the step is unblocked and runs on (a). **Findings:** F08-D3 (free-text references; the schema-delete route is closed by step 19 under every OD-2 option); F08-D1 (the ticking route under (A) or (C)); F08-D2 (residual guard). **Owning contracts:** `specs/model-editing/spec.md:42`, `:48`, `:69`; `specs/model-editing/plan.md:10`, `:12`; `docs/c4/model-editing-c3.puml:43`; ADR-003; ADR-011; ADR-012. **Depends on:** 2, 3, 6 (`visit_entity_ids`), 7, 8, 9, 10, 11, 12, 13, 19, 20.

**Cause at source.**

- `EditOperationService::apply` composes identifier, uniqueness and contradiction reports (`crates/core/src/editing/commit.rs:190-197`).
- The contradiction checks resolve FK targets only (`contradictions.rs:378-465`, `:526-548`), treat `external:true` as unchecked (`:15-20`, `:531-533`), and return an empty report for Delete (`:74`).
- Free-text reference fields accept any text (the default trigger function `{schema}.fn`, `edit_session_state.rs:6476`).
- The reader's pass-2 rules live in `validate_assembled_project` (`semantic.rs:724-731`), which returns the first failure; `ProjectSemanticError` has 14 variants, of which pass 2 returns 5.

**Sizing tiers.**

1. Accept — refused by the ruling.
2. Product or UX — refused: free-text reference fields, external checkboxes and deletes are core features, and pickers leave the create, rename and delete routes open.
3. One line in something that exists — each candidate fails:
   - the save gate protects only the disk, not spec `:48`'s rule that every committed state is valid;
   - the producer fixes of steps 6–8 cannot cover typed free-text reference fields;
   - widening the existing contradiction checks per field duplicates the reader's rules in a second place, which plan step 8 of `plans/plan-readiness-fixes-code-quality.md` forbids.
4. A new mechanism — required: a call from the editing context into the reader's pass-2 validation, a refusal branch in `apply`, a diagnostic mapping with new diagnostic kinds, and a pointer-to-field anchoring. It reuses the reader's pass-2 rules, so its refusals are a subset of the loader's.

**Remedy.**

- `pub(crate) fn validate_model(schemas, extensions)` in `semantic.rs`, wrapping `validate_assembled_project` with `schemas/{name}.json` labels (no `UnsafeSchemaNameError`), with a `pub(crate) use` in `crates/core/src/project.rs`.
- In `apply`, after `apply_to_candidate` (and after step 20's reclassification when it ran) and before the snapshot push, for every operation kind the ruling gates: if the candidate fails, check the current state lazily; if the current state passes, return `CommitError::Invalid(report)` with state and history untouched. If the current state also fails, commit as before.
- Diagnostic mapping with no wildcard arm. Narrow the return type of `validate_assembled_project` to a sub-enum of the variants pass 2 can return, with a `From` into `ProjectSemanticError`, so the match is exhaustive at compile time and the 9 unreachable variants cannot hide behind a wildcard:
  - `MissingForeignKeyTargetTable` → `MissingReferencedTable`;
  - `MissingForeignKeyTargetColumn` → `MissingReferencedColumn`;
  - `MissingInternalReference` → new `DiagnosticKind::MissingReference { qualified_name, target_kind }`;
  - `DuplicateEntityId` → new `DiagnosticKind::DuplicateEntityId { id }`;
  - `ExternalReferenceTargetsProject`, only while the variant exists (half 1 (A) or (C)) → new `DiagnosticKind::ExternalReferenceResolves { qualified_name, target_kind }`. Under (B) the variant does not exist and no kind is added.
- `crates/core/src/editing/validation.rs` has only the private `fn error(field: &str, ...)` (`:108`) and `fn at` (`:116`): reuse the `pub(super)` constructor that step 20 added under (C), or add one, for diagnostics that cannot be anchored, next to the new `DiagnosticKind` variants.
- Anchoring: when the pointer lies inside the drafted entity (located by id through `visit_entity_ids`, `crates/core/src/project/semantic.rs:480`, re-exported by `crates/core/src/project.rs:183`, which reports each entity's id with its file label and the JSON pointer of its `id` field), convert the pointer suffix `/a/0/b` to the field path `a[0].b`. That covers `function`, `constraintTable`, `installSchema`, `ownedBy`, `partitionOf`, `dependencies[k]`, `referencedTable` and `referencedColumns[k]`, which the editors already render: `TriggerEditor.qml:242-258`, `:500-517`; `ExtensionEditor.qml:119-135`; `ConstraintEditor.qml:282-306`, `:333`; `SequenceEditor.qml:201`; `PartitionEditor.qml:158`; `ViewEditor.qml:177`; `MaterializedViewEditor.qml:195`. A pointer ending in `/id` is never anchored, because no editor renders an id field, so a `DuplicateEntityId` refusal always carries no field. Otherwise the diagnostic carries no field.
- The new kinds need arms in the exhaustive UI matches: `diagnostic_kind_message_key` (`crates/ui/src/i18n/error_mapping.rs:206`), `diagnostic_kind_samples` (`:307`, from `[DiagnosticKind; 10]` to 13, or 12 under (B), with its key-count comment) and `args_for_kind` (`crates/ui/src/edit_session_state.rs:7488-7523`), plus one key per new kind in `crates/ui/resources/i18n/en.ftl` and `pt-BR.ftl`. These keys render anchored diagnostics at their field; a refusal that carries no field is rendered by step 22.

**Refused remedies.**

- Per-field validators in `contradictions.rs`: plan step 8 of `plans/plan-readiness-fixes-code-quality.md` forbids conflicting duplicate rules.
- Relaxing the loader for dangling internal references: spec `:77`.
- Refusing when the current model is already invalid: that locks every edit on such a model.
- A wildcard arm in the mapping.
- A location argument (file and JSON pointer) on the refusal, with a new `applyErrorArgs` bridge property and a rewrite of every QML `applyErrorLabel`: step 22's static per-kind banner keys cover unanchored refusals through the existing binding without them.
- A Delete-specific branch: the call is uniform over every gated operation kind.

**Regression test first.** Core (`commit.rs` tests). Each asserts `CommitError::Invalid`, unchanged schemas, extensions and history, and the exact diagnostic field and kind:

- (a) a trigger with internal function `sales.fn` absent: anchored at `function`, `MissingReference{"sales.fn","function"}`;
- (b) an extension with internal `installSchema` `public` absent: anchored at `installSchema`;
- (c) a table create reusing an id: no field, `DuplicateEntityId`;
- (d) with the current model already invalid (a constructed dangling `ownedBy`), an unrelated rename commits;
- (e) under half 1 (A) or (C): ticking `external` on citext's `installSchema` while schema `public` is modeled is refused, anchored at `installSchema`, `ExternalReferenceResolves`.

Tests (a)–(c) and the applicable (e) are red on the parent. A Delete of a schema that hosts an extension is not a case of this step: step 19 closes it under every OD-2 option (under (iii) with its own refusal). The i18n completeness gate covers the new keys.

**Driven-range check.** Build two binaries from this step, one with the check and one with it neutralized. Drive both over:

- every Delete of every entity of the 7 fixture-derived models (976 or more);
- 5,000 or more generated Creates and Updates over the 8 reference fields × {internal present, internal absent, external present, external absent} × every namespace;
- renames onto names held by external references;
- duplicate-id creates;
- step 6's multi-session scripts (`every_session_over_a_reloaded_model_mints_unique_ids_over_a_seeded_range` and its `run_script` in the `edit_session_state.rs` test module).

Oracles:

- **Independent oracle.** Step 5's JSON walk (`walk_project` in `crates/adapter-pg/tests/project_fixture_round_trip_integration.rs`), ported into the harness, which reads the written files with `serde_json` (a dependency of `crates/core`; the harness adds no Cargo change to any commit): ids by a `serde_json` walk, references resolved per the namespaces of `docs/reference/model-files.md`, and the external rule as ruled. It does not call core's reader. For every input whose pre-state loads: `committed_with_check ⇔ (committed_neutralized ∧ the walk accepts the candidate the neutralized build wrote)`. Conditioning on the neutralized build keeps the refusals of the pre-existing validators (identifier, uniqueness and contradiction reports, `commit.rs:190-197`, including step 12's collision-world refusals) out of the comparison; the gate adds refusals and never removes one. Every input where the walk and the check disagree is reported, and any disagreement is a stop condition: stop and report to the coordinating session, do not commit.
- **Plumbing check.** `committed_with_check ⇔ (committed_neutralized ∧ write_project then load_project is Ok on the neutralized build's result)`. It compares the reader with itself across the two builds, so it detects serialization mismatches only, and it is reported under that name.

Required:

- 0 disagreements with the independent oracle, and no input committed by the check build that the neutralized build refused;
- 0 Delete refusals from the gate. Under OD-2 (iii) the only Delete refusal is step 19's, which the neutralized build also makes; a gate refusal of a Delete is a cascade defect: stop and report;
- for every refused input, the editor for that draft kind shows a non-empty `diagnosticText` at a rendered field, or the input is listed for step 22;
- performance: p95 of `apply` with the check on the large-fixture model (about 200 tables), release build, over at least 100 commits, stays within 5 ms more than the neutralized build. The source is `specs/undo-history/plan.md:12`, whose 5 ms p95 budget for the per-commit snapshot clone of the same ~200-table state is the only per-commit latency figure in the corpus; `specs/model-editing/plan.md:12` asks for fast synchronous calls on the Qt thread without a number, and `docs/prd.md:275` requires responsiveness. If the threshold is exceeded, stop and report to the coordinating session, and do not commit.
- Record the test fallout: the tests that change because they committed a state the reader refuses, counted against the 190 `EditOperationService::new` call sites and 158 `.confirm()` calls.

**Mutations to kill:** remove the check; validate current instead of candidate; drop the lazy current-state guard; anchor at the entity root; map `MissingInternalReference` to `MissingReferencedTable`; under (A) or (C), map `ExternalReferenceTargetsProject` to `MissingReference`.

**Documentation.**

- `specs/model-editing/plan.md:10`: the commit validates the candidate with the project reader's pass-2 rules.
- `docs/c4/model-editing-c3.puml`, `docs/c4/model-editing-c4.puml`, `docs/c4/model-editing-c4.md`: the relation from the edit operation service to the project-save-load semantic reader, reusing the aliases in `docs/c4/platform/naming-registry.md` verbatim.
- `docs/mermaid/model-editing-diagrams.md`: the commit flow.
- The `contradictions.rs:15-20` module doc: Delete is a no-op in that module, and the commit-time gate covers Delete.
- `en.ftl` and `pt-BR.ftl` keys, with the i18n completeness gate. `docs/reference/translations.md` updated if it enumerates keys.
- `scripts/check-docs.sh --full`.
- No traceability move; no `AGENTS.md` or README change.

**Grade:** major (the operator's by weight, ruled; see OD-1 and OD-7). The commit body quotes the ruling and states the residual risk: the gate turns itself off on an already-invalid model, all-or-nothing, and its refusal set equals the reader's for the pass-2 families only.

**Review must confirm:**

- The refusal set equals the independent oracle's, with 0 disagreements; the two-binary run is reported as a plumbing check.
- No commit refuses on an already-invalid model.
- The mapping has no wildcard arm and no kind was added for a variant the ruling removed.
- The pure-core guard holds.
- The performance figure and the test fallout are recorded against the stated threshold.
- The ruling is quoted in the commit body.

### 22. Commit-time reader gate, UI: a message for every refusal the editor cannot render

**Ruling:** the joint OD-1/OD-7 ruling, half 2, ruled (a); the step is unblocked and runs because step 21 runs. **Findings:** F08-D3 (rendering); `specs/model-editing/spec.md:42` ("a specific message"). **Depends on:** 21; and 20 when it landed the generic clause (under (C) or (A) with the atomic edit).

**Cause at source.**

- `unrendered_invalid_key` (`crates/ui/src/edit_session_state.rs:7288-7307`) raises `error-edit-invalid-elsewhere` (`crates/ui/resources/i18n/en.ftl:324`, `pt-BR.ftl:286`) only for table-like Updates; `confirm` sets it at `:4094`.
- `confirm_delete` sets `apply_error_key = None` on `CommitError::Invalid` (`:4049-4054`).
- Step 21's field-less diagnostics (every duplicate id, since an `/id` pointer is never anchored; every refusal located outside the drafted entity) therefore render nowhere in non-table editors, and a refused Delete renders nowhere at all.
- `DeleteImpactDialog.qml:143-156` already binds `session.applyErrorKey` through `tr(key)` with no arguments (`:24`), and every editor's `applyErrorLabel` binds the same property the same way; `apply_error_key` holds a static key.
- The generic text (`en.ftl:324`: "would leave something outside this editor pointing at what changed") is accurate for a dangling reference outside the drafted entity, which is what the other field-less kinds report. It misstates two causes: a duplicate id, and an external reference that now resolves, where the missing piece is the exit (`specs/model-editing/spec.md:42` requires "a specific message").

**Sizing tiers.**

1. Accept — refused: a refusal with no message, or with a message that misstates the cause, violates spec `:42`.
2. Product or UX — not applicable.
3. Widen an existing function, assign in one existing branch, and add static catalog keys — sufficient. `unrendered_invalid_key` also returns a key for any operation when an Error diagnostic has no field, chosen by the diagnostic's kind; `confirm_delete` sets a key on every refusal. The existing `tr(applyErrorKey)` bindings render any static key, so no QML file and no bridge property changes.
4. A new mechanism (a location argument, an argument-carrying key through a new `applyErrorArgs` bridge property, QML rewrites) — refused: static per-kind keys state each cause without arguments.

**Remedy.**

- In `unrendered_invalid_key`, keep the table-like rule and, when step 20 has not already landed it, add: for any operation, the first Error diagnostic with `field() == None` selects the key by its kind. Under (C) or (A) with the atomic edit, step 20 has landed the generic clause (every kind → `error-edit-invalid-elsewhere`); this step replaces its selection by kind:
  - `DuplicateEntityId` → new `error-edit-duplicate-id-elsewhere` ("This change was rejected because it would give an object an id that another object in the project already uses.");
  - `ExternalReferenceResolves`, only while the kind exists (half 1 (A) or (C)) → new `error-edit-external-resolves-elsewhere`, whose text is written as ruled and never asserts a single exit. Under (A) without the atomic edit it states the cause and both exits recorded by step 20: delete the foreign key, extension or sequence that holds the external reference, make the change, then recreate the reference as internal; or point the holder's reference field at a target that is present, make the change, then point it back. Under (C) or (A) with the atomic edit it states the cause only;
  - any other kind → the existing `error-edit-invalid-elsewhere`.
- In `confirm_delete`'s `CommitError::Invalid` branch, set `self.apply_error_key` unconditionally, through the same selection: the delete dialog renders no field, so every refused Delete needs a banner, whatever step 21's driven range measured. A cascade gap on a user's model outside the 7 driven fixtures would otherwise refuse silently.
- The new keys go into `crates/ui/resources/i18n/en.ftl` and `pt-BR.ftl` beside `error-edit-invalid-elsewhere`, and into every list that enumerates that key (grep it before the red run).
- If step 21's driven range listed a refused input whose anchored field its editor does not render, stop and report: widening the rule to per-editor rendered roots is a further mechanism that needs its own sizing.

**Refused remedies.** The location argument, `applyErrorArgs` and QML rewrites (tier 4 above); a banner key for a kind whose cause the generic text already states; a `confirm_delete` assignment conditional on a measured Delete refusal.

**Regression test first.**

- `edit_session_state` tests: the default trigger confirm returns Rejected with `diagnostic_key("function")` set (green on 21, a guard); a duplicate-id create through the UI draft returns Rejected with `apply_error_key == Some("error-edit-duplicate-id-elsewhere")` (red on 21).
- Under half 1 (A) without the atomic edit: creating schema `public` while citext's `installSchema` is external `public` returns Rejected with `apply_error_key == Some("error-edit-external-resolves-elsewhere")` (red on 21).
- A refused Delete: the executor constructs a passing pre-state and a Delete whose candidate the reader refuses (under OD-2 (iii) the schema-delete refusal is step 19's non-`Invalid` error, which `confirm_delete` already renders and which this step does not cover); if step 21's driven range and that search find none, the unconditional assignment still lands, and the commit body records the `confirm_delete` mutant as not killable through the public API, with the search that established it.
- A QML smoke in `crates/ui/tests/model_editing_entry_points_qml.rs`: after a refused confirm that raises a banner key, the hosting editor's `applyErrorLabel` text is non-empty and equals the key's catalog text; when a refused Delete is constructible, the same for `DeleteImpactDialog`. Red on 21.

**Driven-range check.** Re-run step 21's refused inputs through the UI draft path: for every one, the editor for that draft kind shows a non-empty `diagnosticText` at a rendered field or a non-empty `applyErrorKey`, and every field-less `DuplicateEntityId` or `ExternalReferenceResolves` refusal shows its own key. Target: 0 silent refusals and 0 field-less refusals of those two kinds shown with the generic key.

**Mutations to kill:** the field-less clause removed; the clause limited to table-like operations; every field-less kind mapped to the generic key (killed by the duplicate-id test); `confirm_delete` keeping the key empty (when a refused Delete is constructible); the clause firing on Warning diagnostics.

**Documentation.** The two catalog keys (one under (B)), with the i18n completeness gate; `docs/reference/translations.md` does not enumerate `error-edit-*` keys at HEAD, so it is verified and not edited.

**Grade:** moderate; executed as part of the ruled joint question.

**Review must confirm:**

- No QML file or bridge property changed, and the only catalog keys added are the banner keys above.
- Warnings never raise a banner key.
- `confirm_delete` sets a key on every `CommitError::Invalid`.
- Under (A) without the atomic edit, the external-resolves text states both exits exactly as the `docs/decisions.md` entry of step 20 records them, and asserts no single exit.

### 23. Property test: validity oracle through the real reader, over a wider generator

**Ruling:** the joint OD-1/OD-7 ruling, half 2, ruled (a); the step is unblocked and runs as written. (On any other ruling the coordinating session would rewrite the step against that ruling before execution, and the executor does not improvise.) **Findings:** F08-D4 (editing-side oracle). **Owning contracts:** `docs/standards/TESTING.md`; `specs/model-editing/spec.md:48`. **Depends on:** 19, 20, 21.

**Cause at source.** `crates/core/src/editing/proptest_validity.rs:603-639` `assert_saveable` checks JSON Schema validity plus its own walk (`:369-430`). The walk skips external flags, `installSchema`, `constraintTable` and ids, never calls `load_project`, and runs 32 cases (`:1043`) whose generator never reaches the F08 shapes.

**Sizing tiers.**

1. Accept — refused.
2. Product or UX — not applicable.
3. A one-line `load_project` call — insufficient, because the generator does not reach the shapes.
4. Generator arms plus the load oracle — required, test code only.

**Remedy.**

- `assert_live_saveable` adds write then `load_project` Ok after every successful apply.
- `assert_stored_references_resolve` covers `installSchema`, `constraintTable` (relation namespace), `ownedBy` columns and duplicate ids, and expresses the external rule through a local `external_reference_accepted(target_present)` whose body is the rule as ruled.
- Generator arms:
  - an extension create with `installSchema` internal or external, target present or absent;
  - a trigger create with the function present, absent, or named only by a procedure;
  - a constraint trigger FROM a view;
  - a schema create named like an external reference, a table create onto an external FK's target, and a column add onto an external `ownedBy` target;
  - a schema delete hosting an extension, with the oracle expecting the outcome OD-2 decided (removal, detach or refusal); under (i), step 19 already added the extension-create step and threaded the extensions through `entity_exists`, and this step widens the arms, and under (ii) or (iii) this step adds them;
  - a duplicate-id create.
- Rejected operations must leave state untouched.
- Raise the case count to at least 256 and commit the persisted seeds.

**Refused remedies.** `load_project` alone as the oracle: the independent walk stays.

**Regression test first.** Red by mutation. With step 21's check neutralized, the property fails and shrinks to a minimal script; put it in the commit body.

**Driven-range check.** 256 or more cases with the committed seeds, plus a one-off run of 10,000 or more fresh-seed cases with 0 failures. With step 21 neutralized, a failure appears within the committed seeds.

**Mutations to kill:** neutralize step 21's check; invert its current-state guard; drop step 6's seeding; under (C), drop step 20's reclassification.

**Documentation.** None.

**Grade:** low.

**Review must confirm:**

- The oracle combines `load_project` with the independent walk.
- The external rule appears only in `external_reference_accepted`, as ruled.
- The seeds are committed.
- The core fast-loop time is measured and reported.

### 24. Apply the joint ruling's Save disposition

**Ruling:** the joint OD-1/OD-7 ruling, half 2, ruled (a); the step is unblocked and its KEEP arm runs. (The CHANGE arm would run on half 2 (c), or (d) naming Save, and does not run.) **Findings:** F08-D3 (the last loadable state on disk). **Depends on:** 14 (same file); 18; 21 when it has run.

**Cause at source.** `crates/app/src/project_service.rs:551-554`: `save_blocking` calls `write_project` and then `adapter_fs::save_project`, with no semantic pass, so an unloadable edit overwrites the last loadable state (`project.json` D2 drove `write_project` then `load_project`; the overwrite through `save_project` is established by reading).

**Sizing tiers.**

1. Accept — the KEEP arm, when the ruling closes the routes at commit (a) or accepts them (b).
2. Product or UX — not applicable: no control makes a committed invalid model unreachable at Save.
3. Existing code only — the CHANGE arm reuses the reader, but it is not one call: a public API, an error variant, an exhaustive-match arm, two catalog keys and a spec exception, about 13 files.
4. Not reached.

**Remedy.**

- **CHANGE:**
  - `crates/core/src/project/semantic.rs`: widen `validate_model` to `pub` and re-export it from `crates/core/src/project.rs`; if step 21 has not run, add it directly as `pub`, building the `schemas/{name}.json` labels.
  - `crates/app/src/project_service.rs`: `ProjectSaveError::Semantic` wrapping the reader's error, and a call before `write_project` that neither clears dirty nor reaches `save_project`.
  - `crates/app/src/project_wiring.rs`: a new arm and key in the exhaustive `map_save_result` (`:204-226`).
  - `crates/ui/src/project_ops.rs`: the key in `PROJECT_ERROR_KEYS` (`:131`) and its count assertion (`:526`).
  - The key in `en.ftl` and `pt-BR.ftl`.
  - `specs/project-save-load/spec.md`: a third exception in the Save exception list (`:60-62`), with `specs/project-save-load/plan.md`, the project-save-load C4 and Mermaid, and `docs/traceability.md` synced.
- **KEEP:** a six-field `docs/decisions.md` entry, appended alone, recording that Save runs no semantic gate, and why under the ruling:
  - under (a), a save gate would re-run the pass-2 families the commit gate already enforces. Its only added refusals fall on a model that was already invalid, where the lazy guard turned the commit gate off, and there it would make the model unsaveable. States the reader refuses outside pass 2 stay unchecked with or without it, because a save gate reuses pass 2 only: a schema name containing a newline (fs D6, a manifest path-pattern failure on load), and any JSON-Schema pass-1 or layout failure an edit could produce; a schema name containing `/` or `\` already fails at Save in `write_project` (F05-D10);
  - under (d) without Save, the same reasons hold for the gated routes, and the routes the ruling leaves ungated are accepted by that ruling, which the entry quotes;
  - under (b), the entry records that no commit gate is added either, and that the routes stay open as an accept.

**Refused remedies.** A full adapter-level load after writing.

**Regression test first (CHANGE).** Saving a model with a dangling internal reference, built directly without editing, returns `Err(Semantic)`; the directory keeps the prior state and the project stays dirty. Red on the parent.

**Driven-range check (CHANGE).** Every loader-refused case of step 4's `negative_regressions` tests (`semantic.rs` test module), applied in memory and saved over a valid project directory: each save is refused, and the directory is byte-identical.

**Mutations to kill (CHANGE):** the gate removed; the gate placed after `save_project`; dirty cleared on refusal.

**Documentation.** CHANGE: as in its remedy, plus `scripts/check-docs.sh --full`. KEEP: the decisions entry plus check-docs.

**Grade:** CHANGE moderate; KEEP low. Executed as ruled.

**Review must confirm:**

- Only the ruled arm was implemented, and the ruling is quoted.
- The `semantic.rs` diff is visibility and re-export only when step 21 has run (no re-run of step 21's check is owed); otherwise step 4's mutation table is re-run.
- A refused save never touches the directory and never clears dirty.

### 25. Record the OD-6 KEEP for read-only directories with a recovery artifact, and pin the kept behavior

**Decision:** OD-6, the session's (graded Minor), executing the recommendation: KEEP. **Findings:** F02-RO; the surviving `recovery.rs:104` mutant; fs D1. **Depends on:** 18. It lands as soon as step 18 has landed, without waiting for the joint question. **Stop condition:** if the measured reach exceeds `moderate` (any production code, or a change beyond the four files), stop without committing and return the decision to the operator; if another `docs/decisions.md` append is in flight, the two land one after the other, each at the end of the file.

**Cause at source.** `crates/adapter-fs/src/load.rs:107-109`; `crates/adapter-fs/src/recovery.rs:37-51`, `:102-104`, `:131-132`, `:159`. The kept behavior is `docs/reference/model-files.md:9` ("Recovery failures retain the journal and refuse to consume a partial file set, reporting the exact failing path through the adapter's existing I/O errors") applied to a directory recovery cannot write; `specs/project-save-load/spec.md:43` ("remains fully loadable") is in tension with it. The decision covers that qualification of an approved acceptance criterion, not only the dialog.

**Sizing tiers.**

1. Accept — the decision; but with no record, `model-files.md:9` and `spec.md:43` keep contradicting the code and `recovery.rs:104` stays unpinned.
2. Product or UX — not applicable: the error already names the path, and a code change reopens the recovery path.
3. A register entry, one reference sentence, one spec clause and tests in an existing module — sufficient.
4. Step 26.

**Before writing the text.** Verify, and record in the commit body:

- the heal, per artifact kind, on media that cannot be chmod'ed: copy a non-writable directory to a writable location and load the copy.
  - A stale preparing directory: the copy loads with the original content.
  - A committed unretired journal: assert that the loaded content equals the NEW file set. Commit detection compares the manifest inode with the journal's recorded inode (`recovery.rs:131-132`), and a copy has new inodes, so recovery is predicted to treat the journal as uncommitted and roll the copy back to the OLD set. If the copy rolls back to OLD, the copy heal is not valid for this kind: write the heal as "make the directory writable (chmod or a read-write remount)", state in the entry and in `model-files.md` that copying a directory that holds a committed journal rolls the copy back to the previous save, and re-derive the decision from that measured state and grade it again: read-only media then has no lossless exit, which is the CHANGE arm's case (step 26), graded moderate and the session's once an independent pass has verified it; the decision returns to the operator only if its measured reach exceeds `moderate`;
- the rendered message: drive a load of such a directory through the application and confirm that the dialog shows the artifact path (`project_wiring.rs:265-277` builds the detail; `en.ftl:49` interpolates it).

If the rendered message does not show the path, stop and report: the KEEP's justification changes, and the decision is re-derived from the measured state and graded again (above `moderate` it returns to the operator).

**Remedy.**

- (1) The `docs/decisions.md` entry `readonly-recovery-artifact`, appended alone, exactly as the OD-6 record states it, with the six fields, the tension between `model-files.md:9` and `specs/project-save-load/spec.md:43`, and the heal as verified. It does not claim the directory is untouched on refusal: `remove_preparing` may already have deleted staged children of the preparing directory, and an uncommitted journal may already have restored `schemas/*` before failing at the root. It states that no public file is lost and that the retry is safe. It records the dialog copy (`en.ftl:49`) as a reported-not-scheduled item, out of scope of KEEP, unless a later decision brings it in.
- (2) `docs/reference/model-files.md:9`: narrow the phrase "refuse to consume a partial file set", and state that recovery, including discarding an unpublished preparing directory and retiring a committed journal, needs write access; a non-writable directory that still holds a private artifact is refused, naming the artifact, until it is writable again (or, for each artifact kind where the verification above held, until it is copied to a writable location: the verified wording). The sentence is conditional on an artifact remaining, because a clean read-only directory still loads. `:7` is unchanged.
- (3) `specs/project-save-load/spec.md:43`: one qualifying clause, so that the criterion reads as holding for a directory recovery can write.
- (4) Three tests in the `crates/adapter-fs/src/save.rs` test module, which drives `load_project` and holds `running_as_root` (`:760`) and the 0555-then-0755 pattern (`:794`, `:802`, `:839`, `:843`); `interrupt_after_replacement` (`recovery.rs:301`, `pub(super)`) is reachable there. Each restores 0755 before asserting, so the temporary directory drops cleanly, and each skips when running as root. For (a) and (b), assertions check the `LoadProjectError::ReadFile` variant and the artifact path, never OS message text.
  - (a) `a_read_only_directory_with_a_stale_preparing_dir_is_refused_naming_it_and_loads_once_writable`. Hand-create the preparing directory with `fs::create_dir`: the `interrupt_after_replacement` checkpoints fire only after the journal rename and never leave a preparing directory.
  - (b) `a_read_only_directory_with_a_committed_unretired_journal_is_refused_naming_it_and_loads_once_writable`. Stage it with `interrupt_after_replacement(MANIFEST_FILE_NAME)` inside `catch_unwind`, as at `save.rs:457-458`.
  - (c) `a_writable_directory_discards_a_stale_preparing_dir_and_loads`. It asserts that the preparing directory is absent after the load: `load_project` ignores that directory, so a bare loads-Ok assertion survives the `recovery.rs:104` mutant.

**Refused remedies.** Any change to `recovery.rs` code; a committed crash harness, which is a new mechanism outside a KEEP.

**Regression test first.** The tests pass at HEAD by design; prove the bite by mutation, and put the runs in the commit body:

- deleting `remove_preparing(dir)?;` at `recovery.rs:104` fails (c), and (a) as well;
- swallowing `PermissionDenied` in `remove_preparing` fails (a);
- making `recover` ignore the error of the `retire(dir)` call at `recovery.rs:159` (not `retire`'s other call at `:243`) fails (b).

**Driven-range check.** The three mutation proofs above, and the verifications before the text (the copy heal per artifact kind and the rendered dialog), each recorded with its command and outcome.

**Mutations to kill:** the `recovery.rs:104` deletion; `remove_preparing` swallowing `PermissionDenied`; `recover` ignoring the `retire` error at `recovery.rs:159`.

**Documentation.** The reference sentence and the spec clause run the amendment protocol: `scripts/check-docs.sh --full`; `docs/traceability.md` carries no row citing criterion 4 at HEAD, so it is verified and not edited. `docs/c4/project-save-load-c3.puml:61`, `:69` and `docs/mermaid/project-save-load-diagrams.md:69`, `:115`, `:140` depict load-time recovery and stay true under KEEP (recover-before-read is unchanged for writable directories), so they are not regenerated; the commit body states that decision. Plus the decisions entry. No README change.

**Grade:** minor.

**Review must confirm:**

- The six fields match the OD-6 record, and the heal and message wording are the verified ones.
- The entry and the reference text do not claim the directory is untouched on refusal.
- The reference text and the spec clause agree with the code.
- The tests restore permissions and skip as root, and (c) asserts the preparing directory is gone.
- The three mutants are killed.
- No production code changed, and the diagrams were not regenerated, by stated decision.

### 26. Apply the OD-6 CHANGE: load a complete set in a non-writable directory with a discardable or committed artifact

**Decision:** OD-6 re-derived to CHANGE (runs only on CHANGE); graded moderate, hence the session's once an independent pass has verified it and its reach is confirmed at or below `moderate`, and the operator's above it. **Findings:** F02-RO. **Depends on:** 18; like step 25, it lands as soon as step 18 has landed.

**Cause at source.** As in step 25.

**Sizing tiers.**

1. KEEP — rejected by the re-derived decision.
2. Product or UX — rejected by the re-derived decision: the error text already tells the user what to do.
3. The KEEP path — rejected by the re-derived decision.
4. A `RecoveryMode::{Save, Load}` parameter — required. In Load mode:
   - a `PermissionDenied` or `ReadOnlyFilesystem` failure of `remove_preparing` is skipped with a WARN naming the path;
   - for a committed journal (manifest inode match, `recovery.rs:131-135`), the same failures of `retire` are skipped with a WARN;
   - an uncommitted journal still refuses.

**Remedy.** As tier 4. Save mode is unchanged. `load.rs` passes Load; `save.rs:54` and the rollback at `recovery.rs:248` pass Save. `validate_storage_paths` (`recovery.rs:66-77`, the first call in `recover`) stays unconditional in Load mode: symlink containment is not relaxed. The WARN events follow `docs/standards/logging-errors.md:22`, `:30` and carry the path only. Update `docs/reference/model-files.md:7-11` and `specs/project-save-load/plan.md:18`, and regenerate the two diagrams that the change makes false: the C3 edge that says recovery precedes every read (`docs/c4/project-save-load-c3.puml:61`, `:69`) and the Mermaid recovery statements (`docs/mermaid/project-save-load-diagrams.md:115`, the notes sentence "Load and save recover under the directory lock before consuming files", and `:140`, the Load sequence; the Save sequence at `:69` and the Save flowchart at `:97-110` describe Save mode, which is unchanged, and stay). Cost: about 7 files (`recovery.rs` with its tests, `load.rs`, `save.rs`, `model-files.md`, `specs/project-save-load/plan.md`, the C3 file, the Mermaid file) and about 40–100 production lines.

**Refused remedies.**

- Tolerance in Save mode.
- Tolerating an uncommitted journal.
- Ignoring private artifacts entirely on load.

**Regression test first.** The step 25 scenarios with inverted read-only expectations:

- a stale preparing directory: Ok with the old set, the artifact left, one WARN;
- a committed journal: Ok with the new set, the artifact left, one WARN;
- an uncommitted journal: still refused.

The first two are red at HEAD.

**Driven-range check.** The F02 crash campaign lives only in the re-verification run (`tmp/reverification/fs.json`: 476 boundaries in total across the 12 file-set transitions) and is not committed. Re-author it as a scratch harness under the build-isolation rules, not committed, and run each boundary followed by chmod 0555 before the load, with depth-2 recovery interruption; the step reports the number of read-only loads its enumeration yields. Oracle:

- Ok with exactly OLD or NEW for a preparing directory or a committed journal;
- an error when a restore is required;
- the public tree byte-identical;
- after chmod 0755: exactly OLD or NEW, and no artifacts.

Also re-run the chained-SIGKILL campaign (reviewers' reported figure: 4,800 kills, within about 5,400 SIGKILLs and about 13,900 scenarios for the whole F02 re-verification), re-authored the same way.

**Mutations to kill:** tolerance applied to an uncommitted journal; tolerance applied in Save mode; the committed check inverted; the WARN omitted (a log-capture assertion).

**Documentation.** `docs/reference/model-files.md`; `specs/project-save-load/plan.md:18`; `docs/c4/project-save-load-c3.puml`; `docs/mermaid/project-save-load-diagrams.md`; `scripts/check-docs.sh --full`. No traceability change.

**Grade:** moderate (the session's, executed at the threshold as re-derived; the commit body carries the six-field record).

**Review must confirm:**

- Save mode is byte-identical to HEAD.
- The crash harness and the SIGKILL campaign are green.
- An uncommitted journal on a read-only directory is refused.
- `validate_storage_paths` runs unconditionally in Load mode, and the C3 edge and the Mermaid statements at `:115` and `:140` state the load-time behavior as changed.
- The WARNs carry no user data.

## Reported, not scheduled

Minor findings outside must-fix. No repair step. Step 18 records one `docs/decisions.md` entry per heading. Each is a finding left unscheduled: a session deferral, graded by what its recommendation changes, which is nothing (Low, unless the entry states another grade). Where an entry states a grade above `moderate` for scheduling its repair (E4, E9), that scheduling is the operator's by weight. Where an entry states that its repair is not graded here (E2, E7, E8, E20), a proposal to schedule it gets its own graded decision.

- **E1 — Rename and delete tokenizer class (session deferral).**
  - F05-D6 and F06 D-7: Unicode case folding where PostgreSQL folds ASCII only (`rename/checks.rs:827`).
  - F06 D-5 and D-6: type and function-name tokens, and punctuation tokens, match the deleted column (`rename/checks.rs:414-416`, `:828-831`).
  - editing-sequence D2, D3 and missed items: the `to_regclass` false positive; missed hand-typed regclass spellings; the late-binding `::text` false positive; the Unicode fold (`rename/checks.rs:386-410`); `U&` identifiers and numeric escapes are not decoded.
- **E2 — Malformed-SQL rename lockout (session deferral).** Malformed SQL anywhere in the model refuses every table, column and schema rename whose detection lists are non-empty (`rename/checks.rs:349-351`, `:412-413`). It is a lockout in the class the 909e373 ruling kept out of the column-removal walk. Step 11 does not widen it. Grade of the deferral: Low, because nothing changes. Scheduling the repair would change the refusal set of every rename. This plan does not grade it; a proposal to schedule it gets its own graded decision (step 11, which changes the refusal set of every schema rename, is graded moderate).
- **E3 — Rename rewrite coverage (session deferral).**
  - F05-D7: untested rewrite branches (`rename.rs:474-482`, `:633`, `:457`), and a dead dependencies rewrite (`rename.rs:311-314`, `:334-337`).
  - F05-D9: a quoted partition-key column cannot be renamed; the refusal is precise.
- **E4 — Column-delete dependents not reported (session deferral).** What a column delete removes, and what its dialog lists, is user-visible. Grade of the deferral: Low, because nothing changes. Scheduling the repair is the operator's by weight, graded major on the register's own grade for the sibling CHANGE (`partition-column-delete-cascade`, which adds dialog rows to a column delete): a repair of that reach is above `moderate`.
  - F06 D-8 and MISSED-3: views, matviews and cross-table RLS reading the deleted column are neither reported nor removed (`columns.rs:28`, `:84`).
  - F06 MISSED-2: deleting an INCLUDE-only column removes the constraint but keeps dependent incoming FKs (`impact.rs:1325-1332`).
- **E5 — Delete coverage gaps (session deferral).**
  - F06 D-10: the removed-sibling chain; the service-level compound incoming FK with undo.
  - editing-sequence D6(b): passing the sequence's schema instead of the column's schema as the unqualified-name scope in `sequence_defaults::collect` survives every core test; no committed table, column or schema delete test carries a cross-schema `nextval` default.
- **E6 — Partition-key residue of step 13 (session deferral).** Decorated elements (`COLLATE`, opclass; unverified), hand-typed mixed-case bare entries, and the raw-versus-SQL spelling ambiguity.
- **E7 — Default trigger draft function (session deferral).** The default names `{schema}.fn` (`edit_session_state.rs:6455`). Under the ruled commit gate, an untouched confirm is refused at `function`. A different default changes what the editor offers. Grade of the deferral: Low, because nothing changes. This plan does not grade a different default; a proposal to schedule it gets its own graded decision.
- **E8 — Message quality (session deferral).** Grade of the deferral: Low, because nothing changes. This plan does not grade the repairs; a proposal to schedule one gets its own graded decision.
  - The UnsupportedRename message shows the raw entity id (`crates/ui/resources/i18n/en.ftl:326`; `edit_session_state.rs:7452-7455`), with a false positive on an output alias.
  - Load-time semantic errors render one generic key with English detail (`crates/app/src/project_wiring.rs:265-277`), so pt-BR users see English.
- **E9 — Reader invariants the reference does not define (session deferral).** project D5: the reader checks neither name-level uniqueness nor a table's own column lists (`semantic.rs:297-304`, `:344-392`). Adding either is a model-file contract change. Grade of the deferral: Low, because nothing changes. Scheduling either is the operator's by weight: it changes a published file-format contract, the kind of change the plan prices above `moderate` where it arises (option (B) of the joint OD-1/OD-7 block).
- **E10 — Migration and uncalled code (session deferral).**
  - Projects saved with a procedure-shadowed trigger function written as `external:false` stay refused until re-imported or hand-edited; no migration.
  - Two further families of saved project stay refused and no step repairs them: a project saved after deleting a schema that hosts an extension while the extension's `installSchema` stayed internal (the reader returns `MissingInternalReference` naming `manifest.json /extensions/0/installSchema`), and a project saved after creating a schema, or a table, over an `external:true` reference (the reader returns `ExternalReferenceTargetsProject` naming the reference's pointer, for example `manifest.json /extensions/0/installSchema`). The refusal names the path; the exit is hand-editing that file (point the reference at a present target, or set its `external` flag to match the project). Nothing is lost: the files are intact. Accepted with this recorded line.
  - `merge_schemas` can mint duplicate ids, but it has no production caller.
- **E11 — Load-window race (session deferral, F03).** An edit confirmed between the background install and `apply_load_outcome` is discarded, and the unedited project then reads dirty (`project_service.rs:433-447`; `project_bridge.rs:534`; `workspace_model.rs:628-629`). The ui-state validator's recommendation allows it to be reported without scheduling or recorded as a deferral.
- **E12 — Edit-menu milestone logging (session deferral).** ui-state D7: the Edit-menu path emits neither `UndoHistoryBridge.restored` nor the INFO milestone (`UndoRedoController.qml:89-95`; `edit_session_bridge.rs:3599`, `:3617`).
- **E13 — UI lifecycle coverage (session deferral).**
  - ui-lifecycle F11-gap: with `model_changed` forced false, all three confirmed-deletion tests still pass (`workspace_model.rs:548-566`, `:594`).
  - ui-lifecycle missed item 2: no test mounts `DiagramCanvas` in `main.qml`'s construction order (`crates/app/tests/diagram_layout_real_workspace_integration.rs:268-287` against `main.qml:414-422`). Its coverage belongs with the ADJ-1 repair.
- **E14 — Undo-history documentation drift (session deferral).** DOC-a, ui-state D10: `ConfirmedWorkspace` appears in no spec, plan, C4 or Mermaid file; `docs/c4/undo-history-c4.md:45` cites sources that do not contain `replace_current`; `docs/c4/undo-history-c4.md:57` names `History<WorkspaceState>`; the load comment at `crates/app/src/project_service.rs:427-432` describes a placeholder baseline the code does not use.
- **E15 — Recovery residue (session deferral).**
  - fs D1: a recovery test gap; step 25 closes it if it runs.
  - fs D2: recovery rolls back or finalizes silently (`recovery.rs:249`).
  - fs D3: a failure after the manifest commit returns `Err` although the new set is committed.
  - fs D5: the 200-table performance test saves only into an empty directory (`project_service.rs:1143-1165`).
  - fs D7: section placement in `docs/reference/model-files.md`.
  - fs missed item 2: a destination that is a directory is reported as a Rename error from a never-created preparing path (`recovery.rs:194-199`).
- **E16 — Connection residue (session deferral).** F13 minors: stale pre-design comments (`crates/adapter-pg/src/gateway/session.rs:36-38`; `crates/adapter-pg/src/gateway/test_support.rs:289-296`; the `DbGateway::disconnect` doc); an undocumented retain-until-registration rule (`crates/core/src/ports/db_gateway.rs:224-238`); a `SessionRegistry` listener reference cycle (`crates/core/src/session.rs:229-247`); a connection-editor state inversion (`crates/ui/src/view_model.rs:894`; `crates/ui/src/connection_manager.rs:442`, `:466`); connection D3: the registry regression test's `registry.connect` call (`session.rs:305-341`) is unbounded and hangs instead of failing if synchronous re-entry returns (the validator recommends a local bound, not a repository-wide timeout, which container-test-hang settles).
- **E17 — Sequence-delete residue (session deferral).**
  - editing-sequence D4: an owned column with no default is listed but unchanged (`impact.rs:84-97`, `:881-889`).
  - editing-sequence D8: a reference-doc sentence on dropping an OWNED BY sequence.
- **E18 — Corpus documentation drift (session deferral).**
  - (b) "Operator ruling D1/D2" is cited in `docs/c4/model-editing-c4.md:39` and `docs/decisions.md:269`, `:273` but recorded only in a commit message.
  - (c) `docs/decisions.md` is absent from `AGENTS.md`'s repository table (a keep-current edit).
  - (d) The `en.ftl:244-245` and `pt-BR.ftl:207` comments name a removed undo control.
- **E19 — Production `lock().unwrap()` (session deferral).** audit defect 7: `crates/adapter-pg/src/gateway/session.rs:139`, `:149`.
- **E20 — Unplanned items left unscheduled (session deferral).** Every item of "Unplanned items" that the section does not keep with the operator and does not point to an existing entry. Grade of the deferral: Low, because nothing changes. This plan does not grade their repairs; a proposal to schedule any of them gets its own graded decision.

No entry: project D6 (imprecise `semantic.rs` ranges in `docs/decisions.md:114`, `:197`), ui-state D6 (a whole-tree reset on every edit, pre-existing), ui-state D9 (a no-op confirm pushes an undo step, spec-sanctioned) and ui-lifecycle F04-a (an edit made during the prompt's in-flight save is lost on replacement, pre-existing) were ruled over-flagged. F05-D15 (a stale test comment at `edit_session_state.rs:7584-7589`) is corrected by step 11.

## Unplanned items

Adjacent or pre-existing items. No step touches them. Three kinds, by who decides:

- **The operator's, and recorded when ruled.** Items that are the security surface or graded above `moderate`: the symlink item (fs D4), the free-text `partitionKey` authoring item, the string-literal convention item (graded major), and the red dependency-currency gate, which is reported as it stands and never forced.
- **Already recorded.** Items that point to an existing `docs/decisions.md` entry, and the last item, which lists the entries the register already holds. Scheduling a repair follows that entry's own grade of its CHANGE (for `partition-column-delete-cascade`, major, the operator's by weight).
- **The session's deferral, recorded in E20.** Every other item is left unscheduled by the session, which is a decision that changes nothing (Low), and step 18 records it in entry E20. This plan does not grade their repairs. A proposal to schedule one gets its own graded decision: the session's at `moderate` or below, the operator's above it or where the repair touches the security surface, money or `AGENTS.md`. The routine-comment drift states its own size, comment-only.

- **Canvas never mounting after a live import** (ui-state D1 = ui-lifecycle ADJ-1). `schemaNames` publishes before `rebuild_diagram_tabs` (`workspace_model.rs:648`, `:653`; `SchemaWorkspace.qml:319`). Also, after a replacement the tab-0 canvas binds to a retired controller (`SchemaWorkspace.qml:357`, `:359`; `diagram_layout_controller.rs:852-853`).
- **Import over an open saved project** keeps the old directory, so a plain Save overwrites it, and there is no prompt (ui-state D2 = ui-lifecycle F04-b; `project_service.rs:274-285`; `main.qml:281`). This interacts with the Save disposition of the joint OD-1/OD-7 ruling.
- **Re-import never merges and discards every saved position** (`crates/core/src/reverse_engineering.rs:61`; `bootstrap.rs:425-431`; reverse-engineering spec `:47`).
- **A layout missing a table's position** loads with that table undrawn (ui-lifecycle ADJ-2; `diagram_layout_controller.rs:1263-1269`; `diagram_canvas_state.rs:971-981`), against `specs/diagram-layout/spec.md:47`, `:82`. No step repairs it; step 17's stop condition returns it to the coordinating session for grading if the driven range reaches it, and the repair is the operator's only if that grade is above `moderate`.
- **The namespace-blind impact graph** (F06 D-9 = editing-sequence D1). `impact.rs:903-957`, `:1289-1314`, `:1401-1411`: deleting a function removes a same-named relation's FKs and views, and deleting a sequence or table removes the triggers of a same-named trigger function. There is no decisions entry for it.
- **The renaming-refusal class** on a column named by its own table's PK, unique constraint, index or self-FK (909e373; editing-rename D14).
- **The dotted-identifier class** (`docs/reference/model-files.md:200`, an unescaped dot join). F06 D-1, D-3 and MISSED-4 (`impact.rs:1097-1110`, `:1259-1270`); `contradictions.rs:557-572`; `edit_session_state.rs:4995-4999`; F05-D5 (a dotted-identifier FK rewrite onto a table literally named `t.c`, `rename.rs:139-157`, `:579-588`); F05-D12; editing-sequence D7 (deleting a sequence literally named `t.c` detaches an unrelated owned sequence); the column-key overlap of the importer's `Relation` namespace; the collision-world residue of step 12. The choice is to escape the format (a shape change), forbid `.`, or accept.
- **Schema rename or create accepting `/` or `\`**, which `write_project` refuses (F05-D10; `crates/core/src/editing/validation.rs:173-183` against `crates/core/src/project/manifest.rs:123-129`).
- **A schema name containing a newline** saves but fails the manifest path pattern on load (fs D6; `docs/reference/manifest.schema.json:37`).
- **The Partition entry point** requires the parent in the partition's own schema (F05-D13; `apply.rs:1475-1494`).
- **Renaming an inherited column directly on a partition** is accepted where PostgreSQL refuses (`apply.rs:609-630`, `:1347`). It belongs with the partition column coupling recorded in `docs/decisions.md` as `partition-column-delete-cascade`, whose CHANGE is the operator's by weight (the entry grades it major) in the stage that lands a column-delete control.
- **A parent column rename does not rename partition columns** (F05-D8; `rename.rs:141-165`). The same coupling, recorded as `partition-column-delete-cascade`.
- **Free-text `partitionKey` authoring** accepts unbalanced quotes (`edit_session_state.rs:1977-1984`). It is deferred to ddl-generation task 13 by partitionkey-empty-residue, and it is security surface when the DDL emitter lands, which makes it the operator's.
- **editing-sequence D5.** `DROP SEQUENCE ... CASCADE` drops domains, columns, functions and constraints that name the sequence, rather than detaching them (`crates/core/src/editing/impact/sequence_defaults.rs:26-50`).
- **fs D4 (security surface, the operator's).** Load and save refuse symbolic-link project files (`recovery.rs:66-99`), with no recorded decision, although `specs/project-save-load/spec.md:11` supports externally edited files.
- **Model-file string-literal convention.** Whether introspection pins `standard_conforming_strings=on` (`crates/adapter-pg/src/gateway/config.rs:53`; `docs/reference/model-files.md:119-128`; ADR-008).
  - Recommendation: CHANGE — add the option and state the convention in `docs/reference/model-files.md` and ADR-008.
  - Grade: major, on reach: it changes recorded model text and the setting of every session, as the search_path pin (9c8c11a) did. Above `moderate`, so the decision is the operator's by weight.
  - The re-apply consequence is deduced and not driven. Step 1 is correct either way.
- **F12-A1.** `routines::split_default_expressions` mis-splits defaults that call quoted comma- or paren-bearing function names (`crates/adapter-pg/src/introspection/routines.rs:313-360`).
- **F12-A2.** `triggers::extract_when_expression` finds ` WHEN (` with a quote-unaware search (`triggers.rs:308-311`).
- **F12-A3.** `reconstruct_partitioning` compares raw entries. Its quoted half is step 13.
- **The routine-comment drift of F12-D1** (`routines.rs:71-90`, `:311-312`). Comment-only; not folded into step 1.
- **Dependency currency gate 5 is red** at HEAD (the operator's): a yanked `yoke-derive 0.8.3`, 17 patch updates, and about 80 minor or major updates past grace. It is reported as it stands, never forced, and it blocks READY until the operator acts.
- **Everything recorded in `docs/decisions.md`** (container-test-hang, data-type-qualification-scope, partitionkey-empty-residue, partition-key-delete-disclosure, partition-column-delete-cascade, partition-key-expression-entry-on-column-delete). Untouched.

## Verification and closeout

- **Per-step cascade.** Every step that changes code, test-only steps included, runs `sdd-executor` → `cascade-reviewer` → `cascade-validator` → coordinating session.
  - The reviewer is spawned fresh with the step's diff or commit range, this plan's step text, and the owning spec, plan and tasks.
  - The validator is spawned fresh after the reviewer, with the reviewer's findings and repository access. It re-drives inputs; it does not only read the diff.
  - The coordinating session synthesizes, records the six-field decision in the commit body, and commits the step alone.
  - Documentation-only steps and arms (step 18; the KEEP arm of step 24) take the operator-and-session review path and `scripts/check-docs.sh --full`, not the production cascade. The decided arm (ii) of step 19 adds one production branch in `commit.rs`, and the ruled arm (C) of step 20 adds production code in the core and the editor, so both run the production cascade. Step 25 adds tests, so it runs the cascade. Arms that do not run under the decisions and the ruling (the (i) and (iii) arms of step 19, the (A) and (B) arms of step 20 including the KEEP arm of option (A), and step 26 unless the OD-6 decision is re-derived to CHANGE) take the path their content calls for if they are ever chosen: the production cascade for any arm that changes production code, and the documentation path for a KEEP arm.
- **Driving, not reading.** A repair that replaces a refusal, adds a refusal, or rewrites a stored value is verified by driving its input range with the step's named independent oracle, and by beating the step's case count. A test that pins only the reported example does not verify a step. The validator reproduces the red run against the parent and kills the step's listed mutations. Each mutation run ends with `git diff` empty.
- **Build isolation.**
  - Every executor, reviewer, validator and re-verifier builds in its own private worktree and its own `CARGO_TARGET_DIR`. A target directory shared between worktrees serves one agent's mutated build to another, because path-crate artifact hashes are workspace-relative. Results produced in a shared target while another worktree mutated sources are discarded and re-run.
  - No build output goes under `/tmp` (a RAM-backed tmpfs on this machine); use a directory under the scratch worktree.
  - Every long run is bounded by `timeout`.
- **Databases.** Only disposable containers (`postgres:14`–`postgres:17`, uniquely named, removed afterwards). Never the local `db` container, never the `acme` database in place. Never run the three accepted-hang Qt integration binaries (`end_to_end_smoke_integration`, `diagram_layout_real_workspace_integration`, `diagram_layout_end_to_end_smoke_integration`; `docs/decisions.md` container-test-hang).
- **Workspace gates, reported per step and at closeout exactly as they stand:**
  - `cargo nextest run --workspace` with the default logging configuration (inherited `RUST_LOG` cleared), plus the container families of each touched feature on PostgreSQL 14–17 per `docs/standards/CI.md` gate 1;
  - the pure-core guard (gate 2);
  - `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`;
  - `qmllint`, and `qmlformat` checked by diffing each changed QML file against its own reformatted output (gate 3);
  - the i18n completeness gate for steps that add keys (gate 4);
  - `scripts/check-docs.sh --full` (gate 5a);
  - `scripts/check-deps-currency.sh` (gate 5), reported as it stands. It is red at HEAD for reasons outside this plan, and it is never forced or edited past.
- **Working tree.** Each commit stages only its step's files. The uncommitted ddl-generation files and the untracked `.cursor/` entries are never staged.
- **Review before merge must confirm, for the plan as a whole:**
  - every executed step's red run against its parent;
  - its driven-range count and oracle;
  - its killed mutations;
  - its documentation, diagram and traceability changes under the amendment protocol;
  - that no step touched a file outside its list, and that the only `Cargo.toml` and `Cargo.lock` change across the plan's commit range is `serde_json = { workspace = true }` as a dev-dependency of `crates/adapter-pg` (a lockfile edge with no new crate, the oracle of step 5's round-trip test), with no remaining step changing either file;
  - that every step that executes the ruled joint question (steps 20–24) quotes the ruling, and that every session-decided step (19, 25, and 26 if it runs) records its six-field decision in its commit body with its grade and its measured reach;
  - that the `docs/decisions.md` appends landed one commit each, newest last, with the docs lint clean before each;
  - that steps 12 and 21 together leave no refusal the independent oracle would not make, outside the recorded collision worlds;
  - that no step contains an interim refusal that a later ruled step removes;
  - that no README change is required (no step changes a script, entry point or user-facing feature summary), which the review verifies against the root README.
- **Closeout.** A fresh, independent re-verification of F01–F13, by passes that made none of the fixes and are seeded only with the corpus, this plan and its commit range, re-drives every finding and scans for regressions the repair introduced (`docs/standards/VERIFICATION.md` principle 5). The re-verification runs under the same build-isolation, container and gate constraints. Only its READY verdict closes the cycle. Any remaining failure, unverified contract or red gate is reported explicitly, and a NOT READY verdict loops back to a new plan.
