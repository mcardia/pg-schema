---
title: "ADR-010 — Diagram layout and orthogonal routing engine: built in-house in pure Rust"
status: Accepted
---

# ADR-010 — Diagram layout and orthogonal routing engine: built in-house in pure Rust

## Context

The smart diagram is pg-schema's visual differentiator (PRD goal #2): right-angle connectors only, minimal crossings, and — per FR-004 — incremental stability: after the user arranges tables, later edits must re-route around their positions without destroying them. The operator additionally requires a user-facing **layout mode flag**: the user chooses between *preserve my layout* (incremental re-routing around user positions, the default) and *accept automatic changes* (the engine may re-place nodes on edits). Technically there are two sub-problems: (1) node placement — where tables go on first import and where new tables land later; (2) orthogonal edge routing — obstacle-avoiding right-angle paths between placed tables. Routing must be fast enough to re-run live while dragging (the 60 fps canvas of ADR-005).

---

## Decision drivers

- Routing quality: obstacle-avoiding, crossing-minimized, with nudged/separated parallel lines
- Incremental stability — recompute locally around a change, never a global re-layout uninvited (FR-004), with both policy modes user-selectable
- Interactive speed: re-routing while dragging at 100+ tables
- Fit with the pure-Rust domain core and TDD (ADR-003); packaging simplicity
- OSS-only licensing

---

## Considered options

### A. Build both placement and routing in-house (pure Rust, domain core)
- **Most Native:** Pure Rust over our domain types; layout output is plain data with assertable quality metrics (crossing count, bend count, path length) — unusually TDD-compatible for a hard problem.
- **Most Used:** The algorithms are published and well-understood — Sugiyama-style layered placement; orthogonal connector routing via visibility/grid graph, A*, and nudging (the Wybrow–Marriott papers, which are the design documents of option B's library).
- **Future-Proof:** The engine is the product's differentiator; owning it means tuning it to database-diagram semantics (FK direction, schema grouping) indefinitely, with no upstream ceiling.
- **Pros:** No FFI and no new dependency; incremental behavior and the dual-mode policy designed in from day one rather than retrofitted; placement and routing both live in the pure core per ADR-003.
- **Cons:** Genuinely hard — routing quality (nudging, line ordering, stability under drag) is where naive implementations fail; this becomes the largest single engineering risk in the codebase.

### B. Bind libavoid (Adaptagrams, C++/LGPL) for routing; build placement in-house
- **Most Native:** C++ bound via `cxx` — the C++ FFI toolchain already exists for Qt (ADR-002).
- **Most Used:** libavoid is the reference implementation of incremental object-avoiding orthogonal routing, used by Inkscape's connector tool and written by the authors of the same papers option A would implement.
- **Future-Proof:** Mature but slow-moving, small community; the Rust binding would be ours to maintain.
- **Pros:** Battle-tested routing quality and incrementality on day one; placement — the more product-specific half — stays in pure Rust.
- **Cons:** A second C++ dependency and a hand-maintained binding; routing leaves the pure core into an adapter, harder to TDD; LGPL dynamic-linking obligations in packaging; libavoid's tuning may not fit database-diagram aesthetics without patching; fitting the user-owned-positions policy (FR-004) onto its model is real friction.

### C. Graphviz or ELK
- **Most Native / Most Used / Future-Proof:** Graphviz (C) is the classic batch layout tool; ELK (Java) is best-in-class for layered orthogonal layout in the Eclipse/elkjs ecosystem.
- **Pros:** Decades of layout research embodied; zero initial engineering.
- **Cons:** Graphviz's orthogonal mode is semi-experimental and batch-oriented — the layout jumps wholesale on each run, violating FR-004 outright. ELK requires a JVM — disqualified inside a Rust desktop application. **Both rejected.**

---

## Decision

pg-schema **builds both the placement engine and the orthogonal routing engine in-house, in pure Rust, inside the domain core** (option A). The engine supports two user-selectable layout policies from the start: *preserve my layout* (default — incremental re-routing around user-owned positions) and *accept automatic changes* (the engine may re-place nodes on edits).

**Rationale:** Three forces flip the usual buy-over-build logic. First, incremental stability around user-owned positions is the heart of FR-004, and retrofitting that policy onto libavoid's model is real friction — designing it in is cleaner. Second, the layout engine is the product's differentiator and will be tuned to database-diagram semantics indefinitely; owning Rust beats patching C++. Third, layout output is pure data with measurable quality metrics, making this one of the most TDD-compatible hard problems there is — and the published papers behind libavoid serve as the implementation guide. Graphviz and ELK fail incrementality and runtime constraints respectively.

---

## Consequences

- **Positive:** The differentiating engine is fully owned and tunable with no upstream ceiling; pure Rust in the domain core with metric-based regression tests; incremental stability and the dual-mode flag designed in from day one; no new FFI, no LGPL obligations, nothing added to packaging.
- **Negative / trade-offs:** The largest single engineering risk in the codebase is in-house — routing quality is notoriously hard, and there is no library fallback without a superseding ADR; interactive performance at 100+ tables is our optimization problem alone.
- **Follow-ups:** Implementation follows the published Wybrow–Marriott orthogonal-routing approach (visibility/grid graph + A* + nudging) and Sugiyama-style placement — the spec cites the papers; quality metrics become regression tests over the PRD's reference schemas (the layout harness already mandated in Tests and Validation); the layout-mode flag's UX is specified in the FR-003/FR-004 spec; if in-house routing quality proves insufficient in practice, adopting libavoid later is an adapter-level change under a superseding ADR.

---

## Links

- **Research:** None internal — the Wybrow–Marriott orthogonal connector routing papers and the Sugiyama framework literature are the external references.
- **Related ADRs:** ADR-003 (layout engine lives in the pure core), ADR-005 (the Qt Quick scene graph consumes layout output)
- **Docs to sync:** None beyond the ADR references in `docs/prd.md`.
