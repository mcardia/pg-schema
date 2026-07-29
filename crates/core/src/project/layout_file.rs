//! The layout file's canonical JSON shape (`docs/reference/model-files.md`'s
//! Layout data and Layout file sections): `formatVersion`, `layoutMode`,
//! and `schemas` (node positions grouped per schema) — `super`'s own
//! module docs explain the DTO-per-shape convention this follows.
//!
//! [`crate::layout::LayoutSnapshot`] itself holds one flat, ungrouped
//! `EntityId -> NodePosition` map (`layout::store`'s own module docs:
//! "this type makes no attempt to group positions by schema"); grouping
//! by schema for the file's own envelope (Layout file: "the envelope
//! Layout data left open") is this module's job, done here by walking
//! each schema's own diagram-layout node set — its tables, views, and
//! materialized views (Identity, model-files.md: "only tables, views, and
//! materialized views are independently positioned on the diagram
//! canvas") — to learn which schema a given node id belongs to.
//!
//! A stored position whose node id belongs to no schema in the current
//! model (its table/view/materialized view was since dropped, or renamed
//! to a fresh id, without the layout snapshot being pruned to match) is
//! silently dropped rather than written under an orphan group: every
//! `schemas[].schemaId` this writer ever emits corresponds to a real
//! per-schema model file in the same file set, matching the manifest's
//! own `schemas[].id`/`schemas[].name` invariants. This is a defensible,
//! narrow writer-side choice, not a documented model-files.md rule either
//! way — the document only fixes the *reader's* tolerant handling of a
//! stale `schemaId` it finds on load (Layout file: Invariants).

use crate::layout::{LayoutMode, LayoutSnapshot, NodePosition};
use crate::model::{EntityId, SchemaModel};
use serde::Serialize;
use std::collections::HashMap;

use super::canonical_json;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct NodePositionDto {
    node_id: String,
    x: f64,
    y: f64,
    user_owned: bool,
}

