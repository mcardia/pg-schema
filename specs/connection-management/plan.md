---
title: Connection management — Plan
audience: [engineering, AI agents]
---

# Plan: Connection management

## Technical approach

This feature bootstraps the workspace in the hexagonal shape mandated by ADR-003 and builds the first complete vertical slice through it.

The domain core (`core` crate, pure Rust, no I/O) owns the `ConnectionDefinition` aggregate — newtype-validated fields (name, host, port, database, user, TLS options) — plus the in-memory definitions collection with name-uniqueness enforcement. The core defines three ports as traits: `SecretStore` (store/retrieve/delete a secret keyed by definition id), `DefinitionStore` (load/save the definitions collection), and `DbGateway` (test-connection, open-session, cancel; results as domain types including the categorized failure enum: network-unreachable, auth-failed, tls-failed, unsupported-version).

Three adapters implement the ports. The secrets adapter uses `oo7`, which transparently selects the Secret Service D-Bus path or the Flatpak Secret portal (ADR-004); its absence at runtime surfaces as a domain-visible "no persistent secret store" state driving the degradation notice. The config-store adapter persists definitions as canonical JSON in the XDG config directory (`~/.config/pg-schema/connections.json`), written atomically via temp-file-plus-rename, with schema validation on load and backup-on-corruption (ADR-007's serialization rules applied to app config by the same standard). The db adapter wraps `tokio-postgres` with `rustls` on the dedicated background tokio runtime (ADR-006); every operation returns a cancellation handle; server version is read on connect and gated at 14.

The UI (ADR-005) is a QML connection manager — list, editor form, test button with progress/cancel, connect/disconnect state, degradation notice — bound to a `cxx-qt` bridge object that exposes the definition list as a model and operations as invokables; results cross back via queued signals. All logic stays in Rust; QML is declarative only.

A live session opened here is registered in an app-level session registry (core) that later features (import, sync, browse) consume through the `DbGateway` port — this feature owns the registry's first version.

---

## Touchpoints

Bounded contexts / modules / files to touch
- `Cargo.toml` — workspace root (new)
- `crates/core/` — domain: `connection/` (definition, validation, failure enum), `ports/` (SecretStore, DefinitionStore, DbGateway), `credentials/` (lifecycle service mediating definitions collection and secret store), session registry (new)
- `crates/adapter-secrets/` — oo7-based SecretStore (new)
- `crates/adapter-config/` — JSON DefinitionStore, atomic writes, validation (new)
- `crates/adapter-pg/` — tokio-postgres DbGateway, runtime, cancellation, TLS (new)
- `crates/ui/` — cxx-qt bridge + QML (`ConnectionManager.qml`, editor form) (new)
- `crates/app/` — binary: wiring, runtime startup (new)
- `docs/reference/app-config.md` + JSON Schema — the app-level config area reference; this feature defines the connection-definitions section, later features register theirs (new)
- `docs/standards/logging-errors.md` — already authored; task 2 wires the `tracing` scaffolding it defines
- `README.md` — feature summary update

---

## Contracts to honor

- API contract: none — desktop feature, no wire API.
- Reference docs (schema): `docs/reference/app-config.md` — the definitions-file shape and its JSON Schema are **defined there** (authored as a task of this feature), referenced here; the same doc later receives the theme-override, language-override, and recent-projects sections from their owning features.
- Other contracts: PostgreSQL server compatibility 14–17 (PRD); Secret Service / Secret portal semantics (ADR-004); ADR-007 canonical-JSON rules applied to the definitions file.

---

## Data changes

Schema changes needed, registered against the reference docs (defined there, not here)
- New reference doc `docs/reference/app-config.md`: definitions-file format (`formatVersion`, definitions array — metadata only, no secrets) with JSON Schema; structured so later features append their app-level config sections.
- No project-file changes: ADR-007 boundary — connections never appear in project directories.
- No database schema changes: the feature only reads `SELECT version()`.

---

## Test strategy

| Layer | Test type | Proves |
|---|---|---|
| core | Unit (TDD, pure) | Validation, duplicate-name rejection, failure-enum mapping, session registry — criteria 1 (categorization logic), 4 (list semantics) |
| core | Unit with fake `SecretStore` | Credential lifecycle on save/edit/duplicate/delete; degradation state — criteria 4, 5 |
| adapter-config | Unit (tempdir) | Atomic write, corrupt-file backup and recovery, no-secret-in-file invariant — criteria 2 (file inspection), FR persistence exceptions |
| adapter-pg | Integration (containerized PG 14–17) | Test/connect/version-gate/TLS success and each failure category; cancellation mid-attempt — criteria 1, 6, 7, 8 |
| adapter-secrets | Integration (D-Bus session with test keyring; CI-optional) | Real Secret Service round-trip — criterion 2 |
| ui | Manual validation (KDE + GNOME, Wayland) | Dialogs, state changes, degradation notice — criteria 3, 5, 7 (the Flatpak portal path is validated end-to-end when packaging lands) |
| app | Unit (tempdir injection + thread-local subscriber; the real `try_init()` exercised by exactly one test) | `tracing` scaffolding wiring (task 2): `EnvFilter` defaults/override, rotating file appender creates and writes its directory, panic hook logs and delegates — the PRD observability target via `docs/standards/logging-errors.md`, not a spec-specific acceptance criterion |
