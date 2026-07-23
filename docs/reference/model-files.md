# model-files.md — ADR-007 project directory: the model shape

The JSON shape of a pg-schema project's **model** — every PostgreSQL entity
type reverse engineering imports and model editing later mutates — per
ADR-007's directory-of-JSON decision. Applies to the per-schema model file
kind only; ADR-007 also decided a manifest and a separate layout file, whose
shapes are owned elsewhere (Reserved sections below). Distinct from
`docs/reference/app-config.md` (app-level state under `~/.config/pg-schema/`,
never a project artifact) and `docs/reference/translations.md` (UI-text
catalogs, unrelated to any project directory).

Authored by reverse engineering (task 1 of `specs/reverse-engineering/`),
which seeds this document with the model shape for every entity type its
import covers (FR-002, `docs/prd.md`). Two later features extend it without
redefining anything this task fixes: diagram-layout registers the
layout-data section (`specs/diagram-layout/` task 1), and project-save-load
completes the document — the manifest shape, the full versioning-policy
text, and the published JSON Schemas (`specs/project-save-load/` tasks 1–2).
Reserved sections below marks each boundary explicitly so a later reader
never has to guess whether an omission here is deliberate.

---

## Project directory overview

A pg-schema project directory (ADR-007) holds three JSON file kinds:

1. **A manifest** — lists the project's schema and layout files and carries
   project-level metadata. Shape reserved for project-save-load task 1
   (Reserved sections below); it needs the whole-project view that feature
   owns.
2. **One model file per database schema** — this document's subject. Its
   JSON content is exactly what Entity type reference below defines: every
   table, column, constraint, index, view, materialized view, function,
   procedure, trigger, sequence, extension, and RLS policy that schema
   contains, plus the cross-references between them.
