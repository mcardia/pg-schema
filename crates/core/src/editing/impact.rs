//! Impact analyzer (`specs/model-editing/tasks.md` task 13): the analyze
//! half of C4 `ImpactAnalyzer`. Given a model and an [`EntityRef`]
//! target, walks the existing [`CrossReferenceGraph`] and returns an
//! [`ImpactReport`]. Does not mutate the model. [`cascade`] is the
//! mutating sibling (task 14).
//!
//! ## Built from [`CrossReferenceGraph`], not a second graph
//!
//! Reverse engineering already records every FK, view dependency,
//! trigger-function, constraint-trigger table, partition-parent, and
//! sequence-owned-by edge (`crates/core/src/reverse_engineering/orchestrator.rs`).
//! This module rebuilds that same graph from the in-memory
//! [`SchemaModel`] list — same `register_entity` / `record` /
//! [`CrossReferenceKind`] vocabulary, qualified-name keys, catalog
//! namespaces — and queries `references_to` / `references_from`. It
//! does not invent a parallel graph type.
//!
//! ## Dependents versus external
//!
//! `dependents` are model-internal objects that reference the target
//! (C4 `DependencyKind`: foreign keys, local constraints, local indexes,
//! views, triggers, partitions, sequence defaults). `external` holds
//! informational out-of-model targets the deleted entity (or, for a
//! schema, its content) points at — spec Deletion exception: listed, not
//! blockers.
//!
//! ## Column dependents are a direct model walk, not a graph query
//!
//! A deleted column's local constraints/indexes/triggers/RLS
//! policies/sibling-column expressions and incoming FK columns (task
//! 14's column-cascade requirement; specs/model-editing/spec.md:75 names
//! triggers explicitly among a delete's model-internal dependents; the
//! sibling-column family is operator ruling D2, mirroring PostgreSQL's
//! own `DROP COLUMN ... CASCADE`) are found by [`columns::collect`]
//! walking `schemas` directly — [`CrossReferenceGraph`] only indexes
//! whole-relation and whole-routine edges (module docs above), never a
//! single column of a constraint's, index's, trigger's, policy's, or
//! sibling column's own column list or expression, so there is no graph
//! edge to query for this case. A trigger matches via its own
//! `UPDATE OF` column list or its `WHEN` expression; an RLS policy
//! matches via its `USING` or `WITH CHECK` expression; a sibling column
//! matches via its own default or generated expression — all three
//! expression checks reuse [`super::rename::references_column`]'s
//! existing conservative, fail-open-on-unparseable-text behavior (same
//! as a CHECK constraint or an index predicate above), so a policy whose
//! `USING` clause, or a sibling's default/generated expression, does not
//! parse is treated as a dependent rather than silently skipped — for
//! the sibling-column family this fail-open is destructive rather than
//! merely disclosive: the sibling is removed, not just reported.
//!
//! ## An unowned sequence's default is also a direct model walk
//!
//! [`record_sequence_edges`] only records a `SequenceOwnedBy` graph edge
//! when the sequence carries `OWNED BY`, so an unowned sequence has no
//! edge for a column's `nextval`/`currval`/`setval`/cast-to-`regclass`
//! default to be found through. [`sequence_defaults::collect`] walks
//! `schemas` directly instead — same rationale as [`columns::collect`]
//! above, applied to a sequence target rather than a column one — and
//! runs for every sequence delete, owned or not; `push_unique` dedupes
//! against whatever the `SequenceOwnedBy` edge already found.
//!
//! ## Schema delete
//!
//! Spec Schema management exception: the impact list is the schema's
//! whole content. Top-level occupants are listed as dependents;
//! `EntityRef.kind` identifies each occupant. `via` is the C4 relation
//! when the occupant is one (view, partition, sequence). Other
//! occupants are not graph edges — callers key off `entity.kind()`.
//! Cross-schema incoming edges are appended so a later cascade cannot
//! leave dangling references.
//!
//! ## Removing a sequence detaches, rather than dangles, its default
//!
//! Spec Deletion with impact analysis lists "defaults using sequences"
//! among model-internal dependents; cascading must leave none dangling.
//! [`cascade`]'s `SequenceDefault` column leftover keeps the column, and
//! [`should_detach_default`] additionally clears
//! (`ColumnGenerationRule::None`) that column's default exactly when it
//! is confirmed — via [`super::rename::references_sequence_default`],
//! the same regclass-context tokenizer `rename` uses to refuse an unsafe
//! rename — to actually name the sequence being removed. `OWNED BY`
//! alone never clears a default naming something else, or none at all.
//!
//! ## `analyze` discloses exactly what `cascade` destroys
//!
//! A single graph query only ever sees one hop: the dependents that
//! point directly at `target`, never the dependents of those
//! dependents. A dependent can itself be depended upon (a view built on
//! a view; a schema whose content is itself referenced elsewhere), so a
//! one-hop [`ImpactReport`] would tell a confirmation dialog only part
//! of what deleting `target` actually removes. [`analyze`] and
//! [`cascade`] both delegate to [`transitive_impact`], the one walk that
//! starts at `target` and keeps following every newly discovered
//! dependent until the set is closed — so what a caller discloses
//! before the user confirms and what a caller destroys after they do
//! are, by construction, the same computation, not two computations a
//! future change could pull apart.
//!
//! A [`DependencyKind::SequenceDefault`] dependent is never expanded
//! further: it is either a sequence about to be removed (which can have
//! its own further dependents) or a column being detached, never
//! removed, from a sequence default (module doc above; nothing depends
//! on a column keeping its default, so there is nothing to walk from
//! it). [`transitive_impact`] also drops a detach leftover from the
//! report entirely when the column — or its whole table — is already
//! among the entities being removed outright: a column whose table is
//! going away is not "kept with its default cleared", and reporting it
//! as one would claim the opposite, the same falsehood
//! `edit-delete-impact-dependents-heading`'s wording already guards
//! against for a genuine leftover (F07).

use super::rename::references_sequence_default;
use super::{EntityKind, EntityRef};
use crate::model::{
    Column, ColumnGenerationRule, CompositeType, Constraint, ConstraintKind, CrossReferenceGraph,
    CrossReferenceKind, DomainType, EntityNamespace, EnumType, Function, Index, MaterializedView,
    ObjectName, Partitioning, Procedure, ResolvedReference, RlsPolicy, SchemaModel, Sequence,
    Table, Trigger, View,
};

mod columns;
mod sequence_defaults;

/// How a [`Dependent`] relates to the deletion target (C4 `DependencyKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyKind {
    ForeignKey,
    Constraint,
    Index,
    View,
    Trigger,
    Partition,
    SequenceDefault,
    RlsPolicy,
    /// A sibling column in the same table whose default or generated
    /// expression names the column being deleted — operator ruling D2,
    /// mirroring PostgreSQL's own `DROP COLUMN ... CASCADE`.
    ColumnExpression,
}

/// One object on an [`ImpactReport`] (C4 `Dependent`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependent {
    entity: EntityRef,
    via: DependencyKind,
}

impl Dependent {
    fn new(entity: EntityRef, via: DependencyKind) -> Self {
        Self { entity, via }
    }

    pub fn entity(&self) -> &EntityRef {
        &self.entity
    }

    pub fn via(&self) -> DependencyKind {
        self.via
    }
}

/// Dependents of a deletion target, plus informational external refs
/// (C4 `ImpactReport`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImpactReport {
    dependents: Vec<Dependent>,
    external: Vec<Dependent>,
}

impl ImpactReport {
    pub fn dependents(&self) -> &[Dependent] {
        &self.dependents
    }

    pub fn external(&self) -> &[Dependent] {
        &self.external
    }
}

/// C4 `ImpactAnalyzer.analyze`: the full transitive impact of deleting
/// `target`, without mutating `schemas` (module docs above:
/// [`analyze`] discloses exactly what [`cascade`] destroys).
pub fn analyze(schemas: &[SchemaModel], target: &EntityRef) -> ImpactReport {
    transitive_impact(schemas, target).into_report()
}

/// C4 `ImpactAnalyzer.cascade`: remove `target` and its full transitive
/// impact — the same walk [`analyze`] reports (module docs above).
///
/// Takes `&mut Vec<SchemaModel>` rather than `&mut [SchemaModel]` because
/// schema delete must drop a schema from the list (spec Schema
/// management: zero schemas is a valid empty workspace). There is no
/// wrapping `Model` type.
///
/// A missing target is a no-op so the list is never half-mutated.
/// [`ImpactReport::external`] entries are informational — deletion
/// proceeds. A sequence → owned column listing is a detach: the column
/// stays, and [`detach_targets`]/[`should_detach_default`] clear its
/// default expression exactly when it genuinely names the sequence
/// being removed (`ColumnGenerationRule::None`), leaving an unrelated or
/// absent default untouched. Extensions are not on [`SchemaModel`]; an
/// extension target is a no-op (apply still returns
/// `ExtensionDeleteNotApplied`). A function or procedure `EntityRef`
/// that matches more than one overload is also a no-op — catalog
/// routine identity is name-only, so Delete must not resolve by name
/// when overloads exist.
///
/// Returns the identities actually removed plus SequenceDefault column
/// leftovers (the column stays, its default cleared or not per above;
/// FR-003 still refreshes it either way). Empty when the target is
/// missing, an extension, or an ambiguous overload.
pub fn cascade(schemas: &mut Vec<SchemaModel>, target: &EntityRef) -> Vec<EntityRef> {
    if !target_exists(schemas, target) {
        return Vec::new();
    }
    let walk = transitive_impact(schemas, target);
    let detach = detach_targets(schemas, &walk.removed, &walk.leftover_columns);
    *schemas = apply_removals(schemas, &walk.removed, &detach);
    let mut changed = walk.removed;
    for leftover in walk.leftover_columns {
        if !changed.iter().any(|existing| existing == &leftover) {
            changed.push(leftover);
        }
    }
    changed
}

/// [`analyze`]'s and [`cascade`]'s shared computation (module docs
/// above): `target` plus every dependent [`one_hop`] finds, walked
/// outward from each newly discovered dependent until the set is
/// closed — a later re-walk of what remains can never still see a
/// removed identity.
struct Walk {
    /// `target` plus every dependent that will actually be removed, in
    /// discovery order. Always non-empty — `target` is always first,
    /// whether or not it turns out to exist ([`cascade`] checks
    /// existence itself before calling this).
    removed: Vec<EntityRef>,
    /// Genuine [`DependencyKind::SequenceDefault`] leftovers: columns
    /// that survive with their default cleared. Never one already
    /// covered by `removed` (module docs above).
    leftover_columns: Vec<EntityRef>,
    /// Every dependent worth disclosing: `removed`'s own dependents
    /// (never `target` itself, since [`one_hop`] never reports a target
    /// as its own dependent) plus the genuine leftovers, each kept as a
    /// [`Dependent`] so its [`DependencyKind`] survives for the UI.
    dependents: Vec<Dependent>,
    /// Informational external references, unioned across every entity
    /// in `removed`.
    external: Vec<Dependent>,
}

impl Walk {
    fn into_report(self) -> ImpactReport {
        ImpactReport {
            dependents: self.dependents,
            external: self.external,
        }
    }
}

fn transitive_impact(schemas: &[SchemaModel], target: &EntityRef) -> Walk {
    let graph = cross_reference_graph(schemas);
    let mut removed = vec![target.clone()];
    let mut dependents = Vec::new();
    let mut leftover_dependents: Vec<Dependent> = Vec::new();
    let mut external = Vec::new();
    let mut frontier = vec![target.clone()];
    while let Some(current) = frontier.pop() {
        let hop = one_hop(schemas, &graph, &current);
        for notice in hop.external() {
            push_unique(&mut external, notice.clone());
        }
        for dependent in hop.dependents() {
            if is_sequence_column_detach(dependent) {
                push_unique(&mut leftover_dependents, dependent.clone());
                continue;
            }
            let entity = dependent.entity();
            if removed.iter().any(|existing| existing == entity) {
                continue;
            }
            removed.push(entity.clone());
            push_unique(&mut dependents, dependent.clone());
            frontier.push(entity.clone());
        }
    }
    let mut leftover_columns = Vec::new();
    for leftover in leftover_dependents {
        let column = leftover.entity().clone();
        if is_leftover_subsumed(&removed, &column) {
            continue;
        }
        if !leftover_columns.iter().any(|existing| existing == &column) {
            leftover_columns.push(column);
        }
        push_unique(&mut dependents, leftover);
    }
    Walk {
        removed,
        leftover_columns,
        dependents,
        external,
    }
}

/// `true` when `column` — or the whole table that owns it — is already
/// in `removed`: the column is being destroyed outright, so listing it
/// as a `SequenceDefault` leftover ("kept, default cleared") would be
/// false (module docs above).
fn is_leftover_subsumed(removed: &[EntityRef], column: &EntityRef) -> bool {
    if removed.iter().any(|entity| entity == column) {
        return true;
    }
    let Some(parent) = column.parent_table() else {
        return false;
    };
    removed.iter().any(|entity| {
        matches!(entity.kind(), EntityKind::Table | EntityKind::Partition)
            && entity.schema() == column.schema()
            && entity.name() == parent
    })
}

/// One hop: walks the cross-reference graph for `target` alone, never
/// its dependents' own dependents — [`transitive_impact`] is what makes
/// the walk transitive by calling this repeatedly. Takes the already-built
/// `graph` rather than rebuilding it: `schemas` never changes across a
/// walk, so [`transitive_impact`] builds [`cross_reference_graph`] once
/// and every hop — including [`analyze_schema`] for a schema target (spec
/// Schema management: the impact list is the schema's whole content) —
/// reuses it. Otherwise walks [`target_lookup_keys`] against the graph,
/// plus [`columns::collect`]'s direct model walk when `target` is a
/// column (module docs above: column dependents are not graph edges).
fn one_hop(
    schemas: &[SchemaModel],
    graph: &CrossReferenceGraph,
    target: &EntityRef,
) -> ImpactReport {
    if target.kind() == EntityKind::Schema {
        return analyze_schema(schemas, graph, target.name());
    }

    let mut dependents = Vec::new();
    let mut external = Vec::new();
    for key in target_lookup_keys(schemas, target) {
        collect_incoming(schemas, graph, &key, &mut dependents);
        collect_outgoing(
            graph,
            &key,
            target.kind() == EntityKind::Sequence,
            &mut dependents,
            &mut external,
        );
    }
    if target.kind() == EntityKind::Column {
        columns::collect(schemas, target, &mut dependents);
    }
    if target.kind() == EntityKind::Sequence {
        sequence_defaults::collect(schemas, target, &mut dependents);
    }
    ImpactReport {
        dependents,
        external,
    }
}

fn is_sequence_column_detach(dependent: &Dependent) -> bool {
    dependent.via() == DependencyKind::SequenceDefault
        && dependent.entity().kind() == EntityKind::Column
}

