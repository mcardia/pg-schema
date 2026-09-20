# AGENTS.md — how to work in this project

This file is the project constitution for AI agents and contributors. Read it in full at session start, before touching anything. It supersedes conflicting global instructions for the topics it covers.

## What this project is

**pg-schema** is a native Linux desktop application (Rust + Qt/QML via cxx-qt) for visualizing and editing PostgreSQL 14–17 databases: reverse engineering into a diagrammed model, model editing, DDL generation, live sync, and read-only data browsing.

The app is **Wayland-only**: no X11-specific code, workarounds, or fallbacks are written or maintained. The Qt baseline is **Qt 6.5+ only**: no compatibility code for older Qt versions.

The project follows **Spec-Driven Development (SDD)**: every feature is fully documented before any code exists.

## Cardinal rules (absolute, most-violated first)

1. **The grade decides who decides.** Development runs autonomously. Every file edit and every commit belongs to the coordinating session unless "Operator decisions" below places the change with the operator — by the weight it carries, or by one of the categories that section reserves at every weight. Asking for approval on work that section leaves with the session is noise, not caution.
2. **Code only after 100% of the documentation is concluded.** The full SDD corpus (PRD, all ADRs, spec/plan/tasks for every feature) must be complete and approved before any implementation. During the documentation phase, any "continue / vamos lá / seguindo" means: author the next document — never execute tasks, scaffold code, or install toolchains.
3. **Markdown only.** SDD outputs are `.md` files. Never offer or produce JSON exports of documents.
4. **English only** in all outputs: documents, code, comments, commit messages — even when the operator writes in Portuguese.
5. **No push, no tags** unless explicitly ordered. Commits happen automatically for each successfully completed work stage — a finished spec set, an authored standard or document, a generated diagram corpus, a completed implementation task (one red-green-refactor cycle) — one commit per stage, never batched. Anything that is not a completed stage still requires explicit operator approval to commit.
6. During interviews, ask only genuinely ambiguous questions; present drafts for approval instead of interrogating stage by stage.

### Session authorization

Autonomous implementation permission does not carry over from an earlier session. The live operator instruction **"Fix it"**, following the validated code-quality audit, authorizes repairing those findings: document the repair plan, implement regression-tested fixes, run the review cascade and verification gates, and commit each completed repair stage. The scope is `plans/plan-readiness-fixes-code-quality.md`; it does not authorize unrelated feature development or completing the pre-existing uncommitted DDL task. Preserve the existing Cursor and Claude Code trees and unrelated working-tree changes. Completed authorized stages follow rule 5; no push or tags are authorized. This grant never relaxes rules 2–4 or 6. On a subsequent session, reconcile the live authorization again instead of treating this paragraph as a standing grant.

## Repository structure and how to use each part

### IDE tooling roots

Develop with **Claude Code, Cursor, or Codex**. Each track owns separate tooling roots. During normal development, read, write, and spawn only from the active track; never symlink across tracks. An explicitly authorized tooling adaptation may read its selected source track to create a new track. Preserve existing tracks unless the operator explicitly authorizes changing them. The Codex adaptation uses Cursor as its source and leaves both existing trees intact.

When shared agent behavior changes, keep corresponding roles aligned across the tracks within the authorized scope. Track-specific configuration syntax, tool names, model selection, and invocation metadata may differ. `docs/standards/AI-MODELS.md` owns model policy. If another track needs an update outside the authorized scope, report it instead of silently editing it.

| Root | IDE | Contents |
|---|---|---|
| `.claude/` | Claude Code | `agents/` and amendment-phase `skills/` (`spec`, `adr`, `c4`) |
| `.cursor/` | Cursor | `agents/`, amendment-phase `skills/`, and `mcp.json` (read-only `postgres-acme`) |
| `.codex/` | Codex | `agents/*.toml` (the same four roles) and `config.toml` (read-only `postgres-acme`) |
| `.agents/skills/` | Codex | Amendment-phase `spec`, `adr`, and `c4`, with explicit-only invocation metadata |

