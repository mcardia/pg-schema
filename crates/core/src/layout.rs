//! `layout` — the diagram-layout domain: the placement (Sugiyama-style
//! layered placement, `specs/diagram-layout/tasks.md` tasks 3-6) and
//! orthogonal-routing (visibility/grid graph + A* + nudging, tasks 7-10)
//! engines ADR-010 decided to build in-house, plus the model aspect that
//! persists their output (`LayoutStore`, task 11) and the policy service
//! that governs when they run (task 12). This task (2) lays the
//! foundation both engines and the regression harness (tasks 15-16) build
//! on: [`graph::LayoutGraph`] — the topology vocabulary — and
//! [`metrics`] — the crossing-count/bend-count/path-length quality
//! measurements spec.md's acceptance criterion names, independently
//! testable ahead of either algorithm (ADR-010: "unusually
//! TDD-compatible for a hard problem"). The model aspect that persists
//! placement's output is [`store::LayoutStore`] (task 11); the policy
//! service that governs when the engines run on a model change is
//! [`mode_policy::apply_layout_mode`] (task 12); the ADR-011 snapshot/undo
//! integration over a diagram's committed arrangements is
//! [`snapshot_history::LayoutHistory`] (task 13).
//!
//! See [`graph`]'s own module docs for why [`graph::LayoutGraph`] is a
//! purpose-built topology type rather than a direct reuse of
//! [`super::model::CrossReferenceGraph`], and for how
//! [`graph::LayoutGraph::from_cross_references`] nonetheless reuses that
//! graph as the source of which FK edges exist. See [`metrics`]'s own
//! module docs for why the metric functions operate on routed connector
//! geometry alone, independent of [`graph::LayoutGraph`] or node
//! positions.

#[cfg(test)]
mod calibration;
mod graph;
mod incremental;
mod invalidation;
mod layering;
mod metrics;
mod mode_policy;
mod nudging;
mod packing;
#[cfg(test)]
mod performance;
mod placement;
#[cfg(test)]
mod regression_harness;
mod routing;
mod snapshot_history;
mod store;
mod visibility;

pub use graph::{LayoutEdge, LayoutGraph, LayoutGraphError, LayoutNode, NodeKind};
pub use incremental::place_incremental;
pub use invalidation::{ConnectorKey, NodeChange, RoutedConnectorSet, reroute_incremental};
pub use layering::{FeedbackEdge, Layering, assign_layers};
pub use metrics::{
    ConnectorPath, Point, QualityMetrics, compute_quality_metrics, crossing_count,
    total_bend_count, total_path_length,
};
pub use mode_policy::{ModelChange, apply_layout_mode};
pub use nudging::{RoutedConnector, nudge_parallel_runs, route_connector_or_fallback};
pub use packing::{connected_components, place_packed};
pub use placement::{Placement, Position, place, straight_line_crossings};
pub use routing::route_connector;
pub use snapshot_history::LayoutHistory;
pub use store::{LayoutMode, LayoutSnapshot, LayoutStore, LayoutStoreError, NodePosition};
pub use visibility::{
    NodeSize, Orientation, Rect, VisibilityEdge, VisibilityGraph, build_visibility_graph,
};
