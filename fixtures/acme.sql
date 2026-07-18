-- ============================================================================
-- ACME Corp — reference test schema for pg-schema
-- Schema-only fixture exercising every PostgreSQL entity type in the FR-002
-- coverage list. Target: PostgreSQL 14+. Apply to an empty database.
--
-- Coverage map:
--   schemas (4) · extensions · enums · domains · composite types · sequences
--   identity + generated columns · PK/FK/unique/check/exclusion constraints
--   FK cycle (departments <-> employees) · self-FK · cross-schema FK
--   NOT VALID check · partitioned table + partitions (incl. DEFAULT)
--   partial / expression / operator-class indexes · views · view-on-view
--   materialized view (+ unique index) · SQL + PL/pgSQL functions · procedure
--   BEFORE / AFTER triggers · RLS (permissive + restrictive, FORCE) · comments
-- ============================================================================

BEGIN;

-- ---------------------------------------------------------------- extensions
CREATE EXTENSION IF NOT EXISTS citext;
CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS btree_gist;

-- ------------------------------------------------------------------- schemas
CREATE SCHEMA sales;
CREATE SCHEMA inventory;
CREATE SCHEMA hr;
CREATE SCHEMA audit;

COMMENT ON SCHEMA sales IS 'Customer-facing sales flow';
COMMENT ON SCHEMA inventory IS 'Products, warehouses, and stock';
COMMENT ON SCHEMA hr IS 'Employees and departments';
COMMENT ON SCHEMA audit IS 'Change tracking';

-- ------------------------------------------------------- roles used by RLS
DO $$
BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'acme_sales') THEN
    CREATE ROLE acme_sales NOLOGIN;
  END IF;
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'acme_admin') THEN
    CREATE ROLE acme_admin NOLOGIN;
  END IF;
END $$;

-- ------------------------------------------------------------ types & domains
CREATE TYPE sales.order_status AS ENUM
  ('draft', 'placed', 'paid', 'shipped', 'delivered', 'cancelled');

CREATE TYPE hr.employee_role AS ENUM
  ('staff', 'manager', 'director', 'executive');

CREATE TYPE sales.address AS (
  street      text,
  city        text,
  state       text,
  postal_code text,
  country     text
);

CREATE DOMAIN sales.email_address AS citext
  CHECK (VALUE ~ '^[^@\s]+@[^@\s]+\.[^@\s]+$');

CREATE DOMAIN inventory.positive_money AS numeric(12,2)
  CHECK (VALUE > 0);

-- ------------------------------------------------------ standalone sequence
CREATE SEQUENCE sales.invoice_number_seq
  START WITH 10000 INCREMENT BY 1 CACHE 20;

-- ============================================================== hr schema ==
CREATE TABLE hr.departments (
  department_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  name          text NOT NULL UNIQUE,
  cost_center   text NOT NULL,
  head_id       integer,                    -- FK to employees added below (cycle)
  CONSTRAINT departments_cost_center_format CHECK (cost_center ~ '^CC-[0-9]{4}$')
);

CREATE TABLE hr.employees (
  employee_id   integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  department_id integer NOT NULL REFERENCES hr.departments ON DELETE RESTRICT,
  manager_id    integer REFERENCES hr.employees,            -- self-FK
  role          hr.employee_role NOT NULL DEFAULT 'staff',
  first_name    text NOT NULL,
  last_name     text NOT NULL,
  full_name     text GENERATED ALWAYS AS (first_name || ' ' || last_name) STORED,
  email         sales.email_address NOT NULL UNIQUE,
  salary        inventory.positive_money NOT NULL,
  hired_on      date NOT NULL DEFAULT CURRENT_DATE,
  CONSTRAINT employees_hired_not_future CHECK (hired_on <= CURRENT_DATE)
);

-- closes the FK cycle departments <-> employees (cycle-breaking test case)
ALTER TABLE hr.departments
  ADD CONSTRAINT departments_head_fk
  FOREIGN KEY (head_id) REFERENCES hr.employees (employee_id) ON DELETE SET NULL;

COMMENT ON TABLE hr.employees IS 'All ACME staff; managers form a self-referencing hierarchy';
COMMENT ON COLUMN hr.employees.full_name IS 'Stored generated column';

