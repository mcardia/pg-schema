//! Deterministic generator for `fixtures/large.sql` — the PRD's ~200-table
//! reverse-engineering acceptance database (`specs/reverse-engineering/
//! tasks.md` task 18; consumed, timed, by task 19's import performance
//! test).
//!
//! # Invocation
//!
//! From the workspace root:
//!
//! ```text
//! cargo run -p fixtures-generator > fixtures/large.sql
//! ```
//!
//! Regenerate and commit both the generator's own source and the refreshed
//! `fixtures/large.sql` together whenever this file changes (AGENTS.md's
//! fixtures convention: "generated fixtures commit both generator and
//! output, regenerated deterministically").
//!
//! # Why a generator, not a second hand-authored `.sql` file
//!
//! `fixtures/acme.sql` hand-demonstrates every FR-002 entity type once, in
//! a small, narratively realistic 4-schema database — the right shape for
//! reading and for feature-level correctness tests. Task 18's own database
//! is a different instrument: the PRD's "under 30 s" import target
//! (spec.md:43) needs a database at *volume* (~200 tables), which cannot be
//! hand-written the way `acme.sql` was. This generator produces that volume
//! algorithmically while still keeping every entity type wired for real, at
//! variety, not one boring table shape repeated 200 times — see the
//! coverage map below.
//!
//! # Coverage map (FR-002 / spec.md:42)
//!
//! - **Schemas (12):** 10 business schemas (`sales`, `inventory`, `hr`,
//!   `finance`, `logistics`, `marketing`, `support`, `catalog`, `billing`,
//!   `analytics`) + `core` (shared reference/audit/routines) + `ops` (the
//!   partitioning cluster).
//! - **Extensions (4), each genuinely used:** `pgcrypto` (`gen_random_uuid()`
//!   defaults), `citext` (backs `core.email_t`), `btree_gist` (the GiST
//!   exclusion constraints below), `pg_trgm` (one GIN trigram index).
//! - **Data types, per business schema:** one enum (`<schema>.<noun>_status`),
//!   one domain (`<schema>.<noun>_code_t`), one composite type
//!   (`<schema>.<noun>_address_t`); `core` adds one more enum
//!   (`core.party_kind`) and two more domains
//!   (`core.confirmation_code_t`, the citext-backed `core.email_t`).
//! - **Tables, per business schema (18 — see `write_business_schema`):**
//!   lookup, enum-column, main entity (identity PK, unique key, jsonb),
//!   composite-PK child, domain-typed column, composite-typed column,
//!   self-referencing FK (hierarchy), cross-schema FK (into
//!   `core.parties`), `NOT VALID` check, `STORED` generated column,
//!   many-to-many junction, partial index, function-backed expression
//!   index, operator-class (`text_pattern_ops`) index, GiST exclusion
//!   constraint, array + `jsonb` column, RLS (permissive x2 + restrictive +
//!   `FORCE`, on 4 of the 10 schemas), sequence-driven default. `core` adds
//!   6 shared reference/audit tables; `ops` adds one partitioned table per
//!   PostgreSQL partitioning strategy — RANGE, LIST, HASH — 4 partitions
//!   each (a `DEFAULT` partition where the strategy supports one).
//! - **Constraints:** primary keys (including composite and identity-based),
//!   foreign keys (self, cross-schema, composite, `ON DELETE` variants),
//!   unique, check (including `NOT VALID`), exclusion.
//! - **Indexes:** partial, expression (function-backed, not just a bare
//!   built-in), operator-class (btree `text_pattern_ops`, GIN
//!   `gin_trgm_ops`), plus every PK/unique-backed index.
//! - **Views (4):** 3 base views + 1 view-on-view (dependency-ordering
//!   case, like `acme.sql`'s `v_customer_revenue`).
//! - **Materialized views (2):** one populated at creation (`WITH DATA`,
//!   the default), one `WITH NO DATA` with a backing unique index (like
//!   `acme.sql`'s).
//! - **Routines:** 4 functions (2 trigger functions fanned out to 30
//!   triggers across every business schema — real trigger→function
//!   cross-reference volume — 1 expression-index function, 1
//!   view-support function), 2 procedures.
//! - **Sequences:** 10 standalone (one per business schema), plus the
//!   implicit sequence behind every `GENERATED ALWAYS AS IDENTITY` column.
//! - **RLS policies:** permissive read, permissive admin-all, restrictive
//!   update guard, `FORCE ROW LEVEL SECURITY`, on 4 of the 10 business
//!   schemas, reusing 2 shared roles (like `acme.sql`'s `acme_sales`/
//!   `acme_admin`, created the same way — an idempotent `DO` block).
//!
//! # Determinism
//!
//! `generate()` has no external input: no clock reads, no random seeds, no
//! hash-map iteration order in its own logic (`BUSINESS_SCHEMAS` is a plain
//! array, walked in declaration order). Two calls always produce
//! byte-identical output — see `tests/determinism.rs`.
//!
//! # `topology()` — this crate's own table/FK structure as typed data
//!
//! `specs/diagram-layout/tasks.md` task 15 (threshold calibration) needs a
//! `pg-schema-core::layout::LayoutGraph` for this fixture to run the
//! placement and routing engines over it. `LayoutGraph` cannot be built by
//! hand-mirroring `fixtures/large.sql` literal-by-literal the way the
//! smaller fixtures (`acme.sql`, `medium.sql`, `rls_heavy.sql`) are: at
//! ~200 tables, transcribing every table and FK by hand is impractical and
//! error-prone, and re-deriving the topology by parsing the generated SQL
//! text would add a DDL-parsing capability neither this crate nor
//! `pg-schema-core` needs for anything else. Since this generator already
//! knows, programmatically, exactly which tables and FKs it creates (the
//! per-shape pattern `write_business_schema`'s own siblings below encode),
//! [`topology`] exposes that same knowledge as plain typed data —
//! [`Topology`], [`TopologyNode`], [`TopologyEdge`] — instead of rendered
//! SQL, so a consumer builds a graph structure directly rather than through
//! a live database or a second hand-transcription. This is purely additive:
//! `generate()` and every `write_*` function above it are untouched, so
//! `tests/drift.rs` and `tests/determinism.rs` keep proving what they
//! already proved. `tests/topology_matches_generated_sql.rs` is the new
//! drift guard this addition needs — the same substring-count technique
//! `tests/coverage.rs` already uses over the real generated SQL, cross-checking
//! [`topology`]'s own node/edge counts against it so the two representations
//! (SQL text and typed structure) cannot silently drift apart.