fn node_position_dto(position: &NodePosition) -> NodePositionDto {
    NodePositionDto {
        node_id: position.entity_id().as_str().to_string(),
        x: position.position().x,
        y: position.position().y,
        user_owned: position.user_owned(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SchemaLayoutGroupDto {
    schema_id: String,
    nodes: Vec<NodePositionDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LayoutFileDto {
    format_version: u32,
    layout_mode: &'static str,
    schemas: Vec<SchemaLayoutGroupDto>,
}

fn layout_mode_str(mode: LayoutMode) -> &'static str {
    match mode {
        LayoutMode::Preserve => "preserve",
        LayoutMode::Automatic => "automatic",
    }
}

/// Maps every node id diagram-layout can independently position — a
/// table, view, or materialized view — to the id of the schema it
/// belongs to (module docs above).
fn node_id_to_schema_id(schemas: &[&SchemaModel]) -> HashMap<EntityId, EntityId> {
    let mut owner = HashMap::new();
    for schema in schemas {
        for node_id in schema
            .tables()
            .iter()
            .map(|table| table.id())
            .chain(schema.views().iter().map(|view| view.id()))
            .chain(
                schema
                    .materialized_views()
                    .iter()
                    .map(|materialized_view| materialized_view.id()),
            )
        {
            owner.insert(node_id.clone(), schema.id().clone());
        }
    }
    owner
}

/// Renders `layout.json`'s canonical JSON — `schemas` groups in
/// `schemas_in_order` (already sorted by the caller, the same order and
/// tie-break `manifest::manifest_json` uses for its own `schemas` array,
/// model-files.md's Layout file Shape table: "Same ordering rule as
/// Manifest's `schemas` above"), one group per schema, always present
/// even when that schema has no positioned nodes yet (`nodes: []` — Layout
/// data: "may be empty or partial" — a writer-side choice for
/// predictability; the format equally allows omitting an empty group,
/// model-files.md's own Shape table for this array). Within a group,
/// nodes are ordered exactly as [`LayoutSnapshot::positions`] already
/// yields them — by the node's own [`EntityId`], the snapshot's own
/// storage order.
pub(super) fn layout_json(schemas_in_order: &[&SchemaModel], layout: &LayoutSnapshot) -> String {
    let node_owner = node_id_to_schema_id(schemas_in_order);

    let mut groups: Vec<SchemaLayoutGroupDto> = schemas_in_order
        .iter()
        .map(|schema| SchemaLayoutGroupDto {
            schema_id: schema.id().as_str().to_string(),
            nodes: Vec::new(),
        })
        .collect();
    let group_index: HashMap<&EntityId, usize> = schemas_in_order
        .iter()
        .enumerate()
        .map(|(index, schema)| (schema.id(), index))
        .collect();

    for position in layout.positions() {
        if let Some(schema_id) = node_owner.get(position.entity_id())
            && let Some(&index) = group_index.get(schema_id)
        {
            groups[index].nodes.push(node_position_dto(position));
        }
    }

    canonical_json(&LayoutFileDto {
        format_version: super::FORMAT_VERSION,
        layout_mode: layout_mode_str(layout.layout_mode()),
        schemas: groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Position;
    use crate::model::{EntityId, ObjectName, RowSecurity, Table};

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn schema_with_table(schema_id: &str, schema_name: &str, table_id: &str) -> SchemaModel {
        let table = Table::new(
            id(table_id),
            name("t"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    #[test]
    fn top_level_key_order_matches_the_layout_file_shape_table() {
        let json = layout_json(&[], &LayoutSnapshot::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["formatVersion", "layoutMode", "schemas"]);
    }

    #[test]
    fn stamps_format_version_1_and_defaults_layout_mode_to_preserve() {
        let json = layout_json(&[], &LayoutSnapshot::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["formatVersion"], 1);
        assert_eq!(value["layoutMode"], "preserve");
    }

    #[test]
    fn every_schema_gets_its_own_group_even_with_no_positioned_nodes() {
        let schema = schema_with_table("sch_hr", "hr", "tbl_employees");
        let json = layout_json(&[&schema], &LayoutSnapshot::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schemas"].as_array().unwrap().len(), 1);
        assert_eq!(value["schemas"][0]["schemaId"], "sch_hr");
        assert_eq!(value["schemas"][0]["nodes"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn a_node_position_is_grouped_under_its_owning_schema() {
        let schema = schema_with_table("sch_sales", "sales", "tbl_orders");
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            id("tbl_orders"),
            Position::new(240.0, 96.0),
            true,
        ));
        let json = layout_json(&[&schema], &layout);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let node = &value["schemas"][0]["nodes"][0];
        assert_eq!(node["nodeId"], "tbl_orders");
        assert_eq!(node["x"], 240.0);
        assert_eq!(node["y"], 96.0);
        assert_eq!(node["userOwned"], true);
    }

    #[test]
    fn a_node_position_key_order_matches_the_node_position_table() {
        let schema = schema_with_table("sch_sales", "sales", "tbl_orders");
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            id("tbl_orders"),
            Position::new(1.0, 2.0),
            false,
        ));
        let json = layout_json(&[&schema], &layout);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value["schemas"][0]["nodes"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["nodeId", "x", "y", "userOwned"]);
    }

    #[test]
    fn a_position_for_a_node_that_belongs_to_no_current_schema_is_dropped() {
        let schema = schema_with_table("sch_sales", "sales", "tbl_orders");
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            id("tbl_long_gone"),
            Position::new(0.0, 0.0),
            false,
        ));
        let json = layout_json(&[&schema], &layout);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schemas"][0]["nodes"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn a_schema_layout_group_key_order_matches_the_schema_layout_group_table() {
        let schema = schema_with_table("sch_hr", "hr", "tbl_employees");
        let json = layout_json(&[&schema], &LayoutSnapshot::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value["schemas"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["schemaId", "nodes"]);
    }
}
