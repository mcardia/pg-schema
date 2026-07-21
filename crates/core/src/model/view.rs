//! [`View`]: `docs/reference/model-files.md`'s View shape. [`ViewColumn`]
//! and [`Definition`] are shared with [`super::MaterializedView`] (its
//! module docs explain which View fields it does and does not reuse).

use super::{DataType, EntityId, ObjectName, Reference, is_blank};
use thiserror::Error;

/// [`Definition`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DefinitionError {
    /// The definition was empty (or only whitespace).
    #[error("view definition must not be blank")]
    Blank,
}

/// A view or materialized view's raw defining query (`pg_get_viewdef()`
/// text, model-files.md's `definition`), carried verbatim
/// (`crate::model`'s docs: never trimmed once accepted). Its own type
/// rather than a bare `String` because model-files.md marks it
/// non-blank, matching the house pattern for every other catalog-sourced
/// non-blank string this module validates (`EntityId`, `ObjectName`,
/// `DataType`, `AccessMethod`, `Reference`'s qualified name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition(String);

impl Definition {
    /// Builds a definition from anything string-like, rejecting a blank
    /// value.
    pub fn new(value: impl Into<String>) -> Result<Self, DefinitionError> {
        let value = value.into();
        if is_blank(&value) {
            Err(DefinitionError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The raw defining query, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `WITH [CASCADED | LOCAL] CHECK OPTION` (model-files.md's
/// `checkOption`) — a closed set once present at all; `None` on
/// [`View`] when no `CHECK OPTION` is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOption {
    Cascaded,
    Local,
}

/// One entry of a view's (or materialized view's) `columns` array: its
/// derived output name, type, and an independently settable comment
/// (`COMMENT ON COLUMN view_name.column_name`, model-files.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewColumn {
    name: ObjectName,
    data_type: DataType,
    comment: Option<String>,
}

impl ViewColumn {
    pub fn new(name: ObjectName, data_type: DataType, comment: Option<String>) -> Self {
        Self {
            name,
            data_type,
            comment,
        }
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn data_type(&self) -> &DataType {
        &self.data_type
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

/// A PostgreSQL view: `id`, `name`, its derived output `columns`, the raw
/// `definition`, every table/view it `dependencies` on, an optional
/// `checkOption`, its `securityBarrier`/`securityInvoker` flags
/// (independent of each other — model-files.md documents both as
/// separately settable `WITH (...)` storage options), and an optional
/// comment. `definition` is already validated non-blank by the time a
/// [`Definition`] value exists, so construction here is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    id: EntityId,
    name: ObjectName,
    columns: Vec<ViewColumn>,
    definition: Definition,
    dependencies: Vec<Reference>,
    check_option: Option<CheckOption>,
    security_barrier: bool,
    security_invoker: bool,
    comment: Option<String>,
}

impl View {
    // Flat record, no cross-field relationship to group away — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        columns: Vec<ViewColumn>,
        definition: Definition,
        dependencies: Vec<Reference>,
        check_option: Option<CheckOption>,
        security_barrier: bool,
        security_invoker: bool,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            columns,
            definition,
            dependencies,
            check_option,
            security_barrier,
            security_invoker,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// Derived output columns, in `SELECT` order.
    pub fn columns(&self) -> &[ViewColumn] {
        &self.columns
    }

    pub fn definition(&self) -> &Definition {
        &self.definition
    }

    /// Every table or view this view reads, including cross-schema and
    /// view-on-view dependencies. May be empty structurally, though
    /// model-files.md notes this never happens in practice.
    pub fn dependencies(&self) -> &[Reference] {
        &self.dependencies
    }

    pub fn check_option(&self) -> Option<CheckOption> {
        self.check_option
    }

    pub fn security_barrier(&self) -> bool {
        self.security_barrier
    }

    pub fn security_invoker(&self) -> bool {
        self.security_invoker
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DataType, EntityId, ObjectName, Reference};
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn definition(value: &str) -> Definition {
        Definition::new(value).unwrap()
    }

    #[test]
    fn builds_a_view_and_preserves_column_order() {
        // fixtures/acme.sql's own sales.v_customer_revenue.
        let view = View::new(
            id("vw_sales_v_customer_revenue"),
            name("v_customer_revenue"),
            vec![
                ViewColumn::new(name("customer_id"), data_type("uuid"), None),
                ViewColumn::new(name("name"), data_type("text"), None),
                ViewColumn::new(name("orders"), data_type("bigint"), None),
                ViewColumn::new(name("revenue"), data_type("numeric"), None),
            ],
            definition(
                "SELECT c.customer_id, c.name, count(t.order_id) AS orders, COALESCE(sum(t.total), 0) AS revenue FROM sales.customers c LEFT JOIN sales.v_order_totals t ON t.customer_id = c.customer_id GROUP BY c.customer_id, c.name",
            ),
            vec![
                Reference::new("sales.customers", false).unwrap(),
                Reference::new("sales.v_order_totals", false).unwrap(),
            ],
            None,
            false,
            false,
            None,
        );

        let column_names: Vec<&str> = view.columns().iter().map(|c| c.name().as_str()).collect();
        assert_eq!(column_names, ["customer_id", "name", "orders", "revenue"]);
        assert!(view.definition().as_str().starts_with("SELECT"));
        let dependency_names: Vec<&str> = view
            .dependencies()
            .iter()
            .map(Reference::qualified_name)
            .collect();
        assert_eq!(
            dependency_names,
            ["sales.customers", "sales.v_order_totals"],
            "dependency order must be preserved exactly as given, not merely counted"
        );
        assert_eq!(view.check_option(), None);
        assert!(!view.security_barrier());
        assert!(!view.security_invoker());
    }

    #[test]
    fn a_view_can_declare_no_dependencies_structurally() {
        // model-files.md: "never, in practice, but structurally allowed".
        let view = View::new(
            id("vw_x"),
            name("x"),
            vec![],
            definition("SELECT 1"),
            vec![],
            None,
            false,
            false,
            None,
        );

        assert!(view.dependencies().is_empty());
    }

    #[test]
    fn a_view_can_carry_a_local_check_option() {
        // WITH LOCAL CHECK OPTION — confirmed live: reloptions =
        // {check_option=local}.
        let view = View::new(
            id("vw_x"),
            name("x"),
            vec![],
            definition("SELECT id FROM t"),
            vec![],
            Some(CheckOption::Local),
            false,
            false,
            None,
        );

        assert_eq!(view.check_option(), Some(CheckOption::Local));
    }

    #[test]
    fn a_view_can_carry_a_cascaded_check_option_distinct_from_local() {
        // WITH CASCADED CHECK OPTION — confirmed live: reloptions =
        // {check_option=cascaded}, a distinct value from `local`.
        let view = View::new(
            id("vw_x"),
            name("x"),
            vec![],
            definition("SELECT id FROM t"),
            vec![],
            Some(CheckOption::Cascaded),
            false,
            false,
            None,
        );

        assert_eq!(view.check_option(), Some(CheckOption::Cascaded));
    }

    #[test]
    fn a_view_can_be_both_security_barrier_and_security_invoker() {
        // WITH (security_barrier = true, security_invoker = true) —
        // confirmed live: independent reloptions, both settable together.
        let view = View::new(
            id("vw_x"),
            name("x"),
            vec![],
            definition("SELECT id FROM t"),
            vec![],
            None,
            true,
            true,
            None,
        );

        assert!(view.security_barrier());
        assert!(view.security_invoker());
    }

    #[test]
    fn a_view_can_be_security_barrier_without_being_security_invoker() {
        // `securityBarrier` and `securityInvoker` are independent
        // same-typed reloptions (cascade re-review of task 4: a mis-set
        // flag on either is a data-leak regression, not a cosmetic
        // error — `securityBarrier` stops leaky qualifiers being pushed
        // ahead of the view's own security-relevant WHERE clauses).
        let view = View::new(
            id("vw_x"),
            name("x"),
            vec![],
            definition("SELECT id FROM t"),
            vec![],
            None,
            true,
            false,
            None,
        );

        assert!(view.security_barrier());
        assert!(!view.security_invoker());
    }

    #[test]
    fn a_view_can_be_security_invoker_without_being_security_barrier() {
        let view = View::new(
            id("vw_x"),
            name("x"),
            vec![],
            definition("SELECT id FROM t"),
            vec![],
            None,
            false,
            true,
            None,
        );

        assert!(!view.security_barrier());
        assert!(view.security_invoker());
    }

    #[test]
    fn a_view_column_carries_its_own_comment_independent_of_the_view() {
        // COMMENT ON COLUMN view_name.column_name — legal and
        // independently settable (model-files.md).
        let column = ViewColumn::new(
            name("revenue"),
            data_type("numeric"),
            Some("Total revenue".to_string()),
        );

        assert_eq!(column.comment(), Some("Total revenue"));
    }

    #[test]
    fn rejects_a_blank_definition() {
        assert_eq!(Definition::new(""), Err(DefinitionError::Blank));
    }

    #[test]
    fn rejects_a_whitespace_only_definition() {
        assert_eq!(Definition::new("   "), Err(DefinitionError::Blank));
    }

    #[test]
    fn preserves_a_definitions_surrounding_whitespace_verbatim_once_accepted() {
        let d = Definition::new("  SELECT 1  ").unwrap();
        assert_eq!(d.as_str(), "  SELECT 1  ");
    }
}
