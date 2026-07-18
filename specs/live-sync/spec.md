---
title: Live synchronization and drift detection
audience: [engineering, AI agents]
owner: Mario
---

# Spec: Live synchronization and drift detection

## Summary

The user applies model changes to the connected database after an explicit preview of the exact DDL, executed transactionally where PostgreSQL allows it; drift between the model and the database is detected when a connected model opens and on demand, and detected drift can be imported into the model instead of overwriting the database.

---

## Actors and scope

Actors
- User (DBA / backend developer) with a loaded model and a live connection session

In scope
- Sync flow: compute the change set (FR-006 engine) → preview the exact DDL → confirm → transactional apply → per-statement result report
- Destructive-change highlighting (DROP TABLE, DROP COLUMN, lossy type changes) with an extra explicit confirmation
- Drift detection on opening a connected model and on user request — never continuous
- Drift import: bringing detected database changes into the model instead of overwriting the database
- Undo-history reset on successful sync (ADR-011 baseline rule)
- Failure semantics: rollback on error, database unchanged, per-statement error reporting

Non-goals
- Script generation, viewing, copy/save (owned by the ddl-generation spec — this feature consumes its change set and rendered statements)
- Introspection mechanics (owned by the reverse-engineering spec)
- Connection/session management (owned by the connection-management spec)
- Continuous/background drift monitoring (PRD: on open and on demand only)
- Migration history, schema versioning, multi-environment orchestration

---

## Acceptance criteria

- Given a loaded model and a live session, when the user requests sync, then a preview shows the exact DDL to be executed (identical to what runs, statement by statement) and nothing executes before the user confirms.
- Given a change set containing destructive changes, then each is visually highlighted in the preview and execution requires an extra explicit confirmation naming the destructive statements; without it, nothing executes.
- Given a model already in sync with the database, when the user requests sync, then the app reports "nothing to sync" and no preview-confirm flow starts.
- Given a confirmed sync, then execution runs inside a transaction where PostgreSQL allows it; statements that cannot run in a transaction block are identified as such in the preview before confirmation.
- Given a statement fails mid-sync, then the transaction rolls back, the database is left unchanged, and the report names the failing statement and the server error.
- Given permission errors, then they are reported per statement with a clear message.
- Given a successful sync, then the undo history is cleared and the synced state becomes the new baseline; the confirmation dialog states this consequence before the user confirms (ADR-011).
- Given a successful sync, when drift detection runs immediately afterwards, then no drift is reported (idempotence surface of ADR-009).
- Given a model with a connected session, when the model opens, then drift detection runs and lists every difference between model and database; the user can rerun it on demand at any time.
- Given detected drift, when the user chooses to import it, then the database-side changes merge into the model identity-preservingly (FR-002 merge), the import is one undoable model change, and the database is not touched.
- Given the connection is lost mid-execution, then the server-side transaction rollback leaves the database unchanged and the app reports the outcome clearly — never a silent partial apply.
- Given a sync or drift run in progress, then the UI stays responsive, model editing is locked with a visible reason, and drift computation is cancellable.

---

## Functional requirements

### Sync pipeline
Sync computes the change set with the FR-006 engine (`diff(introspected database, model)`), renders the exact statements, and drives preview → confirm → apply → report as one guided flow.

**Exceptions**
- An empty change set short-circuits to a "nothing to sync" notice.
- No live session: sync entry points are disabled with the reason shown.

### Preview and confirmation
The preview presents the exact ordered DDL with destructive statements highlighted and non-transactional statements flagged. Confirmation is explicit; destructive content requires a second, separate confirmation that names the destructive statements. The dialog states that a successful sync clears undo history.

**Exceptions**
- Cancelling at any confirmation stage executes nothing and changes nothing.

### Transactional apply
Confirmed statements execute on the background runtime through the session port, inside a transaction where PostgreSQL allows it; the report lists per-statement success/failure.

**Exceptions**
- Any failure rolls back the transaction: database unchanged, failing statement and server error reported.
- Statements that cannot run inside a transaction block execute outside it only after being flagged in the preview; a failure among them stops execution immediately and reports exactly what was applied.

### Drift detection
On opening a model with a connected session, and on user request, the app introspects the database (read-only, FR-002 pipeline) and diffs it against the model, listing each difference with its direction and affected entity.

**Exceptions**
- No live session on open: drift check is skipped and available once connected.
- Drift computation is cancellable; cancellation leaves no partial results.

### Drift import
The user resolves drift by importing the database state into the model: an identity-preserving merge (FR-002) applied as a single undoable model change (ADR-011 snapshot). The database is never modified by an import.

**Exceptions**
- Import and sync are mutually exclusive resolutions per drift run; after either, drift is recomputed.

### History reset on sync
A successful sync clears the undo history; the synced state becomes the new baseline (ADR-011). A failed or cancelled sync never touches the history.

**Exceptions**
- None — the rule is absolute (ADR-011).

### Concurrency guard
Sync, drift runs, import (FR-002), and model editing are mutually exclusive; whichever is active locks the others with a visible reason.

**Exceptions**
- Read-only activities (browsing the diagram, viewing data) remain available throughout.

---

## Backing decisions and standards

- ADRs: ADR-009 — in-house diff/DDL engine (the change set and rendered statements come from it; idempotence guarantees the post-sync no-drift criterion); ADR-011 — snapshot undo with reset-on-sync (central for the baseline rule); ADR-008 — pg_catalog-only introspection (drift's database side); ADR-006 — tokio-postgres background runtime (transactions, cancellation); ADR-003 — hexagonal architecture (apply goes through the session/DbGateway port; core stays pure); ADR-005 / ADR-002 — QML preview/confirm/report dialogs via cxx-qt; ADR-007 — model file format (the model is the sync source).
- Sibling specs: specs/ddl-generation/ — change-set contract and statement rendering; specs/reverse-engineering/ — introspection and identity-preserving merge (drift import); specs/connection-management/ — live session port; specs/model-editing/ — editing locked during sync, drift import as an undoable model change.
- Standards: docs/standards/RUST.md; docs/standards/CXX-QT.md; docs/standards/QT-QML.md; docs/standards/logging-errors.md (honored once authored).

---

## Open questions

- None — destructive-change classification detail (exact statement list) is enumerated in the plan.