fn target_exists(schemas: &[SchemaModel], target: &EntityRef) -> bool {
    match target.kind() {
        EntityKind::Extension => false,
        EntityKind::Schema => schema_named(schemas, target.name()).is_some(),
        EntityKind::Table | EntityKind::Partition => {
            find_table_in_model(schemas, target.schema(), target.name()).is_some()
        }
        EntityKind::View => schema_named(schemas, target.schema()).is_some_and(|schema| {
            schema
                .views()
                .iter()
                .any(|view| view.name() == target.name())
        }),
        EntityKind::MaterializedView => {
            schema_named(schemas, target.schema()).is_some_and(|schema| {
                schema
                    .materialized_views()
                    .iter()
                    .any(|view| view.name() == target.name())
            })
        }
        EntityKind::Function => uniquely_named_occupant(schemas, target, |schema| {
            schema
                .functions()
                .iter()
                .filter(|function| function.name() == target.name())
                .count()
        }),
        EntityKind::Procedure => uniquely_named_occupant(schemas, target, |schema| {
            schema
                .procedures()
                .iter()
                .filter(|procedure| procedure.name() == target.name())
                .count()
        }),
        EntityKind::Sequence => schema_named(schemas, target.schema()).is_some_and(|schema| {
            schema
                .sequences()
                .iter()
                .any(|sequence| sequence.name() == target.name())
        }),
        EntityKind::Enum => schema_named(schemas, target.schema()).is_some_and(|schema| {
            schema
                .enum_types()
                .iter()
                .any(|enum_type| enum_type.name() == target.name())
        }),
        EntityKind::Domain => schema_named(schemas, target.schema()).is_some_and(|schema| {
            schema
                .domain_types()
                .iter()
                .any(|domain| domain.name() == target.name())
        }),
        EntityKind::Composite => schema_named(schemas, target.schema()).is_some_and(|schema| {
            schema
                .composite_types()
                .iter()
                .any(|composite| composite.name() == target.name())
        }),
        EntityKind::Column => table_scoped_parent(schemas, target).is_some_and(|table| {
            table
                .columns()
                .iter()
                .any(|column| column.name() == target.name())
        }),
        EntityKind::Constraint => table_scoped_parent(schemas, target).is_some_and(|table| {
            table
                .constraints()
                .iter()
                .any(|constraint| constraint.name() == target.name())
        }),
        EntityKind::Trigger => table_scoped_parent(schemas, target).is_some_and(|table| {
            table
                .triggers()
                .iter()
                .any(|trigger| trigger.name() == target.name())
        }),
        EntityKind::RlsPolicy => table_scoped_parent(schemas, target).is_some_and(|table| {
            table
                .rls_policies()
                .iter()
                .any(|policy| policy.name() == target.name())
        }),
        EntityKind::Index => index_exists(schemas, target),
    }
}

/// Catalog forbids resolving a routine Delete by name when more than
/// one occupant shares that name. Count must be exactly one.
fn uniquely_named_occupant(
    schemas: &[SchemaModel],
    target: &EntityRef,
    count: impl Fn(&SchemaModel) -> usize,
) -> bool {
    schema_named(schemas, target.schema()).is_some_and(|schema| count(schema) == 1)
}

fn table_scoped_parent<'a>(schemas: &'a [SchemaModel], target: &EntityRef) -> Option<&'a Table> {
    let parent = target.parent_table()?;
    find_table_in_model(schemas, target.schema(), parent)
}

fn index_exists(schemas: &[SchemaModel], target: &EntityRef) -> bool {
    let Some(parent) = target.parent_table() else {
        return false;
    };
    if let Some(table) = find_table_in_model(schemas, target.schema(), parent) {
        return table
            .indexes()
            .iter()
            .any(|index| index.name() == target.name());
    }
    schema_named(schemas, target.schema()).is_some_and(|schema| {
        schema.materialized_views().iter().any(|view| {
            view.name() == parent
                && view
                    .indexes()
                    .iter()
                    .any(|index| index.name() == target.name())
        })
    })
}

fn apply_removals(
    schemas: &[SchemaModel],
    drop: &[EntityRef],
    detach: &[EntityRef],
) -> Vec<SchemaModel> {
    schemas
        .iter()
        .filter(|schema| !named_dropped(drop, schema.name(), schema.name(), EntityKind::Schema))
        .map(|schema| reconstruct_schema_without(schema, drop, detach))
        .collect()
}

fn named_dropped(
    drop: &[EntityRef],
    schema: &ObjectName,
    name: &ObjectName,
    kind: EntityKind,
) -> bool {
    drop.iter()
        .any(|entity| entity.kind() == kind && entity.schema() == schema && entity.name() == name)
}

fn nested_dropped(
    drop: &[EntityRef],
    schema: &ObjectName,
    parent: &ObjectName,
    name: &ObjectName,
    kind: EntityKind,
) -> bool {
    drop.iter().any(|entity| {
        entity.kind() == kind
            && entity.schema() == schema
            && entity.name() == name
            && entity.parent_table() == Some(parent)
    })
}

fn table_dropped(drop: &[EntityRef], schema: &ObjectName, table: &Table) -> bool {
    named_dropped(drop, schema, table.name(), EntityKind::Table)
        || named_dropped(drop, schema, table.name(), EntityKind::Partition)
}

fn reconstruct_schema_without(
    schema: &SchemaModel,
    drop: &[EntityRef],
    detach: &[EntityRef],
) -> SchemaModel {
    let schema_name = schema.name();
    SchemaModel::new(
        schema.id().clone(),
        schema.name().clone(),
        schema.comment().map(str::to_string),
        filter_named(
            schema.sequences(),
            drop,
            schema_name,
            EntityKind::Sequence,
            Sequence::name,
        ),
        filter_named(
            schema.enum_types(),
            drop,
            schema_name,
            EntityKind::Enum,
            EnumType::name,
        ),
        filter_named(
            schema.domain_types(),
            drop,
            schema_name,
            EntityKind::Domain,
            DomainType::name,
        ),
        filter_named(
            schema.composite_types(),
            drop,
            schema_name,
            EntityKind::Composite,
            CompositeType::name,
        ),
        schema
            .tables()
            .iter()
            .filter(|table| !table_dropped(drop, schema_name, table))
            .map(|table| reconstruct_table_without(schema_name, table, drop, detach))
            .collect(),
        filter_named(
            schema.views(),
            drop,
            schema_name,
            EntityKind::View,
            View::name,
        ),
        schema
            .materialized_views()
            .iter()
            .filter(|view| {
                !named_dropped(drop, schema_name, view.name(), EntityKind::MaterializedView)
            })
            .map(|view| reconstruct_matview_without(schema_name, view, drop))
            .collect(),
        filter_named(
            schema.functions(),
            drop,
            schema_name,
            EntityKind::Function,
            Function::name,
        ),
        filter_named(
            schema.procedures(),
            drop,
            schema_name,
            EntityKind::Procedure,
            Procedure::name,
        ),
    )
}

fn filter_named<T: Clone>(
    items: &[T],
    drop: &[EntityRef],
    schema: &ObjectName,
    kind: EntityKind,
    name: impl Fn(&T) -> &ObjectName,
) -> Vec<T> {
    items
        .iter()
        .filter(|item| !named_dropped(drop, schema, name(item), kind))
        .cloned()
        .collect()
}

fn reconstruct_table_without(
    schema: &ObjectName,
    table: &Table,
    drop: &[EntityRef],
    detach: &[EntityRef],
) -> Table {
    let parent = table.name();
    Table::new(
        table.id().clone(),
        table.name().clone(),
        table.comment().map(str::to_string),
        table.unlogged(),
        reconstruct_columns(table.columns(), drop, detach, schema, parent),
        filter_nested(
            table.constraints(),
            drop,
            schema,
            parent,
            EntityKind::Constraint,
            Constraint::name,
        ),
        filter_nested(
            table.indexes(),
            drop,
            schema,
            parent,
            EntityKind::Index,
            Index::name,
        ),
        filter_nested(
            table.triggers(),
            drop,
            schema,
            parent,
            EntityKind::Trigger,
            Trigger::name,
        ),
        table.row_security(),
        filter_nested(
            table.rls_policies(),
            drop,
            schema,
            parent,
            EntityKind::RlsPolicy,
            RlsPolicy::name,
        ),
        reconstruct_partitioning(table.partitioning(), drop, schema, parent),
        table.partition_membership().cloned(),
    )
}

/// Strips a dropped column's entry out of a partitioned parent's own key
/// (`partitionKey`), leaving the strategy (`partitionStrategy`) and every
/// other key entry untouched — including when the filtered key is left
/// empty. The column's entry is either its raw name, which is how the
/// editor and rename write it, or its quoted SQL spelling, which is how
/// import stores it (`pg_get_partkeydef` text: the name wrapped in `"`
/// with each embedded `"` doubled, whenever PostgreSQL would quote it);
/// see [`names_column`]. This is an explicit operator ruling
/// (`docs/decisions.md`: `partitionkey-empty-residue`), not an inferred
/// default: candidates that cleared `partitionStrategy` alongside the
/// emptied key, or refused the delete outright, were both considered and
/// rejected. The residue this leaves — a partitioned parent declaring a
/// strategy over an empty key — is an accepted outcome, not a defect this
/// function should work around; it already joins two other unguarded
/// `partitionKey` shapes (a blank-string entry, a nonexistent-column
/// entry) that predate this function, so the fix for all three belongs to
/// the ddl-generation emitter that will need to reject or report them
/// (`specs/ddl-generation/tasks.md` task 13), not here. An expression
/// entry that names the dropped column, such as
/// `date_trunc('day'::text, created)`, is a fourth such shape and is kept
/// the same way: only the column's own entry is stripped, never an
/// expression over it (`docs/decisions.md`:
/// `partition-key-expression-entry-on-column-delete`).
fn reconstruct_partitioning(
    partitioning: Option<&Partitioning>,
    drop: &[EntityRef],
    schema: &ObjectName,
    parent: &ObjectName,
) -> Option<Partitioning> {
    let partitioning = partitioning?;
    let key = partitioning
        .key()
        .iter()
        .filter(|entry| {
            !drop.iter().any(|dropped| {
                dropped.kind() == EntityKind::Column
                    && dropped.schema() == schema
                    && dropped.parent_table() == Some(parent)
                    && names_column(entry, dropped.name().as_str())
            })
        })
        .cloned()
        .collect();
    Some(Partitioning::new(partitioning.strategy(), key))
}

/// Whether the partition-key `entry` is the entry of the column `name`:
/// the raw name itself, or that name in its quoted SQL spelling (wrapped in
/// `"`, each embedded `"` doubled). The comparison is exact: it is
/// case-sensitive and does not parse the entry.
fn names_column(entry: &str, name: &str) -> bool {
    entry == name || entry == format!("\"{}\"", name.replace('"', "\"\""))
}

fn reconstruct_matview_without(
    schema: &ObjectName,
    view: &MaterializedView,
    drop: &[EntityRef],
) -> MaterializedView {
    MaterializedView::new(
        view.id().clone(),
        view.name().clone(),
        view.columns().to_vec(),
        view.definition().clone(),
        view.dependencies().to_vec(),
        view.populated(),
        filter_nested(
            view.indexes(),
            drop,
            schema,
            view.name(),
            EntityKind::Index,
            Index::name,
        ),
        view.comment().map(str::to_string),
    )
}

fn filter_nested<T: Clone>(
    items: &[T],
    drop: &[EntityRef],
    schema: &ObjectName,
    parent: &ObjectName,
    kind: EntityKind,
    name: impl Fn(&T) -> &ObjectName,
) -> Vec<T> {
    items
        .iter()
        .filter(|item| !nested_dropped(drop, schema, parent, name(item), kind))
        .cloned()
        .collect()
}

/// Drops columns in `drop` (unrelated to sequences: a table or column
/// delete) and clears the default of a surviving column in `detach` — a
/// [`DependencyKind::SequenceDefault`] leftover ([`transitive_impact`])
/// whose default was confirmed ([`should_detach_default`]) to actually
/// name the sequence being removed. Every other column, including one
/// merely `OWNED BY` the removed sequence with an unrelated or absent
/// default, is cloned unchanged.
fn reconstruct_columns(
    columns: &[Column],
    drop: &[EntityRef],
    detach: &[EntityRef],
    schema: &ObjectName,
    parent: &ObjectName,
) -> Vec<Column> {
    columns
        .iter()
        .filter(|column| !nested_dropped(drop, schema, parent, column.name(), EntityKind::Column))
        .map(|column| {
            if nested_dropped(detach, schema, parent, column.name(), EntityKind::Column) {
                clear_default(column)
            } else {
                column.clone()
            }
        })
        .collect()
}

fn clear_default(column: &Column) -> Column {
    Column::new(
        column.id().clone(),
        column.name().clone(),
        column.data_type().clone(),
        column.collation().map(str::to_string),
        column.not_null(),
        ColumnGenerationRule::None,
        column.comment().map(str::to_string),
    )
}

/// The [`Dependent::entity`] leftovers ([`transitive_impact`]) whose
/// current default is confirmed to genuinely name a sequence in `drop` —
/// the subset [`reconstruct_columns`] actually clears.
fn detach_targets(
    schemas: &[SchemaModel],
    drop: &[EntityRef],
    leftovers: &[EntityRef],
) -> Vec<EntityRef> {
    leftovers
        .iter()
        .filter(|column| should_detach_default(schemas, drop, column))
        .cloned()
        .collect()
}

/// A leftover column detaches only when some sequence being removed is
/// the one its current default expression actually names — textually,
/// via [`references_sequence_default`] (spec Deletion with impact
/// analysis: cascade removes dangling references, not unrelated ones).
/// `OWNED BY` plays no part in the decision: it is neither necessary (an
/// unowned sequence's `nextval` default is reported by
/// [`sequence_defaults::collect`] and detached here all the same) nor
/// sufficient (an owned column with an absent or unrelated default
/// stays untouched) on its own.
fn should_detach_default(schemas: &[SchemaModel], drop: &[EntityRef], column: &EntityRef) -> bool {
    let Some(default) = current_default(schemas, column) else {
        return false;
    };
    drop.iter()
        .filter(|entity| entity.kind() == EntityKind::Sequence)
        .any(|sequence| {
            references_sequence_default(
                default,
                sequence.schema().as_str(),
                sequence.name().as_str(),
                column.schema().as_str(),
            )
        })
}

fn current_default<'a>(schemas: &'a [SchemaModel], column: &EntityRef) -> Option<&'a str> {
    let table = table_scoped_parent(schemas, column)?;
    table
        .columns()
        .iter()
        .find(|candidate| candidate.name() == column.name())
        .and_then(Column::default_expression)
}

fn analyze_schema(
    schemas: &[SchemaModel],
    graph: &CrossReferenceGraph,
    schema_name: &ObjectName,
) -> ImpactReport {
    let Some(schema) = schema_named(schemas, schema_name) else {
        return ImpactReport::default();
    };
    let mut dependents = schema_content_dependents(schema);
    let mut external = Vec::new();
    for key in schema_lookup_keys(schema) {
        collect_incoming(schemas, graph, &key, &mut dependents);
        collect_outgoing(graph, &key, true, &mut dependents, &mut external);
    }
    ImpactReport {
        dependents,
        external,
    }
}

