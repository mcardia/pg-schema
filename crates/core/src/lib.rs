//! Domain core: pure Rust, no I/O. Owns the `ConnectionDefinition` aggregate,
//! the port traits (`SecretStore`, `DefinitionStore`, `DbGateway`), the
//! credential lifecycle rules that coordinate the two, the session
//! registry, the generic capped `History<T>` snapshot container
//! (ADR-011), the placeholder paired `WorkspaceState` value type that
//! instantiates it (per-aggregate version stamps and the stamp
//! convention), the `model` domain — the ADR-007 model-file entity types
//! reverse engineering populates incrementally (`model`'s own docs
//! detail which entity types have landed so far) — `reverse_engineering`,
//! the domain service that imports a live database into that model
//! (`reverse_engineering`'s own docs detail how far that service has
//! landed so far) — `layout`, the ADR-010 in-house diagram-layout
//! domain (placement, orthogonal routing, quality metrics; `layout`'s own
//! docs detail how far it has landed so far) — `project`, the ADR-007
//! project-directory serialization domain (`project`'s own docs detail how
//! far it has landed so far) — `editing`, the model-editing bounded
//! context (`editing`'s own docs detail how far it has landed so far) —
//! and `ddl`, the ADR-009 in-house diff/DDL engine (`ddl`'s own docs
//! detail how far that engine has landed so far).
//! Zero Qt and zero tokio dependencies — the
//! ADR-003 pure-core guard (docs/standards/TESTING.md) fails the build
//! otherwise; `serde`/`serde_json` are the one addition this domain needed
//! (`project`'s own module docs explain why), neither of which is Qt or
//! tokio.

pub mod connection;
pub mod credentials;
pub mod ddl;
pub mod editing;
pub mod history;
pub mod layout;
pub mod model;
pub mod ports;
pub mod project;
pub mod reverse_engineering;
pub mod session;
pub mod workspace_state;
