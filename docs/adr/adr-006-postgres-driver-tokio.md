---
title: "ADR-006 — PostgreSQL driver and concurrency model: tokio-postgres on a background tokio runtime"
status: Accepted
---

# ADR-006 — PostgreSQL driver and concurrency model: tokio-postgres on a background tokio runtime

## Context

All database access in pg-schema runs dynamic, generated SQL: catalog introspection (FR-002), DDL apply (FR-007), and data browsing (FR-008). An ORM or compile-time query checking adds nothing to this workload. The QML UI (ADR-005) must never block — imports on large databases take seconds — so database work happens off the UI thread regardless; the decision is which driver and which concurrency model. Cancellation is a product requirement, not a nicety: FR-002 shows progress and must abort cleanly, and FR-008 must cancel abandoned queries.

---

## Decision drivers

- Dynamic SQL is the primary workload (introspection, generated DDL) — no ORM value
- Cancellation of long-running operations (import, browse)
- TLS support (PRD security target), preferably via rustls (no OpenSSL linkage)
- Simplicity of the threading model next to the Qt event loop (KISS)
- Pure-Rust preference — no C library dependency beyond Qt itself
- Maturity and maintenance health

---

## Considered options

### tokio-postgres + a tokio runtime on background threads
- **Most Native:** The canonical pure-Rust PostgreSQL driver — protocol-level implementation with first-class notices, cancel tokens, and TLS via rustls.
- **Most Used:** The most widely used PostgreSQL driver in Rust; the engine underneath several higher-level crates.
- **Future-Proof:** Actively maintained; async is where the Rust database ecosystem lives.
- **Pros:** Real cancellation — cancel tokens map directly to FR-002/FR-008; concurrent multi-connection work (parallel introspection queries) is natural; the runtime is confined to a worker thread pool, with results marshaled to QML via cxx-qt queued signals.
- **Cons:** An async runtime inside a desktop app adds conceptual weight; async Rust learning curve; two event loops in one process (Qt's and tokio's) that must never entangle.

### postgres (sync wrapper) + plain worker threads
- **Most Native:** The same underlying implementation as tokio-postgres behind a synchronous facade.
- **Most Used:** Common in CLIs and simple tools.
- **Future-Proof:** Maintained alongside tokio-postgres, but it is the derived API, not the primary one.
- **Pros:** Simplest mental model — one job, one thread, blocking calls; no visible async.
- **Cons:** It embeds a tokio runtime internally anyway — the dependency is paid without gaining cancellation or concurrency; cancelling a stuck query requires hand-built out-of-band `pg_cancel_backend` plumbing; parallel introspection needs manual thread coordination.

### sqlx
- **Most Native:** Its own pure-Rust protocol implementation; async and runtime-agnostic.
- **Most Used:** Very popular, predominantly in web services.
- **Future-Proof:** Healthy project, but its flagship feature — compile-time checked queries against a development database — targets fixed application queries.
- **Pros:** Built-in pooling; good ergonomics for typed rows.
- **Cons:** Its differentiator is worthless for pg-schema (all SQL is dynamic or generated); weaker low-level protocol access (notices, cancellation) than tokio-postgres; a heavier dependency for less control.

Rejected early: **diesel** (a sync ORM with a schema DSL — the opposite of a dynamic introspection tool) and **libpq bindings** (a C dependency with no benefit over the pure-Rust drivers).

---

## Decision

pg-schema uses **`tokio-postgres` with a dedicated tokio runtime confined to background worker threads**. The Qt/QML event loop and the tokio runtime never entangle: results cross to the UI exclusively via cxx-qt queued signals/channels.

**Rationale:** Cancellation and parallel introspection are real product requirements, and tokio-postgres serves both natively through cancel tokens and cheap concurrent connections. The sync wrapper's simplicity is partly an illusion — it ships the tokio runtime anyway while surrendering cancellation and concurrency. sqlx's compile-time checking has zero value for a tool whose SQL is entirely dynamic, and it offers less protocol-level control. TLS via rustls keeps the build free of OpenSSL linkage.

---

## Consequences

- **Positive:** Native cancellation serves FR-002 (abort import) and FR-008 (abandon browse queries); parallel introspection queries speed up reverse engineering of large databases; TLS via rustls with no OpenSSL linkage; protocol-level access (notices, COPY) available for future needs.
- **Negative / trade-offs:** Two event loops in the process — Qt's and tokio's — governed by a strict rule: the tokio runtime lives in a dedicated worker thread pool and results reach the UI only via cxx-qt queued signals/channels; async Rust adds learning-curve and complexity cost in the adapter layer, while the domain core stays sync and pure per ADR-003.
- **Follow-ups:** The spec defines the database-adapter port (ADR-003) including the cancellation contract and the thread/channel bridge to QML; the connection pooling policy (likely one connection per open project plus short-lived extras) is decided in the spec.

---

## Links

- **Research:** None — the comparison lives in this ADR.
- **Related ADRs:** ADR-003 (the driver is an adapter behind a port), ADR-005 (queued-signal bridge to QML)
- **Docs to sync:** None beyond the ADR references in `docs/prd.md`.