fn collect_incoming(
    schemas: &[SchemaModel],
    graph: &CrossReferenceGraph,
    key: &str,
    dependents: &mut Vec<Dependent>,
) {
    for edge in graph.references_to(key) {
        for dependent in dependents_for_incoming(schemas, &edge) {
            push_unique(dependents, dependent);
        }
    }
}

fn collect_outgoing(
    graph: &CrossReferenceGraph,
    key: &str,
    include_owned_column: bool,
    dependents: &mut Vec<Dependent>,
    external: &mut Vec<Dependent>,
) {
    for edge in graph.references_from(key) {
        if include_owned_column
            && edge.kind() == CrossReferenceKind::SequenceOwnedBy
            && !edge.target().external()
            && let Some(dependent) = column_dependent_for_owned_by(edge.target().qualified_name())
        {
            push_unique(dependents, dependent);
        }
        if let Some(notice) = external_dependent(&edge) {
            push_unique(external, notice);
        }
    }
}

fn push_unique(list: &mut Vec<Dependent>, dependent: Dependent) {
    if !list.iter().any(|existing| existing == &dependent) {
        list.push(dependent);
    }
}

fn cross_reference_graph(schemas: &[SchemaModel]) -> CrossReferenceGraph {
    let mut graph = CrossReferenceGraph::new();
    for schema in schemas {
        register_relations_and_routines(&mut graph, schema);
    }
    for schema in schemas {
        record_table_edges(&mut graph, schema);
        record_view_edges(&mut graph, schema);
        record_sequence_edges(&mut graph, schema);
    }
    graph
}

fn register_relations_and_routines(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for table in schema.tables() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            table.name(),
        );
        register_columns(graph, schema.name(), table);
    }
    for view in schema.views() {
        register(graph, EntityNamespace::Relation, schema.name(), view.name());
    }
    for materialized_view in schema.materialized_views() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            materialized_view.name(),
        );
    }
    for sequence in schema.sequences() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            sequence.name(),
        );
    }
    for function in schema.functions() {
        register(
            graph,
            EntityNamespace::Routine,
            schema.name(),
            function.name(),
        );
    }
    for procedure in schema.procedures() {
        register(
            graph,
            EntityNamespace::Routine,
            schema.name(),
            procedure.name(),
        );
    }
}

fn record_table_edges(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for table in schema.tables() {
        let table_qn = qualified_name(schema.name(), table.name());
        for constraint in table.constraints() {
            if let ConstraintKind::ForeignKey {
                referenced_table, ..
            } = constraint.kind()
            {
                record(
                    graph,
                    &table_qn,
                    CrossReferenceKind::ForeignKey,
                    referenced_table.qualified_name(),
                );
            }
        }
        if let Some(parent) = table.partition_of() {
            record(
                graph,
                &table_qn,
                CrossReferenceKind::PartitionParent,
                parent.qualified_name(),
            );
        }
        for trigger in table.triggers() {
            record(
                graph,
                &table_qn,
                CrossReferenceKind::TriggerFunction,
                trigger.function().qualified_name(),
            );
            if let Some(constraint_table) = trigger.constraint_table() {
                record(
                    graph,
                    &table_qn,
                    CrossReferenceKind::ConstraintTriggerTable,
                    constraint_table.qualified_name(),
                );
            }
        }
    }
}

fn record_view_edges(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for view in schema.views() {
        let view_qn = qualified_name(schema.name(), view.name());
        for dependency in view.dependencies() {
            record(
                graph,
                &view_qn,
                CrossReferenceKind::ViewDependency,
                dependency.qualified_name(),
            );
        }
    }
    for materialized_view in schema.materialized_views() {
        let mv_qn = qualified_name(schema.name(), materialized_view.name());
        for dependency in materialized_view.dependencies() {
            record(
                graph,
                &mv_qn,
                CrossReferenceKind::ViewDependency,
                dependency.qualified_name(),
            );
        }
    }
}

fn record_sequence_edges(graph: &mut CrossReferenceGraph, schema: &SchemaModel) {
    for sequence in schema.sequences() {
        let sequence_qn = qualified_name(schema.name(), sequence.name());
        if let Some(owned_by) = sequence.owned_by() {
            record(
                graph,
                &sequence_qn,
                CrossReferenceKind::SequenceOwnedBy,
                owned_by.qualified_name(),
            );
        }
    }
}

fn qualified_name(schema: &ObjectName, object: &ObjectName) -> String {
    format!("{}.{}", schema.as_str(), object.as_str())
}

fn register(
    graph: &mut CrossReferenceGraph,
    namespace: EntityNamespace,
    schema: &ObjectName,
    object: &ObjectName,
) {
    graph
        .register_entity(namespace, qualified_name(schema, object))
        .expect("a qualified name built from two already-validated ObjectNames is never blank");
}

fn record(graph: &mut CrossReferenceGraph, source: &str, kind: CrossReferenceKind, target: &str) {
    graph.record(source, kind, target).expect(
        "source/target qualified names built from already-validated values are never blank",
    );
}

fn register_columns(graph: &mut CrossReferenceGraph, schema: &ObjectName, table: &Table) {
    for column in table.columns() {
        let table_qn = qualified_name(schema, table.name());
        graph
            .register_entity(
                EntityNamespace::Relation,
                format!("{table_qn}.{}", column.name().as_str()),
            )
            .expect("a qualified name built from already-validated ObjectNames is never blank");
    }
}

fn schema_named<'a>(schemas: &'a [SchemaModel], name: &ObjectName) -> Option<&'a SchemaModel> {
    schemas.iter().find(|schema| schema.name() == name)
}

fn find_table<'a>(schema: &'a SchemaModel, table_name: &ObjectName) -> Option<&'a Table> {
    schema
        .tables()
        .iter()
        .find(|table| table.name() == table_name)
}

fn find_table_in_model<'a>(
    schemas: &'a [SchemaModel],
    schema_name: &ObjectName,
    table_name: &ObjectName,
) -> Option<&'a Table> {
    schema_named(schemas, schema_name).and_then(|schema| find_table(schema, table_name))
}

fn split_qualified(qualified: &str) -> Option<(ObjectName, ObjectName)> {
    let (schema, object) = qualified.split_once('.')?;
    Some((ObjectName::new(schema).ok()?, ObjectName::new(object).ok()?))
}

fn split_column_qualified(qualified: &str) -> Option<(ObjectName, ObjectName, ObjectName)> {
    let (schema, rest) = qualified.split_once('.')?;
    let (table, column) = rest.split_once('.')?;
    Some((
        ObjectName::new(schema).ok()?,
        ObjectName::new(table).ok()?,
        ObjectName::new(column).ok()?,
    ))
}

fn dependency_kind(kind: CrossReferenceKind) -> DependencyKind {
    match kind {
        CrossReferenceKind::ForeignKey => DependencyKind::ForeignKey,
        CrossReferenceKind::ViewDependency => DependencyKind::View,
        CrossReferenceKind::TriggerFunction | CrossReferenceKind::ConstraintTriggerTable => {
            DependencyKind::Trigger
        }
        CrossReferenceKind::PartitionParent => DependencyKind::Partition,
        CrossReferenceKind::SequenceOwnedBy => DependencyKind::SequenceDefault,
    }
}

/// `via` for a schema occupant that is not itself a C4 graph relation.
/// Callers identify those rows by [`EntityRef::kind`]. The stored value
/// keeps [`Dependent`] well-typed and is not an incoming graph edge.
fn occupancy_via() -> DependencyKind {
    DependencyKind::ForeignKey
}

fn schema_occupant(schema: &ObjectName, object: &ObjectName, kind: EntityKind) -> Dependent {
    let via = match kind {
        EntityKind::View | EntityKind::MaterializedView => DependencyKind::View,
        EntityKind::Sequence => DependencyKind::SequenceDefault,
        EntityKind::Trigger => DependencyKind::Trigger,
        EntityKind::Partition => DependencyKind::Partition,
        EntityKind::Constraint => DependencyKind::ForeignKey,
        _ => occupancy_via(),
    };
    Dependent::new(
        EntityRef::new(schema.clone(), object.clone(), kind)
            .expect("schema occupants listed here are not table-scoped"),
        via,
    )
}

fn schema_content_dependents(schema: &SchemaModel) -> Vec<Dependent> {
    let schema_name = schema.name();
    let mut dependents = Vec::new();
    for sequence in schema.sequences() {
        dependents.push(schema_occupant(
            schema_name,
            sequence.name(),
            EntityKind::Sequence,
        ));
    }
    for enum_type in schema.enum_types() {
        dependents.push(schema_occupant(
            schema_name,
            enum_type.name(),
            EntityKind::Enum,
        ));
    }
    for domain in schema.domain_types() {
        dependents.push(schema_occupant(
            schema_name,
            domain.name(),
            EntityKind::Domain,
        ));
    }
    for composite in schema.composite_types() {
        dependents.push(schema_occupant(
            schema_name,
            composite.name(),
            EntityKind::Composite,
        ));
    }
    for table in schema.tables() {
        if let Some(parent) = table.partition_of()
            && let Some((_, parent_table)) = split_qualified(parent.qualified_name())
        {
            dependents.push(Dependent::new(
                EntityRef::with_parent_table(
                    schema_name.clone(),
                    parent_table,
                    table.name().clone(),
                    EntityKind::Partition,
                )
                .expect("Partition is table-scoped"),
                DependencyKind::Partition,
            ));
            continue;
        }
        dependents.push(schema_occupant(
            schema_name,
            table.name(),
            EntityKind::Table,
        ));
    }
    for view in schema.views() {
        dependents.push(schema_occupant(schema_name, view.name(), EntityKind::View));
    }
    for materialized_view in schema.materialized_views() {
        dependents.push(schema_occupant(
            schema_name,
            materialized_view.name(),
            EntityKind::MaterializedView,
        ));
    }
    for function in schema.functions() {
        dependents.push(schema_occupant(
            schema_name,
            function.name(),
            EntityKind::Function,
        ));
    }
    for procedure in schema.procedures() {
        dependents.push(schema_occupant(
            schema_name,
            procedure.name(),
            EntityKind::Procedure,
        ));
    }
    dependents
}

fn schema_lookup_keys(schema: &SchemaModel) -> Vec<String> {
    let mut keys = Vec::new();
    for table in schema.tables() {
        let table_qn = qualified_name(schema.name(), table.name());
        keys.push(table_qn.clone());
        for column in table.columns() {
            keys.push(format!("{table_qn}.{}", column.name().as_str()));
        }
    }
    for view in schema.views() {
        keys.push(qualified_name(schema.name(), view.name()));
    }
    for materialized_view in schema.materialized_views() {
        keys.push(qualified_name(schema.name(), materialized_view.name()));
    }
    for sequence in schema.sequences() {
        keys.push(qualified_name(schema.name(), sequence.name()));
    }
    for function in schema.functions() {
        keys.push(qualified_name(schema.name(), function.name()));
    }
    for procedure in schema.procedures() {
        keys.push(qualified_name(schema.name(), procedure.name()));
    }
    keys
}

/// The graph lookup key(s) for `target` — never just schema+name for a
/// kind the graph itself never keys that way, so a same-schema name
/// collision with an unrelated relation can't alias onto it (F06: a
/// constraint sharing a name with a table routed through exactly this
/// catch-all and inherited the table's incoming/outgoing edges).
fn target_lookup_keys(schemas: &[SchemaModel], target: &EntityRef) -> Vec<String> {
    match target.kind() {
        EntityKind::Schema => Vec::new(),
        EntityKind::Column => {
            let parent = target
                .parent_table()
                .expect("Column is table-scoped so parent_table is Some");
            vec![format!(
                "{}.{}.{}",
                target.schema().as_str(),
                parent.as_str(),
                target.name().as_str()
            )]
        }
        EntityKind::Table | EntityKind::Partition => {
            let qualified = qualified_name(target.schema(), target.name());
            let mut keys = vec![qualified.clone()];
            if let Some(table) = find_table_in_model(schemas, target.schema(), target.name()) {
                for column in table.columns() {
                    keys.push(format!("{qualified}.{}", column.name().as_str()));
                }
            }
            keys
        }
        // `cross_reference_graph` only ever registers/records these five
        // kinds as a source or target (`register_relations_and_routines`,
        // `record_view_edges`, `record_sequence_edges`, and the
        // `TriggerFunction` edges `record_table_edges` records against a
        // routine): schema+name is the key the graph itself was built
        // with, for all five. For View | MaterializedView | Sequence that
        // key is also collision-free: PostgreSQL keeps tables, views,
        // materialized views and sequences in one relation namespace per
        // schema, and the model's own uniqueness validation enforces it
        // (`relation_or_type_occupants`,
        // `crates/core/src/editing/validation/uniqueness.rs`), so no
        // other relation can be sitting under the same schema+name.
        // Function | Procedure are NOT collision-free the same way:
        // PostgreSQL keeps routines in a separate namespace from
        // relations (`routine_occupants`, same file, checked
        // independently of `relation_or_type_occupants`), so a function
        // or procedure can legally share schema+name with a table, view,
        // materialized view or sequence in the same schema, and
        // `CrossReferenceGraph` does not disambiguate: it keeps
        // `known_relations`/`known_routines` as separate registries for
        // `is_known`, but `references_to`/`references_from`
        // (`crates/core/src/model/cross_reference.rs`) match purely on
        // the qualified-name string, with no namespace filter. Deleting a
        // routine can therefore pull in an edge that actually names a
        // same-schema, same-name table/view/sequence. This is the
        // Routine/Relation half of the kind-blind key F06 closed for
        // every table-scoped kind below — reported, not fixed here.
        EntityKind::View
        | EntityKind::MaterializedView
        | EntityKind::Function
        | EntityKind::Procedure
        | EntityKind::Sequence => vec![qualified_name(target.schema(), target.name())],
        // Every other kind has no entry in the graph's source/target
        // vocabulary at all — table-scoped objects (Constraint, Index,
        // Trigger, RlsPolicy) are never a graph node, and neither are
        // Enum/Domain/Composite/Extension. Nothing in the model ever
        // records an edge whose source or target names one of these by
        // its own schema+name, so there is no legitimate key to look up:
        // returning one would silently alias onto whatever table, view,
        // sequence, function, or procedure happens to share that name in
        // the same schema — legal PostgreSQL, since each occupies a
        // distinct catalog/namespace.
        EntityKind::Constraint
        | EntityKind::Index
        | EntityKind::Trigger
        | EntityKind::RlsPolicy
        | EntityKind::Enum
        | EntityKind::Domain
        | EntityKind::Composite
        | EntityKind::Extension => Vec::new(),
    }
}