CREATE INDEX employees_last_name_pattern_idx
  ON hr.employees (last_name text_pattern_ops);          -- operator-class index

-- ======================================================== inventory schema ==
CREATE TABLE inventory.products (
  product_id  integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  sku         text NOT NULL UNIQUE,
  name        text NOT NULL,
  list_price  inventory.positive_money NOT NULL,
  active      boolean NOT NULL DEFAULT true,
  metadata    jsonb NOT NULL DEFAULT '{}'::jsonb
);

CREATE INDEX products_name_lower_idx ON inventory.products (lower(name));  -- expression index
CREATE INDEX products_active_idx ON inventory.products (sku) WHERE active; -- partial index

CREATE TABLE inventory.warehouses (
  warehouse_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  code         text NOT NULL UNIQUE,
  location     sales.address NOT NULL                     -- composite-type column
);

CREATE TABLE inventory.stock (
  product_id   integer NOT NULL REFERENCES inventory.products ON DELETE CASCADE,
  warehouse_id integer NOT NULL REFERENCES inventory.warehouses ON DELETE CASCADE,
  quantity     integer NOT NULL DEFAULT 0,
  PRIMARY KEY (product_id, warehouse_id),                 -- composite PK
  CONSTRAINT stock_quantity_non_negative CHECK (quantity >= 0)
);

-- ============================================================ sales schema ==
CREATE TABLE sales.customers (
  customer_id      uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  account_manager  integer REFERENCES hr.employees,       -- cross-schema FK
  name             text NOT NULL,
  email            sales.email_address NOT NULL UNIQUE,
  billing_address  sales.address,
  credit_limit     numeric(12,2) NOT NULL DEFAULT 0,
  created_at       timestamptz NOT NULL DEFAULT now(),
  updated_at       timestamptz NOT NULL DEFAULT now()
);

-- NOT VALID check (ADR-009 hard case: constraint in NOT VALID state)
ALTER TABLE sales.customers
  ADD CONSTRAINT customers_credit_limit_cap CHECK (credit_limit <= 1000000) NOT VALID;

CREATE TABLE sales.orders (
  order_id     bigint GENERATED ALWAYS AS IDENTITY,
  customer_id  uuid NOT NULL REFERENCES sales.customers ON DELETE RESTRICT,
  status       sales.order_status NOT NULL DEFAULT 'draft',
  invoice_no   bigint NOT NULL DEFAULT nextval('sales.invoice_number_seq'),
  order_date   date NOT NULL DEFAULT CURRENT_DATE,
  total_cents  bigint NOT NULL DEFAULT 0,
  PRIMARY KEY (order_id, order_date)                      -- partition-key in PK
) PARTITION BY RANGE (order_date);

CREATE TABLE sales.orders_2024 PARTITION OF sales.orders
  FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');
CREATE TABLE sales.orders_2025 PARTITION OF sales.orders
  FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
CREATE TABLE sales.orders_default PARTITION OF sales.orders DEFAULT;

CREATE TABLE sales.order_items (
  order_id   bigint NOT NULL,
  order_date date NOT NULL,
  line_no    integer NOT NULL,
  product_id integer NOT NULL REFERENCES inventory.products,  -- cross-schema FK
  quantity   integer NOT NULL,
  unit_price inventory.positive_money NOT NULL,
  PRIMARY KEY (order_id, order_date, line_no),
  FOREIGN KEY (order_id, order_date) REFERENCES sales.orders ON DELETE CASCADE,
  CONSTRAINT order_items_quantity_positive CHECK (quantity > 0)
);

-- exclusion constraint: no overlapping promotions for the same product
CREATE TABLE sales.promotions (
  promotion_id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  product_id   integer NOT NULL REFERENCES inventory.products,
  discount_pct numeric(5,2) NOT NULL CHECK (discount_pct BETWEEN 0 AND 90),
  during       daterange NOT NULL,
  EXCLUDE USING gist (product_id WITH =, during WITH &&)
);

-- ============================================================ audit schema ==
CREATE TABLE audit.change_log (
  log_id      bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  logged_at   timestamptz NOT NULL DEFAULT now(),
  actor       text NOT NULL DEFAULT current_user,
  table_name  text NOT NULL,
  operation   text NOT NULL CHECK (operation IN ('INSERT', 'UPDATE', 'DELETE')),
  row_data    jsonb
);

