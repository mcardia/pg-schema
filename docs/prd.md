---
title: PRD — pg-schema PostgreSQL visual schema modeler
audience: [product, engineering, AI agents]
owner: Mario
---

# PRD: pg-schema PostgreSQL visual schema modeler

## Summary

pg-schema is a native Linux desktop application for visualizing and editing PostgreSQL databases — exclusively PostgreSQL, version 14 and later. Inspired by DbSchema and MySQL Workbench, it reverse-engineers an existing database into an intelligent, congestion-minimized diagram with right-angle connectors, lets the user edit every PostgreSQL entity type (including RLS policies), generates DDL, and synchronizes changes back to a live database with drift detection. It ships without a SQL editor in this delivery (not ruled out for future versions) and follows the system dark/light theme on KDE and GNOME.

---

## Context and problem

Target audience
- DBAs
- Backend developers

Key use cases
- Reverse-engineer an existing PostgreSQL database into a readable diagram
- Design and evolve a schema visually, covering all PostgreSQL entity types including RLS
- Generate DDL from the model and apply changes to a live database with drift detection
- Browse table data read-only while exploring a schema

Deployment context
- New product (greenfield); the repository currently contains no code

Prioritized problems
- Existing visual modeling tools are paid and not Linux-native; DbSchema is Java-based and integrates poorly with the Linux desktop (theming, look-and-feel, packaging) — high priority
- pgAdmin and DBeaver have no real visual schema modeler — high priority
- No free, Linux-native, PostgreSQL-focused visual modeling and editing tool exists — high priority

---

## Goals and metrics

| Goal | Metric | Target |
|---|---|---|
| Full-fidelity reverse engineering | Percentage of PostgreSQL 14+ entity types correctly imported from a real database | 100% (hypothesis) |
| Readable diagrams without manual work | Relationship line crossings on a 50-table reference schema versus manual layout | No manual adjustment needed for typical schemas (hypothesis) |
| Native Linux experience | Correct theme and appearance on KDE and GNOME out of the box | 100% — dark/light follows the system (hypothesis) |

---

## Scope

Included
- Reverse engineering of PostgreSQL 14+ databases into a model (all entity types, including RLS)
- Diagram rendering with smart orthogonal layout (right-angle connectors, minimal congestion)
- Layout persistence: user arrangements are respected and intelligently re-aligned on edits
- Model editing for all PostgreSQL entity types, including RLS policies
- Forward engineering: DDL script generation from the model
- Live synchronization: apply model changes to the connected database, with drift detection
- Read-only table data browsing (paged grid, sorting, filtering)
- Dark/light theme, defaulting to the system preference (KDE/GNOME)
- Multi-language interface (i18n): every UI text comes from per-language catalog files, defaulting to the KDE/GNOME system locale, overridable by the user
- Distribution as .deb (Ubuntu family), .rpm (Fedora family), and Flathub

Out of scope
- SQL editor (candidate for future versions)
- Table data editing (browsing is read-only)
- Diagram export to image or PDF
- Multiple diagrams/layouts per project
- Databases other than PostgreSQL; PostgreSQL versions below 14
- Windows and macOS builds
- Team collaboration features (shared models, versioning beyond plain files)

---

## Functional requirements

### FR-001 Connection management
The user creates, tests, saves, and manages connections to PostgreSQL 14+ servers; secrets are never exposed in plain text.

**Main flow**
- User opens the connection manager
- User enters host, port, database, user, password, and TLS options
- User tests the connection and receives success or a specific failure reason
- User saves the connection; the password goes to secure storage, not plain text

**Alternate flows and exceptions**
- Edit, duplicate, or delete an existing saved connection
- Connect immediately without saving

**Expected errors**
- Host unreachable or connection refused — clear network-level message
- Authentication failure — distinguished from network failure
- Server version below 14 — explicit "unsupported version" message

**Priority:** high

---

### FR-002 Reverse engineering
The app imports the full structure of a connected PostgreSQL database into a model: schemas, tables, columns, data types (including enums and domains), constraints, indexes, views, materialized views, functions, procedures, triggers, sequences, extensions, partitioned tables, and RLS policies.

**Main flow**
- User selects a saved connection and starts an import
- User chooses which schemas to include
- Import runs with progress indication
- A model is created and the diagram is generated with automatic layout

**Alternate flows and exceptions**
- Re-import against an existing model refreshes it (merge, not duplicate)
- Privilege denial blocks the affected scope: no visible schemas blocks the import at schema selection, and a catalog-relation privilege revoked mid-import aborts the whole import

**Expected errors**
- Connection lost mid-import — import aborts cleanly, no corrupt model
- Insufficient privileges — import blocked (no visible schemas) or aborted cleanly (catalog access revoked mid-import), no corrupt model

**Priority:** high

---

### FR-003 Diagram rendering with smart orthogonal layout
The model is rendered as a diagram where relationship lines use right angles exclusively and the automatic layout minimizes line crossings and congestion.