fn dependents_for_incoming(schemas: &[SchemaModel], edge: &ResolvedReference) -> Vec<Dependent> {
    let via = dependency_kind(edge.kind());
    let Some((schema_name, object_name)) = split_qualified(edge.source()) else {
        return Vec::new();
    };
    let Some(schema) = schema_named(schemas, &schema_name) else {
        return Vec::new();
    };
    match edge.kind() {
        CrossReferenceKind::ForeignKey => find_table(schema, &object_name)
            .into_iter()
            .flat_map(|table| {
                table
                    .constraints()
                    .iter()
                    .filter_map(move |constraint| match constraint.kind() {
                        ConstraintKind::ForeignKey {
                            referenced_table, ..
                        } if referenced_table.qualified_name()
                            == edge.target().qualified_name() =>
                        {
                            Some(Dependent::new(
                                EntityRef::with_parent_table(
                                    schema.name().clone(),
                                    table.name().clone(),
                                    constraint.name().clone(),
                                    EntityKind::Constraint,
                                )
                                .expect("Constraint is table-scoped"),
                                via,
                            ))
                        }
                        _ => None,
                    })
            })
            .collect(),
        CrossReferenceKind::ViewDependency => {
            if let Some(view) = schema
                .views()
                .iter()
                .find(|view| view.name() == &object_name)
            {
                return vec![Dependent::new(
                    EntityRef::new(schema.name().clone(), view.name().clone(), EntityKind::View)
                        .expect("View is schema-scoped"),
                    via,
                )];
            }
            if let Some(materialized_view) = schema
                .materialized_views()
                .iter()
                .find(|view| view.name() == &object_name)
            {
                return vec![Dependent::new(
                    EntityRef::new(
                        schema.name().clone(),
                        materialized_view.name().clone(),
                        EntityKind::MaterializedView,
                    )
                    .expect("MaterializedView is schema-scoped"),
                    via,
                )];
            }
            Vec::new()
        }
        CrossReferenceKind::TriggerFunction => find_table(schema, &object_name)
            .into_iter()
            .flat_map(|table| {
                table
                    .triggers()
                    .iter()
                    .filter(move |trigger| {
                        trigger.function().qualified_name() == edge.target().qualified_name()
                    })
                    .map(move |trigger| trigger_dependent(schema, table, trigger, via))
            })
            .collect(),
        CrossReferenceKind::ConstraintTriggerTable => find_table(schema, &object_name)
            .into_iter()
            .flat_map(|table| {
                table
                    .triggers()
                    .iter()
                    .filter(move |trigger| {
                        trigger.constraint_table().is_some_and(|reference| {
                            reference.qualified_name() == edge.target().qualified_name()
                        })
                    })
                    .map(move |trigger| trigger_dependent(schema, table, trigger, via))
            })
            .collect(),
        CrossReferenceKind::PartitionParent => find_table(schema, &object_name)
            .into_iter()
            .filter(|table| {
                table.partition_of().is_some_and(|reference| {
                    reference.qualified_name() == edge.target().qualified_name()
                })
            })
            .filter_map(|table| {
                let parent = table.partition_of()?;
                let (_, parent_table) = split_qualified(parent.qualified_name())?;
                Some(Dependent::new(
                    EntityRef::with_parent_table(
                        schema.name().clone(),
                        parent_table,
                        table.name().clone(),
                        EntityKind::Partition,
                    )
                    .expect("Partition is table-scoped"),
                    via,
                ))
            })
            .collect(),
        CrossReferenceKind::SequenceOwnedBy => schema
            .sequences()
            .iter()
            .find(|sequence| sequence.name() == &object_name)
            .map(|sequence| {
                Dependent::new(
                    EntityRef::new(
                        schema.name().clone(),
                        sequence.name().clone(),
                        EntityKind::Sequence,
                    )
                    .expect("Sequence is schema-scoped"),
                    via,
                )
            })
            .into_iter()
            .collect(),
    }
}

fn trigger_dependent(
    schema: &SchemaModel,
    table: &Table,
    trigger: &Trigger,
    via: DependencyKind,
) -> Dependent {
    Dependent::new(
        EntityRef::with_parent_table(
            schema.name().clone(),
            table.name().clone(),
            trigger.name().clone(),
            EntityKind::Trigger,
        )
        .expect("Trigger is table-scoped"),
        via,
    )
}

fn column_dependent_for_owned_by(target_qualified_name: &str) -> Option<Dependent> {
    let (schema, table, column) = split_column_qualified(target_qualified_name)?;
    Some(Dependent::new(
        EntityRef::with_parent_table(schema, table, column, EntityKind::Column)
            .expect("Column is table-scoped"),
        DependencyKind::SequenceDefault,
    ))
}

