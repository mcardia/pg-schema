---
title: "ADR-003 — Domain modeling: tactical DDD with hexagonal architecture"
status: Accepted
---

# ADR-003 — Domain modeling: tactical DDD with hexagonal architecture

## Context

pg-schema (Rust, ADR-001; Qt via cxx-qt, ADR-002) has a rich domain: the PostgreSQL schema model covering every entity type, a model↔database diff engine, DDL generation, and the diagram layout engine. Development is TDD-first and spec-driven (SDD) by mandate. The question is whether to structure the codebase around Domain-Driven Design, and in what form — the answer shapes crate layout, testability, and how the Qt and PostgreSQL boundaries are contained.

---

## Decision drivers

- TDD is mandatory: domain logic must be unit-testable without Qt or a running PostgreSQL
- The domain (schema model, diff, DDL, layout) is genuinely complex and is the product's core value
- The FFI boundary to Qt (ADR-002) must be contained, keeping the core pure Rust
- Rust's type system rewards type-driven domain modeling (illegal states unrepresentable)
- The ubiquitous language already exists — PostgreSQL's own terminology — so language-discovery ceremony adds no value
- Solo-operator project: process overhead must stay proportional

---

## Considered options

### Tactical DDD with hexagonal architecture (ports and adapters)
- **Most Native:** Idiomatic Rust — value objects as newtypes, aggregates as ownership boundaries, bounded contexts as crates; no framework needed.
- **Most Used:** Hexagonal/ports-and-adapters is the mainstream architecture for testable Rust applications with heavy I/O boundaries.
- **Future-Proof:** A pure domain core survives toolkit or driver changes; adapters are replaceable without touching domain logic.
- **Pros:** Domain core (model, diff, DDL, layout) is pure, fast, unit-testable — directly serves mandatory TDD; Qt FFI and PostgreSQL driver isolated as adapters; compile-time domain invariants via the type system.
- **Cons:** More upfront structure (ports, adapter traits) than a conventional app; some indirection cost.

### Full DDD (strategic + tactical)
- **Most Native:** Tactical parts fit Rust; strategic ceremony (event storming, ubiquitous-language workshops, context mapping) has no Rust-specific fit.
- **Most Used:** Common in large multi-team enterprise systems, not solo desktop applications.
- **Future-Proof:** The ceremony produces artifacts nobody here consumes.
- **Pros:** Complete methodology; useful if the team grows substantially.
- **Cons:** The ubiquitous language already exists (PostgreSQL terminology); enterprise persistence patterns (repositories, domain events infrastructure) are overkill for a file-based desktop model; process overhead disproportionate for a solo operator.

### No formal method (conventional layered/MVC desktop app)
- **Most Native:** Common in Qt applications — logic accretes around widgets and models.
- **Most Used:** The default shape of most desktop codebases.
- **Future-Proof:** Poor — domain logic entangled with UI and driver code resists testing and change.
- **Pros:** Least upfront structure; fastest first prototype.
- **Cons:** Undermines mandatory TDD (logic testable only through Qt or a live database); the cxx-qt FFI boundary leaks everywhere; diff/DDL/layout correctness — the product's core value — becomes hard to verify.

---

## Decision

pg-schema adopts **tactical DDD with hexagonal architecture**: a pure Rust domain core (schema model, diff engine, DDL generation, layout engine) expressed with type-driven value objects and ownership-based aggregates; bounded contexts realized as crates; the Qt UI (via cxx-qt) and the PostgreSQL driver as adapters behind ports. Strategic DDD ceremony (event storming, ubiquitous-language workshops, context mapping) is not adopted.

**Rationale:** The tactical form serves every driver: the pure core makes mandatory TDD natural (fast unit tests, no Qt, no database); ports contain the unsafe FFI boundary from ADR-002; Rust's type system enforces domain invariants at compile time; and PostgreSQL's existing terminology serves as the ubiquitous language for free. Full DDD adds ceremony without consumers; no formal method sacrifices exactly the testability and boundary containment the project mandates.

---

## Consequences

- **Positive:** Diff, DDL, and layout logic — the product's core value — are pure functions over domain types, unit-testable at full speed; Qt and PostgreSQL adapters are replaceable without domain changes; domain invariants fail at compile time rather than runtime.
- **Negative / trade-offs:** More upfront structure and indirection (port traits, adapter wiring) than a conventional Qt app; discipline is required to keep domain types free of Qt and driver types — accepted as the cost of testability.
- **Follow-ups:** The spec (generator `04-spec`) defines the concrete crate/bounded-context layout and port definitions; PostgreSQL terminology is used verbatim for domain type names (no invented vocabulary).

---

## Links

- **Research:** None — the comparison lives in this ADR.
- **Related ADRs:** ADR-001 (Rust), ADR-002 (Qt via cxx-qt — the FFI boundary this architecture contains)
- **Docs to sync:** `docs/prd.md` (candidate ADR list — this decision is now recorded)
