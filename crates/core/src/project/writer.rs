//! The writer's public surface: [`ProjectWriteInput`] (what the writer
//! needs — `super`'s own module docs explain why it is not
//! `reverse_engineering::ImportOutcome`), [`ProjectFileSet`]/[`SchemaFile`]
//! (what it produces), and [`write_project`] (the pure function itself) —
//! plus the one piece of ordering every other file in this module defers
//! to it for: which order `schemas` appears in, shared identically by the
//! manifest's own `schemas` array and the layout file's own `schemas`
//! groups (`layout_file`'s own module docs cite this directly).

use std::sync::LazyLock;

use crate::layout::LayoutSnapshot;
use crate::model::{Extension, ObjectName, SchemaModel};

use super::manifest::UnsafeSchemaNameError;
use super::unknown_fields::UnknownFields;
use super::{layout_file, manifest, model_file};

/// The empty [`UnknownFields`] every [`ProjectWriteInput`] carries until a
/// caller opts in via [`ProjectWriteInput::with_unknown_fields`] — a
/// `'static` singleton (rather than a fresh [`UnknownFields::new`] per
/// call) so [`ProjectWriteInput`] can keep borrowing rather than owning
/// this field and stay `Copy` (module docs below).
static EMPTY_UNKNOWN_FIELDS: LazyLock<UnknownFields> = LazyLock::new(UnknownFields::new);

/// The writer's input: the already-assembled domain model to save
/// (`schemas`/`extensions`, mirroring
/// `reverse_engineering::ImportOutcome`'s own two accessors of the same
/// shape — `super`'s own module docs explain why this bundles plain
/// slices instead of borrowing that type directly) plus the current
/// diagram layout (`layout`) and the unknown fields a prior load
/// captured (`unknown_fields`, defaulting to empty — module docs on
/// [`ProjectWriteInput::with_unknown_fields`]). Every field is a borrow:
/// this type itself owns nothing and is built fresh at each call site —
/// `Copy` follows for free from that (every field is itself a
/// reference).
#[derive(Debug, Clone, Copy)]
pub struct ProjectWriteInput<'a> {
    schemas: &'a [SchemaModel],
    extensions: &'a [Extension],
    layout: &'a LayoutSnapshot,
    unknown_fields: &'a UnknownFields,
}

impl<'a> ProjectWriteInput<'a> {
    pub fn new(
        schemas: &'a [SchemaModel],
        extensions: &'a [Extension],
        layout: &'a LayoutSnapshot,
    ) -> Self {
        Self {
            schemas,
            extensions,
            layout,
            unknown_fields: &EMPTY_UNKNOWN_FIELDS,
        }
    }

    /// Threads `unknown_fields` — normally [`super::LoadedProject::unknown_fields`]
    /// from the load this save follows — through to this write, so every
    /// field it captured round-trips onto the object it still belongs to
    /// (`super::unknown_fields`'s own module docs: "threaded alongside
    /// `LoadedProject` from load through to the next `write_project`
    /// call via `ProjectWriteInput::with_unknown_fields`"). A caller that
    /// never calls this (a fresh project with nothing loaded yet) keeps
    /// the empty default [`Self::new`] already sets, behaving exactly as
    /// today.
    pub fn with_unknown_fields(mut self, unknown_fields: &'a UnknownFields) -> Self {
        self.unknown_fields = unknown_fields;
        self
    }
}

/// One per-schema model file the writer produced: the schema's own
/// unqualified `name`, its `path` relative to the project directory's own
/// root (the manifest's own `schemas[].path`, Manifest: "File layout
/// convention"), and its canonical JSON `contents`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaFile {
    name: ObjectName,
    path: String,
    contents: String,
}

impl SchemaFile {
    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn contents(&self) -> &str {
        &self.contents
    }
}

/// The whole in-memory file set [`write_project`] produces: the
/// manifest's own canonical JSON, one [`SchemaFile`] per schema, and the
/// layout file's own canonical JSON. Pure data — nothing here has touched
/// a filesystem (`super`'s own module docs: "No file I/O"); turning this
/// into files on disk via the atomic temp-plus-rename protocol is
/// `crates/adapter-fs`'s job (`specs/project-save-load/tasks.md` task 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileSet {
    manifest: String,
    schemas: Vec<SchemaFile>,
    layout: String,
}

impl ProjectFileSet {
    /// `manifest.json`'s canonical JSON contents.
    pub fn manifest(&self) -> &str {
        &self.manifest
    }