fn external_dependent(edge: &ResolvedReference) -> Option<Dependent> {
    if !edge.target().external() {
        return None;
    }
    let via = dependency_kind(edge.kind());
    let entity = match edge.kind() {
        CrossReferenceKind::TriggerFunction => {
            let (schema, object) = split_qualified(edge.target().qualified_name())?;
            EntityRef::new(schema, object, EntityKind::Function).ok()?
        }
        CrossReferenceKind::SequenceOwnedBy => {
            let (schema, table, column) = split_column_qualified(edge.target().qualified_name())?;
            EntityRef::with_parent_table(schema, table, column, EntityKind::Column).ok()?
        }
        CrossReferenceKind::ForeignKey
        | CrossReferenceKind::ConstraintTriggerTable
        | CrossReferenceKind::PartitionParent
        | CrossReferenceKind::ViewDependency => {
            let (schema, object) = split_qualified(edge.target().qualified_name())?;
            EntityRef::new(schema, object, EntityKind::Table).ok()?
        }
    };
    Some(Dependent::new(entity, via))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        Argument, ArgumentMode, Column, ColumnGenerationRule, CompositeAttribute, CompositeType,
        Constraint, ConstraintKind, ConstraintTriggerDetails, DataType, Deferrability, Definition,
        DeleteAction, DomainType, EntityId, EnumType, Function, Language, MatchType,
        MaterializedView, ParallelSafety, PartitionMembership, PartitionStrategy, PolicyCommand,
        Procedure, Reference, ReferentialAction, RoutineSecurity, RowSecurity, Sequence,
        SourceCode, Table, Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn,
        Volatility,
    };

    #[test]
    fn column_cascade_reports_and_removes_exact_structured_dependents_and_undo_restores() {
        use crate::model::{AccessMethod, ColumnOrExpression, IndexColumn, NullsOrder, SortOrder};
        let unique = |key: &str, columns: Vec<String>, include: Vec<String>| {
            Constraint::new(
                id(key),
                name(key),
                ConstraintKind::Unique {
                    columns,
                    include,
                    nulls_not_distinct: false,
                    deferrability: Deferrability::NotDeferrable,
                },
            )
        };
        let index = |key: &str, column: &str, include: Vec<String>| {
            Index::new(
                id(key),
                name(key),
                false,
                AccessMethod::new("btree").unwrap(),
                vec![IndexColumn::new(
                    ColumnOrExpression::Column(column.into()),
                    None,
                    Some(SortOrder::Asc),
                    Some(NullsOrder::Last),
                    None,
                )],
                include,
                false,
                None,
            )
        };
        let orders = Table::new(
            id("orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("id", "id"), simple_column("other", "other")],
            vec![
                unique("compound", vec!["other".into(), "id".into()], vec![]),
                unique("included", vec!["other".into()], vec!["id".into()]),
                unique("unrelated", vec!["other".into()], vec![]),
            ],
            vec![
                index("key_index", "id", vec![]),
                index("include_index", "other", vec!["id".into()]),
                index("keep_index", "other", vec![]),
            ],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let incoming = table_with_fk("incoming", "incoming", "fk", "fk", "sales.orders", false);
        let external = table_with_fk(
            "external",
            "external",
            "external_fk",
            "external_fk",
            "sales.orders",
            true,
        );
        let schemas = vec![
            schema_with_tables("sales", "sales", vec![orders]),
            schema_with_tables("hr", "hr", vec![incoming, external]),
        ];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();
        let report = analyze(&schemas, &target);
        let mut names: Vec<_> = report
            .dependents()
            .iter()
            .map(|d| d.entity().name().as_str())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["compound", "fk", "include_index", "included", "key_index"]
        );
        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();
        let remaining = service.schemas()[0].tables()[0].clone();
        assert_eq!(object_names(remaining.columns(), Column::name), ["other"]);
        assert_eq!(constraint_names(&remaining), ["unrelated"]);
        assert_eq!(
            object_names(remaining.indexes(), Index::name),
            ["keep_index"]
        );
        assert!(service.schemas()[1].tables()[0].constraints().is_empty());
        assert_eq!(
            constraint_names(&service.schemas()[1].tables()[1]),
            ["external_fk"]
        );
        let after = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), after);
    }

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    #[test]
    fn column_cascade_includes_expression_dependencies_but_preserves_literals() {
        use crate::model::{AccessMethod, CheckConstraintDetails, ColumnOrExpression, IndexColumn};
        let check = |key: &str, expression: &str| {
            Constraint::new(
                id(key),
                name(key),
                ConstraintKind::Check(
                    CheckConstraintDetails::new(expression, false, false).unwrap(),
                ),
            )
        };
        let index = |key: &str, expression: &str, predicate: Option<&str>| {
            Index::new(
                id(key),
                name(key),
                false,
                AccessMethod::new("btree").unwrap(),
                vec![IndexColumn::new(
                    ColumnOrExpression::Expression(expression.into()),
                    None,
                    None,
                    None,
                    None,
                )],
                vec![],
                false,
                predicate.map(str::to_owned),
            )
        };
        let table = Table::new(
            id("orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("id", "id"), simple_column("other", "other")],
            vec![
                check("check_id", "\"id\" > 0"),
                check("keep_check", "other <> 'id'"),
            ],
            vec![
                index("expression_index", "id + 1", None),
                index("partial_index", "other", Some("id > 0")),
                index("keep_index", "other", Some("other <> 'id' /* id */")),
            ],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let mut schemas = vec![schema_with_tables("sales", "sales", vec![table])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();
        let report = analyze(&schemas, &target);
        let mut names: Vec<_> = report
            .dependents()
            .iter()
            .map(|d| d.entity().name().as_str())
            .collect();
        names.sort();
        assert_eq!(names, ["check_id", "expression_index", "partial_index"]);
        cascade(&mut schemas, &target);
        assert_eq!(constraint_names(&schemas[0].tables()[0]), ["keep_check"]);
        assert_eq!(
            object_names(schemas[0].tables()[0].indexes(), Index::name),
            ["keep_index"]
        );
    }

    /// Ruling B: a local trigger naming the deleted column in its own
    /// `UPDATE OF` column list, or referencing it in its `WHEN` clause, is
    /// a dependent -- and so is a local RLS policy referencing it in
    /// either `USING` or `WITH CHECK`. An unrelated trigger/policy on the
    /// same table is neither reported nor removed.
    #[test]
    fn column_cascade_reports_and_removes_local_triggers_and_rls_policies_dependent_on_the_column()
    {
        let trigger = |key: &str, columns: Option<Vec<&str>>, when: Option<&str>| {
            Trigger::new(
                id(key),
                name(key),
                TriggerTiming::Before,
                vec![TriggerEvent::Update],
                TriggerLevel::Row,
                Reference::new("sales.audit_fn", false).unwrap(),
                Vec::new(),
                columns.map(|cols| cols.into_iter().map(String::from).collect()),
                when.map(str::to_owned),
                None,
                None,
                true,
                None,
                None,
            )
        };
        let policy = |key: &str, using: Option<&str>, with_check: Option<&str>| {
            RlsPolicy::new(
                id(key),
                name(key),
                true,
                PolicyCommand::All,
                Vec::new(),
                using.map(str::to_owned),
                with_check.map(str::to_owned),
                None,
            )
        };
        let orders = Table::new(
            id("orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("id", "id"), simple_column("other", "other")],
            Vec::new(),
            Vec::new(),
            vec![
                trigger("column_list_trigger", Some(vec!["id"]), None),
                trigger("when_trigger", None, Some("NEW.id > 0")),
                trigger(
                    "unrelated_trigger",
                    Some(vec!["other"]),
                    Some("NEW.other > 0"),
                ),
            ],
            RowSecurity::new(true, false),
            vec![
                policy("using_policy", Some("id > 0"), None),
                policy("check_policy", None, Some("id > 0")),
                policy("unrelated_policy", Some("other > 0"), Some("other > 0")),
            ],
            None,
            None,
        );
        let mut schemas = vec![schema_with_tables("sales", "sales", vec![orders])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();

        let report = analyze(&schemas, &target);
        let mut names: Vec<_> = report
            .dependents()
            .iter()
            .map(|d| d.entity().name().as_str())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "check_policy",
                "column_list_trigger",
                "using_policy",
                "when_trigger"
            ]
        );
        assert!(
            report
                .dependents()
                .iter()
                .find(|d| d.entity().name().as_str() == "column_list_trigger")
                .is_some_and(|d| d.via() == DependencyKind::Trigger)
        );
        assert!(
            report
                .dependents()
                .iter()
                .find(|d| d.entity().name().as_str() == "using_policy")
                .is_some_and(|d| d.via() == DependencyKind::RlsPolicy)
        );

        cascade(&mut schemas, &target);
        let remaining = &schemas[0].tables()[0];
        assert_eq!(
            object_names(remaining.triggers(), Trigger::name),
            ["unrelated_trigger"]
        );
        assert_eq!(
            object_names(remaining.rls_policies(), RlsPolicy::name),
            ["unrelated_policy"]
        );
    }

    /// Ruling B / the panel's specific finding: [`references_column`]
    /// already fails open (treats unparseable text as a possible
    /// dependency) for CHECK constraints and index predicates; widening
    /// column-delete discovery into RLS policies inherits the identical
    /// fail-open behavior for a `USING` clause that does not parse --
    /// pinned here as a decision, not left for the next reader to
    /// discover as a surprise. An unterminated string literal is what
    /// makes `checks::identifiers` return `None`.
    #[test]
    fn column_cascade_fail_open_deletes_an_rls_policy_whose_using_clause_does_not_parse() {
        let policy = RlsPolicy::new(
            id("unparseable_policy"),
            name("unparseable_policy"),
            true,
            PolicyCommand::All,
            Vec::new(),
            Some("id > 0 AND note = 'unterminated".to_owned()),
            None,
            None,
        );
        let orders = Table::new(
            id("orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("id", "id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(true, false),
            vec![policy],
            None,
            None,
        );
        let mut schemas = vec![schema_with_tables("sales", "sales", vec![orders])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();

        let report = analyze(&schemas, &target);
        assert_eq!(
            report
                .dependents()
                .iter()
                .map(|d| d.entity().name().as_str())
                .collect::<Vec<_>>(),
            ["unparseable_policy"],
            "an unparseable USING clause must fail open, exactly as it already does for a CHECK \
             constraint or an index predicate"
        );

        cascade(&mut schemas, &target);
        assert!(
            schemas[0].tables()[0].rls_policies().is_empty(),
            "the fail-open match means the policy is silently deleted along with the column, \
             not merely reported"
        );
    }

    /// Operator ruling D2: deleting a column said nothing about, and did
    /// nothing to, a sibling column in the same table whose generated or
    /// default expression names it — the panel's recommended fix
    /// mirrors PostgreSQL's own `DROP COLUMN ... CASCADE` by reporting
    /// the sibling as a dependent and letting the existing cascade
    /// remove it, rather than leaving a column whose expression names a
    /// column that no longer exists.
    #[test]
    fn column_cascade_reports_and_removes_a_sibling_column_whose_default_or_generated_expression_names_the_deleted_column()
     {
        let sibling_with_default = |key: &str, expression: &str| {
            Column::new(
                id(key),
                name(key),
                data_type("integer"),
                None,
                false,
                ColumnGenerationRule::DefaultExpression(expression.to_string()),
                None,
            )
        };
        let sibling_with_generated = |key: &str, expression: &str| {
            Column::new(
                id(key),
                name(key),
                data_type("integer"),
                None,
                false,
                ColumnGenerationRule::GeneratedExpression(expression.to_string()),
                None,
            )
        };
        let orders = Table::new(
            id("orders"),
            name("orders"),
            None,
            false,
            vec![
                simple_column("id", "id"),
                sibling_with_default("backup_id", "id"),
                sibling_with_generated("doubled", "id * 2"),
                sibling_with_default("unrelated", "42"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let mut schemas = vec![schema_with_tables("sales", "sales", vec![orders])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();

        let report = analyze(&schemas, &target);
        let mut names: Vec<_> = report
            .dependents()
            .iter()
            .map(|d| d.entity().name().as_str())
            .collect();
        names.sort();
        assert_eq!(names, ["backup_id", "doubled"]);
        assert!(
            report
                .dependents()
                .iter()
                .all(|d| d.via() == DependencyKind::ColumnExpression)
        );

        cascade(&mut schemas, &target);
        assert_eq!(
            object_names(schemas[0].tables()[0].columns(), Column::name),
            ["unrelated"]
        );
    }

    /// Operator ruling D2, "pin the fail-open": [`references_column`]
    /// already fails open for CHECK constraints, index predicates, and
    /// (as of the test above) RLS policies; a sibling column's
    /// unparseable default expression inherits the identical fail-open
    /// behavior. That is a wider, more destructive consequence than the
    /// SQL-text families it was already accepted for — a column can be
    /// silently removed, not merely reported — so this pins it as a
    /// decision rather than a surprise for the next reader.
    #[test]
    fn column_cascade_fail_open_removes_a_sibling_column_whose_default_expression_does_not_parse() {
        let sibling = Column::new(
            id("unparseable_backup"),
            name("unparseable_backup"),
            data_type("integer"),
            None,
            false,
            ColumnGenerationRule::DefaultExpression("id > 0 AND note = 'unterminated".to_string()),
            None,
        );
        let orders = Table::new(
            id("orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("id", "id"), sibling],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let mut schemas = vec![schema_with_tables("sales", "sales", vec![orders])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();

        let report = analyze(&schemas, &target);
        assert_eq!(
            report
                .dependents()
                .iter()
                .map(|d| d.entity().name().as_str())
                .collect::<Vec<_>>(),
            ["unparseable_backup"],
            "an unparseable default expression must fail open, exactly as it already does for a \
             CHECK constraint, an index predicate, or an RLS USING clause"
        );

        cascade(&mut schemas, &target);
        assert_eq!(
            object_names(schemas[0].tables()[0].columns(), Column::name),
            Vec::<&str>::new(),
            "the fail-open match means the sibling column is silently removed along with the \
             deleted column, not merely reported"
        );
    }

    /// Compound key regression: a two-column incoming FK cannot survive
    /// with only one of its referenced columns present, so deleting
    /// either referenced column drops the whole constraint — while the
    /// referencing table's other FK column and every unrelated column on
    /// both tables stay.
    #[test]
    fn column_cascade_drops_a_compound_incoming_fk_when_either_referenced_column_is_deleted() {
        let orders = Table::new(
            id("orders"),
            name("orders"),
            None,
            false,
            vec![
                simple_column("tenant_id", "tenant_id"),
                simple_column("id", "id"),
                simple_column("total", "total"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let fk = Constraint::new(
            id("line_items_orders_fk"),
            name("line_items_orders_fk"),
            ConstraintKind::ForeignKey {
                columns: vec!["ord_tenant_id".into(), "ord_id".into()],
                referenced_table: Reference::new("sales.orders", false).unwrap(),
                referenced_columns: vec!["tenant_id".into(), "id".into()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        let line_items = Table::new(
            id("line_items"),
            name("line_items"),
            None,
            false,
            vec![
                simple_column("ord_tenant_id", "ord_tenant_id"),
                simple_column("ord_id", "ord_id"),
                simple_column("sku", "sku"),
            ],
            vec![fk],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let mut schemas = vec![
            schema_with_tables("sales", "sales", vec![orders]),
            schema_with_tables("hr", "hr", vec![line_items]),
        ];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();

        let report = analyze(&schemas, &target);
        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::ForeignKey);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "line_items_orders_fk"
        );

        cascade(&mut schemas, &target);
        let orders_after = table_in(&schemas, "sales", "orders").expect("orders stays");
        assert_eq!(
            object_names(orders_after.columns(), Column::name),
            ["tenant_id", "total"]
        );
        let line_items_after = table_in(&schemas, "hr", "line_items").expect("line_items stays");
        assert!(constraint_names(line_items_after).is_empty());
        assert_eq!(
            object_names(line_items_after.columns(), Column::name),
            ["ord_tenant_id", "ord_id", "sku"]
        );
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn simple_column(column_id: &str, column_name: &str) -> Column {
        Column::new(
            id(column_id),
            name(column_name),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn simple_table(table_id: &str, table_name: &str, columns: Vec<Column>) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            columns,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn table_with_fk(
        table_id: &str,
        table_name: &str,
        constraint_id: &str,
        constraint_name: &str,
        referenced: &str,
        external: bool,
    ) -> Table {
        let fk = Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into()],
                referenced_table: Reference::new(referenced, external).unwrap(),
                referenced_columns: vec!["id".into()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            vec![fk],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn table_with_trigger(table_id: &str, table_name: &str, function: &str) -> Table {
        let trigger = Trigger::new(
            id("trg_audit"),
            name("orders_audit"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function, false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            vec![trigger],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn table_with_constraint_trigger(
        table_id: &str,
        table_name: &str,
        function: &str,
        constraint_table: &str,
    ) -> Table {
        let trigger = Trigger::new(
            id("trg_ri"),
            name("orders_ri"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function, false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::NotDeferrable,
                Some(Reference::new(constraint_table, false).unwrap()),
            )),
            None,
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            vec![trigger],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn partition_table(table_id: &str, table_name: &str, parent: &str) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            Some(PartitionMembership::new(
                Reference::new(parent, false).unwrap(),
                "FOR VALUES FROM (0) TO (100)",
                false,
            )),
        )
    }

    fn schema_with_tables(schema_id: &str, schema_name: &str, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            tables,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn simple_view(view_id: &str, view_name: &str, dependency: &str) -> View {
        View::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn simple_matview(view_id: &str, view_name: &str, dependency: &str) -> MaterializedView {
        MaterializedView::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, false).unwrap()],
            true,
            Vec::new(),
            None,
        )
    }

    fn simple_sequence(sequence_id: &str, sequence_name: &str, owned_by: Option<&str>) -> Sequence {
        Sequence::new(
            id(sequence_id),
            name(sequence_name),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            owned_by.map(|qualified| Reference::new(qualified, false).unwrap()),
            None,
        )
    }

    fn simple_function(function_id: &str, function_name: &str) -> Function {
        simple_function_with_arg(function_id, function_name, "integer")
    }

    fn simple_function_with_arg(
        function_id: &str,
        function_name: &str,
        arg_type: &str,
    ) -> Function {
        Function::new(
            id(function_id),
            name(function_name),
            vec![Argument::new(
                None,
                data_type(arg_type),
                ArgumentMode::In,
                None,
            )],
            data_type(arg_type),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            Vec::new(),
            true,
            ParallelSafety::Safe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn ref_of(schema: &str, object: &str, kind: EntityKind) -> EntityRef {
        EntityRef::new(name(schema), name(object), kind).unwrap()
    }

    fn names_and_kinds(report: &ImpactReport) -> Vec<(EntityKind, String)> {
        report
            .dependents()
            .iter()
            .map(|dependent| {
                (
                    dependent.entity().kind(),
                    dependent.entity().name().as_str().to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn analyze_lists_a_foreign_key_constraint_as_a_dependent() {
        let schemas = vec![
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![simple_table(
                    "tbl_employees",
                    "employees",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_fk(
                    "tbl_orders",
                    "orders",
                    "con_fk",
                    "orders_employees_fk",
                    "hr.employees",
                    false,
                )],
            ),
        ];

        let report = analyze(&schemas, &ref_of("hr", "employees", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        let dependent = &report.dependents()[0];
        assert_eq!(dependent.via(), DependencyKind::ForeignKey);
        assert_eq!(dependent.entity().kind(), EntityKind::Constraint);
        assert_eq!(dependent.entity().schema().as_str(), "sales");
        assert_eq!(dependent.entity().name().as_str(), "orders_employees_fk");
        assert_eq!(
            dependent.entity().parent_table().map(ObjectName::as_str),
            Some("orders")
        );
        assert!(report.external().is_empty());
    }

    #[test]
    fn analyze_lists_a_view_that_depends_on_the_target() {
        let view = simple_view("view_totals", "order_totals", "sales.orders");
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![view],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::View);
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::View);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "order_totals"
        );
    }

    #[test]
    fn analyze_lists_a_materialized_view_that_depends_on_the_target() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            vec![simple_matview(
                "mv_totals",
                "order_totals_mv",
                "sales.orders",
            )],
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::View);
        assert_eq!(
            report.dependents()[0].entity().kind(),
            EntityKind::MaterializedView
        );
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "order_totals_mv"
        );
    }

    #[test]
    fn analyze_lists_a_trigger_that_calls_the_target_function() {
        let schemas = vec![
            SchemaModel::new(
                id("sch_audit"),
                name("audit"),
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![simple_function("fn_log", "log_change")],
                Vec::new(),
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_trigger(
                    "tbl_orders",
                    "orders",
                    "audit.log_change",
                )],
            ),
        ];

        let report = analyze(
            &schemas,
            &ref_of("audit", "log_change", EntityKind::Function),
        );

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::Trigger);
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Trigger);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "orders_audit"
        );
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_constraint_trigger_that_references_the_target_table() {
        let schemas = vec![
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![simple_table(
                    "tbl_employees",
                    "employees",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_constraint_trigger(
                    "tbl_orders",
                    "orders",
                    "audit.log_change",
                    "hr.employees",
                )],
            ),
        ];

        let report = analyze(&schemas, &ref_of("hr", "employees", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::Trigger);
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Trigger);
        assert_eq!(report.dependents()[0].entity().name().as_str(), "orders_ri");
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_partition_of_the_target_table() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![
                simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
                partition_table("tbl_orders_p0", "orders_p0", "sales.orders"),
            ],
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(report.dependents()[0].via(), DependencyKind::Partition);
        assert_eq!(
            report.dependents()[0].entity().kind(),
            EntityKind::Partition
        );
        assert_eq!(report.dependents()[0].entity().name().as_str(), "orders_p0");
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_sequence_owned_by_a_column_of_the_target_table() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_order_id", "order_id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Sequence);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "invoice_number_seq"
        );
    }

    #[test]
    fn analyze_lists_the_owned_column_when_deleting_a_sequence() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_order_id", "order_id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(
            &schemas,
            &ref_of("sales", "invoice_number_seq", EntityKind::Sequence),
        );

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Column);
        assert_eq!(report.dependents()[0].entity().name().as_str(), "order_id");
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn analyze_lists_a_sequence_owned_by_the_target_column() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_order_id", "order_id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(
            &schemas,
            &EntityRef::with_parent_table(
                name("sales"),
                name("orders"),
                name("order_id"),
                EntityKind::Column,
            )
            .unwrap(),
        );

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Sequence);
        assert_eq!(
            report.dependents()[0].entity().name().as_str(),
            "invoice_number_seq"
        );
    }

    #[test]
    fn analyze_lists_external_references_as_informational_not_dependents() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![table_with_fk(
                "tbl_orders",
                "orders",
                "con_fk",
                "orders_legacy_fk",
                "other_app.legacy_customers",
                true,
            )],
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert!(report.dependents().is_empty());
        assert_eq!(report.external().len(), 1);
        assert_eq!(report.external()[0].via(), DependencyKind::ForeignKey);
        assert_eq!(report.external()[0].entity().schema().as_str(), "other_app");
        assert_eq!(
            report.external()[0].entity().name().as_str(),
            "legacy_customers"
        );
    }

    #[test]
    fn analyze_schema_delete_lists_the_schema_whole_content() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence("seq_invoice", "invoice_number_seq", None)],
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            vec![DomainType::new(
                id("dom_positive"),
                name("positive_int"),
                data_type("integer"),
                None,
                false,
                None,
                Vec::new(),
                None,
            )],
            vec![CompositeType::new(
                id("comp_addr"),
                name("address"),
                vec![CompositeAttribute::new(
                    name("city"),
                    data_type("text"),
                    None,
                    None,
                )],
                None,
            )],
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![simple_view("view_totals", "order_totals", "sales.orders")],
            vec![simple_matview(
                "mv_totals",
                "order_totals_mv",
                "sales.orders",
            )],
            vec![simple_function("fn_add", "add")],
            vec![Procedure::new(
                id("proc_run"),
                name("run_job"),
                Vec::new(),
                Language::new("sql").unwrap(),
                RoutineSecurity::Invoker,
                Vec::new(),
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )],
        )];

        let report = analyze(&schemas, &EntityRef::for_schema(name("sales")));

        let listed = names_and_kinds(&report);
        assert!(listed.contains(&(EntityKind::Table, "orders".into())));
        assert!(listed.contains(&(EntityKind::View, "order_totals".into())));
        assert!(listed.contains(&(EntityKind::Sequence, "invoice_number_seq".into())));
        assert!(listed.contains(&(EntityKind::Enum, "status".into())));
        assert!(listed.contains(&(EntityKind::Function, "add".into())));
        assert!(listed.contains(&(EntityKind::Procedure, "run_job".into())));
        assert!(listed.contains(&(EntityKind::Domain, "positive_int".into())));
        assert!(listed.contains(&(EntityKind::Composite, "address".into())));
        assert!(listed.contains(&(EntityKind::MaterializedView, "order_totals_mv".into())));
        let view = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::View)
            .unwrap();
        assert_eq!(view.via(), DependencyKind::View);
        let sequence = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Sequence)
            .unwrap();
        assert_eq!(sequence.via(), DependencyKind::SequenceDefault);
        let table = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Table)
            .unwrap();
        assert_eq!(table.via(), occupancy_via());
        let occupant_enum = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Enum)
            .unwrap();
        assert_eq!(occupant_enum.via(), occupancy_via());
    }

    #[test]
    fn analyze_schema_delete_also_lists_cross_schema_dependents() {
        let schemas = vec![
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![table_with_fk(
                    "tbl_departments",
                    "departments",
                    "con_fk",
                    "departments_orders_fk",
                    "sales.orders",
                    false,
                )],
            ),
        ];

        let report = analyze(&schemas, &EntityRef::for_schema(name("sales")));

        let listed = names_and_kinds(&report);
        assert!(listed.contains(&(EntityKind::Table, "orders".into())));
        assert!(listed.contains(&(EntityKind::Constraint, "departments_orders_fk".into())));
        let fk = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::Constraint)
            .unwrap();
        assert_eq!(fk.via(), DependencyKind::ForeignKey);
        assert_eq!(fk.entity().schema().as_str(), "hr");
    }

    #[test]
    fn analyze_schema_delete_also_lists_cross_schema_view_dependents() {
        let schemas = vec![
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            SchemaModel::new(
                id("sch_hr"),
                name("hr"),
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![simple_view("view_from_hr", "order_summary", "sales.orders")],
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ),
        ];

        let report = analyze(&schemas, &EntityRef::for_schema(name("sales")));

        let listed = names_and_kinds(&report);
        assert!(listed.contains(&(EntityKind::Table, "orders".into())));
        assert!(listed.contains(&(EntityKind::View, "order_summary".into())));
        let view = report
            .dependents()
            .iter()
            .find(|dependent| dependent.entity().kind() == EntityKind::View)
            .unwrap();
        assert_eq!(view.via(), DependencyKind::View);
        assert_eq!(view.entity().schema().as_str(), "hr");
    }

    #[test]
    fn analyze_does_not_mutate_the_model() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![
                simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
                partition_table("tbl_orders_p0", "orders_p0", "sales.orders"),
            ],
        )];
        let before = schemas.clone();

        let _ = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert_eq!(schemas, before);
    }

    #[test]
    fn analyze_of_an_unreferenced_entity_is_empty() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
        )];

        let report = analyze(&schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert!(report.dependents().is_empty());
        assert!(report.external().is_empty());
    }

    fn table_in<'a>(schemas: &'a [SchemaModel], schema: &str, table: &str) -> Option<&'a Table> {
        schemas
            .iter()
            .find(|candidate| candidate.name().as_str() == schema)
            .and_then(|candidate| {
                candidate
                    .tables()
                    .iter()
                    .find(|candidate_table| candidate_table.name().as_str() == table)
            })
    }

    fn constraint_names(table: &Table) -> Vec<&str> {
        table
            .constraints()
            .iter()
            .map(|constraint| constraint.name().as_str())
            .collect()
    }

    fn object_names<T>(items: &[T], name: impl Fn(&T) -> &ObjectName) -> Vec<&str> {
        items.iter().map(|item| name(item).as_str()).collect()
    }

    fn incoming_to(schemas: &[SchemaModel], qualified: &str) -> usize {
        cross_reference_graph(schemas)
            .references_to(qualified)
            .len()
    }

    #[test]
    fn cascade_of_a_table_drops_incoming_fk_constraints() {
        let mut schemas = vec![
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![simple_table(
                    "tbl_employees",
                    "employees",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_fk(
                    "tbl_orders",
                    "orders",
                    "con_fk",
                    "orders_employees_fk",
                    "hr.employees",
                    false,
                )],
            ),
        ];

        cascade(&mut schemas, &ref_of("hr", "employees", EntityKind::Table));

        assert!(table_in(&schemas, "hr", "employees").is_none());
        let orders = table_in(&schemas, "sales", "orders").expect("referencing table stays");
        assert!(!constraint_names(orders).contains(&"orders_employees_fk"));
        assert_eq!(incoming_to(&schemas, "hr.employees"), 0);
    }

    #[test]
    fn cascade_of_a_table_drops_dependent_views_matviews_partitions_and_owned_sequences() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_order_id", "order_id")],
                ),
                simple_table(
                    "tbl_customers",
                    "customers",
                    vec![simple_column("col_id", "id")],
                ),
                partition_table("tbl_orders_p0", "orders_p0", "sales.orders"),
            ],
            vec![simple_view("view_totals", "order_totals", "sales.orders")],
            vec![simple_matview(
                "mv_totals",
                "order_totals_mv",
                "sales.orders",
            )],
            Vec::new(),
            Vec::new(),
        )];

        cascade(&mut schemas, &ref_of("sales", "orders", EntityKind::Table));

        let sales = schemas
            .iter()
            .find(|schema| schema.name().as_str() == "sales")
            .expect("schema stays");
        assert!(table_in(&schemas, "sales", "orders").is_none());
        assert!(table_in(&schemas, "sales", "customers").is_some());
        assert!(table_in(&schemas, "sales", "orders_p0").is_none());
        assert!(object_names(sales.views(), View::name).is_empty());
        assert!(object_names(sales.materialized_views(), MaterializedView::name).is_empty());
        assert!(object_names(sales.sequences(), Sequence::name).is_empty());
        assert_eq!(incoming_to(&schemas, "sales.orders"), 0);
    }

    fn partitioned_table(
        table_id: &str,
        table_name: &str,
        columns: Vec<Column>,
        strategy: PartitionStrategy,
        key: Vec<String>,
    ) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            columns,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            Some(Partitioning::new(strategy, key)),
            None,
        )
    }

    #[test]
    fn cascade_of_a_column_named_in_a_multi_entry_partition_key_strips_only_that_entry() {
        let orders = partitioned_table(
            "tbl_orders",
            "orders",
            vec![
                simple_column("col_id", "id"),
                simple_column("col_region", "region"),
                simple_column("col_order_date", "order_date"),
            ],
            PartitionStrategy::Range,
            vec!["region".into(), "order_date".into()],
        );
        let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("region"),
            EntityKind::Column,
        )
        .unwrap();

        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();

        let orders_after = table_in(service.schemas(), "sales", "orders").expect("table stays");
        assert_eq!(
            orders_after.partition_strategy(),
            Some(PartitionStrategy::Range)
        );
        assert_eq!(
            orders_after.partition_key(),
            Some(&["order_date".to_string()][..])
        );

        let after = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), after);
    }

    #[test]
    fn cascade_of_the_sole_partition_key_column_leaves_the_strategy_with_an_empty_key() {
        // Accepted outcome per the operator ruling (`docs/decisions.md`:
        // `partitionkey-empty-residue`), pinned here as a regression rather
        // than a bug: the strategy survives the emptied key.
        let orders = partitioned_table(
            "tbl_orders",
            "orders",
            vec![
                simple_column("col_id", "id"),
                simple_column("col_order_date", "order_date"),
            ],
            PartitionStrategy::Range,
            vec!["order_date".into()],
        );
        let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("order_date"),
            EntityKind::Column,
        )
        .unwrap();

        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();

        let orders_after = table_in(service.schemas(), "sales", "orders").expect("table stays");
        assert_eq!(
            orders_after.partition_strategy(),
            Some(PartitionStrategy::Range)
        );
        assert!(orders_after.partition_key().is_some());
        assert!(orders_after.partition_key().unwrap().is_empty());

        let after = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), after);
    }

    #[test]
    fn cascade_of_a_column_not_named_in_the_partition_key_leaves_it_unchanged() {
        let orders = partitioned_table(
            "tbl_orders",
            "orders",
            vec![
                simple_column("col_id", "id"),
                simple_column("col_region", "region"),
            ],
            PartitionStrategy::Range,
            vec!["region".into()],
        );
        let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("orders"),
            name("id"),
            EntityKind::Column,
        )
        .unwrap();

        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();

        let orders_after = table_in(service.schemas(), "sales", "orders").expect("table stays");
        assert_eq!(
            orders_after.partition_strategy(),
            Some(PartitionStrategy::Range)
        );
        assert_eq!(
            orders_after.partition_key(),
            Some(&["region".to_string()][..])
        );
    }

    /// Deletes the column through the service and requires exact undo and
    /// redo. Returns the model after the delete.
    fn delete_column_through_service(
        schemas: &[SchemaModel],
        schema: &str,
        table: &str,
        column: &str,
    ) -> Vec<SchemaModel> {
        let target = EntityRef::with_parent_table(
            name(schema),
            name(table),
            name(column),
            EntityKind::Column,
        )
        .unwrap();
        let mut service = crate::editing::EditOperationService::new(schemas.to_vec(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();
        let after = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), after);
        after
    }

    #[test]
    fn cascade_of_a_column_strips_its_quoted_partition_key_entry_and_undo_restores() {
        // Import stores `pg_get_partkeydef` text, so a column named
        // `Order Date` is the entry `"Order Date"`.
        let orders = partitioned_table(
            "tbl_orders",
            "orders",
            vec![
                simple_column("col_order_date", "Order Date"),
                simple_column("col_region", "region"),
            ],
            PartitionStrategy::Range,
            vec!["\"Order Date\"".into(), "region".into()],
        );
        let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];

        let after = delete_column_through_service(&schemas, "sales", "orders", "Order Date");

        let orders_after = table_in(&after, "sales", "orders").expect("table stays");
        assert_eq!(
            orders_after.partition_strategy(),
            Some(PartitionStrategy::Range)
        );
        assert_eq!(
            orders_after.partition_key(),
            Some(&["region".to_string()][..])
        );
    }

    #[test]
    fn cascade_strips_the_doubled_quote_spelling_of_a_name_containing_a_double_quote() {
        let orders = partitioned_table(
            "tbl_orders",
            "orders",
            vec![
                simple_column("col_quoted", "a\"b"),
                simple_column("col_region", "region"),
            ],
            PartitionStrategy::List,
            vec!["region".into(), "\"a\"\"b\"".into()],
        );
        let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];

        let after = delete_column_through_service(&schemas, "sales", "orders", "a\"b");

        let orders_after = table_in(&after, "sales", "orders").expect("table stays");
        assert_eq!(
            orders_after.partition_strategy(),
            Some(PartitionStrategy::List)
        );
        assert_eq!(
            orders_after.partition_key(),
            Some(&["region".to_string()][..])
        );
    }

    #[test]
    fn cascade_of_the_sole_quoted_partition_key_column_leaves_the_strategy_with_an_empty_key() {
        // The accepted outcome of `docs/decisions.md`:
        // `partitionkey-empty-residue`, reached through the quoted spelling.
        let orders = partitioned_table(
            "tbl_orders",
            "orders",
            vec![
                simple_column("col_id", "id"),
                simple_column("col_order_date", "Order Date"),
            ],
            PartitionStrategy::Range,
            vec!["\"Order Date\"".into()],
        );
        let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];

        let after = delete_column_through_service(&schemas, "sales", "orders", "Order Date");

        let orders_after = table_in(&after, "sales", "orders").expect("table stays");
        assert_eq!(
            orders_after.partition_strategy(),
            Some(PartitionStrategy::Range)
        );
        assert_eq!(orders_after.partition_key(), Some(&[][..]));
    }

    #[test]
    fn cascade_keeps_quoted_entries_of_a_different_column_that_differs_only_in_case_or_suffix() {
        let namesakes = ["order date", "Order Date2", "Order Date_", "ORDER DATE"];
        let mut columns = vec![simple_column("col_target", "Order Date")];
        let mut key = Vec::new();
        for (index, namesake) in namesakes.iter().enumerate() {
            columns.push(simple_column(&format!("col_namesake{index}"), namesake));
            key.push(wrapped_in_quotes(namesake));
        }
        let orders = partitioned_table(
            "tbl_orders",
            "orders",
            columns,
            PartitionStrategy::Range,
            key.clone(),
        );
        let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];

        let after = delete_column_through_service(&schemas, "sales", "orders", "Order Date");

        assert_eq!(
            table_in(&after, "sales", "orders").unwrap().partition_key(),
            Some(&key[..])
        );
    }

    #[test]
    fn cascade_keeps_an_expression_entry_naming_the_deleted_column() {
        // The recorded KEEP (`docs/decisions.md`:
        // `partition-key-expression-entry-on-column-delete`): only the
        // column's own entry is stripped, never an expression over it.
        for (column, canonical) in [("region", "region"), ("Order Date", "\"Order Date\"")] {
            let expression = format!("date_trunc('day'::text, {canonical})");
            let orders = partitioned_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_target", column)],
                PartitionStrategy::Range,
                vec![expression.clone()],
            );
            let schemas = vec![schema_with_tables("sales", "sales", vec![orders])];

            let after = delete_column_through_service(&schemas, "sales", "orders", column);

            assert_eq!(
                table_in(&after, "sales", "orders").unwrap().partition_key(),
                Some(&[expression][..])
            );
        }
    }

    /// `(name, PostgreSQL's spelling of it as a partition-key entry)` for 63
    /// column names, captured once from a disposable `postgres:17`: each name
    /// became the sole key column of a `PARTITION BY RANGE` table and
    /// `pg_get_partkeydef` printed it back (equal to `quote_ident` on every
    /// row). PostgreSQL prints a name it leaves bare as itself and every
    /// other name wrapped in `"` with each embedded `"` doubled.
    const PARTITION_KEY_SPELLINGS: [(&str, &str); 63] = [
        ("region", "region"),
        ("region2", "region2"),
        ("created_on", "created_on"),
        ("order_date", "order_date"),
        ("tenant_id", "tenant_id"),
        ("_hidden", "_hidden"),
        ("a1", "a1"),
        ("Region", "\"Region\""),
        ("REGION", "\"REGION\""),
        ("CreatedOn", "\"CreatedOn\""),
        ("createdon", "createdon"),
        ("Created_On", "\"Created_On\""),
        ("Order_Date", "\"Order_Date\""),
        ("ID", "\"ID\""),
        ("Id", "\"Id\""),
        ("Tenant", "\"Tenant\""),
        ("Order Date", "\"Order Date\""),
        ("order date", "\"order date\""),
        ("ORDER DATE", "\"ORDER DATE\""),
        ("Order Date2", "\"Order Date2\""),
        ("Order Date_", "\"Order Date_\""),
        (" lead", "\" lead\""),
        ("trail ", "\"trail \""),
        ("two  spaces", "\"two  spaces\""),
        ("tab\there", "\"tab\there\""),
        ("order", "\"order\""),
        ("user", "\"user\""),
        ("select", "\"select\""),
        ("table", "\"table\""),
        ("group", "\"group\""),
        ("between", "\"between\""),
        ("end", "\"end\""),
        ("all", "\"all\""),
        ("check", "\"check\""),
        ("int", "\"int\""),
        ("1st", "\"1st\""),
        ("2024_total", "\"2024_total\""),
        ("3", "\"3\""),
        ("a\"b", "\"a\"\"b\""),
        ("\"open", "\"\"\"open\""),
        ("close\"", "\"close\"\"\""),
        ("x\"\"y", "\"x\"\"\"\"y\""),
        ("\"", "\"\"\"\""),
        ("it's", "\"it's\""),
        ("don't \"stop\"", "\"don't \"\"stop\"\"\""),
        ("a.b", "\"a.b\""),
        ("a-b", "\"a-b\""),
        ("a;b", "\"a;b\""),
        ("a(b)", "\"a(b)\""),
        ("a,b", "\"a,b\""),
        ("x), (SELECT 1", "\"x), (SELECT 1\""),
        ("a$b", "\"a$b\""),
        ("$dollar", "\"$dollar\""),
        ("a\\b", "\"a\\b\""),
        ("a/b", "\"a/b\""),
        ("a--b", "\"a--b\""),
        ("\u{fc}n\u{ef}", "\"\u{fc}n\u{ef}\""),
        ("\u{6f22}\u{5b57}", "\"\u{6f22}\u{5b57}\""),
        ("\u{3a9}mega", "\"\u{3a9}mega\""),
        ("\u{df}eta", "\"\u{df}eta\""),
        ("\u{130}stanbul", "\"\u{130}stanbul\""),
        ("\u{1c5}x", "\"\u{1c5}x\""),
        (
            "mixed \u{3a9}\u{e9}\u{6f22} \"q\" long name 0123456789 abcdef",
            "\"mixed \u{3a9}\u{e9}\u{6f22} \"\"q\"\" long name 0123456789 abcdef\"",
        ),
    ];

    /// The name wrapped in `"` with each embedded `"` doubled.
    fn wrapped_in_quotes(column: &str) -> String {
        format!("\"{}\"", column.replace('"', "\"\""))
    }

    #[test]
    fn partition_key_spellings_match_the_captured_postgres_output_and_never_collide() {
        let mut owner_of_spelling = std::collections::HashMap::new();
        for (column, canonical) in PARTITION_KEY_SPELLINGS {
            assert!(
                canonical == column || canonical == wrapped_in_quotes(column),
                "{column:?} printed as {canonical:?}"
            );
            for spelling in [
                column.to_owned(),
                wrapped_in_quotes(column),
                canonical.into(),
            ] {
                let owner = owner_of_spelling.entry(spelling.clone()).or_insert(column);
                assert_eq!(*owner, column, "{spelling:?} is a spelling of two names");
            }
        }
        let needing_quotes = PARTITION_KEY_SPELLINGS
            .iter()
            .filter(|(column, canonical)| column != canonical)
            .count();
        assert_eq!(needing_quotes, 55);
    }

    #[derive(Clone, Copy, Debug)]
    enum KeySpelling {
        /// The name as the editor and rename write it.
        Raw,
        /// The name wrapped in `"`, even when PostgreSQL leaves it bare.
        AlwaysQuoted,
        /// The `pg_get_partkeydef` text captured from PostgreSQL.
        Canonical,
    }

    const KEY_SPELLINGS: [KeySpelling; 3] = [
        KeySpelling::Raw,
        KeySpelling::AlwaysQuoted,
        KeySpelling::Canonical,
    ];

    #[derive(Clone, Copy, Debug)]
    enum KeyLayout {
        Sole,
        First,
        Middle,
        Last,
    }

    const KEY_LAYOUTS: [KeyLayout; 4] = [
        KeyLayout::Sole,
        KeyLayout::First,
        KeyLayout::Middle,
        KeyLayout::Last,
    ];

    #[derive(Clone, Copy, Debug)]
    enum DeleteSite {
        /// Delete the column of the partitioned parent `sales.orders`.
        ParentColumn,
        /// Delete the column of the sub-partitioned partition
        /// `sales.orders_p`.
        PartitionColumn,
        /// Delete a constraint of `sales.orders` that is named like the
        /// column, which must leave the key alone.
        ParentConstraint,
    }

    const DELETE_SITES: [DeleteSite; 3] = [
        DeleteSite::ParentColumn,
        DeleteSite::PartitionColumn,
        DeleteSite::ParentConstraint,
    ];

    struct KeyCase {
        column: &'static str,
        entry: String,
        layout: KeyLayout,
        site: DeleteSite,
        /// The two other key columns as `(column name, key entry)`.
        others: [(String, String); 2],
    }

    impl KeyCase {
        fn context(&self) -> String {
            format!(
                "{:?} entry {:?} {:?} {:?} others {:?}",
                self.column, self.entry, self.layout, self.site, self.others
            )
        }

        fn key(&self) -> Vec<String> {
            let (entry, x, y) = (
                self.entry.clone(),
                self.others[0].1.clone(),
                self.others[1].1.clone(),
            );
            match self.layout {
                KeyLayout::Sole => vec![entry],
                KeyLayout::First => vec![entry, x, y],
                KeyLayout::Middle => vec![x, entry, y],
                KeyLayout::Last => vec![x, y, entry],
            }
        }

        /// The key with exactly the entry built from the deleted column
        /// removed.
        fn key_without_entry(&self) -> Vec<String> {
            let others = [self.others[0].1.clone(), self.others[1].1.clone()];
            match self.layout {
                KeyLayout::Sole => Vec::new(),
                _ => others.to_vec(),
            }
        }
    }

    fn keyed_table(
        table_id: &str,
        table_name: &str,
        membership: Option<PartitionMembership>,
        case: &KeyCase,
        key: Vec<String>,
        with_column: bool,
        with_constraint: bool,
    ) -> Table {
        use crate::model::CheckConstraintDetails;
        let strategy = if membership.is_some() {
            PartitionStrategy::List
        } else {
            PartitionStrategy::Range
        };
        let mut columns = Vec::new();
        if with_column {
            columns.push(simple_column(&format!("{table_id}_c_target"), case.column));
        }
        for (index, (other, _)) in case.others.iter().enumerate() {
            columns.push(simple_column(&format!("{table_id}_c_other{index}"), other));
        }
        let constraints = if with_constraint {
            vec![Constraint::new(
                id(&format!("{table_id}_con_target")),
                name(case.column),
                ConstraintKind::Check(CheckConstraintDetails::new("true", false, false).unwrap()),
            )]
        } else {
            Vec::new()
        };
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            columns,
            constraints,
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            Some(Partitioning::new(strategy, key)),
            membership,
        )
    }

    /// `archive.orders` and `sales.orders` (a partitioned parent) with the
    /// sub-partitioned partition `sales.orders_p`, all keyed by the case's
    /// key. `after` is the model the one delete of the case must produce:
    /// the targeted table loses the column (or the constraint) and, for a
    /// column, exactly the entry built from it.
    fn key_world(case: &KeyCase, after: bool) -> Vec<SchemaModel> {
        let full = case.key();
        let cut = case.key_without_entry();
        let parent_deleted = after && matches!(case.site, DeleteSite::ParentColumn);
        let partition_deleted = after && matches!(case.site, DeleteSite::PartitionColumn);
        let membership = Some(PartitionMembership::new(
            Reference::new("sales.orders", false).unwrap(),
            "FOR VALUES IN (1)",
            false,
        ));
        let archive = schema_with_tables(
            "sch_archive",
            "archive",
            vec![keyed_table(
                "tbl_archive_orders",
                "orders",
                None,
                case,
                full.clone(),
                true,
                false,
            )],
        );
        let sales = schema_with_tables(
            "sch_sales",
            "sales",
            vec![
                keyed_table(
                    "tbl_orders",
                    "orders",
                    None,
                    case,
                    if parent_deleted {
                        cut.clone()
                    } else {
                        full.clone()
                    },
                    !parent_deleted,
                    matches!(case.site, DeleteSite::ParentConstraint) && !after,
                ),
                keyed_table(
                    "tbl_orders_p",
                    "orders_p",
                    membership,
                    case,
                    if partition_deleted { cut } else { full },
                    !partition_deleted,
                    false,
                ),
            ],
        );
        vec![archive, sales]
    }

    /// Delete through `apply` and compare with the independently built
    /// expected model: only the targeted table changes, the key loses
    /// exactly the entry built from the deleted column, the strategy and
    /// every other field are untouched, the result writes and loads, undo
    /// and redo are exact, and `analyze` discloses what `cascade` removes.
    fn drive_partition_key_delete(case: &KeyCase) {
        let context = case.context();
        let original = key_world(case, false);
        let expected = key_world(case, true);
        let (table, kind) = match case.site {
            DeleteSite::ParentColumn => ("orders", EntityKind::Column),
            DeleteSite::PartitionColumn => ("orders_p", EntityKind::Column),
            DeleteSite::ParentConstraint => ("orders", EntityKind::Constraint),
        };
        let target =
            EntityRef::with_parent_table(name("sales"), name(table), name(case.column), kind)
                .unwrap();

        let report = analyze(&original, &target);
        assert!(report.dependents().is_empty(), "{context}");
        let mut cascaded = original.clone();
        assert_eq!(
            cascade(&mut cascaded, &target),
            vec![target.clone()],
            "{context}"
        );
        assert_eq!(cascaded, expected, "{context}");

        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap_or_else(|error| panic!("{context}: {error:?}"));
        assert_eq!(service.schemas(), expected, "{context}");
        if let Err(error) = write_then_load(service.schemas()) {
            panic!("{context}: {error}");
        }
        assert!(service.undo(), "{context}");
        assert_eq!(service.schemas(), original, "{context}");
        assert!(service.redo(), "{context}");
        assert_eq!(service.schemas(), expected, "{context}");
    }

    /// Write the model as a project and read it back through the project
    /// reader, so every cross-reference rule of the loader is exercised.
    fn write_then_load(schemas: &[SchemaModel]) -> Result<(), String> {
        let layout = crate::layout::LayoutSnapshot::new();
        let file_set = crate::project::write_project(&crate::project::ProjectWriteInput::new(
            schemas,
            &[],
            &layout,
        ))
        .map_err(|error| format!("write_project refused the model: {error}"))?;
        let manifest: serde_json::Value =
            serde_json::from_str(file_set.manifest()).map_err(|error| error.to_string())?;
        let layout_value: serde_json::Value =
            serde_json::from_str(file_set.layout()).map_err(|error| error.to_string())?;
        let mut schema_files = std::collections::HashMap::new();
        for file in file_set.schemas() {
            let value: serde_json::Value =
                serde_json::from_str(file.contents()).map_err(|error| error.to_string())?;
            schema_files.insert(file.path().to_string(), value);
        }
        crate::project::load_project(manifest, &schema_files, layout_value)
            .map(|_| ())
            .map_err(|error| format!("load_project refused the saved model: {error}"))
    }

    /// Every name x spelling of the key entry x layout x (padding or
    /// decoys) x delete site. The decoys are the two corpus neighbors of the
    /// name (case variants, suffix namesakes) in their PostgreSQL spelling,
    /// the second inside an expression entry, so a different column's
    /// spelling sits beside the entry under test.
    fn partition_key_cases() -> Vec<KeyCase> {
        let count = PARTITION_KEY_SPELLINGS.len();
        let mut cases = Vec::new();
        for (index, (column, canonical)) in PARTITION_KEY_SPELLINGS.iter().enumerate() {
            for spelling in KEY_SPELLINGS {
                let entry = match spelling {
                    KeySpelling::Raw => (*column).to_owned(),
                    KeySpelling::AlwaysQuoted => wrapped_in_quotes(column),
                    KeySpelling::Canonical => (*canonical).to_owned(),
                };
                for layout in KEY_LAYOUTS {
                    for decoys in [false, true] {
                        for site in DELETE_SITES {
                            let others = if decoys {
                                let (next, next_canonical) =
                                    PARTITION_KEY_SPELLINGS[(index + 1) % count];
                                let (previous, previous_canonical) =
                                    PARTITION_KEY_SPELLINGS[(index + count - 1) % count];
                                [
                                    (next.to_owned(), next_canonical.to_owned()),
                                    (
                                        previous.to_owned(),
                                        format!("date_trunc('day'::text, {previous_canonical})"),
                                    ),
                                ]
                            } else {
                                [
                                    ("pad_a".to_owned(), "pad_a".to_owned()),
                                    ("pad_b".to_owned(), "pad_b".to_owned()),
                                ]
                            };
                            cases.push(KeyCase {
                                column,
                                entry: entry.clone(),
                                layout,
                                site,
                                others,
                            });
                        }
                    }
                }
            }
        }
        cases
    }

    #[test]
    fn partition_key_delete_strips_exactly_the_deleted_columns_entry_over_the_driven_range() {
        let cases = partition_key_cases();
        assert_eq!(
            cases.len(),
            PARTITION_KEY_SPELLINGS.len()
                * KEY_SPELLINGS.len()
                * KEY_LAYOUTS.len()
                * 2
                * DELETE_SITES.len()
        );
        assert!(cases.len() >= 1_320, "{} cases", cases.len());
        for case in &cases {
            drive_partition_key_delete(case);
        }
    }

    #[test]
    fn cascade_of_a_function_drops_triggers_that_call_it() {
        let mut schemas = vec![
            SchemaModel::new(
                id("sch_audit"),
                name("audit"),
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![simple_function("fn_log", "log_change")],
                Vec::new(),
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_trigger(
                    "tbl_orders",
                    "orders",
                    "audit.log_change",
                )],
            ),
        ];

        cascade(
            &mut schemas,
            &ref_of("audit", "log_change", EntityKind::Function),
        );

        let audit = schemas
            .iter()
            .find(|schema| schema.name().as_str() == "audit")
            .expect("function's schema stays");
        assert!(object_names(audit.functions(), Function::name).is_empty());
        let orders = table_in(&schemas, "sales", "orders").expect("host table stays");
        assert!(orders.triggers().is_empty());
        assert_eq!(incoming_to(&schemas, "audit.log_change"), 0);
    }

    #[test]
    fn cascade_of_a_sequence_does_not_drop_the_owned_column() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_order_id", "order_id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        cascade(
            &mut schemas,
            &ref_of("sales", "invoice_number_seq", EntityKind::Sequence),
        );

        let sales = schemas
            .iter()
            .find(|schema| schema.name().as_str() == "sales")
            .expect("schema stays");
        assert!(object_names(sales.sequences(), Sequence::name).is_empty());
        let orders = table_in(&schemas, "sales", "orders").expect("owned table stays");
        assert_eq!(
            object_names(orders.columns(), Column::name),
            vec!["order_id"]
        );
    }

    #[test]
    fn cascade_of_a_sequence_detaches_the_owned_columns_nextval_default_and_undo_restores() {
        let order_id = Column::new(
            id("col_order_id"),
            name("order_id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::DefaultExpression(
                "nextval('sales.invoice_number_seq'::regclass)".into(),
            ),
            None,
        );
        let created_at = Column::new(
            id("col_created_at"),
            name("created_at"),
            data_type("timestamp"),
            None,
            false,
            ColumnGenerationRule::DefaultExpression("now()".into()),
            None,
        );
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![order_id, created_at],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let target = ref_of("sales", "invoice_number_seq", EntityKind::Sequence);
        let report = analyze(&schemas, &target);
        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Column);
        assert_eq!(report.dependents()[0].entity().name().as_str(), "order_id");

        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();

        let orders = table_in(service.schemas(), "sales", "orders").expect("owned table stays");
        assert_eq!(
            object_names(orders.columns(), Column::name),
            vec!["order_id", "created_at"]
        );
        let order_id_after = orders
            .columns()
            .iter()
            .find(|column| column.name().as_str() == "order_id")
            .expect("detached column stays");
        assert_eq!(order_id_after.default_expression(), None);
        let created_at_after = orders
            .columns()
            .iter()
            .find(|column| column.name().as_str() == "created_at")
            .expect("unrelated column stays");
        assert_eq!(created_at_after.default_expression(), Some("now()"));

        let after = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), after);
    }

    #[test]
    fn cascade_of_a_sequence_preserves_an_owned_columns_unrelated_default() {
        let order_id = Column::new(
            id("col_order_id"),
            name("order_id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::DefaultExpression("0".into()),
            None,
        );
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence(
                "seq_invoice",
                "invoice_number_seq",
                Some("sales.orders.order_id"),
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table("tbl_orders", "orders", vec![order_id])],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        cascade(
            &mut schemas,
            &ref_of("sales", "invoice_number_seq", EntityKind::Sequence),
        );

        let orders = table_in(&schemas, "sales", "orders").expect("owned table stays");
        let order_id_after = orders
            .columns()
            .iter()
            .find(|column| column.name().as_str() == "order_id")
            .expect("owned column stays");
        assert_eq!(order_id_after.default_expression(), Some("0"));
    }

    #[test]
    fn analyze_lists_the_naming_column_of_an_unowned_sequence() {
        let order_id = Column::new(
            id("col_order_id"),
            name("order_id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::DefaultExpression(
                "nextval('sales.invoice_number_seq'::regclass)".into(),
            ),
            None,
        );
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence("seq_invoice", "invoice_number_seq", None)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table("tbl_orders", "orders", vec![order_id])],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let report = analyze(
            &schemas,
            &ref_of("sales", "invoice_number_seq", EntityKind::Sequence),
        );

        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Column);
        assert_eq!(report.dependents()[0].entity().name().as_str(), "order_id");
        assert_eq!(
            report.dependents()[0]
                .entity()
                .parent_table()
                .map(ObjectName::as_str),
            Some("orders")
        );
    }

    #[test]
    fn cascade_of_an_unowned_sequence_detaches_the_naming_columns_default_and_undo_restores() {
        let order_id = Column::new(
            id("col_order_id"),
            name("order_id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::DefaultExpression(
                "nextval('sales.invoice_number_seq'::regclass)".into(),
            ),
            None,
        );
        let created_at = Column::new(
            id("col_created_at"),
            name("created_at"),
            data_type("timestamp"),
            None,
            false,
            ColumnGenerationRule::DefaultExpression("now()".into()),
            None,
        );
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence("seq_invoice", "invoice_number_seq", None)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![order_id, created_at],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        let target = ref_of("sales", "invoice_number_seq", EntityKind::Sequence);
        let report = analyze(&schemas, &target);
        assert_eq!(report.dependents().len(), 1);
        assert_eq!(
            report.dependents()[0].via(),
            DependencyKind::SequenceDefault
        );
        assert_eq!(report.dependents()[0].entity().kind(), EntityKind::Column);
        assert_eq!(report.dependents()[0].entity().name().as_str(), "order_id");

        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();

        let orders = table_in(service.schemas(), "sales", "orders").expect("table stays");
        assert_eq!(
            object_names(orders.columns(), Column::name),
            vec!["order_id", "created_at"]
        );
        let order_id_after = orders
            .columns()
            .iter()
            .find(|column| column.name().as_str() == "order_id")
            .expect("detached column stays");
        assert_eq!(order_id_after.default_expression(), None);
        let created_at_after = orders
            .columns()
            .iter()
            .find(|column| column.name().as_str() == "created_at")
            .expect("unrelated column stays");
        assert_eq!(created_at_after.default_expression(), Some("now()"));

        let after = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), after);
    }

    #[test]
    fn cascade_of_an_unowned_sequence_preserves_an_unrelated_default() {
        let order_id = Column::new(
            id("col_order_id"),
            name("order_id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::DefaultExpression("0".into()),
            None,
        );
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![simple_sequence("seq_invoice", "invoice_number_seq", None)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table("tbl_orders", "orders", vec![order_id])],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        cascade(
            &mut schemas,
            &ref_of("sales", "invoice_number_seq", EntityKind::Sequence),
        );

        let orders = table_in(&schemas, "sales", "orders").expect("table stays");
        let order_id_after = orders
            .columns()
            .iter()
            .find(|column| column.name().as_str() == "order_id")
            .expect("column stays");
        assert_eq!(order_id_after.default_expression(), Some("0"));
    }

    #[test]
    fn cascade_of_a_table_with_an_external_fk_proceeds_without_error() {
        let mut schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![table_with_fk(
                "tbl_orders",
                "orders",
                "con_fk",
                "orders_legacy_fk",
                "other_app.legacy_customers",
                true,
            )],
        )];

        cascade(&mut schemas, &ref_of("sales", "orders", EntityKind::Table));

        assert!(table_in(&schemas, "sales", "orders").is_none());
        assert_eq!(schemas.len(), 1);
    }

    #[test]
    fn cascade_of_a_schema_removes_the_schema_and_cross_schema_dependents() {
        let mut schemas = vec![
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            SchemaModel::new(
                id("sch_hr"),
                name("hr"),
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![table_with_fk(
                    "tbl_departments",
                    "departments",
                    "con_fk",
                    "departments_orders_fk",
                    "sales.orders",
                    false,
                )],
                vec![simple_view("view_from_hr", "order_summary", "sales.orders")],
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ),
        ];

        cascade(&mut schemas, &EntityRef::for_schema(name("sales")));

        assert!(
            schemas
                .iter()
                .all(|schema| schema.name().as_str() != "sales")
        );
        let hr = schemas
            .iter()
            .find(|schema| schema.name().as_str() == "hr")
            .expect("other schema stays");
        let departments = table_in(&schemas, "hr", "departments").expect("host table stays");
        assert!(!constraint_names(departments).contains(&"departments_orders_fk"));
        assert!(!object_names(hr.views(), View::name).contains(&"order_summary"));
        assert_eq!(incoming_to(&schemas, "sales.orders"), 0);
    }

    #[test]
    fn cascade_walks_transitive_view_dependents() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![
                simple_view("view_totals", "order_totals", "sales.orders"),
                simple_view("view_plus", "order_totals_plus", "sales.order_totals"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];

        cascade(&mut schemas, &ref_of("sales", "orders", EntityKind::Table));

        let sales = schemas
            .iter()
            .find(|schema| schema.name().as_str() == "sales")
            .expect("schema stays");
        assert!(table_in(&schemas, "sales", "orders").is_none());
        assert!(object_names(sales.views(), View::name).is_empty());
        assert_eq!(incoming_to(&schemas, "sales.orders"), 0);
        assert_eq!(incoming_to(&schemas, "sales.order_totals"), 0);
    }

    /// F06 regression (`plans/plan-readiness-fixes-code-quality.md` step
    /// 6): a re-verification pass deleted `sales.orders` in a three-deep
    /// view chain (`v_one` depends on `orders`, `v_two` on `v_one`,
    /// `v_three` on `v_two`) and found the confirmation dialog — backed
    /// by a single `analyze` call — named only `v_one`, while the
    /// mutation it confirmed went on to destroy `v_one`, `v_two`, and
    /// `v_three`. `analyze` must disclose the same transitive closure
    /// `cascade` removes, undo must restore all of it, and the disclosed
    /// set never includes the deletion target itself.
    #[test]
    fn analyze_discloses_the_same_transitive_closure_cascade_removes_and_undo_restores_it() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![
                simple_view("view_one", "v_one", "sales.orders"),
                simple_view("view_two", "v_two", "sales.v_one"),
                simple_view("view_three", "v_three", "sales.v_two"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let target = ref_of("sales", "orders", EntityKind::Table);

        let report = analyze(&schemas, &target);
        let mut disclosed: Vec<&str> = report
            .dependents()
            .iter()
            .map(|dependent| dependent.entity().name().as_str())
            .collect();
        disclosed.sort_unstable();
        assert_eq!(
            disclosed,
            ["v_one", "v_three", "v_two"],
            "the dialog must disclose the whole transitive chain cascade will remove, not just \
             the one view directly on the target"
        );
        assert!(
            report
                .dependents()
                .iter()
                .all(|dependent| dependent.entity().name().as_str() != "orders"),
            "the target itself is never its own dependent"
        );

        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&crate::editing::EditOperation::Delete(target))
            .unwrap();
        assert!(service.schemas()[0].views().is_empty());
        assert!(service.schemas()[0].tables().is_empty());

        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
    }

    /// F06 regression: a constraint and a table sharing a name in the
    /// same schema — legal PostgreSQL, distinct catalogs — must not
    /// route through the same graph lookup key. Before this fix,
    /// `target_lookup_keys`'s catch-all built a delete target's lookup
    /// key from schema+name alone, so a constraint named the same as an
    /// unrelated table aliased onto that table's own incoming/outgoing
    /// edges: deleting the constraint disclosed (and would have cascaded
    /// into) an FK that actually targets the unrelated table.
    #[test]
    fn deleting_a_constraint_does_not_collide_with_a_same_named_relation_in_the_schema() {
        use crate::model::CheckConstraintDetails;

        let name_collision = Constraint::new(
            id("con_widget_check"),
            name("widget"),
            ConstraintKind::Check(CheckConstraintDetails::new("id > 0", false, false).unwrap()),
        );
        let other = Table::new(
            id("tbl_other"),
            name("other"),
            None,
            false,
            vec![simple_column("col_id", "id")],
            vec![name_collision],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let widget = simple_table("tbl_widget", "widget", vec![simple_column("col_id", "id")]);
        let mut schemas = vec![
            schema_with_tables("sch_sales", "sales", vec![widget, other]),
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![table_with_fk(
                    "tbl_orders",
                    "orders",
                    "con_fk",
                    "orders_widget_fk",
                    "sales.widget",
                    false,
                )],
            ),
        ];
        let target = EntityRef::with_parent_table(
            name("sales"),
            name("other"),
            name("widget"),
            EntityKind::Constraint,
        )
        .unwrap();

        let report = analyze(&schemas, &target);
        assert!(
            report.dependents().is_empty(),
            "a constraint sharing a name with an unrelated table must not inherit that \
             table's incoming references: {:?}",
            report.dependents()
        );

        cascade(&mut schemas, &target);
        let orders = table_in(&schemas, "hr", "orders").expect("unrelated table stays");
        assert!(constraint_names(orders).contains(&"orders_widget_fk"));
        assert!(table_in(&schemas, "sales", "widget").is_some());
        let other = table_in(&schemas, "sales", "other").expect("host table stays");
        assert!(!constraint_names(other).contains(&"widget"));
    }

    #[test]
    fn cascade_does_not_mutate_when_the_target_is_missing() {
        let mut schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
        )];
        let before = schemas.clone();

        cascade(
            &mut schemas,
            &ref_of("sales", "missing_table", EntityKind::Table),
        );
        assert_eq!(schemas, before);

        cascade(&mut schemas, &EntityRef::for_schema(name("missing_schema")));
        assert_eq!(schemas, before);
    }

    #[test]
    fn cascade_of_an_overloaded_function_is_a_no_op() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_audit"),
            name("audit"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_function("fn_add_int", "add"),
                simple_function_with_arg("fn_add_text", "add", "text"),
            ],
            Vec::new(),
        )];
        let before = schemas.clone();

        cascade(&mut schemas, &ref_of("audit", "add", EntityKind::Function));

        assert_eq!(schemas, before);
        assert_eq!(schemas[0].functions().len(), 2);
    }

    #[test]
    fn cascade_of_an_overloaded_procedure_is_a_no_op() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_audit"),
            name("audit"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                Procedure::new(
                    id("proc_run_int"),
                    name("run_job"),
                    vec![Argument::new(
                        None,
                        data_type("integer"),
                        ArgumentMode::In,
                        None,
                    )],
                    Language::new("sql").unwrap(),
                    RoutineSecurity::Invoker,
                    Vec::new(),
                    SourceCode::new("SELECT 1").unwrap(),
                    None,
                ),
                Procedure::new(
                    id("proc_run_text"),
                    name("run_job"),
                    vec![Argument::new(
                        None,
                        data_type("text"),
                        ArgumentMode::In,
                        None,
                    )],
                    Language::new("sql").unwrap(),
                    RoutineSecurity::Invoker,
                    Vec::new(),
                    SourceCode::new("SELECT 1").unwrap(),
                    None,
                ),
            ],
        )];
        let before = schemas.clone();

        cascade(
            &mut schemas,
            &ref_of("audit", "run_job", EntityKind::Procedure),
        );

        assert_eq!(schemas, before);
        assert_eq!(schemas[0].procedures().len(), 2);
    }

    #[test]
    fn cascade_of_an_extension_is_a_no_op() {
        let mut schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
        )];
        let before = schemas.clone();

        cascade(
            &mut schemas,
            &ref_of("public", "pgcrypto", EntityKind::Extension),
        );

        assert_eq!(schemas, before);
    }

    #[test]
    fn cascade_leaves_no_dangling_graph_edges() {
        let mut schemas = vec![
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![simple_table(
                    "tbl_employees",
                    "employees",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            SchemaModel::new(
                id("sch_sales"),
                name("sales"),
                None,
                vec![simple_sequence(
                    "seq_invoice",
                    "invoice_number_seq",
                    Some("sales.orders.id"),
                )],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![
                    table_with_fk(
                        "tbl_orders",
                        "orders",
                        "con_fk",
                        "orders_employees_fk",
                        "hr.employees",
                        false,
                    ),
                    partition_table("tbl_orders_p0", "orders_p0", "sales.orders"),
                ],
                vec![
                    simple_view("view_totals", "order_totals", "sales.orders"),
                    simple_view("view_plus", "order_totals_plus", "sales.order_totals"),
                ],
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ),
        ];

        cascade(&mut schemas, &ref_of("hr", "employees", EntityKind::Table));

        assert!(table_in(&schemas, "hr", "employees").is_none());
        assert_eq!(incoming_to(&schemas, "hr.employees"), 0);
        let leftover = table_in(&schemas, "sales", "orders").expect("orders stays");
        assert!(!constraint_names(leftover).contains(&"orders_employees_fk"));

        cascade(&mut schemas, &ref_of("sales", "orders", EntityKind::Table));

        let graph = cross_reference_graph(&schemas);
        assert!(graph.references_to("sales.orders").is_empty());
        assert!(graph.references_to("sales.orders.id").is_empty());
        assert!(graph.references_to("sales.order_totals").is_empty());
        assert!(table_in(&schemas, "sales", "orders").is_none());
        assert!(table_in(&schemas, "sales", "orders_p0").is_none());
        let sales = schemas
            .iter()
            .find(|schema| schema.name().as_str() == "sales")
            .expect("sales stays");
        assert!(sales.views().is_empty());
        assert!(sales.sequences().is_empty());
    }
}