use std::fmt::Write as _;

/// One business schema's naming vocabulary and RLS disposition.
struct SchemaSpec {
    /// Schema name.
    schema: &'static str,
    /// Singular noun for this schema's main entity (e.g. "customer"),
    /// used to name every table, type, and sequence in the schema.
    noun: &'static str,
    /// Whether this schema's `<noun>_secure` table gets RLS enabled.
    rls_enabled: bool,
}

/// The 10 business schemas, each exercising the same 18 table shapes under
/// a different domain vocabulary (see the module doc's coverage map).
const BUSINESS_SCHEMAS: [SchemaSpec; 10] = [
    SchemaSpec {
        schema: "sales",
        noun: "customer",
        rls_enabled: true,
    },
    SchemaSpec {
        schema: "inventory",
        noun: "item",
        rls_enabled: false,
    },
    SchemaSpec {
        schema: "hr",
        noun: "employee",
        rls_enabled: true,
    },
    SchemaSpec {
        schema: "finance",
        noun: "account",
        rls_enabled: true,
    },
    SchemaSpec {
        schema: "logistics",
        noun: "shipment",
        rls_enabled: false,
    },
    SchemaSpec {
        schema: "marketing",
        noun: "campaign",
        rls_enabled: false,
    },
    SchemaSpec {
        schema: "support",
        noun: "ticket",
        rls_enabled: true,
    },
    SchemaSpec {
        schema: "catalog",
        noun: "listing",
        rls_enabled: false,
    },
    SchemaSpec {
        schema: "billing",
        noun: "invoice",
        rls_enabled: false,
    },
    SchemaSpec {
        schema: "analytics",
        noun: "session",
        rls_enabled: false,
    },
];

/// Generate the fixture's full DDL text, deterministically.
pub fn generate() -> String {
    let mut sql = String::new();

    write_file_header(&mut sql);
    sql.push_str("BEGIN;\n\n");
    write_extensions(&mut sql);
    write_schemas(&mut sql);
    write_roles(&mut sql);
    write_core_schema(&mut sql);
    write_core_functions(&mut sql);
    for spec in &BUSINESS_SCHEMAS {
        write_business_schema(&mut sql, spec);
    }
    write_ops_partitions(&mut sql);
    write_procedures(&mut sql);
    write_triggers(&mut sql);
    write_views(&mut sql);
    write_materialized_views(&mut sql);
    sql.push_str("\nCOMMIT;\n");

    sql
}

/// Substitute `%SCHEMA%` and `%NOUN%` placeholders in a shape template.
///
/// Plain string replacement, not `format!`/`write!` argument substitution,
/// so the SQL literal braces the templates need (`'{}'::jsonb`, regex
/// quantifiers like `{3,20}`) never need Rust format-string escaping.
fn expand(template: &str, schema: &str, noun: &str) -> String {
    template.replace("%SCHEMA%", schema).replace("%NOUN%", noun)
}

fn write_file_header(sql: &mut String) {
    sql.push_str(
        "-- ============================================================================\n\
         -- Large fixture -- ~200-table reverse-engineering acceptance database\n\
         -- Deterministically generated by fixtures/generator (do not hand-edit --\n\
         -- regenerate with `cargo run -p fixtures-generator > fixtures/large.sql`\n\
         -- from the workspace root, see fixtures/generator/src/lib.rs's own module\n\
         -- doc for the full coverage map and design rationale).\n\
         -- Target: PostgreSQL 14+. Apply to an empty database.\n\
         -- ============================================================================\n\n",
    );
}

fn write_extensions(sql: &mut String) {
    sql.push_str(
        "-- ---------------------------------------------------------------- extensions\n\
         CREATE EXTENSION IF NOT EXISTS pgcrypto;\n\
         CREATE EXTENSION IF NOT EXISTS citext;\n\
         CREATE EXTENSION IF NOT EXISTS btree_gist;\n\
         CREATE EXTENSION IF NOT EXISTS pg_trgm;\n\n",
    );
}

fn write_schemas(sql: &mut String) {
    sql.push_str(
        "-- ------------------------------------------------------------------- schemas\n",
    );
    for spec in &BUSINESS_SCHEMAS {
        writeln!(sql, "CREATE SCHEMA {};", spec.schema).expect("writing to a String cannot fail");
    }
    sql.push_str("CREATE SCHEMA core;\nCREATE SCHEMA ops;\n\n");
    for spec in &BUSINESS_SCHEMAS {
        writeln!(
            sql,
            "COMMENT ON SCHEMA {} IS 'Business domain schema ({} entities)';",
            spec.schema, spec.noun,
        )
        .expect("writing to a String cannot fail");
    }
    sql.push_str(
        "COMMENT ON SCHEMA core IS 'Shared reference data, audit log, and cross-schema routines';\n\
         COMMENT ON SCHEMA ops IS 'High-volume operational tables exercising every partitioning strategy';\n\n",
    );
}