**Agents** — implementation and cascade review use the active track's roles: `sdd-executor` → `cascade-reviewer` → `cascade-validator`; the coordinating session synthesizes stage 3. Cursor uses its Task tool. Codex uses native subagent tools and its custom TOML agents. When the host exposes only generic spawning, read the corresponding `.codex/agents/` definition and supply its instructions in the spawn brief; honor its read-only restriction and model policy. Spawn the reviewer and validator with fresh context (no conversation fork): stage 1 receives the diff or commit range plus the owning spec/plan/task; stage 2 receives stage 1's findings and repository access to verify evidence. Stage 2 follows stage 1, never in parallel. This cascade is not replaceable by a single-shot review. Documentation-only work does not require the production-code cascade. For CI failures, Cursor uses its native `ci-investigator`; Codex investigates with its available shell and file tools without assuming that Cursor role exists.

**Skills** — amendment-phase generators live in the active track's skills root. Claude Code and Cursor use `/spec`, `/adr`, `/c4`; Codex uses `$spec`, `$adr`, `$c4`. Invoke only when the operator requests the skill. Upstream: [mcardia-claude-kit](https://github.com/mcardia/mcardia-claude-kit). Adapted Codex copies honor project templates, English-only output, Markdown document output, and draft approvals. Bootstrap outputs already live in the repository; do not regenerate them as part of setup.

**MCP** — Cursor reads `.cursor/mcp.json`; Codex reads `.codex/config.toml` for a trusted project. Both configure the existing read-only `postgres-acme` integration against the local `db` container's `acme` fixture. Model, reasoning effort, approval, and sandbox settings remain inherited from the Codex session. Configuration does not prove server availability; verify the connection before relying on MCP. The PostgreSQL shell convention below remains unchanged.

| Path | What it is | How to use it |
|---|---|---|
| `AGENTS.md` | This constitution | Read first, every session |
| `docs/prd.md` | Product Requirements Document | Owns product intent: goals and FR-001…FR-010. Cite it; never restate it |
| `docs/traceability.md` | Traceability matrix | FR/criterion/target → owning spec/task; update in the same stage whenever a mapping moves (amendment protocol) |
| `docs/adr/adr-*.md` | Architecture Decision Records (MADR-style) | Own every architectural decision. Specs cite them; an unbacked decision is a stop condition — author a new ADR first |
| `specs/<slug>/` | One directory per feature: `spec.md` + `plan.md` + `tasks.md` | Per-feature design. Strict authoring order: spec → plan → tasks, each approved before the next |
| `specs/.template/` | House templates for spec/plan/tasks | Start every new feature spec from these; they encode the format rules (cross-feature markers, exception blocks, one-cycle tasks) |
| `.claude/` | Claude Code project config | **IDE tooling roots** — use only in Claude Code sessions |
| `.cursor/` | Cursor project config | **IDE tooling roots** — use only in Cursor sessions |
| `.codex/` | Codex project config and agents | **IDE tooling roots** — use only in Codex sessions |
| `.agents/skills/` | Codex project skills | Explicitly invoked amendment generators |
| `docs/reference/` | Reference docs (schemas, file shapes) — authored by spec tasks; may not exist yet | Own data shapes (e.g., `app-config.md`, `model-files.md`, `translations.md`). Plans register changes against them, never redefine shapes elsewhere |
| `docs/development-environment.md` | Toolchain, packages, dev tools, and container images required to develop and test | Satisfy every checklist row before executing any `tasks.md` |
| `docs/standards/` | Project standards docs: `RUST.md` (official Rust Style Guide), `CXX-QT.md` (Rust↔Qt bridging), `QT-QML.md` (QML conventions), `TESTING.md` (TDD stack and rules), `logging-errors.md` (tracing conventions, error-type policy), `AI-MODELS.md` (model policy by tooling track), `CI.md` (mandatory verification gates + pre-push mirror), `VERIFICATION.md` (corpus-audit and re-verification cycle) | Honored by all code / all sessions |
| `docs/c4/` | C4 structural diagrams (PlantUML): `platform/` holds the canonical C1+C2 and the naming registry; feature C3/C4 files per spec | Naming registry is the canonical element-name authority; feature diagrams reuse its aliases verbatim |
| `docs/mermaid/` | Mermaid behavior/relationship diagrams, one file per feature spec | Regenerated from spec.md+plan.md when a spec changes |
| `fixtures/` | Reference test schemas (PRD acceptance harness): `acme.sql` (small; 4 schemas, full FR-002 entity coverage), plus the suite owned by tasks — medium, large (~200 tables, from the reverse-engineering generator), RLS-heavy | Conventions: one self-contained `.sql` per fixture; generated fixtures commit both generator and output, regenerated deterministically. Apply to a fresh database (local: `acme` in the `db` container, read-only MCP `postgres-acme`); never edit a live copy in place, edit the fixture |
| `scripts/` | Repo tooling: `check-docs.sh` (docs lint), `check-deps-currency.sh` (dependency currency), `hooks/pre-push` (mirrors CI gates 2/3/5/5a plus the fast test loop) | Run `scripts/check-docs.sh --full` before committing any documentation change (CI.md gate 5a; amendment protocol); run `scripts/install-git-hooks.sh` once per clone to install `hooks/pre-push` |
| `plans/` | Global-methodology plan files (if any) | Superseded by `specs/` for feature work |
| `tmp/` | Session-local scratch (gitignored) | Never commit |

