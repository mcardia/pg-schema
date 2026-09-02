# pg-schema

pg-schema is a native Linux desktop application for visualizing and editing PostgreSQL databases — exclusively PostgreSQL, versions 14 through 17. Built for DBAs and backend developers, it reverse-engineers an existing database into a readable, automatically laid-out diagram with right-angle connectors, lets you edit every PostgreSQL entity type — including row-level security policies — without writing SQL, generates DDL, and synchronizes changes back to a live database with drift detection. It runs on KDE and GNOME under Wayland and follows the desktop's dark or light theme.

---

## Project status

The product's full specification is complete: goals, architecture decisions, and per-feature design are documented for every planned feature. Implementation proceeds feature by feature, in dependency order.

**Connection management is implemented.** Users can:

- Create, edit, duplicate, and delete named PostgreSQL connection definitions (host, port, database, user, TLS options)
- Test a connection before saving, with a specific, actionable message for network failures, authentication failures, TLS/certificate problems, and unsupported server versions (below 14)
- Store connection passwords through the operating system's secure keyring (GNOME Keyring, KWallet, or the Flatpak Secret portal) — never in plain text; if no keyring is available, credentials are kept for the current session only, with a clear notice
- Open and close a live database connection, cancellable at any point while connecting
- Rely on connection definitions persisting across restarts in the app's own configuration area, kept separate from project files; a damaged configuration file is recovered automatically, with a warning, instead of losing the list or crashing

**The interface speaks the system language, with pt-BR shipped as a complete
translation.** On startup, the app follows the KDE/GNOME desktop's language
setting automatically; users can also pick a specific language — or "system"
— in Settings, and the interface switches instantly, no restart, whether the
change comes from the app's own Settings dialog or from changing the
desktop's language while the app is running. English is always the complete
fallback, so a partial translation never shows a blank or a raw key.
Brazilian Portuguese (pt-BR) ships as a full, community-quality reference
translation. Translators — human or AI — can drop a new language's catalog
file into the app's data directory and it appears in the language picker the
next time the app starts, with no rebuild or reinstall required.

**Reverse engineering is implemented.** Users can:

- Pick a saved, connected database and import its structure through a wizard: every non-system schema is pre-selected and deselectable, progress is visible phase by phase, the import can be cancelled at any point, and a result screen reports the imported schemas together with any external-reference notices and warnings
- Import every PostgreSQL entity type — tables (including partitioned tables and partitions), columns, every data type (enums, domains, composites), constraints and indexes (including partial/expression indexes and operator classes), views, materialized views, functions, procedures, triggers, sequences, extensions (tracked once per database, not per schema), and row-level security policies
- Get identical results whether the target server runs PostgreSQL 14, 15, 16, or 17, and import a database of around 200 tables in well under a second — comfortably inside the PRD's 30-second target
- Trust that a dropped connection or a privilege revoked mid-import aborts cleanly with a clear message, leaving any existing model untouched
- Launch into a main window with a menu bar (Project, Edit, Database) that fills in as each feature lands, and a startup screen offering to manage connections, import a database, or open a recent project — reached well under two seconds after a cold start
- See a completed import laid out as one tab per schema, with a single tree on the left, collapsible per schema, listing every imported object grouped by kind

**Diagram layout is implemented.** Each schema tab renders a real, interactive diagram of that schema's tables:

- Tables are placed automatically by a layout engine that minimizes crossings, connected exclusively by right-angle lines that never cut through a table
- Pan, zoom, and drag tables to rearrange them; connectors re-route live as you drag, and the canvas stays fluid even on very large schemas thanks to progressive rendering
- Two layout modes: *preserve my layout* (the default) keeps your arrangement when the underlying model changes, placing any new tables intelligently around it; *accept automatic changes* lets the engine re-place freely
- Reset a diagram to a fresh automatic layout on demand — confirmation is asked first whenever it would discard an arrangement you made — and undo any individual move or reset
- Missing or corrupted layout data recovers automatically to a fresh automatic layout, with a warning, never a crash
- Two narrow, known limitations: a self-referencing relationship and a relationship that crosses schemas do not currently draw a connector line, though the related tables still appear

**Project save and load is implemented.** Users can:

- Save the current model and diagram layout as a project directory of pretty-printed JSON — one model file per database schema, a separate layout file, and a manifest — and open that directory back into the same working state, including table positions
- Save As into a new folder; the first save asks where to put the project; saving into a folder that already has files asks for confirmation first
- See unsaved changes in the window title, and get a Save / Discard / Cancel prompt when closing the project or quitting the app
- Reopen recent projects from the Project menu or the startup screen; a folder that has been moved or deleted stays listed and can be removed
- Trust that a crash mid-save leaves the last good project loadable, that a second save with no edits produces no git diff, that an edit to one schema or a table move touches only the files that changed, and that a damaged or invalid file is refused with the file and field named — never a half-loaded project
- Edit the JSON by hand or with an AI: unknown fields survive the next save where the format says so, and no connection host or password is ever written into the project

**Undo history is implemented.** Every diagram change made during an editing session can be undone and redone:

- Ctrl+Z / Ctrl+Shift+Z, and the Edit menu's Undo/Redo entries, step backward and forward through up to 100 recent changes, each one restoring the model and diagram together, consistently
- Making a new change after undoing discards the redo branch, matching standard editor behavior
- Undo and redo are disabled — in the menu and for the shortcuts — whenever there is nothing to undo or redo, or while a sync to the database is in progress
- History is session-local: it starts empty each time a project opens and is cleared on every successful sync back to the database

**Model editing is implemented.** Users can:

- Create, edit, and delete every PostgreSQL entity type — tables, columns, constraints, indexes, views, materialized views, functions, procedures, triggers, sequences, enums, domains, composites, extensions, partitions, and row-level security policies — through structured editors, never by writing SQL
- Create new schemas in the model; each one appears as a new diagram tab and a collapsible section in the entity tree
- Create tables from the diagram canvas; a new table is placed according to the active layout mode, and *preserve my layout* keeps existing user-owned positions
- Work entirely on the in-memory model: edits never contact a database, and the user never writes DDL (bodies of views, functions, and similar objects are entered as SQL/PL text inside the structured editor)
- See each confirmed change reflected immediately in the entity tree and diagram; undo and redo restore the exact previous model and diagram together
- Get a specific, field-level message when a definition is invalid — the editor stays open with the input preserved, and the model is unchanged
- See the impact of a deletion (dependents in the model) before confirming; cancelling changes nothing, and confirming cascades consistently so the model never holds dangling references

**Planned next**, in implementation order:

1. DDL generation from the model
2. Live synchronization to a connected database, with drift detection
3. Read-only, paged data browsing
4. Theming that follows the desktop's dark/light preference, with manual override

---

## Requirements

- A PostgreSQL server, version 14, 15, 16, or 17
- A Linux desktop (KDE or GNOME) running a Wayland session, with Qt 6.5 or later

---

## Building from source

Build the workspace in release mode:

```bash
cargo build --release
```

The compiled application binary is produced under `target/release/`. Building requires a Rust toolchain, a C++ compiler, CMake, and Qt 6.5+ (including its QML modules).

---

## License

Licensed under the GNU General Public License v3.0 (GPL-3.0-only). See `LICENSE`.