fn write_roles(sql: &mut String) {
    sql.push_str(
        "-- -------------------------------------------------- roles used by RLS policies\n\
         DO $$\n\
         BEGIN\n\
         \x20 IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'fixture_read_role') THEN\n\
         \x20   CREATE ROLE fixture_read_role NOLOGIN;\n\
         \x20 END IF;\n\
         \x20 IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'fixture_admin_role') THEN\n\
         \x20   CREATE ROLE fixture_admin_role NOLOGIN;\n\
         \x20 END IF;\n\
         END $$;\n\n",
    );
}

fn write_core_schema(sql: &mut String) {
    sql.push_str("-- ================================================================ core ==\n");
    sql.push_str(
        "CREATE TYPE core.party_kind AS ENUM (\n\
         \x20 'person',\n\
         \x20 'organization',\n\
         \x20 'system'\n\
         );\n\n",
    );
    sql.push_str(
        "CREATE DOMAIN core.confirmation_code_t AS text\n\
         \x20 CHECK (VALUE ~ '^[A-Z]{2}[0-9]{6}$');\n\n",
    );
    sql.push_str(
        "CREATE DOMAIN core.email_t AS citext\n\
         \x20 CHECK (VALUE ~ '^[^@\\s]+@[^@\\s]+\\.[^@\\s]+$');\n\n",
    );
    sql.push_str(
        "CREATE TABLE core.regions (\n\
         \x20 region_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 code      text NOT NULL UNIQUE,\n\
         \x20 name      text NOT NULL\n\
         );\n\n",
    );
    sql.push_str(
        "CREATE TABLE core.currencies (\n\
         \x20 currency_code char(3) PRIMARY KEY,\n\
         \x20 name          text NOT NULL,\n\
         \x20 minor_units   smallint NOT NULL DEFAULT 2\n\
         );\n\n",
    );
    sql.push_str(
        "CREATE TABLE core.parties (\n\
         \x20 party_id       integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 kind           core.party_kind NOT NULL DEFAULT 'organization',\n\
         \x20 region_id      integer REFERENCES core.regions ON DELETE SET NULL,\n\
         \x20 name           text NOT NULL,\n\
         \x20 contact_email  core.email_t NOT NULL UNIQUE,\n\
         \x20 created_at     timestamptz NOT NULL DEFAULT now()\n\
         );\n\n\
         CREATE INDEX parties_name_trgm_idx ON core.parties USING gin (name gin_trgm_ops);\n\n",
    );
    sql.push_str(
        "CREATE TABLE core.settings (\n\
         \x20 setting_key text PRIMARY KEY,\n\
         \x20 value       jsonb NOT NULL DEFAULT '{}'::jsonb,\n\
         \x20 updated_at  timestamptz NOT NULL DEFAULT now()\n\
         );\n\n",
    );
    sql.push_str(
        "CREATE TABLE core.api_keys (\n\
         \x20 api_key_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 party_id     integer NOT NULL REFERENCES core.parties ON DELETE CASCADE,\n\
         \x20 confirmation core.confirmation_code_t NOT NULL,\n\
         \x20 issued_at    timestamptz NOT NULL DEFAULT now(),\n\
         \x20 revoked      boolean NOT NULL DEFAULT false\n\
         );\n\n",
    );
    sql.push_str(
        "CREATE TABLE core.audit_log (\n\
         \x20 log_id      bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 logged_at   timestamptz NOT NULL DEFAULT now(),\n\
         \x20 actor       text NOT NULL DEFAULT current_user,\n\
         \x20 schema_name text NOT NULL,\n\
         \x20 table_name  text NOT NULL,\n\
         \x20 operation   text NOT NULL CHECK (operation IN ('INSERT', 'UPDATE', 'DELETE')),\n\
         \x20 row_data    jsonb\n\
         );\n\n",
    );
}

fn write_core_functions(sql: &mut String) {
    sql.push_str(
        "-- ------------------------------------------------------------------ routines\n",
    );
    sql.push_str(
        "CREATE FUNCTION core.log_change() RETURNS trigger\n\
         LANGUAGE plpgsql AS $$\n\
         BEGIN\n\
         \x20 INSERT INTO core.audit_log (schema_name, table_name, operation, row_data)\n\
         \x20 VALUES (TG_TABLE_SCHEMA, TG_TABLE_NAME, TG_OP, to_jsonb(COALESCE(NEW, OLD)));\n\
         \x20 RETURN COALESCE(NEW, OLD);\n\
         END;\n\
         $$;\n\n",
    );
    sql.push_str(
        "CREATE FUNCTION core.touch_updated_at() RETURNS trigger\n\
         LANGUAGE plpgsql AS $$\n\
         BEGIN\n\
         \x20 NEW.updated_at := now();\n\
         \x20 RETURN NEW;\n\
         END;\n\
         $$;\n\n",
    );
    sql.push_str(
        "CREATE FUNCTION core.normalize_code(raw text) RETURNS text\n\
         LANGUAGE sql IMMUTABLE AS $$\n\
         \x20 SELECT lower(regexp_replace(raw, '[^A-Za-z0-9]+', '-', 'g'));\n\
         $$;\n\n",
    );
    sql.push_str(
        "CREATE FUNCTION core.line_total(quantity numeric, unit_price numeric) RETURNS numeric\n\
         LANGUAGE sql IMMUTABLE AS $$\n\
         \x20 SELECT quantity * unit_price;\n\
         $$;\n\n",
    );
}

