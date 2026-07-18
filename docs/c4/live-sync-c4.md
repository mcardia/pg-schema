# C4 • Code level analysis - Live synchronization and drift detection

This note records the code-level (C4) assessment for the `live-sync` feature. No
`live-sync-c4.puml` is emitted: the source set does not carry code-level detail
(concrete Rust signatures, struct fields, trait method sets) that a faithful C4
class diagram requires. What follows is the evidence for that decision and the
candidate structures a future C4 diagram would formalise once the tasks or a cited
reference doc define their shapes.

## Why the code level is not drawn

`spec.md` states behaviour and acceptance criteria; `plan.md` describes the new
`sync/` bounded context and its collaborators as named responsibilities, not as
typed interfaces. The plan explicitly defers concrete shapes:

- The classifiers are described as "pure functions over the change set" without
  argument or return types.
- The drift report is a "per-entity differences with direction" model with no
  enumerated fields.
- Execution runs "through the session port"; the port's method set belongs to the
  connection-management spec, not to this feature.

Fabricating signatures here would violate the no-fabrication rule. The C3 component
view (`live-sync-c3.puml`) is the appropriate ceiling for the detail the corpus
currently supports.

## Candidate code-level structures (traceable, not yet typed)

If a later task authors these shapes, a C4 class diagram would cover:

- Destructive-Change Classifier — a pure function over the FR-006 change set
  producing a set of destructive statement markers (DROP TABLE, DROP COLUMN, lossy
  `USING` type changes, cascade forms). Source: `plan.md` technical approach.
- Transactional-Capability Classifier — a pure function partitioning rendered
  statements into transaction-block-safe and non-transactional. Source: `plan.md`.
- Drift Report — a value type listing per-entity differences with a direction
  (database-ahead vs model-ahead) and the affected entity; empty on equal models.
  Source: `spec.md` drift detection, `plan.md`.
- Sync outcome / per-statement result — a report type naming each statement, its
  success or failure, and the server error. Source: `spec.md` transactional apply.

These are consumers of contracts owned elsewhere: the FR-006 change set and
statement rendering (ADR-009, `specs/ddl-generation/`), the FR-002 identity-
preserving merge and introspection (`specs/reverse-engineering/`), the ADR-011
snapshot service, and the connection-management session/DbGateway port. Their typed
definitions must land in those owners before this feature draws a code level.

## Note on a source inconsistency

`plan.md` touchpoints name the PostgreSQL adapter crate `crates/adapter-pg/`, while
the platform naming registry and `platform-c2.puml` use `crates/adapter-postgres`
for the canonical `pgadapter` container. The C3 diagram follows the canonical
registry name. Reconcile the plan's crate reference with the registry in a platform
run or a plan correction.
