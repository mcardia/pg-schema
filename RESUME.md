# RESUME — pg-schema

## Cardinal rule

**Code only after 100% of the documentation is concluded.** Any "continue" during SDD authoring means: author the next document. Implementation starts only on an explicit operator order once all docs are done. SDD outputs are Markdown only (no JSON exports).

## Project

pg-schema: native Linux desktop app (Rust + Qt/QML) for visualizing and editing PostgreSQL 14+ databases. No code exists yet — by design; we are in the documentation phase of Spec-Driven Development.

## State of the corpus (all committed in `145df71`)

- `docs/prd.md` — PRD, 9 functional requirements (FR-001…FR-009).
- `docs/adr/adr-001…011` — all Accepted: Rust; Qt open-source via cxx-qt; tactical DDD + hexagonal; Secret Service + Flatpak portal; Qt Quick/QML; tokio-postgres background runtime; JSON project-file format (AI/MCP-friendly); pg_catalog-only introspection; in-house diff/DDL engine; in-house layout/orthogonal-routing engine (user layout-mode flag); snapshot undo with reset-on-sync.
- `specs/connection-management/` — spec + plan + tasks complete (FR-001); all 21 tasks unexecuted `[ ]`.
- Deferred ADRs (author only when blocking): packaging/CI toolchain; Qt version baseline.

## Where we stopped

Mid-interview in `/sdd-generators:spec` for **FR-002 — Reverse engineering**: WHAT and context map done; **9 draft acceptance criteria are awaiting operator approval** (full draft preserved in `tmp/handoff.md`; if `tmp/` is absent, re-derive from `docs/prd.md` FR-002 + ADR-008 and re-present).

## Remaining documentation queue

FR-002 (in progress) → FR-003 diagram/layout → FR-004 layout persistence → FR-005 model editing → FR-006 DDL generation → FR-007 live sync → FR-008 data browsing → FR-009 theming → project save/load spec (carved out of FR-002's boundary).

## Detail

Full session detail, exact resume point, episode log (including the reverted implementation commits recoverable via reflog), and open decisions: `tmp/handoff.md` (local, gitignored).
