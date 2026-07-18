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
  delete; the primary target of UI invokables.
- `ConnectionFailure` — the categorized failure type (network-unreachable,
  auth-failed, tls-failed, unsupported-version).
- `SessionRegistry` — the app-level live-session registry whose first version
  this feature owns; later features consume it through the gateway port.
- `SecretStore`, `DefinitionStore`, `DbGateway` — the three ports (ADR-003).

Registry aliases reused verbatim: `user`, `ui`, `core`, `pgadapter`,
`secretsadapter`, `postgres`, `secretservice`. `pgadapter` implements
`DbGateway` (ADR-006), `secretsadapter` implements `SecretStore` (ADR-004).

## C4 — Code (domain types and port traits)

The C4 view details the code-level shapes the plan makes explicit: the
`ConnectionDefinition` aggregate over value-object newtypes, `TlsOptions`, the
`DefinitionsCollection` operations with duplicate-name rejection, the
`ConnectionFailure` variants, `SessionRegistry` / `LiveSession`, and the three
port traits with their method signatures (`SecretStore.store/retrieve/delete`,
`DefinitionStore.load/save`, `DbGateway.test_connection/open_session/cancel`).
`StoreAvailability` carries the ADR-004 degradation state (Persistent vs
SessionOnly). Field-level details of the on-disk file are owned by the
reference doc `docs/reference/connections-file.md` (authored as a feature task),
not by this diagram.

## Registry gap (follow-up for a platform run)

The plan introduces an app-level definitions store — `crates/adapter-config`
persisting canonical JSON to `~/.config/pg-schema/connections.json` — and its
XDG config directory. Neither is in the platform naming registry: the registry's
`storageadapter` / `filesystem` denote the **project** directory, which ADR-007
explicitly forbids connections and credentials from touching. To avoid a
divergent or misleading label, the C3 view depicts these two elements as
provisional (`configadapter`, `configdir`). A platform run should add canonical
registry rows for the app-config adapter and the app-config directory, after
which this feature's C3 should adopt those canonical aliases.