    /// One entry per schema, in the same deterministic order the
    /// manifest's own `schemas` array lists them in (module docs above).
    pub fn schemas(&self) -> &[SchemaFile] {
        &self.schemas
    }

    /// `layout.json`'s canonical JSON contents.
    pub fn layout(&self) -> &str {
        &self.layout
    }
}

/// The canonical writer (`specs/project-save-load/tasks.md` task 4): maps
/// `input` to a complete, in-memory [`ProjectFileSet`] — pretty-printed
/// canonical JSON, stable key order, fixed two-space indentation,
/// deterministic array ordering, `formatVersion` stamped on every file
/// (`super`'s own module docs detail each of these). A pure function: no
/// I/O, and every `SchemaModel`/`Extension`/`LayoutSnapshot` this crate can
/// construct is already a valid *domain* value by construction (their own
/// module docs: "no aggregate-level validation ... already a pre-validated
/// value type") — but a domain-valid `SchemaModel` is not automatically a
/// *safe-to-serialize* one: its own catalog `name` is only guaranteed
/// non-blank (`crate::model::ObjectName`'s own module docs), so a schema
/// literally named `../evil` (confirmed live: `CREATE SCHEMA "../evil"`
/// succeeds against a real PostgreSQL server) can reach this function.
/// `Err(UnsafeSchemaNameError)` is this function's one failure mode — no
/// manifest, per-schema file, or layout file is ever produced from an
/// input that would need one — `manifest`'s own module docs give the full
/// reasoning for why this is the correct fix and why anchoring on
/// [`crate::model::EntityId`] instead would not have solved it.
pub fn write_project(
    input: &ProjectWriteInput<'_>,
) -> Result<ProjectFileSet, UnsafeSchemaNameError> {
    let mut schemas_in_order: Vec<&SchemaModel> = input.schemas.iter().collect();
    // `schemas`/`extensions` have no PostgreSQL-inherent order — sorted by
    // `name`, this module's own tie-break (module docs above; `manifest`'s
    // own module docs pick the identical key for its `extensions` array).
    schemas_in_order.sort_by_key(|schema| schema.name().as_str());

    let manifest =
        manifest::manifest_json(&schemas_in_order, input.extensions, input.unknown_fields)?;
    let layout = layout_file::layout_json(&schemas_in_order, input.layout, input.unknown_fields);
    let schemas = schemas_in_order
        .iter()
        .map(|schema| {
            Ok(SchemaFile {
                name: schema.name().clone(),
                path: manifest::schema_file_path(schema.name().as_str())?,
                contents: model_file::schema_model_to_json(schema, input.unknown_fields),
            })
        })
        .collect::<Result<Vec<_>, UnsafeSchemaNameError>>()?;

    Ok(ProjectFileSet {
        manifest,
        schemas,
        layout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutMode, NodePosition, Position};
    use crate::model::{EntityId, ExtensionVersion, Reference, RowSecurity, Table};

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn empty_schema(schema_id: &str, schema_name: &str) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    #[test]
    fn every_file_in_the_set_stamps_format_version_1() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);
        let file_set = write_project(&input).unwrap();

        for json in [file_set.manifest(), file_set.layout()]
            .into_iter()
            .chain(file_set.schemas().iter().map(SchemaFile::contents))
        {
            let value: serde_json::Value = serde_json::from_str(json).unwrap();
            assert_eq!(value["formatVersion"], 1, "in: {json}");
        }
    }

    #[test]
    fn schemas_appear_in_the_same_deterministic_order_across_the_whole_file_set() {
        let schemas = vec![
            empty_schema("sch_sales", "sales"),
            empty_schema("sch_audit", "audit"),
            empty_schema("sch_hr", "hr"),
        ];
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);
        let file_set = write_project(&input).unwrap();

        let schema_file_names: Vec<&str> = file_set
            .schemas()
            .iter()
            .map(|schema_file| schema_file.name().as_str())
            .collect();
        assert_eq!(
            schema_file_names,
            ["audit", "hr", "sales"],
            "the writer's own SchemaFile order must match its manifest's schemas order"
        );

        let manifest: serde_json::Value = serde_json::from_str(file_set.manifest()).unwrap();
        let manifest_names: Vec<&str> = manifest["schemas"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["name"].as_str().unwrap())
            .collect();
        assert_eq!(manifest_names, ["audit", "hr", "sales"]);

        let layout: serde_json::Value = serde_json::from_str(file_set.layout()).unwrap();
        let layout_schema_ids: Vec<&str> = layout["schemas"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| group["schemaId"].as_str().unwrap())
            .collect();
        assert_eq!(
            layout_schema_ids,
            ["sch_audit", "sch_hr", "sch_sales"],
            "the layout file's own schemas order must match the manifest's, per model-files.md"
        );
    }

    #[test]
    fn a_schema_files_path_matches_its_manifest_entrys_path() {
        let schemas = vec![empty_schema("sch_sales", "sales")];
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);
        let file_set = write_project(&input).unwrap();

        assert_eq!(file_set.schemas()[0].path(), "schemas/sales.json");
        let manifest: serde_json::Value = serde_json::from_str(file_set.manifest()).unwrap();
        assert_eq!(manifest["schemas"][0]["path"], "schemas/sales.json");
    }

    #[test]
    fn a_resave_of_the_same_input_is_byte_identical() {
        // Task 5 owns the dedicated minimal-diff test family; this is the
        // narrow slice that already falls out of a pure function over an
        // unchanged input, proven here as basic writer correctness.
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let extensions = vec![Extension::new(
            id("ext_citext"),
            name("citext"),
            ExtensionVersion::new("1.6").unwrap(),
            true,
            Reference::new("public", true).unwrap(),
            None,
        )];
        let mut layout = LayoutSnapshot::new();
        layout.set_layout_mode(LayoutMode::Automatic);

        let input = ProjectWriteInput::new(&schemas, &extensions, &layout);
        let first = write_project(&input).unwrap();
        let second = write_project(&input).unwrap();

        assert_eq!(first.manifest(), second.manifest());
        assert_eq!(first.layout(), second.layout());
        assert_eq!(
            first.schemas()[0].contents(),
            second.schemas()[0].contents()
        );
    }

    #[test]
    fn carries_a_dragged_nodes_position_through_to_its_owning_schemas_layout_group() {
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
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
        let schema = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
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
        );
        let schemas = vec![schema];
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            id("tbl_orders"),
            Position::new(240.0, 96.0),
            true,
        ));

        let input = ProjectWriteInput::new(&schemas, &[], &layout);
        let file_set = write_project(&input).unwrap();
        let layout_json: serde_json::Value = serde_json::from_str(file_set.layout()).unwrap();
        let node = &layout_json["schemas"][0]["nodes"][0];
        assert_eq!(node["nodeId"], "tbl_orders");
        assert_eq!(node["x"], 240.0);
        assert_eq!(node["y"], 96.0);
        assert_eq!(node["userOwned"], true);
    }

    // ---------------------------------------------------------------
    // Path safety: `write_project` itself refuses a pathological schema
    // name rather than ever emitting an unsafe path (`manifest`'s own
    // module docs give the full reasoning; `manifest::tests` covers the
    // narrower `schema_file_path`/`manifest_json` cases directly).
    // ---------------------------------------------------------------

    #[test]
    fn refuses_to_write_a_project_for_a_schema_named_like_the_live_verified_exploit() {
        // Mirrors `CREATE SCHEMA "../evil"`, confirmed live against a real
        // PostgreSQL server; `ObjectName::new` accepts it (it only rejects
        // a blank value), so this input reaches `write_project` exactly as
        // it would from a real import.
        let schemas = vec![empty_schema("sch_evil", "../evil")];
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);

        let error = write_project(&input).unwrap_err();

        assert_eq!(error.name, "../evil");
    }

    #[test]
    fn refuses_a_schema_name_containing_a_forward_slash_even_without_a_dot_dot_segment() {
        let schemas = vec![empty_schema("sch_evil", "a/b")];
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);

        let error = write_project(&input).unwrap_err();

        assert_eq!(error.name, "a/b");
    }

    #[test]
    fn refuses_a_schema_name_containing_a_backslash() {
        let schemas = vec![empty_schema("sch_evil", "a\\b")];
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);

        let error = write_project(&input).unwrap_err();

        assert_eq!(error.name, "a\\b");
    }

    #[test]
    fn a_pathological_schema_name_never_reaches_a_partially_built_file_set() {
        // Belt-and-suspenders on top of the three tests above: proves
        // there is no code path where `write_project` returns `Ok` with a
        // manifest, schema file, or layout file built from an unsafe
        // name — the function fails closed, atomically, on its very own
        // return type (task 4's own brief: "never contains an unsafe path
        // for such input, or surfaces a real, typed error instead of ever
        // emitting one").
        let schemas = vec![
            empty_schema("sch_hr", "hr"),
            empty_schema("sch_evil", "../evil"),
        ];
        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(&schemas, &[], &layout);

        assert!(write_project(&input).is_err());
    }
}