## SDD authority model

- **PRD** owns product intent (problem, goals, functional requirements).
- **ADRs** own architectural decisions. Current set: ADR-001…013 (Rust; Qt via cxx-qt; tactical DDD + hexagonal; Secret Service; QML; tokio-postgres runtime; JSON model-file format; pg_catalog-only introspection; in-house diff/DDL engine; in-house layout engine; snapshot undo; Fluent i18n catalogs; Wayland-only Qt 6.5+ baseline). Deferred, author only when blocking: packaging/CI toolchain ADR (runner and packaging pipeline choice).
- **Documentation queue** (future specs, authored before the work they own starts): `packaging` — owns the PRD packaging acceptance criterion (.deb/.rpm/Flatpak artifacts, `.desktop` file, icon, AppStream metadata, versioning, packaging smoke tests) and the end-to-end Flatpak validation deferred by connection-management.
- **Specs** own per-feature behavior, plan, and tasks. They cite ADRs/PRD and reference reference-docs; they never invent architecture or redefine shapes.
- **Reference docs** own file/data shapes. **Standards** own cross-cutting conventions.

## Documents lifecycle

1. Feature specs are authored via the active track's `spec` skill (`$spec` in Codex) (user-invoked only): Phase 0 context map → WHAT → acceptance criteria → functional requirements → backing decisions → `spec.md` → approach → touchpoints/contracts/data → test strategy → `plan.md` → ordered tasks → `tasks.md`. Every stage is presented as a draft and approved by the operator before writing.
2. ADRs are authored via the active track's `adr` skill (`$adr` in Codex). The PRD (`docs/prd.md`) is already authored; amend it directly when product intent changes.
3. Document bodies are atemporal: no dates, no change history, no "FIXED/PATCHED" traces.
4. **Amendment protocol (post-READY):** any change to a spec, ADR, PRD, reference doc, or standard after the corpus is READY runs, in the same work stage: (a) the docs lint (`scripts/check-docs.sh --full`); (b) regeneration of the affected feature's C4/Mermaid diagrams when the change touches behavior or structure; (c) the traceability matrix (`docs/traceability.md`) if FR/criterion/task mapping moved; (d) the AGENTS.md keep-current rule. A spec change without its diagram/traceability sync is an incomplete stage and must not be committed.

## Implementation phase (only after the corpus is 100% complete and the operator orders it)

- Feature execution order (operator-defined; dependency-driven):
  1. `connection-management` — bootstraps the workspace, tracing scaffolding, app-config adapter, session port
  2. `i18n` — translation infrastructure before the UI surface grows; every subsequent surface uses catalog keys from day one
  3. `undo-history` — the generic ADR-011 snapshot service, built before every consumer of undo
  4. `reverse-engineering` — domain model, introspection, workspace shell
  5. `diagram-layout` — canvas, placement, routing over the imported model; registers the layout-data section of `docs/reference/model-files.md`
  6. `project-save-load` — durable projects; completes `docs/reference/model-files.md` that later features cite
  7. `model-editing`
  8. `ddl-generation`
  9. `live-sync`
  10. `data-browsing`
  11. `theming` — final styling pass over all existing surfaces
