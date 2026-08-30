//! [`UnknownFields`]: the project-local side-structure behind
//! `docs/reference/model-files.md`'s Versioning policy → "Unknown-field
//! tolerance and round-trip" (`specs/project-save-load/tasks.md` task 8).
//! That section's contract, in full: "Every JSON object in a project file
//! ... may carry fields this document does not define for that object ...
//! each unrecognized field is captured verbatim, key and value exactly as
//! written, and attached to the in-memory representation of the object it
//! was found on," survives every subsequent save "for as long as ... the
//! object it is attached to still exists," and on write is placed
//! "after every field this document defines for that object kind, ordered
//! by key name (byte-wise, not locale-aware) among themselves."
//!
//! ## Why a side-structure, not a bag on every domain type
//!
//! `crate::model`'s domain types (`Table`, `Column`, …) are this project's
//! pure domain model, shared by every feature that constructs one
//! (reverse-engineering's import, diagram-layout's placement engine,
//! undo-history's snapshots, and eventually model-editing) — none of which
//! has any use for "unrecognized JSON fields a project file happened to
//! carry." Adding a capture bag to every one of those structs would blur
//! ADR-003's domain/persistence boundary for a concern that belongs to
//! *this* bounded context alone: `crate::project` already keeps its own
//! DTOs entirely separate from `crate::model` for exactly this reason
//! (`super`'s own module docs: "Domain types stay serde-free; only this
//! module's own DTOs derive it"). [`UnknownFields`] extends that same
//! separation one step further — a value threaded alongside
//! [`super::LoadedProject`] from load through to the next
//! [`super::write_project`] call, entirely outside `crate::model`/
//! `crate::layout`.
//!
//! ## Key scheme: entity kind *and* id, not id alone
//!
//! The brief for this task suggested keying captured fields purely by
//! "each entity's own id — already a stable, real identity every entity
//! carries" (Identity above). A bare id is not quite enough: this
//! document's own Manifest section states outright that a schema's
//! `schemas[].id` entry "matches that schema's own `id` field inside its
//! model file" — the *identical* id string therefore names two genuinely
//! different JSON objects in two different files (the manifest's own
//! `schemas[]` entry, and that schema file's own top-level object), and a
//! third object — the layout file's `schemas[].schemaId` — carries the
//! same string again (Layout file above: "matches that schema's own `id`
//! inside its model file"). Nothing in this document promises a bare id is
//! unique *across* entity kinds either (Identity above: the mnemonic
//! `tbl_`/`col_`/… prefixing shown in worked examples is "purely for
//! readability; nothing in this document requires that literal
//! encoding"). [`EntityKind`] disambiguates: every capture is keyed by
//! *which* kind of object carried that id, not the id string alone.
//!
//! ## Scope: id-bearing entities and the two singleton file envelopes
//!
//! [`EntityKind`] covers every entity this document's own Identity section
//! names as carrying an `id` (or the layout file's `nodeId`/`schemaId`
//! equivalents, which Node position/Manifest above already establish
//! match an entity's own `id`), plus the two singleton top-level file
//! objects that carry no `id` of their own (`manifest.json`, `layout.json`
//! — [`UnknownFieldsKey::Manifest`]/[`UnknownFieldsKey::LayoutFile`]).
//! Deliberately out of scope: structural sub-records this document
//! describes as *fields of* an entity rather than entities in their own
//! right and which the Identity section itself never grants an `id` —
//! a composite type's own `attributes[]` entry, a domain's own
//! `checkConstraints[]` entry, a function/procedure's own `arguments[]`
//! entry, an index's own `columns[]` entry, an exclusion constraint's own
//! `elements[]` entry, a column's own `identitySequence` sub-object, a
//! view's or materialized view's own `columns[]` entry, and the shared
//! `Reference` object (`super::reference_dto`) wherever it appears — a
//! foreign key constraint's `referencedTable`, a trigger's `function`/
//! `constraintTable`, a table's `partitionOf`, a sequence's `ownedBy`, a
//! view's/materialized view's own `dependencies[]` entries, and the
//! manifest's `installSchema`. An unrecognized field written directly on
//! one of *those* objects is still silently dropped on the next save,
//! exactly as every field was before this task — a stated, narrower
//! scope than the Versioning policy's own parenthetical example ("an
//! index element"), not a silent gap: `crate::project`'s own module docs
//! already carry this document's practice of naming a deliberate scope
//! boundary explicitly (the ownership/ACL corpus inconsistency in
//! model-files.md's own "What this shape deliberately does not carry" is
//! the precedent) rather than silently reconciling or ignoring it.
//!
//! ## Trap: this key scheme assumes cross-file id uniqueness *within a
//! kind*, which model-files.md does not fully guarantee
//!
//! [`UnknownFieldsKey::Entity`]'s `(EntityKind, id)` keying (module docs
//! above) assumes an id is unique *within its own kind, across every
//! file in the project* — a stronger assumption than anything
//! `docs/reference/model-files.md` currently guarantees. That document
//! only fixes cross-file id uniqueness for `schemas[].id`,
//! `extensions[].id`, and the layout file's `schemaId`/`nodeId`; it never
//! states this for a table's, column's, constraint's, or index's own id
//! across two separate per-schema model files. If that assumption is
//! ever violated — two same-kind entities in different files sharing an
//! id — the concrete consequence is silent data loss in both directions:
//! whichever one this module visits second overwrites the first's
//! captured entry outright (module docs on [`UnknownFields::insert`]),
//! so one entity's own captured fields are discarded, and the other's
//! surviving entry is merged back onto *both* entities on the next save
//! (`super::model_file`'s per-entity `*_dto` functions look this bucket
//! up by `(EntityKind, id)` alone, with no file-identity component to
//! disambiguate). This is a documentation note only — no new validation
//! or uniqueness-checking code exists for this today.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// Which of this document's id-bearing entity kinds (module docs above:
/// "Scope") an [`UnknownFieldsKey::Entity`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum EntityKind {
    /// A manifest `schemas[]` entry (`{id, name, path}`) — distinct from
    /// [`EntityKind::SchemaModelFile`] below even though both carry the
    /// same schema `id` (module docs above).
    ManifestSchemaEntry,
    /// A manifest `extensions[]` entry.
    ManifestExtensionEntry,
    /// A per-schema model file's own top-level object, keyed by that
    /// schema's own `id` — distinct from [`EntityKind::ManifestSchemaEntry`]
    /// (module docs above).
    SchemaModelFile,
    Sequence,
    EnumType,
    DomainType,
    CompositeType,
    Table,
    Column,
    Index,
    Constraint,
    Trigger,
    RlsPolicy,
    View,
    MaterializedView,
    Function,
    Procedure,
    /// A layout file `schemas[]` group, keyed by its own `schemaId`.
    LayoutSchemaGroup,
    /// A layout file node position, keyed by its own `nodeId`.
    LayoutNodePosition,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum UnknownFieldsKey {
    /// `manifest.json`'s own top-level object — a singleton with no `id`
    /// of its own (Manifest above defines none).
    Manifest,
    /// `layout.json`'s own top-level object — same reason.
    LayoutFile,
    /// Any id-bearing entity, anywhere in the project (module docs above).
    Entity(EntityKind, String),
}

