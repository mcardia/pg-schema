-- ============================================================================
-- RLS-heavy fixture -- multi-role clinic records reference schema
-- (diagram-layout task 14: specs/diagram-layout/tasks.md's own
-- reference-schema suite, "RLS-heavy" tier).
-- Hand-authored: dense, varied CREATE POLICY structure is far more natural
-- to author with real business-domain content than to template-generate --
-- see this file's own module doc rationale in the task's own brief and
-- fixtures/generator/src/lib.rs's module doc for the contrasting case
-- where generation *does* pay off (raw volume, not hand-picked structure).
-- RLS DDL shape (ENABLE/FORCE ROW LEVEL SECURITY, CREATE POLICY with
-- USING/WITH CHECK, PERMISSIVE/RESTRICTIVE, role lists) follows the same
-- precedent already established live against fixtures/acme.sql and
-- fixtures/large.sql (crates/adapter-pg/tests/
-- triggers_sequences_rls_integration.rs; fixtures/generator/src/lib.rs's
-- own write_shape_secure).
-- Target: PostgreSQL 14+. Apply to an empty database.
--
-- Sizing: a single schema, 12 tables (small on purpose -- this
-- fixture's own design choice: its defining trait is RLS *density*, not
-- table-count scale, which fixtures/medium.sql and fixtures/large.sql
-- already own).
--
-- RLS coverage map:
--   - 4 distinct roles: clinic_frontdesk, clinic_clinician, clinic_billing,
--     clinic_admin.
--   - 10 of the 12 tables carry RLS (clinic.tenant and clinic.staff are
--     directory/reference tables and deliberately carry none, for
--     contrast); 6 of those 10 add FORCE ROW LEVEL SECURITY, 4 do not --
--     varied, not blanket.
--   - 27 CREATE POLICY statements total, spanning every polcmd
--     (SELECT/UPDATE/DELETE/ALL), permissive and restrictive (3
--     restrictive: patient_no_delete_guard, clinical_note_sensitive_guard,
--     insurance_claim_write_guard), single-role and multi-role TO lists
--     (consent_form_clinician_admin lists two roles), and three tables
--     (clinical_note, consent_form, audit_log) that deliberately omit a
--     policy for one or more roles entirely -- default-deny by omission,
--     the PHI-realistic case, not just "everyone sees everything but
--     admin".
-- ============================================================================

BEGIN;

-- ---------------------------------------------------------------- extensions
CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS citext;

-- ------------------------------------------------------------------- schema
CREATE SCHEMA clinic;

COMMENT ON SCHEMA clinic IS 'Multi-tenant clinic records: patients, encounters, billing';

-- -------------------------------------------------------------------- roles
DO $$
BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'clinic_frontdesk') THEN
    CREATE ROLE clinic_frontdesk NOLOGIN;
  END IF;
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'clinic_clinician') THEN
    CREATE ROLE clinic_clinician NOLOGIN;
  END IF;
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'clinic_billing') THEN
    CREATE ROLE clinic_billing NOLOGIN;
  END IF;
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'clinic_admin') THEN
    CREATE ROLE clinic_admin NOLOGIN;
  END IF;
END $$;

-- ------------------------------------------------------------ types & domains
CREATE TYPE clinic.staff_role AS ENUM ('frontdesk', 'clinician', 'billing', 'admin');
CREATE TYPE clinic.encounter_status AS ENUM ('scheduled', 'in_progress', 'completed', 'cancelled');
CREATE TYPE clinic.appointment_status AS ENUM
  ('scheduled', 'checked_in', 'completed', 'no_show', 'cancelled');
CREATE TYPE clinic.invoice_status AS ENUM ('draft', 'sent', 'paid', 'void');
CREATE TYPE clinic.claim_status AS ENUM ('submitted', 'accepted', 'denied', 'closed');

CREATE DOMAIN clinic.email_t AS citext
  CHECK (VALUE ~ '^[^@\s]+@[^@\s]+\.[^@\s]+$');

-- ============================================================= clinic schema ==
CREATE TABLE clinic.tenant (
  clinic_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  name      text NOT NULL UNIQUE
);

