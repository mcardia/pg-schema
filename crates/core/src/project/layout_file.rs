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

use crate::layout::{LayoutMode, LayoutSnapshot, NodePosition, Position};
use crate::model::{EntityId, IdentityError, SchemaModel};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

use super::canonical_json;
use super::unknown_fields::{EntityKind, UnknownFields};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct NodePositionDto {
    node_id: String,
    x: f64,
    y: f64,
    user_owned: bool,
    /// Unrecognized fields this node position's own `nodeId` had captured
    /// on a prior load (`super::unknown_fields`'s own module docs).
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn node_position_dto(position: &NodePosition, unknown: &UnknownFields) -> NodePositionDto {
    NodePositionDto {
        node_id: position.entity_id().as_str().to_string(),
        x: position.position().x,
        y: position.position().y,
        user_owned: position.user_owned(),
        extra: unknown.entity_fields(
            EntityKind::LayoutNodePosition,
            position.entity_id().as_str(),
        ),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SchemaLayoutGroupDto {
    schema_id: String,
    nodes: Vec<NodePositionDto>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LayoutFileDto {
    format_version: u32,
    layout_mode: &'static str,
    schemas: Vec<SchemaLayoutGroupDto>,
    /// This layout file's own top-level unrecognized fields — a singleton
    /// capture, since `layout.json` carries no `id` of its own
    /// (`super::unknown_fields`'s own module docs).
    #[serde(flatten)]
    extra: Map<String, Value>,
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
/// storage order. `unknown` merges back every unrecognized field a prior
/// load captured on this layout file's own top-level object, a
/// `schemas[]` group, or a node position (`super::unknown_fields`'s own
/// module docs) — a group or position no longer reachable from
/// `schemas_in_order`/`layout` (its schema or node dropped since it was
/// loaded) simply never has its captured fields looked up here
/// (Versioning policy: "the object it is attached to still exists").
pub(super) fn layout_json(
    schemas_in_order: &[&SchemaModel],
    layout: &LayoutSnapshot,
    unknown: &UnknownFields,
) -> String {
    let node_owner = node_id_to_schema_id(schemas_in_order);

    let mut groups: Vec<SchemaLayoutGroupDto> = schemas_in_order
        .iter()
        .map(|schema| SchemaLayoutGroupDto {
            schema_id: schema.id().as_str().to_string(),
            nodes: Vec::new(),
            extra: unknown.entity_fields(EntityKind::LayoutSchemaGroup, schema.id().as_str()),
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
            groups[index]
                .nodes
                .push(node_position_dto(position, unknown));
        }
    }

    canonical_json(&LayoutFileDto {
        format_version: super::FORMAT_VERSION,
        layout_mode: layout_mode_str(layout.layout_mode()),
        schemas: groups,
        extra: unknown.layout_file_fields(),
    })
}

// ---------------------------------------------------------------------
// Reader pass 2 (`specs/project-save-load/tasks.md` task 7): the inverse
// of everything above. `formatVersion` stays unread here for the same
// reason as `manifest.rs`'s own read side: pass 1 already refused
// anything newer than this build supports, and there is only one shape
// to read today.
//
// `layoutMode`'s string is parsed against the closed set
// [`layout_mode_str`] already writes (`layout_mode_from_str`, the
// inverse match) rather than left as a bare `String` on
// [`crate::layout::LayoutSnapshot`] -- `docs/reference/layout-file.schema.json`
// already constrains it to the `"preserve"`/`"automatic"` enum, so this
// should never fail on schema-valid input, but is still a defensive
// `Result` rather than an `expect` for the same reason every other
// conversion in this module is (`manifest.rs`'s own module docs on its
// read side state the rationale in full; not repeated per file).

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NodePositionRead {
    node_id: String,
    x: f64,
    y: f64,
    user_owned: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SchemaLayoutGroupRead {
    schema_id: String,
    nodes: Vec<NodePositionRead>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LayoutFileRead {
    layout_mode: String,
    schemas: Vec<SchemaLayoutGroupRead>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// One `layout.json` `schemas[]` group, deserialized -- `schemaId` kept as
/// [`EntityId`] (not yet checked against the project's actual schema set;
/// `crate::project::semantic` owns both the stale-`schemaId`-is-tolerant
/// handling and the `schemaId`/`nodeId` uniqueness invariants, Layout
/// file: Invariants) and `nodes` already fully resolved into real
/// [`NodePosition`] values, since [`NodePosition`] carries no further
/// resolution this module cannot already perform on its own.
#[derive(Debug, Clone)]
pub(super) struct ParsedSchemaLayoutGroup {
    pub(super) schema_id: EntityId,
    pub(super) nodes: Vec<NodePosition>,
}

/// `layout.json`, deserialized -- the inverse of [`layout_json`]'s own
/// input shape, except still grouped per schema (module docs above:
/// [`crate::project::semantic`] is the one place both this file and the
/// manifest's own schema set are in hand together, so flattening the
/// groups into one [`LayoutSnapshot`] happens there, not here).
#[derive(Debug, Clone)]
pub(super) struct ParsedLayoutFile {
    pub(super) layout_mode: LayoutMode,
    pub(super) schemas: Vec<ParsedSchemaLayoutGroup>,
}

fn layout_mode_from_str(value: &str) -> Result<LayoutMode, String> {
    match value {
        "preserve" => Ok(LayoutMode::Preserve),
        "automatic" => Ok(LayoutMode::Automatic),
        other => Err(format!("unrecognized layoutMode value {other:?}")),
    }
}

fn node_position_from_read(
    read: NodePositionRead,
    unknown: &mut UnknownFields,
) -> Result<NodePosition, IdentityError> {
    let node_id = EntityId::new(read.node_id)?;
    unknown.capture_entity(EntityKind::LayoutNodePosition, node_id.as_str(), read.extra);
    Ok(NodePosition::new(
        node_id,
        Position::new(read.x, read.y),
        read.user_owned,
    ))
}

/// Parses `value` (already validated against `layout-file.schema.json` by
/// pass 1) into a [`ParsedLayoutFile`] -- `Err(reason)` only in the
/// defensive cases module docs above spell out; `reason` is a
/// human-readable, log-only detail, turned into a structured
/// [`super::semantic::ProjectSemanticError::Malformed`] by the caller
/// (`manifest.rs`'s own read-side module docs give the full rationale for
/// this shape, shared verbatim here). `unknown` accumulates every
/// unrecognized field this layout file's own top-level object, its
/// `schemas[]` groups, and their node positions carried
/// (`super::unknown_fields`'s own module docs) -- the layout file's own
/// counterpart of [`layout_json`]'s `unknown` parameter.
pub(super) fn layout_file_from_value(
    value: serde_json::Value,
    unknown: &mut UnknownFields,
) -> Result<ParsedLayoutFile, String> {
    let read: LayoutFileRead = serde_json::from_value(value).map_err(|error| error.to_string())?;
    // `formatVersion` is not a named field on `LayoutFileRead` (module
    // docs above: "formatVersion stays unread here"), so it lands in
    // `extra` alongside any genuinely unrecognized field -- strip it
    // before capturing, or a later `layout_json` would re-emit it a
    // second time: once as its own always-stamped `formatVersion` field,
    // once again from the merged-back `extra` map.
    let mut extra = read.extra;
    extra.remove("formatVersion");
    unknown.capture_layout_file(extra);
    let layout_mode = layout_mode_from_str(&read.layout_mode)?;

    let schemas = read
        .schemas
        .into_iter()
        .map(|group| {
            let schema_id = EntityId::new(group.schema_id).map_err(|error| error.to_string())?;
            unknown.capture_entity(
                EntityKind::LayoutSchemaGroup,
                schema_id.as_str(),
                group.extra,
            );
            Ok(ParsedSchemaLayoutGroup {
                schema_id,
                nodes: group
                    .nodes
                    .into_iter()
                    .map(|node| {
                        node_position_from_read(node, unknown).map_err(|error| error.to_string())
                    })
                    .collect::<Result<Vec<_>, String>>()?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    Ok(ParsedLayoutFile {
        layout_mode,
        schemas,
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
        let json = layout_json(&[], &LayoutSnapshot::new(), &UnknownFields::new());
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
        let json = layout_json(&[], &LayoutSnapshot::new(), &UnknownFields::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["formatVersion"], 1);
        assert_eq!(value["layoutMode"], "preserve");
    }

    #[test]
    fn every_schema_gets_its_own_group_even_with_no_positioned_nodes() {
        let schema = schema_with_table("sch_hr", "hr", "tbl_employees");
        let json = layout_json(&[&schema], &LayoutSnapshot::new(), &UnknownFields::new());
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
        let json = layout_json(&[&schema], &layout, &UnknownFields::new());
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
        let json = layout_json(&[&schema], &layout, &UnknownFields::new());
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
        let json = layout_json(&[&schema], &layout, &UnknownFields::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schemas"][0]["nodes"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn a_schema_layout_group_key_order_matches_the_schema_layout_group_table() {
        let schema = schema_with_table("sch_hr", "hr", "tbl_employees");
        let json = layout_json(&[&schema], &LayoutSnapshot::new(), &UnknownFields::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let keys: Vec<&str> = value["schemas"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["schemaId", "nodes"]);
    }

    // ---------------------------------------------------------------
    // Reader pass 2: `layout_file_from_value` (task 7).
    // ---------------------------------------------------------------

    #[test]
    fn layout_file_from_value_round_trips_real_writer_output() {
        let schema = schema_with_table("sch_sales", "sales", "tbl_orders");
        let mut layout = LayoutSnapshot::new();
        layout.set_layout_mode(LayoutMode::Automatic);
        layout.set_position(NodePosition::new(
            id("tbl_orders"),
            Position::new(240.0, 96.0),
            true,
        ));
        let json = layout_json(&[&schema], &layout, &UnknownFields::new());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        let parsed = layout_file_from_value(value, &mut UnknownFields::new()).unwrap();

        assert_eq!(parsed.layout_mode, LayoutMode::Automatic);
        assert_eq!(parsed.schemas.len(), 1);
        assert_eq!(parsed.schemas[0].schema_id.as_str(), "sch_sales");
        assert_eq!(parsed.schemas[0].nodes.len(), 1);
        assert_eq!(
            parsed.schemas[0].nodes[0].entity_id().as_str(),
            "tbl_orders"
        );
        assert_eq!(
            parsed.schemas[0].nodes[0].position(),
            Position::new(240.0, 96.0)
        );
        assert!(parsed.schemas[0].nodes[0].user_owned());
    }

    #[test]
    fn layout_file_from_value_reports_a_bad_enum_defensively() {
        let value = serde_json::json!({
            "layoutMode": "sideways",
            "schemas": [],
        });

        assert!(layout_file_from_value(value, &mut UnknownFields::new()).is_err());
    }

    // ---------------------------------------------------------------
    // Unknown-field capture and merge-back (task 8): layout.json's own
    // top-level object, a schemas[] group, and a node position nested
    // inside one -- the "node-position inside a schema-layout-group"
    // depth this task's own brief names explicitly.
    // ---------------------------------------------------------------

    #[test]
    fn layout_file_from_value_captures_an_unrecognized_top_level_field() {
        let value = serde_json::json!({
            "formatVersion": 1,
            "layoutMode": "preserve",
            "schemas": [],
            "aFieldFromTheFuture": true,
        });
        let mut unknown = UnknownFields::new();

        layout_file_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.layout_file_fields()["aFieldFromTheFuture"],
            serde_json::json!(true)
        );
    }

    #[test]
    fn layout_file_from_value_never_captures_the_files_own_format_version_as_unrecognized() {
        // formatVersion is not a named field on LayoutFileRead (module
        // docs above: "formatVersion stays unread here") -- without
        // stripping it, it would land in `extra` and a later
        // layout_json would emit it twice.
        let value = serde_json::json!({
            "formatVersion": 1,
            "layoutMode": "preserve",
            "schemas": [],
        });
        let mut unknown = UnknownFields::new();

        layout_file_from_value(value, &mut unknown).unwrap();

        assert!(unknown.is_empty());
        let json = layout_json(&[], &LayoutSnapshot::new(), &unknown);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            value
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| *k == "formatVersion")
                .count(),
            1
        );
    }

    #[test]
    fn layout_file_from_value_captures_an_unrecognized_field_on_a_schema_group() {
        let value = serde_json::json!({
            "formatVersion": 1,
            "layoutMode": "preserve",
            "schemas": [
                { "schemaId": "sch_hr", "nodes": [], "fromAnExternalEditor": "kept" }
            ],
        });
        let mut unknown = UnknownFields::new();

        layout_file_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.entity_fields(EntityKind::LayoutSchemaGroup, "sch_hr")["fromAnExternalEditor"],
            serde_json::json!("kept")
        );
    }

    #[test]
    fn layout_file_from_value_captures_an_unrecognized_field_nested_inside_a_node_position() {
        // The exact nested-depth case this task's own brief names: "a
        // single node-position inside a single schema-layout-group inside
        // the layout file".
        let value = serde_json::json!({
            "formatVersion": 1,
            "layoutMode": "preserve",
            "schemas": [
                {
                    "schemaId": "sch_sales",
                    "nodes": [
                        {
                            "nodeId": "tbl_orders",
                            "x": 240.0,
                            "y": 96.0,
                            "userOwned": true,
                            "fromAnExternalEditor": "kept",
                        }
                    ]
                }
            ],
        });
        let mut unknown = UnknownFields::new();

        layout_file_from_value(value, &mut unknown).unwrap();

        assert_eq!(
            unknown.entity_fields(EntityKind::LayoutNodePosition, "tbl_orders")["fromAnExternalEditor"],
            serde_json::json!("kept")
        );
    }

    #[test]
    fn layout_json_merges_captured_fields_back_at_every_depth_after_documented_fields() {
        let schema = schema_with_table("sch_sales", "sales", "tbl_orders");
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            id("tbl_orders"),
            Position::new(240.0, 96.0),
            true,
        ));

        let mut unknown = UnknownFields::new();
        let mut top_level = Map::new();
        top_level.insert("aFieldFromTheFuture".to_string(), serde_json::json!(true));
        unknown.capture_layout_file(top_level);
        let mut group_extra = Map::new();
        group_extra.insert("groupField".to_string(), serde_json::json!(1));
        unknown.capture_entity(EntityKind::LayoutSchemaGroup, "sch_sales", group_extra);
        let mut node_extra = Map::new();
        node_extra.insert("nodeField".to_string(), serde_json::json!(2));
        unknown.capture_entity(EntityKind::LayoutNodePosition, "tbl_orders", node_extra);

        let json = layout_json(&[&schema], &layout, &unknown);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        let top_keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            top_keys,
            [
                "formatVersion",
                "layoutMode",
                "schemas",
                "aFieldFromTheFuture"
            ]
        );

        let group_keys: Vec<&str> = value["schemas"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(group_keys, ["schemaId", "nodes", "groupField"]);

        let node_keys: Vec<&str> = value["schemas"][0]["nodes"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(node_keys, ["nodeId", "x", "y", "userOwned", "nodeField"]);
    }

    #[test]
    fn layout_json_never_reattaches_a_captured_field_for_a_node_no_longer_in_the_input() {
        // The exact "deleted object" case Versioning policy names: a node
        // position captured on a prior load, but the node it belonged to
        // is gone from this save's own layout snapshot.
        let schema = schema_with_table("sch_sales", "sales", "tbl_orders");
        let mut unknown = UnknownFields::new();
        let mut extra = Map::new();
        extra.insert(
            "fromAnExternalEditor".to_string(),
            serde_json::json!("kept"),
        );
        unknown.capture_entity(EntityKind::LayoutNodePosition, "tbl_long_gone", extra);

        let json = layout_json(&[&schema], &LayoutSnapshot::new(), &unknown);
        assert!(!json.contains("fromAnExternalEditor"));
    }
}
