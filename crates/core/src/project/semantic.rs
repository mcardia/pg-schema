//! Reader pass 2 (`specs/project-save-load/tasks.md` task 7): semantic
//! validation over the *assembled* project, and the assembly itself --
//! everything `super::reader`'s own module docs deferred: "the reader's
//! two validation passes -- JSON Schema validation per file, then
//! semantic validation over the assembled project ... the second pass is
//! task 7's."
//!
//! ## Scope: this is pass 2, starting from pass 1's own output
//!
//! [`load_project`] takes the already-schema-valid [`serde_json::Value`]
//! each of `super::reader::validate_project_file`'s callers already
//! produced -- one call per file, exactly as `docs/reference/model-files.md`'s
//! Versioning policy fixes ("JSON Schema validation per file, then
//! semantic validation over the assembled project"): this module never
//! re-parses a raw string, and never re-checks a rule pass 1's own
//! embedded JSON Schemas already enforce (a field's type, nullability, or
//! enum/pattern constraint). What pass 1 *cannot* express -- because it
//! validates one file in isolation -- is this module's entire job:
//!
//! - Deserializing each schema-valid file into real `crate::model`/
//!   `crate::layout` domain values (`super::manifest`/`super::model_file`/
//!   `super::layout_file`'s own new read sides -- this module is their
//!   caller, not where that conversion logic itself lives).
//! - The cross-file/cross-array invariants Manifest: Invariants and
//!   Layout file: Invariants name explicitly as "the reader's semantic
//!   pass['s]" job: a manifest's `schemas[].id`/`.name` matching the
//!   referenced file's own top-level `id`/`name`; `schemas[].path`/
//!   `layoutFile` uniqueness; `extensions[].id` uniqueness; the layout
//!   file's `schemaId` uniqueness and `nodeId` uniqueness within and
//!   across groups.
//! - Every modeled entity's identity is unique across the assembled
//!   project, including nested columns, constraints, indexes, triggers,
//!   and policies; every `external: false` structured reference resolves
//!   against that same assembled project, and no `external: true`
//!   reference does. Foreign keys additionally resolve their target table
//!   and every referenced column. The one lookup that decides whether a
//!   reference's target is present, per reference site, is
//!   [`reference_target_present`]; the editor's commit applies the same
//!   function when it reclassifies an `external: true` reference whose
//!   target an edit made resolve, so the editor and this reader cannot
//!   disagree about what resolves.
//! - Assembling the fully loaded, in-memory project ([`LoadedProject`]).
//!
//! ## Tolerant vs. fatal, per Layout file: Invariants' own words
//!
//! A `schemaId` naming a schema no longer in the project is explicitly
//! *not* an error at this level (model-files.md's own words: "the reader
//! simply has nothing to attach that group's positions to and drops
//! them, the same tolerant posture ... a node with no entry ... already
//! applies") -- this module drops such a group's positions silently
//! (`load_project`'s own doc comment explains why no `tracing::warn!`
//! call is made here), it never refuses the load over it. Every other
//! invariant this module checks -- `schemaId`/`nodeId` uniqueness, the
//! manifest's own three invariants -- has no such carve-out in
//! model-files.md and refuses the whole load (spec.md's own acceptance
//! criterion: "never a partially loaded project").
//!
//! ## Why [`LoadedProject`] is a new type, not a reused [`super::ProjectWriteInput`]
//!
//! `super::writer::ProjectWriteInput` bundles borrowed slices
//! (`&'a [SchemaModel]`, `&'a [Extension]`, `&'a LayoutSnapshot`) over
//! data the *caller* already owns -- exactly backwards for a reader, which
//! has just parsed and now uniquely owns every value it produced. Rather
//! than force a caller to store the parsed pieces somewhere else first
//! just to satisfy borrows this type never needed, [`LoadedProject`] owns
//! its three fields outright (`Vec<SchemaModel>`, `Vec<Extension>`,
//! `LayoutSnapshot`) -- the natural target the module docs on task 7 named
//! directly ("a reader must own what it just parsed").
//!
//! ## Error type: a new shape, not a reuse of [`super::ProjectFileReadError`]
//!
//! [`super::ProjectFileReadError`] names one file and a single JSON path
//! inside it -- exactly pass 1's own shape, over one file in isolation.
//! Every failure mode this module reports is different in kind: a
//! duplicate spans two array entries (sometimes across two different
//! files, e.g. a manifest entry and the schema file it points at), so
//! [`ProjectSemanticError`]'s variants name whichever files/entries a
//! violation actually involves, following [`super::ProjectFileReadError`]'s
//! own conventions only where they still apply (typed, machine-readable
//! fields -- docs/standards/logging-errors.md -- and a fixed, well-known
//! file identity for the two singleton files, `manifest.json`/
//! `layout.json`, exactly as `super::manifest`/`super::layout_file`
//! already fix those names).

use std::collections::{HashMap, HashSet};

use thiserror::Error;

use crate::layout::LayoutSnapshot;
use crate::model::{ConstraintKind, EntityId, Extension, Reference, ReferenceSite, SchemaModel};

use super::migration::{self, MigrationReport};
use super::reader::FileKind;
use super::unknown_fields::UnknownFields;
use super::{layout_file, manifest, model_file};

/// The fully loaded, in-memory project (module docs above): every
/// schema's [`SchemaModel`], every database-scoped [`Extension`], and the
/// assembled [`LayoutSnapshot`] -- the exact three-part shape
/// [`super::ProjectWriteInput`] takes as its *input*, now owned rather
/// than borrowed (module docs above) -- plus two load-time-only facts no
/// [`super::ProjectWriteInput`] carries: every unrecognized field this
/// load captured anywhere across the whole project ([`Self::unknown_fields`],
/// `super::unknown_fields`'s own module docs: "threaded alongside
/// `LoadedProject` from load through to the next `write_project` call"),
/// and which files, if any, this load migrated forward from an older
/// supported `formatVersion` ([`Self::migration_report`], `super::migration`'s
/// own module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedProject {
    schemas: Vec<SchemaModel>,
    extensions: Vec<Extension>,
    layout: LayoutSnapshot,
    unknown_fields: UnknownFields,
    migration_report: MigrationReport,
}

impl LoadedProject {
    /// Every schema this project contains, in the manifest's own
    /// deterministic order (`super::manifest`'s own module docs).
    pub fn schemas(&self) -> &[SchemaModel] {
        &self.schemas
    }

    /// Every non-system extension the source database had installed at
    /// import time (model-files.md's Extension section).
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The assembled diagram layout: every node position the layout file
    /// declared for a node that still belongs to a schema in this
    /// project, plus the one project-wide layout-mode flag.
    pub fn layout(&self) -> &LayoutSnapshot {
        &self.layout
    }

    /// Every unrecognized field this load captured, anywhere across the
    /// manifest, every schema file, and the layout file -- pass this to
    /// [`super::ProjectWriteInput::with_unknown_fields`] on the next save
    /// so every one of them round-trips onto the object it still belongs
    /// to (`super::unknown_fields`'s own module docs).
    pub fn unknown_fields(&self) -> &UnknownFields {
        &self.unknown_fields
    }

    /// Which files, if any, this load migrated forward from an older
    /// supported `formatVersion` -- empty on every load against a file
    /// set already at the current version (`super::migration`'s own
    /// module docs: the common case for every real file today).
    pub fn migration_report(&self) -> &MigrationReport {
        &self.migration_report
    }
}

/// Reader pass 2's own failure modes (module docs above). Every variant
/// carries machine-readable parameters, never pre-rendered user text
/// (docs/standards/logging-errors.md) -- a caller maps this to an i18n
/// key, exactly as `super::manifest::UnsafeSchemaNameError`'s own module
/// docs already establish for this crate's other typed errors.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProjectSemanticError {
    /// A file that already passed pass-1 schema validation could not be
    /// turned into domain values -- the defensive case
    /// `super::manifest`/`super::model_file`/`super::layout_file`'s own
    /// read-side module docs name: it should never actually happen
    /// against genuinely schema-valid input, but is reported as a typed
    /// error rather than an `expect`-triggered panic
    /// (docs/standards/logging-errors.md's narrow true-invariant
    /// permission does not cover a validator-library bug or a
    /// version-skewed schema at runtime).
    #[error("{file_identity}: failed to interpret contents as a {kind}: {reason}", kind = kind.label())]
    Malformed {
        file_identity: String,
        kind: FileKind,
        reason: String,
    },

    /// The manifest declares a `schemas[].path` for which no file
    /// contents were supplied to [`load_project`].
    #[error(
        "manifest.json: schemas[] entry declares path {path:?}, but no file contents were supplied for it"
    )]
    MissingSchemaFile { path: String },

    /// Manifest: Invariants -- "`schemas[].id` is unique across the
    /// array".
    #[error("manifest.json: schemas[].id {id:?} appears more than once")]
    DuplicateSchemaId { id: String },

    /// Manifest: Invariants -- "`schemas[].path` and `layoutFile` are
    /// unique across the whole manifest".
    #[error(
        "manifest.json: path {path:?} is used by more than one entry (schemas[].path and layoutFile must all be unique)"
    )]
    DuplicatePath { path: String },

    /// Manifest: Invariants -- "once the file at `path` is opened,
    /// equals that file's own top-level `id`".
    #[error(
        "manifest.json: schemas[] entry at {file_path:?} declares id {manifest_id:?}, but that file's own top-level id is {file_id:?}"
    )]
    SchemaIdMismatch {
        file_path: String,
        manifest_id: String,
        file_id: String,
    },

    /// Manifest: Invariants -- "`schemas[].name` [equals] its own
    /// top-level `name`".
    #[error(
        "manifest.json: schemas[] entry at {file_path:?} declares name {manifest_name:?}, but that file's own top-level name is {file_name:?}"
    )]
    SchemaNameMismatch {
        file_path: String,
        manifest_name: String,
        file_name: String,
    },

    /// Manifest: Invariants -- "`extensions[].id` is unique across the
    /// array".
    #[error("manifest.json: extensions[].id {id:?} appears more than once")]
    DuplicateExtensionId { id: String },

    /// Layout file: Invariants -- "`schemaId` is unique across the
    /// `schemas` array".
    #[error("layout.json: schemas[].schemaId {schema_id:?} appears more than once")]
    DuplicateLayoutSchemaId { schema_id: String },

    /// Layout file: Invariants -- "`nodeId` is unique within one schema
    /// group and never repeated across two different groups".
    #[error("layout.json: nodeId {node_id:?} appears more than once across schemas[] node groups")]
    DuplicateNodeId { node_id: String },

    /// Every model entity has one project-wide identity. The duplicate
    /// and the first occurrence are both named as JSON Pointers so an
    /// externally edited project can be repaired directly.
    #[error(
        "{file_path} at {json_path}: entity id {id:?} duplicates the entity at {first_file_path} {first_json_path}"
    )]
    DuplicateEntityId {
        file_path: String,
        json_path: String,
        id: String,
        first_file_path: String,
        first_json_path: String,
    },

    /// An internal foreign key must resolve to a table in the assembled
    /// project, including a table in another selected schema.
    #[error(
        "{file_path} at {json_path}: internal foreign-key target table {qualified_name:?} is not in the project"
    )]
    MissingForeignKeyTargetTable {
        file_path: String,
        json_path: String,
        qualified_name: String,
    },

    /// An internal foreign key's target column must exist on its resolved
    /// target table.
    #[error(
        "{file_path} at {json_path}: foreign-key target column {column:?} is not on {qualified_name:?}"
    )]
    MissingForeignKeyTargetColumn {
        file_path: String,
        json_path: String,
        qualified_name: String,
        column: String,
    },

    /// An `external: false` reference must resolve inside the assembled
    /// project in the namespace required by its field.
    #[error(
        "{file_path} at {json_path}: internal {target_kind} reference {qualified_name:?} is not in the project"
    )]
    MissingInternalReference {
        file_path: String,
        json_path: String,
        qualified_name: String,
        target_kind: &'static str,
    },

    /// A target present in the assembled project cannot be marked
    /// `external: true`.
    #[error(
        "{file_path} at {json_path}: {target_kind} reference {qualified_name:?} is marked external but resolves inside the project"
    )]
    ExternalReferenceTargetsProject {
        file_path: String,
        json_path: String,
        qualified_name: String,
        target_kind: &'static str,
    },
}

/// The failures reader pass 2 (identities and references) can return: the
/// variants of [`ProjectSemanticError`] that [`validate_assembled_project`]
/// produces, and no others. The editor's commit applies the same pass to its
/// candidate model ([`validate_model`]); a type that holds only these five
/// lets that caller match every failure exhaustively, with no wildcard arm
/// to hide a variant the pass cannot return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AssembledProjectError {
    /// See [`ProjectSemanticError::DuplicateEntityId`].
    DuplicateEntityId {
        file_path: String,
        json_path: String,
        id: String,
        first_file_path: String,
        first_json_path: String,
    },
    /// See [`ProjectSemanticError::MissingForeignKeyTargetTable`].
    MissingForeignKeyTargetTable {
        file_path: String,
        json_path: String,
        qualified_name: String,
    },
    /// See [`ProjectSemanticError::MissingForeignKeyTargetColumn`].
    MissingForeignKeyTargetColumn {
        file_path: String,
        json_path: String,
        qualified_name: String,
        column: String,
    },
    /// See [`ProjectSemanticError::MissingInternalReference`].
    MissingInternalReference {
        file_path: String,
        json_path: String,
        qualified_name: String,
        target_kind: &'static str,
    },
    /// See [`ProjectSemanticError::ExternalReferenceTargetsProject`].
    ExternalReferenceTargetsProject {
        file_path: String,
        json_path: String,
        qualified_name: String,
        target_kind: &'static str,
    },
}

