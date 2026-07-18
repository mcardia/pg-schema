# C4 • Code-level analysis - Project save/load

Companion to `project-save-load-c3.puml`. This file records the C4 (Code) sufficiency
assessment for the feature. No PlantUML class diagram is emitted — the reasoning below.

## Verdict

No C4 (Code) diagram is generated. The feature's sources carry no code-level detail:
`plan.md` states the API contract is "none — desktop feature, no wire API", and neither
`spec.md` nor the cited ADRs publish struct layouts, trait method signatures, enum
variants, or field-level types for this feature. The single formal contract named — the
JSON Schemas per ADR-007 — is a data-shape contract owned by `docs/reference/model-files.md`
and the schema files this feature authors, not a code interface. Rendering a class
diagram would require inventing signatures the corpus does not fix, which the
no-fabrication rule forbids.

## Where the code-level detail will live (not yet authored)

- `docs/reference/model-files.md` — field-by-field format reference (manifest, per-schema
  model files, layout file) and the versioning-policy text; authored by this feature's tasks.
- `docs/reference/` JSON Schema files — the published, embedded-at-build-time schemas that
  constrain every serialized field (ADR-007 rule 1).
- `docs/standards/RUST.md`, `docs/standards/CXX-QT.md`, `docs/standards/QT-QML.md` — the
  conventions the eventual `crates/core/project/`, `crates/adapter-storage`, `crates/app`
  and `crates/ui` code will follow.

## Component-to-code mapping (from the C3, for when code is written)

The C3 components map to these planned code locations; signatures are deferred to the
reference docs and standards above:

- Canonical Writer, Project Reader, Schema Validator, Semantic Validator, Version Migrator,
  Dirty-State Tracker, Project Persistence Port → `crates/core/project/` (pure functions
  over strings; the port is a Rust trait per ADR-003 hexagonal boundary).
- Atomic File-Set Writer, Directory Reader → `crates/adapter-storage` (driven adapter
  implementing the persistence port; the atomic temp+fsync+rename protocol).
- Save/Load Service, Recent Projects Store → `crates/app` (background runtime per ADR-006;
  app-level config for the paths-only recent list).
- Project Menu & Dialogs, Dirty Indicator & Close Prompt → `crates/ui` (cxx-qt + QML per
  ADR-005 / ADR-002).

## Re-evaluation trigger

Author a C4 (Code) class diagram once `docs/reference/model-files.md`, the JSON Schemas,
or a persistence-port trait definition fix concrete signatures — at that point the code
level becomes traceable to a source rather than invented.