/// The captured-unrecognized-fields side-structure this module exists to
/// define (module docs above). Threaded alongside [`super::LoadedProject`]
/// from [`super::load_project`] through to the next [`super::write_project`]
/// call via [`super::ProjectWriteInput::with_unknown_fields`].
///
/// Internally a `BTreeMap` of `BTreeMap`s — never `serde_json::Map`,
/// deliberately: `crates/core`'s own `[dev-dependencies]` enable
/// `serde_json`'s `preserve_order` feature (`Cargo.toml`'s own comment:
/// "it makes `serde_json::Value::as_object().keys()` report a parsed
/// object's keys in on-the-wire order instead of alphabetically
/// re-sorted"), which is exactly what this crate's own test binary links
/// against — a `serde_json::Map` field would therefore iterate in
/// *insertion* order inside this crate's own tests, silently masking a
/// sorting bug that a release build (where `preserve_order` is off, and
/// `serde_json::Map` falls back to a plain `BTreeMap`) would not exhibit.
/// Using `BTreeMap` explicitly for this type's own storage makes "sorted
/// by key" a real invariant of the data structure itself, independent of
/// that feature flag, in every build this crate can produce.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UnknownFields {
    captured: BTreeMap<UnknownFieldsKey, BTreeMap<String, Value>>,
}

impl UnknownFields {
    /// An empty side-structure — the correct starting point for a fresh
    /// project with nothing loaded from disk yet, and
    /// [`super::ProjectWriteInput`]'s own default when a caller never
    /// opts into [`super::ProjectWriteInput::with_unknown_fields`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether this structure captured anything at all — exposed for
    /// tests and any future caller that wants to skip a no-op merge
    /// cheaply.
    pub fn is_empty(&self) -> bool {
        self.captured.is_empty()
    }

    pub(super) fn capture_manifest(&mut self, fields: Map<String, Value>) {
        self.insert(UnknownFieldsKey::Manifest, fields);
    }

    pub(super) fn capture_layout_file(&mut self, fields: Map<String, Value>) {
        self.insert(UnknownFieldsKey::LayoutFile, fields);
    }

    pub(super) fn capture_entity(
        &mut self,
        kind: EntityKind,
        id: &str,
        fields: Map<String, Value>,
    ) {
        self.insert(UnknownFieldsKey::Entity(kind, id.to_string()), fields);
    }

    /// Records `fields` under `key` — a no-op for an object that carried
    /// no unrecognized field at all, so [`Self::is_empty`] stays
    /// meaningful ("did this project's files carry any unrecognized field
    /// anywhere") rather than accumulating one empty entry per object this
    /// module ever visited.
    fn insert(&mut self, key: UnknownFieldsKey, fields: Map<String, Value>) {
        if fields.is_empty() {
            return;
        }
        self.captured.insert(key, fields.into_iter().collect());
    }

    pub(super) fn manifest_fields(&self) -> Map<String, Value> {
        self.fields_for(&UnknownFieldsKey::Manifest)
    }

