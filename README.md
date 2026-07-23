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
- Launch into a main window with a menu bar (Project, Edit, Database) that fills in as each feature lands, and a startup screen offering to manage connections or import a database — reached well under two seconds after a cold start
- See a completed import laid out as one tab per schema, with a single tree on the left, collapsible per schema, listing every imported object grouped by kind; the diagram canvas itself is a later feature, not yet built

**Planned next**, in implementation order:

1. Undoing and redoing changes made during an editing session
2. Automatic, congestion-minimized diagram layout
3. Saving and loading projects
4. Visual editing of every PostgreSQL entity type, including row-level security policies
5. DDL generation from the model
6. Live synchronization to a connected database, with drift detection
7. Read-only, paged data browsing
8. Theming that follows the desktop's dark/light preference, with manual override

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
