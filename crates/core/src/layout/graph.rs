//! [`LayoutGraph`]: the topology one schema diagram's own placement
//! (Sugiyama-style layering, tasks 3-6) and routing (visibility graph +
//! A*, tasks 7-10) engines both operate over.
//!
//! ## Node set and edge set
//!
//! Nodes are diagram-layout's own node set (`docs/reference/model-files.md`'s
//! Layout data section: "Node positions, one per table, view, or
//! materialized view — the only entities diagram-layout independently
//! places on a schema diagram"). Edges are the FK relationships between
//! them (plan.md's technical approach: the placement engine "builds a
//! graph from the schema's tables and FK edges").
//!
//! ## Built from [`CrossReferenceGraph`], not re-derived
//!
//! [`super::super::model::CrossReferenceGraph`] (reverse-engineering task
//! 5) already resolves every FK edge an import assembled, including
//! [`CrossReferenceKind::ForeignKey`] specifically, with
//! `references_from`/`references_to` query methods. [`LayoutGraph::from_cross_references`]
//! reuses that graph as the *source* of which FK edges exist — filtered
//! to `ForeignKey`-kind edges whose target also lands inside the
//! caller-supplied node set — rather than re-deriving FK relationships
//! from raw model data (walking every [`super::super::model::Table`]'s
//! own `constraints` a second time) a second time. `CrossReferenceGraph`
//! is the right *source* for which edges exist; it is not, by itself, the
//! right *representation* for a layout algorithm to operate on directly:
//! it is keyed by qualified name (a whole-import-wide registry spanning
//! every entity kind spec.md's Entity extraction requirement lists, not
//! just diagram-layout's table/view/materialized-view node set) and
//! carries no notion of "this diagram's own node set" — a cross-schema FK
//! that `CrossReferenceGraph` correctly resolves as internal to the whole
//! import can still be irrelevant to *this* schema's own diagram, because
//! its target lives on a different schema's diagram entirely. `LayoutGraph`
//! is keyed by [`EntityId`] (matching model-files.md's Node position
//! `nodeId` field, so a later `LayoutStore`, task 11, can attach positions
//! straight to this graph's own nodes) and scoped to exactly one diagram's
//! node set.
//!
//! ## What this type deliberately does not carry
//!
//! No coordinates, no layer/rank assignment, no node dimensions: those
//! are placement/routing *output* (tasks 3-10), not topology.
//! `LayoutGraph` is the pure input graph both engines consume, designed
//! once here so neither later task re-derives it. Layer/rank assignment
//! in particular is the Sugiyama layering phase's own algorithm output
//! (task 3) — baking a mutable "current layer" slot onto this type now,
//! before that algorithm's own shape is decided, would guess at a design
//! this task is not chartered to make.

use super::super::model::{CrossReferenceGraph, CrossReferenceKind, EntityId};
use thiserror::Error;

/// Which of diagram-layout's node-set entity kinds a [`LayoutNode`]
/// represents (Layout data, model-files.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Table,
    View,
    MaterializedView,
}

/// One node of a schema diagram's layout graph: a table, view, or
/// materialized view (Layout data's node set, model-files.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutNode {
    id: EntityId,
    qualified_name: String,
    kind: NodeKind,
}

impl LayoutNode {
    /// `qualified_name` is `schema.object` (the same convention
    /// [`super::super::model::Reference`] uses) — carried here only so
    /// [`LayoutGraph::from_cross_references`] can match this node against
    /// [`CrossReferenceGraph`]'s own qualified-name-keyed edges; it is not
    /// itself part of diagram-layout's persisted Node position data
    /// (model-files.md), which keys on `id` alone.
    pub fn new(id: EntityId, qualified_name: impl Into<String>, kind: NodeKind) -> Self {
        Self {
            id,
            qualified_name: qualified_name.into(),
            kind,
        }
    }

    /// The entity's own merge identity (model-files.md's Node position
    /// `nodeId`).
    pub fn id(&self) -> &EntityId {
        &self.id
    }

    /// `schema.object`, for matching against [`CrossReferenceGraph`]'s own
    /// qualified-name-keyed edges.
    pub fn qualified_name(&self) -> &str {
        &self.qualified_name
    }

