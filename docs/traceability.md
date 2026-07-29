# Traceability matrix

The authoritative mapping from product intent to its owners: every PRD functional requirement and acceptance criterion traces to the spec (and, where useful, the task) that owns it. `scripts/check-docs.sh` checks this file's structural claims; the amendment protocol (AGENTS.md, Documents lifecycle) requires updating it whenever an FR/criterion/task mapping moves.

## Functional requirements → owning spec

| FR | Requirement | Owning spec | Notes |
|---|---|---|---|
| FR-001 | Connection management | `specs/connection-management/` | Session/DbGateway port consumed by all database features |
| FR-002 | Reverse engineering | `specs/reverse-engineering/` | Also owns the workspace shell and the ~200-table fixture generator (task 18) |
| FR-003 | Diagram rendering with smart orthogonal layout | `specs/diagram-layout/` | Also owns the reference-schema suite + threshold calibration (tasks 14–16) |
| FR-004 | Layout persistence and re-alignment | `specs/diagram-layout/` (LayoutStore, re-alignment, layout-data registration) + `specs/project-save-load/` (file round-trip) | Split stated in diagram-layout criterion at spec.md "Cross-feature" marker |
| FR-005 | Model editing | `specs/model-editing/` | Undo mechanics delegated to `specs/undo-history/` (ADR-011) |
| FR-006 | Forward engineering (DDL generation) | `specs/ddl-generation/` | |
| FR-007 | Live synchronization and drift detection | `specs/live-sync/` | |
| FR-008 | Read-only data browsing | `specs/data-browsing/` | |
| FR-009 | Theming | `specs/theming/` | Baseline mechanics backed by ADR-013 |
| FR-010 | Internationalization (i18n) | `specs/i18n/` | Backed by ADR-012; owns the settings dialog |

Specs without their own FR (infrastructure owners):

| Spec | Owns | Backed by |
|---|---|---|
| `specs/undo-history/` | ADR-011 snapshot service: history stack, paired restore, reset-on-sync, change-detection bridge, undo/redo UI triggers | ADR-011 |
| `specs/project-save-load/` | ADR-007 project persistence: canonical serialization, atomic saves, dirty state, recents; completes `docs/reference/model-files.md` | ADR-007 |

## PRD acceptance criteria → owner

| # | PRD acceptance criterion (abridged) | Owner |
|---|---|---|
| 1 | Connect over TCP/TLS, password never plain text | `specs/connection-management/` criteria 1–2 |
| 2 | Reverse-engineer ~200-table reference DB, 100% entities | `specs/reverse-engineering/` criterion 2 + tasks 18–19 |
| 3 | Right-angle-only diagram, readable at 50 tables unadjusted | `specs/diagram-layout/` criteria 1–2 + calibration tasks |
| 4 | Manual moves respected; intelligent re-route after edits | `specs/diagram-layout/` preserve-mode criteria |
| 5 | Every entity type round-trips edit → DDL → DB → re-import | `specs/model-editing/` cross-feature criterion (verified once FR-006/FR-007 exist) + `specs/ddl-generation/` round-trip family (ADR-009) |
| 6 | Sync preview, destructive double-confirm, failed sync leaves DB unchanged | `specs/live-sync/` |
| 7 | Drift detected and listed on open and on demand | `specs/live-sync/` |
| 8 | Read-only browsing with paging, sorting, filtering | `specs/data-browsing/` |
| 9 | System dark/light theme on KDE and GNOME (Wayland), manual override | `specs/theming/` |
| 10 | Every text from a catalog key; system locale, live switch, English fallback | `specs/i18n/` |
| 11 | .deb/.rpm/Flatpak packages launch on a clean system | Future `packaging` spec (AGENTS.md documentation queue) — the only criterion without an authored spec, by explicit deferral |

## Cross-feature criteria registry

Criteria marked "(Cross-feature …)" are built in one feature and verified when the named later feature lands:

| Criterion location | Built by | Verified when |
|---|---|---|
| `specs/connection-management/spec.md` (Flatpak Secret portal) | connection-management (portal-capable path) | packaging lands |
| `specs/reverse-engineering/spec.md` (layout hand-off) | reverse-engineering (valid saveable model) | diagram-layout (FR-003) lands |
| `specs/diagram-layout/spec.md` (layout persists with the model) | diagram-layout (LayoutStore + reference-doc section) | project-save-load lands |
| `specs/model-editing/spec.md` (product-level round-trip) | model-editing (edits) | ddl-generation (FR-006) + live-sync (FR-007) land |

## Non-functional PRD targets → owner

| Target | Owner |
|---|---|
| Import of ~200 tables < 30 s | `specs/reverse-engineering/` task 19 |
| Cold start < 2 s | `specs/reverse-engineering/` task 23 |
| Save < 1 s / load < 2 s at 200 tables | `specs/project-save-load/` criterion + task 12 |
| 60 fps canvas target | `specs/diagram-layout/` (ADR-005) performance tasks |
| Undo memory bounds (5 ms / 200 MB decision thresholds) | `specs/undo-history/` task 4 |
