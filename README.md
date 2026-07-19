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

**Planned next**, in implementation order:

1. A fully translatable interface that follows the desktop's language setting
2. Undo and redo across editing sessions
3. Reverse-engineering an existing database into a diagrammed model
4. Automatic, congestion-minimized diagram layout
5. Saving and loading projects
6. Visual editing of every PostgreSQL entity type, including row-level security policies
7. DDL generation from the model
8. Live synchronization to a connected database, with drift detection
9. Read-only, paged data browsing
10. Theming that follows the desktop's dark/light preference, with manual override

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