    pub fn kind(&self) -> NodeKind {
        self.kind
    }
}

/// One FK edge in a layout graph: `from` is the referencing table's own
/// id (the table carrying the FK constraint), `to` is the referenced
/// table's own id — the same source/target direction
/// [`CrossReferenceKind::ForeignKey`] itself uses. Endpoints may be equal
/// (a self-referencing FK, e.g. an `employees.manager_id` pointing back at
/// `employees` itself, is legal PostgreSQL and legal here).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutEdge {
    from: EntityId,
    to: EntityId,
}

impl LayoutEdge {
    /// The referencing table's own id.
    pub fn from(&self) -> &EntityId {
        &self.from
    }

    /// The referenced table's own id.
    pub fn to(&self) -> &EntityId {
        &self.to
    }
}

/// [`LayoutGraph::add_node`]/[`LayoutGraph::add_edge`] construction
/// failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LayoutGraphError {
    /// A node with this id was already added to the graph.
    #[error("layout graph already has a node with id {0:?}")]
    DuplicateNode(EntityId),
    /// An edge endpoint is not a node in this graph.
    #[error("layout edge endpoint {0:?} is not a node in this layout graph")]
    UnknownEndpoint(EntityId),
}

/// One schema diagram's own layout topology: nodes (Layout data's node
/// set) plus FK edges between them. See the module docs for what this
/// type deliberately excludes (coordinates, layer assignment, node
/// dimensions) and for [`LayoutGraph::from_cross_references`]'s reuse of
/// [`CrossReferenceGraph`].
#[derive(Debug, Clone, Default)]
pub struct LayoutGraph {
    nodes: Vec<LayoutNode>,
    edges: Vec<LayoutEdge>,
}

impl LayoutGraph {
    /// An empty graph: no nodes, no edges.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `node`. Rejects a node whose id already belongs to a node in
    /// this graph.
    pub fn add_node(&mut self, node: LayoutNode) -> Result<(), LayoutGraphError> {
        if self.node(node.id()).is_some() {
            return Err(LayoutGraphError::DuplicateNode(node.id().clone()));
        }
        self.nodes.push(node);
        Ok(())
    }

    /// Records an FK edge from `from` (the referencing table) to `to`
    /// (the referenced table). Rejects either endpoint if it is not
    /// already a node in this graph — every edge in a [`LayoutGraph`]
    /// connects two of its own nodes, unlike [`CrossReferenceGraph`]'s
    /// open-ended whole-import registry (module docs above). Does not
    /// deduplicate: recording the identical `(from, to)` edge twice stores
    /// it twice, matching real PostgreSQL, which allows more than one FK
    /// constraint between the same pair of tables.
    pub fn add_edge(&mut self, from: EntityId, to: EntityId) -> Result<(), LayoutGraphError> {
        if self.node(&from).is_none() {
            return Err(LayoutGraphError::UnknownEndpoint(from));
        }
        if self.node(&to).is_none() {
            return Err(LayoutGraphError::UnknownEndpoint(to));
        }
        self.edges.push(LayoutEdge { from, to });
        Ok(())
    }

    /// Every node, in the order added.
    pub fn nodes(&self) -> &[LayoutNode] {
        &self.nodes
    }

    /// Every edge, in the order added.
    pub fn edges(&self) -> &[LayoutEdge] {
        &self.edges
    }

    /// The node with this id, if this graph has one.
    pub fn node(&self, id: &EntityId) -> Option<&LayoutNode> {
        self.nodes.iter().find(|node| node.id() == id)
    }

    /// The node with this qualified name, if this graph has one.
    fn node_by_qualified_name(&self, qualified_name: &str) -> Option<&LayoutNode> {
        self.nodes
            .iter()
            .find(|node| node.qualified_name() == qualified_name)
    }

    /// Every edge whose `from` is `id`, in recording order.
    pub fn edges_from(&self, id: &EntityId) -> Vec<&LayoutEdge> {
        self.edges.iter().filter(|edge| edge.from() == id).collect()
    }

