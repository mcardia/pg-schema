---
title: "ADR-009 — Diff/DDL engine: built in-house in the pure domain core"
status: Accepted
---

# ADR-009 — Diff/DDL engine: built in-house in the pure domain core

## Context

FR-006 (DDL generation), FR-007 (sync and drift detection), and the round-trip acceptance criterion (model → DDL → database → re-import matches the model) all rest on one engine: computing the difference between two schema states and emitting correct, dependency-ordered DDL. This is the product's riskiest correctness surface — a wrong diff against a live database is the "damaged user database" risk from the PRD. One structural fact shapes the options: introspection (ADR-008) already normalizes a live database into the domain model, so the diff is always model↔model in a single representation — one side merely originates from a database.

---

## Decision drivers

- Coverage of every entity type including RLS — no existing tool covers what the PRD demands
- Correctness and testability: pure, TDD-friendly logic in the domain core (ADR-003)
- No runtime subprocess or foreign-language dependencies (packaging: .deb/.rpm/Flatpak)
- Both directions needed: model→database (sync) and database→model (drift import)
- Safe handling of the hard cases: dependency ordering, lossy type changes (`USING`), rename-vs-drop+add

---

## Considered options

### A. Build our own diff/DDL engine in the pure domain core (Rust)
- **Most Native:** Diff over our own domain types — no format translation, no foreign process.
- **Most Used:** Not a library choice — but it is what DbSchema, pgAdmin's Schema Diff, and every integrated modeler ended up building; no reusable engine accepts an in-memory model.
- **Future-Proof:** Evolves in lockstep with our model coverage; no upstream to outgrow or be abandoned by.
- **Pros:** Full entity coverage by construction; pure functions over domain types — fast unit tests per the TDD mandate; both diff directions fall out of one comparison; zero packaging burden.
- **Cons:** The entire known-hard problem space of schema diffing is ours alone: dependency ordering (topological sort with constraint cycles), server-side expression normalization (the phantom-diff bug class), identity columns, NOT VALID states, rename detection.

### B. Reuse an existing diff tool at runtime (migra, pg-schema-diff, apgdiff, sqldef, Atlas)
- **Most Native:** None is Rust; all are foreign processes (Python, Go, Java).
- **Most Used:** migra (Python, MIT — effectively unmaintained) and Stripe's pg-schema-diff (Go, MIT — active) are respected in CI/migration pipelines, their home turf.
- **Future-Proof:** Every tool has coverage gaps (RLS, extensions, partitions vary); apgdiff is abandoned; Atlas is license-split (non-OSS features), conflicting with the operator's OSS-only policy.
- **Pros:** Battle-tested logic for the entities they cover; no initial engineering.
- **Cons:** All compare database↔database or SQL-files↔database — none accepts an in-memory model, forcing a serialize-to-scratch-database detour; subprocess integration breaks the pure core and complicates all three package formats; coverage gaps mean the missing parts get built in-house anyway. **Discarded by the operator.**

### C. Build our own (as A), cross-validated against migra / pg-schema-diff as CI-only oracles
- The same engine and product binary as A; pinned versions of the external tools run only in CI, with semantic comparison (apply ours to scratch DB #1, the oracle's to scratch DB #2, re-introspect, catalogs must match).
- **Pros:** A's architecture with borrowed battle-testing against documented bug classes (expression normalization, identity columns, ordering).
- **Cons:** Two foreign CI toolchains to pin and maintain; disagreement triage where the oracle itself is wrong (migra's unmaintained gaps); oracle coverage limited to the entities those tools understand.

---

## Decision

pg-schema **builds its own diff/DDL engine in-house, as pure Rust in the domain core** (option A). No external diff tool participates at runtime or in CI. The engine's correctness rests on its own test regime, defined below as mandatory follow-ups.

**Rationale:** Building the engine is unavoidable — no existing tool accepts an in-memory model, covers all entity types, or fits the pure-core architecture; the only real question was whether to add CI oracles (option C). The operator chose the leaner regime: full ownership of correctness with a self-validating test suite against real PostgreSQL instances, avoiding two foreign CI toolchains and oracle-triage overhead. The oracle approach remains available as a purely additive future measure — adopting it later requires no architectural change.

---

## Consequences

- **Positive:** One engine, fully owned, in the pure domain core — diff and DDL generation as pure functions, unit-testable at full TDD speed; full entity coverage by construction; both diff directions from one comparison; zero CI complexity from foreign toolchains; no dependency on unmaintained third parties.
- **Negative / trade-offs:** The entire correctness burden of schema diffing is ours alone, with no external oracle — dependency ordering, expression normalization, identity columns, NOT VALID states, rename heuristics; the round-trip integration suite becomes the sole safety net, so its rigor is existential, not optional.
- **Follow-ups:** The engine's spec makes two test families mandatory: the **round-trip test** (model → DDL → real PostgreSQL 14–17 → re-introspect → must equal the model) and the **idempotence test** (the diff of a just-synced pair must be empty — kills the phantom-diff class). Normalization of server-rewritten expressions (via the `pg_get_*` forms, per ADR-008) is a first-class engine concern. CI oracles (option C) may be added later if field bugs justify them.

---

## Links

- **Research:** None — the tool survey lives in this ADR (option C's table of candidates: migra, pg-schema-diff, psqldef, apgdiff, Atlas).
- **Related ADRs:** ADR-003 (pure-core placement), ADR-008 (introspection normalizes both diff sides into one model)
- **Docs to sync:** None beyond the ADR references in `docs/prd.md`.
