---
title: Project save/load — Plan
audience: [engineering, AI agents]
---

# Plan: Project save/load

## Technical approach

Serialization is pure core (`project/` in `crates/core`): a writer maps the model+layout to an in-memory file set (manifest, per-schema model files, layout file) as canonical JSON — stable key ordering, fixed indentation, deterministic array ordering (entities ordered by identity), `formatVersion` stamped, PostgreSQL vocabulary throughout — and a reader maps a file set back, in two validation passes: JSON Schema validation per file (schemas embedded at build time from `docs/reference/`), then semantic validation (cross-references resolve, identities unique) over the assembled whole. Unknown fields are captured and round-tripped per the versioning policy; older supported versions pass through migration functions before assembly. Both directions are pure functions over strings — fully unit-testable, and byte-identical resave falls out of canonicity.

The filesystem adapter (`crates/adapter-fs`) implements the atomic protocol: write every file as `name.tmp` with fsync, rename model and layout files first, manifest rename last as the commit point, temp cleanup on any failure. Load reads the directory and hands the file set to the core reader. The app service runs save/load on the ADR-006 runtime; dirty state is a pointer comparison between the current ADR-011 version and the last-saved version, cleared on save and on undo back to the saved version. Recent projects (paths only) persist via the app-level config mechanism. The UI adds native file dialogs for save-as/open, the dirty indicator, the save/discard/cancel close prompt, and the recent-projects menu with missing-path handling. This feature also completes `docs/reference/model-files.md` (field-by-field format reference, versioning policy text) and authors the published JSON Schemas beside it.

---

## Touchpoints

The atomic adapter retains a private undo journal before replacing any public file. Save and load hold an advisory lock on the project directory and recover pending work first. Recovery restores the complete prior file set unless the staged manifest's filesystem identity proves the manifest-last commit occurred; this also distinguishes byte-identical manifests. Original bytes remain available throughout recovery, making repeated interruption safe. Files and parent directories are fsynced before the journal is retired. The private artifact contract is owned by `docs/reference/model-files.md`; public JSON shapes and canonical paths do not change.

The adapter validates physical storage paths before mutation, refusing symlinks in public or private trees, and creates temporary files exclusively. Recovery refusal preserves artifacts; a secondary rollback error is logged with its path and source while the original save error is returned.

Bounded contexts / modules / files to touch
- `crates/core/` — new `project/` bounded context: canonical writer (file-set output, deterministic ordering), two-pass reader (JSON Schema + semantic validation, path-to-field errors), unknown-field round-trip, version migration functions, dirty-state derivation (ADR-011 version comparison)
- `crates/adapter-fs/` — atomic multi-file write protocol (temp+fsync+rename, manifest-last commit, failure cleanup), directory reading
- `crates/app/` — save/load service on the background runtime; recent-projects handling via the app-level config mechanism; close-protection flow
- `crates/ui/` — native save-as/open dialogs, dirty indicator, save/discard/cancel prompt, recent-projects menu with missing-path handling
- `docs/reference/model-files.md` — completed by this feature: full field-by-field format reference and versioning policy (seeded by reverse-engineering task 1)
- `docs/reference/` JSON Schema files — authored by this feature, embedded at build time
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API (the published JSON Schemas are themselves a public contract per ADR-007).
- Reference docs (schema): `docs/reference/model-files.md` — this feature authors/completes it and the JSON Schemas; all shape details live there, never in this plan.
- Other contracts: ADR-011 version identity (dirty-state pointer comparison); connection-by-name-only boundary (ADR-007/ADR-004 — verified by tests); app-level config mechanism from connection management (recent-projects list); layout-data section of `docs/reference/model-files.md` pre-exists (registered by the diagram-layout spec, which executes before this feature).

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- None to any database.
- `docs/reference/model-files.md` gains the complete format reference (manifest, per-schema model files, layout file, versioning policy) and its JSON Schemas — authored there by this feature's tasks.
- The recent-projects list (paths only) registers its section in `docs/reference/app-config.md` (authored by connection-management).

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| `core` writer | Unit tests: canonical output (byte-identical resave), deterministic ordering, minimal-diff behavior per change class, `formatVersion` stamping, no connection details in output | Criteria 1, 2, 3, 11 |
| `core` reader | Unit tests: save→load round-trip equality; schema violations → file + JSON path errors; semantic violations refused; unknown fields tolerated and round-tripped; newer-version refusal; migration of older versions | Criteria 5, 6, 7, 8 |
| `adapter-pg` (containerized PG 14–17) | Integration: full-fixture import → write → load round trip (`crates/adapter-pg/tests/project_fixture_round_trip_integration.rs`) over `fixtures/*.sql` and a synthetic schema — on PG 14 and PG 17 every non-empty schema selection of each fixture except `large`, which takes 51 selections (full, each single schema, each all-but-one, 24 seeded random); on PG 15 and PG 16 the full selection — with an independent JSON walk of ids and references, loaded-equals-imported, and a byte-identical re-write | Criterion 5 |
| `core` dirty state | Unit tests: version-pointer derivation, cleared on save and on undo-to-saved | Criterion 9 (state side) |
| Adapter-fs | Integration: atomic protocol — interruption injected at every step leaves the prior state loadable; temp cleanup; not-writable errors, including a resave onto an already-saved, now-read-only directory. Disk-full is a documented gap, not a dedicated test: no privilege-free mechanism forces a genuine `ENOSPC` through this write path in this project's environments (`crates/adapter-fs`'s own `SaveProjectError` doc explains why); the error variants that a real `ENOSPC` would surface through (`WriteTemp`, `Fsync`) already exist and are exercised by the not-writable tests, so the failure path is covered even though the specific disk-full trigger is not | Criteria 4, save exceptions |
| App service | Tests: background save/load responsiveness on a 200-table model; recent-projects round-trip, missing-path flagging, corrupt-list reset | Criteria 10, 12 |
| `ui` | Tests: dirty indicator, close prompt (save/discard/cancel), save-as confirmation on non-empty directory, recent menu | Criteria 9, 10 |
| Docs gate | Check: every field serialized by the writer is documented in the reference and covered by a JSON Schema (ADR-007 rule 1) | Criterion 1, format-authority requirement |
