---
title: "ADR-011 — Undo/redo architecture: immutable model snapshots with reset-on-sync"
status: Accepted
---

# ADR-011 — Undo/redo architecture: immutable model snapshots with reset-on-sync

## Context

FR-005 requires undo/redo across model edits, and layout moves (FR-004) deserve the same. The operator fixed one hard rule: **undo exists only before DDL is applied** — a successful sync (FR-007) resets the history, the just-synced state becomes the new baseline, and there is never a model state in the history that misrepresents what was applied to the database. Applied DDL is reverted only by another explicit sync, never by Ctrl+Z. The mechanism must fit the pure domain core (ADR-003), where the model is plain Rust data and edits are already functions over it.

---

## Decision drivers

- Correctness by construction — an undo that corrupts the model is worse than no undo
- Coverage of both model edits and layout edits, with history reset on successful sync
- Fit with the pure, immutable-leaning domain core and TDD (ADR-003)
- Memory bounded for 200+-table models
- Reasonable integration with QML UI conventions (ADR-005)

---

## Considered options

### A. Command pattern (each edit ships its own inverse)
- **Most Native:** Qt's classic answer — `QUndoStack`; the textbook GoF approach.
- **Most Used:** The dominant pattern in C++ desktop editors for decades.
- **Future-Proof:** Workable, but every future entity type must ship correct apply *and* revert logic forever.
- **Pros:** Fine-grained; minimal memory (stores deltas); maps to Qt idioms.
- **Cons:** Every operation needs a hand-written inverse — the classic source of state-corruption bugs; doubles the tested surface (apply + revert per edit per entity type); an incorrect inverse silently corrupts the model, violating the top driver.

### B. Snapshot-based (immutable model versions; undo = pointer swap)
- **Most Native:** Idiomatic functional Rust — edits are pure functions `Model -> Model`; history is a stack of versions; structural sharing (persistent collections such as the `im` crate) or plain `Clone` keeps copies cheap.
- **Most Used:** The standard architecture in modern editors and state stores (the Redux/Elm lineage), precisely because inverses are eliminated.
- **Future-Proof:** New entity types get undo for free, forever — no per-operation code.
- **Pros:** Correct by construction — nothing is mutated, so undo cannot corrupt anything; trivially TDD-able; a schema model is small data (a few MB even at 200 tables), further bounded by structural sharing, capped depth, and the reset-on-sync rule; the reset rule is a one-liner (clear the stack on successful sync).
- **Cons:** Coarser granularity — whole-model versions, not deltas; the QML bridge needs change detection between versions to update bindings efficiently, a one-time cost in the adapter layer.

### C. Event sourcing (model = fold of domain events; undo = replay)
- **Most Native:** The full-DDD companion pattern — which ADR-003 deliberately scoped out.
- **Most Used:** Server-side systems with audit requirements; rare in desktop editors.
- **Future-Proof:** Maximal auditability, maximal machinery.
- **Pros:** Complete edit history as data; a natural fit if collaboration ever arrives (currently out of scope).
- **Cons:** Replay cost and the snapshotting complexity needed to fix it; every edit modeled as a formal event — heavy ceremony for a desktop editor; overkill against every driver (YAGNI).

---

## Decision

Undo/redo is **snapshot-based**: model and layout are immutable values; every edit produces a new version; history is a capped stack of versions; undo and redo are pointer swaps. A successful DDL sync **clears the history** — the synced state becomes the new baseline (the operator's undo-only-before-DDL rule).

**Rationale:** Option B converts the correctness problem into a non-problem — with no inverses to write, the state-corruption bug class of the command pattern cannot exist, which serves the top driver directly. It fits the pure core exactly (edits already are `Model -> Model` functions), gives every future entity type undo for free, and implements the reset-on-sync rule as a single stack clear. Its one real cost — change detection for the QML bridge — is localized and paid once. Event sourcing fails YAGNI against every driver.

---

## Consequences

- **Positive:** Undo correct by construction; zero per-entity undo code now and forever; trivially TDD-able pure-core logic; memory bounded by structural sharing, capped depth, and history spanning only edits since the last sync.
- **Negative / trade-offs:** Whole-model version granularity rather than deltas; a one-time change-detection mechanism in the QML adapter layer (ADR-005) to update bindings efficiently; clearing history on sync is a small destructive side effect on the editing session, surfaced to the user.
- **Follow-ups:** The spec defines history scope (model + layout versions paired), the capped depth, and the change-detection mechanism for the QML bridge; the FR-007 sync confirmation dialog states that applying DDL clears undo history; persistent collections (`im`) vs plain `Clone` is a spec-level detail decided by measurement.

---

## Links

- **Research:** None — the comparison lives in this ADR.
- **Related ADRs:** ADR-003 (the pure functional core enables snapshots), ADR-005 (change-detection bridge to QML), ADR-009 (sync, the history reset point)
- **Docs to sync:** None beyond the ADR references in `docs/prd.md`.