CREATE TABLE clinic.staff (
  staff_id  integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  tenant_id integer NOT NULL REFERENCES clinic.tenant ON DELETE CASCADE,
  name      text NOT NULL,
  role      clinic.staff_role NOT NULL,
  email     clinic.email_t NOT NULL UNIQUE
);

CREATE TABLE clinic.patient (
  patient_id     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  tenant_id      integer NOT NULL REFERENCES clinic.tenant ON DELETE CASCADE,
  mrn            text NOT NULL,
  name           text NOT NULL,
  dob            date NOT NULL,
  contact_email  clinic.email_t,
  created_at     timestamptz NOT NULL DEFAULT now(),
  updated_at     timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT patient_mrn_unique_per_tenant UNIQUE (tenant_id, mrn)
);

CREATE INDEX patient_name_lower_idx ON clinic.patient (lower(name));  -- expression index

CREATE TABLE clinic.encounter (
  encounter_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  patient_id     uuid NOT NULL REFERENCES clinic.patient ON DELETE CASCADE,
  clinician_id   integer NOT NULL REFERENCES clinic.staff ON DELETE RESTRICT,
  encounter_date date NOT NULL DEFAULT CURRENT_DATE,
  reason         text NOT NULL,
  status         clinic.encounter_status NOT NULL DEFAULT 'scheduled'
);