    pub(super) fn layout_file_fields(&self) -> Map<String, Value> {
        self.fields_for(&UnknownFieldsKey::LayoutFile)
    }

    pub(super) fn entity_fields(&self, kind: EntityKind, id: &str) -> Map<String, Value> {
        self.fields_for(&UnknownFieldsKey::Entity(kind, id.to_string()))
    }

    /// Rebuilds a `serde_json::Map` from this key's own sorted `BTreeMap`
    /// entry, in sorted order (`Self`'s own module docs: "Internally a
    /// `BTreeMap` of `BTreeMap`s") — the exact map every `*Dto`'s trailing
    /// `#[serde(flatten)] extra` field carries, so canonical placement
    /// ("after every field this document defines … ordered by key name")
    /// falls out of `#[serde(flatten)]`'s own streaming behavior
    /// (`serde_json::to_string_pretty` writes the struct's declared fields
    /// first via `SerializeStruct::serialize_field`, then the flattened
    /// map's own entries in the map's own iteration order — never through
    /// an intermediate `serde_json::Value`/`Map`, so this is unaffected by
    /// `preserve_order` either).
    fn fields_for(&self, key: &UnknownFieldsKey) -> Map<String, Value> {
        self.captured
            .get(key)
            .map(|sorted| sorted.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_instance_is_empty() {
        assert!(UnknownFields::new().is_empty());
    }

    #[test]
    fn capturing_an_empty_map_leaves_the_structure_empty() {
        let mut unknown = UnknownFields::new();
        unknown.capture_entity(EntityKind::Table, "tbl_orders", Map::new());
        assert!(unknown.is_empty());
    }

    #[test]
    fn capturing_a_non_empty_map_is_retrievable_by_the_same_kind_and_id() {
        let mut unknown = UnknownFields::new();
        let mut fields = Map::new();
        fields.insert("aFieldFromTheFuture".to_string(), Value::Bool(true));
        unknown.capture_entity(EntityKind::Table, "tbl_orders", fields.clone());

        assert!(!unknown.is_empty());
        assert_eq!(
            unknown.entity_fields(EntityKind::Table, "tbl_orders"),
            fields
        );
    }

    #[test]
    fn the_same_id_under_two_different_kinds_never_collides() {
        // The exact scenario module docs above name: a schema's own `id`
        // names both a manifest schemas[] entry and that schema's own
        // model file top-level object.
        let mut unknown = UnknownFields::new();
        let mut manifest_entry_fields = Map::new();
        manifest_entry_fields.insert("fromTheManifestEntry".to_string(), Value::Bool(true));
        let mut model_file_fields = Map::new();
        model_file_fields.insert("fromTheModelFile".to_string(), Value::Bool(true));

        unknown.capture_entity(
            EntityKind::ManifestSchemaEntry,
            "sch_hr",
            manifest_entry_fields.clone(),
        );
        unknown.capture_entity(
            EntityKind::SchemaModelFile,
            "sch_hr",
            model_file_fields.clone(),
        );

        assert_eq!(
            unknown.entity_fields(EntityKind::ManifestSchemaEntry, "sch_hr"),
            manifest_entry_fields
        );
        assert_eq!(
            unknown.entity_fields(EntityKind::SchemaModelFile, "sch_hr"),
            model_file_fields
        );
    }

    #[test]
    fn an_uncaptured_key_returns_an_empty_map_not_a_panic() {
        let unknown = UnknownFields::new();
        assert!(
            unknown
                .entity_fields(EntityKind::Table, "tbl_never_seen")
                .is_empty()
        );
        assert!(unknown.manifest_fields().is_empty());
        assert!(unknown.layout_file_fields().is_empty());
    }

    #[test]
    fn fields_for_an_entity_are_returned_sorted_by_key_regardless_of_insertion_order() {
        let mut unknown = UnknownFields::new();
        let mut fields = Map::new();
        // Inserted out of alphabetical order deliberately.
        fields.insert("zField".to_string(), Value::Bool(true));
        fields.insert("aField".to_string(), Value::Bool(false));
        fields.insert("mField".to_string(), Value::Null);
        unknown.capture_entity(EntityKind::Table, "tbl_orders", fields);

        let retrieved = unknown.entity_fields(EntityKind::Table, "tbl_orders");
        let keys: Vec<&str> = retrieved.keys().map(String::as_str).collect();
        assert_eq!(keys, ["aField", "mField", "zField"]);
    }

    #[test]
    fn manifest_and_layout_file_singletons_never_collide_with_each_other_or_an_entity() {
        let mut unknown = UnknownFields::new();
        let mut manifest_fields = Map::new();
        manifest_fields.insert("m".to_string(), Value::Bool(true));
        let mut layout_fields = Map::new();
        layout_fields.insert("l".to_string(), Value::Bool(true));

        unknown.capture_manifest(manifest_fields.clone());
        unknown.capture_layout_file(layout_fields.clone());

        assert_eq!(unknown.manifest_fields(), manifest_fields);
        assert_eq!(unknown.layout_file_fields(), layout_fields);
    }
}
