//! Catalog introspection: the `Introspector` port (`pg_schema_core`
//! task 6) implemented against real `tokio-postgres` sessions (ADR-008).
//!
//! Task 9 (`specs/reverse-engineering/tasks.md:18`) lands only the
//! `version` submodule -- the PG 14-17 catalog version-compatibility
//! layer (`docs/c4/reverse-engineering-c3.puml`'s "Version Compatibility
//! Layer") later tasks (10-16) use to pick the pg_catalog query variant
//! for whichever supported major the connected server actually is. No
//! entity-introspection query and no `impl Introspector` live here yet --
//! `version` is deliberately this module's only submodule until task 10
//! adds schema discovery, and with it, the first concrete `Introspector`
//! implementation this module will host.
//!
//! `pub`, all the way down to `version`'s own items: this crate's own
//! `qml_smoke_probe`-precedent rule (`lib.rs`'s own comment on this
//! module) exempts an unused-in-crate `pub` item from `dead_code` only
//! when every module on its path to the crate root is `pub` too.

pub mod version;
