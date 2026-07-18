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
- Cited ADRs: ADR-003 (hexagonal core and ports), ADR-004 (Secret Service /
  Flatpak Secret portal), ADR-005 (QML UI), ADR-006 (tokio-postgres on a
  background runtime, rustls, cancellation), ADR-007 (canonical-JSON rules).

## C3 — Component (zoom into Domain Core)

The C3 view zooms into the `core` container and shows the feature's domain
components and the three ports it defines, then routes each port to its driven
adapter and onward to the external system:

- `ConnectionDefinition` — the aggregate of newtype-validated fields.
- `DefinitionsCollection` — name-unique set driving create / edit / duplicate /
  delete.
- `CredentialLifecycle` — domain service that mediates credential-bearing CRUD:
  the target of the UI's save / edit / duplicate / delete invokables. It mutates
  the collection first, then propagates the secret through the `SecretStore`
  port; `DefinitionsCollection` itself has no knowledge of the port.
- `ConnectionFailure` — the categorized failure type (network-unreachable,
  auth-failed, tls-failed, unsupported-version).
- `SessionRegistry` — the app-level live-session registry whose first version
  this feature owns; later features consume it through the gateway port.
- `SecretStore`, `DefinitionStore`, `DbGateway` — the three ports (ADR-003).

Registry aliases reused verbatim: `user`, `ui`, `core`, `pgadapter`,
`secretsadapter`, `postgres`, `secretservice`. `pgadapter` implements
`DbGateway` (ADR-006), `secretsadapter` implements `SecretStore` (ADR-004).

## C4 — Code (domain types and port traits)

The C4 view separates the domain types already realized in `crates/core` from
the ports and session types the plan still sketches (marked `<<planned>>`).

Realized shapes (`core::connection`):

- `ConnectionDefinition` is a pure six-field value aggregate — `name`, `host`,
  `port`, `database`, `user`, `tls_mode`. It carries no identity field and no
  password: identity belongs to the collection, credentials to the keyring
  (ADR-004). Its `new()` takes pre-validated newtypes and cannot fail.
- The field newtypes `ConnectionName`, `Host`, `Port`, `DatabaseName`, and
  `Username` each expose a fallible `new()` that rejects an empty (or, for
  `Port`, zero) value, returning `ConnectionDefinitionError`; validity is thus
  guaranteed at construction, so a malformed definition is unrepresentable.
- `TlsMode` is a single closed enum with three variants — `Disable`, `Require`,
  `VerifyFull`. There is no `TlsOptions` wrapper and no separate verify flag:
  folding certificate verification into the variant set makes an
  enabled-but-unverified/disabled-yet-verifying combination unrepresentable.
- Identity lives on the collection. `DefinitionId` is a `u64` newtype minted
  monotonically from 1 by `DefinitionsCollection` (backing store
  `Vec<(DefinitionId, ConnectionDefinition)>`); ids are never reused after a
  delete, so external state later keyed on them (secrets, live sessions) cannot
  be inherited by an unrelated entry.
- `DefinitionsCollection` exposes `add` / `edit` / `duplicate` / `delete` /
  `get` / `list`, enforcing name-uniqueness across entries. `edit` keeps the
  same id (rename-via-edit is stable); `duplicate(id, new_name)` copies every
  field except the name, which the caller supplies (core mints no "copy"
  naming). Collection-level failures are `DefinitionsError` — `DuplicateName`
  and `NotFound`.

Realized shapes (`core::credentials`):

- `CredentialLifecycle` holds the `SecretStore` port as its one constructor
  dependency (ADR-003 injection); the `DefinitionsCollection` is passed `&mut`
  per call. Each of `save` / `edit` / `duplicate` / `delete` delegates the
  definition mutation to the collection first, then attempts the matching
  secret-store side effect — so a rejected mutation (duplicate name, unknown
  id) never touches the store. A store failure never rolls back the mutation:
  the metadata saves regardless, reported through `CredentialOutcome` rather
  than as an error the caller must special-case.
- `CredentialOutcome` distinguishes `NoPassword` (nothing to propagate) from
  `Applied` (the side effect completed) from `Degraded(SecretStoreError)` (it
  did not, and the mutation still stands). The wrapped `SecretStoreError`
  (`Unavailable` vs `AccessDenied`) is kept intact so the two ADR-004
  degradation exceptions read as different UI messages.
- `store_availability()` returns `StoreAvailability` — `Persistent` or
  `SessionOnly` — derived from `SecretStore::is_available()`, queryable at any
  time, independent of any one operation's outcome.

Planned shapes (kept as design targets from spec + plan, not yet implemented):
`ConnectionFailure` (categorized test/connect failure), `TestOutcome`
(server version), `SessionRegistry` / `LiveSession` keyed by `DefinitionId`,
and the three port traits with their signatures (`SecretStore` keyed by
definition id, `DefinitionStore.load/save`,
`DbGateway.test_connection/open_session/cancel`). Field-level details
of the on-disk file are owned by the reference doc
`docs/reference/app-config.md` (authored as a feature task), not by this
diagram.

## Registry alignment

The plan introduces an app-level definitions store — `crates/adapter-config`
persisting canonical JSON to `~/.config/pg-schema/connections.json` — and its
XDG config directory. Both use their canonical rows in the platform naming
registry (`configadapter`, `configdir`), which are deliberately distinct from
`storageadapter` / `filesystem`: those denote the **project** directory, which
ADR-007 explicitly forbids connections and credentials from touching.
