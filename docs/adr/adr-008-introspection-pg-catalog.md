---
title: "ADR-008 — Schema introspection strategy: pg_catalog directly"
status: Accepted
---

# ADR-008 — Schema introspection strategy: pg_catalog directly

## Context

FR-002 promises 100% coverage of PostgreSQL entity types — including RLS policies, extensions, and partitioning — and the PRD's headline goal is full-fidelity reverse engineering. PostgreSQL exposes its structure two ways: the SQL-standard `information_schema` views and the native `pg_catalog` system catalogs. Supported servers span versions 14–17, whose catalogs differ in places, so the strategy must also say how version differences are absorbed.

---

## Decision drivers

- 100% entity coverage — RLS, extensions, partitions, index details, triggers, ACLs (PRD goal #1)
- Performance: a 200-table import under 30 s (PRD target) — few set-based queries, not thousands of per-object ones
- Clean handling of version differences across PostgreSQL 14–17
- Accuracy: what is read must round-trip to correct DDL (FR-005/FR-006 acceptance criterion)

---

## Considered options

### A. pg_catalog directly
- **Most Native:** The catalogs are PostgreSQL's ground truth — every psql `\d` command and pg_dump reads them.
- **Most Used:** Every serious PostgreSQL tool (pg_dump, pgAdmin, DBeaver's PG driver) introspects via `pg_catalog`.
- **Future-Proof:** Catalogs evolve per major version, but changes are documented per release and additive far more often than breaking; pg_dump's queries are a public reference implementation for handling every version.
- **Pros:** The only source that covers everything — `pg_policy` (RLS), `pg_extension`, `pg_partitioned_table`, `pg_index` with operator classes, `pg_trigger`, `pg_attrdef`, ACLs; fast set-based queries (one per entity kind); exact fidelity for round-trip DDL.
- **Cons:** Version differences must be handled explicitly (a compatibility layer keyed on `server_version_num`); catalog semantics have sharp edges (`pg_get_expr`, dropped-column attnums) requiring careful, well-tested query code.

### B. information_schema
- **Most Native:** SQL-standard and portable — but portability is worthless in a PostgreSQL-only tool.
- **Most Used:** Common in cross-database tools precisely because they cannot afford per-database catalog code.
- **Future-Proof:** Very stable — because it is frozen at the SQL standard's lowest common denominator.
- **Pros:** Stable across versions; simple views.
- **Cons:** Disqualifying incompleteness: no RLS policies, no extensions, no indexes at all, no partitioning detail, no operator classes, lossy type names — fails the 100%-coverage driver outright; notoriously slow on large schemas (per-privilege row explosion).

### C. Hybrid (information_schema where possible, pg_catalog for the rest)
- **Most Native:** Neither — two vocabularies feeding one model.
- **Most Used:** Some ORMs take this path; none with full-fidelity goals.
- **Future-Proof:** Doubles the surface to maintain per PostgreSQL version.
- **Pros:** Marginally less catalog SQL for the simple entities.
- **Cons:** Two inconsistent naming and typing systems feeding one domain model; the hard entities still require full pg_catalog work, so the savings are illusory — more code, not less.

---

## Decision

pg-schema introspects **exclusively via `pg_catalog`**, with a version-compatibility layer keyed on `server_version_num` covering PostgreSQL 14–17, using pg_dump's published queries as the reference for version handling, and preferring server-side `pg_get_*` functions (`pg_get_viewdef`, `pg_get_indexdef`, `pg_get_expr`, …) over any client-side parsing of catalog internals.

Every connection this introspection client opens carries an empty `search_path` (`crates/adapter-pg/src/gateway/config.rs`'s `build()`), so only `pg_catalog` — always implicitly searched regardless of `search_path` — resolves an unqualified name; every other type `pg_catalog.format_type()` names, including one an installed extension provides (`citext`, …), therefore arrives schema-qualified in `dataType` (`docs/reference/model-files.md`'s `dataType` convention), and every future feature that issues SQL on this same shared client (`crates/adapter-pg/src/gateway.rs`'s `TokioPostgresDbGateway`, e.g. live sync's apply, data browsing) must schema-qualify every non-`pg_catalog` reference itself, the same discipline this decision already holds every introspection query to.

**Rationale:** Only `pg_catalog` satisfies the coverage driver — RLS, extensions, indexes, and partitioning simply do not exist in `information_schema`, which disqualifies options B and C's premise. Set-based catalog queries satisfy the performance driver, and reading the same source as pg_dump gives the fidelity that round-trip DDL demands. The cost — owning a version-compatibility layer — is bounded and testable.

---

## Consequences

- **Positive:** Every entity type reachable, satisfying the 100%-coverage goal; one set-based query per entity kind keeps the 200-table import well under the 30 s target; exact fidelity feeds correct round-trip DDL; pg_dump's queries serve as a battle-tested reference for version quirks.
- **Negative / trade-offs:** A permanent maintenance obligation — the compatibility layer must be extended at every new PostgreSQL major release, with a catalog-diff review before that version is declared supported; catalog sharp edges demand careful, well-tested query code.
- **Follow-ups:** The FR-002 spec defines the introspection port (ADR-003) and the per-entity query set; the integration test matrix (containerized PostgreSQL 14–17, per the PRD) is the enforcement mechanism for the compatibility layer.

---

## Links

- **Research:** None — the comparison lives in this ADR; pg_dump's source is the external reference.
- **Related ADRs:** ADR-003 (introspection is an adapter behind a port), ADR-006 (parallel catalog queries via tokio-postgres)
- **Docs to sync:** None beyond the ADR references in `docs/prd.md`.