    /// Every edge whose `to` is `id`, in recording order.
    pub fn edges_to(&self, id: &EntityId) -> Vec<&LayoutEdge> {
        self.edges.iter().filter(|edge| edge.to() == id).collect()
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Builds a layout graph for one schema diagram from `nodes` (that
    /// diagram's own table/view/materialized-view node set) and
    /// `cross_references` (the whole import's already-computed FK graph)
    /// — module docs above explain the reuse. Only
    /// [`CrossReferenceKind::ForeignKey`] edges are considered; an edge
    /// whose target does not resolve to a node in `nodes` is silently
    /// skipped — whether because it lies outside the selected schemas
    /// entirely (spec.md's external-reference case) or because it lies on
    /// a *different* schema's own diagram (a cross-schema FK,
    /// `CrossReferenceGraph` resolves it as internal to the whole import,
    /// but it is still not an edge this diagram's own node set has both
    /// endpoints for) — both cases collapse to the same test here: does
    /// the target resolve to one of this diagram's own nodes.
    ///
    /// Fails with [`LayoutGraphError::DuplicateNode`] if `nodes` itself
    /// carries two nodes with the same id — a caller bug (this diagram's
    /// own node set, assembled from one [`super::super::model::SchemaModel`]'s
    /// already-unique entity ids, should never produce one).
    pub fn from_cross_references(
        nodes: impl IntoIterator<Item = LayoutNode>,
        cross_references: &CrossReferenceGraph,
    ) -> Result<Self, LayoutGraphError> {
        let mut graph = Self::new();
        for node in nodes {
            graph.add_node(node)?;
        }

        // Snapshot (id, qualified_name) pairs before mutating `graph`
        // below — `add_edge` needs `&mut graph` while the loop body still
        // needs to look up nodes by qualified name.
        let sources: Vec<(EntityId, String)> = graph
            .nodes
            .iter()
            .map(|node| (node.id().clone(), node.qualified_name().to_string()))
            .collect();

        for (source_id, source_qualified_name) in sources {
            for reference in cross_references.references_from(&source_qualified_name) {
                if reference.kind() != CrossReferenceKind::ForeignKey {
                    continue;
                }
                let Some(target_id) = graph
                    .node_by_qualified_name(reference.target().qualified_name())
                    .map(|node| node.id().clone())
                else {
                    continue;
                };
                graph
                    .add_edge(source_id.clone(), target_id)
                    .expect("source and target were both resolved from this graph's own nodes");
            }
        }

        Ok(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EntityNamespace;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn table_node(id_value: &str, qualified_name: &str) -> LayoutNode {
        LayoutNode::new(id(id_value), qualified_name, NodeKind::Table)
    }

    #[test]
    fn a_new_graph_is_empty() {
        let graph = LayoutGraph::new();
        assert_eq!(graph.node_count(), 0);
        assert_eq!(graph.edge_count(), 0);
        assert!(graph.nodes().is_empty());
        assert!(graph.edges().is_empty());
    }

    #[test]
    fn default_graph_behaves_like_a_new_one() {
        let graph = LayoutGraph::default();
        assert_eq!(graph.node_count(), 0);
    }

    #[test]
    fn add_node_makes_it_queryable() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_orders", "sales.orders"))
            .unwrap();

        assert_eq!(graph.node_count(), 1);
        let node = graph.node(&id("tbl_orders")).unwrap();
        assert_eq!(node.qualified_name(), "sales.orders");
        assert_eq!(node.kind(), NodeKind::Table);
    }

    #[test]
    fn add_node_rejects_a_duplicate_id() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_orders", "sales.orders"))
            .unwrap();

        let result = graph.add_node(table_node("tbl_orders", "sales.orders_v2"));
        assert_eq!(
            result,
            Err(LayoutGraphError::DuplicateNode(id("tbl_orders")))
        );
        // The first registration is unaffected by the rejected second one.
        assert_eq!(
            graph.node(&id("tbl_orders")).unwrap().qualified_name(),
            "sales.orders"
        );
    }

    #[test]
    fn add_edge_between_known_nodes_succeeds() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_orders", "sales.orders"))
            .unwrap();
        graph
            .add_node(table_node("tbl_customers", "sales.customers"))
            .unwrap();

        graph
            .add_edge(id("tbl_orders"), id("tbl_customers"))
            .unwrap();

        assert_eq!(graph.edge_count(), 1);
        assert_eq!(graph.edges()[0].from(), &id("tbl_orders"));
        assert_eq!(graph.edges()[0].to(), &id("tbl_customers"));
    }

    #[test]
    fn add_edge_rejects_an_unknown_from_endpoint() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_customers", "sales.customers"))
            .unwrap();

        let result = graph.add_edge(id("tbl_orders"), id("tbl_customers"));
        assert_eq!(
            result,
            Err(LayoutGraphError::UnknownEndpoint(id("tbl_orders")))
        );
        assert_eq!(graph.edge_count(), 0);
    }

