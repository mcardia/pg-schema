---
title: Connection management — Behavior diagrams
audience: [engineering, AI agents]
---

# Connection management — Behavior diagrams

## Overview

This document collects the behavior and relationship diagrams for the
connection-management feature: creating, editing, testing, connecting, and
persisting PostgreSQL connection definitions while keeping credentials in the OS
keyring. The diagrams cover the domain contracts, the credential and metadata
save path, the categorized test-connection flow, the live-session lifecycle with
cancellation, and the two graceful-degradation paths (missing keyring, corrupt
definitions file). Participant and entity names reuse the platform C4 naming
registry verbatim where an element exists there. Structural (container) views are
out of scope and owned by the C4 generator.

---

## Identified elements

### External flows

- User tests a connection definition; the app opens a real connection and runs
  `SELECT version()`, reporting success or a categorized failure.
- User saves a definition; metadata goes to the app config area and the password
  to the OS Secret Service.
- User connects to open a live session; a missing stored password is prompted for
  and optionally saved to the keyring.
- User cancels an in-progress connection attempt and the UI returns to idle.

### Internal processes

- Duplicate-name rejection over the in-memory definitions collection.
- Categorized failure mapping: network-unreachable, auth-failed, tls-failed,
  unsupported-version.
- Version gate at PostgreSQL 14 on connect.
- Session registry tracking open sessions keyed by definition, exposed to other
  features through the connection port.
- Atomic definitions-file persistence with schema validation and corrupt-file
  backup.

### Behavior variations

- No keyring daemon: session-only credentials plus a persistence-off notice.
- Keyring access denied: definition saved without the password; prompt on connect.
- Connection dropped mid-session: state moves to disconnected with a notice.
- Corrupt definitions file: empty list plus warning, corrupt file backed up.

### Public contracts

- Ports (traits) defined by the Domain Core: `SecretStore`, `DefinitionStore`,
  `DbGateway` (with a cancellation handle).
- Domain types: `ConnectionDefinition`, the `ConnectionFailure` enum, and the
  session registry.

---

## Diagrams

### Domain contracts and ports

This class diagram shows the pure domain types and the three ports the core
defines for its driven adapters. The definitions collection aggregates validated
`ConnectionDefinition` value types and enforces name uniqueness. Credential and
metadata persistence flow through the `SecretStore` and `DefinitionStore` ports,
while live database work flows through `DbGateway`. The `DbGateway` results carry
the categorized `ConnectionFailure`, and the session registry tracks sessions the
gateway opens.

```mermaid
classDiagram
    class ConnectionDefinition {
        +Name name
        +Host host
        +Port port
        +Database database
        +User user
        +TlsOptions tls
    }
    class DefinitionsCollection {
        +add()
        +edit()
        +duplicate()
        +delete()
    }
    class ConnectionFailure {
        <<enumeration>>
        NetworkUnreachable
        AuthFailed
        TlsFailed
        UnsupportedVersion
    }
    class SessionRegistry {
        +register()
        +remove()
        +isConnected()
    }
    class SecretStore {
        <<interface>>
        +store()
        +retrieve()
        +delete()
    }
    class DefinitionStore {
        <<interface>>
        +load()
        +save()
    }
    class DbGateway {
        <<interface>>
        +testConnection()
        +openSession()
        +cancel()
    }

    DefinitionsCollection "1" o-- "many" ConnectionDefinition
    DefinitionsCollection ..> DefinitionStore : persists via
    DefinitionsCollection ..> SecretStore : credentials via
    SessionRegistry ..> DbGateway : opens via
    DbGateway ..> ConnectionFailure : returns
```

Notes

- Value types (name, host, port, database, user, TLS options) are
  newtype-validated in the pure core; no I/O lives here.
- Adapters implement the three interfaces: config store, secrets store, and the
  tokio-postgres gateway.
- The cancellation handle is part of the `DbGateway` contract for in-flight
  operations.

### Save definition — metadata and credential

