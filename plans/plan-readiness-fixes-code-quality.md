# Code-quality repair plan

## Scope and authority

Repair the thirteen source-validated audit findings in implemented behavior. This is corrective work under the owning feature specifications, ADR-003, ADR-006, ADR-007, and ADR-011; it does not execute pending DDL, live-sync, data-browsing, or theming tasks. The operator's instruction to fix the findings authorizes this plan and its repair stages. Preserve unrelated working-tree changes and both existing IDE configuration trees.

Follow `docs/standards/VERIFICATION.md`: commit this plan before implementation, use a regression-first cycle for each step, cascade-review every production-code stage, and finish with independent re-verification. Each completed step is a separate commit. Independent steps may be prepared concurrently in disjoint files, but their reviews, verification evidence, and commits remain separate. Dependencies below determine when a step can be completed.

## Accepted findings

| ID | Severity | Evidence at the audited baseline | Required behavior |
|---|---|---|---|
| F01 | Blocker | `crates/ui/src/edit_session_bridge.rs` forwards edits only to the workspace; `crates/app/src/project_service.rs` saves its separate working model | Save the current confirmed model and layout |
| F02 | Major | `crates/adapter-fs/src/save.rs` overwrites name-addressed schema files before manifest commit | An interrupted save preserves a complete loadable committed state |
| F03 | Major | `crates/ui/src/project_bridge.rs` derives dirty state from a version slot disconnected from model edits and layout moves | Every confirmed change updates dirty state; undo to the saved state clears it |
| F04 | Major | `crates/ui/qml/ProjectController.qml` opens/recent-loads directly | Protect unsaved work before replacing the working project, applying the spec's existing save/discard/cancel semantics |
| F05 | Major | `crates/core/src/editing/apply.rs` replaces renamed objects without updating structured references | Renames preserve valid internal references |
| F06 | Major | `crates/core/src/editing/impact.rs` omits column-level dependencies from the deletion graph | Column deletion reports and removes affected constraints/indexes/incoming foreign keys |
| F07 | Major | `crates/core/src/editing/impact.rs` reports sequence-default detachment but clones columns unchanged | Removing a sequence detaches its dependent defaults while preserving the columns |
| F08 | Major | `crates/core/src/project/semantic.rs` validates envelopes/layout but not nested identity uniqueness or internal references | Refuse invalid project inputs with actionable file/field errors |
| F09 | Major | `crates/ui/qml/UndoRedoController.qml` and diagram controllers use separate histories | Restore paired model/layout snapshots in chronological order |
| F10 | Major | `crates/ui/src/workspace_model.rs` clears the visible model without clearing the edit session | Closing clears every workspace history and cannot be undone into a phantom project |
| F11 | Major | `crates/ui/src/workspace_model.rs` refreshes diagrams only for changed IDs that survive the edit | Deleted tables and connectors disappear; undo restores them |
| F12 | Major | `crates/adapter-pg/src/introspection/paren_text.rs` treats quoted delimiters as syntax | Preserve CHECK expressions and quoted partition-key identifiers faithfully |
| F13 | Major | `crates/adapter-pg/src/gateway/session.rs` discards disconnects that precede listener registration | Deliver an early unsolicited disconnect without synchronous callback re-entry |

The audit also exposed an environment-sensitive logging test: `RUST_LOG=warn` suppresses the INFO event it expects. Verification must explicitly remove that inherited override when testing the default logging configuration; changing application logging behavior is not a repair objective.

## Ordered repair steps

### 1. Unify confirmed workspace state and history (F01, F03, F09)

Owning contracts: `specs/model-editing/plan.md`, `specs/project-save-load/plan.md`, `specs/undo-history/plan.md`, `specs/diagram-layout/plan.md`, ADR-011.

Use one authoritative paired snapshot for schemas, extensions, and layout at the application integration boundary. Confirmed model edits, layout moves/resets, undo/redo, dirty tracking, and save must observe the same version. Preserve the generic capped snapshot service and pure-core/Qt boundaries. Do not serialize history or introduce inverse commands.

Regression evidence: real composition load → edit → save → reopen retains edits; a loaded project becomes dirty after an edit or move; undo to saved clears dirty; edit → drag → undo restores the drag first, then the model edit, including exact layout. Saving during later changes must not clear their dirty state.

### 2. Clear editing state on project close (F10)

Depends on step 1. Owning contracts: project-save-load close lifecycle and undo-history baseline reset.

Clear the edit session, paired history, and pending callbacks with the project. Regression: confirm an edit, close, invoke both undo entry points, and verify no model, tabs, dirty state, or saveable phantom project reappears.

### 3. Refresh diagrams after deletion (F11)

Depends on step 1. Owning contract: model-editing task 23 and immediate diagram propagation.