/// Emit one business schema's types, standalone sequence, and 18 tables.
fn write_business_schema(sql: &mut String, spec: &SchemaSpec) {
    let SchemaSpec {
        schema,
        noun,
        rls_enabled,
    } = *spec;

    writeln!(
        sql,
        "-- ============================================================ {schema} =="
    )
    .expect("writing to a String cannot fail");
    sql.push_str(&expand(
        "CREATE TYPE %SCHEMA%.%NOUN%_status AS ENUM (\n\
         \x20 'draft',\n\
         \x20 'active',\n\
         \x20 'archived',\n\
         \x20 'closed'\n\
         );\n\n",
        schema,
        noun,
    ));
    sql.push_str(&expand(
        "CREATE DOMAIN %SCHEMA%.%NOUN%_code_t AS text\n\
         \x20 CHECK (VALUE ~ '^[A-Z0-9_-]{3,20}$');\n\n",
        schema,
        noun,
    ));
    sql.push_str(&expand(
        "CREATE TYPE %SCHEMA%.%NOUN%_address_t AS (\n\
         \x20 line1       text,\n\
         \x20 line2       text,\n\
         \x20 city        text,\n\
         \x20 region      text,\n\
         \x20 postal_code text\n\
         );\n\n",
        schema,
        noun,
    ));
    sql.push_str(&expand(
        "CREATE SEQUENCE %SCHEMA%.%NOUN%_number_seq START WITH 1000 INCREMENT BY 1 CACHE 10;\n\n",
        schema,
        noun,
    ));

    write_shape_category(sql, schema, noun);
    write_shape_type(sql, schema, noun);
    write_shape_entity(sql, schema, noun);
    write_shape_detail(sql, schema, noun);
    write_shape_profile(sql, schema, noun);
    write_shape_address(sql, schema, noun);
    write_shape_hierarchy(sql, schema, noun);
    write_shape_link(sql, schema, noun);
    write_shape_flag(sql, schema, noun);
    write_shape_event(sql, schema, noun);
    write_shape_tag(sql, schema, noun);
    write_shape_note(sql, schema, noun);
    write_shape_search(sql, schema, noun);
    write_shape_code(sql, schema, noun);
    write_shape_booking(sql, schema, noun);
    write_shape_pricing(sql, schema, noun);
    write_shape_secure(sql, schema, noun, rls_enabled);
    write_shape_seq(sql, schema, noun);
}

// ------------------------------------------------------------- table shapes

