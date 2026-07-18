---
title: Connection management
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Connection management

## Summary

The user creates, edits, tests, deletes, and saves PostgreSQL connection definitions, and opens a live connection from one; passwords go to the OS keyring (never plain text) and live sessions are exposed to other features through the connection port.

---

## Actors and scope

Actors
- Desktop user (DBA / backend developer)

In scope
- CRUD of named connection definitions (name, host, port, database, user, TLS options)
- Credential storage via Secret Service / Flatpak Secret portal
- Test connection with categorized failure reporting
- Connect / disconnect (live session available to other features)
- App-level persistence of definitions (shared across projects, metadata only)

Non-goals
- SSH tunnels
- Shared/team connection lists
- `.pgpass` import (future convenience, per ADR-004)
- Storing connection definitions or credentials inside project directories (forbidden by ADR-007)

---

## Acceptance criteria

- Given valid host/port/database/user/password, when the user tests the connection, then success is reported; when any element is wrong, then the error distinguishes network-unreachable vs authentication-failure vs unsupported-version (below 14).
- Given a saved connection, then the password is retrievable only via the OS Secret Service (GNOME Keyring / KWallet) — no plain-text occurrence in any file written by the app, verifiable by inspecting the config and project directories.
- (Cross-feature, verified when packaging lands) Given a running Flatpak install, then saving and reading credentials works via the Secret portal path. This feature builds and unit-covers the portal-capable code path (`oo7` selects it transparently); end-to-end validation inside a Flatpak belongs to the packaging spec.
- Given a saved connection, when the user edits, duplicates, or deletes it, then the list reflects the change immediately and the keyring entry follows (updated / copied / removed).
- Given no keyring daemon available, when the user saves a connection, then the connection metadata saves, the password is held for the session only, and the UI states why persistence is off (ADR-004 degradation).
- Given a TLS-required server, when the user enables TLS options, then the connection succeeds via rustls; certificate validation failures produce a specific error.
- Given valid credentials, when the user connects, then a live session opens (visible state change) and is available to other features; when the user disconnects, then it closes cleanly.
- Given a connection attempt in progress, when the user cancels it, then the UI returns to idle without blocking (ADR-006 cancellation).

---

## Functional requirements

### Connection definition CRUD
Create, edit, duplicate, and delete named connection definitions (name, host, port, database, user, TLS options). The list shows all saved definitions.

**Exceptions**
- Duplicate names are rejected with a message.
- Deleting a definition also removes its keyring entry.

### Credential handling
On save, the password goes to the Secret Service (or the Secret portal under Flatpak) keyed to the connection definition; on edit it is updated, on duplicate copied, on delete removed. Password fields never echo plain text; nothing plain-text ever hits disk.

**Exceptions**
- No keyring available — session-only credentials with a visible notice (ADR-004).
- Keyring access denied by the user — save proceeds without the password; the app prompts on connect.

### Test connection
On demand, attempts a real connection plus `SELECT version()`; reports success (with server version) or a categorized failure.

**Exceptions**
- Network unreachable, authentication failure, TLS/certificate failure, and server version below 14 each produce a distinct, actionable message.

### Connect / disconnect (live session)
Opens a live session from a definition, exposed to other features through the connection port (ADR-003/ADR-006); shows connected state; disconnect closes cleanly. Connecting without a stored password prompts for it, with an option to save it to the keyring.

**Exceptions**
- A connection attempt is cancellable at any time (ADR-006).
- A connection dropped mid-session changes state to disconnected with a notice.
- Server version below 14 blocks the session with the unsupported-version message.

### Connection-definition persistence
Definitions (metadata only, never secrets) persist across app restarts in the app-level config area — not in project directories. A project references a connection by name; host details and credentials stay out of shareable project files (ADR-007 boundary).

**Exceptions**
- A corrupt definitions file starts the app with an empty list plus a warning; the corrupt file is backed up; never a crash.

---

## Backing decisions and standards

- ADRs: ADR-003 — tactical DDD and hexagonal architecture; ADR-004 — Secret Service with Flatpak Secret portal; ADR-005 — Qt Quick/QML UI; ADR-006 — tokio-postgres on a background runtime (TLS via rustls, cancellation); ADR-007 — project file format (boundary: connections and credentials never in project files)
- Standards: logging/error-handling conventions — to be authored alongside this feature's plan (`docs/standards/`), flagged as the first standards document

---

## Open questions

- `.pgpass` read-only import as a future convenience (ADR-004 follow-up) — out of this feature.
- SSH tunnel support — future feature, would need its own spec.
- The exact shape of the definitions file is owned by `docs/reference/` (registered by the plan, authored as a task), not decided in this spec.
