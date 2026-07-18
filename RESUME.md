# RESUME — pg-schema

## Cardinal rule

**Code only after 100% of the documentation is concluded.** Every successfully completed work stage auto-commits (one commit per stage, never batched); anything partial needs explicit approval; no push/tags without order. Full rules: `AGENTS.md` (read first, every session).

## Project

pg-schema: native Linux desktop app (Rust + Qt/QML via cxx-qt, **Wayland-only, Qt 6.5+**) for visualizing and editing PostgreSQL 14–17 databases. Zero code exists — by design; documentation phase of Spec-Driven Development.

## State of the corpus

- PRD FR-001…FR-010; ADR-001…012 (all Accepted; ADR-012 = Fluent i18n, operator-delegated choice).
- 10 spec sets under `specs/` (connection-management, reverse-engineering, diagram-layout, model-editing, ddl-generation, live-sync, data-browsing, theming, i18n, project-save-load) — all tasks unexecuted.
- Standards: `docs/standards/{RUST,CXX-QT,QT-QML,TESTING,logging-errors,AI-MODELS}.md`.
- Diagrams: `docs/c4/` (platform C1/C2 + naming registry + per-feature C3/C4), `docs/mermaid/` (per-feature).
- `docs/development-environment.md` — machine passes its own checklist (Rust, Qt 6.11 devel, cargo-nextest/insta/llvm-cov, postgres:14–17 images pulled).
- `fixtures/acme.sql` — small reference schema, applied to local `acme` DB (`db` container); MCP `postgres-acme` registered (active after session restart).
- Execution order + model strategy: AGENTS.md implementation section + `docs/standards/AI-MODELS.md` (Sonnet 5 default executor, Opus 4.8 for high-risk surfaces, Fable 5 orchestration).

## Where we stopped

Two impartial Fable 5 audit agents reviewed the whole corpus (consistency + completeness). Both returned **NOT READY**; the session cross-verified their claims at source and accepted the verdict. The validated findings and the ordered fix plan are in **`plans/plan-readiness-fixes.md`** (3 blockers: crate-name incoherence, X11 contradiction, unowned ADR-011 snapshot service; 8 majors; minors; 11 execution steps).

## Single next step

Execute `plans/plan-readiness-fixes.md` step 1 (crate-name unification), on operator order. Steps are documentation-only, one commit each. After step 10, re-verify with a fresh agent before declaring the corpus READY. Implementation of feature code starts only after that and on explicit operator order.

## Detail

Meticulous session detail: `tmp/handoff.md` (local, gitignored).
