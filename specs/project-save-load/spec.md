---
title: Project save/load
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Project save/load

## Summary

The user saves the current model and layout as a pg-schema project — a directory of canonical, schema-validated JSON files per ADR-007 — and loads such a directory back into an identical working state; saves are atomic, externally edited files are a supported input, and unsaved changes are tracked and protected.

---

## Actors and scope

Actors
- User saving and reopening projects
- External editors of project files (humans, AIs, MCP tooling) — supported producers of input per ADR-007

In scope
- Save, save-as, and load of a project directory (manifest, one model file per database schema, separate layout file)
- Atomic multi-file saves: a crash or kill mid-save never corrupts the previously saved state
- Canonical serialization: zero-diff resaves, minimal diffs per change (model edit touches one model file; layout move touches only the layout file)
- Strict validated loading with precise, actionable errors (file + JSON path), tolerant of unknown fields per the versioning policy
- Unsaved-changes tracking, close protection, and a recent-projects list
- Authoring of the format reference and JSON Schemas in `docs/reference/` (ADR-007 follow-up; registered by the plan)

Non-goals
- Defining the file format itself — ADR-007 owns the decision; `docs/reference/model-files.md` owns the field-by-field shape
- Storing connections or credentials in project files (forbidden by ADR-007/ADR-004; projects reference connections by name)
- Persisting undo history (session-only per ADR-011)
- Project archives/single-file export, cloud storage, or collaboration
- An MCP server over the format (future product per ADR-007)

---

## Acceptance criteria

- Given a loaded model with layout, when the user saves, then the project directory contains a manifest, one model file per database schema, and a layout file — all pretty-printed canonical JSON, each carrying a `formatVersion`, using PostgreSQL vocabulary (ADR-007 rules).
- Given a just-saved project, when the user saves again without changes, then every file is byte-identical (zero git diff).
- Given an edit to one schema, when the user saves, then only that schema's model file (and the manifest, if applicable) changes; given only table moves, then only the layout file changes.
- Given a save interrupted at any point (crash, kill), then the previously saved project state remains fully loadable once the project directory is writable so that recovery can run — never a corrupt or half-written project.
- Given a saved project, when it is loaded, then the resulting model and layout equal the saved state exactly (save → load round-trip).
- Given a file that violates the published schema or semantic rules, when the project loads, then loading is refused with an actionable error naming the file and the JSON path to the offending field — never a crash, never a partially loaded project.
- Given a file containing unknown fields (written by a newer version or external tool), when the project loads, then unknown fields are tolerated per the versioning policy and survive the next save where the policy says so.
- Given a project file validly edited outside the app, when the project loads, then the external change is honored like any other state — external edits are a supported input.
- Given unsaved changes, then the workspace indicates it visibly, and closing the project or app prompts save / discard / cancel.
- Given previously opened projects, then a recent-projects list opens any of them directly; a missing or moved directory produces a clear message with the option to remove the entry.
- Given any project directory, then no connection host details or credentials appear in any file — a project references a connection by name only (verifiable by inspection).
- Given a 200-table model on local storage, then save completes in under 1 s and load in under 2 s, with the UI responsive throughout (background I/O, ADR-006 runtime).

---

## Functional requirements

### Save and save-as
Save writes the current model and layout to the project's directory; save-as targets a new directory and repoints the project to it. First-time save behaves as save-as.

**Exceptions**
- Target directory not writable or out of space: specific error, no partial write left behind.
- Save-as onto an existing non-empty directory requires explicit confirmation.

### Atomic multi-file write protocol
Each file is written via temp-file-plus-rename; files are written in dependency order with the manifest last as the commit point, so an interrupted save leaves the previous consistent state in place.

**Exceptions**
- A failure at any step aborts the save, cleans up temp files, and reports which step failed; the directory remains in its prior state.

### Canonical serialization
Serialization follows ADR-007's canonical rules — stable key ordering, fixed indentation, deterministic array ordering — so any writer (app, human, AI) produces minimal diffs and resaves are byte-identical.

**Exceptions**
- None — canonical output is unconditional.

### Strict validated loading
Loading validates every file against its published JSON Schema and the semantic rules (cross-references resolve, identities unique) before any state is replaced; only a fully valid project becomes the working state.

**Exceptions**
- Schema or semantic failure: refusal with file + JSON path + reason; the currently open project (if any) stays untouched.
- Unknown `formatVersion` newer than supported: refusal with a clear version message.

### Format versioning policy
Files carry `formatVersion`; readers are tolerant of unknown fields and strict on known fields; format evolution is additive, with breaking changes requiring a version bump and migration support — the policy text lives in the reference doc.

**Exceptions**
- Older supported versions load and are migrated forward on the next save, reported to the user.

### Unsaved-changes tracking
Dirty state derives from comparing the current model+layout version against the last-saved version (ADR-011 versions make this a pointer comparison); the indicator clears on save.

**Exceptions**
- Undo back to the exact last-saved version clears the dirty state.

### Recent projects
The app maintains a recent-projects list (paths only) in the app-level config area, shown on the pre-import empty state and in the workspace shell's Project menu (entries registered per the reverse-engineering spec's shell section).

**Exceptions**
- Missing/moved directories are flagged in the list with a remove option; a corrupt recent-list file resets to empty with a warning, never a crash.

### Format reference authority
The field-by-field format specification and the JSON Schemas live in `docs/reference/` (`model-files.md` and schema files); this feature authors and maintains them (ADR-007 follow-up). The spec and plan register changes there, never redefine shapes elsewhere.

**Exceptions**
- None — an undocumented field is a defect by definition (ADR-007 rule 1).

---

## Backing decisions and standards

- ADRs: ADR-007 — model/project file format (central authority: directory-of-JSON decision, canonical serialization, strict reader, versioning, atomicity approach); ADR-011 — snapshot versions (dirty-state derivation; undo history never persisted); ADR-003 — hexagonal architecture (serialization pure in the core; file I/O behind a driven adapter); ADR-006 — background runtime (save/load I/O off the UI thread); ADR-004 — credentials never in project files; ADR-005 / ADR-002 — dialogs and indicators in QML via cxx-qt.
- Sibling specs: specs/reverse-engineering/ — produces the models being saved; its task 1 seeds `docs/reference/model-files.md`, which this feature completes with the full format reference and JSON Schemas; specs/diagram-layout/ — layout data saved per its registration in the reference doc; specs/connection-management/ — projects reference connections by name only; recent-projects list shares the app-level config mechanism.
- Standards: docs/standards/RUST.md; docs/standards/CXX-QT.md; docs/standards/QT-QML.md; docs/standards/logging-errors.md.

---

## Open questions

- None — file-shape details are owned by `docs/reference/model-files.md` and the JSON Schemas authored by this feature's tasks.