This sequence shows the save path splitting metadata from the secret. The core
first rejects a duplicate name, then persists the definition metadata atomically
to the config area and hands the password to the Secret Storage Adapter. When the
keyring is present the secret is stored; when no keyring daemon is available the
adapter surfaces the degradation state and the password is kept for the session
only. The UI reflects the updated list or shows the persistence-off notice.

```mermaid
sequenceDiagram
    actor User
    participant UI as "UI"
    participant Core as "Domain Core"
    participant Config as "Config Store Adapter"
    participant Secrets as "Secret Storage Adapter"
    participant Keyring as "OS Secret Service"

    User->>UI: Save definition
    UI->>Core: Validate and store
    Core->>Core: Reject duplicate name
    Core->>Config: Persist metadata
    Config-->>Core: Written atomically
    Core->>Secrets: Store password
    Secrets->>Keyring: Write secret
    alt Keyring available
        Keyring-->>Secrets: Stored
        Secrets-->>Core: Persisted
    else No keyring daemon
        Keyring--xSecrets: Unavailable
        Secrets-->>Core: Degradation state
    end
    Core-->>UI: Result
    UI-->>User: List updated or notice
```

Notes

- Metadata never contains secrets; the password crosses only to the keyring.
- Metadata is written with temp-file-plus-rename for atomicity.
- Edit updates, duplicate copies, and delete removes the matching keyring entry.

### Test connection

This sequence shows the on-demand test that opens a real connection and runs
`SELECT version()`. On success the adapter returns the server version and the UI
reports it. On any failure the adapter maps the error to a `ConnectionFailure`
category and the core forwards an actionable message. The category decision tree
is detailed in the next diagram.

```mermaid
sequenceDiagram
    actor User
    participant UI as "UI"
    participant Core as "Domain Core"
    participant Db as "PostgreSQL Adapter"
    participant Server as "PostgreSQL Server"

    User->>UI: Test connection
    UI->>Core: Request test
    Core->>Db: testConnection(definition)
    Db->>Server: Connect and read version
    alt Success
        Server-->>Db: Server version
        Db-->>Core: Ok with version
        Core-->>UI: Success and version
    else Failure
        Server--xDb: Error
        Db-->>Core: Failure category
        Core-->>UI: Categorized message
    end
    UI-->>User: Result shown
```

Notes

- The test runs against a real server, not a dry check.
- Success carries the reported server version back to the UI.
- The failure branch always yields one distinct, actionable category.

### Test-connection failure categorization

This flowchart details the decision tree that turns a failed test into a distinct,
actionable message. Reachability is checked first, then the TLS handshake, then
credentials, then the server version gate. Each failing branch maps to exactly one
category: network unreachable, TLS certificate failure, authentication failure, or
unsupported version. Only a reachable, authenticated server at version 14 or higher
yields success.

```mermaid
flowchart TD
    Start([Test connection]) --> Reach{TCP reachable?}
    Reach -- No --> NetErr[Network unreachable]
    Reach -- Yes --> Tls{TLS handshake ok?}
    Tls -- No --> TlsErr[TLS certificate failure]
    Tls -- Yes --> Auth{Credentials valid?}
    Auth -- No --> AuthErr[Authentication failure]
    Auth -- Yes --> Ver{Version 14 or higher?}
    Ver -- No --> VerErr[Unsupported version]
    Ver -- Yes --> Ok([Success with version])
```

Notes

- The four failing categories match the `ConnectionFailure` enum.
- TLS validation is provided via rustls in the database adapter.
- The same version gate applies to opening a live session.

### Connect and open a live session

This sequence covers opening a live session, including the missing-password prompt
and cancellation. The core retrieves the stored password; when none exists the UI
prompts the user, who may enter it (and optionally save it to the keyring). The
adapter connects and checks the version gate; a version below 14 blocks the
session, a user cancel returns the UI to idle, and success registers the session
so other features can consume it through the port.