    #[test]
    fn add_edge_rejects_an_unknown_to_endpoint() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_orders", "sales.orders"))
            .unwrap();

        let result = graph.add_edge(id("tbl_orders"), id("tbl_customers"));
        assert_eq!(
            result,
            Err(LayoutGraphError::UnknownEndpoint(id("tbl_customers")))
        );
    }

    #[test]
    fn add_edge_allows_a_self_referencing_edge() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_employees", "hr.employees"))
            .unwrap();

        graph
            .add_edge(id("tbl_employees"), id("tbl_employees"))
            .unwrap();

        assert_eq!(graph.edge_count(), 1);
        assert_eq!(graph.edges()[0].from(), graph.edges()[0].to());
    }

    #[test]
    fn add_edge_does_not_deduplicate() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_orders", "sales.orders"))
            .unwrap();
        graph
            .add_node(table_node("tbl_customers", "sales.customers"))
            .unwrap();

        graph
            .add_edge(id("tbl_orders"), id("tbl_customers"))
            .unwrap();
        graph
            .add_edge(id("tbl_orders"), id("tbl_customers"))
            .unwrap();

        assert_eq!(graph.edge_count(), 2);
    }

    #[test]
    fn edges_from_and_edges_to_filter_by_endpoint() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(table_node("tbl_orders", "sales.orders"))
            .unwrap();
        graph
            .add_node(table_node("tbl_customers", "sales.customers"))
            .unwrap();
        graph
            .add_node(table_node("tbl_line_items", "sales.line_items"))
            .unwrap();
        graph
            .add_edge(id("tbl_orders"), id("tbl_customers"))
            .unwrap();
        graph
            .add_edge(id("tbl_line_items"), id("tbl_customers"))
            .unwrap();
        graph
            .add_edge(id("tbl_line_items"), id("tbl_orders"))
            .unwrap();

        let from_line_items = graph.edges_from(&id("tbl_line_items"));
        assert_eq!(from_line_items.len(), 2);

        let to_customers = graph.edges_to(&id("tbl_customers"));
        assert_eq!(to_customers.len(), 2);

        assert!(graph.edges_from(&id("tbl_customers")).is_empty());
    }

    #[test]
    fn from_cross_references_builds_an_edge_for_a_foreign_key_within_the_diagram() {
        let mut cross_references = CrossReferenceGraph::new();
        cross_references
            .register_entity(EntityNamespace::Relation, "hr.employees")
            .unwrap();
        cross_references
            .register_entity(EntityNamespace::Relation, "hr.departments")
            .unwrap();
        cross_references
            .record(
                "hr.departments",
                CrossReferenceKind::ForeignKey,
                "hr.employees",
            )
            .unwrap();

        let nodes = vec![
            table_node("tbl_hr_employees", "hr.employees"),
            table_node("tbl_hr_departments", "hr.departments"),
        ];

        let graph = LayoutGraph::from_cross_references(nodes, &cross_references).unwrap();

        assert_eq!(graph.node_count(), 2);
        assert_eq!(graph.edge_count(), 1);
        assert_eq!(graph.edges()[0].from(), &id("tbl_hr_departments"));
        assert_eq!(graph.edges()[0].to(), &id("tbl_hr_employees"));
    }

    #[test]
    fn from_cross_references_ignores_non_foreign_key_edges() {
        let mut cross_references = CrossReferenceGraph::new();
        cross_references
            .register_entity(EntityNamespace::Routine, "audit.log_change")
            .unwrap();
        cross_references
            .register_entity(EntityNamespace::Relation, "sales.orders")
            .unwrap();
        cross_references
            .record(
                "sales.orders",
                CrossReferenceKind::TriggerFunction,
                "audit.log_change",
            )
            .unwrap();

        let nodes = vec![table_node("tbl_sales_orders", "sales.orders")];
        let graph = LayoutGraph::from_cross_references(nodes, &cross_references).unwrap();

        assert_eq!(graph.node_count(), 1);
        assert_eq!(graph.edge_count(), 0);
    }

    #[test]
    fn from_cross_references_skips_a_foreign_key_whose_target_is_outside_this_diagrams_node_set() {
        // Mirrors fixtures/acme.sql's cross-schema FK
        // (sales.customers.account_manager -> hr.employees): resolved
        // internal to the whole import by CrossReferenceGraph, but hr's
        // own diagram, not sales's, so absent from a `sales`-only node
        // set.
        let mut cross_references = CrossReferenceGraph::new();
        cross_references
            .register_entity(EntityNamespace::Relation, "hr.employees")
            .unwrap();
        cross_references
            .register_entity(EntityNamespace::Relation, "sales.customers")
            .unwrap();
        cross_references
            .record(
                "sales.customers",
                CrossReferenceKind::ForeignKey,
                "hr.employees",
            )
            .unwrap();

        // Only sales.customers is in this (sales-schema) diagram's own
        // node set - hr.employees belongs to a different diagram.
        let nodes = vec![table_node("tbl_sales_customers", "sales.customers")];
        let graph = LayoutGraph::from_cross_references(nodes, &cross_references).unwrap();

        assert_eq!(graph.node_count(), 1);
        assert_eq!(graph.edge_count(), 0);
    }

    #[test]
    fn from_cross_references_skips_a_genuinely_external_foreign_key() {
        let mut cross_references = CrossReferenceGraph::new();
        cross_references
            .register_entity(EntityNamespace::Relation, "sales.orders")
            .unwrap();
        cross_references
            .record(
                "sales.orders",
                CrossReferenceKind::ForeignKey,
                "other_app.legacy_customers",
            )
            .unwrap();

        let nodes = vec![table_node("tbl_sales_orders", "sales.orders")];
        let graph = LayoutGraph::from_cross_references(nodes, &cross_references).unwrap();

        assert_eq!(graph.edge_count(), 0);
    }

    #[test]
    fn from_cross_references_builds_a_self_referencing_edge() {
        // Mirrors fixtures/acme.sql's hr.employees.manager_id self-FK.
        let mut cross_references = CrossReferenceGraph::new();
        cross_references
            .register_entity(EntityNamespace::Relation, "hr.employees")
            .unwrap();
        cross_references
            .record(
                "hr.employees",
                CrossReferenceKind::ForeignKey,
                "hr.employees",
            )
            .unwrap();

        let nodes = vec![table_node("tbl_hr_employees", "hr.employees")];
        let graph = LayoutGraph::from_cross_references(nodes, &cross_references).unwrap();

        assert_eq!(graph.edge_count(), 1);
        assert_eq!(graph.edges()[0].from(), graph.edges()[0].to());
    }

    #[test]
    fn from_cross_references_rejects_a_duplicate_node_id_in_the_supplied_node_set() {
        let cross_references = CrossReferenceGraph::new();
        let nodes = vec![
            table_node("tbl_orders", "sales.orders"),
            table_node("tbl_orders", "sales.orders_dup"),
        ];

        let result = LayoutGraph::from_cross_references(nodes, &cross_references);
        assert_eq!(
            result.unwrap_err(),
            LayoutGraphError::DuplicateNode(id("tbl_orders"))
        );
    }

    #[test]
    fn views_and_materialized_views_can_be_nodes_too() {
        let mut graph = LayoutGraph::new();
        graph
            .add_node(LayoutNode::new(
                id("vw_v_customer_revenue"),
                "sales.v_customer_revenue",
                NodeKind::View,
            ))
            .unwrap();
        graph
            .add_node(LayoutNode::new(
                id("mvw_mv_stock_summary"),
                "inventory.mv_stock_summary",
                NodeKind::MaterializedView,
            ))
            .unwrap();

        assert_eq!(
            graph.node(&id("vw_v_customer_revenue")).unwrap().kind(),
            NodeKind::View
        );
        assert_eq!(
            graph.node(&id("mvw_mv_stock_summary")).unwrap().kind(),
            NodeKind::MaterializedView
        );
    }
}