impl From<AssembledProjectError> for ProjectSemanticError {
    fn from(error: AssembledProjectError) -> Self {
        match error {
            AssembledProjectError::DuplicateEntityId {
                file_path,
                json_path,
                id,
                first_file_path,
                first_json_path,
            } => Self::DuplicateEntityId {
                file_path,
                json_path,
                id,
                first_file_path,
                first_json_path,
            },
            AssembledProjectError::MissingForeignKeyTargetTable {
                file_path,
                json_path,
                qualified_name,
            } => Self::MissingForeignKeyTargetTable {
                file_path,
                json_path,
                qualified_name,
            },
            AssembledProjectError::MissingForeignKeyTargetColumn {
                file_path,
                json_path,
                qualified_name,
                column,
            } => Self::MissingForeignKeyTargetColumn {
                file_path,
                json_path,
                qualified_name,
                column,
            },
            AssembledProjectError::MissingInternalReference {
                file_path,
                json_path,
                qualified_name,
                target_kind,
            } => Self::MissingInternalReference {
                file_path,
                json_path,
                qualified_name,
                target_kind,
            },
            AssembledProjectError::ExternalReferenceTargetsProject {
                file_path,
                json_path,
                qualified_name,
                target_kind,
            } => Self::ExternalReferenceTargetsProject {
                file_path,
                json_path,
                qualified_name,
                target_kind,
            },
        }
    }
}

#[derive(Debug)]
struct EntityLocation {
    file_path: String,
    json_path: String,
}

/// The name sets the reader resolves a [`Reference`] against, built once
/// over the assembled project. Private fields: a lookup goes through
/// [`reference_target_present`] (keyed by the site of the reference), and
/// [`ProjectReferenceIndex::table_columns`] for the one caller that also
/// needs a table's column names.
#[derive(Default)]
pub(crate) struct ProjectReferenceIndex {
    schema_names: HashSet<String>,
    relation_names: HashSet<String>,
    function_names: HashSet<String>,
    table_columns: HashMap<String, HashSet<String>>,
    column_names: HashSet<String>,
}

fn malformed(file_identity: &str, kind: FileKind, reason: String) -> ProjectSemanticError {
    ProjectSemanticError::Malformed {
        file_identity: file_identity.to_string(),
        kind,
        reason,
    }
}

fn record_entity_id(
    locations: &mut HashMap<String, EntityLocation>,
    id: &EntityId,
    file_path: &str,
    json_path: String,
) -> Result<(), AssembledProjectError> {
    if let Some(first) = locations.get(id.as_str()) {
        return Err(AssembledProjectError::DuplicateEntityId {
            file_path: file_path.to_string(),
            json_path,
            id: id.as_str().to_string(),
            first_file_path: first.file_path.clone(),
            first_json_path: first.json_path.clone(),
        });
    }

    locations.insert(
        id.as_str().to_string(),
        EntityLocation {
            file_path: file_path.to_string(),
            json_path,
        },
    );
    Ok(())
}

fn qualified_name(schema_name: &str, object_name: &str) -> String {
    format!("{schema_name}.{object_name}")
}

impl ProjectReferenceIndex {
    /// The column names of the table `qualified_name` (`schema.table`), or
    /// `None` when the project has no such table.
    pub(crate) fn table_columns(&self, qualified_name: &str) -> Option<&HashSet<String>> {
        self.table_columns.get(qualified_name)
    }
}

pub(crate) fn reference_index(schemas: &[SchemaModel]) -> ProjectReferenceIndex {
    let mut index = ProjectReferenceIndex::default();

    for schema in schemas {
        index
            .schema_names
            .insert(schema.name().as_str().to_string());

        for table in schema.tables() {
            let table_name = qualified_name(schema.name().as_str(), table.name().as_str());
            let columns = table
                .columns()
                .iter()
                .map(|column| column.name().as_str().to_string())
                .collect::<HashSet<_>>();
            for column in &columns {
                index.column_names.insert(format!("{table_name}.{column}"));
            }
            index.relation_names.insert(table_name.clone());
            index.table_columns.insert(table_name, columns);
        }

        index.relation_names.extend(
            schema
                .views()
                .iter()
                .map(|view| qualified_name(schema.name().as_str(), view.name().as_str())),
        );
        index
            .relation_names
            .extend(schema.materialized_views().iter().map(|materialized_view| {
                qualified_name(schema.name().as_str(), materialized_view.name().as_str())
            }));
        index.relation_names.extend(
            schema
                .sequences()
                .iter()
                .map(|sequence| qualified_name(schema.name().as_str(), sequence.name().as_str())),
        );
        index.function_names.extend(
            schema
                .functions()
                .iter()
                .map(|function| qualified_name(schema.name().as_str(), function.name().as_str())),
        );
    }

    index
}

/// The one per-site lookup of the reader's pass 2: whether `reference`'s
/// target is present in the assembled project, resolved in the namespace the
/// field at `site` fixes. [`validate_references`] applies it at every site;
/// the editor's commit applies the same function when it decides whether an
/// `external: true` reference has become internal, so the two cannot
/// disagree about what resolves.
///
/// An install schema resolves against schema names; an `ownedBy` against
/// `schema.table.column` names; a partition parent and a foreign key's
/// table against tables; a trigger's function against functions (a
/// procedure never binds a trigger); a constraint trigger's table and every
/// view or materialized-view dependency against relations (tables, views,
/// materialized views and sequences).
pub(crate) fn reference_target_present(
    index: &ProjectReferenceIndex,
    site: ReferenceSite,
    reference: &Reference,
) -> bool {
    let name = reference.qualified_name();
    match site {
        ReferenceSite::InstallSchema => index.schema_names.contains(name),
        ReferenceSite::OwnedBy => index.column_names.contains(name),
        ReferenceSite::PartitionParent | ReferenceSite::ForeignKeyTable => {
            index.table_columns.contains_key(name)
        }
        ReferenceSite::TriggerFunction => index.function_names.contains(name),
        ReferenceSite::ConstraintTable
        | ReferenceSite::ViewDependency
        | ReferenceSite::MaterializedViewDependency => index.relation_names.contains(name),
    }
}

/// The `targetKind` a refusal at `site` names.
fn site_target_kind(site: ReferenceSite) -> &'static str {
    match site {
        ReferenceSite::InstallSchema => "schema",
        ReferenceSite::OwnedBy => "column",
        ReferenceSite::PartitionParent | ReferenceSite::ForeignKeyTable => "table",
        ReferenceSite::TriggerFunction => "function",
        ReferenceSite::ConstraintTable
        | ReferenceSite::ViewDependency
        | ReferenceSite::MaterializedViewDependency => "relation",
    }
}

fn validate_reference(
    reference: &Reference,
    site: ReferenceSite,
    index: &ProjectReferenceIndex,
    file_path: &str,
    json_path: &str,
) -> Result<(), AssembledProjectError> {
    let target_exists = reference_target_present(index, site, reference);
    let target_kind = site_target_kind(site);
    if reference.external() {
        if target_exists {
            return Err(AssembledProjectError::ExternalReferenceTargetsProject {
                file_path: file_path.to_string(),
                json_path: json_path.to_string(),
                qualified_name: reference.qualified_name().to_string(),
                target_kind,
            });
        }
        return Ok(());
    }

    if target_exists {
        return Ok(());
    }

    Err(AssembledProjectError::MissingInternalReference {
        file_path: file_path.to_string(),
        json_path: json_path.to_string(),
        qualified_name: reference.qualified_name().to_string(),
        target_kind,
    })
}

fn validate_foreign_key_reference(
    reference: &Reference,
    referenced_columns: &[String],
    index: &ProjectReferenceIndex,
    file_path: &str,
    constraint_path: &str,
) -> Result<(), AssembledProjectError> {
    if reference.external() {
        return validate_reference(
            reference,
            ReferenceSite::ForeignKeyTable,
            index,
            file_path,
            &format!("{constraint_path}/referencedTable"),
        );
    }

    let table = index.table_columns.get(reference.qualified_name());

    let Some(target_columns) = table else {
        return Err(AssembledProjectError::MissingForeignKeyTargetTable {
            file_path: file_path.to_string(),
            json_path: format!("{constraint_path}/referencedTable"),
            qualified_name: reference.qualified_name().to_string(),
        });
    };

    for (column_index, column) in referenced_columns.iter().enumerate() {
        if !target_columns.contains(column) {
            return Err(AssembledProjectError::MissingForeignKeyTargetColumn {
                file_path: file_path.to_string(),
                json_path: format!("{constraint_path}/referencedColumns/{column_index}"),
                qualified_name: reference.qualified_name().to_string(),
                column: column.clone(),
            });
        }
    }

    Ok(())
}

/// Visits every id-bearing entity of a project once, in the loader's
/// order: extensions first (located in `manifest.json`), then per schema
/// (located in its file label) the schema itself, its sequences, enum,
/// domain and composite types, its tables with their columns,
/// constraints, indexes, triggers and RLS policies, its views, its
/// materialized views with their indexes, its functions and its
/// procedures. `visitor` receives the id, the file label and the JSON
/// pointer of the `id` field; the first `Err` it returns stops the walk
/// and is returned.
///
/// This is the one place the id-bearing families are listed. The loader's
/// duplicate check (`validate_entity_ids`) and the editor's draft-id
/// minting both walk through it, so a family added to the model is added
/// here once.
pub fn visit_entity_ids<E>(
    schemas: &[SchemaModel],
    schema_file_paths: &[String],
    extensions: &[Extension],
    mut visitor: impl FnMut(&EntityId, &str, String) -> Result<(), E>,
) -> Result<(), E> {
    for (extension_index, extension) in extensions.iter().enumerate() {
        visitor(
            extension.id(),
            "manifest.json",
            format!("/extensions/{extension_index}/id"),
        )?;
    }

    for (schema, file_path) in schemas.iter().zip(schema_file_paths) {
        visitor(schema.id(), file_path, "/id".to_string())?;

        for (sequence_index, sequence) in schema.sequences().iter().enumerate() {
            visitor(
                sequence.id(),
                file_path,
                format!("/sequences/{sequence_index}/id"),
            )?;
        }
        for (enum_index, enum_type) in schema.enum_types().iter().enumerate() {
            visitor(
                enum_type.id(),
                file_path,
                format!("/enumTypes/{enum_index}/id"),
            )?;
        }
        for (domain_index, domain_type) in schema.domain_types().iter().enumerate() {
            visitor(
                domain_type.id(),
                file_path,
                format!("/domainTypes/{domain_index}/id"),
            )?;
        }
        for (composite_index, composite_type) in schema.composite_types().iter().enumerate() {
            visitor(
                composite_type.id(),
                file_path,
                format!("/compositeTypes/{composite_index}/id"),
            )?;
        }
        for (table_index, table) in schema.tables().iter().enumerate() {
            let table_path = format!("/tables/{table_index}");
            visitor(table.id(), file_path, format!("{table_path}/id"))?;
            for (column_index, column) in table.columns().iter().enumerate() {
                visitor(
                    column.id(),
                    file_path,
                    format!("{table_path}/columns/{column_index}/id"),
                )?;
            }
            for (constraint_index, constraint) in table.constraints().iter().enumerate() {
                visitor(
                    constraint.id(),
                    file_path,
                    format!("{table_path}/constraints/{constraint_index}/id"),
                )?;
            }
            for (index_index, index) in table.indexes().iter().enumerate() {
                visitor(
                    index.id(),
                    file_path,
                    format!("{table_path}/indexes/{index_index}/id"),
                )?;
            }
            for (trigger_index, trigger) in table.triggers().iter().enumerate() {
                visitor(
                    trigger.id(),
                    file_path,
                    format!("{table_path}/triggers/{trigger_index}/id"),
                )?;
            }
            for (policy_index, policy) in table.rls_policies().iter().enumerate() {
                visitor(
                    policy.id(),
                    file_path,
                    format!("{table_path}/rlsPolicies/{policy_index}/id"),
                )?;
            }
        }
        for (view_index, view) in schema.views().iter().enumerate() {
            visitor(view.id(), file_path, format!("/views/{view_index}/id"))?;
        }
        for (view_index, materialized_view) in schema.materialized_views().iter().enumerate() {
            let view_path = format!("/materializedViews/{view_index}");
            visitor(materialized_view.id(), file_path, format!("{view_path}/id"))?;
            for (index_index, index) in materialized_view.indexes().iter().enumerate() {
                visitor(
                    index.id(),
                    file_path,
                    format!("{view_path}/indexes/{index_index}/id"),
                )?;
            }
        }
        for (function_index, function) in schema.functions().iter().enumerate() {
            visitor(
                function.id(),
                file_path,
                format!("/functions/{function_index}/id"),
            )?;
        }
        for (procedure_index, procedure) in schema.procedures().iter().enumerate() {
            visitor(
                procedure.id(),
                file_path,
                format!("/procedures/{procedure_index}/id"),
            )?;
        }
    }

    Ok(())
}

fn validate_entity_ids(
    schemas: &[SchemaModel],
    schema_file_paths: &[String],
    extensions: &[Extension],
) -> Result<(), AssembledProjectError> {
    let mut locations = HashMap::new();
    visit_entity_ids(
        schemas,
        schema_file_paths,
        extensions,
        |id, file_path, json_path| record_entity_id(&mut locations, id, file_path, json_path),
    )
}