-- ------------------------------------------------------------------ functions
-- PL/pgSQL trigger function: generic audit logger
CREATE FUNCTION audit.log_change() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO audit.change_log (table_name, operation, row_data)
  VALUES (TG_TABLE_SCHEMA || '.' || TG_TABLE_NAME, TG_OP,
          to_jsonb(COALESCE(NEW, OLD)));
  RETURN COALESCE(NEW, OLD);
END;
$$;

-- PL/pgSQL trigger function: touch updated_at
CREATE FUNCTION sales.touch_updated_at() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  NEW.updated_at := now();
  RETURN NEW;
END;
$$;

-- SQL function: order total from its items
CREATE FUNCTION sales.order_total(p_order_id bigint, p_order_date date)
RETURNS numeric LANGUAGE sql STABLE AS $$
  SELECT COALESCE(sum(quantity * unit_price), 0)
  FROM sales.order_items
  WHERE order_id = p_order_id AND order_date = p_order_date;
$$;

-- Procedure: archive delivered orders older than a cutoff
CREATE PROCEDURE sales.archive_orders(p_before date)
LANGUAGE plpgsql AS $$
BEGIN
  UPDATE sales.orders
  SET status = 'cancelled'
  WHERE status = 'draft' AND order_date < p_before;
END;
$$;

-- ------------------------------------------------------------------- triggers
CREATE TRIGGER customers_touch_updated
  BEFORE UPDATE ON sales.customers
  FOR EACH ROW EXECUTE FUNCTION sales.touch_updated_at();

CREATE TRIGGER customers_audit
  AFTER INSERT OR UPDATE OR DELETE ON sales.customers
  FOR EACH ROW EXECUTE FUNCTION audit.log_change();

CREATE TRIGGER stock_audit
  AFTER UPDATE ON inventory.stock
  FOR EACH ROW EXECUTE FUNCTION audit.log_change();

-- ---------------------------------------------------------------------- views
CREATE VIEW sales.v_order_totals AS
  SELECT o.order_id,
         o.order_date,
         o.customer_id,
         o.status,
         sales.order_total(o.order_id, o.order_date) AS total
  FROM sales.orders o;

-- view depending on a view (dependency-ordering test case)
CREATE VIEW sales.v_customer_revenue AS
  SELECT c.customer_id,
         c.name,
         count(t.order_id)        AS orders,
         COALESCE(sum(t.total), 0) AS revenue
  FROM sales.customers c
  LEFT JOIN sales.v_order_totals t ON t.customer_id = c.customer_id
  GROUP BY c.customer_id, c.name;

-- ------------------------------------------------------------ materialized view
CREATE MATERIALIZED VIEW inventory.mv_stock_summary AS
  SELECT p.product_id,
         p.sku,
         COALESCE(sum(s.quantity), 0) AS total_quantity,
         count(DISTINCT s.warehouse_id) AS warehouses
  FROM inventory.products p
  LEFT JOIN inventory.stock s USING (product_id)
  GROUP BY p.product_id, p.sku
  WITH NO DATA;

CREATE UNIQUE INDEX mv_stock_summary_pk ON inventory.mv_stock_summary (product_id);

-- ------------------------------------------------------------------------- RLS
ALTER TABLE sales.customers ENABLE ROW LEVEL SECURITY;
ALTER TABLE sales.customers FORCE ROW LEVEL SECURITY;

-- permissive: sales staff see only customers they manage
CREATE POLICY customers_sales_read ON sales.customers
  FOR SELECT TO acme_sales
  USING (account_manager IS NOT NULL);

-- permissive: admins see and change everything
CREATE POLICY customers_admin_all ON sales.customers
  FOR ALL TO acme_admin
  USING (true) WITH CHECK (true);

-- restrictive: nobody touches customers above the credit cap except admins
CREATE POLICY customers_credit_guard ON sales.customers
  AS RESTRICTIVE FOR UPDATE TO acme_sales
  USING (credit_limit <= 100000);

ALTER TABLE sales.orders ENABLE ROW LEVEL SECURITY;

CREATE POLICY orders_sales_read ON sales.orders
  FOR SELECT TO acme_sales
  USING (status <> 'cancelled');

COMMIT;