CREATE TABLE clinic.clinical_note (
  note_id       integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  encounter_id  integer NOT NULL REFERENCES clinic.encounter ON DELETE CASCADE,
  author_id     integer NOT NULL REFERENCES clinic.staff ON DELETE RESTRICT,
  body          text NOT NULL,
  is_sensitive  boolean NOT NULL DEFAULT false,
  created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE clinic.prescription (
  prescription_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  patient_id      uuid NOT NULL REFERENCES clinic.patient ON DELETE CASCADE,
  clinician_id    integer NOT NULL REFERENCES clinic.staff ON DELETE RESTRICT,
  medication      text NOT NULL,
  dosage          text NOT NULL,
  issued_at       timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE clinic.invoice (
  invoice_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  patient_id   uuid NOT NULL REFERENCES clinic.patient ON DELETE RESTRICT,
  encounter_id integer REFERENCES clinic.encounter ON DELETE SET NULL,
  amount_cents integer NOT NULL DEFAULT 0,
  status       clinic.invoice_status NOT NULL DEFAULT 'draft'
);

-- NOT VALID check (ADR-009 hard case: constraint in NOT VALID state, like
-- fixtures/acme.sql's own customers_credit_limit_cap).
ALTER TABLE clinic.invoice
  ADD CONSTRAINT invoice_amount_non_negative CHECK (amount_cents >= 0) NOT VALID;

CREATE INDEX invoice_open_idx ON clinic.invoice (patient_id) WHERE status <> 'void';  -- partial index

CREATE TABLE clinic.appointment (
  appointment_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  patient_id     uuid NOT NULL REFERENCES clinic.patient ON DELETE CASCADE,
  clinician_id   integer NOT NULL REFERENCES clinic.staff ON DELETE RESTRICT,
  scheduled_at   timestamptz NOT NULL,
  status         clinic.appointment_status NOT NULL DEFAULT 'scheduled'
);

CREATE TABLE clinic.consent_form (
  consent_form_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  patient_id       uuid NOT NULL REFERENCES clinic.patient ON DELETE CASCADE,
  form_type        text NOT NULL,
  signed_at        timestamptz,
  document_url     text
);

CREATE TABLE clinic.insurance_claim (
  claim_id      integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  invoice_id    integer NOT NULL REFERENCES clinic.invoice ON DELETE CASCADE,
  payer_name    text NOT NULL,
  claim_status  clinic.claim_status NOT NULL DEFAULT 'submitted',
  submitted_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE clinic.lab_result (
  lab_result_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  encounter_id  integer NOT NULL REFERENCES clinic.encounter ON DELETE CASCADE,
  patient_id    uuid NOT NULL REFERENCES clinic.patient ON DELETE CASCADE,
  test_name     text NOT NULL,
  result_value  numeric(10,3),
  is_abnormal   boolean NOT NULL DEFAULT false,
  resulted_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE clinic.audit_log (
  log_id      bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  logged_at   timestamptz NOT NULL DEFAULT now(),
  actor       text NOT NULL DEFAULT current_user,
  table_name  text NOT NULL,
  operation   text NOT NULL CHECK (operation IN ('INSERT', 'UPDATE', 'DELETE')),
  row_data    jsonb
);

-- ------------------------------------------------------------------ routines
CREATE FUNCTION clinic.touch_updated_at() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  NEW.updated_at := now();
  RETURN NEW;
END;
$$;

-- ------------------------------------------------------------------- triggers
CREATE TRIGGER patient_touch_updated
  BEFORE UPDATE ON clinic.patient
  FOR EACH ROW EXECUTE FUNCTION clinic.touch_updated_at();

-- ---------------------------------------------------------------------- views
CREATE VIEW clinic.v_upcoming_appointments AS
  SELECT a.appointment_id, a.patient_id, a.clinician_id, a.scheduled_at
  FROM clinic.appointment a
  WHERE a.status = 'scheduled' AND a.scheduled_at > now();

-- ------------------------------------------------------------------------- RLS
-- clinic.tenant and clinic.staff carry no RLS at all (module doc above,
-- "for contrast") -- every table below does.

-- -- patient: permissive tenant-scoped read (3 roles), admin all,
-- -- frontdesk-only write, restrictive delete guard (2 roles).
ALTER TABLE clinic.patient ENABLE ROW LEVEL SECURITY;
ALTER TABLE clinic.patient FORCE ROW LEVEL SECURITY;

CREATE POLICY patient_tenant_read ON clinic.patient
  FOR SELECT TO clinic_frontdesk, clinic_clinician, clinic_billing
  USING (tenant_id = current_setting('clinic.tenant_id', true)::int);

CREATE POLICY patient_admin_all ON clinic.patient
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

CREATE POLICY patient_frontdesk_write ON clinic.patient
  FOR UPDATE TO clinic_frontdesk
  USING (tenant_id = current_setting('clinic.tenant_id', true)::int)
  WITH CHECK (tenant_id = current_setting('clinic.tenant_id', true)::int);

CREATE POLICY patient_no_delete_guard ON clinic.patient
  AS RESTRICTIVE FOR DELETE TO clinic_frontdesk, clinic_clinician
  USING (false);

-- -- encounter: no FORCE, own-record read for clinicians, admin all,
-- -- frontdesk read for scheduling purposes.
ALTER TABLE clinic.encounter ENABLE ROW LEVEL SECURITY;

CREATE POLICY encounter_clinician_own ON clinic.encounter
  FOR SELECT TO clinic_clinician
  USING (clinician_id = current_setting('clinic.staff_id', true)::int);

CREATE POLICY encounter_admin_all ON clinic.encounter
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

CREATE POLICY encounter_frontdesk_read ON clinic.encounter
  FOR SELECT TO clinic_frontdesk
  USING (true);

-- -- clinical_note: PHI-sensitive -- author-or-admin only, restrictive
-- -- guard on sensitive notes; clinic_frontdesk and clinic_billing get no
-- -- policy at all (default-deny by omission).
ALTER TABLE clinic.clinical_note ENABLE ROW LEVEL SECURITY;
ALTER TABLE clinic.clinical_note FORCE ROW LEVEL SECURITY;

CREATE POLICY clinical_note_author_or_admin ON clinic.clinical_note
  FOR ALL TO clinic_clinician
  USING (author_id = current_setting('clinic.staff_id', true)::int)
  WITH CHECK (author_id = current_setting('clinic.staff_id', true)::int);

CREATE POLICY clinical_note_admin_all ON clinic.clinical_note
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

CREATE POLICY clinical_note_sensitive_guard ON clinic.clinical_note
  AS RESTRICTIVE FOR SELECT TO clinic_clinician
  USING (NOT is_sensitive OR author_id = current_setting('clinic.staff_id', true)::int);

-- -- prescription: clinician-issued-only, admin all, billing read for
-- -- insurance purposes.
ALTER TABLE clinic.prescription ENABLE ROW LEVEL SECURITY;
ALTER TABLE clinic.prescription FORCE ROW LEVEL SECURITY;

CREATE POLICY prescription_clinician_issue ON clinic.prescription
  FOR ALL TO clinic_clinician
  USING (clinician_id = current_setting('clinic.staff_id', true)::int)
  WITH CHECK (clinician_id = current_setting('clinic.staff_id', true)::int);

CREATE POLICY prescription_admin_all ON clinic.prescription
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

CREATE POLICY prescription_billing_read ON clinic.prescription
  FOR SELECT TO clinic_billing
  USING (true);

-- -- invoice: no FORCE, billing manages, admin all, frontdesk read
-- -- (non-void only).
ALTER TABLE clinic.invoice ENABLE ROW LEVEL SECURITY;

CREATE POLICY invoice_billing_all ON clinic.invoice
  FOR ALL TO clinic_billing
  USING (true) WITH CHECK (true);

CREATE POLICY invoice_admin_all ON clinic.invoice
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

CREATE POLICY invoice_frontdesk_read ON clinic.invoice
  FOR SELECT TO clinic_frontdesk
  USING (status <> 'void');

-- -- appointment: no FORCE, frontdesk manages scheduling, clinician reads
-- -- own, admin all.
ALTER TABLE clinic.appointment ENABLE ROW LEVEL SECURITY;

CREATE POLICY appointment_frontdesk_all ON clinic.appointment
  FOR ALL TO clinic_frontdesk
  USING (true) WITH CHECK (true);

CREATE POLICY appointment_clinician_own ON clinic.appointment
  FOR SELECT TO clinic_clinician
  USING (clinician_id = current_setting('clinic.staff_id', true)::int);

CREATE POLICY appointment_admin_all ON clinic.appointment
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

-- -- consent_form: single multi-role policy (clinician + admin only);
-- -- frontdesk and billing get no policy at all.
ALTER TABLE clinic.consent_form ENABLE ROW LEVEL SECURITY;
ALTER TABLE clinic.consent_form FORCE ROW LEVEL SECURITY;

CREATE POLICY consent_form_clinician_admin ON clinic.consent_form
  FOR ALL TO clinic_clinician, clinic_admin
  USING (true) WITH CHECK (true);

-- -- insurance_claim: no FORCE, billing manages, admin all, restrictive
-- -- guard blocking updates to closed claims.
ALTER TABLE clinic.insurance_claim ENABLE ROW LEVEL SECURITY;

CREATE POLICY insurance_claim_billing_all ON clinic.insurance_claim
  FOR ALL TO clinic_billing
  USING (true) WITH CHECK (true);

CREATE POLICY insurance_claim_admin_all ON clinic.insurance_claim
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

CREATE POLICY insurance_claim_write_guard ON clinic.insurance_claim
  AS RESTRICTIVE FOR UPDATE TO clinic_billing
  USING (claim_status <> 'closed');

-- -- lab_result: clinician all, frontdesk limited to non-abnormal results,
-- -- admin all.
ALTER TABLE clinic.lab_result ENABLE ROW LEVEL SECURITY;
ALTER TABLE clinic.lab_result FORCE ROW LEVEL SECURITY;

CREATE POLICY lab_result_clinician_all ON clinic.lab_result
  FOR ALL TO clinic_clinician
  USING (true) WITH CHECK (true);

CREATE POLICY lab_result_frontdesk_limited_read ON clinic.lab_result
  FOR SELECT TO clinic_frontdesk
  USING (NOT is_abnormal);

CREATE POLICY lab_result_admin_all ON clinic.lab_result
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

-- -- audit_log: admin-only, every other role gets no policy at all.
ALTER TABLE clinic.audit_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE clinic.audit_log FORCE ROW LEVEL SECURITY;

CREATE POLICY audit_log_admin_all ON clinic.audit_log
  FOR ALL TO clinic_admin
  USING (true) WITH CHECK (true);

COMMIT;
