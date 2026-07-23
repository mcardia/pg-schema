---
title: Reverse engineering
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Reverse engineering

## Summary

Import an existing PostgreSQL 14–17 database into a complete pg-schema model: the user selects schemas, the app introspects the catalog and builds a valid, saveable model of every entity, with identity-preserving merge on re-import.

---

## Actors and scope

Actors
- User (developer/DBA) with a live connection session established via connection management

In scope
- Schema discovery and selection at import start
- Catalog introspection (pg_catalog only) across PG 14–17
- Extraction of all entity types into the domain model, with cross-references preserved
- Progress reporting and clean cancellation
- Degraded paths: privilege-denied objects, connection loss
- Identity-preserving merge on re-import
- Handoff of the per-schema-organized model to auto-layout and to the workspace (one tab per schema; single entity tree on the left, collapsible per schema)
- The workspace shell: main window, menu bar structure, standard shortcuts, and the pre-import empty state (this spec owns the shell; sibling features register their entries into it)

Non-goals
- Diagram rendering, layout algorithms, and tab/tree visual behavior (owned by the FR-003 spec)
- Project save/load mechanics (owned by specs/project-save-load/ over ADR-007 model files)
- Forward engineering / DDL generation (FR-006) and live sync / drift detection (FR-007)
- Data browsing (FR-008)
- Establishing or managing connections (owned by the connection-management spec)

---

## Acceptance criteria

- Given a live session to a PG 14–17 database, when the user starts an import, then the app lists non-system schemas for selection (all pre-selected by default; system catalogs excluded).
- Given selected schemas, when the import runs, then every entity type present is imported: tables (incl. partitioned tables and partitions), columns, data types (enums, domains, composites), constraints, indexes (incl. partial/expression, operator classes), views, materialized views, functions, procedures, triggers, sequences, extensions (manifest-scoped, tracked separately), and RLS policies — verified against the PRD's reference database with 100% of entities in the model.
- Given a ~200-table database, when the import runs, then it completes in under 30 s (PRD target) with visible progress throughout.
- Given an import in progress, when the user cancels, then it aborts cleanly and any pre-existing model is left untouched.
- Given a privilege revoked on a pg_catalog relation the import needs mid-import, then the import aborts with a clear message and no corrupt/half-populated model.
- Given a connection lost mid-import, then the import aborts with a clear message and no corrupt/half-populated model.
- Given an existing model, when the user re-imports, then changes merge — new objects appear, changed update, dropped are removed, surviving objects keep identity (saved layout positions remain attachable) — no duplicates.
- Given the same reference database on PG 14, 15, 16, 17, then import results are equivalent (ADR-008 version layer).
- Given a completed import, then the model is a valid ADR-007 model (saveable). (Cross-feature: the hand-off to the auto-layout engine is verified once diagram-layout (FR-003) lands.)
- Given a completed import, then the workspace shows one diagram tab per imported schema, with a single entity tree on the left listing the imported objects, collapsible per schema. (Visual rendering of tabs, tree, and diagrams is specced in FR-003.)
- Given app start with no model loaded, then the main window shows the menu bar and a pre-import empty state offering the three entry actions: manage connections, import a database, open a project.
- Given the shell, then the menu bar carries the Project, Edit, and Database menus with the standard shortcuts active for the features present (Ctrl+S save, Ctrl+O open, Ctrl+Q quit; Ctrl+Z / Ctrl+Shift+Z bound by undo-history); entries whose feature has not landed yet are absent, not disabled.

---

## Functional requirements

### Workspace shell
This spec owns the application shell: one main window with a menu bar — **Project** (open, recent projects, save, save as, close project, quit), **Edit** (undo/redo, registered by undo-history), **Database** (connections…, import/reverse engineer, and the entries later features register: generate DDL, sync, drift check) — plus the standard shortcuts (Ctrl+S, Ctrl+O, Ctrl+Q; Ctrl+Z / Ctrl+Shift+Z from undo-history) and the pre-import empty state (guidance plus the three entry actions: manage connections, import, open project). Sibling features register their menu entries and content into this structure; none defines its own shell. Until this feature lands, the connection-management surface (position 1 in the execution order) is the main window's only content; this feature re-hosts it as the Connections dialog behind the Database menu.

**Exceptions**
- A menu entry whose owning feature has not been executed yet simply does not exist — the shell never shows dead entries.

### Schema discovery and selection
On import start, list all non-system schemas of the connected database, all pre-selected; the user can deselect before running.

**Exceptions**
- Zero visible schemas (insufficient privileges): clear message, import blocked.

### Catalog introspection
All metadata is read exclusively from pg_catalog, read-only, through the connection-management session, with a version layer normalizing PG 14–17 differences.

**Exceptions**
- Unsupported server version: import refused with a clear message.

### Entity extraction
Build model objects for the full coverage list of the acceptance criteria, preserving cross-references (foreign keys, trigger→function, index→columns, partition→parent, view dependencies).

**Exceptions**
- An object referencing an entity outside the selected schemas: reference recorded as external, reported as an informational notice.

### Progress and cancellation
The import runs on the background runtime and emits granular progress (per phase and object type); cancel aborts cleanly, leaving any pre-existing model untouched.

**Exceptions**
- Cancel during the final model-commit step: the commit either completes atomically or rolls back — never a partial model.

### Degraded-path handling
A privilege denial on a pg_catalog relation the import needs aborts the import with a clear error and no partial model mutation, the same disposition as connection loss.

**Exceptions**
- Transient errors on individual catalog queries: retried once before being treated as a skip or abort.

### Identity-preserving merge on re-import
New, changed, and dropped objects are reconciled against the existing model; surviving objects keep stable identity so saved layout data stays attachable; no duplicates.

**Exceptions**
- Object renamed in the database: treated as drop + add unless identity can be established (e.g., same OID); ambiguity reported as a notice.

### Model handoff
The result is a valid ADR-007 model organized per schema, saveable, handed to the auto-layout engine and presented as one tab per schema with the single entity tree on the left.

**Exceptions**
- Model validation failure after import: import rejected with diagnostics; the previous model remains active.

---

## Backing decisions and standards

- ADRs: ADR-008 — pg_catalog-only introspection (central authority); ADR-003 — tactical DDD + hexagonal architecture; ADR-006 — tokio-postgres background runtime; ADR-007 — model file format; ADR-010 — in-house layout engine (handoff target); ADR-009 — in-house diff/DDL engine (identity/compare concepts reused by merge; related, not owner).
- Sibling specs: specs/connection-management/ — the import consumes its session/DbGateway port; its UI is re-hosted behind the shell's Database menu. specs/undo-history/ — registers the Edit-menu undo/redo entries and shortcuts. specs/project-save-load/ — registers the Project-menu entries and recents. specs/ddl-generation/ and specs/live-sync/ — register their Database-menu entries.
- Standards: docs/standards/logging-errors.md.

---

## Open questions

- None — project save/load mechanics live in specs/project-save-load/; this spec only guarantees the model is saveable.
