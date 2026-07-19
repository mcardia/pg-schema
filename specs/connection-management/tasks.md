---
title: Connection management — Tasks
audience: [engineering, AI agents]
---

# Tasks: Connection management

Execute in order. Each task is one commit / one red-green-refactor cycle.

- [x] 1. Scaffold the Cargo workspace: root `Cargo.toml`, empty crates `core`, `adapter-pg`, `adapter-fs`, `adapter-secrets`, `adapter-config`, `ui`, `app`; committed pre-push hook per `docs/standards/CI.md`; CI-runnable `cargo test` green.
- [x] 2. Wire `tracing` scaffolding into the workspace per `docs/standards/logging-errors.md` (subscriber, EnvFilter, rotating file appender, panic hook).
- [x] 3. core: `ConnectionDefinition` value types with validation (name, host, port, database, user, TLS options) — tests first.
- [x] 4. core: definitions collection with duplicate-name rejection and edit/duplicate/delete semantics — tests first.
- [x] 5. core: `ConnectionFailure` enum (network-unreachable, auth-failed, tls-failed, unsupported-version) and test-result types — tests first.
- [x] 6. core: ports as traits — `SecretStore`, `DefinitionStore`, `DbGateway` (incl. cancellation handle contract) — with fake implementations for tests.
- [x] 7. core: credential lifecycle rules over fake `SecretStore` (save/edit/duplicate/delete propagation; degradation state when store absent) — tests first.
- [x] 8. core: session registry (open sessions keyed by definition; connect/disconnect state transitions) — tests first. Includes surfacing unsolicited mid-session disconnects: extend the `DbGateway`/`DbSession` contract additively as needed.
- [x] 9. Author `docs/reference/app-config.md` + JSON Schema for the definitions file (`formatVersion`, metadata-only invariant) — the reference doc for the whole app-level config area; later features register their sections there (theme override by theming, language override by i18n, recent projects by project-save-load).
- [x] 10. adapter-config: `DefinitionStore` on canonical JSON in XDG config dir — atomic temp-file-plus-rename writes, schema validation on load — tests with tempdir. Includes the collection restore path: reconstruct entries with persisted `DefinitionId`s and seed the id mint past the highest restored id.
- [x] 11. adapter-config: corrupt-file handling — backup, empty-list start, warning surfaced — tests first. Includes wiring `tracing` into adapter-config (save/load spans per `docs/standards/logging-errors.md`) and settling the fsync/crash-durability posture of the atomic write (both deferred at task 10 cascade).
- [x] 12. adapter-secrets: `SecretStore` via `oo7` (Secret Service + Flatpak portal), absence detection mapped to the degradation state; integration test against a session D-Bus test keyring (CI-optional feature flag).
- [x] 13. adapter-pg: background tokio runtime bootstrap and channel bridge skeleton (ADR-006 two-event-loop rule) — unit tests for lifecycle.
- [x] 14. adapter-pg: `DbGateway::test_connection` with `tokio-postgres` + rustls — success with server version, each failure category mapped — integration tests against containerized PG (14 and 17 at minimum). Includes enabling the runtime's IO/time drivers (task 13 builds `rt-multi-thread` only — add `enable_all` + tokio features here) and defining the panic→domain-error mapping policy for jobs (both task 13 cascade deferrals).
- [x] 15. adapter-pg: version gate (<14 blocked) and TLS failure categorization — integration tests. Introduce `pub const MIN_SUPPORTED_MAJOR_VERSION` in core here, consumed by the gate (single source of truth for the threshold).
- [x] 16. adapter-pg: `open_session`/`disconnect` + cancellation of in-flight attempts — integration tests including mid-attempt cancel. Includes testing cancellation during the post-connect phase (the detached connection driver's teardown via client drop) and tightening the related `gateway.rs` docs (task 14 cascade deferral); when reusing the version gate, carry its documented caveat that the gate is UX-only and fails open on unparseable versions, not an airtight boundary (task 15 cascade note).
- [x] 17. ui: cxx-qt bridge — definitions list model, CRUD invokables, async result signals; wire to core through the ports. Settle here whether `SessionRegistry`/`CredentialLifecycle` keep borrowed `&dyn` ports or move to `Arc` ownership, driven by the QObject embedding lifetimes. Also weigh the calling-context precondition of adapter-secrets' sync-over-async bridge (its methods must never run inside a tokio runtime context — task 12 cascade deferral; rustdoc on `Oo7SecretStore` documents it).
- [x] 18. ui: QML connection manager — list + editor form with validation feedback and duplicate-name error.
- [ ] 19. ui: QML test-connection flow — progress, cancel, categorized error display; connect/disconnect state; keyring-degradation notice; password prompt when no stored secret.
- [ ] 20. app: binary wiring (adapters into ports, runtime startup, tracing init); manual validation pass on KDE and GNOME (Wayland) against the acceptance criteria, including the no-plain-text file inspection.
- [ ] 21. Update `README.md` with the feature summary and current project state.
