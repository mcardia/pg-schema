# C4 naming registry — pg-schema (platform)

Canonical element names for the platform C1/C2 model. Feature-scope C3 diagrams
MUST reuse these `alias` and `label` values verbatim for every system, container,
person, or external system a component talks to. Never coin a new alias for an
element already listed here. If a feature needs a container that is absent, add a
row here during a platform run rather than inventing a divergent name in a feature
diagram.

## Actors and system

| alias | label | kind | technology | description |
|---|---|---|---|---|
| user | User | Person | — | DBA or backend developer modeling PostgreSQL schemas |
| contributors | Translation Contributors | Person_Ext | — | Humans or AIs authoring and editing .ftl language catalog files (supported input per ADR-012) |
| pgschema | pg-schema | System | — | Native Linux desktop app to reverse-engineer, edit, diagram and sync PostgreSQL 14-17 schemas |

## Containers (inside pg-schema)

| alias | label | kind | technology | description |
|---|---|---|---|---|
| app | App | Container | Rust (crates/app) | Process entry and composition root; wires UI, core and adapters; owns the background tokio runtime |
| ui | UI | Container | Rust, cxx-qt, Qt Quick/QML (crates/ui) | QML presentation, structured editors and the custom diagram canvas; exposes Rust types as QML properties/invokables |
| core | Domain Core | Container | Pure Rust (crates/core) | Schema model, diff/DDL engine, layout and orthogonal-routing engine, snapshot undo/redo; defines the ports |
| pgadapter | PostgreSQL Adapter | Container | Rust, tokio-postgres, rustls (crates/adapter-pg) | Catalog introspection, DDL apply and data browsing on background worker threads, with cancellation |
| secretsadapter | Secret Storage Adapter | Container | Rust, oo7 (crates/adapter-secrets) | Stores and reads connection credentials via Secret Service or the Flatpak Secret portal |
| storageadapter | Project Storage Adapter | Container | Rust, serde_json (crates/adapter-fs) | Canonical, schema-validated read/write of the JSON project directory with atomic saves |
| configadapter | App Config Adapter | Container | Rust, serde_json (crates/adapter-config) | Persists app-level state (connection metadata, theme override, recent projects) to the XDG config directory |

## External systems

| alias | label | kind | technology | description |
|---|---|---|---|---|
| postgres | PostgreSQL Server | System_Ext | — | PostgreSQL 14-17 database reached over TCP/TLS |
| secretservice | OS Secret Service | System_Ext | — | Desktop keyring (GNOME Keyring / KWallet) or Flatpak Secret portal |
| portal | XDG Desktop Portal | System_Ext | — | System color-scheme preference and native file dialogs |
| filesystem | Project Directory | System_Ext | — | Local directory of JSON model, layout and manifest files |
| configdir | App Config Directory | System_Ext | — | XDG config directory (~/.config/pg-schema/) for app-level state, distinct from the project directory |
| catalogdir | User Catalog Directory | System_Ext | — | XDG data directory (~/.local/share/pg-schema/catalogs/) for drop-in .ftl language catalogs, distinct from configdir and the project directory |
| externaleditors | External Project Editors | System_Ext | — | Humans, AI assistants or MCP tooling editing the JSON project files |

## Notes for feature-scope C3 authors

- `crates/adapter-*` names in the technology column are the planned workspace
  layout from `AGENTS.md`; treat the crate mapping as canonical.
- The `core` container defines the ports; driven adapters (`pgadapter`,
  `secretsadapter`, `storageadapter`, `configadapter`) implement them. Depict a
  C3 component's outbound calls to those aliases, not to a re-invented container.
- `configadapter` persists app-level state to `configdir` (the XDG config
  directory), which is separate from `filesystem` (the per-project directory).
  The connection-management and theming C3s already use these aliases verbatim.
- The `ui` container resolves UI text from Fluent `.ftl` catalogs (ADR-012) and
  loads user drop-in catalogs from `catalogdir` (the XDG data directory), which is
  distinct from both `configdir` and `filesystem`. Bundled catalogs shipped with
  the app are internal to the app and are not modeled as an external.
- `contributors` (Person_Ext) author `.ftl` catalog files; keep this distinct from
  `externaleditors`, who edit JSON project files. The i18n C3 uses both aliases verbatim.
- The `ui` container is the driving/primary adapter (cxx-qt + QML). It also owns
  the direct interaction with `portal` (color-scheme, file dialogs) that Qt provides.
- Kind `Person` is used for `user`; the C4 macro is `Person(...)`, not `System(...)`.
