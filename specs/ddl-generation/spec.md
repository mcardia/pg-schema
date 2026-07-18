---
title: Forward engineering (DDL generation)
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Forward engineering (DDL generation)

## Summary

The user generates executable, dependency-safe DDL scripts from the model — for the whole model, a single schema, or a selection of entities — and views, copies, or saves the result. Alternatively, the user generates a diff script containing only the changes between the model and a connected database. Model states not expressible as DDL are listed as warnings alongside the script.

---

## Actors and scope

Actors
- User (DBA / backend developer) with a loaded model; for diff scripts, also a live connection session

In scope
- Full-model, per-schema, and selection-based DDL generation (CREATE-only scripts)
- Diff-script generation: model vs. a connected database (introspected via the FR-002 pipeline), emitting only the changes (CREATE/ALTER/DROP)
- Dependency-safe statement ordering in all outputs (topological, cycle-aware)
- Script presentation: viewer with copy-to-clipboard and save-to-file
- Warnings channel: non-expressible states and generation caveats listed with the script, never silently dropped
- Full entity-type coverage (round-trip parity with FR-002/FR-005)

Non-goals
- Executing any DDL against a database, transactional apply, rollback (FR-007)
- Drift detection and drift import (FR-007)
- Destructive-change confirmation UX (belongs to FR-007's apply flow; here a diff script is just text output)
- SQL editing of the generated script inside the app (viewer is read-only; PRD: no SQL editor)
- Introspection mechanics (owned by the reverse-engineering spec) and connection/session management

---

## Acceptance criteria

- Given a loaded model, when the user generates DDL for the whole model, then the script contains every model entity (FR-002 coverage list) in dependency-safe order, and applying it to an empty scratch database succeeds without errors.
- Given a selection (schema, or a set of entities), when the user generates DDL, then the script contains exactly the selected entities in dependency-safe order; prerequisites outside the selection are not emitted but are listed as informational notices ("assumed to exist").
- Given entities with circular dependencies (e.g., mutual FKs), then the script stays applicable — cycle-breaking statements (such as constraints added after table creation) are emitted in a valid order.
- Given a model and a connected database, when the user generates a diff script, then it contains only the changes (CREATE/ALTER/DROP) needed to bring the database to the model state, in dependency-safe order.
- Given a database identical to the model, when a diff script is generated, then the script is empty (idempotence — ADR-009: kills the phantom-diff class, including server-rewritten expressions).
- Given a generated full-model script applied to a scratch database, when that database is re-imported, then the resulting model equals the source model (round-trip — ADR-009 mandate, PRD acceptance criterion).
- Given model states not expressible as DDL, when generation runs, then each is listed as a specific warning alongside the script, the expressible remainder is still generated, and nothing is silently dropped.
- Given a generated script, then the user can view it, copy it to the clipboard, and save it to a file — the saved file is byte-identical to the displayed script.
- Given any generation run, then the model is never mutated, and no database is contacted except read-only introspection for the diff flow.
- Given a 200-table model, when generation runs, then the UI stays responsive throughout (generation runs off the UI thread) and completes with visible progress for the diff flow.
- Given a connection lost during diff introspection, then generation aborts with a clear message and no partial script is presented.

---

## Functional requirements

### Generation scopes and entry points
DDL generation is invoked from the workspace shell's Database menu (whole model; entry registered per the reverse-engineering spec's shell section), a schema tab or tree section (per schema), or a selection in the tree/diagram (chosen entities). The scope determines exactly which entities are emitted.

**Exceptions**
- An empty model or empty selection produces a message, not an empty script.
- Prerequisites outside the selection are listed as "assumed to exist" notices.

### Diff computation and DDL emission (ADR-009 engine)
Both flows use the one in-house engine: full generation is the diff between an empty state and the model; the diff script is the diff between the introspected database model (FR-002 pipeline, read-only) and the loaded model. Emission produces PostgreSQL 14+ compatible statements with normalized expressions (`pg_get_*` forms per ADR-008) so semantically equal states never diff.

**Exceptions**
- Changes with ambiguous identity (rename vs. drop+add) are emitted as drop+add with an explicit warning unless identity is established.
- Entity states the emitter cannot express become warnings (see warnings channel).

### Dependency-safe ordering
All output is topologically ordered over the model's cross-reference graph (types before tables, tables before FKs/views, functions before triggers, parents before partitions, …); cycles are broken by deferring the closing statement (e.g., `ALTER TABLE … ADD CONSTRAINT` after both tables).

**Exceptions**
- An unresolvable ordering conflict aborts generation with a diagnostic naming the entities involved — never a silently reordered or partial script.

### Warnings channel
Every generation result carries a structured warning list (non-expressible states, assumed-to-exist notices, drop+add ambiguity), displayed alongside the script and included as comments in the saved file header.

**Exceptions**
- A result where nothing is expressible presents the warnings with an empty script, clearly labeled.

### Script presentation
The generated script opens in a read-only viewer with SQL syntax highlighting, copy-to-clipboard, and save-to-file; the saved file is byte-identical to the displayed script (plus the warning-comment header).

**Exceptions**
- A failed save (permissions, disk) reports a clear error and keeps the script available in the viewer.

### Background execution
Generation runs off the UI thread (ADR-006 runtime); the diff flow shows introspection progress and is cancellable.

**Exceptions**
- Cancellation or connection loss aborts cleanly with a message — no partial script is ever presented.

---

## Backing decisions and standards

- ADRs: ADR-009 — in-house diff/DDL engine in the pure domain core (central authority; mandates the round-trip and idempotence test families, expression normalization as first-class); ADR-008 — pg_catalog-only introspection (database-side model for diff scripts; `pg_get_*` normalization forms); ADR-003 — tactical DDD + hexagonal architecture (diff and emission as pure functions; DB access only through ports); ADR-006 — tokio-postgres background runtime (off-thread generation, cancellable diff introspection); ADR-005 / ADR-002 — QML script viewer via cxx-qt; ADR-007 — model file format (the loaded model is the engine's input).
- Sibling specs: specs/reverse-engineering/ — introspection pipeline reused read-only for the diff flow; entity coverage list; specs/model-editing/ — validation keeps the model within expressible states, round-trip parity; specs/connection-management/ — session/DbGateway port for the diff flow.
- Standards: docs/standards/RUST.md; docs/standards/CXX-QT.md; docs/standards/QT-QML.md; docs/standards/logging-errors.md (honored once authored).

---

## Open questions

- None — FR-007 will consume the same engine; its apply/confirmation semantics are out of this spec.