fn validate_references(
    schemas: &[SchemaModel],
    schema_file_paths: &[String],
    extensions: &[Extension],
) -> Result<(), AssembledProjectError> {
    let index = reference_index(schemas);

    for (extension_index, extension) in extensions.iter().enumerate() {
        validate_reference(
            extension.install_schema(),
            ReferenceSite::InstallSchema,
            &index,
            "manifest.json",
            &format!("/extensions/{extension_index}/installSchema"),
        )?;
    }

    for (schema, file_path) in schemas.iter().zip(schema_file_paths) {
        for (sequence_index, sequence) in schema.sequences().iter().enumerate() {
            if let Some(owned_by) = sequence.owned_by() {
                validate_reference(
                    owned_by,
                    ReferenceSite::OwnedBy,
                    &index,
                    file_path,
                    &format!("/sequences/{sequence_index}/ownedBy"),
                )?;
            }
        }

        for (table_index, table) in schema.tables().iter().enumerate() {
            let table_path = format!("/tables/{table_index}");
            if let Some(parent) = table.partition_of() {
                validate_reference(
                    parent,
                    ReferenceSite::PartitionParent,
                    &index,
                    file_path,
                    &format!("{table_path}/partitionOf"),
                )?;
            }
            for (constraint_index, constraint) in table.constraints().iter().enumerate() {
                if let ConstraintKind::ForeignKey {
                    referenced_table,
                    referenced_columns,
                    ..
                } = constraint.kind()
                {
                    validate_foreign_key_reference(
                        referenced_table,
                        referenced_columns,
                        &index,
                        file_path,
                        &format!("{table_path}/constraints/{constraint_index}"),
                    )?;
                }
            }
            for (trigger_index, trigger) in table.triggers().iter().enumerate() {
                let trigger_path = format!("{table_path}/triggers/{trigger_index}");
                validate_reference(
                    trigger.function(),
                    ReferenceSite::TriggerFunction,
                    &index,
                    file_path,
                    &format!("{trigger_path}/function"),
                )?;
                if let Some(constraint_table) = trigger.constraint_table() {
                    validate_reference(
                        constraint_table,
                        ReferenceSite::ConstraintTable,
                        &index,
                        file_path,
                        &format!("{trigger_path}/constraintTable"),
                    )?;
                }
            }
        }

        for (view_index, view) in schema.views().iter().enumerate() {
            for (dependency_index, dependency) in view.dependencies().iter().enumerate() {
                validate_reference(
                    dependency,
                    ReferenceSite::ViewDependency,
                    &index,
                    file_path,
                    &format!("/views/{view_index}/dependencies/{dependency_index}"),
                )?;
            }
        }
        for (view_index, materialized_view) in schema.materialized_views().iter().enumerate() {
            for (dependency_index, dependency) in
                materialized_view.dependencies().iter().enumerate()
            {
                validate_reference(
                    dependency,
                    ReferenceSite::MaterializedViewDependency,
                    &index,
                    file_path,
                    &format!("/materializedViews/{view_index}/dependencies/{dependency_index}"),
                )?;
            }
        }
    }

    Ok(())
}

fn validate_assembled_project(
    schemas: &[SchemaModel],
    schema_file_paths: &[String],
    extensions: &[Extension],
) -> Result<(), AssembledProjectError> {
    validate_entity_ids(schemas, schema_file_paths, extensions)?;
    validate_references(schemas, schema_file_paths, extensions)
}

/// The file label the reader gives a schema's model file in its failures,
/// for a model that has no manifest at hand: `schemas/{name}.json`.
pub(crate) fn model_file_labels(schemas: &[SchemaModel]) -> Vec<String> {
    schemas
        .iter()
        .map(|schema| format!("schemas/{}.json", schema.name().as_str()))
        .collect()
}

/// The reader's pass 2 (identities and references) over an in-memory model,
/// the one rule source the editor's commit shares with [`load_project`]: a
/// model this function refuses is a model `load_project` refuses once it is
/// written, for these families. Failures name their file by
/// [`model_file_labels`].
pub(crate) fn validate_model(
    schemas: &[SchemaModel],
    extensions: &[Extension],
) -> Result<(), AssembledProjectError> {
    validate_assembled_project(schemas, &model_file_labels(schemas), extensions)
}

