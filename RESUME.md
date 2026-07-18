# RESUME — pg-schema

## Cardinal rule

**Code only after 100% of the documentation is concluded.** Every successfully completed work stage auto-commits (one commit per stage, never batched); anything partial needs explicit approval; no push/tags without order. Full rules: `AGENTS.md` (read first, every session).

## Project

pg-schema: native Linux desktop app (Rust + Qt/QML via cxx-qt, **Wayland-only, Qt 6.5+** — ADR-013) for visualizing and editing PostgreSQL 14–17 databases. Zero code exists — by design; documentation phase of Spec-Driven Development.

## State of the corpus

- PRD FR-001…FR-010; ADR-001…013 (all Accepted; 013 = Wayland-only/Qt 6.5+ baseline).
- 11 spec sets under `specs/` (connection-management, i18n, undo-history, reverse-engineering, diagram-layout, project-save-load, model-editing, ddl-generation, live-sync, data-browsing, theming — the AGENTS.md execution order) — all tasks unexecuted.
- Standards: `docs/standards/{RUST,CXX-QT,QT-QML,TESTING,logging-errors,AI-MODELS,CI}.md`.
- Diagrams: `docs/c4/` (platform C1/C2 + naming registry + per-feature C3/C4), `docs/mermaid/` (per-feature).
- `docs/development-environment.md` — machine passes its own checklist; `fixtures/acme.sql` applied to local `acme` DB (MCP `postgres-acme`).
- Model strategy: `docs/standards/AI-MODELS.md` (Sonnet 5 default executor, Opus 4.8 high-risk surfaces, Fable 5 orchestration).

## Where we stopped

The readiness audit's fix plan (`plans/plan-readiness-fixes.md`) is **fully executed** — all 11 steps, one commit each (crate-name unification, ADR-013 + X11 purge, undo-history spec set, execution-order fix, workspace shell, i18n retrofit/interim policy, acceptance harness, CI.md + packaging queue, app-config.md, staleness sweep, quality pass). A fresh verification agent confirmed all 11 steps at source and flagged 3 residual sync gaps: undo-history diagram corpus missing, reverse-engineering diagrams predating the workspace-shell section, and this file (now refreshed). Diagram generators were dispatched to close the first two.

## Single next step

Confirm the regenerated/new diagram files (undo-history C3/C4 + Mermaid; reverse-engineering C3/C4 + Mermaid), commit them as a stage, then re-run the verification agent. On READY: implementation starts only on explicit operator order, with `connection-management` task 1 per the AGENTS.md execution order and AI-MODELS.md.

## Detail

Meticulous session detail: `tmp/handoff.md` (local, gitignored).
