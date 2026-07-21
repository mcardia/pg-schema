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
   the per-model layout mode flag (ADR-010). Shape reserved for
   diagram-layout task 1 and completed by project-save-load task 1 (Reserved
   sections below); model and layout change at different rhythms (ADR-007's
   Context), which is exactly why they are different files.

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
  fully described by that column's `identityGeneration` field, not
  duplicated as an entry in the schema's `sequences` array — only a
  standalone sequence (`CREATE SEQUENCE`) appears there.

This keeps FR-002's "100% of entities in the model" acceptance criterion
countable without double-counting, and keeps a resave from producing two
divergent descriptions of what is really one PostgreSQL object.

---

## Per-schema model file

The top-level JSON object of one schema's model file:

| Field | Type | Required | Description |
|---|---|---|---|
| `formatVersion` | integer | yes | `1` is the only value this document currently defines. |
| `id` | string, non-blank | yes | Merge identity for the schema itself (Identity above) — the anchor diagram-layout's per-schema layout data and the workspace shell's per-schema tab are expected to key on, once those features register against it. |
| `name` | string, non-blank | yes | The database schema name (`sales`, `hr`, …), unqualified — this file *is* that schema. |
| `comment` | string, nullable | yes | `COMMENT ON SCHEMA`, or `null` if none. |
| `extensions` | array of Extension | yes | May be empty. |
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
table-scoped edit's diff inside that table's own subtree.

### Example (skeleton)