/// Reader pass 2 (module docs above): assembles a [`LoadedProject`] from
/// `manifest`'s own already-schema-valid contents, `schema_files` (every
/// per-schema model file the manifest's own `schemas[].path` entries
/// name, keyed by that exact path -- pass 1 has already validated each
/// one against `model-file.schema.json`), and `layout`'s own
/// already-schema-valid contents.
///
/// Every check runs before this function returns `Ok` at all -- no
/// partial [`LoadedProject`] is ever produced (spec.md's own acceptance
/// criterion: "never a partially loaded project"). Checks that can be
/// performed cheaply up front (manifest-only invariants) run before this
/// function opens a single schema file; the manifest/file cross-check
/// (`schemas[].id`/`.name` against each file's own top-level `id`/`name`)
/// runs per schema as each is parsed.
pub fn load_project(
    manifest: serde_json::Value,
    schema_files: &HashMap<String, serde_json::Value>,
    layout: serde_json::Value,
) -> Result<LoadedProject, ProjectSemanticError> {
    let mut unknown = UnknownFields::new();
    let mut migrated_files = Vec::new();

    let mut manifest = manifest;
    if let Some(migrated) = migration::migrate("manifest.json", FileKind::Manifest, &mut manifest) {
        migrated_files.push(migrated);
    }
    let parsed_manifest = manifest::manifest_from_value(manifest, &mut unknown)
        .map_err(|reason| malformed("manifest.json", FileKind::Manifest, reason))?;

    // Manifest: Invariants -- "schemas[].path and layoutFile are unique
    // across the whole manifest".
    let mut seen_paths: HashSet<&str> = HashSet::new();
    for path in parsed_manifest
        .schemas
        .iter()
        .map(|entry| entry.path.as_str())
        .chain(std::iter::once(parsed_manifest.layout_file.as_str()))
    {
        if !seen_paths.insert(path) {
            return Err(ProjectSemanticError::DuplicatePath {
                path: path.to_string(),
            });
        }
    }

    // Manifest: Invariants -- "schemas[].id is unique across the array".
    let mut seen_schema_ids: HashSet<&str> = HashSet::new();
    for entry in &parsed_manifest.schemas {
        if !seen_schema_ids.insert(entry.id.as_str()) {
            return Err(ProjectSemanticError::DuplicateSchemaId {
                id: entry.id.as_str().to_string(),
            });
        }
    }

    // Manifest: Invariants -- "extensions[].id is unique across the
    // array".
    let mut seen_extension_ids: HashSet<&str> = HashSet::new();
    for extension in &parsed_manifest.extensions {
        if !seen_extension_ids.insert(extension.id().as_str()) {
            return Err(ProjectSemanticError::DuplicateExtensionId {
                id: extension.id().as_str().to_string(),
            });
        }
    }

    // Parse every schema file the manifest declares, and cross-check each
    // one against its own manifest entry -- Manifest: Invariants: "once
    // the file at `path` is opened, equals that file's own top-level
    // `id`" (and `name`).
    let mut schemas = Vec::with_capacity(parsed_manifest.schemas.len());
    let mut schema_file_paths = Vec::with_capacity(parsed_manifest.schemas.len());
    for entry in &parsed_manifest.schemas {
        let mut file_value = schema_files
            .get(entry.path.as_str())
            .ok_or_else(|| ProjectSemanticError::MissingSchemaFile {
                path: entry.path.clone(),
            })?
            .clone();
        if let Some(migrated) =
            migration::migrate(&entry.path, FileKind::ModelFile, &mut file_value)
        {
            migrated_files.push(migrated);
        }
        let schema = model_file::schema_model_from_value(file_value, &mut unknown)
            .map_err(|reason| malformed(&entry.path, FileKind::ModelFile, reason))?;

        if schema.id() != &entry.id {
            return Err(ProjectSemanticError::SchemaIdMismatch {
                file_path: entry.path.clone(),
                manifest_id: entry.id.as_str().to_string(),
                file_id: schema.id().as_str().to_string(),
            });
        }
        if schema.name() != &entry.name {
            return Err(ProjectSemanticError::SchemaNameMismatch {
                file_path: entry.path.clone(),
                manifest_name: entry.name.as_str().to_string(),
                file_name: schema.name().as_str().to_string(),
            });
        }

        schema_file_paths.push(entry.path.clone());
        schemas.push(schema);
    }

    validate_assembled_project(&schemas, &schema_file_paths, &parsed_manifest.extensions)?;

    let mut layout = layout;
    if let Some(migrated) = migration::migrate("layout.json", FileKind::LayoutFile, &mut layout) {
        migrated_files.push(migrated);
    }
    let parsed_layout = layout_file::layout_file_from_value(layout, &mut unknown)
        .map_err(|reason| malformed("layout.json", FileKind::LayoutFile, reason))?;

    // Layout file: Invariants -- "schemaId is unique across the schemas
    // array".
    let mut seen_layout_schema_ids = HashSet::new();
    for group in &parsed_layout.schemas {
        if !seen_layout_schema_ids.insert(&group.schema_id) {
            return Err(ProjectSemanticError::DuplicateLayoutSchemaId {
                schema_id: group.schema_id.as_str().to_string(),
            });
        }
    }

    // Layout file: Invariants -- "nodeId is unique within one schema
    // group and never repeated across two different groups".
    let mut seen_node_ids = HashSet::new();
    for group in &parsed_layout.schemas {
        for node in &group.nodes {
            if !seen_node_ids.insert(node.entity_id()) {
                return Err(ProjectSemanticError::DuplicateNodeId {
                    node_id: node.entity_id().as_str().to_string(),
                });
            }
        }
    }

    // Layout file: Invariants -- a `schemaId` naming a schema no longer
    // in the project is tolerant, not fatal (module docs above): drop
    // that group's positions, never refuse the load over it. No
    // `tracing::warn!` call here: `crates/core` stays pure (this crate
    // does not depend on `tracing` at all today), matching
    // docs/standards/logging-errors.md's own "pure functions log
    // sparingly; results carry data instead" rule for this layer and
    // `crate::layout::LayoutStore`'s established precedent for the
    // identical shape of problem (its own one-shot
    // `take_recovery_warning` channel) -- surfacing this as a WARN, if a
    // future task decides it should be, is a caller-side concern once
    // this crate actually needs one, not added pre-emptively here
    // (YAGNI).
    let mut layout = LayoutSnapshot::new();
    layout.set_layout_mode(parsed_layout.layout_mode);
    for group in parsed_layout.schemas {
        let is_known = schemas.iter().any(|schema| schema.id() == &group.schema_id);
        if !is_known {
            continue;
        }
        for node in group.nodes {
            layout.set_position(node);
        }
    }

    Ok(LoadedProject {
        schemas,
        extensions: parsed_manifest.extensions,
        layout,
        unknown_fields: unknown,
        migration_report: migration::build_report(migrated_files),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutMode, NodePosition, Position};
    use crate::model::{
        Column, ColumnGenerationRule, Constraint, ConstraintKind, Deferrability, DeleteAction,
        EntityId, ExtensionVersion, MatchType, ObjectName, Reference, ReferentialAction,
        RowSecurity, Table,
    };
    use crate::project::{ProjectWriteInput, validate_project_file, write_project};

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

    fn column(entity_id: &str, column_name: &str) -> Column {
        Column::new(
            id(entity_id),
            name(column_name),
            crate::model::DataType::new("integer").unwrap(),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn table(
        entity_id: &str,
        table_name: &str,
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
    ) -> Table {
        Table::new(
            id(entity_id),
            name(table_name),
            None,
            false,
            columns,
            constraints,
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn schema_with_tables(schema_id: &str, schema_name: &str, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            tables,
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    fn foreign_key(
        entity_id: &str,
        local_column: &str,
        referenced_table: Reference,
        referenced_columns: Vec<&str>,
    ) -> Constraint {
        Constraint::new(
            id(entity_id),
            name(entity_id),
            ConstraintKind::ForeignKey {
                columns: vec![local_column.to_string()],
                referenced_table,
                referenced_columns: referenced_columns.into_iter().map(str::to_string).collect(),
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        )
    }

    /// Builds real writer output for `schemas`/`extensions`/`layout`, runs
    /// every file through pass 1, and returns exactly the inputs
    /// [`load_project`] takes -- the harness every test below shares.
    fn real_project_files(
        schemas: &[SchemaModel],
        extensions: &[Extension],
        layout: &LayoutSnapshot,
    ) -> (
        serde_json::Value,
        HashMap<String, serde_json::Value>,
        serde_json::Value,
    ) {
        let input = ProjectWriteInput::new(schemas, extensions, layout);
        let file_set = write_project(&input).unwrap();

        let manifest =
            validate_project_file("manifest.json", FileKind::Manifest, file_set.manifest())
                .unwrap();

        let schema_files = file_set
            .schemas()
            .iter()
            .map(|schema_file| {
                let value = validate_project_file(
                    schema_file.path(),
                    FileKind::ModelFile,
                    schema_file.contents(),
                )
                .unwrap();
                (schema_file.path().to_string(), value)
            })
            .collect();

        let layout_value =
            validate_project_file("layout.json", FileKind::LayoutFile, file_set.layout()).unwrap();

        (manifest, schema_files, layout_value)
    }

    #[test]
    fn loads_a_minimal_project_successfully() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        assert_eq!(loaded.schemas().len(), 1);
        assert_eq!(loaded.schemas()[0].name().as_str(), "hr");
        assert!(loaded.extensions().is_empty());
        assert_eq!(loaded.layout().layout_mode(), LayoutMode::Preserve);
    }

    #[test]
    fn a_manifest_id_mismatch_against_the_referenced_files_own_id_is_refused() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut manifest = manifest;
        manifest["schemas"][0]["id"] = serde_json::json!("sch_wrong");

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        match error {
            ProjectSemanticError::SchemaIdMismatch {
                manifest_id,
                file_id,
                ..
            } => {
                assert_eq!(manifest_id, "sch_wrong");
                assert_eq!(file_id, "sch_hr");
            }
            other => panic!("expected SchemaIdMismatch, got {other:?}"),
        }
    }

    #[test]
    fn a_manifest_name_mismatch_against_the_referenced_files_own_name_is_refused() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut manifest = manifest;
        manifest["schemas"][0]["name"] = serde_json::json!("not_hr");

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        match error {
            ProjectSemanticError::SchemaNameMismatch {
                manifest_name,
                file_name,
                ..
            } => {
                assert_eq!(manifest_name, "not_hr");
                assert_eq!(file_name, "hr");
            }
            other => panic!("expected SchemaNameMismatch, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_schema_ids_in_the_manifest_are_refused() {
        let schemas = vec![
            empty_schema("sch_hr", "hr"),
            empty_schema("sch_sales", "sales"),
        ];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut manifest = manifest;
        let duplicate_id = manifest["schemas"][0]["id"].clone();
        manifest["schemas"][1]["id"] = duplicate_id;

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        assert!(matches!(
            error,
            ProjectSemanticError::DuplicateSchemaId { .. }
        ));
    }

    #[test]
    fn a_schema_path_reused_as_the_layout_file_path_is_refused() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut manifest = manifest;
        let schema_path = manifest["schemas"][0]["path"].clone();
        manifest["layoutFile"] = schema_path;

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        assert!(matches!(error, ProjectSemanticError::DuplicatePath { .. }));
    }

    #[test]
    fn duplicate_extension_ids_in_the_manifest_are_refused() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let extensions = vec![
            Extension::new(
                id("ext_citext"),
                name("citext"),
                ExtensionVersion::new("1.6").unwrap(),
                true,
                Reference::new("public", true).unwrap(),
                None,
            ),
            Extension::new(
                id("ext_pgcrypto"),
                name("pgcrypto"),
                ExtensionVersion::new("1.3").unwrap(),
                true,
                Reference::new("public", true).unwrap(),
                None,
            ),
        ];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) =
            real_project_files(&schemas, &extensions, &layout);

        let mut manifest = manifest;
        let duplicate_id = manifest["extensions"][0]["id"].clone();
        manifest["extensions"][1]["id"] = duplicate_id;

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        assert!(matches!(
            error,
            ProjectSemanticError::DuplicateExtensionId { .. }
        ));
    }

    #[test]
    fn a_missing_schema_file_is_refused() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, _schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let empty_files: HashMap<String, serde_json::Value> = HashMap::new();

        let error = load_project(manifest, &empty_files, layout_value).unwrap_err();

        match error {
            ProjectSemanticError::MissingSchemaFile { path } => {
                assert_eq!(path, "schemas/hr.json");
            }
            other => panic!("expected MissingSchemaFile, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_layout_schema_ids_are_refused() {
        let schemas = vec![
            empty_schema("sch_hr", "hr"),
            empty_schema("sch_sales", "sales"),
        ];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut layout_value = layout_value;
        let duplicate_id = layout_value["schemas"][0]["schemaId"].clone();
        layout_value["schemas"][1]["schemaId"] = duplicate_id;

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        assert!(matches!(
            error,
            ProjectSemanticError::DuplicateLayoutSchemaId { .. }
        ));
    }

    #[test]
    fn duplicate_node_ids_across_two_layout_groups_are_refused() {
        let table = Table::new(
            id("tbl_shared"),
            name("shared"),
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
        let sales = SchemaModel::new(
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
        let hr = empty_schema("sch_hr", "hr");
        let schemas = vec![sales, hr];
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            id("tbl_shared"),
            Position::new(1.0, 2.0),
            true,
        ));
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        // The writer never produces this shape itself (a node id is only
        // ever grouped under its one real owning schema) -- this
        // reproduces an externally hand-edited file that duplicates a
        // node position into a second schema's group, the case Layout
        // file: Invariants forbids.
        // The manifest's own name-ordering (`writer`'s own module docs)
        // puts `hr` before `sales`; the real node position landed in
        // `sales`'s own group (`schemas[1]`) -- duplicate it into `hr`'s
        // (`schemas[0]`, empty in the real writer output).
        let mut layout_value = layout_value;
        let node = layout_value["schemas"][1]["nodes"][0].clone();
        layout_value["schemas"][0]["nodes"] = serde_json::json!([node]);

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        assert!(matches!(
            error,
            ProjectSemanticError::DuplicateNodeId { .. }
        ));
    }

    #[test]
    fn a_stale_layout_schema_id_is_dropped_tolerantly_not_refused() {
        // Layout file: Invariants -- "A schemaId naming a schema no
        // longer in the project ... is not an error at the
        // file-parsing level ... the reader simply has nothing to attach
        // that group's positions to and drops them."
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut layout_value = layout_value;
        layout_value["schemas"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "schemaId": "sch_long_gone",
                "nodes": [
                    { "nodeId": "tbl_long_gone", "x": 0.0, "y": 0.0, "userOwned": false }
                ]
            }));

        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        assert_eq!(loaded.layout().node_count(), 0);
    }

    #[test]
    fn a_procedure_cannot_satisfy_an_internal_trigger_function_reference() {
        use crate::model::{
            Function, Language, ParallelSafety, Procedure, RoutineSecurity, SourceCode, Trigger,
            TriggerEvent, TriggerLevel, TriggerTiming, Volatility,
        };
        let trigger = Trigger::new(
            id("trg_audit"),
            name("audit"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new("sales.log_change", false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![trigger],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let procedure = Procedure::new(
            id("prc_log"),
            name("log_change"),
            vec![],
            Language::new("plpgsql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new("BEGIN END;").unwrap(),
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
            vec![procedure],
        );
        let (manifest, schema_files, layout) =
            real_project_files(std::slice::from_ref(&schema), &[], &LayoutSnapshot::new());
        let error = load_project(manifest, &schema_files, layout).unwrap_err();
        assert!(
            matches!(error, ProjectSemanticError::MissingInternalReference {
            file_path, json_path, target_kind: "function", ..
        } if file_path == "schemas/sales.json" && json_path == "/tables/0/triggers/0/function")
        );

        let function = Function::new(
            id("fn_log"),
            name("log_change"),
            vec![],
            crate::model::DataType::new("trigger").unwrap(),
            false,
            Language::new("plpgsql").unwrap(),
            Volatility::Volatile,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            SourceCode::new("BEGIN RETURN NEW; END;").unwrap(),
            None,
        );
        let schema = SchemaModel::new(
            schema.id().clone(),
            schema.name().clone(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            schema.tables().to_vec(),
            vec![],
            vec![],
            vec![function],
            vec![],
        );
        let (manifest, schema_files, layout) =
            real_project_files(&[schema], &[], &LayoutSnapshot::new());
        assert!(load_project(manifest, &schema_files, layout).is_ok());
    }

    /// What a constraint trigger's `constraintTable` names in the
    /// constraint-table tests below. The first five are the relkinds
    /// `CREATE CONSTRAINT TRIGGER ... FROM` accepts (`pg_class.relkind`
    /// `r`, `p`, `v`, `m`, `S`); the rest are names no relation holds.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum ConstraintTarget {
        Table,
        PartitionedTable,
        View,
        MaterializedView,
        Sequence,
        FunctionOnly,
        ProcedureOnly,
        EnumOnly,
        DomainOnly,
        CompositeOnly,
        ColumnKey,
        Absent,
    }

    const CONSTRAINT_TARGETS: [ConstraintTarget; 12] = [
        ConstraintTarget::Table,
        ConstraintTarget::PartitionedTable,
        ConstraintTarget::View,
        ConstraintTarget::MaterializedView,
        ConstraintTarget::Sequence,
        ConstraintTarget::FunctionOnly,
        ConstraintTarget::ProcedureOnly,
        ConstraintTarget::EnumOnly,
        ConstraintTarget::DomainOnly,
        ConstraintTarget::CompositeOnly,
        ConstraintTarget::ColumnKey,
        ConstraintTarget::Absent,
    ];

    /// Where the named target lives relative to the trigger's own schema
    /// `sales`: in it, in another selected schema `ops`, or in `arch`,
    /// which the project does not hold.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum ConstraintTargetSchema {
        Same,
        OtherSelected,
        Unselected,
    }

    const CONSTRAINT_TARGET_SCHEMAS: [ConstraintTargetSchema; 3] = [
        ConstraintTargetSchema::Same,
        ConstraintTargetSchema::OtherSelected,
        ConstraintTargetSchema::Unselected,
    ];

    /// The standing rule for an `external: true` reference: accepted
    /// exactly when its target is not in the project.
    fn external_reference_accepted(target_present: bool) -> bool {
        !target_present
    }

    /// Independent oracle, written from `pg_class.relkind` semantics and
    /// not from the loader: the relations `FROM` accepts.
    fn is_constraint_relation(target: ConstraintTarget) -> bool {
        matches!(
            target,
            ConstraintTarget::Table
                | ConstraintTarget::PartitionedTable
                | ConstraintTarget::View
                | ConstraintTarget::MaterializedView
                | ConstraintTarget::Sequence
        )
    }

    /// Builds the project holding one constraint trigger on `sales.a_host`
    /// whose `constraintTable` names `<schema>.tgt` (or, for
    /// [`ConstraintTarget::ColumnKey`], the column key `<schema>.a_host.id`),
    /// and returns the schemas plus whether the named target is present
    /// as a relation of the project.
    fn constraint_trigger_project(
        target: ConstraintTarget,
        location: ConstraintTargetSchema,
        external: bool,
    ) -> (Vec<SchemaModel>, bool) {
        use crate::model::{
            CompositeType, ConstraintTriggerDetails, DomainType, EnumType, Function, Language,
            MaterializedView, ParallelSafety, PartitionStrategy, Partitioning, Procedure,
            RoutineSecurity, Sequence, SourceCode, Trigger, TriggerEvent, TriggerLevel,
            TriggerTiming, View, Volatility,
        };
        use crate::model::{DataType, Definition};

        let target_schema = match location {
            ConstraintTargetSchema::Same => "sales",
            ConstraintTargetSchema::OtherSelected => "ops",
            ConstraintTargetSchema::Unselected => "arch",
        };
        let qualified = if target == ConstraintTarget::ColumnKey {
            format!("{target_schema}.a_host.id")
        } else {
            format!("{target_schema}.tgt")
        };
        let trigger = Trigger::new(
            id("trg_ct"),
            name("ct"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new("sales.trg_fn", false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::NotDeferrable,
                Some(Reference::new(qualified, external).unwrap()),
            )),
            None,
        );
        let host = Table::new(
            id("tbl_host"),
            name("a_host"),
            None,
            false,
            vec![column("col_host_id", "id")],
            vec![],
            vec![],
            vec![trigger],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let trigger_function = |entity_id: &str, function_name: &str| {
            Function::new(
                id(entity_id),
                name(function_name),
                vec![],
                DataType::new("trigger").unwrap(),
                false,
                Language::new("plpgsql").unwrap(),
                Volatility::Volatile,
                RoutineSecurity::Invoker,
                vec![],
                false,
                ParallelSafety::Unsafe,
                false,
                100.0,
                0.0,
                SourceCode::new("BEGIN RETURN NEW; END;").unwrap(),
                None,
            )
        };

        let mut tables = vec![];
        let mut views = vec![];
        let mut materialized_views = vec![];
        let mut sequences = vec![];
        let mut enums = vec![];
        let mut domains = vec![];
        let mut composites = vec![];
        let mut functions = vec![];
        let mut procedures = vec![];
        match target {
            ConstraintTarget::Table => {
                tables.push(table("tbl_tgt", "tgt", vec![], vec![]));
            }
            ConstraintTarget::PartitionedTable => {
                tables.push(Table::new(
                    id("tbl_tgt"),
                    name("tgt"),
                    None,
                    false,
                    vec![column("col_tgt_id", "id")],
                    vec![],
                    vec![],
                    vec![],
                    RowSecurity::new(false, false),
                    vec![],
                    Some(Partitioning::new(
                        PartitionStrategy::Range,
                        vec!["id".to_string()],
                    )),
                    None,
                ));
            }
            ConstraintTarget::View => views.push(View::new(
                id("vw_tgt"),
                name("tgt"),
                vec![],
                Definition::new("SELECT 1").unwrap(),
                vec![],
                None,
                false,
                false,
                None,
            )),
            ConstraintTarget::MaterializedView => {
                materialized_views.push(MaterializedView::new(
                    id("mv_tgt"),
                    name("tgt"),
                    vec![],
                    Definition::new("SELECT 1").unwrap(),
                    vec![],
                    true,
                    vec![],
                    None,
                ));
            }
            ConstraintTarget::Sequence => sequences.push(Sequence::new(
                id("seq_tgt"),
                name("tgt"),
                DataType::new("bigint").unwrap(),
                false,
                1,
                1,
                1,
                i64::MAX,
                1,
                false,
                None,
                None,
            )),
            ConstraintTarget::FunctionOnly => functions.push(trigger_function("fn_tgt", "tgt")),
            ConstraintTarget::ProcedureOnly => procedures.push(Procedure::new(
                id("prc_tgt"),
                name("tgt"),
                vec![],
                Language::new("plpgsql").unwrap(),
                RoutineSecurity::Invoker,
                vec![],
                SourceCode::new("BEGIN END;").unwrap(),
                None,
            )),
            ConstraintTarget::EnumOnly => enums.push(EnumType::new(
                id("enm_tgt"),
                name("tgt"),
                vec!["a".to_string()],
                None,
            )),
            ConstraintTarget::DomainOnly => domains.push(DomainType::new(
                id("dom_tgt"),
                name("tgt"),
                DataType::new("integer").unwrap(),
                None,
                false,
                None,
                vec![],
                None,
            )),
            ConstraintTarget::CompositeOnly => {
                composites.push(CompositeType::new(id("cmp_tgt"), name("tgt"), vec![], None));
            }
            ConstraintTarget::ColumnKey | ConstraintTarget::Absent => {}
        }

        let mut schemas = vec![];
        // `sales` always holds the host table and the trigger function;
        // the target object joins whichever selected schema it lives in.
        let holds_target = |schema_name: &str| {
            location != ConstraintTargetSchema::Unselected && schema_name == target_schema
        };
        let build = |schema_id: &str, schema_name: &str, is_sales: bool| {
            let with_target = holds_target(schema_name);
            let mut schema_tables = if is_sales { vec![host.clone()] } else { vec![] };
            let mut schema_functions = if is_sales {
                vec![trigger_function("fn_trg", "trg_fn")]
            } else {
                vec![]
            };
            if with_target {
                schema_tables.extend(tables.iter().cloned());
                schema_functions.extend(functions.iter().cloned());
            }
            SchemaModel::new(
                id(schema_id),
                name(schema_name),
                None,
                if with_target {
                    sequences.clone()
                } else {
                    vec![]
                },
                if with_target { enums.clone() } else { vec![] },
                if with_target { domains.clone() } else { vec![] },
                if with_target {
                    composites.clone()
                } else {
                    vec![]
                },
                schema_tables,
                if with_target { views.clone() } else { vec![] },
                if with_target {
                    materialized_views.clone()
                } else {
                    vec![]
                },
                schema_functions,
                if with_target {
                    procedures.clone()
                } else {
                    vec![]
                },
            )
        };
        schemas.push(build("sch_sales", "sales", true));
        schemas.push(build("sch_ops", "ops", false));

        let target_present =
            is_constraint_relation(target) && location != ConstraintTargetSchema::Unselected;
        (schemas, target_present)
    }

    fn load_constraint_trigger_project(
        schemas: &[SchemaModel],
    ) -> Result<LoadedProject, ProjectSemanticError> {
        let (manifest, schema_files, layout) =
            real_project_files(schemas, &[], &LayoutSnapshot::new());
        load_project(manifest, &schema_files, layout)
    }

    #[test]
    fn a_constraint_trigger_from_a_view_a_materialized_view_or_a_sequence_resolves_internally() {
        for target in [
            ConstraintTarget::View,
            ConstraintTarget::MaterializedView,
            ConstraintTarget::Sequence,
        ] {
            let (schemas, _) =
                constraint_trigger_project(target, ConstraintTargetSchema::Same, false);
            let loaded = load_constraint_trigger_project(&schemas);
            assert!(loaded.is_ok(), "{target:?}: {:?}", loaded.err());
        }
    }

    #[test]
    fn an_internal_constraint_table_naming_no_relation_is_refused() {
        for target in [ConstraintTarget::Absent, ConstraintTarget::FunctionOnly] {
            let (schemas, _) =
                constraint_trigger_project(target, ConstraintTargetSchema::Same, false);
            let error = load_constraint_trigger_project(&schemas).unwrap_err();
            assert!(
                matches!(&error, ProjectSemanticError::MissingInternalReference {
                    file_path,
                    json_path,
                    target_kind: "relation",
                    ..
                } if file_path == "schemas/sales.json"
                    && json_path == "/tables/0/triggers/0/constraintTable"),
                "{target:?}: {error:?}"
            );
        }
    }

    #[test]
    fn the_constraint_table_verdict_matches_the_relkind_oracle_over_the_target_range() {
        let mut cases = 0;
        for target in CONSTRAINT_TARGETS {
            for location in CONSTRAINT_TARGET_SCHEMAS {
                for external in [false, true] {
                    let (schemas, target_present) =
                        constraint_trigger_project(target, location, external);
                    let accepted = if external {
                        external_reference_accepted(target_present)
                    } else {
                        target_present
                    };
                    let result = load_constraint_trigger_project(&schemas);
                    let case = format!("{target:?} in {location:?}, external {external}");
                    if accepted {
                        assert!(result.is_ok(), "{case}: {:?}", result.err());
                    } else if external {
                        assert!(
                            matches!(&result, Err(ProjectSemanticError::ExternalReferenceTargetsProject {
                                json_path,
                                target_kind: "relation",
                                ..
                            }) if json_path == "/tables/0/triggers/0/constraintTable"),
                            "{case}: {result:?}"
                        );
                    } else {
                        assert!(
                            matches!(&result, Err(ProjectSemanticError::MissingInternalReference {
                                json_path,
                                target_kind: "relation",
                                ..
                            }) if json_path == "/tables/0/triggers/0/constraintTable"),
                            "{case}: {result:?}"
                        );
                    }
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 72);
    }

    #[test]
    fn duplicate_nested_entity_ids_are_refused_with_their_file_and_json_paths() {
        let orders = table(
            "tbl_orders",
            "orders",
            vec![column("tbl_orders", "order_id")],
            vec![],
        );
        let schemas = vec![schema_with_tables("sch_sales", "sales", vec![orders])];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        match error {
            ProjectSemanticError::DuplicateEntityId {
                file_path,
                json_path,
                id,
                first_file_path,
                first_json_path,
            } => {
                assert_eq!(file_path, "schemas/sales.json");
                assert_eq!(json_path, "/tables/0/columns/0/id");
                assert_eq!(id, "tbl_orders");
                assert_eq!(first_file_path, "schemas/sales.json");
                assert_eq!(first_json_path, "/tables/0/id");
            }
            other => panic!("expected DuplicateEntityId, got {other:?}"),
        }
    }

    #[test]
    fn an_internal_foreign_key_to_a_missing_cross_schema_table_is_refused() {
        let orders = table(
            "tbl_sales_orders",
            "orders",
            vec![column("col_sales_orders_customer_id", "customer_id")],
            vec![foreign_key(
                "con_sales_orders_customer_fk",
                "customer_id",
                Reference::new("hr.customers", false).unwrap(),
                vec!["customer_id"],
            )],
        );
        let schemas = vec![schema_with_tables("sch_sales", "sales", vec![orders])];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        match error {
            ProjectSemanticError::MissingForeignKeyTargetTable {
                file_path,
                json_path,
                qualified_name,
            } => {
                assert_eq!(file_path, "schemas/sales.json");
                assert_eq!(json_path, "/tables/0/constraints/0/referencedTable");
                assert_eq!(qualified_name, "hr.customers");
            }
            other => panic!("expected MissingForeignKeyTargetTable, got {other:?}"),
        }
    }

    #[test]
    fn an_internal_foreign_key_to_a_missing_target_column_is_refused() {
        let employees = table(
            "tbl_hr_employees",
            "employees",
            vec![column("col_hr_employees_employee_id", "employee_id")],
            vec![],
        );
        let orders = table(
            "tbl_sales_orders",
            "orders",
            vec![column("col_sales_orders_employee_id", "employee_id")],
            vec![foreign_key(
                "con_sales_orders_employee_fk",
                "employee_id",
                Reference::new("hr.employees", false).unwrap(),
                vec!["missing_employee_id"],
            )],
        );
        let schemas = vec![
            schema_with_tables("sch_hr", "hr", vec![employees]),
            schema_with_tables("sch_sales", "sales", vec![orders]),
        ];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let error = load_project(manifest, &schema_files, layout_value).unwrap_err();

        match error {
            ProjectSemanticError::MissingForeignKeyTargetColumn {
                file_path,
                json_path,
                qualified_name,
                column,
            } => {
                assert_eq!(file_path, "schemas/sales.json");
                assert_eq!(json_path, "/tables/0/constraints/0/referencedColumns/0");
                assert_eq!(qualified_name, "hr.employees");
                assert_eq!(column, "missing_employee_id");
            }
            other => panic!("expected MissingForeignKeyTargetColumn, got {other:?}"),
        }
    }

    #[test]
    fn cross_schema_and_external_foreign_key_references_are_retained() {
        let employees = table(
            "tbl_hr_employees",
            "employees",
            vec![column("col_hr_employees_employee_id", "employee_id")],
            vec![],
        );
        let orders = table(
            "tbl_sales_orders",
            "orders",
            vec![
                column("col_sales_orders_employee_id", "employee_id"),
                column("col_sales_orders_account_id", "account_id"),
            ],
            vec![
                foreign_key(
                    "con_sales_orders_employee_fk",
                    "employee_id",
                    Reference::new("hr.employees", false).unwrap(),
                    vec!["employee_id"],
                ),
                foreign_key(
                    "con_sales_orders_account_fk",
                    "account_id",
                    Reference::new("outside.accounts", true).unwrap(),
                    vec!["account_id"],
                ),
            ],
        );
        let schemas = vec![
            schema_with_tables("sch_hr", "hr", vec![employees]),
            schema_with_tables("sch_sales", "sales", vec![orders]),
        ];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        assert_eq!(loaded.schemas(), schemas.as_slice());
    }

    #[test]
    fn a_malformed_manifest_is_reported_as_a_typed_error_not_a_panic() {
        let manifest = serde_json::json!({
            "schemas": "not an array",
            "layoutFile": "layout.json",
            "extensions": [],
        });

        let error = load_project(manifest, &HashMap::new(), serde_json::json!({})).unwrap_err();

        assert!(matches!(
            error,
            ProjectSemanticError::Malformed {
                kind: FileKind::Manifest,
                ..
            }
        ));
    }

    // ---------------------------------------------------------------
    // Save -> load round-trip equality -- the task's own explicit second
    // half (spec.md's acceptance criterion: "the resulting model and
    // layout equal the saved state exactly").
    // ---------------------------------------------------------------

    #[test]
    fn a_rich_project_round_trips_through_write_and_load_exactly() {
        use crate::model::{
            AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, CheckOption, Column,
            ColumnGenerationRule, ColumnOrExpression, CompositeAttribute, CompositeType,
            Constraint, ConstraintKind, DataType, Deferrability, Definition, DomainCheckConstraint,
            DomainType, EnumType, ExclusionElement, Function, IdentityGeneration, IdentitySequence,
            Index, IndexColumn, Language, MatchType, MaterializedView, ParallelSafety,
            PartitionMembership, PartitionStrategy, Partitioning, PolicyCommand, Procedure,
            ReferentialAction, RlsPolicy, RoutineSecurity, Sequence, SourceCode, Trigger,
            TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
        };

        let dt = |s: &str| DataType::new(s).unwrap();

        let orders_pk = Constraint::new(
            id("con_orders_pkey"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["order_id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let orders_customer_fk = Constraint::new(
            id("con_orders_customer_fk"),
            name("orders_customer_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["customer_id".to_string()],
                referenced_table: Reference::new("sales.customers", false).unwrap(),
                referenced_columns: vec!["customer_id".to_string()],
                on_delete: crate::model::DeleteAction::Cascade,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let orders_check = Constraint::new(
            id("con_orders_total_check"),
            name("orders_total_check"),
            ConstraintKind::Check(CheckConstraintDetails::new("total >= 0", false, false).unwrap()),
        );
        // Cascade review (project-save-load task 7 amendment): the
        // ConstraintKindRead::Unique read arm was never deserialized in
        // any test -- only PrimaryKey/ForeignKey/Check were exercised via
        // this fixture.
        let orders_unique = Constraint::new(
            id("con_orders_order_customer_unique"),
            name("orders_order_customer_unique"),
            ConstraintKind::Unique {
                columns: vec!["order_id".to_string(), "customer_id".to_string()],
                include: vec![],
                nulls_not_distinct: true,
                deferrability: Deferrability::NotDeferrable,
            },
        );
        // Same amendment: the ConstraintKindRead::Exclusion read arm was
        // never deserialized in any test either.
        let orders_no_overlap_excl = Constraint::new(
            id("con_orders_no_overlap"),
            name("orders_no_overlap_excl"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column("customer_id".to_string()),
                    None,
                    None,
                    None,
                    None,
                    "=",
                )],
                predicate: None,
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        // Same amendment: the fixture's only foreign key used
        // DeleteAction::Cascade, which carries no columns payload, so the
        // Some(columns) read path for the SetNull/SetDefault arms was
        // never exercised -- a second foreign key with a real, non-empty
        // onDeleteSetColumns payload closes that gap without disturbing
        // the existing Cascade coverage above.
        let orders_warehouse_fk = Constraint::new(
            id("con_orders_warehouse_fk"),
            name("orders_warehouse_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["warehouse_id".to_string()],
                referenced_table: Reference::new("sales.warehouses", false).unwrap(),
                referenced_columns: vec!["warehouse_id".to_string()],
                on_delete: crate::model::DeleteAction::SetNull {
                    columns: Some(vec!["warehouse_id".to_string()]),
                },
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let orders_index = Index::new(
            id("idx_orders_customer"),
            name("orders_customer_idx"),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![IndexColumn::new(
                ColumnOrExpression::Column("customer_id".to_string()),
                None,
                None,
                None,
                None,
            )],
            vec![],
            false,
            None,
        );
        let orders_trigger = Trigger::new(
            id("trg_orders_audit"),
            name("orders_audit"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert, TriggerEvent::Update],
            TriggerLevel::Row,
            Reference::new("audit.log_change", true).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        let orders_policy = RlsPolicy::new(
            id("pol_orders_owner"),
            name("orders_owner"),
            true,
            PolicyCommand::Select,
            vec!["acme_sales".to_string()],
            Some("true".to_string()),
            None,
            None,
        );
        let orders_table = Table::new(
            id("tbl_orders"),
            name("orders"),
            Some("Sales orders".to_string()),
            false,
            vec![
                Column::new(
                    id("col_order_id"),
                    name("order_id"),
                    dt("integer"),
                    None,
                    true,
                    ColumnGenerationRule::Identity(
                        IdentityGeneration::Always,
                        IdentitySequence::new(
                            dt("integer"),
                            false,
                            1,
                            1,
                            1,
                            2_147_483_647,
                            1,
                            false,
                        ),
                    ),
                    None,
                ),
                Column::new(
                    id("col_customer_id"),
                    name("customer_id"),
                    dt("integer"),
                    None,
                    true,
                    ColumnGenerationRule::None,
                    None,
                ),
                Column::new(
                    id("col_total"),
                    name("total"),
                    dt("numeric(12,2)"),
                    None,
                    false,
                    ColumnGenerationRule::DefaultExpression("0".to_string()),
                    None,
                ),
                // Backs orders_warehouse_fk's real onDeleteSetColumns
                // payload above (module docs on that constraint).
                Column::new(
                    id("col_warehouse_id"),
                    name("warehouse_id"),
                    dt("integer"),
                    None,
                    false,
                    ColumnGenerationRule::None,
                    None,
                ),
            ],
            vec![
                orders_pk,
                orders_customer_fk,
                orders_check,
                orders_unique,
                orders_no_overlap_excl,
                orders_warehouse_fk,
            ],
            vec![orders_index],
            vec![orders_trigger],
            RowSecurity::new(true, false),
            vec![orders_policy],
            None,
            None,
        );

        // Cascade review (project-save-load task 7 amendment): View's
        // checkOption enum parse (check_option_from_str) was never
        // exercised -- the fixture's only view had checkOption: null.
        let orders_view = View::new(
            id("vw_recent_orders"),
            name("v_recent_orders"),
            vec![ViewColumn::new(name("order_id"), dt("integer"), None)],
            Definition::new("SELECT order_id FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            Some(CheckOption::Cascaded),
            false,
            false,
            None,
        );

        let invoice_seq = Sequence::new(
            id("seq_invoice_number"),
            name("invoice_number_seq"),
            dt("bigint"),
            false,
            10_000,
            1,
            1,
            9_223_372_036_854_775_807,
            20,
            false,
            None,
            None,
        );

        let role_enum = EnumType::new(
            id("enm_employee_role"),
            name("employee_role"),
            vec!["staff".to_string(), "manager".to_string()],
            None,
        );

        let email_domain = DomainType::new(
            id("dom_email_address"),
            name("email_address"),
            dt("citext"),
            None,
            false,
            None,
            vec![DomainCheckConstraint::new(None, "VALUE ~ '@'", false)],
            None,
        );

        let address_composite = CompositeType::new(
            id("cmp_address"),
            name("address"),
            vec![CompositeAttribute::new(
                name("city"),
                dt("text"),
                None,
                None,
            )],
            None,
        );

        let order_total_fn = Function::new(
            id("fn_order_total"),
            name("order_total"),
            vec![Argument::new(
                Some(name("p_order_id")),
                dt("integer"),
                ArgumentMode::In,
                None,
            )],
            dt("numeric"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Stable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 1").unwrap(),
            None,
        );

        let archive_orders_proc = Procedure::new(
            id("prc_archive_orders"),
            name("archive_orders"),
            vec![],
            Language::new("plpgsql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new("BEGIN END;").unwrap(),
            None,
        );

        // Cascade review (project-save-load task 7 amendment):
        // materialized_view_from_read was never fed a materialized view
        // to deserialize in any test.
        let orders_summary_mv = MaterializedView::new(
            id("mv_orders_summary"),
            name("orders_summary"),
            vec![ViewColumn::new(name("customer_id"), dt("integer"), None)],
            Definition::new("SELECT customer_id FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            true,
            vec![],
            Some("Rolled-up per-customer order totals".to_string()),
        );

        // Same amendment: the table partitioning/partition-membership
        // happy path (Some(Partitioning)/Some(PartitionMembership)
        // actually round-tripping to equal values) was never asserted --
        // the only existing partition-adjacent test exercised the
        // (now-widened) error path only.
        let orders_partitioned = Table::new(
            id("tbl_orders_partitioned"),
            name("orders_partitioned"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            Some(Partitioning::new(
                PartitionStrategy::Range,
                vec!["order_date".to_string()],
            )),
            None,
        );
        let orders_partitioned_2024 = Table::new(
            id("tbl_orders_partitioned_2024"),
            name("orders_partitioned_2024"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            Some(PartitionMembership::new(
                Reference::new("sales.orders_partitioned", false).unwrap(),
                "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
                false,
            )),
        );

        let customers_table = table(
            "tbl_customers",
            "customers",
            vec![column("col_customers_customer_id", "customer_id")],
            vec![],
        );
        let warehouses_table = table(
            "tbl_warehouses",
            "warehouses",
            vec![column("col_warehouses_warehouse_id", "warehouse_id")],
            vec![],
        );

        let sales_schema = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            Some("Sales schema".to_string()),
            vec![invoice_seq],
            vec![role_enum],
            vec![email_domain],
            vec![address_composite],
            vec![
                customers_table,
                orders_table,
                orders_partitioned,
                orders_partitioned_2024,
                warehouses_table,
            ],
            vec![orders_view],
            vec![orders_summary_mv],
            vec![order_total_fn],
            vec![archive_orders_proc],
        );
        let hr_schema = empty_schema("sch_hr", "hr");

        let schemas = vec![hr_schema, sales_schema];
        let extensions = vec![Extension::new(
            id("ext_citext"),
            name("citext"),
            ExtensionVersion::new("1.6").unwrap(),
            true,
            Reference::new("public", true).unwrap(),
            Some("data type for case-insensitive character strings".to_string()),
        )];
        let mut layout = LayoutSnapshot::new();
        layout.set_layout_mode(LayoutMode::Automatic);
        layout.set_position(NodePosition::new(
            id("tbl_orders"),
            Position::new(240.0, 96.0),
            true,
        ));

        let (manifest, schema_files, layout_value) =
            real_project_files(&schemas, &extensions, &layout);

        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        // model-files.md's own `schemas`/`extensions` ordering rule is
        // deterministic (name order), so the writer's `schemas` order
        // above (`hr`, `sales`) already matches what the reader hands
        // back -- direct `Vec` equality is meaningful, not merely a set
        // comparison.
        assert_eq!(loaded.schemas(), schemas.as_slice());
        assert_eq!(loaded.extensions(), extensions.as_slice());
        assert_eq!(loaded.layout(), &layout);
    }

    // ---------------------------------------------------------------
    // Unknown-field round-trip and migration reporting (task 8): the
    // whole-pipeline half of this task's own acceptance proof --
    // `manifest`/`layout_file`/`model_file`'s own per-module tests
    // already prove capture and merge-back in isolation; these prove
    // `load_project` actually accumulates one `UnknownFields` across
    // every file, and that a save immediately following an unchanged
    // load reproduces the exact same bytes.
    // ---------------------------------------------------------------

    #[test]
    fn a_fresh_load_with_nothing_unrecognized_reports_an_empty_unknown_fields_and_migration_report()
    {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        assert!(loaded.unknown_fields().is_empty());
        assert!(loaded.migration_report().is_empty());
    }

    #[test]
    fn load_project_accumulates_unknown_fields_captured_anywhere_across_the_whole_project() {
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut manifest = manifest;
        manifest["fromTheManifest"] = serde_json::json!("kept");
        let mut schema_files = schema_files;
        let mut hr_file = schema_files.get("schemas/hr.json").unwrap().clone();
        hr_file["fromTheModelFile"] = serde_json::json!("kept");
        schema_files.insert("schemas/hr.json".to_string(), hr_file);
        let mut layout_value = layout_value;
        layout_value["fromTheLayoutFile"] = serde_json::json!("kept");

        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        assert!(!loaded.unknown_fields().is_empty());
        let json = write_project(
            &ProjectWriteInput::new(loaded.schemas(), loaded.extensions(), loaded.layout())
                .with_unknown_fields(loaded.unknown_fields()),
        )
        .unwrap();
        assert!(json.manifest().contains("fromTheManifest"));
        assert!(json.schemas()[0].contents().contains("fromTheModelFile"));
        assert!(json.layout().contains("fromTheLayoutFile"));
    }

    #[test]
    fn writing_immediately_after_an_unchanged_load_reproduces_byte_identical_files() {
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
            id("sch_hr"),
            name("hr"),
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
        let extensions = vec![Extension::new(
            id("ext_citext"),
            name("citext"),
            ExtensionVersion::new("1.6").unwrap(),
            true,
            Reference::new("public", true).unwrap(),
            None,
        )];
        let mut layout = LayoutSnapshot::new();
        layout.set_layout_mode(crate::layout::LayoutMode::Automatic);
        layout.set_position(NodePosition::new(
            id("tbl_orders"),
            Position::new(1.0, 2.0),
            true,
        ));

        let original = ProjectWriteInput::new(&schemas, &extensions, &layout);
        let original_file_set = write_project(&original).unwrap();

        let (manifest, schema_files, layout_value) =
            real_project_files(&schemas, &extensions, &layout);
        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        let resaved = write_project(
            &ProjectWriteInput::new(loaded.schemas(), loaded.extensions(), loaded.layout())
                .with_unknown_fields(loaded.unknown_fields()),
        )
        .unwrap();

        assert_eq!(resaved.manifest(), original_file_set.manifest());
        assert_eq!(resaved.layout(), original_file_set.layout());
        assert_eq!(
            resaved.schemas()[0].contents(),
            original_file_set.schemas()[0].contents()
        );
    }

    #[test]
    fn a_table_with_one_constraint_of_every_kind_resaves_byte_identical_through_a_full_write_validate_load_write_cycle()
     {
        // Regression coverage for the `ConstraintRead` double-flatten
        // defect (`model_file::ConstraintRead`'s own module docs have
        // the full defect writeup; `unknown_fields`'s module docs name
        // this task's own capture/merge-back contract) -- the exact
        // pipeline the bug broke, run over a constraint of every one of
        // the five kinds at once: write once, validate every file
        // exactly as a real load would, load, then write again. Before
        // the fix, this second write would have carried each of these
        // constraints' own fields twice.
        use crate::model::{
            AccessMethod, CheckConstraintDetails, ColumnOrExpression, Constraint, ConstraintKind,
            Deferrability, DeleteAction, ExclusionElement, MatchType, ReferentialAction,
        };

        let primary_key = Constraint::new(
            id("con_orders_pkey"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["order_id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let unique = Constraint::new(
            id("con_orders_unique"),
            name("orders_unique"),
            ConstraintKind::Unique {
                columns: vec!["order_id".to_string()],
                include: vec![],
                nulls_not_distinct: true,
                deferrability: Deferrability::Deferrable {
                    initially_deferred: true,
                },
            },
        );
        let foreign_key = Constraint::new(
            id("con_orders_customer_fk"),
            name("orders_customer_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["customer_id".to_string()],
                referenced_table: Reference::new("sales.customers", true).unwrap(),
                referenced_columns: vec!["customer_id".to_string()],
                on_delete: DeleteAction::SetNull {
                    columns: Some(vec!["customer_id".to_string()]),
                },
                on_update: ReferentialAction::Cascade,
                match_type: MatchType::Full,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let check = Constraint::new(
            id("con_orders_total_check"),
            name("orders_total_check"),
            ConstraintKind::Check(CheckConstraintDetails::new("total >= 0", false, false).unwrap()),
        );
        let exclusion = Constraint::new(
            id("con_orders_no_overlap"),
            name("orders_no_overlap"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column("customer_id".to_string()),
                    None,
                    None,
                    None,
                    None,
                    "=",
                )],
                predicate: None,
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![],
            vec![primary_key, unique, foreign_key, check, exclusion],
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
        let layout = LayoutSnapshot::new();

        let original = ProjectWriteInput::new(&schemas, &[], &layout);
        let original_file_set = write_project(&original).unwrap();

        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);
        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();

        // No field here was ever unrecognized -- the direct proof this
        // whole-pipeline test complements the `model_file`-level one
        // with: nothing accumulated across the full write -> validate ->
        // load cycle either.
        assert!(
            loaded.unknown_fields().is_empty(),
            "a full write/validate/load cycle over five untouched constraint kinds must capture nothing"
        );

        let resaved = write_project(
            &ProjectWriteInput::new(loaded.schemas(), loaded.extensions(), loaded.layout())
                .with_unknown_fields(loaded.unknown_fields()),
        )
        .unwrap();

        assert_eq!(resaved.manifest(), original_file_set.manifest());
        assert_eq!(resaved.layout(), original_file_set.layout());
        assert_eq!(
            resaved.schemas()[0].contents(),
            original_file_set.schemas()[0].contents(),
            "a table with one constraint of every kind must resave byte-identical on the second save"
        );
    }

    #[test]
    fn an_unrecognized_field_survives_a_full_write_load_write_cycle_byte_identically_on_the_second_save()
     {
        // The end-to-end proof task 8's own brief asks for: an externally
        // hand-edited field survives being loaded and immediately saved
        // again -- and a *third* save of that same already-migrated,
        // already-round-tripped state changes nothing further.
        let schemas = vec![empty_schema("sch_hr", "hr")];
        let layout = LayoutSnapshot::new();
        let (manifest, schema_files, layout_value) = real_project_files(&schemas, &[], &layout);

        let mut manifest = manifest;
        manifest["fromAnExternalEditor"] = serde_json::json!("kept");

        let loaded = load_project(manifest, &schema_files, layout_value).unwrap();
        let first_resave = write_project(
            &ProjectWriteInput::new(loaded.schemas(), loaded.extensions(), loaded.layout())
                .with_unknown_fields(loaded.unknown_fields()),
        )
        .unwrap();
        assert!(first_resave.manifest().contains("fromAnExternalEditor"));

        let reloaded_manifest =
            validate_project_file("manifest.json", FileKind::Manifest, first_resave.manifest())
                .unwrap();
        let reloaded_schema_files: HashMap<String, serde_json::Value> = first_resave
            .schemas()
            .iter()
            .map(|schema_file| {
                let value = validate_project_file(
                    schema_file.path(),
                    FileKind::ModelFile,
                    schema_file.contents(),
                )
                .unwrap();
                (schema_file.path().to_string(), value)
            })
            .collect();
        let reloaded_layout =
            validate_project_file("layout.json", FileKind::LayoutFile, first_resave.layout())
                .unwrap();

        let reloaded =
            load_project(reloaded_manifest, &reloaded_schema_files, reloaded_layout).unwrap();
        let second_resave = write_project(
            &ProjectWriteInput::new(reloaded.schemas(), reloaded.extensions(), reloaded.layout())
                .with_unknown_fields(reloaded.unknown_fields()),
        )
        .unwrap();

        assert_eq!(second_resave.manifest(), first_resave.manifest());
    }

    // ---------------------------------------------------------------
    // Negative regressions per identity family and per reference field
    // (docs/reference/model-files.md: Identity and References between
    // entities). Every expectation below is written from that document's
    // JSON layout and namespaces, never from this module's own pointer
    // formatting or index sets, so neutralizing any one loader check
    // turns at least one of these cases red.
    // ---------------------------------------------------------------

    mod negative_regressions {
        use super::*;
        use crate::model::{
            AccessMethod, CheckConstraintDetails, ColumnOrExpression, CompositeType,
            ConstraintTriggerDetails, DataType, Definition, DomainType, EnumType, Function, Index,
            IndexColumn, Language, MaterializedView, ParallelSafety, PartitionMembership,
            PolicyCommand, Procedure, RlsPolicy, RoutineSecurity, Sequence, SourceCode, Trigger,
            TriggerEvent, TriggerLevel, TriggerTiming, View, Volatility,
        };

        /// The 17 id-bearing families of model-files.md's Identity section.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        enum Family {
            Extension,
            Schema,
            Sequence,
            EnumType,
            DomainType,
            CompositeType,
            Table,
            Column,
            Constraint,
            TableIndex,
            Trigger,
            RlsPolicy,
            View,
            MaterializedView,
            MaterializedViewIndex,
            Function,
            Procedure,
        }

        const FAMILIES: [Family; 17] = [
            Family::Extension,
            Family::Schema,
            Family::Sequence,
            Family::EnumType,
            Family::DomainType,
            Family::CompositeType,
            Family::Table,
            Family::Column,
            Family::Constraint,
            Family::TableIndex,
            Family::Trigger,
            Family::RlsPolicy,
            Family::View,
            Family::MaterializedView,
            Family::MaterializedViewIndex,
            Family::Function,
            Family::Procedure,
        ];

        impl Family {
            fn tag(self) -> &'static str {
                match self {
                    Family::Extension => "ext",
                    Family::Schema => "sch",
                    Family::Sequence => "seq",
                    Family::EnumType => "enm",
                    Family::DomainType => "dom",
                    Family::CompositeType => "cmp",
                    Family::Table => "tbl",
                    Family::Column => "col",
                    Family::Constraint => "con",
                    Family::TableIndex => "idx",
                    Family::Trigger => "trg",
                    Family::RlsPolicy => "pol",
                    Family::View => "vw",
                    Family::MaterializedView => "mv",
                    Family::MaterializedViewIndex => "mvi",
                    Family::Function => "fn",
                    Family::Procedure => "prc",
                }
            }
        }

        /// Where the entity of `family` in `slot` (0 or 1) sits in the
        /// written project: the file and the JSON Pointer of its `id`.
        fn id_location(family: Family, slot: usize) -> (&'static str, String) {
            let alpha = "schemas/alpha.json";
            match family {
                Family::Extension => ("manifest.json", format!("/extensions/{slot}/id")),
                Family::Schema => (
                    ["schemas/alpha.json", "schemas/beta.json"][slot],
                    "/id".to_string(),
                ),
                Family::Sequence => (alpha, format!("/sequences/{slot}/id")),
                Family::EnumType => (alpha, format!("/enumTypes/{slot}/id")),
                Family::DomainType => (alpha, format!("/domainTypes/{slot}/id")),
                Family::CompositeType => (alpha, format!("/compositeTypes/{slot}/id")),
                Family::Table => (alpha, format!("/tables/{slot}/id")),
                Family::Column => (alpha, format!("/tables/0/columns/{slot}/id")),
                Family::Constraint => (alpha, format!("/tables/0/constraints/{slot}/id")),
                Family::TableIndex => (alpha, format!("/tables/0/indexes/{slot}/id")),
                Family::Trigger => (alpha, format!("/tables/0/triggers/{slot}/id")),
                Family::RlsPolicy => (alpha, format!("/tables/0/rlsPolicies/{slot}/id")),
                Family::View => (alpha, format!("/views/{slot}/id")),
                Family::MaterializedView => (alpha, format!("/materializedViews/{slot}/id")),
                Family::MaterializedViewIndex => {
                    (alpha, format!("/materializedViews/0/indexes/{slot}/id"))
                }
                Family::Function => (alpha, format!("/functions/{slot}/id")),
                Family::Procedure => (alpha, format!("/procedures/{slot}/id")),
            }
        }

        fn internal(qualified_name: &str) -> Reference {
            Reference::new(qualified_name, false).unwrap()
        }

        /// One project holding two entities of every id-bearing family
        /// (slots 0 and 1, named `<tag>_a` and `<tag>_b`) and one host of
        /// every reference field. The baseline loads; a case overrides
        /// one id or one reference.
        struct ModelShape {
            ids: HashMap<(Family, usize), String>,
            install_schema: Reference,
            owned_by: Reference,
            partition_of: Reference,
            foreign_key_table: Reference,
            foreign_key_columns: Vec<String>,
            trigger_function: Reference,
            constraint_table: Reference,
            view_dependency: Reference,
            materialized_view_dependency: Reference,
        }

        impl ModelShape {
            fn baseline() -> Self {
                Self {
                    ids: HashMap::new(),
                    install_schema: internal("alpha"),
                    owned_by: internal("alpha.tbl_a.col_a"),
                    partition_of: internal("alpha.tbl_a"),
                    foreign_key_table: internal("alpha.tbl_a"),
                    foreign_key_columns: vec!["col_a".to_string()],
                    trigger_function: internal("alpha.fn_a"),
                    constraint_table: internal("alpha.tbl_a"),
                    view_dependency: internal("alpha.tbl_a"),
                    materialized_view_dependency: internal("alpha.tbl_a"),
                }
            }

            fn id_of(&self, family: Family, slot: usize) -> String {
                self.ids
                    .get(&(family, slot))
                    .cloned()
                    .unwrap_or_else(|| format!("{}_{slot}", family.tag()))
            }

            fn entity_id(&self, family: Family, slot: usize) -> EntityId {
                id(&self.id_of(family, slot))
            }

            fn object_name(family: Family, slot: usize) -> ObjectName {
                name(&format!("{}_{}", family.tag(), ["a", "b"][slot]))
            }

            fn index_columns(target: &str) -> Vec<IndexColumn> {
                vec![IndexColumn::new(
                    ColumnOrExpression::Column(target.to_string()),
                    None,
                    None,
                    None,
                    None,
                )]
            }

            fn routine_function(&self, slot: usize) -> Function {
                Function::new(
                    self.entity_id(Family::Function, slot),
                    Self::object_name(Family::Function, slot),
                    vec![],
                    DataType::new("trigger").unwrap(),
                    false,
                    Language::new("plpgsql").unwrap(),
                    Volatility::Volatile,
                    RoutineSecurity::Invoker,
                    vec![],
                    false,
                    ParallelSafety::Unsafe,
                    false,
                    100.0,
                    0.0,
                    SourceCode::new("BEGIN RETURN NEW; END;").unwrap(),
                    None,
                )
            }

            fn host_table(&self) -> Table {
                let columns = (0..2)
                    .map(|slot| {
                        Column::new(
                            self.entity_id(Family::Column, slot),
                            Self::object_name(Family::Column, slot),
                            DataType::new("integer").unwrap(),
                            None,
                            false,
                            ColumnGenerationRule::None,
                            None,
                        )
                    })
                    .collect();
                let constraints = vec![
                    Constraint::new(
                        self.entity_id(Family::Constraint, 0),
                        Self::object_name(Family::Constraint, 0),
                        ConstraintKind::ForeignKey {
                            columns: vec!["col_a".to_string()],
                            referenced_table: self.foreign_key_table.clone(),
                            referenced_columns: self.foreign_key_columns.clone(),
                            on_delete: DeleteAction::NoAction,
                            on_update: ReferentialAction::NoAction,
                            match_type: MatchType::Simple,
                            deferrability: Deferrability::NotDeferrable,
                            not_valid: false,
                        },
                    ),
                    Constraint::new(
                        self.entity_id(Family::Constraint, 1),
                        Self::object_name(Family::Constraint, 1),
                        ConstraintKind::Check(
                            CheckConstraintDetails::new("col_a > 0", false, false).unwrap(),
                        ),
                    ),
                ];
                let indexes = (0..2)
                    .map(|slot| {
                        Index::new(
                            self.entity_id(Family::TableIndex, slot),
                            Self::object_name(Family::TableIndex, slot),
                            false,
                            AccessMethod::new("btree").unwrap(),
                            Self::index_columns("col_a"),
                            vec![],
                            false,
                            None,
                        )
                    })
                    .collect();
                let trigger = |slot: usize, function: Reference, details| {
                    Trigger::new(
                        self.entity_id(Family::Trigger, slot),
                        Self::object_name(Family::Trigger, slot),
                        TriggerTiming::After,
                        vec![TriggerEvent::Insert],
                        TriggerLevel::Row,
                        function,
                        vec![],
                        None,
                        None,
                        None,
                        None,
                        true,
                        details,
                        None,
                    )
                };
                let triggers = vec![
                    trigger(
                        0,
                        self.trigger_function.clone(),
                        Some(ConstraintTriggerDetails::new(
                            Deferrability::NotDeferrable,
                            Some(self.constraint_table.clone()),
                        )),
                    ),
                    trigger(1, internal("alpha.fn_a"), None),
                ];
                let policies = (0..2)
                    .map(|slot| {
                        RlsPolicy::new(
                            self.entity_id(Family::RlsPolicy, slot),
                            Self::object_name(Family::RlsPolicy, slot),
                            true,
                            PolicyCommand::Select,
                            vec!["public".to_string()],
                            Some("true".to_string()),
                            None,
                            None,
                        )
                    })
                    .collect();
                Table::new(
                    self.entity_id(Family::Table, 0),
                    Self::object_name(Family::Table, 0),
                    None,
                    false,
                    columns,
                    constraints,
                    indexes,
                    triggers,
                    RowSecurity::new(false, false),
                    policies,
                    None,
                    None,
                )
            }

            fn partition_table(&self) -> Table {
                Table::new(
                    self.entity_id(Family::Table, 1),
                    Self::object_name(Family::Table, 1),
                    None,
                    false,
                    vec![column("col_partition", "col_a")],
                    vec![],
                    vec![],
                    vec![],
                    RowSecurity::new(false, false),
                    vec![],
                    None,
                    Some(PartitionMembership::new(
                        self.partition_of.clone(),
                        "FOR VALUES IN (1)",
                        false,
                    )),
                )
            }

            fn alpha_schema(&self) -> SchemaModel {
                let sequences = (0..2)
                    .map(|slot| {
                        Sequence::new(
                            self.entity_id(Family::Sequence, slot),
                            Self::object_name(Family::Sequence, slot),
                            DataType::new("bigint").unwrap(),
                            false,
                            1,
                            1,
                            1,
                            i64::MAX,
                            1,
                            false,
                            (slot == 0).then(|| self.owned_by.clone()),
                            None,
                        )
                    })
                    .collect();
                let enums = (0..2)
                    .map(|slot| {
                        EnumType::new(
                            self.entity_id(Family::EnumType, slot),
                            Self::object_name(Family::EnumType, slot),
                            vec!["x".to_string()],
                            None,
                        )
                    })
                    .collect();
                let domains = (0..2)
                    .map(|slot| {
                        DomainType::new(
                            self.entity_id(Family::DomainType, slot),
                            Self::object_name(Family::DomainType, slot),
                            DataType::new("integer").unwrap(),
                            None,
                            false,
                            None,
                            vec![],
                            None,
                        )
                    })
                    .collect();
                let composites = (0..2)
                    .map(|slot| {
                        CompositeType::new(
                            self.entity_id(Family::CompositeType, slot),
                            Self::object_name(Family::CompositeType, slot),
                            vec![],
                            None,
                        )
                    })
                    .collect();
                let views = (0..2)
                    .map(|slot| {
                        View::new(
                            self.entity_id(Family::View, slot),
                            Self::object_name(Family::View, slot),
                            vec![],
                            Definition::new("SELECT 1").unwrap(),
                            if slot == 0 {
                                vec![internal("alpha.tbl_a"), self.view_dependency.clone()]
                            } else {
                                vec![]
                            },
                            None,
                            false,
                            false,
                            None,
                        )
                    })
                    .collect();
                let materialized_views = (0..2)
                    .map(|slot| {
                        let indexes = if slot == 0 {
                            (0..2)
                                .map(|index_slot| {
                                    Index::new(
                                        self.entity_id(Family::MaterializedViewIndex, index_slot),
                                        Self::object_name(
                                            Family::MaterializedViewIndex,
                                            index_slot,
                                        ),
                                        false,
                                        AccessMethod::new("btree").unwrap(),
                                        Self::index_columns("n"),
                                        vec![],
                                        false,
                                        None,
                                    )
                                })
                                .collect()
                        } else {
                            vec![]
                        };
                        MaterializedView::new(
                            self.entity_id(Family::MaterializedView, slot),
                            Self::object_name(Family::MaterializedView, slot),
                            vec![],
                            Definition::new("SELECT 1").unwrap(),
                            if slot == 0 {
                                vec![
                                    internal("alpha.tbl_a"),
                                    self.materialized_view_dependency.clone(),
                                ]
                            } else {
                                vec![]
                            },
                            true,
                            indexes,
                            None,
                        )
                    })
                    .collect();
                let procedures = (0..2)
                    .map(|slot| {
                        Procedure::new(
                            self.entity_id(Family::Procedure, slot),
                            Self::object_name(Family::Procedure, slot),
                            vec![],
                            Language::new("plpgsql").unwrap(),
                            RoutineSecurity::Invoker,
                            vec![],
                            SourceCode::new("BEGIN END;").unwrap(),
                            None,
                        )
                    })
                    .collect();
                SchemaModel::new(
                    self.entity_id(Family::Schema, 0),
                    name("alpha"),
                    None,
                    sequences,
                    enums,
                    domains,
                    composites,
                    vec![self.host_table(), self.partition_table()],
                    views,
                    materialized_views,
                    vec![self.routine_function(0), self.routine_function(1)],
                    procedures,
                )
            }

            fn beta_schema(&self) -> SchemaModel {
                schema_with_tables(
                    &self.id_of(Family::Schema, 1),
                    "beta",
                    vec![table(
                        "tbl_beta",
                        "tbl_a",
                        vec![column("col_beta", "col_a")],
                        vec![],
                    )],
                )
            }

            fn build(&self) -> (Vec<SchemaModel>, Vec<Extension>) {
                let extensions = (0..2)
                    .map(|slot| {
                        Extension::new(
                            self.entity_id(Family::Extension, slot),
                            Self::object_name(Family::Extension, slot),
                            ExtensionVersion::new("1.0").unwrap(),
                            true,
                            if slot == 0 {
                                self.install_schema.clone()
                            } else {
                                internal("alpha")
                            },
                            None,
                        )
                    })
                    .collect();
                (vec![self.alpha_schema(), self.beta_schema()], extensions)
            }

            fn load(&self) -> Result<LoadedProject, ProjectSemanticError> {
                let (schemas, extensions) = self.build();
                let (manifest, schema_files, layout) =
                    real_project_files(&schemas, &extensions, &LayoutSnapshot::new());
                load_project(manifest, &schema_files, layout)
            }
        }

        #[test]
        fn the_baseline_project_holds_every_family_and_loads() {
            let loaded = ModelShape::baseline().load().unwrap();
            assert_eq!(loaded.schemas().len(), 2);
            assert_eq!(loaded.extensions().len(), 2);
            let alpha = &loaded.schemas()[0];
            assert_eq!(alpha.sequences().len(), 2);
            assert_eq!(alpha.tables().len(), 2);
            assert_eq!(alpha.tables()[0].columns().len(), 2);
            assert_eq!(alpha.tables()[0].constraints().len(), 2);
            assert_eq!(alpha.tables()[0].indexes().len(), 2);
            assert_eq!(alpha.tables()[0].triggers().len(), 2);
            assert_eq!(alpha.tables()[0].rls_policies().len(), 2);
            assert_eq!(alpha.materialized_views()[0].indexes().len(), 2);
            assert_eq!(alpha.procedures().len(), 2);
            assert_eq!(FAMILIES.len(), 17);
        }

        fn assert_duplicate_entity_id(
            result: Result<LoadedProject, ProjectSemanticError>,
            duplicate: (&str, String),
            first: (&str, String),
            duplicated_id: &str,
            case: &str,
        ) {
            match result {
                Err(ProjectSemanticError::DuplicateEntityId {
                    file_path,
                    json_path,
                    id,
                    first_file_path,
                    first_json_path,
                }) => {
                    assert_eq!(
                        (file_path.as_str(), json_path, id.as_str()),
                        (duplicate.0, duplicate.1, duplicated_id),
                        "{case}: duplicate"
                    );
                    assert_eq!(
                        (first_file_path.as_str(), first_json_path),
                        (first.0, first.1),
                        "{case}: first occurrence"
                    );
                }
                other => panic!("{case}: expected DuplicateEntityId, got {other:?}"),
            }
        }

        #[test]
        fn a_duplicate_id_inside_one_family_is_refused_at_its_second_occurrence() {
            for family in FAMILIES {
                let mut shape = ModelShape::baseline();
                let first_id = shape.id_of(family, 0);
                shape.ids.insert((family, 1), first_id.clone());
                let case = format!("{family:?} slot 1 reuses slot 0");

                let result = shape.load();
                match family {
                    // The manifest's own uniqueness invariants fire before
                    // entity-id validation for these two.
                    Family::Schema => assert_eq!(
                        result.err(),
                        Some(ProjectSemanticError::DuplicateSchemaId { id: first_id }),
                        "{case}"
                    ),
                    Family::Extension => assert_eq!(
                        result.err(),
                        Some(ProjectSemanticError::DuplicateExtensionId { id: first_id }),
                        "{case}"
                    ),
                    _ => {
                        let (file, json) = id_location(family, 1);
                        let (first_file, first_json) = id_location(family, 0);
                        assert_duplicate_entity_id(
                            result,
                            (file, json),
                            (first_file, first_json),
                            &first_id,
                            &case,
                        );
                    }
                }
            }
        }

        #[test]
        fn an_id_reused_by_a_different_family_is_refused_at_the_later_entity() {
            for family in FAMILIES {
                let mut shape = ModelShape::baseline();
                // Extensions are recorded first, so every other family
                // collides with the extension; the extension family itself
                // collides with the first schema.
                let (anchor_family, anchor_slot, reuser_slot) = if family == Family::Extension {
                    (Family::Schema, 0, 1)
                } else {
                    (Family::Extension, 0, 1)
                };
                let shared_id = shape.id_of(anchor_family, anchor_slot);
                shape.ids.insert((family, reuser_slot), shared_id.clone());
                let case = format!("{family:?} slot 1 reuses the id of {anchor_family:?}");

                let (duplicate, first) = if family == Family::Extension {
                    (
                        id_location(Family::Schema, 0),
                        id_location(Family::Extension, 1),
                    )
                } else {
                    (id_location(family, 1), id_location(Family::Extension, 0))
                };
                assert_duplicate_entity_id(shape.load(), duplicate, first, &shared_id, &case);
            }
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Field {
            InstallSchema,
            OwnedBy,
            PartitionOf,
            ForeignKeyTable,
            TriggerFunction,
            ConstraintTable,
            ViewDependency,
            MaterializedViewDependency,
        }

        const FIELDS: [Field; 8] = [
            Field::InstallSchema,
            Field::OwnedBy,
            Field::PartitionOf,
            Field::ForeignKeyTable,
            Field::TriggerFunction,
            Field::ConstraintTable,
            Field::ViewDependency,
            Field::MaterializedViewDependency,
        ];

        /// What a named target is in the baseline project.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Target {
            Schema,
            Table,
            View,
            MaterializedView,
            Sequence,
            Function,
            Procedure,
            Enum,
            Domain,
            Composite,
            Column,
            Absent,
        }

        const NAMED_TARGETS: [(&str, Target); 19] = [
            ("alpha", Target::Schema),
            ("beta", Target::Schema),
            ("alpha.tbl_a", Target::Table),
            ("beta.tbl_a", Target::Table),
            ("alpha.vw_a", Target::View),
            ("alpha.mv_a", Target::MaterializedView),
            ("alpha.seq_a", Target::Sequence),
            ("alpha.fn_a", Target::Function),
            ("alpha.prc_a", Target::Procedure),
            ("alpha.enm_a", Target::Enum),
            ("alpha.dom_a", Target::Domain),
            ("alpha.cmp_a", Target::Composite),
            ("alpha.tbl_a.col_a", Target::Column),
            ("beta.tbl_a.col_a", Target::Column),
            ("alpha.tbl_a.nope", Target::Absent),
            ("alpha.nope", Target::Absent),
            ("beta.nope", Target::Absent),
            ("gamma", Target::Absent),
            ("gamma.tbl_a", Target::Absent),
        ];

        /// Independent oracle: the namespace model-files.md assigns each
        /// reference field, stated per target kind.
        fn field_namespace_holds(field: Field, target: Target) -> bool {
            match field {
                Field::InstallSchema => target == Target::Schema,
                Field::OwnedBy => target == Target::Column,
                Field::PartitionOf | Field::ForeignKeyTable => target == Target::Table,
                Field::TriggerFunction => target == Target::Function,
                Field::ConstraintTable
                | Field::ViewDependency
                | Field::MaterializedViewDependency => matches!(
                    target,
                    Target::Table | Target::View | Target::MaterializedView | Target::Sequence
                ),
            }
        }

        /// The reported file, JSON Pointer and target kind of each field.
        fn field_location(field: Field) -> (&'static str, &'static str, &'static str) {
            let alpha = "schemas/alpha.json";
            match field {
                Field::InstallSchema => ("manifest.json", "/extensions/0/installSchema", "schema"),
                Field::OwnedBy => (alpha, "/sequences/0/ownedBy", "column"),
                Field::PartitionOf => (alpha, "/tables/1/partitionOf", "table"),
                Field::ForeignKeyTable => {
                    (alpha, "/tables/0/constraints/0/referencedTable", "table")
                }
                Field::TriggerFunction => (alpha, "/tables/0/triggers/0/function", "function"),
                Field::ConstraintTable => {
                    (alpha, "/tables/0/triggers/0/constraintTable", "relation")
                }
                Field::ViewDependency => (alpha, "/views/0/dependencies/1", "relation"),
                Field::MaterializedViewDependency => {
                    (alpha, "/materializedViews/0/dependencies/1", "relation")
                }
            }
        }

        fn shape_with(field: Field, reference: Reference) -> ModelShape {
            let mut shape = ModelShape::baseline();
            match field {
                Field::InstallSchema => shape.install_schema = reference,
                Field::OwnedBy => shape.owned_by = reference,
                Field::PartitionOf => shape.partition_of = reference,
                Field::ForeignKeyTable => shape.foreign_key_table = reference,
                Field::TriggerFunction => shape.trigger_function = reference,
                Field::ConstraintTable => shape.constraint_table = reference,
                Field::ViewDependency => shape.view_dependency = reference,
                Field::MaterializedViewDependency => shape.materialized_view_dependency = reference,
            }
            shape
        }

        #[test]
        fn every_reference_field_agrees_with_the_namespace_oracle_over_every_target() {
            let mut cases = 0;
            for field in FIELDS {
                let (file, json, kind) = field_location(field);
                for (qualified, target) in NAMED_TARGETS {
                    for external in [false, true] {
                        let present = field_namespace_holds(field, target);
                        let accepted = if external {
                            external_reference_accepted(present)
                        } else {
                            present
                        };
                        let case =
                            format!("{field:?} -> {qualified} ({target:?}), external {external}");
                        let result =
                            shape_with(field, Reference::new(qualified, external).unwrap()).load();
                        cases += 1;
                        if accepted {
                            assert!(result.is_ok(), "{case}: {:?}", result.err());
                        } else if external {
                            assert_eq!(
                                result.err(),
                                Some(ProjectSemanticError::ExternalReferenceTargetsProject {
                                    file_path: file.to_string(),
                                    json_path: json.to_string(),
                                    qualified_name: qualified.to_string(),
                                    target_kind: kind,
                                }),
                                "{case}"
                            );
                        } else if field == Field::ForeignKeyTable {
                            assert_eq!(
                                result.err(),
                                Some(ProjectSemanticError::MissingForeignKeyTargetTable {
                                    file_path: file.to_string(),
                                    json_path: json.to_string(),
                                    qualified_name: qualified.to_string(),
                                }),
                                "{case}"
                            );
                        } else {
                            assert_eq!(
                                result.err(),
                                Some(ProjectSemanticError::MissingInternalReference {
                                    file_path: file.to_string(),
                                    json_path: json.to_string(),
                                    qualified_name: qualified.to_string(),
                                    target_kind: kind,
                                }),
                                "{case}"
                            );
                        }
                    }
                }
            }
            assert_eq!(cases, FIELDS.len() * NAMED_TARGETS.len() * 2);
            assert_eq!(cases, 304);
        }

        #[test]
        fn the_oracle_decides_the_named_namespace_examples_as_the_loader_contract_states() {
            // (field, name, external, loads)
            let examples = [
                // A procedure never satisfies a trigger function.
                (Field::TriggerFunction, "alpha.prc_a", false, false),
                (Field::TriggerFunction, "alpha.fn_a", false, true),
                // A view is not a partition parent nor a foreign-key target.
                (Field::PartitionOf, "alpha.vw_a", false, false),
                (Field::ForeignKeyTable, "alpha.vw_a", false, false),
                // A table name is not a schema.
                (Field::InstallSchema, "alpha.tbl_a", false, false),
                // A sequence and a view are relations a view may depend on.
                (Field::ViewDependency, "alpha.seq_a", false, true),
                (
                    Field::MaterializedViewDependency,
                    "alpha.seq_a",
                    false,
                    true,
                ),
                // A view, a matview and a sequence are constraint-trigger relations.
                (Field::ConstraintTable, "alpha.vw_a", false, true),
                (Field::ConstraintTable, "alpha.mv_a", false, true),
                (Field::ConstraintTable, "alpha.seq_a", false, true),
                // A table is not a column key, and a column key is not a table.
                (Field::OwnedBy, "alpha.tbl_a", false, false),
                (Field::OwnedBy, "alpha.tbl_a.col_a", false, true),
            ];
            for (field, qualified, external, loads) in examples {
                let result = shape_with(field, Reference::new(qualified, external).unwrap()).load();
                assert_eq!(
                    result.is_ok(),
                    loads,
                    "{field:?} -> {qualified}, external {external}: {:?}",
                    result.err()
                );
            }
        }

        #[test]
        fn foreign_key_columns_resolve_against_the_target_table_at_their_own_index() {
            // (target table, referenced columns, first missing index)
            type Case = (
                &'static str,
                &'static [&'static str],
                Option<(usize, &'static str)>,
            );
            let cases: [Case; 9] = [
                ("alpha.tbl_a", &["col_a"], None),
                ("alpha.tbl_a", &["col_b"], None),
                ("alpha.tbl_a", &["col_a", "col_b"], None),
                ("alpha.tbl_a", &["nope"], Some((0, "nope"))),
                ("alpha.tbl_a", &["col_a", "nope"], Some((1, "nope"))),
                (
                    "alpha.tbl_a",
                    &["col_a", "col_b", "nope"],
                    Some((2, "nope")),
                ),
                ("alpha.tbl_a", &["nope_0", "nope_1"], Some((0, "nope_0"))),
                // `col_b` exists on alpha.tbl_a only.
                ("beta.tbl_a", &["col_b"], Some((0, "col_b"))),
                ("beta.tbl_a", &["col_a", "col_b"], Some((1, "col_b"))),
            ];
            for (target, columns, missing) in cases {
                let mut shape = ModelShape::baseline();
                shape.foreign_key_table = internal(target);
                shape.foreign_key_columns = columns.iter().map(|c| c.to_string()).collect();
                let result = shape.load();
                let case = format!("{target} {columns:?}");
                match missing {
                    None => assert!(result.is_ok(), "{case}: {:?}", result.err()),
                    Some((index, column)) => assert_eq!(
                        result.err(),
                        Some(ProjectSemanticError::MissingForeignKeyTargetColumn {
                            file_path: "schemas/alpha.json".to_string(),
                            json_path: format!("/tables/0/constraints/0/referencedColumns/{index}"),
                            qualified_name: target.to_string(),
                            column: column.to_string(),
                        }),
                        "{case}"
                    ),
                }
            }
        }

        #[test]
        fn an_external_foreign_key_is_decided_on_its_table_alone() {
            // The referenced columns of an external target are not
            // resolvable, so they are never checked: a column no table
            // holds changes neither verdict.
            for (qualified, present) in [("gamma.tbl_a", false), ("alpha.tbl_a", true)] {
                let mut shape = ModelShape::baseline();
                shape.foreign_key_table = Reference::new(qualified, true).unwrap();
                shape.foreign_key_columns = vec!["nope".to_string()];
                let result = shape.load();
                if external_reference_accepted(present) {
                    assert!(result.is_ok(), "{qualified}: {:?}", result.err());
                } else {
                    assert_eq!(
                        result.err(),
                        Some(ProjectSemanticError::ExternalReferenceTargetsProject {
                            file_path: "schemas/alpha.json".to_string(),
                            json_path: "/tables/0/constraints/0/referencedTable".to_string(),
                            qualified_name: qualified.to_string(),
                            target_kind: "table",
                        }),
                        "{qualified}"
                    );
                }
            }
        }
    }
}