- Execute each feature's `tasks.md` in order; each task is one commit / one red-green-refactor cycle (TDD).
- Rust code follows `docs/standards/RUST.md`; bridge code follows `docs/standards/CXX-QT.md`; QML follows `docs/standards/QT-QML.md`; logging/error conventions follow `docs/standards/logging-errors.md`.
- Workspace layout planned by the specs — canonical crate map: `crates/core` (pure domain), `crates/adapter-pg` (PostgreSQL: introspection, DDL apply, browsing), `crates/adapter-fs` (JSON project-directory storage), `crates/adapter-secrets` (Secret Service / portal), `crates/adapter-config` (app-level XDG config), `crates/ui` (cxx-qt + QML), `crates/app` (binary, over its own `bootstrap` library seam — `specs/reverse-engineering/tasks.md` task 23). These names are authoritative; specs and diagrams use them verbatim.
- Production code merging to main goes through the cascade 3-stage review defined in this file's IDE tooling roots and the active track's agent briefs; documentation does not.

## Session workflow

Every session starts by running exactly these four checks, in order, before touching anything:

1. Read this file (`AGENTS.md`), in full.
2. `git log --oneline -20` — the most recent completed work stages (one commit per completed task, rule 5).
3. Walk this file's own "Feature execution order" (Implementation phase, above) one feature at a time, running `grep -n "^- \[" specs/<slug>/tasks.md` on each. The first feature that has any unchecked line is the **current feature**; the first unchecked line inside it is the **next task**. (Every other feature before it in the order is fully checked; every feature after it is untouched.)
4. `git status --short` and `git diff AGENTS.md` — any uncommitted change, especially to this file, is an open decision that needs the operator's ruling before anything else proceeds.

That is the complete resume procedure. It takes seconds, it is exact (it reads the same commits and checkboxes that recorded the real work, nothing else), and it needs nothing beyond a plain checkout of this repository — no session notes, no prose summary, no file written by a previous session for a future one to read. A task's own ticked checkbox plus its commit (step 2 and 3 above) is already the entire durable record of that task; there is nothing further to produce when a task finishes, and nothing further to consult when a session begins.

`AGENTS.md` must always be kept up to date: whenever a change makes it stale (moved files, new standards, new rules), update it in the same work unit. Keeping it current is standing-approved by the operator.

PostgreSQL for tests/inspection runs in the local Docker container `db`; there is no host psql. Always `docker exec -u postgres db psql -d <dbname>`.

## Operator decisions

A question the coordinating session cannot settle from this corpus, the code, or
a ruling the operator has already given is an **operator decision**. This section
is its only home: no other document restates the rule, and no agent memory is an
authority over it.

**The gate.** Verify the CAUSE and the REMEDY at source — both, and by something
other than the pass that produced them. Then grade the change with one word:
`low`, `minor`, `moderate`, `major`, `critical`. The grade weighs the change
whole, what it costs to make and how far it reaches. **At `moderate` or below,
execute the recommendation and report it as done.** Above `moderate`, it is the
operator's.

**Four things are the operator's at every grade**: a substantive amendment to
this file, presented as the exact diff, one at a time; money; product behavior he
has not already decided; and the security surface. A red gate is reported as it
stands — never forced, and never edited past.

**The record is the same either way.** An operator decision is written as six
fields, whether it asks or reports: the decision; how things stand; why they
stand that way; the recommendation, KEEP or CHANGE, with exactly what changes;
the grade; and where the cause and the remedy were verified. An unverified
recommendation is not presented — it is verified first.

**Every decision is written down**, so that it can be read back later without
reconstructing it. A decision that changes something is recorded in the commit
that carries the change. A decision that changes nothing — a KEEP, a deferral, a
finding left unscheduled — is recorded as an entry in `docs/decisions.md`
carrying the same six fields, and the documentation commit that lands that entry
carries the record too. The grade decides WHO decides, never WHETHER it is
written down.