**Main flow**
- A model is loaded or created
- Automatic layout computes table positions and orthogonal line routes
- The diagram renders; the user pans and zooms fluidly

**Alternate flows and exceptions**
- User triggers a full re-layout on demand
- Very large schemas render progressively without freezing the UI

**Expected errors**
- Schema too large for a single readable view — the app remains responsive and the user can navigate by pan/zoom

**Priority:** high

---

### FR-004 Layout persistence and re-alignment
Once the user arranges the diagram and saves it, subsequent edits respect the user's positions while intelligently re-routing lines and placing new elements.

**Main flow**
- User moves tables and adjusts the diagram
- User saves; the layout is persisted with the model
- On later edits (new tables, new relations), the app places new elements and re-routes lines intelligently without discarding the user's arrangement

**Alternate flows and exceptions**
- User resets to full automatic layout on demand

**Expected errors**
- Missing or corrupt layout data — fall back to automatic layout with a warning, never a crash

**Priority:** high

---

### FR-005 Model editing
The user creates, modifies, and deletes every PostgreSQL entity type in the model — tables, columns, constraints, indexes, views, functions, triggers, sequences, enums, domains, extensions, partitions, and RLS policies — through structured dialogs and panels, without writing SQL.

**Main flow**
- User selects an entity in the diagram or object tree
- User edits properties in a structured editor
- The model updates and the diagram reflects the change immediately

**Alternate flows and exceptions**
- Create new entities from the diagram or object tree
- Undo/redo of model edits

**Expected errors**
- Invalid definitions (duplicate names, invalid identifiers, contradictory constraints) — validated with a specific message before the model accepts them

**Priority:** high

---

### FR-006 Forward engineering (DDL generation)
The user generates executable DDL scripts from the model, for the whole model or a selection.

**Main flow**
- User requests DDL generation
- The script is generated in dependency-safe order
- User views, copies, or saves the script

**Alternate flows and exceptions**
- Generate a diff script: only the changes between the model and a connected database

**Expected errors**
- Model states not expressible as DDL — listed as warnings alongside the generated script

**Priority:** medium

---

### FR-007 Live synchronization and drift detection
The app applies model changes directly to the connected database after an explicit DDL preview, and detects drift between model and database.

**Main flow**
- User connects the model to a database and requests sync
- The app computes the diff and shows a preview of the exact DDL to be executed
- User confirms; execution is transactional where PostgreSQL allows it
- The app reports the result

**Alternate flows and exceptions**
- Destructive changes (DROP TABLE, DROP COLUMN, lossy type changes) are highlighted and require an extra explicit confirmation
- Drift detection runs when opening a connected model and on user request, not continuously
- User may import detected drift into the model instead of overwriting the database

**Expected errors**
- A failed sync rolls back and leaves the database unchanged
- Permission errors are reported per statement with a clear message

**Priority:** medium

---

### FR-008 Read-only data browsing
The user browses table data in a paged grid with per-column sorting and simple filtering; editing rows is not possible (hypothesis on grid details).

**Main flow**
- User opens a table's data view from the diagram or object tree
- Data loads paged; user sorts by column and applies simple filters

**Alternate flows and exceptions**
- Very large tables are always paginated; no full-table loads

**Expected errors**
- Insufficient SELECT privilege — clear message, no partial/garbled grid

**Priority:** low

---

### FR-009 Theming
The app follows the system dark/light preference on KDE and GNOME by default and allows a manual override.

**Main flow**
- On start, the app detects the system theme preference and applies dark or light accordingly
- When the system preference changes, the app follows it live

**Alternate flows and exceptions**
- User overrides the theme manually (dark, light, or system) in settings

**Expected errors**
- Unknown desktop environment or undetectable preference — default to light with manual override available (hypothesis)

**Priority:** low

---

### FR-010 Internationalization (i18n)
Every user-visible interface text comes from a key defined in a per-language catalog file — never hard-coded; the interface language defaults to the KDE/GNOME system locale and can be overridden by the user in settings.

**Main flow**
- On start, the app detects the system locale and loads the matching language catalog
- All UI surfaces render their text from catalog keys
- The user overrides the language in settings; the interface switches live

**Alternate flows and exceptions**
- A new language is added by shipping or dropping in a new catalog file — no rebuild
- Keys missing from the active language fall back down a defined chain ending at English

**Expected errors**
- Unsupported or undetectable system locale — fall back to English with the manual override available
- Malformed catalog file — reported clearly; the app stays usable via the fallback chain

**Priority:** medium

---

## Non-functional targets

Performance
- Reverse engineering of a 200-table database completes in under 30 s on a typical developer machine (hypothesis)
- Diagram interaction (pan/zoom/drag) stays fluid at 60 fps with up to 100 tables on screen (hypothesis)
- Application cold start under 2 s (hypothesis)

Availability
- Not applicable as a service target (desktop application); the app must remain responsive during long operations — imports and syncs never freeze the UI