```json
{
  "formatVersion": 1,
  "id": "sch_hr",
  "name": "hr",
  "comment": "Employees and departments",
  "extensions": [],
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

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity (above). |
| `name` | string, non-blank | yes | Extension name (`citext`, `pgcrypto`, `btree_gist`). |
| `version` | string, non-blank | yes | Installed version, as `pg_extension.extversion` reports it. |
| `comment` | string, nullable | yes | `COMMENT ON EXTENSION`, or `null`. |

```json
{ "id": "ext_citext", "name": "citext", "version": "1.6", "comment": null }
```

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
| `notNull` | boolean | yes | Domain-level `NOT NULL`. |
| `defaultExpression` | string, nullable | yes | Raw default expression, or `null`. |
| `checkConstraints` | array of `{ "name": string or null, "expression": string }` | yes | One entry per `CHECK` on the domain; `name` is `null` for an anonymous check. May be empty. |
| `comment` | string, nullable | yes | `COMMENT ON DOMAIN`, or `null`. |

```json
{
  "id": "dom_sales_email_address",
  "name": "email_address",
  "baseType": "citext",
  "notNull": false,
  "defaultExpression": null,
  "checkConstraints": [
    { "name": null, "expression": "VALUE ~ '^[^@\\s]+@[^@\\s]+\\.[^@\\s]+$'" }
  ],
  "comment": null
}
```

#### Composite type

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Unqualified type name. |
| `attributes` | array of `{ "name": string, "dataType": string }` | yes | Ordered exactly as `CREATE TYPE ... AS (...)` declared it. |
| `comment` | string, nullable | yes | `COMMENT ON TYPE`, or `null`. |

```json
{
  "id": "cmp_sales_address",
  "name": "address",
  "attributes": [
    { "name": "street", "dataType": "text" },
    { "name": "city", "dataType": "text" },
    { "name": "state", "dataType": "text" },
    { "name": "postal_code", "dataType": "text" },
    { "name": "country", "dataType": "text" }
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
| `startValue` | integer | yes | `START WITH`. |
| `incrementBy` | integer | yes | `INCREMENT BY`. |
| `minValue` | integer | yes | `MINVALUE`. |
| `maxValue` | integer | yes | `MAXVALUE`. |
| `cacheSize` | integer | yes | `CACHE`. |
| `cycle` | boolean | yes | `CYCLE` vs `NO CYCLE`. |
| `comment` | string, nullable | yes | `COMMENT ON SEQUENCE`, or `null`. |

```json
{
  "id": "seq_sales_invoice_number_seq",
  "name": "invoice_number_seq",
  "dataType": "bigint",
  "startValue": 10000,
  "incrementBy": 1,
  "minValue": 1,
  "maxValue": 9223372036854775807,
  "cacheSize": 20,
  "cycle": false,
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
| `notNull` | boolean | yes | `NOT NULL`, including a domain's own `NOT NULL` reflected onto the column. |
| `defaultExpression` | string, nullable | yes | Raw default expression, or `null`. Mutually exclusive with `identityGeneration` and `generatedExpression` — PostgreSQL itself does not allow combining them. |
| `identityGeneration` | string enum, nullable | yes | `"always"` or `"byDefault"` for `GENERATED ... AS IDENTITY`; `null` otherwise. Named `identityGeneration`, not `identity`, to avoid colliding with this document's own `id`/merge-identity convention. |
| `generatedExpression` | string, nullable | yes | Raw expression for `GENERATED ALWAYS AS (...) STORED`; `null` otherwise. PostgreSQL 14–17 support only `STORED` generated columns (no `VIRTUAL`), so no separate storage-kind field exists — there is only one kind to record. |
| `comment` | string, nullable | yes | `COMMENT ON COLUMN`, or `null`. |

```json
{
  "id": "col_hr_employees_full_name",
  "name": "full_name",
  "dataType": "text",
  "notNull": false,
  "defaultExpression": null,
  "identityGeneration": null,
  "generatedExpression": "first_name || ' ' || last_name",
  "comment": "Stored generated column"
}
```

```json
{
  "id": "col_hr_employees_employee_id",
  "name": "employee_id",
  "dataType": "integer",
  "notNull": true,
  "defaultExpression": null,
  "identityGeneration": "always",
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
| `onUpdate` | string enum | yes | Same value set as `onDelete`. |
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
| `elements` | array of `{ "column": string or null, "expression": string or null, "operatorClass": string or null, "sortOrder": "asc" or "desc" or null, "nullsOrder": "first" or "last" or null, "collation": string or null, "operator": string }` | yes | Exactly one of `column`/`expression` is non-null per element — the identical per-element shape as Index's `columns` entry below, plus `operator`; an exclusion constraint is backed by the same index machinery `CREATE INDEX` uses, so its elements admit the same per-element operator class, ordering, and collation override. |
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
    { "column": "product_id", "expression": null, "operatorClass": null, "sortOrder": null, "nullsOrder": null, "collation": null, "operator": "=" },
    { "column": "during", "expression": null, "operatorClass": null, "sortOrder": null, "nullsOrder": null, "collation": null, "operator": "&&" }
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
| `columns` | array of `{ "column": string or null, "expression": string or null, "operatorClass": string or null, "sortOrder": "asc" or "desc" or null, "nullsOrder": "first" or "last" or null, "collation": string or null }` | yes | Exactly one of `column`/`expression` is non-null per entry. `collation` is the index column's own collation override (`CREATE INDEX ... (col COLLATE "...")`), independent of the underlying column's collation; `null` when not overridden. |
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
    { "column": "last_name", "expression": null, "operatorClass": "text_pattern_ops", "sortOrder": "asc", "nullsOrder": null, "collation": null }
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
    { "column": null, "expression": "lower(name)", "operatorClass": null, "sortOrder": "asc", "nullsOrder": null, "collation": null }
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
    { "column": "sku", "expression": null, "operatorClass": null, "sortOrder": "asc", "nullsOrder": null, "collation": null }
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
| `columns` | array of `{ "name": string, "dataType": string }` | yes | Derived output columns, in `SELECT` order. |
| `definition` | string, non-blank | yes | The raw defining query (`pg_get_viewdef` text). |
| `dependencies` | array of reference | yes | Every table or view this view reads, including cross-schema and view-on-view dependencies. May be empty (never, in practice, but structurally allowed). |
| `comment` | string, nullable | yes | `COMMENT ON VIEW`, or `null`. |

```json
{
  "id": "vw_sales_v_customer_revenue",
  "name": "v_customer_revenue",
  "columns": [
    { "name": "customer_id", "dataType": "uuid" },
    { "name": "name", "dataType": "text" },
    { "name": "orders", "dataType": "bigint" },
    { "name": "revenue", "dataType": "numeric" }
  ],
  "definition": "SELECT c.customer_id, c.name, count(t.order_id) AS orders, COALESCE(sum(t.total), 0) AS revenue FROM sales.customers c LEFT JOIN sales.v_order_totals t ON t.customer_id = c.customer_id GROUP BY c.customer_id, c.name",
  "dependencies": [
    { "qualifiedName": "sales.customers", "external": false },
    { "qualifiedName": "sales.v_order_totals", "external": false }
  ],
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
| `columns` | array of `{ "name": string, "dataType": string }` | yes | Same as View. |
| `definition` | string, non-blank | yes | Same as View. |
| `dependencies` | array of reference | yes | Same as View. |
| `indexes` | array of Index | yes | May be empty. |
| `comment` | string, nullable | yes | `COMMENT ON MATERIALIZED VIEW`, or `null`. |

```json
{
  "id": "mvw_inventory_mv_stock_summary",
  "name": "mv_stock_summary",
  "columns": [
    { "name": "product_id", "dataType": "integer" },
    { "name": "sku", "dataType": "text" },
    { "name": "total_quantity", "dataType": "bigint" },
    { "name": "warehouses", "dataType": "bigint" }
  ],
  "definition": "SELECT p.product_id, p.sku, COALESCE(sum(s.quantity), 0) AS total_quantity, count(DISTINCT s.warehouse_id) AS warehouses FROM inventory.products p LEFT JOIN inventory.stock s USING (product_id) GROUP BY p.product_id, p.sku",
  "dependencies": [
    { "qualifiedName": "inventory.products", "external": false },
    { "qualifiedName": "inventory.stock", "external": false }
  ],
  "indexes": [
    {
      "id": "idx_inventory_mv_stock_summary_pk",
      "name": "mv_stock_summary_pk",
      "unique": true,
      "method": "btree",
      "columns": [
        { "column": "product_id", "expression": null, "operatorClass": null, "sortOrder": "asc", "nullsOrder": null }
      ],
      "predicate": null
    }
  ],
  "comment": null
}
```

### Function

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Function name. |
| `arguments` | array of Argument | yes | See Argument below. May be empty. |
| `returnType` | string, non-blank | yes | `dataType` convention above, including `trigger` for trigger functions. |
| `language` | string, non-blank | yes | `sql`, `plpgsql`, or any other registered procedural language. |
| `volatility` | string enum | yes | `"immutable"`, `"stable"`, or `"volatile"`. |
| `security` | string enum | yes | `"invoker"` or `"definer"`. |
| `sourceCode` | string, non-blank | yes | The raw function body. |
| `comment` | string, nullable | yes | `COMMENT ON FUNCTION`, or `null`. |

**Argument:**

| Field | Type | Required | Description |
|---|---|---|---|
| `name` | string, nullable | yes | `null` for an unnamed positional argument. |
| `dataType` | string, non-blank | yes | `dataType` convention above. |
| `mode` | string enum | yes | `"in"`, `"out"`, `"inout"`, or `"variadic"`. |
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
  "language": "sql",
  "volatility": "stable",
  "security": "invoker",
  "sourceCode": "SELECT COALESCE(sum(quantity * unit_price), 0) FROM sales.order_items WHERE order_id = p_order_id AND order_date = p_order_date;",
  "comment": null
}
```

### Procedure

Same shape as Function, minus `returnType` and `volatility` — procedures
have neither a SQL return type nor a volatility category; a procedure
communicates results, if any, through `out`/`inout` arguments instead.

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Procedure name. |
| `arguments` | array of Argument | yes | Same shape as Function's. May be empty. |
| `language` | string, non-blank | yes | Same as Function. |
| `security` | string enum | yes | Same as Function. |
| `sourceCode` | string, non-blank | yes | The raw procedure body. |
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
  "sourceCode": "BEGIN\n  UPDATE sales.orders\n  SET status = 'cancelled'\n  WHERE status = 'draft' AND order_date < p_before;\nEND;",
  "comment": null
}
```

### Trigger

Nested under its owning table (Table above).

| Field | Type | Required | Description |
|---|---|---|---|
| `id` | string, non-blank | yes | Identity. |
| `name` | string, non-blank | yes | Trigger name. |
| `timing` | string enum | yes | `"before"`, `"after"`, or `"insteadOf"`. |
| `events` | array of string enum | yes | One or more of `"insert"`, `"update"`, `"delete"`, `"truncate"`. |
| `level` | string enum | yes | `"row"` or `"statement"`. |
| `function` | reference | yes | The trigger function — often cross-schema (`fixtures/acme.sql`'s `audit.log_change()` fired from triggers on `sales.customers` and `inventory.stock`). |
| `columns` | array of string, nullable | yes | Column names for `UPDATE OF col1, col2, ...`; `null` when the trigger is not column-specific. |
| `whenExpression` | string, nullable | yes | The `WHEN (...)` condition, or `null`. |
| `comment` | string, nullable | yes | `COMMENT ON TRIGGER`, or `null`. |

```json
{
  "id": "trg_sales_customers_audit",
  "name": "customers_audit",
  "timing": "after",
  "events": ["insert", "update", "delete"],
  "level": "row",
  "function": { "qualifiedName": "audit.log_change", "external": false },
  "columns": null,
  "whenExpression": null,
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
| `roles` | array of string, non-blank | yes | Role names the policy applies `TO`. Roles themselves are outside FR-002's coverage list, so a policy's `roles` are plain name strings, not a modeled Role entity. |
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
| Extensions | Extension |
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

## Reserved sections (registered by later features)

These file kinds and sections are committed by name in ADR-007 and the
owning feature's spec/plan but not defined here — appended by the feature
that needs them, following `docs/reference/app-config.md`'s extension-point
pattern (owning feature, shape table, invariants, example):

- **Manifest** — owned by `specs/project-save-load/` (task 1). Lists the
  project's schema and layout files and carries project-level metadata.
- **Layout file** — owned by `specs/diagram-layout/` (task 1: positions,
  user-owned markers, per-model layout-mode flag) and completed by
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

None of these four items' shapes, file names, or starting `formatVersion`
are decided by this document. A feature adding one of them appends a new
section here, in the same style as Entity type reference above, rather than
defining it in its own spec or plan (AGENTS.md: reference docs own file/data
shapes).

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
  the model (different rhythms of change), referenced by Project directory
  overview and Reserved sections above.
- `specs/reverse-engineering/spec.md` — FR-002's entity-type coverage list
  (acceptance criterion 2) and the Entity extraction / Model handoff
  functional requirements this document's shapes and reference convention
  serve.
- `specs/reverse-engineering/plan.md` — registers this document as this
  feature's touchpoint and contract.
- `fixtures/acme.sql` — the reference database every worked example in
  Entity type reference above is drawn from.
- `docs/reference/app-config.md` — the camelCase field-naming and
  extension-point conventions this document follows for consistency across
  every reference doc in `docs/reference/`.
