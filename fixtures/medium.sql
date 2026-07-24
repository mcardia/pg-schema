-- ============================================================================
-- Medium fixture -- issue-tracker SaaS reference schema (diagram-layout
-- task 14: specs/diagram-layout/tasks.md's own reference-schema suite,
-- "medium" tier, between fixtures/acme.sql's small scale and
-- fixtures/large.sql's ~200-table scale).
-- Hand-authored (not generator-based): see fixtures/generator/src/lib.rs's
-- own module doc for the generator's own rationale, which does not apply
-- here -- this fixture is about hand-picked topological variety at a
-- calibratable mid-scale, the same reason fixtures/acme.sql itself is
-- hand-authored rather than generated.
-- Target: PostgreSQL 14+. Apply to an empty database.
--
-- Coverage map: 3 schemas (people, tracker, billing) x 22 tables · 3 enums ·
-- 2 domains · 1 composite type · 1 standalone sequence · identity + uuid
-- PKs · partial / expression / operator-class indexes · one regular and
-- one NOT VALID check constraint · views + view-on-view · materialized
-- view (+ unique index) · SQL + PL/pgSQL functions · one procedure · one
-- trigger.
--
-- Topology map (this fixture's own design goal, chosen to give the
-- task-15 calibration pass a genuinely varied topology signal: at
-- minimum a simple chain, a fan-out, and either a self-reference or a
-- cross-schema reference -- this fixture carries all four at once, not
-- a single boring shape repeated):
--   - Chain (4 tables / 3 links): tracker.workspace -> tracker.project ->
--     tracker.issue -> tracker.issue_comment.
--   - Fan-out: tracker.project fans out to milestone, label,
--     project_member, issue, webhook (5 children); tracker.issue itself
--     fans out to issue_label, issue_comment, issue_event, attachment,
--     issue_watcher (5 more children).
--   - Self-references (2): people.team.parent_team_id (team hierarchy),
--     tracker.issue.parent_issue_id (sub-issues).
--   - Cross-schema references (many): tracker.workspace/project/issue/
--     issue_comment/project_member/issue_watcher/attachment all reference
--     people.person or people.organization; billing.subscription
--     references people.organization. people.person is itself a wide
--     fan-in hub, mirroring fixtures/large.sql's core.parties precedent.
-- No RLS here by design: RLS density is fixtures/rls_heavy.sql's own
-- concern (this fixture's own design choice, kept separate for a clean
-- calibration signal per fixture).
-- ============================================================================

BEGIN;

-- ---------------------------------------------------------------- extensions
CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS citext;

-- ------------------------------------------------------------------- schemas
CREATE SCHEMA people;
CREATE SCHEMA tracker;
CREATE SCHEMA billing;

COMMENT ON SCHEMA people IS 'Organizations, teams, and people (identity)';
COMMENT ON SCHEMA tracker IS 'Workspaces, projects, and issues (the core domain)';
COMMENT ON SCHEMA billing IS 'Plans, subscriptions, and invoicing';

-- ------------------------------------------------------------ types & domains
CREATE TYPE people.member_role AS ENUM ('owner', 'admin', 'member');
CREATE TYPE tracker.project_status AS ENUM ('planning', 'active', 'archived');
CREATE TYPE tracker.issue_status AS ENUM ('open', 'in_progress', 'review', 'closed');
CREATE TYPE billing.invoice_status AS ENUM ('draft', 'sent', 'paid', 'void');

CREATE DOMAIN people.email_t AS citext
  CHECK (VALUE ~ '^[^@\s]+@[^@\s]+\.[^@\s]+$');

CREATE DOMAIN tracker.slug_t AS text
  CHECK (VALUE ~ '^[a-z0-9-]{3,40}$');

CREATE TYPE billing.address_t AS (
  line1       text,
  line2       text,
  city        text,
  region      text,
  postal_code text,
  country     text
);

-- ------------------------------------------------------ standalone sequence
CREATE SEQUENCE billing.invoice_number_seq
  START WITH 5000 INCREMENT BY 1 CACHE 20;

-- =========================================================== people schema ==
CREATE TABLE people.organization (
  organization_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  name             text NOT NULL UNIQUE,
  plan_code        text,
  created_at       timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE people.team (
  team_id         integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  organization_id integer NOT NULL REFERENCES people.organization ON DELETE CASCADE,
  parent_team_id  integer REFERENCES people.team ON DELETE SET NULL,  -- self-FK: team hierarchy
  name            text NOT NULL,
  CONSTRAINT team_name_unique_per_org UNIQUE (organization_id, name)
);

CREATE TABLE people.person (
  person_id       integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  organization_id integer NOT NULL REFERENCES people.organization ON DELETE CASCADE,
  team_id         integer REFERENCES people.team ON DELETE SET NULL,
  email           people.email_t NOT NULL UNIQUE,
  display_name    text NOT NULL,
  role            people.member_role NOT NULL DEFAULT 'member',
  created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX person_display_name_lower_idx ON people.person (lower(display_name));  -- expression index

CREATE TABLE people.team_membership (
  team_id   integer NOT NULL REFERENCES people.team ON DELETE CASCADE,
  person_id integer NOT NULL REFERENCES people.person ON DELETE CASCADE,
  role      people.member_role NOT NULL DEFAULT 'member',
  joined_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (team_id, person_id)
);

CREATE TABLE people.api_key (
  api_key_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  person_id  integer NOT NULL REFERENCES people.person ON DELETE CASCADE,
  token_hash text NOT NULL UNIQUE,
  created_at timestamptz NOT NULL DEFAULT now(),
  revoked    boolean NOT NULL DEFAULT false
);

CREATE INDEX api_key_active_idx ON people.api_key (person_id) WHERE NOT revoked;  -- partial index

-- ========================================================== tracker schema ==
CREATE TABLE tracker.workspace (
  workspace_id    integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  organization_id integer NOT NULL REFERENCES people.organization ON DELETE CASCADE,  -- cross-schema
  name            text NOT NULL,
  slug            tracker.slug_t NOT NULL UNIQUE
);

CREATE TABLE tracker.project (
  project_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  workspace_id integer NOT NULL REFERENCES tracker.workspace ON DELETE CASCADE,  -- chain hop 1
  owner_id     integer NOT NULL REFERENCES people.person ON DELETE RESTRICT,    -- cross-schema
  name         text NOT NULL,
  status       tracker.project_status NOT NULL DEFAULT 'planning',
  created_at   timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT project_name_unique_per_workspace UNIQUE (workspace_id, name)
);

CREATE TABLE tracker.milestone (
  milestone_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  project_id   integer NOT NULL REFERENCES tracker.project ON DELETE CASCADE,  -- fan child
  title        text NOT NULL,
  due_date     date
);

CREATE TABLE tracker.label (
  label_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  project_id integer NOT NULL REFERENCES tracker.project ON DELETE CASCADE,  -- fan child
  name       text NOT NULL,
  color      text NOT NULL DEFAULT '#cccccc',
  CONSTRAINT label_name_unique_per_project UNIQUE (project_id, name)
);

CREATE TABLE tracker.project_member (
  project_id integer NOT NULL REFERENCES tracker.project ON DELETE CASCADE,  -- fan child
  person_id  integer NOT NULL REFERENCES people.person ON DELETE CASCADE,    -- cross-schema
  role       people.member_role NOT NULL DEFAULT 'member',
  PRIMARY KEY (project_id, person_id)
);

CREATE TABLE tracker.issue (
  issue_id        integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  project_id      integer NOT NULL REFERENCES tracker.project ON DELETE CASCADE,  -- chain hop 2 / fan child
  milestone_id    integer REFERENCES tracker.milestone ON DELETE SET NULL,
  parent_issue_id integer REFERENCES tracker.issue ON DELETE SET NULL,  -- self-FK: sub-issues
  assignee_id     integer REFERENCES people.person ON DELETE SET NULL,       -- cross-schema
  reporter_id     integer NOT NULL REFERENCES people.person ON DELETE RESTRICT,  -- cross-schema
  status          tracker.issue_status NOT NULL DEFAULT 'open',
  priority        smallint NOT NULL DEFAULT 3,
  title           text NOT NULL,
  body            text,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT issue_priority_range CHECK (priority BETWEEN 1 AND 5)
);

-- NOT VALID check (ADR-009 hard case: constraint in NOT VALID state, like
-- fixtures/acme.sql's own customers_credit_limit_cap).
ALTER TABLE tracker.issue
  ADD CONSTRAINT issue_body_length_cap CHECK (char_length(body) <= 20000) NOT VALID;

CREATE INDEX issue_open_idx ON tracker.issue (project_id) WHERE status <> 'closed';  -- partial index
CREATE INDEX issue_title_pattern_idx ON tracker.issue (title text_pattern_ops);      -- operator-class index

CREATE TABLE tracker.issue_label (
  issue_id integer NOT NULL REFERENCES tracker.issue ON DELETE CASCADE,  -- fan child (junction)
  label_id integer NOT NULL REFERENCES tracker.label ON DELETE CASCADE,
  PRIMARY KEY (issue_id, label_id)
);

CREATE TABLE tracker.issue_comment (
  comment_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  issue_id   integer NOT NULL REFERENCES tracker.issue ON DELETE CASCADE,        -- chain hop 3
  author_id  integer NOT NULL REFERENCES people.person ON DELETE RESTRICT,      -- cross-schema
  body       text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE tracker.issue_event (
  event_id     bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  issue_id     integer NOT NULL REFERENCES tracker.issue ON DELETE CASCADE,   -- fan child
  actor_id     integer REFERENCES people.person ON DELETE SET NULL,          -- cross-schema
  event_type   text NOT NULL,
  occurred_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE tracker.attachment (
  attachment_id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  issue_id      integer NOT NULL REFERENCES tracker.issue ON DELETE CASCADE,        -- fan child
  comment_id    integer REFERENCES tracker.issue_comment ON DELETE SET NULL,
  file_url      text NOT NULL,
  uploaded_by   integer NOT NULL REFERENCES people.person ON DELETE RESTRICT,      -- cross-schema
  uploaded_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE tracker.webhook (
  webhook_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  project_id integer NOT NULL REFERENCES tracker.project ON DELETE CASCADE,  -- fan child
  url        text NOT NULL,
  secret     text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE tracker.issue_watcher (
  issue_id  integer NOT NULL REFERENCES tracker.issue ON DELETE CASCADE,   -- fan child (junction)
  person_id integer NOT NULL REFERENCES people.person ON DELETE CASCADE,   -- cross-schema
  PRIMARY KEY (issue_id, person_id)
);

-- ========================================================== billing schema ==
CREATE TABLE billing.plan (
  plan_code           text PRIMARY KEY,
  name                text NOT NULL,
  monthly_price_cents integer NOT NULL CHECK (monthly_price_cents >= 0),
  max_seats           integer NOT NULL DEFAULT 5
);

CREATE TABLE billing.subscription (
  subscription_id    integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  organization_id    integer NOT NULL REFERENCES people.organization ON DELETE CASCADE,  -- cross-schema
  plan_code           text NOT NULL REFERENCES billing.plan ON DELETE RESTRICT,
  status              text NOT NULL DEFAULT 'active'
    CHECK (status IN ('trialing', 'active', 'past_due', 'canceled')),
  current_period_end date NOT NULL
);

CREATE TABLE billing.invoice (
  invoice_id      integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  subscription_id integer NOT NULL REFERENCES billing.subscription ON DELETE CASCADE,  -- chain
  invoice_no      bigint NOT NULL DEFAULT nextval('billing.invoice_number_seq'),
  billing_address billing.address_t,
  amount_cents    integer NOT NULL DEFAULT 0,
  status          billing.invoice_status NOT NULL DEFAULT 'draft',
  issued_at       timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE billing.invoice_line (
  invoice_id   integer NOT NULL REFERENCES billing.invoice ON DELETE CASCADE,  -- chain
  line_no      integer NOT NULL,
  description  text NOT NULL,
  amount_cents integer NOT NULL,
  PRIMARY KEY (invoice_id, line_no),
  CONSTRAINT invoice_line_amount_positive CHECK (amount_cents > 0)
);

CREATE TABLE billing.payment (
  payment_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  invoice_id   integer NOT NULL REFERENCES billing.invoice ON DELETE CASCADE,  -- chain hop
  amount_cents integer NOT NULL CHECK (amount_cents > 0),
  paid_at      timestamptz NOT NULL DEFAULT now(),
  method       text NOT NULL DEFAULT 'card'
);

-- ------------------------------------------------------------------ routines
CREATE FUNCTION tracker.touch_updated_at() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  NEW.updated_at := now();
  RETURN NEW;
END;
$$;

CREATE FUNCTION tracker.issue_age_days(p_created_at timestamptz) RETURNS integer
LANGUAGE sql IMMUTABLE AS $$
  SELECT (extract(day FROM now() - p_created_at))::integer;
$$;

CREATE PROCEDURE billing.close_overdue_invoices(p_cutoff timestamptz)
LANGUAGE plpgsql AS $$
BEGIN
  UPDATE billing.invoice
  SET status = 'void'
  WHERE status = 'sent' AND issued_at < p_cutoff;
END;
$$;

-- ------------------------------------------------------------------- triggers
CREATE TRIGGER issue_touch_updated
  BEFORE UPDATE ON tracker.issue
  FOR EACH ROW EXECUTE FUNCTION tracker.touch_updated_at();

-- ---------------------------------------------------------------------- views
CREATE VIEW tracker.v_project_issue_counts AS
  SELECT p.project_id, p.name, count(i.issue_id) AS issue_count
  FROM tracker.project p
  LEFT JOIN tracker.issue i ON i.project_id = p.project_id
  GROUP BY p.project_id, p.name;

-- view depending on a view (dependency-ordering case, like
-- fixtures/acme.sql's own v_customer_revenue).
CREATE VIEW tracker.v_workspace_issue_counts AS
  SELECT w.workspace_id, w.name, sum(v.issue_count) AS issue_count
  FROM tracker.workspace w
  JOIN tracker.project p ON p.workspace_id = w.workspace_id
  JOIN tracker.v_project_issue_counts v ON v.project_id = p.project_id
  GROUP BY w.workspace_id, w.name;

-- ------------------------------------------------------------ materialized view
CREATE MATERIALIZED VIEW tracker.mv_person_activity AS
  SELECT pr.person_id,
         count(DISTINCT i.issue_id) AS issues_reported,
         count(DISTINCT c.comment_id) AS comments_made
  FROM people.person pr
  LEFT JOIN tracker.issue i ON i.reporter_id = pr.person_id
  LEFT JOIN tracker.issue_comment c ON c.author_id = pr.person_id
  GROUP BY pr.person_id
  WITH NO DATA;

CREATE UNIQUE INDEX mv_person_activity_pk ON tracker.mv_person_activity (person_id);

COMMIT;
