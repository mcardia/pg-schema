# C4 analysis — Connection management

Structural C4 views for the connection-management feature. The platform C1/C2
model and the naming registry already exist, so C1 and C2 are not re-authored
here; the C3 view connects to platform containers by their canonical registry
aliases. Levels authored: C3 (component) and C4 (code).

## Scope and sources

- Spec: `specs/connection-management/spec.md`
- Plan: `specs/connection-management/plan.md`
- Registry: `docs/c4/platform/naming-registry.md`
- Platform containers: `docs/c4/platform/platform-c2.puml`
- As-built surfaces: `crates/core/src/{connection,credentials,session,ports}.rs`
  (and submodules), `crates/ui/src/{view_model,definitions_model,connection_manager}.rs`
- Cited ADRs: ADR-003 (hexagonal core and ports), ADR-004 (Secret Service /
  Flatpak Secret portal), ADR-005 (QML UI), ADR-006 (tokio-postgres on a
  background runtime, rustls, cancellation), ADR-007 (canonical-JSON rules).

## C3 — Component (zoom into Domain Core)

The C3 view zooms into the `core` container and shows the feature's domain
components and the three ports it defines, then routes each port to its driven
adapter and onward to the external system:

- `ConnectionDefinition` — the aggregate of newtype-validated fields.
- `DefinitionsCollection` — name-unique set driving create / edit / duplicate /
  delete. It holds no reference to any port: it is a pure in-memory value
  store, nothing else.
- `CredentialLifecycle` — domain service that mediates credential-bearing CRUD:
  the target of the UI's save / edit / duplicate / delete invokables. It mutates
  the collection first, then propagates the secret through the `SecretStore`
  port.
- `ConnectionFailure` — the categorized failure type (network-unreachable,
  auth-failed, tls-failed, unsupported-version).
- `SessionRegistry` — the app-level live-session registry whose first version
  this feature owns; later features consume it through the gateway port. It
  holds its own `Arc<dyn DbGateway>` reference, used only to close a session on
  an explicit disconnect or a rejected redundant connect.
- `SecretStore`, `DefinitionStore`, `DbGateway` — the three ports (ADR-003).

Registry aliases reused verbatim: `user`, `ui`, `core`, `pgadapter`,
`secretsadapter`, `postgres`, `secretservice`. `pgadapter` implements
`DbGateway` (ADR-006), `secretsadapter` implements `SecretStore` (ADR-004).

### Call paths from the UI (as built, task 17's cxx-qt bridge)

Task 17 split the UI's `cxx-qt` bridge into two `QObject`s, both thin
converters over a shared, `Arc<Mutex<DefinitionsCollection>>`-backed
view-model:

- `DefinitionsModel` (backed by `DefinitionsModelState`) owns the
  `CredentialLifecycle` and an `Arc<dyn DefinitionStore>` directly. Its CRUD
  invokables (`add`/`edit`/`duplicate`/`delete`) call `lifecycle.save/edit/
  duplicate/delete(&mut collection, ...)`, then persist the mutated collection
  by calling `DefinitionStore::save` itself — the collection is not the one
  invoking `DefinitionStore`. `load()` similarly calls `DefinitionStore::load`
  directly and replaces the shared collection's contents.
- `ConnectionManagerBridge` (backed by `ConnectionOpsState`) owns an
  `Arc<dyn DbGateway>` and constructs its own `SessionRegistry` around it. Its
  `test_connection` invokable calls `DbGateway::test_connection` directly, and
  `connect_session` calls `DbGateway::open_session` directly; on a successful
  open it registers the returned session with `SessionRegistry::connect`.
  `disconnect_session` and the connected-state query call `SessionRegistry`
  directly, never `DbGateway`. Both invokables first resolve the
  `ConnectionDefinition` by id from the same shared, read-only collection.

So the UI reaches `DbGateway` and `SessionRegistry` directly for connection
operations — not through `DefinitionsCollection`, which has no knowledge of
either port and is consulted only for definition storage/lookup (rows for
display, and the by-id lookup each connection operation resolves before
dispatching). `SessionRegistry` itself reaches `DbGateway` only to close a
session — it never opens one; the caller (the UI) hands it an already-opened
session.

## C4 — Code (domain types and port traits)

All types in this view are now realized in `crates/core` — task 17 settled the
last open design question (`CredentialLifecycle` and `SessionRegistry` moved
from a borrowed `&dyn Port` to an owned `Arc<dyn Port>`, driven by the
`cxx-qt` `QObject`'s heap-owned backing struct having no stack frame of its own
to borrow a port from). No element in this view is a design target anymore.

Realized shapes (`core::connection`):

- `ConnectionDefinition` is a pure six-field value aggregate — `name`, `host`,
  `port`, `database`, `user`, `tls_mode`. It carries no identity field and no
  password: identity belongs to the collection, credentials to the keyring
  (ADR-004). Its `new()` takes pre-validated newtypes and cannot fail.