Security and authorization
- Connection passwords are never stored in plain text; secrets go through the OS secret service
- TLS connections to PostgreSQL are supported

Observability
- Structured application logs with error detail sufficient for actionable bug reports

Reliability and data integrity
- All DDL applied to a database runs in a transaction where PostgreSQL allows it; a failed sync leaves the database unchanged
- Model files are never corrupted by a crash; saves are atomic

Compatibility
- PostgreSQL 14 and later
- KDE and GNOME desktops, Wayland sessions only

---

## Dependencies

### external: PostgreSQL project
The product depends on the stability and documented behavior of PostgreSQL system catalogs and features across versions 14+; new major PostgreSQL releases require compatibility validation.

### external: Flathub publishing
Flathub's submission and review process must approve the application for the Flatpak channel to be available at launch.

---

## Risks and mitigation

### Covering all PostgreSQL entity types delays the first release
- **Probability:** high
- **Impact:** Long time-to-first-release; the product loses momentum before anyone can use it
- **Mitigation:**
  - Prioritize the entity types that appear in typical schemas first
  - Ship incrementally
- **Contingency plan:** First release covers a documented subset with clear "not yet supported" messaging

### Automatic layout disappoints on complex real-world schemas
- **Probability:** medium
- **Impact:** The core value proposition (readable diagrams without manual work) is undermined
- **Mitigation:**
  - Always preserve full manual layout control
  - Benchmark the layout engine against real schemas throughout development
- **Contingency plan:** Manual layout with alignment aids remains fully usable even where auto-layout falls short

### Live synchronization damages a user database
- **Probability:** low
- **Impact:** Data loss in a user's database; destroyed trust in the product
- **Mitigation:**
  - Mandatory DDL preview before any execution
  - Extra explicit confirmation for destructive operations
  - Transactional apply with rollback on failure
- **Contingency plan:** Prominently recommend backups before sync and document recovery steps

### Flathub publishing delays block the launch
- **Probability:** medium
- **Impact:** The Flatpak channel is unavailable at launch
- **Mitigation:**
  - Submit to Flathub early
  - Keep .deb and .rpm as independent channels
- **Contingency plan:** Launch via GitHub releases first

---

## Acceptance criteria

- Connect to a PostgreSQL 14+ database over TCP with TLS and save the connection; the password is not stored in plain text
- Reverse-engineer a reference database (~200 tables, including RLS policies, views, functions, triggers, sequences, enums, extensions, and partitioned tables) with 100% of entities present in the model
- The generated diagram uses only right-angle connectors and requires no manual adjustment for readability on a 50-table reference schema
- After manually moving tables and saving, subsequent edits re-route lines intelligently without discarding the user's positions
- Every entity type editable in the model round-trips: edit → generated DDL → applied to a scratch database → re-import matches the model
- Sync preview shows the exact DDL before execution; destructive changes require an extra confirmation; a failed sync leaves the database unchanged
- Drift between model and database is detected and listed on open and on demand
- Table data can be browsed read-only with paging, sorting, and filtering
- The app follows the system dark/light theme on both KDE and GNOME (Wayland) and can be overridden manually
- Every user-visible text renders from a language catalog key; the language follows the system locale by default, is switchable by the user live, and falls back to English on missing keys
- Installable packages exist for .deb, .rpm, and Flatpak, each launching successfully on a clean system

---

## Tests and validation

Mandatory test types
- Unit tests for model, diff, and DDL-generation logic
- Integration tests against real containerized PostgreSQL instances (all supported major versions, 14–17) covering reverse engineering, sync, and drift detection, including round-trip tests (model → DDL → database → re-import)
- Layout regression tests: reference schemas with snapshot comparison of routing and crossing metrics
- Manual UI validation on KDE and GNOME, Wayland sessions, dark and light themes
- Packaging smoke tests: install and launch each artifact (.deb, .rpm, Flatpak) on a clean VM or image

Validation strategy
- Development is TDD-first: tests are written before implementation across all layers where practical
- A fixed suite of real-world reference schemas (small, medium, large, RLS-heavy) serves as the product-level acceptance harness for import fidelity and diagram quality
- Destructive-sync scenarios are validated exclusively against disposable scratch databases

---

## Candidate ADRs

Decisions raised during this PRD, authored separately (generator `03-adr`).
The PRD references them; it does not resolve them here.

- Implementation language: Rust — [ADR-001](adr/adr-001-implementation-language-rust.md)
- GUI toolkit selection: Rust-native library vs Qt — [ADR-002](adr/adr-002-gui-toolkit-qt.md)
- Adoption of DDD for domain modeling (where applicable) — [ADR-003](adr/adr-003-tactical-ddd-hexagonal.md)
- Secret storage mechanism for connection credentials (OS secret service integration) — [ADR-004](adr/adr-004-secret-storage-secret-service.md)
- UI internationalization mechanism (key-based catalog files) — [ADR-012](adr/adr-012-i18n-fluent-catalogs.md)