Use both removed and surviving identities when deciding which schema graph to refresh. Regression: delete a table without other surviving changed nodes, verify node/connector removal, then undo and verify restoration. Preserve other schema tabs and user-owned layout positions.

### 4. Protect project replacement (F04)

Depends on steps 1–2. Owning contract: project-save-load unsaved-work protection.

Route Open and Recent Projects through the existing save/discard/cancel lifecycle before replacing the working state. Canceling a picker/prompt or failing a save/load must preserve current work. Regression coverage includes dirty import, loaded edits, Save As cancellation, and recent-project opening. Reuse existing translated UI strings and dialogs.

### 5. Preserve structured references across renames (F05)

Owning contracts: model-editing tasks 5–12 and always-valid confirmed models.

Update modeled internal references and structured column-name lists consistently for schema/table/column renames. Preserve stable IDs and external references. Do not perform unsafe blind substitutions inside arbitrary SQL bodies. Regression coverage includes incoming FK targets/columns, local constraints/indexes, modeled view/trigger/partition/sequence references, and undo/redo. If a reference cannot be safely rewritten under existing contracts, surface the precise unsupported case rather than committing a dangling reference.

### 6. Cascade column dependencies (F06)

Depends on step 5 when sharing editing helpers. Owning contracts: model-editing tasks 13–14.

Include local constraints/indexes and incoming FK column references in impact analysis; confirmation and mutation use the same impact set. Regression: constrained/indexed/referenced column deletion, compound keys, unrelated columns preserved, and exact undo restoration.

### 7. Detach defaults when removing sequences (F07)

Depends on step 6 when sharing cascade helpers. Owning contract: model-editing cascade sequence-default requirement.

Mutation must clear modeled defaults that depend on the removed sequence, keeping the column and unrelated defaults. Regression uses an actual nextval default, checks impact and resulting expression, and covers undo restoration.

### 8. Validate assembled project identities and references (F08)

Owning contract: project-save-load task 7 and strict semantic reader.

Check identity uniqueness across all modeled entity families and resolve structured internal references against the assembled multi-schema project. External references remain legal. Return existing actionable typed error/JSON-path conventions; preserve unknown-field tolerance. Regression: duplicate nested IDs, missing FK targets/columns, cross-schema resolution, legitimate external references, and full-fixture round-trips. Coordinate any reusable validation helper with steps 5–7 rather than duplicating conflicting rules.

### 9. Preserve committed files across interrupted saves (F02)

Owning contracts: project-save-load tasks 10–11, ADR-007, and the public model-file reference.

Retain a complete prior file set until the manifest commit, and recover an interrupted transaction before consuming partial data. Preserve canonical public file paths, manifest-last semantics, and format compatibility. Document any private recovery artifacts and behavior in the owning reference/plan without redefining the public JSON shapes. Regression injects interruption at every replacement boundary, including delete/recreate of a same-named schema with a new identity, cross-schema edits, layout changes, and recovery interruption. Verify old-or-new completeness, not merely parseability.

### 10. Parse SQL delimiters with quoting awareness (F12)

Owning contracts: reverse-engineering tasks 11–12, partition/domain/CHECK extraction.

Recognize quoted identifiers and PostgreSQL string forms while balancing parentheses and splitting top-level commas. Share the lexical helper between both operations. Regression covers the reported closing-parenthesis string literal, quoted comma-bearing identifiers, escaped quotes, nested expressions, dollar-quoted strings, and existing deparser suffix behavior.

### 11. Deliver disconnects registered after driver completion (F13)

Owning contracts: connection-management tasks 8/16 and `DbSession`'s asynchronous notification contract.

Retain unsolicited completion until a listener is available, delivering it exactly once asynchronously. Intentional disconnect, cancellation, and drop remain silent. Regression deterministically completes the driver before listener registration, then proves the registry reaches Disconnected and emits the notice without deadlock or synchronous re-entry.

## Verification and closeout

- For every step: record red/green tests, run relevant existing tests, Rust formatting and clippy, and QML lint/format for changed QML. Use disposable PostgreSQL containers for database-backed regression tests; never mutate the local fixture database.
- Cascade: a fresh stage-1 reviewer sees the step diff and contracts; a fresh stage-2 validator checks its findings; the coordinator resolves accepted issues before the step's commit.
- Run `scripts/check-docs.sh --full` for documentation amendments; synchronize affected diagrams and traceability only when their owned behavior, structure, or mappings change.
- Final verification: workspace nextest with the default logging configuration, pure-core dependency guard, formatting/lints, relevant PostgreSQL version-matrix tests, and independent re-verification of F01–F13. Any remaining failure or unverified contract is reported explicitly; only a fresh READY verdict closes the repair cycle.