```mermaid
sequenceDiagram
    actor User
    participant UI as "UI"
    participant Core as "Domain Core"
    participant Secrets as "Secret Storage Adapter"
    participant Db as "PostgreSQL Adapter"
    participant Server as "PostgreSQL Server"

    User->>UI: Connect
    UI->>Core: Open session
    Core->>Secrets: Retrieve password
    alt Password missing
        Secrets-->>Core: Not found
        Core-->>UI: Prompt for password
        User->>UI: Enter password
        UI->>Core: Provide password
    else Password found
        Secrets-->>Core: Password
    end
    Core->>Db: openSession(definition)
    Db->>Server: Connect and check version
    alt Version below 14
        Server-->>Db: Old version
        Db-->>Core: Unsupported version
        Core-->>UI: Session blocked
    else Cancelled by user
        User->>UI: Cancel
        UI->>Db: cancel()
        Db--xServer: Abort attempt
        Db-->>Core: Cancelled
        Core-->>UI: Back to idle
    else Connected
        Server-->>Db: Session ready
        Db-->>Core: Live session
        Core->>Core: Register session
        Core-->>UI: Connected
    end
    UI-->>User: State shown
```

Notes

- The prompt offers to save the entered password to the keyring.
- Cancellation uses the `DbGateway` cancellation handle and never blocks the UI.
- A registered session is exposed to import, sync, and browse features.

### Connection and session lifecycle

This state diagram summarizes the observable states of a connection attempt and a
live session. Connecting can be cancelled back to idle, blocked by an unsupported
version, or fail on network or authentication errors. A successful attempt reaches
connected; an explicit disconnect returns to idle, while a mid-session drop moves
to disconnected with a notice. Acknowledging the version-blocked or dropped states
returns to idle.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Connecting : Connect
    Connecting --> Idle : Cancel
    Connecting --> VersionBlocked : Version below 14
    Connecting --> Idle : Network or auth error
    Connecting --> Connected : Session opened
    Connected --> Idle : Disconnect
    Connected --> Disconnected : Connection dropped
    Disconnected --> Idle : Acknowledge notice
    VersionBlocked --> Idle : Acknowledge message
```

Notes

- Cancel is available throughout the connecting state.
- The dropped-connection notice distinguishes an involuntary drop from a clean
  disconnect.
- Connected is the only state exposing a live session to other features.

### Credential persistence and keyring degradation

This flowchart shows how the save path decides where the password lives. Metadata
persists first, then the keyring availability and access outcome drive the secret
handling. With no keyring daemon the password is session-only and a persistence-off
notice appears; with the keyring present but access denied the definition saves
without the password and prompts on connect; with access granted the password is
stored in the Secret Service.

```mermaid
flowchart TD
    Save([Save definition]) --> Meta[Persist metadata]
    Meta --> Keyring{Keyring available?}
    Keyring -- No --> Session[Session-only password]
    Session --> Notice[Show persistence-off notice]
    Keyring -- Yes --> Access{Access granted?}
    Access -- Denied --> NoPwd[Save without password]
    NoPwd --> PromptLater[Prompt on connect]
    Access -- Granted --> Stored[Store in Secret Service]
```

Notes

- Metadata always persists regardless of keyring outcome.
- The oo7-based adapter selects the Secret Service or Flatpak portal path
  transparently.
- Session-only credentials are re-entered on the next app session.

### Definitions-file load and corrupt recovery

This flowchart shows the resilient load of the app-level definitions file. A
missing file starts the app with an empty list. A present file is schema-validated:
valid content populates the connection list, while invalid content is backed up and
the app starts with an empty list plus a warning. The load never crashes the app.

```mermaid
flowchart TD
    Load([Load definitions file]) --> Exists{File present?}
    Exists -- No --> Empty[Start empty list]
    Exists -- Yes --> Valid{Schema valid?}
    Valid -- Yes --> Populate[Populate connection list]
    Valid -- No --> Backup[Backup corrupt file]
    Backup --> EmptyWarn[Empty list warning]
```

Notes

- The definitions file holds metadata only; secrets never appear in it.
- The file lives in the app config area, never in project directories.
- Backup-on-corruption preserves the original for later inspection.