- The field newtypes `ConnectionName`, `Host`, `Port`, `DatabaseName`, and
  `Username` each expose a fallible `new()` that rejects an empty (or, for
  `Port`, zero) value, returning `ConnectionDefinitionError`.
- `TlsMode` is a single closed enum with three variants — `Disable`, `Require`,
  `VerifyFull`.
- `DefinitionId` is a `u64` newtype minted monotonically from 1 by
  `DefinitionsCollection`; ids are never reused after a delete.
- `DefinitionsCollection` exposes `add` / `edit` / `duplicate` / `delete` /
  `get` / `list`, plus a `restore` constructor (not in the original C4 view)
  that reconstructs a collection from previously persisted `(id, definition)`
  pairs — the path `adapter-config`'s `DefinitionStore::load` uses to seed the
  collection with its own stable ids rather than freshly minted ones.
  `DefinitionsError` gained a third variant since the collection was first
  diagrammed: `DuplicateId`, returned by `restore` when two persisted entries
  claim the same id.
- `ConnectionFailure` and `TestOutcome` are fully implemented (task 5); this
  view no longer marks them as design targets. `ConnectionFailure` carries no
  adapter source-error payload; `MIN_SUPPORTED_MAJOR_VERSION` (14) is the
  single source of truth `adapter-pg`'s version gate reads.

Realized shapes (`core::credentials`):

- `CredentialLifecycle` holds `SecretStore` as `Arc<dyn SecretStore>` (settled
  at task 17); the `DefinitionsCollection` is passed `&mut` per call. Each of
  `save` / `edit` / `duplicate` / `delete` delegates the definition mutation to
  the collection first, then attempts the matching secret-store side effect.
- `CredentialOutcome` distinguishes `NoPassword` from `Applied` from
  `Degraded(SecretStoreError)`.
- `store_availability()` returns `StoreAvailability` (`Persistent` /
  `SessionOnly`), derived from `SecretStore::is_available()`.

Realized shapes (`core::session`) — corrected from the previous, purely
sketched view:

- `SessionRegistry` holds `DbGateway` as `Arc<dyn DbGateway>` (the same
  ownership settlement as `CredentialLifecycle`), plus its own
  `entries: Arc<Mutex<HashMap<DefinitionId, Entry>>>` and a generation
  counter. There is no `LiveSession` type — the previous view's `LiveSession`
  class was never implemented as such; the real opaque session handle is
  `Box<dyn DbSession>`, defined in `core::ports`, not `core::session`.
- `connect` does **not** call `DbGateway::open_session` itself: the caller
  (the UI bridge) already made that call, and hands the already-open session
  to `connect` for bookkeeping. `connect`/insertion is atomic under one lock,
  closing the race a cascade review caught in an earlier revision (two
  concurrent connects for the same id could otherwise both "win").
  `disconnect` and a rejected redundant `connect` both route the removed
  session through `DbGateway::disconnect`; an unsolicited disconnect does not
  (the adapter has already released the connection's own resources by the
  time it fires the notice) — this asymmetry was not previously diagrammed.
- `SessionState` (`Connected`/`Disconnected`) and `SessionRegistryError`
  (`AlreadyConnected`/`NotConnected`) are the registry's own reporting types.

Realized shapes (`core::ports`) — corrected from `<<planned trait>>` to their
actual, callback-based signatures:

- `SecretStore`: `is_available`, `store`, `retrieve`, `delete`, all keyed by
  `DefinitionId`.
- `DefinitionStore`: `load`, `save`, plus `take_recovery_warning()` (not in the
  original view) — the pull-based channel for the corrupt-file recovery
  warning `docs/reference/app-config.md`'s recovery rule requires.
- `DbGateway`: `test_connection` and `open_session` are fire-and-forget — they
  return a `Box<dyn CancellationHandle>` immediately and deliver their outcome
  later through a caller-supplied callback, never by blocking (ADR-006: the
  two event loops, Qt's and tokio's, must never entangle). `disconnect` takes
  the opaque `Box<dyn DbSession>` back and is non-blocking. The original view
  sketched these as plain blocking `fn(...) -> Result<...>` signatures; that
  shape was never implemented and would not satisfy the cancellation
  requirement.
- `DbSession` (opaque session handle) and `CancellationHandle` are both
  minimal traits: `DbSession` exposes only
  `on_unsolicited_disconnect(DisconnectNotice)`; `CancellationHandle` exposes
  `cancel()`/`is_cancelled()`. Neither appeared in the original view.
- `Secret` is a hand-`Debug`-redacted newtype wrapping the credential value,
  shared by `SecretStore` and `DbGateway`.

## Registry alignment

The plan introduces an app-level definitions store — `crates/adapter-config`
persisting canonical JSON to `~/.config/pg-schema/connections.json` — and its
XDG config directory. Both use their canonical rows in the platform naming
registry (`configadapter`, `configdir`), which are deliberately distinct from
`storageadapter` / `filesystem`: those denote the **project** directory, which
ADR-007 explicitly forbids connections and credentials from touching.
