//! [`MaterializedView`]: `docs/reference/model-files.md`'s Materialized
//! view shape — the same `columns`/`definition`/`dependencies`/`comment`
//! fields as [`super::View`] (reusing [`super::ViewColumn`] and
//! [`super::Definition`] rather than duplicating their shape), plus its
//! own `populated` flag and `indexes`. Unlike View, a materialized view
//! carries no `checkOption`, `securityBarrier`, or `securityInvoker` —
//! model-files.md's Materialized view field table omits all three
//! (`WITH [CASCADED|LOCAL] CHECK OPTION` and the `security_barrier`/
//! `security_invoker` storage options are ordinary-view-only grammar), so
//! this type has no fields or accessors for them at all — a materialized
//! view is never "same shape as View" in full, only for the fields this
//! module actually carries.

use super::{Definition, EntityId, Index, ObjectName, Reference, ViewColumn};

/// A PostgreSQL materialized view: `id`, `name`, its derived output
/// `columns`, the raw `definition`, every table/view it `dependencies`
/// on, whether it is currently `populated` (`pg_class.relispopulated`),
/// its own `indexes`, and an optional comment. Every component is
/// already valid on the way in, so construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedView {
    id: EntityId,
    name: ObjectName,
    columns: Vec<ViewColumn>,
    definition: Definition,
    dependencies: Vec<Reference>,
    populated: bool,
    indexes: Vec<Index>,
    comment: Option<String>,
}

impl MaterializedView {
    // Flat record, no cross-field relationship to group away — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        columns: Vec<ViewColumn>,
        definition: Definition,
        dependencies: Vec<Reference>,
        populated: bool,
        indexes: Vec<Index>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            columns,
            definition,
            dependencies,
            populated,
            indexes,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// Derived output columns, in `SELECT` order — same shape as
    /// [`super::View::columns`].
    pub fn columns(&self) -> &[ViewColumn] {
        &self.columns
    }

    pub fn definition(&self) -> &Definition {
        &self.definition
    }

    /// Every table or view this materialized view reads — same shape as
    /// [`super::View::dependencies`].
    pub fn dependencies(&self) -> &[Reference] {
        &self.dependencies
    }

    /// `pg_class.relispopulated` — `false` when created `WITH NO DATA`
    /// and never subsequently `REFRESH`ed (model-files.md).
    pub fn populated(&self) -> bool {
        self.populated
    }

    /// Indexes this materialized view carries, including any unique
    /// index — a materialized view never carries constraints or triggers
    /// (model-files.md).
    pub fn indexes(&self) -> &[Index] {
        &self.indexes
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        AccessMethod, ColumnOrExpression, DataType, EntityId, Index, IndexColumn, ObjectName,
        Reference,
    };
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

    fn a_unique_index_on(column_name: &str) -> Index {
        Index::new(
            id("idx_inventory_mv_stock_summary_pk"),
            name("mv_stock_summary_pk"),
            true,
            AccessMethod::new("btree").unwrap(),
            vec![IndexColumn::new(
                ColumnOrExpression::Column(column_name.to_string()),
                None,
                None,
                None,
                None,
            )],
            vec![],
            false,
            None,
        )
    }

    #[test]
    fn builds_a_materialized_view_and_preserves_column_and_index_order() {
        // fixtures/acme.sql's own inventory.mv_stock_summary — created
        // WITH NO DATA, so `populated` is false.
        let mv = MaterializedView::new(
            id("mvw_inventory_mv_stock_summary"),
            name("mv_stock_summary"),
            vec![
                ViewColumn::new(name("product_id"), data_type("integer"), None),
                ViewColumn::new(name("sku"), data_type("text"), None),
                ViewColumn::new(name("total_quantity"), data_type("bigint"), None),
                ViewColumn::new(name("warehouses"), data_type("bigint"), None),
            ],
            definition(
                "SELECT p.product_id, p.sku, COALESCE(sum(s.quantity), 0) AS total_quantity, count(DISTINCT s.warehouse_id) AS warehouses FROM inventory.products p LEFT JOIN inventory.stock s USING (product_id) GROUP BY p.product_id, p.sku",
            ),
            vec![
                Reference::new("inventory.products", false).unwrap(),
                Reference::new("inventory.stock", false).unwrap(),
            ],
            false,
            vec![a_unique_index_on("product_id")],
            None,
        );

        let column_names: Vec<&str> = mv.columns().iter().map(|c| c.name().as_str()).collect();
        assert_eq!(
            column_names,
            ["product_id", "sku", "total_quantity", "warehouses"]
        );
        assert!(!mv.populated());
        assert_eq!(mv.indexes().len(), 1);
        assert_eq!(mv.indexes()[0].name().as_str(), "mv_stock_summary_pk");
    }

    #[test]
    fn a_refreshed_materialized_view_is_populated() {
        // REFRESH MATERIALIZED VIEW (or created without WITH NO DATA) —
        // relispopulated = true.
        let mv = MaterializedView::new(
            id("mvw_x"),
            name("x"),
            vec![],
            definition("SELECT 1"),
            vec![],
            true,
            vec![],
            None,
        );

        assert!(mv.populated());
    }

    #[test]
    fn a_materialized_view_can_have_no_indexes_structurally() {
        let mv = MaterializedView::new(
            id("mvw_x"),
            name("x"),
            vec![],
            definition("SELECT 1"),
            vec![],
            false,
            vec![],
            None,
        );

        assert!(mv.indexes().is_empty());
    }
}