3. **A separate layout file** — diagram positions, user-owned markers, and
   the per-model layout mode flag (ADR-010; shape fixed by Layout data
   below, `specs/diagram-layout/` task 1). The file itself — name,
   top-level structure, versioning — is completed by project-save-load task
   1 (Reserved sections below); model and layout change at different
   rhythms (ADR-007's Context), which is exactly why they are different
   files.

The exact file names, directory layout, and how the manifest cross-references
the other two file kinds are manifest concerns, not fixed here. What this
document fixes, independent of file naming, is the JSON *content* of file
kind 2 — the per-schema model file — field by field, for every entity type
in FR-002's coverage list.

**No JSON Schema ships with this task.** ADR-007 rule 1 pairs a written
format specification with a published JSON Schema, but `specs/project-save-load/`
task 2 authors the schemas "for every file kind, matching the reference" —
after the manifest and layout sections exist alongside this one, so all
three file kinds get their schemas together against a stable, complete
reference rather than a partial one revised twice. Publishing a schema for
only the model file now, ahead of the manifest and layout shapes it will
need to cross-reference (a schema file per model, referenced by the
manifest's own schema), would either omit that cross-reference or invent
manifest details this document does not own. This document is written with
enough field-by-field precision — types, required/nullable status, enum
value sets — that authoring the schema from it is mechanical once that task
starts.

---

## Modeling conventions

Every entity type in this document follows these rules; they are stated once
here instead of repeated per section.

### Canonical JSON and vocabulary

Pretty-printed, stable key order, fixed indentation, deterministic array
order (ADR-007 rule 2) — array order is itself meaningful where PostgreSQL
order is meaningful (enum values, sequence-defining column order in a
composite primary key) and no separate ordinal field duplicates it. Field
names use camelCase, matching `docs/reference/app-config.md`'s convention.
Every file kind carries `formatVersion`, starting at `1`; the full versioning
policy (unknown-field tolerance, migration on load) is project-save-load's
to write (ADR-007's Follow-ups; Reserved sections below) — this document
only establishes that the field exists.

### `dataType` is PostgreSQL's own canonical type string

Every field that names a PostgreSQL type (`dataType` on a column, a domain's
base type, a composite attribute, a function argument or return type) is the
single string PostgreSQL's own `format_type()` would produce for it —
`integer`, `numeric(12,2)`, `text[]`, `hr.employee_role` — never decomposed
into base-type-plus-precision-plus-scale components. This is what `psql \d`
and `pg_dump` already show a DBA, satisfies ADR-003's "no invented
vocabulary" follow-up, and gives the diff/DDL engine (ADR-009) and any human
or AI editor one string to read and write instead of a reconstruction rule
they would need to trust. A reference to a non-built-in type (an enum,
domain, or composite this project defines) is always schema-qualified in
`dataType`, regardless of which schema's file is doing the referencing —
this document does not resolve unqualified type names the way PostgreSQL's
`search_path` does.

### 64-bit integer fields

A handful of fields carry values PostgreSQL itself stores as 64-bit
(`bigint`-range) integers: every numeric field on Sequence (`startValue`,
`incrementBy`, `minValue`, `maxValue`, `cacheSize`, below) and the same five
fields on Column's `identitySequence` sub-object (Column below) — their
real-world values legitimately reach PostgreSQL's `bigint` bounds
(`-9223372036854775808` to `9223372036854775807`, as the worked Sequence
example below already shows for `maxValue`). These fields are ordinary JSON
numbers — matching every other integer field in this document, and staying
valid, boring JSON rather than inventing a string-encoded-integer
convention — but IEEE-754 double precision, the number representation every
JSON parser uses internally, cannot represent every integer in that range
exactly: a naive reader or writer built on `f64` silently rounds
`9223372036854775807` to `9223372036854775808` on the way through. This
document fixes the wire shape as a JSON number and requires every reader
and writer to parse and produce it as a 64-bit signed integer (`i64`, or
the reading language's exact equivalent), never routed through a double,
on both the read and the write side.

### Collation is a separate field, never folded into `dataType`

`format_type()` — the function the `dataType` convention above is built
on — never renders a `COLLATE` clause, confirmed live: `format_type()` on
the underlying type of a `COLLATE "en_US.utf8" text` column still returns
plain `text`, not `text COLLATE "en_US.utf8"`. A non-default collation is
therefore invisible to any field typed by the `dataType` convention alone.
Every field that can legally carry a non-default collation — a table
column, a domain's `baseType`, a composite type's attribute, an index
column, and an exclusion element (the latter two already carry it, task 3)
— carries a sibling `collation` field: `string, nullable`, the collation's
name, or `null` when the column/attribute/type uses its type's own default
collation (never resolved or assumed by this document — deciding what
counts as "not overridden" is an introspection-time comparison against the
catalog, not a shape question).

### Identity (`id`)

Every entity described in this document — from a schema down to a single
column, constraint, index, trigger, or RLS policy — carries an `id` field: a
non-blank, opaque string the app assigns and preserves across re-imports, so
that a re-import's identity-preserving merge can recognize "the same object"
and saved layout positions stay attachable to it (spec.md's Identity-preserving
merge on re-import). This document fixes only that the field exists, is a
string, and is stable for the entity's lifetime in the model — the algorithm
that assigns and stabilizes it (OID-anchored where PostgreSQL provides one,
the rename-vs-drop+add heuristic) is the merge service's concern
(`specs/reverse-engineering/tasks.md` task 8), not a shape question. The
worked examples below show short mnemonic strings (`tbl_hr_employees`) purely
for readability; nothing in this document requires that literal encoding.

One uniform rule — every entity carries `id` — is deliberate even though only
tables, views, and materialized views are independently positioned on the
diagram canvas (diagram-layout's node set). Merge identity and the layout
node set are different concerns with different granularity: a renamed
column or an added check constraint is still a re-import identity question
even though neither is ever dragged on the canvas. A single rule for every
entity is simpler for a human or an AI editor to hold in mind than a
carved-out subset, and costs nothing extra a reader of this document has to
track.

### References between entities

A field that points from one entity to another *within the model* — a
foreign key's target table, a trigger's function, a view's dependencies, a
partition's parent table — never uses `id`. It uses a **reference**, a small
object of the shape:

| Field | Type | Required | Description |
|---|---|---|---|
| `qualifiedName` | string, non-blank | yes | `schema.object` (or `schema.object.column` where the target is a column). PostgreSQL vocabulary, not an internal identity token — a human or an AI reads it directly, and it needs no companion lookup to be meaningful. |
| `external` | boolean | yes | `false` when the target has its own entry somewhere in this project (its schema was part of the import selection); `true` when it lies outside the selected schemas and therefore has no entry anywhere in this project (spec.md's Entity extraction exception: "recorded as external"). |

References use `qualifiedName`, not `id`, deliberately: an `id` is only
useful to code that already has the whole project loaded and indexed, while
a qualified name is self-describing on its own, git-diffs meaningfully when
a target is renamed, and matches ADR-007's human-readability and
AI-editability drivers. This is unrelated to merge identity above — a
reference is resolved fresh within one import snapshot, never carried across
re-imports the way an entity's own `id` is.

A reference only records that a target lies outside the selection; it is not
where the informational notice spec.md requires is represented. Emitting
that notice during import is the `Introspector` port / import orchestration's
job (`specs/reverse-engineering/tasks.md` tasks 6–7), not a persisted field
of the model.

Where a pointer never crosses entities the way described above — an index's
own columns, a foreign key's own column list, a function argument's name —
it is a plain string (a column or argument name), scoped to the entity that
owns it. The reference shape is reserved for pointers that can plausibly
name an object outside the current entity, table, or schema file.

### One object, one place

Every PostgreSQL object this document covers appears in exactly one place in
the model; an object that exists only implicitly, as a side effect of
another object, is folded into that owning entity's fields rather than
duplicated as its own top-level entry:

- A primary key, unique, or exclusion constraint's backing index is not a
  separate entry in the owning table's `indexes` array — only an index
  created independently of a constraint (`CREATE INDEX`) appears there.
- An identity column's (`GENERATED ... AS IDENTITY`) implicit sequence is
  folded into that column's own `identitySequence` field (Column below),
  not duplicated as an entry in the schema's `sequences` array — only a
  standalone sequence (`CREATE SEQUENCE`) appears there. `identityGeneration`
  alone is not enough to fold the sequence into: its two-value mode
  (`"always"`/`"byDefault"`) says nothing about the sequence's own
  `START WITH`/`INCREMENT BY`/`MINVALUE`/`MAXVALUE`/`CACHE`/`CYCLE`
  settings, which are real, independently declarable `pg_sequence` state —
  confirmed live, `GENERATED ALWAYS AS IDENTITY (START WITH 100 INCREMENT
  BY 5 MINVALUE 10 MAXVALUE 999 CACHE 7 CYCLE)` puts distinct, non-default
  values in every one of those six columns, none of which
  `identityGeneration` carries.
- A constraint trigger (`CREATE CONSTRAINT TRIGGER`) also owns a
  `pg_constraint` row (`contype = 't'`), confirmed live — but this is
  PostgreSQL's own implementation detail, not a second object a DBA ever
  names, drops, or alters independently of the trigger. It is fully
  described by the `Trigger` entry's own constraint-trigger fields
  (Trigger below); no matching entry appears in the owning table's
  `constraints` array, and `Constraint`'s `kind` enum is not extended with
  a `"trigger"` variant to hold it.
- An index or constraint a partitioned parent propagates onto a partition
  is not a second entry in that partition's own `indexes`/`constraints`
  arrays. Confirmed live: `CREATE INDEX p_d_idx ON p (d)` on a partitioned
  parent automatically creates a linked index on every existing partition
  (`pg_inherits` records the parent-index/partition-index pair), and a
  parent's `CHECK`/`UNIQUE`/`PRIMARY KEY`/`FOREIGN KEY` constraint
  propagates the same way (the partition's own `pg_constraint` row for it
  reads `conislocal = false, coninhcount = 1`, versus `true`/`0` on the
  parent's row). These are not independently created objects — they exist
  only because the parent's own index/constraint exists, are named and
  dropped through the parent, and re-emitting them as the partition's own
  entries would both double-count the parent's object and fail on replay
  (`CREATE INDEX` on the partition raises `relation "p_d_idx" already
  exists` once the parent's own `CREATE INDEX` has already produced it).
  Only a partition's own independently declared index or constraint
  (`conislocal = true`, or an index with no `pg_inherits` parent) appears
  in that partition's arrays.

This keeps FR-002's "100% of entities in the model" acceptance criterion
countable without double-counting, and keeps a resave from producing two
divergent descriptions of what is really one PostgreSQL object.

---

## What this shape deliberately does not carry

This document's shape serves reverse engineering, DDL generation, and
diagramming (FR-002, `docs/prd.md`) — it is not a `pg_dump` replacement,
and does not aim to carry everything `pg_catalog` can produce. The
categories below are checked, real PostgreSQL 14–17 catalog surface,
deliberately left out of every entity type this document defines, listed
here — before any entity table — so that an omission a reader notices
later reads as a documented decision, not a gap for a later task to
rediscover and re-litigate.

- **Data.** No row-level content anywhere: a sequence's `last_value`/
  `is_called` runtime state (Sequence below models the sequence's
  *definition* — `startValue`, `incrementBy`, … — never its current
  position), a materialized view's actual result rows, or any table's own
  data. This model describes structure for the diff/DDL engine (ADR-009)
  and the layout engine (ADR-010) to operate on; FR-008's data browsing is
  the read-only path to actual rows.
- **Ownership and privileges.** No object owner (`pg_class.relowner` and
  the equivalent column on every other catalog) and no ACL (`relacl`,
  `proacl`, …) anywhere in this shape — not tables, not functions, not
  sequences, nothing. Neither FR-002 nor `specs/reverse-engineering/spec.md`
  names ownership or privileges as coverage — spec.md's "objects the user
  lacks privileges for" language is about the *import process* skipping
  objects it cannot read, not about modeling the privilege state of
  objects it can. `docs/adr/adr-008-introspection-pg-catalog.md` does list
  ACLs as a decision driver and as a `pg_catalog`-coverage example — a
  genuine inconsistency between that ADR and the PRD/spec.md it exists to
  serve. Per the SDD authority model (AGENTS.md: "PRD owns product
  intent"), FR-002/spec.md's silence on privileges is what this document
  follows; the ADR's wording is flagged here as a corpus inconsistency
  rather than silently reconciled — amending ADR-008 is a separate,
  not-yet-authorized change.
- **Physical storage.** Tablespaces, storage/reloption parameters
  (`fillfactor`, `autovacuum_*`, `toast.*`, …), the table access method
  (`relam`), and per-column storage detail (`attstorage`, `attcompression`,
  `attstattarget`) are all excluded — none of them changes a database's
  logical structure; they are either environment-specific (a tablespace
  path rarely survives a move between servers) or tuning knobs orthogonal
  to the structures this shape describes. One carve-out: `relpersistence`
  (`UNLOGGED`) *is* modeled (`Table.unlogged`, `Sequence.unlogged`,
  below) — unlike the fields just excluded, it changes crash-safety and
  logical-replication semantics and is part of the `CREATE` grammar
  itself, not a physical tuning parameter.
- **Planner and physical statistics.** `pg_statistic`/`pg_stats` content,
  `reltuples`/`relpages`, and extended statistics objects
  (`CREATE STATISTICS`) — runtime and maintenance state with no DDL
  round-trip meaning for the structures this shape describes.
- **Non-partition inheritance.** Classic table inheritance (`pg_inherits`
  where the child is not a partition — `INHERITS (...)`) and typed tables
  (`CREATE TABLE ... OF type_name`) are both out of scope; only
  partition-of-parent relationships are modeled (`Table.partitionOf`
  below). This interacts directly with `check`'s `noInherit` field
  (Constraint below): `NO INHERIT` is meaningful only when the table has
  classic-inheritance children the flag stops the constraint from
  propagating into, and is flatly rejected on a partitioned table's own
  constraints (confirmed live: `ALTER TABLE ... ADD CONSTRAINT ... CHECK
  (...) NO INHERIT` on a partitioned parent raises `ERROR: cannot add NO
  INHERIT constraint to partitioned table`). This document models the
  flag while modeling no inheritance hierarchy for it to apply to outside
  partitioning — stated here explicitly rather than left for a reader to
  notice. `noInherit` is still faithfully captured for round-trip fidelity
  (ADR-009) on an ordinary table's check constraint even though this shape
  cannot show *why* the flag was set.
- **Replication.** `relreplident` (`REPLICA IDENTITY`), publications, and
  subscriptions are excluded — logical replication topology is orthogonal
  to the structural model this shape describes. A trigger's replica-aware
  firing modes (`tgenabled` values `'R'`/`'A'`, distinct from the ordinary
  enabled/disabled distinction `Trigger.enabled` does carry, Trigger
  below) fall in the same excluded category, but the two are not
  equivalent to each other and `Trigger.enabled` does not treat them as
  such: `'A'` (`ENABLE ALWAYS`) fires in an ordinary session exactly like
  `'O'` (the default), so `Trigger.enabled` reports `true` for it, matching
  observed behavior. `'R'` (`ENABLE REPLICA`) does **not** fire in an
  ordinary session — confirmed live, a `session_replication_role =
  replica` session is required to trigger it at all — so despite also
  reporting `true` (the same limitation this whole category states),
  `'R'` behaves observably closer to disabled than enabled in the common
  case a DBA using this model actually runs in. This document does not
  resolve that by adding a field (the deliberate exclusion stands), but
  states it explicitly rather than filing `'R'`/`'A'` together as if they
  degraded identically.
- **Objects outside FR-002's coverage list.** Roles, event triggers,
  non-view rules (`CREATE RULE`), casts, and operators/operator
  classes/operator families/collations as first-class, independently
  defined objects (an operator *symbol* is carried wherever an exclusion
  element uses one, an operator class *name* wherever an index or
  exclusion element uses one, and a collation *name* wherever the
  collation convention above applies — only defining such an object from
  scratch, e.g. `CREATE OPERATOR`/`CREATE OPERATOR CLASS`/`CREATE
  COLLATION`, is out of scope) are all excluded. So are foreign-data-wrapper
  objects (foreign data wrappers, foreign servers, user mappings, foreign
  tables), text-search configurations, and aggregate/window functions
  (`pg_proc.prokind` values `'a'`/`'w'` — Function below filters to
  `prokind IN ('f', 'p')` only, "functions and procedures" per FR-002).
- **Extension-managed objects.** Any catalog object with an `e`-type
  `pg_depend` edge to a `pg_extension` row (confirmed live: `citext`'s own
  type, and every function `pgcrypto` installs, carry this edge) is not
  separately modeled as its own `Function`/data-type/etc. entry — the
  extension's own entry (recorded in the manifest, Extension below) stands
  in for the whole set, an explicit application of One object, one place
  above. Without this rule, importing a schema with `pgcrypto` installed
  would produce a spurious `Function` entry for every function the
  extension ships, none of which the user ever wrote or can edit
  independently of the extension itself.
- **`LANGUAGE c` linkage.** A C-language routine's shared-object path and
  link symbol (`pg_proc.probin`) are not carried by `Function`/`Procedure`'s
  `sourceCode` (`prosrc`, which for `LANGUAGE c` holds only the link
  symbol, not real source text) or any other field. In practice this is
  narrow: confirmed live, every `LANGUAGE c` routine in `fixtures/acme.sql`
  is extension-owned and already excluded by the rule above. It remains a
  real, if rare, gap for a `LANGUAGE c` routine declared directly against
  a shared library outside any `CREATE EXTENSION` (legal PostgreSQL, just
  uncommon) — such a routine's exact linkage cannot be regenerated from
  this shape, only its signature and non-linkage attributes.

---

## Per-schema model file

The top-level JSON object of one schema's model file:

| Field | Type | Required | Description |
|---|---|---|---|
| `formatVersion` | integer | yes | `1` is the only value this document currently defines. |
| `id` | string, non-blank | yes | Merge identity for the schema itself (Identity above) — the anchor diagram-layout's per-schema layout data and the workspace shell's per-schema tab are expected to key on, once those features register against it. |
| `name` | string, non-blank | yes | The database schema name (`sales`, `hr`, …), unqualified — this file *is* that schema. |
| `comment` | string, nullable | yes | `COMMENT ON SCHEMA`, or `null` if none. |
| `sequences` | array of Sequence | yes | Standalone sequences only (One object, one place above). May be empty. |
| `enumTypes` | array of Enum type | yes | May be empty. |
| `domainTypes` | array of Domain type | yes | May be empty. |
| `compositeTypes` | array of Composite type | yes | May be empty. |
| `tables` | array of Table | yes | Includes partitioned tables and their partitions as ordinary entries (Table below). May be empty. |
| `views` | array of View | yes | May be empty. |
| `materializedViews` | array of Materialized view | yes | May be empty. |
| `functions` | array of Function | yes | May be empty. |
| `procedures` | array of Procedure | yes | May be empty. |

Constraints, indexes, triggers, and RLS policies are not top-level arrays —
each is owned by exactly one table and nests under it (Table below),
mirroring how `psql \d+` already presents a table to a DBA and keeping a
table-scoped edit's diff inside that table's own subtree. Extensions are
not a top-level array here either, for the opposite reason: they are
database-scoped, not schema-scoped, so they belong to the manifest instead
(Extension below; Reserved sections below).

### Example (skeleton)

```json
{
  "formatVersion": 1,
  "id": "sch_hr",
  "name": "hr",
  "comment": "Employees and departments",
  "sequences": [],
  "enumTypes": [
    {
      "id": "enm_hr_employee_role",
      "name": "employee_role",
      "values": ["staff", "manager", "director", "executive"],
      "comment": null
    }
  ],
  "domainTypes": [],
  "compositeTypes": [],
  "tables": [ ],
  "views": [],
  "materializedViews": [],
  "functions": [],
  "procedures": []
}
```

---

## Entity type reference

Worked examples below are drawn from `fixtures/acme.sql`, the PRD reference
database's small fixture, which exercises every entity type this section
defines.

### Schema

Modeled as the per-schema model file's own top-level fields (`id`, `name`,
`comment` above) — there is no separate "Schema" object nested inside a
file, since a file's subject already is one schema.

### Extension

Extensions are **database-scoped, not schema-scoped**: `pg_extension` has
exactly one row per installed extension for the whole database, and
`extnamespace` names only the schema its unpackaged objects were installed
into — an extension has no per-schema semantics for a per-schema model
file to attach a schema's worth of fields to. A per-schema `extensions`
array breaks the moment a user deselects the extension's install-target
schema while another selected schema still has live dependencies on it —
`fixtures/acme.sql`'s own `btree_gist`-backed exclusion constraint would
survive that deselection (the operator type it needs is already resolved
into the constraint), while the extension's own per-schema entry would
vanish with the deselected schema, leaving the surviving object's
extension dependency unrepresented anywhere in the project.

Extensions are therefore recorded once, database-wide, in the **manifest**
(Reserved sections below; owned by `specs/project-save-load/` task 1), not
in this per-schema file. This document fixes only which facts the
manifest's extension entries must carry, so that task does not have to
re-derive them from the catalog: the extension's own name and version
(`pg_extension.extname`/`extversion`), whether it is relocatable
(`extrelocatable` — whether `ALTER EXTENSION ... SET SCHEMA` is legal for
it), which schema it is installed into (`extnamespace`, pointing at one of
this project's schemas or lying outside the import selection the same way
any other cross-entity pointer can, Modeling conventions: References
between entities), and its comment (`COMMENT ON EXTENSION`, or none). The
manifest task defines the actual field names, JSON shape, and worked
example against these facts — this document commits only to the facts
themselves.

Every catalog object an extension itself creates (a type, a function, an
operator, …) is excluded from every other entity section in this document
via the extension-managed-objects rule (What this shape deliberately does
not carry, above) — the manifest's extension entry stands in for the whole
set, rather than each installed object also appearing as a spurious entry
of its own kind.

### Data types

Three distinct entity kinds — PostgreSQL keeps enums, domains, and composite
types in the same catalog (`pg_type`) but they are different shapes here,
matching FR-002's grouping ("data types (enums, domains, composites)").

#### Enum type

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Unqualified type name. |
| `values` | array of string | yes | Every label, in PostgreSQL's own defined order (`enumsortorder`) — order is meaningful and carries the ordering guarantee `ORDER BY` on the enum column relies on. |
| `comment` | string, nullable | yes | `COMMENT ON TYPE`, or `null`. |

```json
{
  "id": "enm_hr_employee_role",
  "name": "employee_role",
  "values": ["staff", "manager", "director", "executive"],
  "comment": null
}
```

#### Domain type

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Unqualified type name. |
| `baseType` | string, non-blank | yes | The underlying type (`dataType` convention above), e.g. `citext`, `numeric(12,2)`. |
| `collation` | string, nullable | yes | Collation convention above, applying to `baseType` — `format_type()` never emits `COLLATE`, confirmed live even when read directly off the domain's own base type, so a `COLLATE`d domain (`CREATE DOMAIN ... AS text COLLATE "en_US.utf8"`) needs this sibling field the same way a column does. `null` when `baseType` uses its own default collation. |
| `notNull` | boolean | yes | Domain-level `NOT NULL`. |
| `defaultExpression` | string, nullable | yes | Raw default expression, or `null`. |
| `checkConstraints` | array of `{ "name": string or null, "expression": string, "notValid": boolean }` | yes | One entry per `CHECK` on the domain; `name` is `null` for an anonymous check. `notValid` is the same ADR-009 hard case as `Constraint`'s `check` kind's field of the same name (round-trip fidelity for a check declared but not yet enforced against existing values) — confirmed live, `ALTER DOMAIN ... ADD CONSTRAINT ... CHECK (...) NOT VALID` is accepted and readable back via `pg_constraint.convalidated`. May be empty. |
| `comment` | string, nullable | yes | `COMMENT ON DOMAIN`, or `null`. |

```json
{
  "id": "dom_sales_email_address",
  "name": "email_address",
  "baseType": "citext",
  "collation": null,
  "notNull": false,
  "defaultExpression": null,
  "checkConstraints": [
    { "name": null, "expression": "VALUE ~ '^[^@\\s]+@[^@\\s]+\\.[^@\\s]+$'", "notValid": false }
  ],
  "comment": null
}
```

#### Composite type

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Unqualified type name. |
| `attributes` | array of `{ "name": string, "dataType": string, "collation": string or null, "comment": string or null }` | yes | Ordered exactly as `CREATE TYPE ... AS (...)` declared it. `collation` follows the collation convention above (`null` when the attribute uses its type's own default). `comment` is `COMMENT ON COLUMN composite_type_name.attribute_name` — legal and independently settable on a composite type's own attributes exactly as on a table column, or `null`. |
| `comment` | string, nullable | yes | `COMMENT ON TYPE`, or `null`. |

```json
{
  "id": "cmp_sales_address",
  "name": "address",
  "attributes": [
    { "name": "street", "dataType": "text", "collation": null, "comment": null },
    { "name": "city", "dataType": "text", "collation": null, "comment": null },
    { "name": "state", "dataType": "text", "collation": null, "comment": null },
    { "name": "postal_code", "dataType": "text", "collation": null, "comment": null },
    { "name": "country", "dataType": "text", "collation": null, "comment": null }
  ],
  "comment": null
}
```

### Sequence

Standalone sequences only (One object, one place above).

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Unqualified sequence name. |
| `dataType` | string, non-blank | yes | The sequence's own type (`smallint`, `integer`, or `bigint`). |
| `unlogged` | boolean | yes | `CREATE UNLOGGED SEQUENCE` / `relpersistence = 'u'` — physical-storage carve-out (What this shape deliberately does not carry, above). |
| `startValue` | integer (64-bit; 64-bit integer fields above) | yes | `START WITH`. |
| `incrementBy` | integer (64-bit; 64-bit integer fields above) | yes | `INCREMENT BY`. |
| `minValue` | integer (64-bit; 64-bit integer fields above) | yes | `MINVALUE`. |
| `maxValue` | integer (64-bit; 64-bit integer fields above) | yes | `MAXVALUE`. |
| `cacheSize` | integer (64-bit; 64-bit integer fields above) | yes | `CACHE`. |
| `cycle` | boolean | yes | `CYCLE` vs `NO CYCLE`. |
| `ownedBy` | reference, nullable | yes | `OWNED BY schema.table.column` — a lifecycle fact: an owned sequence is dropped automatically when its column (or the whole table) is dropped, and cannot be dropped independently while the ownership holds. `null` for `OWNED BY NONE` (the default). Uses the reference shape's `schema.object.column` form (Modeling conventions: References between entities), not a bare string, so the owning column is a resolvable pointer like any other cross-entity reference. |
| `comment` | string, nullable | yes | `COMMENT ON SEQUENCE`, or `null`. |

```json
{
  "id": "seq_sales_invoice_number_seq",
  "name": "invoice_number_seq",
  "dataType": "bigint",
  "unlogged": false,
  "startValue": 10000,
  "incrementBy": 1,
  "minValue": 1,
  "maxValue": 9223372036854775807,
  "cacheSize": 20,
  "cycle": false,
  "ownedBy": null,
  "comment": null
}
```

### Table

Covers ordinary, partitioned, and partition tables uniformly — a partition
is a `Table` entry like any other, distinguished by its partition fields.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Unqualified table name. |
| `comment` | string, nullable | yes | `COMMENT ON TABLE`, or `null`. |
| `unlogged` | boolean | yes | `CREATE UNLOGGED TABLE` / `relpersistence = 'u'` — physical-storage carve-out (What this shape deliberately does not carry, above); changes crash-safety (no WAL) and excludes the table from logical replication. |
| `columns` | array of Column | yes | Ordered exactly as PostgreSQL's own column order (`attnum`, dropped columns excluded). |
| `constraints` | array of Constraint | yes | Primary key, unique, foreign key, check, and exclusion constraints. May be empty. |
| `indexes` | array of Index | yes | Indexes not backing a constraint (One object, one place above). May be empty. |
| `triggers` | array of Trigger | yes | May be empty. |
| `rowSecurityEnabled` | boolean | yes | `ALTER TABLE ... ENABLE ROW LEVEL SECURITY`. |
| `rowSecurityForced` | boolean | yes | `ALTER TABLE ... FORCE ROW LEVEL SECURITY`. |
| `rlsPolicies` | array of RLS policy | yes | May be empty; meaningful even when `rowSecurityEnabled` is `false` (a policy can exist before RLS is switched on). |
| `partitionStrategy` | string enum, nullable | yes | `"range"`, `"list"`, or `"hash"` for a partitioned parent; `null` for an unpartitioned table, and for a partition that is not itself further sub-partitioned. |
| `partitionKey` | array of string, nullable | yes | Partition key columns/expressions, in order; `null` unless `partitionStrategy` is set. |
| `partitionOf` | reference, nullable | yes | The parent table, for a partition; `null` for anything else. |
| `partitionBound` | string, nullable | yes | The raw `FOR VALUES ...` clause, or the literal `DEFAULT` for the partition created with `PARTITION OF ... DEFAULT`; `null` unless `partitionOf` is set. |
| `isDefaultPartition` | boolean | yes | `true` only for the partition created with `PARTITION OF ... DEFAULT`. |

```json
{
  "id": "tbl_sales_orders",
  "name": "orders",
  "comment": null,
  "unlogged": false,
  "columns": [ ],
  "constraints": [ ],
  "indexes": [],
  "triggers": [],
  "rowSecurityEnabled": true,
  "rowSecurityForced": false,
  "rlsPolicies": [ ],
  "partitionStrategy": "range",
  "partitionKey": ["order_date"],
  "partitionOf": null,
  "partitionBound": null,
  "isDefaultPartition": false
}
```

```json
{
  "id": "tbl_sales_orders_2024",
  "name": "orders_2024",
  "comment": null,
  "unlogged": false,
  "columns": [ ],
  "constraints": [],
  "indexes": [],
  "triggers": [],
  "rowSecurityEnabled": false,
  "rowSecurityForced": false,
  "rlsPolicies": [],
  "partitionStrategy": null,
  "partitionKey": null,
  "partitionOf": { "qualifiedName": "sales.orders", "external": false },
  "partitionBound": "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
  "isDefaultPartition": false
}
```

### Column

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Column name. |
| `dataType` | string, non-blank | yes | `dataType` convention above. |
| `collation` | string, nullable | yes | Collation convention above; `null` when the column uses its type's own default collation. |
| `notNull` | boolean | yes | `NOT NULL`, including a domain's own `NOT NULL` reflected onto the column. |
| `defaultExpression` | string, nullable | yes | Raw default expression, or `null`. Mutually exclusive with `identityGeneration` and `generatedExpression` — PostgreSQL itself does not allow combining them. |
| `identityGeneration` | string enum, nullable | yes | `"always"` or `"byDefault"` for `GENERATED ... AS IDENTITY`; `null` otherwise. Named `identityGeneration`, not `identity`, to avoid colliding with this document's own `id`/merge-identity convention. |
| `identitySequence` | object, nullable | yes | The identity column's implicit backing sequence's own configurable state — `{ "dataType": string, "unlogged": boolean, "startValue": integer, "incrementBy": integer, "minValue": integer, "maxValue": integer, "cacheSize": integer, "cycle": boolean }`, the same fields and 64-bit-integer convention as Sequence below, minus `id`, `name`, `ownedBy` (this is not an independently identified or owned entity — it is *this* column's own sequence by construction, One object, one place above) and `comment` (not modeled here; the identity sequence's own independent `COMMENT ON SEQUENCE`, if set, falls outside this sub-object's scope). `dataType` and `unlogged` are real, independently alterable state, not implied by the column: confirmed live, `ALTER SEQUENCE lt_id_seq AS bigint` on an `integer` identity column is accepted and leaves `seqmax = 9223372036854775807` — a value that does not fit the column's own `integer` type, so assuming `dataType` always equals the column's `dataType` would regenerate a `MAXVALUE` PostgreSQL itself rejects (`ERROR: MAXVALUE (9223372036854775807) is out of range for sequence data type integer`); `ALTER SEQUENCE lt_id_seq SET UNLOGGED` is likewise accepted independently of the table's own persistence. Present exactly when `identityGeneration` is non-null; `null` otherwise (One object, one place above). |
| `generatedExpression` | string, nullable | yes | Raw expression for `GENERATED ALWAYS AS (...) STORED`; `null` otherwise. PostgreSQL 14–17 support only `STORED` generated columns (no `VIRTUAL`), so no separate storage-kind field exists — there is only one kind to record. |
| `comment` | string, nullable | yes | `COMMENT ON COLUMN`, or `null`. |

```json
{
  "id": "col_hr_employees_full_name",
  "name": "full_name",
  "dataType": "text",
  "collation": null,
  "notNull": false,
  "defaultExpression": null,
  "identityGeneration": null,
  "identitySequence": null,
  "generatedExpression": "first_name || ' ' || last_name",
  "comment": "Stored generated column"
}
```

```json
{
  "id": "col_hr_employees_employee_id",
  "name": "employee_id",
  "dataType": "integer",
  "collation": null,
  "notNull": true,
  "defaultExpression": null,
  "identityGeneration": "always",
  "identitySequence": {
    "dataType": "integer",
    "unlogged": false,
    "startValue": 1,
    "incrementBy": 1,
    "minValue": 1,
    "maxValue": 2147483647,
    "cacheSize": 1,
    "cycle": false
  },
  "generatedExpression": null,
  "comment": null
}
```

### Constraint

One shape with a `kind` discriminator; fields beyond `id`, `name`, and `kind`
depend on it.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Constraint name. |
| `kind` | string enum | yes | `"primaryKey"`, `"unique"`, `"foreignKey"`, `"check"`, or `"exclusion"`. |

**`primaryKey`** adds:

| Field | Type | Required | Description |
|---|---|---|---|
| `columns` | array of string | yes | Column names, in constraint-declared order. |
| `include` | array of string | yes | `INCLUDE` columns — covering-index payload carried by the backing index but not part of the key itself (PostgreSQL 11+; Modeling conventions: One object, one place — without this field the backing index's `INCLUDE` list would be dropped, not folded). Declaration order; may be empty. |
| `deferrable` | boolean | yes | `DEFERRABLE`. |
| `initiallyDeferred` | boolean | yes | `INITIALLY DEFERRED`; meaningful only when `deferrable` is `true`. |

**`unique`** adds:

| Field | Type | Required | Description |
|---|---|---|---|
| `columns` | array of string | yes | Column names, in constraint-declared order. |
| `include` | array of string | yes | `INCLUDE` columns, same rationale as `primaryKey` above. Declaration order; may be empty. |
| `nullsNotDistinct` | boolean | yes | `UNIQUE NULLS NOT DISTINCT` — changes uniqueness semantics so that multiple `NULL`s in the constrained columns violate the constraint (ordinarily, `NULL`s are never considered duplicates). PostgreSQL 15+ only; `false` on PostgreSQL 14, where the syntax does not exist (ADR-008's version-compatibility layer, `specs/reverse-engineering/tasks.md` task 9). |
| `deferrable` | boolean | yes | `DEFERRABLE`. |
| `initiallyDeferred` | boolean | yes | `INITIALLY DEFERRED`; meaningful only when `deferrable` is `true`. |

**`foreignKey`** adds:

| Field | Type | Required | Description |
|---|---|---|---|
| `columns` | array of string | yes | Referencing columns, in order. |
| `referencedTable` | reference | yes | The target table (reference shape above). |
| `referencedColumns` | array of string | yes | Referenced columns, same order as `columns`. |
| `onDelete` | string enum | yes | `"noAction"`, `"restrict"`, `"cascade"`, `"setNull"`, or `"setDefault"`. |
| `onDeleteSetColumns` | array of string, nullable | yes | PostgreSQL 15+'s column-list refinement of `ON DELETE SET NULL`/`SET DEFAULT` (`ON DELETE SET NULL (col, ...)`) — the referencing columns actually set, narrower than all of `columns` above. `null` when `onDelete` is not `"setNull"`/`"setDefault"`, or is but sets every referencing column (`pg_constraint.confdelsetcols`), the ordinary/pre-15 behavior — confirmed live via `fixtures/acme.sql`'s own `departments_head_fk` (`confdelsetcols` is SQL `NULL`, matching a bare `ON DELETE SET NULL`). Version-gated the same way as `nullsNotDistinct`/`securityInvoker` (ADR-008's version-compatibility layer): always `null` on PostgreSQL 14, where the column-list syntax does not exist. **`onUpdate` has no equivalent field** — confirmed live, `ON UPDATE SET NULL (col)` is rejected outright (`ERROR: syntax error at or near "("`); PostgreSQL only allows the column-list refinement on `ON DELETE`. |
| `onUpdate` | string enum | yes | Same value set as `onDelete`. Never carries a column-list refinement (see `onDeleteSetColumns` above). |
| `matchType` | string enum | yes | `"simple"`, `"full"`, or `"partial"`. |
| `deferrable` | boolean | yes | `DEFERRABLE`. |
| `initiallyDeferred` | boolean | yes | `INITIALLY DEFERRED`; meaningful only when `deferrable` is `true`. |
| `notValid` | boolean | yes | `NOT VALID` — the same ADR-009 hard case as `check`'s `notValid` below (round-trip fidelity for a constraint that is declared but not yet enforced against existing rows); PostgreSQL accepts `NOT VALID` on a foreign key exactly as it does on a check constraint, including with a pre-existing orphan row. |

**`check`** adds:

| Field | Type | Required | Description |
|---|---|---|---|
| `expression` | string, non-blank | yes | Raw `CHECK` expression. |
| `notValid` | boolean | yes | `NOT VALID` — an explicit ADR-009 hard case (round-trip fidelity for a constraint that is declared but not yet enforced against existing rows). |
| `noInherit` | boolean | yes | `NO INHERIT` — the check is not propagated to child tables in an inheritance hierarchy. |

**`exclusion`** adds:

| Field | Type | Required | Description |
|---|---|---|---|
| `using` | string, non-blank | yes | Index access method (`gist`, `btree`, …). |
| `elements` | array of `{ "column": string or null, "expression": string or null, "operatorClass": string or null, "operatorClassParameters": object or null, "sortOrder": "asc" or "desc" or null, "nullsOrder": "first" or "last" or null, "collation": string or null, "operator": string }` | yes | Exactly one of `column`/`expression` is non-null per element — the identical per-element shape as Index's `columns` entry below, plus `operator`; an exclusion constraint is backed by the same index machinery `CREATE INDEX` uses, so its elements admit the same per-element operator class (with its own PostgreSQL 13+ parameters, `operatorClassParameters` — a flat string-to-string map, e.g. `{ "siglen": "32" }` for `gist_trgm_ops(siglen=32)`; `null` when the class takes no parameters or none are set; kept as its own field rather than embedded in the `operatorClass` string, since `pg_index`/`pg_attribute` keep them separately — `indclass` resolves to the bare class name, the parameters live in the index relation's own `pg_attribute.attoptions`), ordering, and collation override. |
| `predicate` | string, nullable | yes | Partial-exclusion `WHERE` clause, or `null`. |
| `include` | array of string | yes | `INCLUDE` columns, same rationale as `primaryKey` above. Declaration order; may be empty. |
| `deferrable` | boolean | yes | `DEFERRABLE`. |
| `initiallyDeferred` | boolean | yes | `INITIALLY DEFERRED`; meaningful only when `deferrable` is `true`. |

```json
{
  "id": "con_hr_departments_head_fk",
  "name": "departments_head_fk",
  "kind": "foreignKey",
  "columns": ["head_id"],
  "referencedTable": { "qualifiedName": "hr.employees", "external": false },
  "referencedColumns": ["employee_id"],
  "onDelete": "setNull",
  "onDeleteSetColumns": null,
  "onUpdate": "noAction",
  "matchType": "simple",
  "deferrable": false,
  "initiallyDeferred": false,
  "notValid": false
}
```

```json
{
  "id": "con_sales_customers_credit_limit_cap",
  "name": "customers_credit_limit_cap",
  "kind": "check",
  "expression": "credit_limit <= 1000000",
  "notValid": true,
  "noInherit": false
}
```

```json
{
  "id": "con_sales_promotions_excl",
  "name": "promotions_product_id_during_excl",
  "kind": "exclusion",
  "using": "gist",
  "elements": [
    { "column": "product_id", "expression": null, "operatorClass": null, "operatorClassParameters": null, "sortOrder": null, "nullsOrder": null, "collation": null, "operator": "=" },
    { "column": "during", "expression": null, "operatorClass": null, "operatorClassParameters": null, "sortOrder": null, "nullsOrder": null, "collation": null, "operator": "&&" }
  ],
  "predicate": null,
  "include": [],
  "deferrable": false,
  "initiallyDeferred": false
}
```

### Index

Indexes not backing a constraint (One object, one place above).

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Index name. |
| `unique` | boolean | yes | `CREATE UNIQUE INDEX`. |
| `method` | string, non-blank | yes | Access method (`btree`, `gin`, `gist`, …). |
| `columns` | array of `{ "column": string or null, "expression": string or null, "operatorClass": string or null, "operatorClassParameters": object or null, "sortOrder": "asc" or "desc" or null, "nullsOrder": "first" or "last" or null, "collation": string or null }` | yes | Exactly one of `column`/`expression` is non-null per entry. `operatorClassParameters` is the class's own PostgreSQL 13+ parameters (Constraint: exclusion above spells out the shape and rationale, shared verbatim here — confirmed live: `CREATE INDEX ... USING gist (title gist_trgm_ops(siglen=32))` reads back as `indclass` resolving to the bare `gist_trgm_ops` name plus `{siglen=32}` in the index relation's own `pg_attribute.attoptions`). `collation` is the index column's own collation override (`CREATE INDEX ... (col COLLATE "...")`), independent of the underlying column's collation; `null` when not overridden. |
| `include` | array of string | yes | `INCLUDE` columns (covering-index payload, not part of the key; PostgreSQL 11+), in declaration order. May be empty. |
| `nullsNotDistinct` | boolean | yes | `NULLS NOT DISTINCT` — changes uniqueness semantics the same way as the `unique` constraint kind's field of the same name; meaningful only when `unique` is `true`, though PostgreSQL accepts (and this field therefore represents) the flag on a non-unique index too, where it has no effect. PostgreSQL 15+ only; `false` on PostgreSQL 14 (ADR-008's version-compatibility layer). |
| `predicate` | string, nullable | yes | Partial-index `WHERE` clause, or `null`. |

```json
{
  "id": "idx_hr_employees_last_name_pattern",
  "name": "employees_last_name_pattern_idx",
  "unique": false,
  "method": "btree",
  "columns": [
    { "column": "last_name", "expression": null, "operatorClass": "text_pattern_ops", "operatorClassParameters": null, "sortOrder": "asc", "nullsOrder": null, "collation": null }
  ],
  "include": [],
  "nullsNotDistinct": false,
  "predicate": null
}
```

```json
{
  "id": "idx_inventory_products_name_lower",
  "name": "products_name_lower_idx",
  "unique": false,
  "method": "btree",
  "columns": [
    { "column": null, "expression": "lower(name)", "operatorClass": null, "operatorClassParameters": null, "sortOrder": "asc", "nullsOrder": null, "collation": null }
  ],
  "include": [],
  "nullsNotDistinct": false,
  "predicate": null
}
```

```json
{
  "id": "idx_inventory_products_active",
  "name": "products_active_idx",
  "unique": false,
  "method": "btree",
  "columns": [
    { "column": "sku", "expression": null, "operatorClass": null, "operatorClassParameters": null, "sortOrder": "asc", "nullsOrder": null, "collation": null }
  ],
  "include": [],
  "nullsNotDistinct": false,
  "predicate": "active"
}
```

### View

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | View name. |
| `columns` | array of `{ "name": string, "dataType": string, "comment": string or null }` | yes | Derived output columns, in `SELECT` order. `comment` is `COMMENT ON COLUMN view_name.column_name` — legal and independently settable on a view's own output columns exactly as on a table's, or `null`. |
| `definition` | string, non-blank | yes | The raw defining query (`pg_get_viewdef` text). |
| `dependencies` | array of reference | yes | Every table or view this view reads, including cross-schema and view-on-view dependencies. May be empty (never, in practice, but structurally allowed). |
| `checkOption` | string enum, nullable | yes | `"cascaded"` or `"local"` for `WITH [CASCADED \| LOCAL] CHECK OPTION` — a write-path constraint on rows inserted/updated through the view; `null` when no `CHECK OPTION` is set. |
| `securityBarrier` | boolean | yes | `WITH (security_barrier = true)` — prevents leaky-function qualifiers from being pushed ahead of the view's own security-relevant `WHERE` clauses. |
| `securityInvoker` | boolean | yes | `WITH (security_invoker = true)` — the view runs with the querying user's privileges and RLS policies instead of the view owner's. PostgreSQL 15+ only; `false` on PostgreSQL 14, where the option does not exist (ADR-008's version-compatibility layer, `specs/reverse-engineering/tasks.md` task 9). |
| `comment` | string, nullable | yes | `COMMENT ON VIEW`, or `null`. |

```json
{
  "id": "vw_sales_v_customer_revenue",
  "name": "v_customer_revenue",
  "columns": [
    { "name": "customer_id", "dataType": "uuid", "comment": null },
    { "name": "name", "dataType": "text", "comment": null },
    { "name": "orders", "dataType": "bigint", "comment": null },
    { "name": "revenue", "dataType": "numeric", "comment": null }
  ],
  "definition": "SELECT c.customer_id, c.name, count(t.order_id) AS orders, COALESCE(sum(t.total), 0) AS revenue FROM sales.customers c LEFT JOIN sales.v_order_totals t ON t.customer_id = c.customer_id GROUP BY c.customer_id, c.name",
  "dependencies": [
    { "qualifiedName": "sales.customers", "external": false },
    { "qualifiedName": "sales.v_order_totals", "external": false }
  ],
  "checkOption": null,
  "securityBarrier": false,
  "securityInvoker": false,
  "comment": null
}
```

### Materialized view

Same shape as View, plus indexes — a materialized view can carry its own
indexes (including a unique index) but never constraints or triggers.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Materialized view name. |
| `columns` | array of `{ "name": string, "dataType": string, "comment": string or null }` | yes | Same as View. |
| `definition` | string, non-blank | yes | Same as View. |
| `dependencies` | array of reference | yes | Same as View. |
| `populated` | boolean | yes | `pg_class.relispopulated` — `false` when created `WITH NO DATA` and never subsequently `REFRESH`ed; regenerating a materialized view without this flag would otherwise turn a metadata-only operation into an unbounded `REFRESH` when the source last left it deliberately empty. |
| `indexes` | array of Index | yes | May be empty. |
| `comment` | string, nullable | yes | `COMMENT ON MATERIALIZED VIEW`, or `null`. |

```json
{
  "id": "mvw_inventory_mv_stock_summary",
  "name": "mv_stock_summary",
  "columns": [
    { "name": "product_id", "dataType": "integer", "comment": null },
    { "name": "sku", "dataType": "text", "comment": null },
    { "name": "total_quantity", "dataType": "bigint", "comment": null },
    { "name": "warehouses", "dataType": "bigint", "comment": null }
  ],
  "definition": "SELECT p.product_id, p.sku, COALESCE(sum(s.quantity), 0) AS total_quantity, count(DISTINCT s.warehouse_id) AS warehouses FROM inventory.products p LEFT JOIN inventory.stock s USING (product_id) GROUP BY p.product_id, p.sku",
  "dependencies": [
    { "qualifiedName": "inventory.products", "external": false },
    { "qualifiedName": "inventory.stock", "external": false }
  ],
  "populated": false,
  "indexes": [
    {
      "id": "idx_inventory_mv_stock_summary_pk",
      "name": "mv_stock_summary_pk",
      "unique": true,
      "method": "btree",
      "columns": [
        { "column": "product_id", "expression": null, "operatorClass": null, "operatorClassParameters": null, "sortOrder": "asc", "nullsOrder": null, "collation": null }
      ],
      "include": [],
      "nullsNotDistinct": false,
      "predicate": null
    }
  ],
  "comment": null
}
```

### Function

Only ordinary functions are covered — `pg_proc.prokind = 'f'`. Aggregates
(`prokind = 'a'`) and window functions (`prokind = 'w'`) are out of scope
(What this shape deliberately does not carry, above); without this filter
an aggregate imports as a `Function` whose `sourceCode` is the literal,
useless placeholder PostgreSQL stores for it (`prosrc = 'aggregate_dummy'`,
confirmed live), which is worse than omitting it.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Function name. |
| `arguments` | array of Argument | yes | See Argument below. May be empty. |
| `returnType` | string, non-blank | yes | `dataType` convention above, including `trigger` for trigger functions and `record` for a function whose `returnsSet` is `true` and whose output columns are carried by `"table"`-mode `arguments` entries rather than a named type (`RETURNS TABLE(...)`; see `returnsSet` and Argument's `mode` below — `returnType` alone cannot distinguish this case from a genuine `record`-returning function, which is exactly why `returnsSet` and `"table"`-mode arguments both exist). |
| `returnsSet` | boolean | yes | `SETOF` in the return-type clause, or an equivalent `RETURNS TABLE(...)` (`pg_proc.proretset`) — confirmed live: `RETURNS TABLE(x int, y text)` gives `proretset = t`, `format_type(prorettype) = 'record'`, and `proargmodes` containing `'t'` entries for `x`/`y`; plain `RETURNS SETOF integer` gives `proretset = t` with `format_type(prorettype) = 'integer'` and no table-mode arguments. |
| `language` | string, non-blank | yes | `sql`, `plpgsql`, or any other registered procedural language. |
| `volatility` | string enum | yes | `"immutable"`, `"stable"`, or `"volatile"`. |
| `security` | string enum | yes | `"invoker"` or `"definer"`. |
| `configParameters` | array of string, non-blank | yes | `SET name = value` clauses fixed at the function itself (`pg_proc.proconfig`), each entry exactly as PostgreSQL stores it (`"search_path=pg_catalog, pg_temp"`); may be empty. The severe case: a `SECURITY DEFINER` function regenerated without its pinned `search_path` here is a privilege-escalation vector — the very reason `search_path` pinning is the documented defense for `SECURITY DEFINER` routines in the first place. |
| `strict` | boolean | yes | `STRICT` / `RETURNS NULL ON NULL INPUT` (`pg_proc.proisstrict`) — the function returns `NULL` immediately on any `NULL` argument without executing its body. |
| `parallelSafety` | string enum | yes | `"safe"`, `"restricted"`, or `"unsafe"` (`PARALLEL SAFE`/`RESTRICTED`/`UNSAFE`, `pg_proc.proparallel`); `"unsafe"` is PostgreSQL's own default when unspecified. |
| `leakproof` | boolean | yes | `LEAKPROOF` (`pg_proc.proleakproof`) — the function is certified not to leak argument data through side channels (error messages, timing), a precondition for the planner to push it below a security-relevant qualifier. |
| `estimatedCost` | number | yes | `COST` (`pg_proc.procost`), the planner's per-call cost estimate in `cpu_operator_cost` units; PostgreSQL's own default (typically `100` for a non-C/internal language) when unspecified. |
| `estimatedRows` | number | yes | `ROWS` (`pg_proc.prorows`) — meaningful only when `returnsSet` is `true`; PostgreSQL stores `0` for a function that does not return a set (confirmed live), which this field carries verbatim rather than substituting `null`. |
| `sourceCode` | string, non-blank | yes | The function's body: `pg_proc.prosrc` for a conventional body, or the deparsed SQL-standard body (`BEGIN ATOMIC ... END`) for a routine declared that way (PostgreSQL 14+), where `prosrc` itself is blank and the body lives in `pg_proc.prosqlbody` instead — confirmed live, unconditional across PostgreSQL 14–17, not a version-layer case. This field is therefore never blank in a correctly built model, even though naively reading `prosrc` alone would produce a blank string for a `BEGIN ATOMIC` routine. |
| `comment` | string, nullable | yes | `COMMENT ON FUNCTION`, or `null`. |

**Argument:**

| Field | Type | Required | Description |
|---|---|---|---|
| `name` | string, nullable | yes | `null` for an unnamed positional argument. |
| `dataType` | string, non-blank | yes | `dataType` convention above. |
| `mode` | string enum | yes | `"in"`, `"out"`, `"inout"`, `"variadic"`, or `"table"` — `"table"` is one output column of a `RETURNS TABLE(...)` function (`returnType`/`returnsSet` above); confirmed live via `proargmodes` containing `'t'` entries for each `RETURNS TABLE` column. |
| `defaultExpression` | string, nullable | yes | Raw default expression, or `null`. |

```json
{
  "id": "fn_sales_order_total",
  "name": "order_total",
  "arguments": [
    { "name": "p_order_id", "dataType": "bigint", "mode": "in", "defaultExpression": null },
    { "name": "p_order_date", "dataType": "date", "mode": "in", "defaultExpression": null }
  ],
  "returnType": "numeric",
  "returnsSet": false,
  "language": "sql",
  "volatility": "stable",
  "security": "invoker",
  "configParameters": [],
  "strict": false,
  "parallelSafety": "unsafe",
  "leakproof": false,
  "estimatedCost": 100,
  "estimatedRows": 0,
  "sourceCode": "SELECT COALESCE(sum(quantity * unit_price), 0) FROM sales.order_items WHERE order_id = p_order_id AND order_date = p_order_date;",
  "comment": null
}
```

### Procedure

Same shape as Function, minus `returnType`, `returnsSet`, `volatility`,
`strict`, `parallelSafety`, `leakproof`, `estimatedCost`, and
`estimatedRows` — procedures have neither a SQL return type nor a
volatility category (a procedure communicates results, if any, through
`out`/`inout` arguments instead), and `CREATE PROCEDURE`'s grammar has no
`STRICT`/`PARALLEL`/`LEAKPROOF`/`COST`/`ROWS` clause at all (confirmed
live: `pg_proc` still carries default values for a procedure's
`proisstrict`/`proparallel`/`proleakproof`/`procost`/`prorows` columns,
but they are not independently settable or meaningful for a procedure, so
this document does not surface them). `configParameters` (`proconfig`)
does carry over unchanged — `SECURITY DEFINER ... SET search_path` is
equally legal, and equally security-relevant, on a procedure.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Procedure name. |
| `arguments` | array of Argument | yes | Same shape as Function's. May be empty. |
| `language` | string, non-blank | yes | Same as Function. |
| `security` | string enum | yes | Same as Function. |
| `configParameters` | array of string, non-blank | yes | Same as Function. |
| `sourceCode` | string, non-blank | yes | The procedure's body — same convention as Function's `sourceCode` (`prosrc`, or the deparsed SQL-standard body when `prosrc` is blank). |
| `comment` | string, nullable | yes | `COMMENT ON PROCEDURE`, or `null`. |

```json
{
  "id": "prc_sales_archive_orders",
  "name": "archive_orders",
  "arguments": [
    { "name": "p_before", "dataType": "date", "mode": "in", "defaultExpression": null }
  ],
  "language": "plpgsql",
  "security": "invoker",
  "configParameters": [],
  "sourceCode": "BEGIN\n  UPDATE sales.orders\n  SET status = 'cancelled'\n  WHERE status = 'draft' AND order_date < p_before;\nEND;",
  "comment": null
}
```

### Trigger

Nested under its owning table (Table above). Only user-visible triggers
qualify — `pg_trigger.tgisinternal = false`. PostgreSQL's own foreign-key
enforcement machinery creates internal `RI_ConstraintTrigger_*` triggers
(`tgisinternal = true`) that are not `CREATE TRIGGER`-visible objects a DBA
ever wrote, named, or drops independently — every one of
`fixtures/acme.sql`'s foreign keys carries several of these (52 rows across
the reference database, confirmed live), and they carry no stable name
across a dump/reload (`RI_ConstraintTrigger_a_<oid>`) unlike every other
entity this document identifies. Surfacing them as `Trigger` entries would
double-count every foreign key — once as its own `Constraint` entry, again
as spurious `Trigger` entries — the same countability failure One object,
one place above exists to prevent.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Trigger name. |
| `timing` | string enum | yes | `"before"`, `"after"`, or `"insteadOf"`. |
| `events` | array of string enum | yes | One or more of `"insert"`, `"update"`, `"delete"`, `"truncate"`. |
| `level` | string enum | yes | `"row"` or `"statement"`. |
| `function` | reference | yes | The trigger function — often cross-schema (`fixtures/acme.sql`'s `audit.log_change()` fired from triggers on `sales.customers` and `inventory.stock`). |
| `arguments` | array of string | yes | Literal arguments from `EXECUTE FUNCTION fn(arg1, arg2, ...)`, in declaration order, readable inside the function body via `TG_ARGV` (`pg_trigger.tgargs`, a `NUL`-separated byte sequence decoded to one string per argument — confirmed live: `EXECUTE FUNCTION audit_fn('arg_one', 'arg two')` stores `arg_one\0arg two\0`). May be empty. |
| `columns` | array of string, nullable | yes | Column names for `UPDATE OF col1, col2, ...`; `null` when the trigger is not column-specific. |
| `whenExpression` | string, nullable | yes | The `WHEN (...)` condition, or `null`. |
| `oldTransitionTableName` | string, nullable | yes | `REFERENCING OLD TABLE AS name` (`pg_trigger.tgoldtable`) — the transition-table alias exposing every row this statement deleted/updated to a statement-level trigger; `null` when not declared. |
| `newTransitionTableName` | string, nullable | yes | `REFERENCING NEW TABLE AS name` (`pg_trigger.tgnewtable`), same rationale as `oldTransitionTableName` for inserted/updated rows; `null` when not declared. |
| `enabled` | boolean | yes | `false` only when `pg_trigger.tgenabled = 'D'` (`ALTER TABLE ... DISABLE TRIGGER`); `true` otherwise, including the replica-aware firing modes (`'R'`/`'A'`) — What this shape deliberately does not carry above explains why `'R'` reporting `true` here is a known, stated limitation rather than an accurate "fires in an ordinary session" claim. Without this field at all, a disabled (`'D'`) trigger would import indistinguishably from an enabled one, which is the defect this field exists to close. |
| `isConstraintTrigger` | boolean | yes | `CREATE CONSTRAINT TRIGGER` (`pg_trigger.tgconstraint <> 0`, among the already-`tgisinternal = false` population this section's own selection rule admits) — `true` when this trigger also owns a `pg_constraint` row (`contype = 't'`), which this document does not separately model (One object, one place above). Confirmed live against `fixtures/acme.sql`: a bare `tgconstraint <> 0` check, without the section-level `tgisinternal` filter above, would instead match all 52 internal FK-enforcement triggers and misreport every one of them as `isConstraintTrigger: true`. |
| `deferrable` | boolean | yes | `DEFERRABLE` — meaningful only when `isConstraintTrigger` is `true`; PostgreSQL rejects `DEFERRABLE` on an ordinary trigger, so this is `false` whenever `isConstraintTrigger` is `false`. |
| `initiallyDeferred` | boolean | yes | `INITIALLY DEFERRED`; meaningful only when `deferrable` is `true`. |
| `constraintTable` | reference, nullable | yes | `pg_trigger.tgconstrrelid` when non-zero — the second table of a legacy two-table referential-integrity constraint trigger pair; `null` for the ordinary case (including every non-constraint trigger). |
| `comment` | string, nullable | yes | `COMMENT ON TRIGGER`, or `null`. |

```json
{
  "id": "trg_sales_customers_audit",
  "name": "customers_audit",
  "timing": "after",
  "events": ["insert", "update", "delete"],
  "level": "row",
  "function": { "qualifiedName": "audit.log_change", "external": false },
  "arguments": [],
  "columns": null,
  "whenExpression": null,
  "oldTransitionTableName": null,
  "newTransitionTableName": null,
  "enabled": true,
  "isConstraintTrigger": false,
  "deferrable": false,
  "initiallyDeferred": false,
  "constraintTable": null,
  "comment": null
}
```

### Row-level security policy

Nested under its owning table (Table above); a table's own
`rowSecurityEnabled` and `rowSecurityForced` flags live on the Table shape,
not here.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Policy name. |
| `permissive` | boolean | yes | `true` for `PERMISSIVE` (the default), `false` for `RESTRICTIVE`. |
| `command` | string enum | yes | `"all"`, `"select"`, `"insert"`, `"update"`, or `"delete"`. |
| `roles` | array of string, non-blank | yes | Role names the policy applies `TO`; **empty when the policy applies `TO PUBLIC`** — PostgreSQL's own default when `TO` is omitted (the most common form). Confirmed live: omitting `TO` gives `pg_policy.polroles = {0}`, and OID `0` has no `pg_roles` entry to read a name from, so `PUBLIC` cannot be represented as a role name string the way an explicit role can; an empty array is unambiguous here because a policy can never legally name zero explicit roles otherwise. Roles themselves are outside FR-002's coverage list, so a non-empty `roles` is plain name strings, not a modeled Role entity. |
| `usingExpression` | string, nullable | yes | The `USING (...)` clause, or `null`. |
| `withCheckExpression` | string, nullable | yes | The `WITH CHECK (...)` clause, or `null`. |
| `comment` | string, nullable | yes | `COMMENT ON POLICY`, or `null`. |

```json
{
  "id": "pol_sales_customers_credit_guard",
  "name": "customers_credit_guard",
  "permissive": false,
  "command": "update",
  "roles": ["acme_sales"],
  "usingExpression": "credit_limit <= 100000",
  "withCheckExpression": null,
  "comment": null
}
```

---

## Coverage checklist

Every entity type FR-002 and spec.md's acceptance criterion 2 name, mapped
to the section that defines its shape — kept here so "100% of entities in
the model" is auditable by inspection rather than by re-reading the whole
document.

| FR-002 / criterion 2 term | Section |
|---|---|
| Schemas | Per-schema model file (top-level fields) |
| Tables (incl. partitioned tables and partitions) | Table |
| Columns | Column |
| Data types — enums | Data types → Enum type |
| Data types — domains | Data types → Domain type |
| Data types — composites | Data types → Composite type |
| Constraints | Constraint |
| Indexes (incl. partial/expression, operator classes) | Index |
| Views | View |
| Materialized views | Materialized view |
| Functions | Function |
| Procedures | Procedure |
| Triggers | Trigger |
| Sequences | Sequence |
| Extensions | Extension (facts fixed here; recorded in the manifest, not per-schema — Extension above, Reserved sections below) |
| RLS policies | Row-level security policy |

Cross-references spec.md's Entity extraction functional requirement names
(foreign keys, trigger→function, index→columns, partition→parent, view
dependencies, external references) are covered by the reference shape
(Modeling conventions above) and appear inline on the entities that carry
them — `Constraint`'s `referencedTable`, `Trigger`'s `function`, `Index`'s
`columns`, `Table`'s `partitionOf`, and `View`/`Materialized view`'s
`dependencies` — rather than as one separate graph structure, since every
such reference is already a field of the entity that owns it.

---

## Layout data

The per-schema model file (above) never carries diagram state — table/view
positions on the canvas, which of them the user has manually placed, or the
project's layout-mode choice. That state lives in the separate **layout
file** ADR-007 names (Project directory overview above). This section fixes
the *data* that file carries — every field diagram-layout's placement engine
and `LayoutStore` produce and consume (`specs/diagram-layout/` task 1;
ADR-010) — not the file itself: its name, top-level structure, and
versioning are project-save-load task 1's to define (Reserved sections
below), the same way the Extension section above fixes facts the manifest
later wraps in its own shape.

Two kinds of layout state exist, at different granularities:

- **Node positions**, one per table, view, or materialized view — the only
  entities diagram-layout independently places on a schema diagram
  ("diagram-layout's node set", Identity above) — grouped per schema, the
  same split as the per-schema model file itself (Per-schema model file
  above). The exact grouping mechanism (an array per schema, a map keyed by
  schema id, …) is an envelope decision left to project-save-load task 1,
  along with everything else in Reserved sections below.
- **The layout-mode flag**, exactly one per model, governing every schema
  diagram in the project — never one per schema (spec.md's Layout-mode flag
  functional requirement: "one flag per model, stored with the model").

Only node positions and the mode flag persist. The routing engine's computed
connector paths never do: `core/layout`'s routing phase (tasks 7–10)
recomputes them locally around whatever positions and obstacles it finds on
load, per ADR-010's incremental-recompute design, so a saved path would only
be extra state to invalidate on the next change. Pan and zoom are view
state, not model state, and are likewise never persisted here.

This data is tolerant of unknown fields, strict on known fields, the same
posture as the rest of this document (Modeling conventions above; the full
versioning-policy text is project-save-load's, Reserved sections below) —
with one addition specific to layout, which spec.md's Layout persistence
functional requirement names outright: "Missing or corrupt layout data:
automatic layout with a warning — never a crash." A reader that cannot make
sense of the layout file — absent, unparsable, or failing validation —
discards it and runs the placement engine (`core/layout`, tasks 2–6) as if
for a freshly imported model, rather than failing to open the project; this
is `LayoutStore`'s corrupt-data fallback (`specs/diagram-layout/tasks.md`
task 11).

### Node position

| Field | Type | Required | Description |
|---|---|---|---|
| `nodeId` | string, non-blank | yes | The `id` of the table, view, or materialized view this position belongs to (Identity above; diagram-layout's node set) — never a `qualifiedName` reference, so a saved position stays attached to its entity across a rename the same way re-import's identity-preserving merge does. |
| `x` | number | yes | The node's horizontal placement in the schema diagram's own local coordinate space (logical units, not screen pixels). |
| `y` | number | yes | The node's vertical placement, same coordinate space as `x`. |
| `userOwned` | boolean | yes | `true` once the user has dragged this node (spec.md's acceptance criterion: "those positions become user-owned"); `false` for a position the placement engine computed and the user has never touched. In *preserve* mode (Layout-mode flag below), the engine never moves a `true` entry; a `false` entry may be freely recomputed. |

A node with no entry yet — a table the placement engine has not positioned,
including every node right after a fresh import — is not an error: the
placement engine computes and adds one on the next layout pass, matching the
incremental-placement functional requirement (`specs/diagram-layout/tasks.md`
task 6). Node-position data may therefore be empty or partial; it never
needs to cover every node in the model to be valid.

```json
{
  "nodeId": "tbl_sales_orders",
  "x": 240.0,
  "y": 96.0,
  "userOwned": true
}
```

### Layout-mode flag

| Field | Type | Required | Description |
|---|---|---|---|
| `layoutMode` | string enum | yes | `"preserve"` (*preserve my layout*) or `"automatic"` (*accept automatic changes*), per spec.md's Layout-mode flag functional requirement. One value for the whole model — every schema diagram shares it — never a per-schema setting. A newly created project starts at `"preserve"`, the stated default; switching the value never moves a node by itself — the policy applies starting from the model's next change (spec.md's Layout-mode flag exception). |

```json
{
  "layoutMode": "preserve"
}
```

---

## Reserved sections (registered by later features)

These file kinds and sections are committed by name in ADR-007 and the
owning feature's spec/plan but not defined here — appended by the feature
that needs them, following `docs/reference/app-config.md`'s extension-point
pattern (owning feature, shape table, invariants, example):

- **Manifest** — owned by `specs/project-save-load/` (task 1). Lists the
  project's schema and layout files, carries project-level metadata, and
  records the database-scoped extension facts the Extension section above
  commits to (name, version, relocatability, install-target schema,
  comment) — extensions are not a per-schema array in this document
  (Extension above explains why).
- **Layout file** — the data it carries (node positions and user-owned
  markers grouped per schema, and the per-model layout-mode flag) is fixed
  by Layout data above (`specs/diagram-layout/` task 1; ADR-010). The file
  itself — name, top-level structure, and versioning — remains reserved for
  `specs/project-save-load/` (task 1: field-by-field reference alongside
  the manifest and this document).
- **Full versioning-policy text** (migration on load, the precise
  unknown-field-tolerance procedure) — owned by `specs/project-save-load/`
  (task 1); ADR-007's Follow-ups names the two-line policy this document
  currently only points at ("tolerant of unknown fields, strict on known
  fields").
- **Published JSON Schemas** — owned by `specs/project-save-load/` (task 2),
  for every file kind at once, once the sections above exist (Project
  directory overview above explains why not sooner).

None of these four items' file names or starting `formatVersion` are
decided by this document, and — except where Layout data above already
fixes the layout file's own content — neither is any other shape. A
feature adding or completing one of them appends a new section here, in the
same style as Entity type reference above, rather than defining it in its
own spec or plan (AGENTS.md: reference docs own file/data shapes).

---

## Backing decisions

- ADR-007 — Model/project file format: the directory-of-JSON decision, the
  three file kinds, canonical serialization, the published-JSON-Schema and
  strict-reader rules this document's shapes exist to serve, and the
  versioning-policy Follow-up this document only points at.
- ADR-003 — Tactical DDD + hexagonal architecture: "PostgreSQL terminology
  is used verbatim for domain type names" — the basis for `dataType`'s
  canonical-string convention and every field name's PostgreSQL vocabulary.
- ADR-009 — In-house diff/DDL engine: names `NOT VALID` states and identity
  columns as explicit hard cases, reflected in Constraint's `notValid` field
  and Column's `identityGeneration` field.
- ADR-010 — In-house layout engine: why layout data is a separate file from
  the model (different rhythms of change) and the incremental-recompute
  design behind Layout data's routing-path exclusion, referenced by Project
  directory overview, Layout data, and Reserved sections above.
- ADR-008 — pg_catalog-only introspection: the PostgreSQL 14–17
  version-compatibility layer backing every field marked "PostgreSQL 15+
  only" above (`nullsNotDistinct`, `securityInvoker`), and the source of
  the ownership/ACL corpus inconsistency recorded in What this shape
  deliberately does not carry above.
- `specs/reverse-engineering/spec.md` — FR-002's entity-type coverage list
  (acceptance criterion 2) and the Entity extraction / Model handoff
  functional requirements this document's shapes and reference convention
  serve.
- `specs/reverse-engineering/plan.md` — registers this document as this
  feature's touchpoint and contract.
- `specs/diagram-layout/spec.md` — the Layout persistence and Layout-mode
  flag functional requirements Layout data above fixes the shape for.
- `fixtures/acme.sql` — the reference database every worked example in
  Entity type reference above is drawn from.
- `docs/reference/app-config.md` — the camelCase field-naming and
  extension-point conventions this document follows for consistency across
  every reference doc in `docs/reference/`.