fn write_shape_category(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.category (\n\
         \x20 category_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 code        text NOT NULL UNIQUE,\n\
         \x20 label       text NOT NULL\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_type(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_type (\n\
         \x20 %NOUN%_type_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 kind           %SCHEMA%.%NOUN%_status NOT NULL DEFAULT 'active',\n\
         \x20 description    text NOT NULL\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_entity(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN% (\n\
         \x20 %NOUN%_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 category_id integer NOT NULL REFERENCES %SCHEMA%.category ON DELETE RESTRICT,\n\
         \x20 code        text NOT NULL,\n\
         \x20 name        text NOT NULL,\n\
         \x20 status      %SCHEMA%.%NOUN%_status NOT NULL DEFAULT 'active',\n\
         \x20 is_active   boolean NOT NULL DEFAULT true,\n\
         \x20 metadata    jsonb NOT NULL DEFAULT '{}'::jsonb,\n\
         \x20 created_at  timestamptz NOT NULL DEFAULT now(),\n\
         \x20 updated_at  timestamptz NOT NULL DEFAULT now(),\n\
         \x20 CONSTRAINT %NOUN%_code_unique UNIQUE (code)\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_detail(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_detail (\n\
         \x20 %NOUN%_id  integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 line_no    integer NOT NULL,\n\
         \x20 quantity   numeric(12,2) NOT NULL,\n\
         \x20 unit_price numeric(12,2) NOT NULL,\n\
         \x20 PRIMARY KEY (%NOUN%_id, line_no),\n\
         \x20 CONSTRAINT %NOUN%_detail_quantity_positive CHECK (quantity > 0)\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_profile(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_profile (\n\
         \x20 %NOUN%_id integer PRIMARY KEY REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 ref_code  %SCHEMA%.%NOUN%_code_t NOT NULL,\n\
         \x20 notes     text\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_address(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_address (\n\
         \x20 address_id uuid PRIMARY KEY DEFAULT gen_random_uuid(),\n\
         \x20 %NOUN%_id  integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 addr       %SCHEMA%.%NOUN%_address_t NOT NULL\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_hierarchy(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_hierarchy (\n\
         \x20 node_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 parent_id integer REFERENCES %SCHEMA%.%NOUN%_hierarchy ON DELETE SET NULL,\n\
         \x20 label     text NOT NULL\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_link(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_link (\n\
         \x20 link_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 party_id  integer NOT NULL REFERENCES core.parties ON DELETE RESTRICT,\n\
         \x20 role      text NOT NULL DEFAULT 'primary'\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_flag(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_flag (\n\
         \x20 %NOUN%_id  integer PRIMARY KEY REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 is_flagged boolean NOT NULL DEFAULT false,\n\
         \x20 threshold  numeric(10,2) NOT NULL DEFAULT 0\n\
         );\n\n\
         ALTER TABLE %SCHEMA%.%NOUN%_flag\n\
         \x20 ADD CONSTRAINT %NOUN%_flag_threshold_cap CHECK (threshold <= 100000) NOT VALID;\n\n",
        schema,
        noun,
    ));
}

fn write_shape_event(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_event (\n\
         \x20 event_id    bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id   integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 amount      numeric(12,2) NOT NULL DEFAULT 0,\n\
         \x20 tax_rate    numeric(5,4) NOT NULL DEFAULT 0,\n\
         \x20 total       numeric(14,4) GENERATED ALWAYS AS (amount * (1 + tax_rate)) STORED,\n\
         \x20 occurred_at timestamptz NOT NULL DEFAULT now()\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_tag(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_tag (\n\
         \x20 %NOUN%_id   integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 category_id integer NOT NULL REFERENCES %SCHEMA%.category ON DELETE CASCADE,\n\
         \x20 tagged_at   timestamptz NOT NULL DEFAULT now(),\n\
         \x20 PRIMARY KEY (%NOUN%_id, category_id)\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_note(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_note (\n\
         \x20 note_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 body      text NOT NULL,\n\
         \x20 archived  boolean NOT NULL DEFAULT false\n\
         );\n\n\
         CREATE INDEX %NOUN%_note_active_idx\n\
         \x20 ON %SCHEMA%.%NOUN%_note (%NOUN%_id) WHERE NOT archived;\n\n",
        schema,
        noun,
    ));
}

fn write_shape_search(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_search (\n\
         \x20 search_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 headline  text NOT NULL\n\
         );\n\n\
         CREATE INDEX %NOUN%_search_headline_norm_idx\n\
         \x20 ON %SCHEMA%.%NOUN%_search (core.normalize_code(headline));\n\n",
        schema,
        noun,
    ));
}

fn write_shape_code(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_code (\n\
         \x20 code_id       integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id     integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 external_code text NOT NULL\n\
         );\n\n\
         CREATE INDEX %NOUN%_code_external_pattern_idx\n\
         \x20 ON %SCHEMA%.%NOUN%_code (external_code text_pattern_ops);\n\n",
        schema,
        noun,
    ));
}

fn write_shape_booking(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_booking (\n\
         \x20 booking_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id  integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 during     tstzrange NOT NULL,\n\
         \x20 EXCLUDE USING gist (%NOUN%_id WITH =, during WITH &&)\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_pricing(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_pricing (\n\
         \x20 pricing_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id  integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 tiers      numeric(10,2)[] NOT NULL DEFAULT '{}',\n\
         \x20 attributes jsonb NOT NULL DEFAULT '{}'::jsonb,\n\
         \x20 CONSTRAINT %NOUN%_pricing_attributes_is_object\n\
         \x20   CHECK (jsonb_typeof(attributes) = 'object')\n\
         );\n\n",
        schema,
        noun,
    ));
}

fn write_shape_secure(sql: &mut String, schema: &str, noun: &str, rls_enabled: bool) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_secure (\n\
         \x20 secure_id  integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n\
         \x20 %NOUN%_id  integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 owner_role text NOT NULL DEFAULT current_user,\n\
         \x20 sensitive  text NOT NULL\n\
         );\n\n",
        schema,
        noun,
    ));
    if !rls_enabled {
        return;
    }
    sql.push_str(&expand(
        "ALTER TABLE %SCHEMA%.%NOUN%_secure ENABLE ROW LEVEL SECURITY;\n\
         ALTER TABLE %SCHEMA%.%NOUN%_secure FORCE ROW LEVEL SECURITY;\n\n\
         CREATE POLICY %NOUN%_secure_read ON %SCHEMA%.%NOUN%_secure\n\
         \x20 FOR SELECT TO fixture_read_role\n\
         \x20 USING (true);\n\n\
         CREATE POLICY %NOUN%_secure_admin_all ON %SCHEMA%.%NOUN%_secure\n\
         \x20 FOR ALL TO fixture_admin_role\n\
         \x20 USING (true) WITH CHECK (true);\n\n\
         CREATE POLICY %NOUN%_secure_guard ON %SCHEMA%.%NOUN%_secure\n\
         \x20 AS RESTRICTIVE FOR UPDATE TO fixture_read_role\n\
         \x20 USING (owner_role = current_user);\n\n",
        schema,
        noun,
    ));
}

fn write_shape_seq(sql: &mut String, schema: &str, noun: &str) {
    sql.push_str(&expand(
        "CREATE TABLE %SCHEMA%.%NOUN%_seq (\n\
         \x20 seq_id    bigint PRIMARY KEY DEFAULT nextval('%SCHEMA%.%NOUN%_number_seq'),\n\
         \x20 %NOUN%_id integer NOT NULL REFERENCES %SCHEMA%.%NOUN% ON DELETE CASCADE,\n\
         \x20 reference text NOT NULL\n\
         );\n\n",
        schema,
        noun,
    ));
}

// -------------------------------------------------------- ops partitioning

fn write_ops_partitions(sql: &mut String) {
    sql.push_str("-- ================================================================= ops ==\n");
    sql.push_str(
        "CREATE TABLE ops.events (\n\
         \x20 event_id    bigint GENERATED ALWAYS AS IDENTITY,\n\
         \x20 occurred_at date NOT NULL,\n\
         \x20 party_id    integer REFERENCES core.parties ON DELETE SET NULL,\n\
         \x20 payload     jsonb NOT NULL DEFAULT '{}'::jsonb,\n\
         \x20 PRIMARY KEY (event_id, occurred_at)\n\
         ) PARTITION BY RANGE (occurred_at);\n\n\
         CREATE TABLE ops.events_2023 PARTITION OF ops.events\n\
         \x20 FOR VALUES FROM ('2023-01-01') TO ('2024-01-01');\n\
         CREATE TABLE ops.events_2024 PARTITION OF ops.events\n\
         \x20 FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');\n\
         CREATE TABLE ops.events_2025 PARTITION OF ops.events\n\
         \x20 FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');\n\
         CREATE TABLE ops.events_default PARTITION OF ops.events DEFAULT;\n\n",
    );
    sql.push_str(
        "CREATE TABLE ops.notifications (\n\
         \x20 notification_id bigint GENERATED ALWAYS AS IDENTITY,\n\
         \x20 channel         text NOT NULL,\n\
         \x20 party_id        integer REFERENCES core.parties ON DELETE SET NULL,\n\
         \x20 sent_at         timestamptz NOT NULL DEFAULT now(),\n\
         \x20 PRIMARY KEY (notification_id, channel)\n\
         ) PARTITION BY LIST (channel);\n\n\
         CREATE TABLE ops.notifications_email PARTITION OF ops.notifications\n\
         \x20 FOR VALUES IN ('email');\n\
         CREATE TABLE ops.notifications_sms PARTITION OF ops.notifications\n\
         \x20 FOR VALUES IN ('sms');\n\
         CREATE TABLE ops.notifications_push PARTITION OF ops.notifications\n\
         \x20 FOR VALUES IN ('push');\n\
         CREATE TABLE ops.notifications_other PARTITION OF ops.notifications DEFAULT;\n\n",
    );
    sql.push_str(
        "CREATE TABLE ops.metrics (\n\
         \x20 metric_id  bigint GENERATED ALWAYS AS IDENTITY,\n\
         \x20 subject_id integer NOT NULL,\n\
         \x20 value      numeric(14,4) NOT NULL,\n\
         \x20 PRIMARY KEY (metric_id, subject_id)\n\
         ) PARTITION BY HASH (subject_id);\n\n\
         CREATE TABLE ops.metrics_p0 PARTITION OF ops.metrics\n\
         \x20 FOR VALUES WITH (modulus 4, remainder 0);\n\
         CREATE TABLE ops.metrics_p1 PARTITION OF ops.metrics\n\
         \x20 FOR VALUES WITH (modulus 4, remainder 1);\n\
         CREATE TABLE ops.metrics_p2 PARTITION OF ops.metrics\n\
         \x20 FOR VALUES WITH (modulus 4, remainder 2);\n\
         CREATE TABLE ops.metrics_p3 PARTITION OF ops.metrics\n\
         \x20 FOR VALUES WITH (modulus 4, remainder 3);\n\n",
    );
}

// -------------------------------------------------------------- procedures

fn write_procedures(sql: &mut String) {
    sql.push_str(
        "CREATE PROCEDURE core.archive_flagged(p_threshold numeric)\n\
         LANGUAGE plpgsql AS $$\n\
         BEGIN\n\
         \x20 UPDATE sales.customer_flag\n\
         \x20 SET is_flagged = true\n\
         \x20 WHERE threshold >= p_threshold;\n\
         END;\n\
         $$;\n\n",
    );
    sql.push_str(
        "CREATE PROCEDURE core.deactivate_stale_employees(p_cutoff timestamptz)\n\
         LANGUAGE plpgsql AS $$\n\
         BEGIN\n\
         \x20 UPDATE hr.employee\n\
         \x20 SET is_active = false\n\
         \x20 WHERE updated_at < p_cutoff;\n\
         END;\n\
         $$;\n\n",
    );
}

// ----------------------------------------------------------------triggers

fn write_triggers(sql: &mut String) {
    sql.push_str(
        "-- ------------------------------------------------------------------ triggers\n",
    );
    for spec in &BUSINESS_SCHEMAS {
        let SchemaSpec { schema, noun, .. } = *spec;
        sql.push_str(&expand(
            "CREATE TRIGGER %NOUN%_touch_updated\n\
             \x20 BEFORE UPDATE ON %SCHEMA%.%NOUN%\n\
             \x20 FOR EACH ROW EXECUTE FUNCTION core.touch_updated_at();\n\n\
             CREATE TRIGGER %NOUN%_audit\n\
             \x20 AFTER INSERT OR UPDATE OR DELETE ON %SCHEMA%.%NOUN%\n\
             \x20 FOR EACH ROW EXECUTE FUNCTION core.log_change();\n\n\
             CREATE TRIGGER %NOUN%_detail_audit\n\
             \x20 AFTER INSERT OR UPDATE OR DELETE ON %SCHEMA%.%NOUN%_detail\n\
             \x20 FOR EACH ROW EXECUTE FUNCTION core.log_change();\n\n",
            schema,
            noun,
        ));
    }
}

// -------------------------------------------------------------------- views

fn write_views(sql: &mut String) {
    sql.push_str(
        "-- ---------------------------------------------------------------------- views\n",
    );
    sql.push_str(
        "CREATE VIEW core.v_party_directory AS\n\
         \x20 SELECT p.party_id, p.kind, p.name, p.contact_email, r.name AS region_name\n\
         \x20 FROM core.parties p\n\
         \x20 LEFT JOIN core.regions r USING (region_id);\n\n",
    );
    sql.push_str(
        "CREATE VIEW sales.v_customer_summary AS\n\
         \x20 SELECT c.customer_id, c.code, c.name, c.status, cat.label AS category_label\n\
         \x20 FROM sales.customer c\n\
         \x20 JOIN sales.category cat ON cat.category_id = c.category_id;\n\n",
    );
    sql.push_str(
        "CREATE VIEW finance.v_account_line_totals AS\n\
         \x20 SELECT account_id, line_no, core.line_total(quantity, unit_price) AS total\n\
         \x20 FROM finance.account_detail;\n\n",
    );
    // View-on-view (dependency-ordering case, like acme.sql's v_customer_revenue).
    sql.push_str(
        "CREATE VIEW finance.v_account_grand_totals AS\n\
         \x20 SELECT account_id, sum(total) AS grand_total\n\
         \x20 FROM finance.v_account_line_totals\n\
         \x20 GROUP BY account_id;\n\n",
    );
}

fn write_materialized_views(sql: &mut String) {
    sql.push_str(
        "-- ------------------------------------------------------------ materialized views\n",
    );
    sql.push_str(
        "CREATE MATERIALIZED VIEW inventory.mv_item_activity AS\n\
         \x20 SELECT i.item_id,\n\
         \x20        count(e.event_id) AS event_count,\n\
         \x20        COALESCE(sum(e.total), 0) AS total_amount\n\
         \x20 FROM inventory.item i\n\
         \x20 LEFT JOIN inventory.item_event e USING (item_id)\n\
         \x20 GROUP BY i.item_id;\n\n",
    );
    sql.push_str(
        "CREATE MATERIALIZED VIEW core.mv_audit_activity AS\n\
         \x20 SELECT schema_name, table_name, operation, count(*) AS event_count\n\
         \x20 FROM core.audit_log\n\
         \x20 GROUP BY schema_name, table_name, operation\n\
         \x20 WITH NO DATA;\n\n\
         CREATE UNIQUE INDEX mv_audit_activity_pk\n\
         \x20 ON core.mv_audit_activity (schema_name, table_name, operation);\n",
    );
}

// ============================================================== topology ==
// See the crate module doc's own "`topology()`" section for why this exists
// alongside `generate()` rather than replacing hand-mirrored literals for
// the smaller fixtures.

/// Which kind of diagram node one of this fixture's own entities is. Mirrors
/// `pg-schema-core::layout::NodeKind` one variant at a time; duplicated here
/// (rather than shared) because this crate cannot depend on
/// `pg-schema-core` — `pg-schema-core` depends on this crate as a
/// dev-dependency, not the other way around, so sharing the enum would
/// create a cycle. A caller building a real `LayoutGraph` maps each variant
/// onto the matching `NodeKind` one for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopologyNodeKind {
    Table,
    View,
    MaterializedView,
}

/// One node of the fixture's own table/view/materialized-view topology.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologyNode {
    /// `schema.object` — the same qualified-name convention every other
    /// fixture and `pg-schema-core::model::Reference` use.
    pub qualified_name: String,
    pub kind: TopologyNodeKind,
}

/// One foreign-key edge of the fixture's own topology: `from` is the
/// referencing table's own qualified name, `to` is the referenced table's —
/// the same source/target convention `pg-schema-core::layout::LayoutEdge`
/// uses. Endpoints may be equal (a self-referencing FK, e.g. every business
/// schema's own `%NOUN%_hierarchy.parent_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologyEdge {
    pub from: String,
    pub to: String,
}

/// The fixture's complete node set and FK edge set, as `generate()`'s SQL
/// text creates them. Node order matches [`topology`]'s own construction
/// order (core, then each business schema in [`BUSINESS_SCHEMAS`] order,
/// then `ops`, then views, then materialized views) — deterministic, like
/// `generate()` itself, since it walks the same plain array in declaration
/// order with no external input.
#[derive(Debug, Clone, Default)]
pub struct Topology {
    pub nodes: Vec<TopologyNode>,
    pub edges: Vec<TopologyEdge>,
}

/// Builds the fixture's node/edge topology from the same per-shape pattern
/// `write_business_schema` and its sibling `write_*` functions above emit as
/// SQL. See the crate module doc's "`topology()`" section for why this
/// fixture needs a programmatic path, and
/// `tests/topology_matches_generated_sql.rs` for the drift guard that keeps
/// this function's claims lined up with `generate()`'s own SQL — the
/// `CREATE TABLE`/`CREATE VIEW`/`REFERENCES` substring counts
/// `tests/coverage.rs` already asserts.
pub fn topology() -> Topology {
    let mut topology = Topology::default();
    topology_core_schema(&mut topology);
    for spec in &BUSINESS_SCHEMAS {
        topology_business_schema(&mut topology, spec);
    }
    topology_ops_partitions(&mut topology);
    topology_views(&mut topology);
    topology_materialized_views(&mut topology);
    topology
}

fn push_table(topology: &mut Topology, qualified_name: impl Into<String>) {
    topology.nodes.push(TopologyNode {
        qualified_name: qualified_name.into(),
        kind: TopologyNodeKind::Table,
    });
}

fn push_view(topology: &mut Topology, qualified_name: impl Into<String>) {
    topology.nodes.push(TopologyNode {
        qualified_name: qualified_name.into(),
        kind: TopologyNodeKind::View,
    });
}

fn push_materialized_view(topology: &mut Topology, qualified_name: impl Into<String>) {
    topology.nodes.push(TopologyNode {
        qualified_name: qualified_name.into(),
        kind: TopologyNodeKind::MaterializedView,
    });
}

fn push_edge(topology: &mut Topology, from: impl Into<String>, to: impl Into<String>) {
    topology.edges.push(TopologyEdge {
        from: from.into(),
        to: to.into(),
    });
}

/// `core`'s 6 tables (`write_core_schema` above) and its 2 FK edges:
/// `parties.region_id -> regions` and `api_keys.party_id -> parties`.
/// `currencies` and `settings` carry no FK either way.
fn topology_core_schema(topology: &mut Topology) {
    for table in [
        "regions",
        "currencies",
        "parties",
        "settings",
        "api_keys",
        "audit_log",
    ] {
        push_table(topology, format!("core.{table}"));
    }
    push_edge(topology, "core.parties", "core.regions");
    push_edge(topology, "core.api_keys", "core.parties");
}

/// One business schema's 18 tables and 18 FK edges (`write_business_schema`'s
/// own shape sequence above, each `write_shape_*` function's own
/// `REFERENCES` clause):
///
/// - `%NOUN%` references `category` (1 edge).
/// - `%NOUN%_detail`, `_profile`, `_address`, `_flag`, `_event`, `_note`,
///   `_search`, `_code`, `_booking`, `_pricing`, `_secure`, `_seq` each
///   reference `%NOUN%` alone (12 edges).
/// - `%NOUN%_hierarchy` self-references (1 edge).
/// - `%NOUN%_link` references both `%NOUN%` and `core.parties` (2 edges).
/// - `%NOUN%_tag` references both `%NOUN%` and `category` (2 edges).
///
/// 1 + 12 + 1 + 2 + 2 = 18, cross-checked in
/// `tests/topology_matches_generated_sql.rs` against `generate()`'s own
/// `REFERENCES <schema>.<noun>` / `REFERENCES <schema>.category` /
/// `REFERENCES core.parties` substring counts. `%NOUN%_type` carries no FK
/// at all — an isolated node, like `category` would be if `%NOUN%` and
/// `%NOUN%_tag` did not each pull it in.
fn topology_business_schema(topology: &mut Topology, spec: &SchemaSpec) {
    let SchemaSpec { schema, noun, .. } = *spec;
    let qualify = |table: &str| format!("{schema}.{table}");
    let entity = qualify(noun);
    let category = qualify("category");

    push_table(topology, qualify("category"));
    push_table(topology, qualify(&format!("{noun}_type")));
    push_table(topology, entity.clone());
    push_edge(topology, entity.clone(), category.clone());

    for suffix in [
        "detail", "profile", "address", "flag", "event", "note", "search", "code", "booking",
        "pricing", "secure", "seq",
    ] {
        let table = qualify(&format!("{noun}_{suffix}"));
        push_table(topology, table.clone());
        push_edge(topology, table, entity.clone());
    }

    let hierarchy = qualify(&format!("{noun}_hierarchy"));
    push_table(topology, hierarchy.clone());
    push_edge(topology, hierarchy.clone(), hierarchy);

    let link = qualify(&format!("{noun}_link"));
    push_table(topology, link.clone());
    push_edge(topology, link.clone(), entity.clone());
    push_edge(topology, link, "core.parties");

    let tag = qualify(&format!("{noun}_tag"));
    push_table(topology, tag.clone());
    push_edge(topology, tag.clone(), entity);
    push_edge(topology, tag, category);
}

/// `ops`'s 3 partitioned parents plus their 12 partitions (`write_ops_partitions`
/// above) — partitions carry no FK of their own (model-files.md: a
/// partitioned parent's own constraint is not duplicated onto its
/// partitions), so only the 2 parents that declare a `party_id` FK
/// (`events`, `notifications`) produce an edge; `metrics` has none.
fn topology_ops_partitions(topology: &mut Topology) {
    push_table(topology, "ops.events");
    for partition in [
        "events_2023",
        "events_2024",
        "events_2025",
        "events_default",
    ] {
        push_table(topology, format!("ops.{partition}"));
    }
    push_edge(topology, "ops.events", "core.parties");

    push_table(topology, "ops.notifications");
    for partition in [
        "notifications_email",
        "notifications_sms",
        "notifications_push",
        "notifications_other",
    ] {
        push_table(topology, format!("ops.{partition}"));
    }
    push_edge(topology, "ops.notifications", "core.parties");

    push_table(topology, "ops.metrics");
    for partition in ["metrics_p0", "metrics_p1", "metrics_p2", "metrics_p3"] {
        push_table(topology, format!("ops.{partition}"));
    }
}

/// The 4 views `write_views` above creates. View-on-view dependency (like
/// `finance.v_account_grand_totals` reading from
/// `finance.v_account_line_totals`) is a query dependency, not a foreign
/// key, so it produces no edge here — the same distinction
/// `pg-schema-core::layout::LayoutGraph`'s own module docs draw for
/// `CrossReferenceKind::ForeignKey` versus every other cross-reference kind.
fn topology_views(topology: &mut Topology) {
    for qualified_name in [
        "core.v_party_directory",
        "sales.v_customer_summary",
        "finance.v_account_line_totals",
        "finance.v_account_grand_totals",
    ] {
        push_view(topology, qualified_name);
    }
}

/// The 2 materialized views `write_materialized_views` above creates —
/// isolated nodes, for the same reason ordinary views are.
fn topology_materialized_views(topology: &mut Topology) {
    for qualified_name in ["inventory.mv_item_activity", "core.mv_audit_activity"] {
        push_materialized_view(topology, qualified_name);
    }
}
