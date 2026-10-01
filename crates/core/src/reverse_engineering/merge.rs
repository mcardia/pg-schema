//! [`merge_schemas`]: the merge service — spec.md's Identity-preserving
//! merge on re-import functional requirement, made concrete
//! (`specs/reverse-engineering/tasks.md` task 8). Reconciles a freshly
//! assembled import (one or more [`crate::model::SchemaModel`]s, exactly
//! as `reverse_engineering::orchestrator`'s assembly step already builds
//! them, task 7) against whatever model an earlier import already
//! produced, so that every entity surviving the re-import keeps the same
//! [`crate::model::EntityId`] it had before — "surviving objects keep
//! stable identity so saved layout data stays attachable" (spec.md) —
//! while a genuinely new entity keeps the fresh id assembly already
//! minted for it, and an entity that no longer appears is simply absent
//! from the result.
//!
//! ## Matching key: qualified name — the only identity signal this task
//! can actually reach (`Function`/`Procedure` excepted — see Routine
//! overload identity below)
//!
//! spec.md's own exception names the intended mechanism: "treated as
//! drop + add unless identity can be established (e.g., same OID)."
//! Nothing built by this codebase so far — [`crate::model`]'s own entity
//! types (tasks 2-5), [`super::introspector::ExtractedSchema`] (task 6),
//! or [`crate::model::SchemaModel`] itself (task 7) — carries a raw
//! PostgreSQL catalog OID anywhere, and no `adapter-pg` implementation
//! exists yet (`specs/reverse-engineering/tasks.md` tasks 9-16) to
//! populate one. This module was built two ways to close that gap and
//! one way to leave it open for later; the one it takes, and why, is
//! recorded here rather than assumed.
//!
//! **Decision: this module matches purely by qualified name (a schema's
//! own name; an entity's own name, scoped under its owning schema, table,
//! or materialized view) — it adds no raw-OID field anywhere in the
//! extraction or model shapes.** (`Function`/`Procedure` are the one
//! exception to "name alone": PostgreSQL allows routine overloading, so
//! their matching key also folds in the argument-type signature — see
//! Routine overload identity below. Every other kind is genuinely
//! name-unique within its own list, so name alone stays sufficient for
//! them.) Three reasons, together, for qualified name (over a raw OID) as
//! the matching signal in the first place:
//!
//! 1. **There is no persisted shape to compare a raw OID against, even in
//!    the finished product.** model-files.md's own Identity section is
//!    explicit that it "fixes only that the [`id`] field exists ... the
//!    algorithm ... is the merge service's concern" — the *persisted*
//!    model file this module's own `previous` parameter is eventually
//!    loaded from (`specs/project-save-load/`, not yet built) carries no
//!    raw OID field at all, by that document's own deliberate choice. A
//!    `previous` entity's only durable identity signal, once
//!    round-tripped through a save/load cycle, is the `id` a *prior*
//!    merge already minted for it and its own current fields (its name
//!    included) — never a raw OID recovered from the file. Whatever this
//!    task built to compare a raw OID against the *previous* side would
//!    have nothing on that side to compare against, today or later.
//! 2. **"OID-anchored" reads as a minting strategy, not a second
//!    comparison step, and it composes with what this module already
//!    does.** Given (1), "OID-anchored where PostgreSQL provides one" is
//!    best read as describing how a *future* task mints a fresh entity's
//!    `id` once a real introspector supplies a raw OID —
//!    `"tbl_<oid>"`-shaped instead of today's name-derived
//!    `"tbl_<name>"` (`reverse_engineering::orchestrator::fresh_schema_id`)
//!    — so that re-importing the *same* underlying object (same OID, any
//!    name) mints the identical id a prior run already minted and saved.
//!    This module's own name-based matching below still finds that
//!    entity then, a rename included, without this module changing at
//!    all: only the id-minting call site needs a real OID to anchor on
//!    (today, `fresh_schema_id`; tomorrow, likely one such call per
//!    entity kind, once `adapter-pg` exists to feed it one).
//! 3. **Nothing exists yet to populate a raw-OID field, and its shape is
//!    `adapter-pg`'s call, not this task's.** Unlike task 5's
//!    `Reference`/task 6's warning types — built ahead of their eventual
//!    producers but immediately exercised by this crate's own tests and
//!    consumers, since task 7's assembly logic runs the exact code path a
//!    live adapter will — a raw-OID field on
//!    [`super::introspector::ExtractedSchema`] would have no consumer
//!    this task can honestly exercise: this module's own matching would
//!    only ever see `None` for it, in every test, until `adapter-pg`
//!    (tasks 9-16) exists to populate it — and that task has not yet
//!    decided whether it wants one OID per entity, a side-channel map, or
//!    something else. Adding the field now would be a guess at a shape a
//!    future task is free to reject, not a seam that task can actually
//!    build against (YAGNI).
//!
//! **Consequence, and why it is not a gap:** with only qualified-name
//! matching available, this module cannot distinguish "the same object,
//! renamed" from "an unrelated drop and an unrelated add" — which is
//! exactly spec.md's *default* rule for a rename ("treated as drop +
//! add") applied honestly, not worked around. See Renames below for how
//! the exception's "ambiguity reported as a notice" clause is honored
//! without inventing a name-similarity heuristic spec.md never asked for.
//!
//! This is an implementation-shape decision within an already-authorized
//! architecture — plan.md's own technical approach already names "a
//! merge service reconciles them ... using stable identities
//! (OID-anchored where possible)", and model-files.md's Identity section
//! already assigns the minting algorithm to this task — not a new
//! architectural decision an ADR would need to back.
//!
//! ## Renames: drop + add, and the vanished side gets a notice
//!
//! spec.md's exception: "Object renamed in the database: treated as
//! drop + add unless identity can be established (e.g., same OID);
//! ambiguity reported as a notice." Given the matching key above, every
//! rename *is* a drop + add — the renamed object's `previous` entry finds no
//! qualified-name match in `new` (its own name changed), and the new name
//! finds no match in `previous` (this is the first time this exact name
//! has appeared) — with zero special-casing needed to produce that
//! outcome. What this module adds *for* the exception's "ambiguity
//! reported as a notice" clause is [`MergeNotice`]: one entry for every
//! `previous` entity whose qualified name has no counterpart anywhere in
//! `new`. This module never guesses that a given disappearance and a
//! given appearance are "the same" rename — pairing them would need a
//! second signal (structural similarity, an OID) this task does not
//! have — so it reports the vanished side plainly instead of silently
//! resolving the ambiguity itself, leaving the judgment call to whoever
//! reads the notice (a human, or a later task). A newly appearing name
//! gets no notice of its own: from this module's own vantage, "a name
//! that did not exist before" is the unremarkable, expected shape of
//! *every* first import, and stays unremarkable on a re-import too.
//!
//! ## Routine overload identity: name alone is not unique for
//! `Function`/`Procedure`
//!
//! Every other kind this module reconciles is genuinely name-unique
//! within its own list — PostgreSQL itself enforces it (two columns in
//! one table, two constraints on one table, two indexes/triggers/policies
//! on one table, two tables/views/types/sequences in one schema — every
//! one of those has its own catalog-level uniqueness constraint on the
//! name alone). `pg_proc` does not: a schema can hold any number of
//! functions (or procedures) sharing a name, so long as their argument
//! signatures differ — ordinary, legal overloading. Matching purely by
//! name for these two kinds would let `reconcile_list`'s
//! `previous_by_key` map collapse distinct overloads onto one key, and
//! every `new` overload sharing that name would then match the same
//! stale `previous` entry — two distinct routines ending up with the
//! identical [`crate::model::EntityId`] after merge (cascade finding F1
//! against an earlier version of this module). [`routine_signature_key`]
//! closes that gap: `Function`/`Procedure` key on name plus their
//! IN/INOUT/VARIADIC argument types, approximating PostgreSQL's own
//! overload-identity rule (that function's own docs elaborate the
//! approximation and why it is close enough for merge-identity purposes
//! without replicating full overload resolution).
//!
//! ## Full depth, not just tables — model-files.md's own words
//!
//! Every one of the fifteen entity kinds this module reconciles
//! ([`MergeEntityKind`]) carries its own [`crate::model::EntityId`] and
//! gets the identical treatment, all the way down to a table's own
//! columns, constraints, indexes, triggers, and RLS policies, and a
//! materialized view's own indexes — not merely the kinds diagram-layout
//! independently positions on the canvas. model-files.md's own Identity
//! section is explicit about why: "a renamed column or an added check
//! constraint is still a re-import identity question even though neither
//! is ever dragged on the canvas."
//!
//! ## No setter — every merged copy is rebuilt through its own public
//! constructor
//!
//! This module never adds an `id`-setter to any [`crate::model`] type.
//! `reverse_engineering::orchestrator`'s own docs already name this
//! codebase's established rule for its own, structurally identical
//! problem (producing a corrected copy of an already-built, immutable
//! value): build the copy from the type's own public constructor and
//! accessors, never a bespoke setter. Every `merge_*` function below
//! follows the same recipe the shared entity rebuild
//! (`model::reference_rewrite`'s `rewrite_*` functions, which
//! `orchestrator` drives) does — swap one field (here, always `id`), clone every other field
//! straight off the caller-supplied, freshly assembled value.
//!
//! ## First import: `previous` is empty, nothing to reconcile
//!
//! [`merge_schemas`] takes `previous: &[SchemaModel]` rather than
//! `Option<&[SchemaModel]>` — an empty slice already says everything "no
//! previous model" needs to: every `new` entity finds no match at every
//! level, keeps its own freshly assembled id unchanged, and no notice is
//! produced anywhere. This is exactly
//! `reverse_engineering::orchestrator`'s own first-import behavior
//! (`fresh_schema_id`'s own docs: "task 8 supersedes this call outright
//! once it has an existing model ... to reconcile against") — with an
//! empty `previous` there is nothing to reconcile against, and this
//! module's own behavior collapses to a pass-through, matching what task
//! 7 already does on its own.
//!
//! ## This task's own documented seam: no caller yet
//!
//! [`merge_schemas`] has no production caller yet — `orchestrator`'s
//! assembly step still mints every schema's id via `fresh_schema_id`
//! unconditionally (that function's own docs: "task 8 supersedes this
//! call outright once it has an existing model ... to reconcile
//! against"). Wiring this module into the live import path, against a
//! `previous` model that `specs/project-save-load/` will eventually load
//! from disk, is that later task's job, not this one's — mirroring how
//! `fresh_schema_id` itself was built ahead of this module, its own
//! eventual consumer.

use crate::model::{
    Argument, ArgumentMode, Column, CompositeType, Constraint, ConstraintTriggerDetails,
    Deferrability, DomainType, EntityId, EnumType, Function, Index, MaterializedView, Procedure,
    RlsPolicy, SchemaModel, Sequence, Table, Trigger, View,
};
use std::collections::{HashMap, HashSet};

/// Which of the fifteen [`crate::model`] entity kinds carrying their own
/// [`EntityId`] a [`MergeNotice`] concerns (module docs above: Full
/// depth, not just tables). Ordered the way `docs/reference/model-files.md`'s
/// Per-schema model file lists its own top-level arrays, with each
/// table-nested kind placed directly after [`MergeEntityKind::Table`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeEntityKind {
    Schema,
    Sequence,
    EnumType,
    DomainType,
    CompositeType,
    Table,
    Column,
    Constraint,
    Index,
    Trigger,
    RlsPolicy,
    View,
    MaterializedView,
    Function,
    Procedure,
}

/// spec.md's rename exception, made concrete: "ambiguity reported as a
/// notice" (module docs above: Renames). One entry per entity present in
/// `previous` with no qualified-name counterpart anywhere in `new` — this
/// module cannot tell whether it was genuinely dropped or renamed beyond
/// what qualified-name matching can recognize, so it reports the fact
/// plainly rather than guessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeNotice {
    path: String,
    kind: MergeEntityKind,
}

impl MergeNotice {
    fn new(path: String, kind: MergeEntityKind) -> Self {
        Self { path, kind }
    }

    /// The vanished entity's own dotted path — its qualified name, scoped
    /// under its owning schema/table/materialized view exactly the way
    /// [`child_path`] builds it (e.g. `sales.orders` for a table,
    /// `sales.orders.customer_id` for one of its columns).
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Which entity kind the vanished entity was.
    pub fn kind(&self) -> MergeEntityKind {
        self.kind
    }
}

/// The result of [`merge_schemas`]: every selected schema, reconciled
/// against whatever `previous` model was given, plus the
/// [`MergeNotice`]s the reconciliation produced.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MergeOutcome {
    schemas: Vec<SchemaModel>,
    notices: Vec<MergeNotice>,
}

impl MergeOutcome {
    pub fn new(schemas: Vec<SchemaModel>, notices: Vec<MergeNotice>) -> Self {
        Self { schemas, notices }
    }

    /// The reconciled schemas, in `new`'s own order.
    pub fn schemas(&self) -> &[SchemaModel] {
        &self.schemas
    }

    /// Every notice the reconciliation produced (module docs above:
    /// Renames), in a deterministic, depth-first order — a schema's own
    /// notice, if any, follows every notice produced while reconciling
    /// its still-present entities.
    pub fn notices(&self) -> &[MergeNotice] {
        &self.notices
    }
}

/// Reconciles `new` — one import's freshly assembled entities of one kind
/// — against `previous`, the same kind's entities from an earlier import,
/// matched by `key_of` (module docs above: qualified name is the identity
/// signal for every kind except `Function`/`Procedure`, matched by name
/// plus argument-type signature instead — see [`routine_signature_key`]).
/// `key_of` returns an owned `String` rather than a borrowed `&str`
/// precisely so a composite key like the routine one can be built inline;
/// every simple, name-only caller pays one extra allocation per item for
/// it, already paid anyway for `new_keys` before this change. Every
/// element of `new` appears in the result, via `merge_one`, alongside a
/// matched `previous` element when `key_of` finds one; every element of
/// `previous` with no counterpart in `new` produces one [`MergeNotice`] at
/// `kind`, under `parent_path` (module docs above: Renames). Used both for
/// "atomic" kinds (`merge_one` only ever swaps `id`) and for kinds that
/// recurse into their own nested arrays (`merge_one` calls this function
/// again, one level deeper).
fn reconcile_list<T>(
    parent_path: &str,
    kind: MergeEntityKind,
    previous: &[T],
    new: Vec<T>,
    key_of: impl Fn(&T) -> String,
    merge_one: impl Fn(T, Option<&T>, &str) -> (T, Vec<MergeNotice>),
) -> (Vec<T>, Vec<MergeNotice>) {
    let previous_by_key: HashMap<String, &T> = previous.iter().map(|p| (key_of(p), p)).collect();
    let new_keys: HashSet<String> = new.iter().map(&key_of).collect();

    let mut merged = Vec::with_capacity(new.len());
    let mut notices = Vec::new();
    for item in new {
        let key = key_of(&item);
        let path = child_path(parent_path, &key);
        let matched = previous_by_key.get(&key).copied();
        let (merged_item, item_notices) = merge_one(item, matched, &path);
        merged.push(merged_item);
        notices.extend(item_notices);
    }

    notices.extend(
        previous
            .iter()
            .filter(|p| !new_keys.contains(&key_of(p)))
            .map(|p| MergeNotice::new(child_path(parent_path, &key_of(p)), kind)),
    );

    (merged, notices)
}

/// The matching key for `Function`/`Procedure` reconciliation: name plus
/// the ordered data types of every IN/INOUT/VARIADIC argument. PostgreSQL
/// allows routine overloading — two routines can legally share a name if
/// their argument signatures differ — which plain name matching (every
/// other [`reconcile_list`] caller) cannot represent; without this,
/// `previous_by_key` collapses two distinct overloads onto one key and
/// every `new` overload sharing that name matches the same stale
/// `previous` entry (cascade finding F1).
///
/// This deliberately approximates, rather than replicates, PostgreSQL's
/// own overload-resolution algorithm — CREATE FUNCTION's own documented
/// rule is closer: "two functions are considered the same if they have
/// the same name and the same input argument types, ignoring OUT
/// parameters, since only the input parameters determine the function's
/// identity for the purpose of overload resolution." This function
/// follows that rule's shape: [`ArgumentMode::Out`] and
/// [`ArgumentMode::Table`] (a `RETURNS TABLE(...)` output column, itself
/// OUT-like — [`ArgumentMode::Table`]'s own docs) are excluded;
/// [`ArgumentMode::In`], [`ArgumentMode::InOut`], and
/// [`ArgumentMode::Variadic`] all participate, in declaration order (order
/// is part of a real PostgreSQL signature). What it does not attempt:
/// resolving a genuinely ambiguous call against implicit casts or
/// defaulted trailing arguments, or reproducing every edge case of
/// PostgreSQL's own resolver — this key only has to keep two distinct
/// overloads from colliding onto one [`EntityId`] during merge, not
/// generate correct overload-resolution DDL (out of scope for this task).
/// A routine with no identity-bearing argument (no arguments at all, or
/// only OUT/`Table`-mode ones) keys on its bare name, unchanged from
/// every other kind's own matching and every existing test's own
/// expectation.
fn routine_signature_key(name: &str, arguments: &[Argument]) -> String {
    let identity_types: Vec<&str> = arguments
        .iter()
        .filter(|argument| {
            matches!(
                argument.mode(),
                ArgumentMode::In | ArgumentMode::InOut | ArgumentMode::Variadic
            )
        })
        .map(|argument| argument.data_type().as_str())
        .collect();

    if identity_types.is_empty() {
        name.to_string()
    } else {
        format!("{name}({})", identity_types.join(", "))
    }
}

/// `parent.key`, or bare `key` when `parent_path` is empty (the schema
/// level itself has no parent to qualify under).
fn child_path(parent_path: &str, key: &str) -> String {
    if parent_path.is_empty() {
        key.to_string()
    } else {
        format!("{parent_path}.{key}")
    }
}

/// The id a merged entity should carry: the matched `previous` entity's
/// own id when one was found, otherwise the freshly assembled entity's
/// own (already-minted) id, unchanged.
fn merged_id(new_id: &EntityId, matched_id: Option<&EntityId>) -> EntityId {
    matched_id.cloned().unwrap_or_else(|| new_id.clone())
}

/// Reconciles `new` against `previous` (module docs above). Every schema
/// [`ExtractedSchema`]-derived `new` entry not matched by name keeps its
/// own freshly assembled id (task 7's `fresh_schema_id`, or a future
/// OID-anchored mint); every matched one carries `previous`'s own id
/// forward, with every nested entity kind reconciled the same way, one
/// level at a time.
///
/// [`ExtractedSchema`]: super::ExtractedSchema
pub fn merge_schemas(previous: &[SchemaModel], new: Vec<SchemaModel>) -> MergeOutcome {
    let (schemas, notices) = reconcile_list(
        "",
        MergeEntityKind::Schema,
        previous,
        new,
        |schema| schema.name().as_str().to_string(),
        merge_schema,
    );
    MergeOutcome::new(schemas, notices)
}

fn merge_schema(
    new_schema: SchemaModel,
    matched: Option<&SchemaModel>,
    path: &str,
) -> (SchemaModel, Vec<MergeNotice>) {
    let Some(prev) = matched else {
        return (new_schema, vec![]);
    };

    let mut notices = Vec::new();
    let (sequences, n) = reconcile_list(
        path,
        MergeEntityKind::Sequence,
        prev.sequences(),
        new_schema.sequences().to_vec(),
        |s| s.name().as_str().to_string(),
        merge_sequence,
    );
    notices.extend(n);
    let (enum_types, n) = reconcile_list(
        path,
        MergeEntityKind::EnumType,
        prev.enum_types(),
        new_schema.enum_types().to_vec(),
        |e| e.name().as_str().to_string(),
        merge_enum_type,
    );
    notices.extend(n);
    let (domain_types, n) = reconcile_list(
        path,
        MergeEntityKind::DomainType,
        prev.domain_types(),
        new_schema.domain_types().to_vec(),
        |d| d.name().as_str().to_string(),
        merge_domain_type,
    );
    notices.extend(n);
    let (composite_types, n) = reconcile_list(
        path,
        MergeEntityKind::CompositeType,
        prev.composite_types(),
        new_schema.composite_types().to_vec(),
        |c| c.name().as_str().to_string(),
        merge_composite_type,
    );
    notices.extend(n);
    let (tables, n) = reconcile_list(
        path,
        MergeEntityKind::Table,
        prev.tables(),
        new_schema.tables().to_vec(),
        |t| t.name().as_str().to_string(),
        merge_table,
    );
    notices.extend(n);
    let (views, n) = reconcile_list(
        path,
        MergeEntityKind::View,
        prev.views(),
        new_schema.views().to_vec(),
        |v| v.name().as_str().to_string(),
        merge_view,
    );
    notices.extend(n);
    let (materialized_views, n) = reconcile_list(
        path,
        MergeEntityKind::MaterializedView,
        prev.materialized_views(),
        new_schema.materialized_views().to_vec(),
        |m| m.name().as_str().to_string(),
        merge_materialized_view,
    );
    notices.extend(n);
    let (functions, n) = reconcile_list(
        path,
        MergeEntityKind::Function,
        prev.functions(),
        new_schema.functions().to_vec(),
        |f| routine_signature_key(f.name().as_str(), f.arguments()),
        merge_function,
    );
    notices.extend(n);
    let (procedures, n) = reconcile_list(
        path,
        MergeEntityKind::Procedure,
        prev.procedures(),
        new_schema.procedures().to_vec(),
        |p| routine_signature_key(p.name().as_str(), p.arguments()),
        merge_procedure,
    );
    notices.extend(n);

    let merged = SchemaModel::new(
        prev.id().clone(),
        new_schema.name().clone(),
        new_schema.comment().map(str::to_string),
        sequences,
        enum_types,
        domain_types,
        composite_types,
        tables,
        views,
        materialized_views,
        functions,
        procedures,
    );
    (merged, notices)
}

fn merge_table(new_table: Table, matched: Option<&Table>, path: &str) -> (Table, Vec<MergeNotice>) {
    let Some(prev) = matched else {
        return (new_table, vec![]);
    };

    let mut notices = Vec::new();
    let (columns, n) = reconcile_list(
        path,
        MergeEntityKind::Column,
        prev.columns(),
        new_table.columns().to_vec(),
        |c| c.name().as_str().to_string(),
        merge_column,
    );
    notices.extend(n);
    let (constraints, n) = reconcile_list(
        path,
        MergeEntityKind::Constraint,
        prev.constraints(),
        new_table.constraints().to_vec(),
        |c| c.name().as_str().to_string(),
        merge_constraint,
    );
    notices.extend(n);
    let (indexes, n) = reconcile_list(
        path,
        MergeEntityKind::Index,
        prev.indexes(),
        new_table.indexes().to_vec(),
        |i| i.name().as_str().to_string(),
        merge_index,
    );
    notices.extend(n);
    let (triggers, n) = reconcile_list(
        path,
        MergeEntityKind::Trigger,
        prev.triggers(),
        new_table.triggers().to_vec(),
        |t| t.name().as_str().to_string(),
        merge_trigger,
    );
    notices.extend(n);
    let (rls_policies, n) = reconcile_list(
        path,
        MergeEntityKind::RlsPolicy,
        prev.rls_policies(),
        new_table.rls_policies().to_vec(),
        |p| p.name().as_str().to_string(),
        merge_rls_policy,
    );
    notices.extend(n);

    let merged = Table::new(
        prev.id().clone(),
        new_table.name().clone(),
        new_table.comment().map(str::to_string),
        new_table.unlogged(),
        columns,
        constraints,
        indexes,
        triggers,
        new_table.row_security(),
        rls_policies,
        new_table.partitioning().cloned(),
        new_table.partition_membership().cloned(),
    );
    (merged, notices)
}

fn merge_materialized_view(
    new_mv: MaterializedView,
    matched: Option<&MaterializedView>,
    path: &str,
) -> (MaterializedView, Vec<MergeNotice>) {
    let Some(prev) = matched else {
        return (new_mv, vec![]);
    };

    let (indexes, notices) = reconcile_list(
        path,
        MergeEntityKind::Index,
        prev.indexes(),
        new_mv.indexes().to_vec(),
        |i| i.name().as_str().to_string(),
        merge_index,
    );

    let merged = MaterializedView::new(
        prev.id().clone(),
        new_mv.name().clone(),
        new_mv.columns().to_vec(),
        new_mv.definition().clone(),
        new_mv.dependencies().to_vec(),
        new_mv.populated(),
        indexes,
        new_mv.comment().map(str::to_string),
    );
    (merged, notices)
}

fn merge_sequence(
    new_seq: Sequence,
    matched: Option<&Sequence>,
    _path: &str,
) -> (Sequence, Vec<MergeNotice>) {
    let merged = Sequence::new(
        merged_id(new_seq.id(), matched.map(Sequence::id)),
        new_seq.name().clone(),
        new_seq.data_type().clone(),
        new_seq.unlogged(),
        new_seq.start_value(),
        new_seq.increment_by(),
        new_seq.min_value(),
        new_seq.max_value(),
        new_seq.cache_size(),
        new_seq.cycle(),
        new_seq.owned_by().cloned(),
        new_seq.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_enum_type(
    new_enum: EnumType,
    matched: Option<&EnumType>,
    _path: &str,
) -> (EnumType, Vec<MergeNotice>) {
    let merged = EnumType::new(
        merged_id(new_enum.id(), matched.map(EnumType::id)),
        new_enum.name().clone(),
        new_enum.values().to_vec(),
        new_enum.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_domain_type(
    new_domain: DomainType,
    matched: Option<&DomainType>,
    _path: &str,
) -> (DomainType, Vec<MergeNotice>) {
    let merged = DomainType::new(
        merged_id(new_domain.id(), matched.map(DomainType::id)),
        new_domain.name().clone(),
        new_domain.base_type().clone(),
        new_domain.collation().map(str::to_string),
        new_domain.not_null(),
        new_domain.default_expression().map(str::to_string),
        new_domain.check_constraints().to_vec(),
        new_domain.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_composite_type(
    new_composite: CompositeType,
    matched: Option<&CompositeType>,
    _path: &str,
) -> (CompositeType, Vec<MergeNotice>) {
    let merged = CompositeType::new(
        merged_id(new_composite.id(), matched.map(CompositeType::id)),
        new_composite.name().clone(),
        new_composite.attributes().to_vec(),
        new_composite.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_view(new_view: View, matched: Option<&View>, _path: &str) -> (View, Vec<MergeNotice>) {
    let merged = View::new(
        merged_id(new_view.id(), matched.map(View::id)),
        new_view.name().clone(),
        new_view.columns().to_vec(),
        new_view.definition().clone(),
        new_view.dependencies().to_vec(),
        new_view.check_option(),
        new_view.security_barrier(),
        new_view.security_invoker(),
        new_view.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_function(
    new_fn: Function,
    matched: Option<&Function>,
    _path: &str,
) -> (Function, Vec<MergeNotice>) {
    let merged = Function::new(
        merged_id(new_fn.id(), matched.map(Function::id)),
        new_fn.name().clone(),
        new_fn.arguments().to_vec(),
        new_fn.return_type().clone(),
        new_fn.returns_set(),
        new_fn.language().clone(),
        new_fn.volatility(),
        new_fn.security(),
        new_fn.config_parameters().to_vec(),
        new_fn.strict(),
        new_fn.parallel_safety(),
        new_fn.leakproof(),
        new_fn.estimated_cost(),
        new_fn.estimated_rows(),
        new_fn.source_code().clone(),
        new_fn.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_procedure(
    new_proc: Procedure,
    matched: Option<&Procedure>,
    _path: &str,
) -> (Procedure, Vec<MergeNotice>) {
    let merged = Procedure::new(
        merged_id(new_proc.id(), matched.map(Procedure::id)),
        new_proc.name().clone(),
        new_proc.arguments().to_vec(),
        new_proc.language().clone(),
        new_proc.security(),
        new_proc.config_parameters().to_vec(),
        new_proc.source_code().clone(),
        new_proc.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_column(
    new_col: Column,
    matched: Option<&Column>,
    _path: &str,
) -> (Column, Vec<MergeNotice>) {
    let merged = Column::new(
        merged_id(new_col.id(), matched.map(Column::id)),
        new_col.name().clone(),
        new_col.data_type().clone(),
        new_col.collation().map(str::to_string),
        new_col.not_null(),
        new_col.generation_rule().clone(),
        new_col.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_constraint(
    new_constraint: Constraint,
    matched: Option<&Constraint>,
    _path: &str,
) -> (Constraint, Vec<MergeNotice>) {
    let merged = Constraint::new(
        merged_id(new_constraint.id(), matched.map(Constraint::id)),
        new_constraint.name().clone(),
        new_constraint.kind().clone(),
    );
    (merged, vec![])
}

fn merge_index(
    new_index: Index,
    matched: Option<&Index>,
    _path: &str,
) -> (Index, Vec<MergeNotice>) {
    let merged = Index::new(
        merged_id(new_index.id(), matched.map(Index::id)),
        new_index.name().clone(),
        new_index.unique(),
        new_index.method().clone(),
        new_index.columns().to_vec(),
        new_index.include().to_vec(),
        new_index.nulls_not_distinct(),
        new_index.predicate().map(str::to_string),
    );
    (merged, vec![])
}

/// Rebuilds `new_trigger`'s [`ConstraintTriggerDetails`] verbatim (no
/// raw accessor exists beyond its own projections — mirrors
/// `model::reference_rewrite`'s trigger rebuild's identical
/// reconstruction, minus the `Reference` correction that rebuild also
/// performs, which this module has no need for).
fn merge_trigger(
    new_trigger: Trigger,
    matched: Option<&Trigger>,
    _path: &str,
) -> (Trigger, Vec<MergeNotice>) {
    let constraint_trigger = new_trigger.is_constraint_trigger().then(|| {
        let deferrability = if new_trigger.deferrable() {
            Deferrability::Deferrable {
                initially_deferred: new_trigger.initially_deferred(),
            }
        } else {
            Deferrability::NotDeferrable
        };
        let constraint_table = new_trigger.constraint_table().cloned();
        ConstraintTriggerDetails::new(deferrability, constraint_table)
    });

    let merged = Trigger::new(
        merged_id(new_trigger.id(), matched.map(Trigger::id)),
        new_trigger.name().clone(),
        new_trigger.timing(),
        new_trigger.events().to_vec(),
        new_trigger.level(),
        new_trigger.function().clone(),
        new_trigger.arguments().to_vec(),
        new_trigger.columns().map(<[String]>::to_vec),
        new_trigger.when_expression().map(str::to_string),
        new_trigger.old_transition_table_name().cloned(),
        new_trigger.new_transition_table_name().cloned(),
        new_trigger.enabled(),
        constraint_trigger,
        new_trigger.comment().map(str::to_string),
    );
    (merged, vec![])
}

fn merge_rls_policy(
    new_policy: RlsPolicy,
    matched: Option<&RlsPolicy>,
    _path: &str,
) -> (RlsPolicy, Vec<MergeNotice>) {
    let merged = RlsPolicy::new(
        merged_id(new_policy.id(), matched.map(RlsPolicy::id)),
        new_policy.name().clone(),
        new_policy.permissive(),
        new_policy.command(),
        new_policy.roles().to_vec(),
        new_policy.using_expression().map(str::to_string),
        new_policy.with_check_expression().map(str::to_string),
        new_policy.comment().map(str::to_string),
    );
    (merged, vec![])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AccessMethod, Argument, ArgumentMode, ColumnGenerationRule, CompositeAttribute,
        ConstraintKind, DataType, Definition, DomainCheckConstraint, Language, ObjectName,
        ParallelSafety, PolicyCommand, Reference, RoutineSecurity, RowSecurity, SourceCode,
        TriggerEvent, TriggerLevel, TriggerTiming, ViewColumn, Volatility,
    };

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn no_row_security() -> RowSecurity {
        RowSecurity::new(false, false)
    }

    fn bare_table(id_value: &str, table_name: &str) -> Table {
        Table::new(
            id(id_value),
            name(table_name),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            no_row_security(),
            vec![],
            None,
            None,
        )
    }

    fn empty_schema(id_value: &str, schema_name: &str) -> SchemaModel {
        SchemaModel::new(
            id(id_value),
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

    fn schema_with_tables(id_value: &str, schema_name: &str, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(id_value),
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

    #[test]
    fn a_first_import_has_no_previous_model_and_produces_no_notices() {
        let outcome = merge_schemas(&[], vec![empty_schema("sch_hr_fresh", "hr")]);

        assert_eq!(outcome.schemas().len(), 1);
        assert_eq!(outcome.schemas()[0].id().as_str(), "sch_hr_fresh");
        assert!(outcome.notices().is_empty());
    }

    #[test]
    fn a_schema_matched_by_name_keeps_its_previous_id() {
        let previous = [empty_schema("sch_hr_old", "hr")];
        let new = vec![empty_schema("sch_hr_new_mint", "hr")];

        let outcome = merge_schemas(&previous, new);

        assert_eq!(outcome.schemas().len(), 1);
        assert_eq!(outcome.schemas()[0].id().as_str(), "sch_hr_old");
        assert_eq!(outcome.schemas()[0].name().as_str(), "hr");
        assert!(outcome.notices().is_empty());
    }

    #[test]
    fn a_schema_present_only_in_new_keeps_its_fresh_id_and_produces_no_notice() {
        let previous = [empty_schema("sch_hr_old", "hr")];
        let new = vec![
            empty_schema("sch_hr_new_mint", "hr"),
            empty_schema("sch_sales_fresh", "sales"),
        ];

        let outcome = merge_schemas(&previous, new);

        let sales = outcome
            .schemas()
            .iter()
            .find(|s| s.name().as_str() == "sales")
            .unwrap();
        assert_eq!(sales.id().as_str(), "sch_sales_fresh");
        assert!(
            outcome.notices().is_empty(),
            "a schema absent from previous is an ordinary new schema, not a notice-worthy event"
        );
    }

    #[test]
    fn a_schema_absent_from_new_produces_a_removed_notice_and_is_dropped_from_the_result() {
        let previous = [empty_schema("sch_legacy", "legacy")];
        let new = vec![empty_schema("sch_hr_fresh", "hr")];

        let outcome = merge_schemas(&previous, new);

        assert_eq!(outcome.schemas().len(), 1);
        assert!(
            outcome
                .schemas()
                .iter()
                .all(|s| s.name().as_str() != "legacy")
        );
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "legacy");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::Schema);
    }

    #[test]
    fn a_renamed_table_is_treated_as_drop_plus_add_with_a_notice_for_the_vanished_name() {
        // spec.md's own rename exception: without a raw OID to establish
        // identity, "customers" renamed to "clients" is indistinguishable
        // from an unrelated drop of "customers" plus an unrelated add of
        // "clients" — the default rule applies, and the vanished name is
        // reported, not silently paired with the new one.
        let previous = [schema_with_tables(
            "sch_sales",
            "sales",
            vec![bare_table("tbl_customers_old", "customers")],
        )];
        let new = vec![schema_with_tables(
            "sch_sales_fresh",
            "sales",
            vec![bare_table("tbl_clients_fresh_mint", "clients")],
        )];

        let outcome = merge_schemas(&previous, new);

        let sales = &outcome.schemas()[0];
        assert_eq!(
            sales.id().as_str(),
            "sch_sales",
            "the schema itself matched by name"
        );
        assert_eq!(sales.tables().len(), 1);
        assert_eq!(sales.tables()[0].name().as_str(), "clients");
        assert_eq!(
            sales.tables()[0].id().as_str(),
            "tbl_clients_fresh_mint",
            "clients is a new object as far as this module can tell — it keeps its own fresh id, not customers' old one"
        );
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "sales.customers");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::Table);
    }

    #[test]
    fn a_table_and_its_full_nested_structure_keep_identity_across_a_re_import() {
        let prev_column = Column::new(
            id("col_id_old"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        );
        let prev_constraint = Constraint::new(
            id("con_pkey_old"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let prev_index = Index::new(
            id("idx_status_old"),
            name("orders_status_idx"),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![],
            vec![],
            false,
            None,
        );
        let prev_trigger = Trigger::new(
            id("trg_touch_old"),
            name("orders_touch"),
            TriggerTiming::Before,
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            Reference::new("sales.touch_updated", false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        let prev_policy = RlsPolicy::new(
            id("pol_read_old"),
            name("orders_read"),
            true,
            PolicyCommand::Select,
            vec!["acme_sales".to_string()],
            Some("true".to_string()),
            None,
            None,
        );
        let prev_table = Table::new(
            id("tbl_orders_old"),
            name("orders"),
            None,
            false,
            vec![prev_column],
            vec![prev_constraint],
            vec![prev_index],
            vec![prev_trigger],
            no_row_security(),
            vec![prev_policy],
            None,
            None,
        );
        let previous = [schema_with_tables("sch_sales", "sales", vec![prev_table])];

        let new_column = Column::new(
            id("col_id_fresh_mint"),
            name("id"),
            data_type("integer"),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        );
        let new_constraint = Constraint::new(
            id("con_pkey_fresh_mint"),
            name("orders_pkey"),
            ConstraintKind::PrimaryKey {
                columns: vec!["id".to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        );
        let new_index = Index::new(
            id("idx_status_fresh_mint"),
            name("orders_status_idx"),
            false,
            AccessMethod::new("btree").unwrap(),
            vec![],
            vec![],
            false,
            None,
        );
        let new_trigger = Trigger::new(
            id("trg_touch_fresh_mint"),
            name("orders_touch"),
            TriggerTiming::Before,
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            Reference::new("sales.touch_updated", false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        let new_policy = RlsPolicy::new(
            id("pol_read_fresh_mint"),
            name("orders_read"),
            true,
            PolicyCommand::Select,
            vec!["acme_sales".to_string()],
            Some("true".to_string()),
            None,
            None,
        );
        let new_table = Table::new(
            id("tbl_orders_fresh_mint"),
            name("orders"),
            None,
            false,
            vec![new_column],
            vec![new_constraint],
            vec![new_index],
            vec![new_trigger],
            no_row_security(),
            vec![new_policy],
            None,
            None,
        );
        let new = vec![schema_with_tables(
            "sch_sales_fresh",
            "sales",
            vec![new_table],
        )];

        let outcome = merge_schemas(&previous, new);

        let table = &outcome.schemas()[0].tables()[0];
        assert_eq!(table.id().as_str(), "tbl_orders_old");
        assert_eq!(table.columns()[0].id().as_str(), "col_id_old");
        assert_eq!(table.constraints()[0].id().as_str(), "con_pkey_old");
        assert_eq!(table.indexes()[0].id().as_str(), "idx_status_old");
        assert_eq!(table.triggers()[0].id().as_str(), "trg_touch_old");
        assert_eq!(table.rls_policies()[0].id().as_str(), "pol_read_old");
        assert!(
            outcome.notices().is_empty(),
            "every nested entity matched by name across the re-import"
        );
    }

    #[test]
    fn a_dropped_column_produces_a_notice_scoped_under_its_owning_table() {
        let prev_column = Column::new(
            id("col_legacy_flag"),
            name("legacy_flag"),
            data_type("boolean"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );
        let prev_table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![prev_column],
            vec![],
            vec![],
            vec![],
            no_row_security(),
            vec![],
            None,
            None,
        );
        let previous = [schema_with_tables("sch_sales", "sales", vec![prev_table])];
        let new = vec![schema_with_tables(
            "sch_sales_fresh",
            "sales",
            vec![bare_table("tbl_orders_fresh_mint", "orders")],
        )];

        let outcome = merge_schemas(&previous, new);

        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "sales.orders.legacy_flag");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::Column);
    }

    #[test]
    fn a_sequence_matched_by_name_keeps_its_id_and_a_removed_one_produces_a_notice() {
        let matched_previous = Sequence::new(
            id("seq_orders_id_old"),
            name("orders_id_seq"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
            None,
            None,
        );
        let removed_previous = Sequence::new(
            id("seq_legacy_old"),
            name("legacy_seq"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
            None,
            None,
        );
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![matched_previous, removed_previous],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];

        let matched_new = Sequence::new(
            id("seq_orders_id_fresh_mint"),
            name("orders_id_seq"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
            None,
            None,
        );
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![matched_new],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let sequences = outcome.schemas()[0].sequences();
        assert_eq!(sequences.len(), 1);
        assert_eq!(sequences[0].id().as_str(), "seq_orders_id_old");
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "sales.legacy_seq");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::Sequence);
    }

    #[test]
    fn an_enum_type_matched_by_name_keeps_its_id_and_a_removed_one_produces_a_notice() {
        let previous = [SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            None,
            vec![],
            vec![
                EnumType::new(
                    id("enm_status_old"),
                    name("status"),
                    vec!["a".to_string()],
                    None,
                ),
                EnumType::new(
                    id("enm_legacy_old"),
                    name("legacy"),
                    vec!["x".to_string()],
                    None,
                ),
            ],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let new = vec![SchemaModel::new(
            id("sch_hr_fresh"),
            name("hr"),
            None,
            vec![],
            vec![EnumType::new(
                id("enm_status_fresh_mint"),
                name("status"),
                vec!["a".to_string(), "b".to_string()],
                None,
            )],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let enum_types = outcome.schemas()[0].enum_types();
        assert_eq!(enum_types.len(), 1);
        assert_eq!(enum_types[0].id().as_str(), "enm_status_old");
        assert_eq!(
            enum_types[0].values(),
            ["a", "b"],
            "the entity's own fields come from the new import, only its id survives"
        );
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "hr.legacy");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::EnumType);
    }

    #[test]
    fn a_domain_type_matched_by_name_keeps_its_id_and_a_removed_one_produces_a_notice() {
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![
                DomainType::new(
                    id("dom_email_old"),
                    name("email_address"),
                    data_type("citext"),
                    None,
                    false,
                    None,
                    vec![],
                    None,
                ),
                DomainType::new(
                    id("dom_legacy_old"),
                    name("legacy_code"),
                    data_type("text"),
                    None,
                    false,
                    None,
                    vec![],
                    None,
                ),
            ],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![DomainType::new(
                id("dom_email_fresh_mint"),
                name("email_address"),
                data_type("citext"),
                None,
                true,
                None,
                vec![DomainCheckConstraint::new(None, "VALUE <> ''", false)],
                None,
            )],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let domain_types = outcome.schemas()[0].domain_types();
        assert_eq!(domain_types.len(), 1);
        assert_eq!(domain_types[0].id().as_str(), "dom_email_old");
        assert!(
            domain_types[0].not_null(),
            "the new import's fields win, only id survives"
        );
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "sales.legacy_code");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::DomainType);
    }

    #[test]
    fn a_composite_type_matched_by_name_keeps_its_id_and_a_removed_one_produces_a_notice() {
        let text = || data_type("text");
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![
                CompositeType::new(
                    id("cmp_address_old"),
                    name("address"),
                    vec![CompositeAttribute::new(name("street"), text(), None, None)],
                    None,
                ),
                CompositeType::new(id("cmp_legacy_old"), name("legacy"), vec![], None),
            ],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![CompositeType::new(
                id("cmp_address_fresh_mint"),
                name("address"),
                vec![
                    CompositeAttribute::new(name("street"), text(), None, None),
                    CompositeAttribute::new(name("city"), text(), None, None),
                ],
                None,
            )],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let composite_types = outcome.schemas()[0].composite_types();
        assert_eq!(composite_types.len(), 1);
        assert_eq!(composite_types[0].id().as_str(), "cmp_address_old");
        assert_eq!(composite_types[0].attributes().len(), 2);
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "sales.legacy");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::CompositeType);
    }

    #[test]
    fn a_view_matched_by_name_keeps_its_id_and_a_removed_one_produces_a_notice() {
        let view_column = || ViewColumn::new(name("x"), data_type("integer"), None);
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![
                View::new(
                    id("vw_revenue_old"),
                    name("v_customer_revenue"),
                    vec![view_column()],
                    Definition::new("SELECT 1").unwrap(),
                    vec![],
                    None,
                    false,
                    false,
                    None,
                ),
                View::new(
                    id("vw_legacy_old"),
                    name("v_legacy"),
                    vec![view_column()],
                    Definition::new("SELECT 1").unwrap(),
                    vec![],
                    None,
                    false,
                    false,
                    None,
                ),
            ],
            vec![],
            vec![],
            vec![],
        )];
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![View::new(
                id("vw_revenue_fresh_mint"),
                name("v_customer_revenue"),
                vec![view_column()],
                Definition::new("SELECT 2").unwrap(),
                vec![],
                None,
                true,
                false,
                None,
            )],
            vec![],
            vec![],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let views = outcome.schemas()[0].views();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].id().as_str(), "vw_revenue_old");
        assert!(
            views[0].security_barrier(),
            "the new import's fields win, only id survives"
        );
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "sales.v_legacy");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::View);
    }

    #[test]
    fn a_materialized_views_own_index_keeps_identity_the_same_way_a_tables_does() {
        let view_column = || ViewColumn::new(name("x"), data_type("integer"), None);
        let prev_index = Index::new(
            id("idx_mv_old"),
            name("mv_revenue_idx"),
            true,
            AccessMethod::new("btree").unwrap(),
            vec![],
            vec![],
            false,
            None,
        );
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![MaterializedView::new(
                id("mvw_revenue_old"),
                name("mv_revenue"),
                vec![view_column()],
                Definition::new("SELECT 1").unwrap(),
                vec![],
                true,
                vec![prev_index],
                None,
            )],
            vec![],
            vec![],
        )];

        let new_index = Index::new(
            id("idx_mv_fresh_mint"),
            name("mv_revenue_idx"),
            true,
            AccessMethod::new("btree").unwrap(),
            vec![],
            vec![],
            false,
            None,
        );
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![MaterializedView::new(
                id("mvw_revenue_fresh_mint"),
                name("mv_revenue"),
                vec![view_column()],
                Definition::new("SELECT 1").unwrap(),
                vec![],
                true,
                vec![new_index],
                None,
            )],
            vec![],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let mv = &outcome.schemas()[0].materialized_views()[0];
        assert_eq!(mv.id().as_str(), "mvw_revenue_old");
        assert_eq!(mv.indexes()[0].id().as_str(), "idx_mv_old");
        assert!(outcome.notices().is_empty());
    }

    #[test]
    fn a_function_matched_by_name_keeps_its_id_and_a_removed_one_produces_a_notice() {
        let function = |id_value: &str, function_name: &str| {
            Function::new(
                id(id_value),
                name(function_name),
                vec![],
                data_type("trigger"),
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
        let previous = [SchemaModel::new(
            id("sch_audit"),
            name("audit"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![
                function("fn_log_change_old", "log_change"),
                function("fn_legacy_old", "legacy_fn"),
            ],
            vec![],
        )];
        let new = vec![SchemaModel::new(
            id("sch_audit_fresh"),
            name("audit"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![function("fn_log_change_fresh_mint", "log_change")],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let functions = outcome.schemas()[0].functions();
        assert_eq!(functions.len(), 1);
        assert_eq!(functions[0].id().as_str(), "fn_log_change_old");
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "audit.legacy_fn");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::Function);
    }

    #[test]
    fn a_procedure_matched_by_name_keeps_its_id_and_a_removed_one_produces_a_notice() {
        let procedure = |id_value: &str, procedure_name: &str| {
            Procedure::new(
                id(id_value),
                name(procedure_name),
                vec![],
                Language::new("plpgsql").unwrap(),
                RoutineSecurity::Invoker,
                vec![],
                SourceCode::new("BEGIN END;").unwrap(),
                None,
            )
        };
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![
                procedure("prc_archive_old", "archive_orders"),
                procedure("prc_legacy_old", "legacy_proc"),
            ],
        )];
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![procedure("prc_archive_fresh_mint", "archive_orders")],
        )];

        let outcome = merge_schemas(&previous, new);

        let procedures = outcome.schemas()[0].procedures();
        assert_eq!(procedures.len(), 1);
        assert_eq!(procedures[0].id().as_str(), "prc_archive_old");
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(outcome.notices()[0].path(), "sales.legacy_proc");
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::Procedure);
    }

    // Cascade finding F1 regression guards: PostgreSQL allows routine
    // overloading (same name, different argument signatures), which
    // name-only matching cannot distinguish. Fix: `Function`/`Procedure`
    // reconciliation keys on name plus argument-type signature
    // (`routine_signature_key`).

    #[test]
    fn two_new_function_overloads_sharing_a_name_do_not_collapse_onto_the_same_previous_id() {
        // Before the fix, `reconcile_list` matched purely by name: both
        // new "compute" overloads below would find the single previous
        // "compute" entry and both would inherit its id — a duplicate
        // EntityId. The text overload has no previous counterpart and
        // must keep its own freshly minted id instead.
        let function = |id_value: &str, arg_type: &str| {
            Function::new(
                id(id_value),
                name("compute"),
                vec![Argument::new(
                    None,
                    data_type(arg_type),
                    ArgumentMode::In,
                    None,
                )],
                data_type("void"),
                false,
                Language::new("sql").unwrap(),
                Volatility::Immutable,
                RoutineSecurity::Invoker,
                vec![],
                false,
                ParallelSafety::Safe,
                false,
                1.0,
                0.0,
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )
        };
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![function("fn_compute_int_old", "integer")],
            vec![],
        )];
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![
                function("fn_compute_int_fresh_mint", "integer"),
                function("fn_compute_text_fresh_mint", "text"),
            ],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let functions = outcome.schemas()[0].functions();
        assert_eq!(functions.len(), 2);
        let int_fn = functions
            .iter()
            .find(|f| f.arguments()[0].data_type().as_str() == "integer")
            .unwrap();
        let text_fn = functions
            .iter()
            .find(|f| f.arguments()[0].data_type().as_str() == "text")
            .unwrap();
        assert_eq!(int_fn.id().as_str(), "fn_compute_int_old");
        assert_eq!(
            text_fn.id().as_str(),
            "fn_compute_text_fresh_mint",
            "the text overload has no previous counterpart and must not inherit the integer overload's id"
        );
        assert_ne!(int_fn.id().as_str(), text_fn.id().as_str());
    }

    #[test]
    fn two_previously_existing_function_overloads_each_keep_their_own_distinct_id_across_reimport()
    {
        let function = |id_value: &str, arg_type: &str| {
            Function::new(
                id(id_value),
                name("compute"),
                vec![Argument::new(
                    None,
                    data_type(arg_type),
                    ArgumentMode::In,
                    None,
                )],
                data_type("void"),
                false,
                Language::new("sql").unwrap(),
                Volatility::Immutable,
                RoutineSecurity::Invoker,
                vec![],
                false,
                ParallelSafety::Safe,
                false,
                1.0,
                0.0,
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )
        };
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![
                function("fn_compute_int_old", "integer"),
                function("fn_compute_text_old", "text"),
            ],
            vec![],
        )];
        // Deliberately reordered relative to `previous`, to prove matching
        // is by signature key, not list position.
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![
                function("fn_compute_text_fresh_mint", "text"),
                function("fn_compute_int_fresh_mint", "integer"),
            ],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let functions = outcome.schemas()[0].functions();
        assert_eq!(functions.len(), 2);
        let int_fn = functions
            .iter()
            .find(|f| f.arguments()[0].data_type().as_str() == "integer")
            .unwrap();
        let text_fn = functions
            .iter()
            .find(|f| f.arguments()[0].data_type().as_str() == "text")
            .unwrap();
        assert_eq!(int_fn.id().as_str(), "fn_compute_int_old");
        assert_eq!(text_fn.id().as_str(), "fn_compute_text_old");
        assert_ne!(int_fn.id().as_str(), text_fn.id().as_str());
        assert!(
            outcome.notices().is_empty(),
            "every overload matched its own signature, nothing vanished"
        );
    }

    #[test]
    fn procedure_overloads_are_matched_by_name_and_argument_types_not_name_alone() {
        let procedure = |id_value: &str, arg_type: &str| {
            Procedure::new(
                id(id_value),
                name("sync"),
                vec![Argument::new(
                    None,
                    data_type(arg_type),
                    ArgumentMode::In,
                    None,
                )],
                Language::new("plpgsql").unwrap(),
                RoutineSecurity::Invoker,
                vec![],
                SourceCode::new("BEGIN END;").unwrap(),
                None,
            )
        };
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![
                procedure("prc_sync_int_old", "integer"),
                procedure("prc_sync_text_old", "text"),
            ],
        )];
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![procedure("prc_sync_int_fresh_mint", "integer")],
        )];

        let outcome = merge_schemas(&previous, new);

        let procedures = outcome.schemas()[0].procedures();
        assert_eq!(procedures.len(), 1);
        assert_eq!(
            procedures[0].id().as_str(),
            "prc_sync_int_old",
            "matched by name and argument-type signature, not name alone"
        );
        assert_eq!(outcome.notices().len(), 1);
        assert_eq!(
            outcome.notices()[0].path(),
            "sales.sync(text)",
            "the vanished text overload is reported under its own signature, distinguishing it from the surviving integer overload"
        );
        assert_eq!(outcome.notices()[0].kind(), MergeEntityKind::Procedure);
    }

    #[test]
    fn every_merged_entity_id_across_a_schema_is_pairwise_distinct_even_with_overloaded_routines() {
        // plan.md's own "no duplicates" acceptance criterion, asserted
        // directly as an aggregate id-uniqueness invariant, across a
        // schema mixing an ordinary table with overloaded functions.
        let function = |id_value: &str, arg_type: &str| {
            Function::new(
                id(id_value),
                name("compute"),
                vec![Argument::new(
                    None,
                    data_type(arg_type),
                    ArgumentMode::In,
                    None,
                )],
                data_type("void"),
                false,
                Language::new("sql").unwrap(),
                Volatility::Immutable,
                RoutineSecurity::Invoker,
                vec![],
                false,
                ParallelSafety::Safe,
                false,
                1.0,
                0.0,
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )
        };
        let previous = [SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![bare_table("tbl_orders_old", "orders")],
            vec![],
            vec![],
            vec![
                function("fn_compute_int_old", "integer"),
                function("fn_compute_text_old", "text"),
            ],
            vec![],
        )];
        let new = vec![SchemaModel::new(
            id("sch_sales_fresh"),
            name("sales"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![bare_table("tbl_orders_fresh_mint", "orders")],
            vec![],
            vec![],
            vec![
                function("fn_compute_text_fresh_mint", "text"),
                function("fn_compute_int_fresh_mint", "integer"),
            ],
            vec![],
        )];

        let outcome = merge_schemas(&previous, new);

        let schema = &outcome.schemas()[0];
        let mut ids: Vec<&str> = vec![schema.id().as_str()];
        ids.extend(schema.tables().iter().map(|t| t.id().as_str()));
        ids.extend(schema.functions().iter().map(|f| f.id().as_str()));

        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(
            unique.len(),
            ids.len(),
            "every merged EntityId in this schema must be pairwise distinct: {ids:?}"
        );
    }

    #[test]
    fn routine_signature_key_ignores_out_only_parameters() {
        // PostgreSQL's own overload-identity rule: OUT-only parameters do
        // not participate (CREATE FUNCTION docs — "two functions are
        // considered the same if they have the same name and the same
        // input argument types, ignoring OUT parameters").
        let in_only = vec![Argument::new(
            None,
            data_type("integer"),
            ArgumentMode::In,
            None,
        )];
        let mut with_out = in_only.clone();
        with_out.push(Argument::new(
            Some(name("result")),
            data_type("text"),
            ArgumentMode::Out,
            None,
        ));

        assert_eq!(
            routine_signature_key("compute", &in_only),
            routine_signature_key("compute", &with_out),
        );
    }

    #[test]
    fn routine_signature_key_ignores_table_mode_parameters() {
        // RETURNS TABLE(...) output columns are OUT-like, not part of the
        // routine's own callable identity ([`super::routine::ArgumentMode::Table`]'s
        // own docs).
        let in_only = vec![Argument::new(
            None,
            data_type("integer"),
            ArgumentMode::In,
            None,
        )];
        let mut with_table_columns = in_only.clone();
        with_table_columns.push(Argument::new(
            Some(name("x")),
            data_type("text"),
            ArgumentMode::Table,
            None,
        ));

        assert_eq!(
            routine_signature_key("report", &in_only),
            routine_signature_key("report", &with_table_columns),
        );
    }

    #[test]
    fn routine_signature_key_distinguishes_in_argument_types() {
        let int_arg = vec![Argument::new(
            None,
            data_type("integer"),
            ArgumentMode::In,
            None,
        )];
        let text_arg = vec![Argument::new(
            None,
            data_type("text"),
            ArgumentMode::In,
            None,
        )];

        assert_ne!(
            routine_signature_key("compute", &int_arg),
            routine_signature_key("compute", &text_arg),
        );
    }

    #[test]
    fn routine_signature_key_is_sensitive_to_argument_order() {
        let int_then_text = vec![
            Argument::new(None, data_type("integer"), ArgumentMode::In, None),
            Argument::new(None, data_type("text"), ArgumentMode::In, None),
        ];
        let text_then_int = vec![
            Argument::new(None, data_type("text"), ArgumentMode::In, None),
            Argument::new(None, data_type("integer"), ArgumentMode::In, None),
        ];

        assert_ne!(
            routine_signature_key("compute", &int_then_text),
            routine_signature_key("compute", &text_then_int),
        );
    }

    #[test]
    fn routine_signature_key_treats_inout_and_variadic_as_identity_bearing() {
        let base = routine_signature_key("f", &[]);
        let with_inout = routine_signature_key(
            "f",
            &[Argument::new(
                None,
                data_type("integer"),
                ArgumentMode::InOut,
                None,
            )],
        );
        let with_variadic = routine_signature_key(
            "f",
            &[Argument::new(
                None,
                data_type("integer"),
                ArgumentMode::Variadic,
                None,
            )],
        );

        assert_ne!(base, with_inout);
        assert_ne!(base, with_variadic);
    }

    #[test]
    fn routine_signature_key_is_bare_name_when_no_identity_bearing_arguments_exist() {
        assert_eq!(routine_signature_key("no_args", &[]), "no_args");
    }

    #[test]
    fn a_constraint_trigger_preserves_its_own_facet_across_a_re_import() {
        let prev_trigger = Trigger::new(
            id("trg_ri_old"),
            name("orders_audit_trg"),
            TriggerTiming::After,
            vec![TriggerEvent::Delete],
            TriggerLevel::Row,
            Reference::new("audit.log_change", false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::Deferrable {
                    initially_deferred: true,
                },
                Some(Reference::new("legacy.orders_history", false).unwrap()),
            )),
            None,
        );
        let prev_table = Table::new(
            id("tbl_orders_audit_old"),
            name("orders_audit"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![prev_trigger],
            no_row_security(),
            vec![],
            None,
            None,
        );
        let previous = [schema_with_tables("sch_sales", "sales", vec![prev_table])];

        let new_trigger = Trigger::new(
            id("trg_ri_fresh_mint"),
            name("orders_audit_trg"),
            TriggerTiming::After,
            vec![TriggerEvent::Delete],
            TriggerLevel::Row,
            Reference::new("audit.log_change", false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::Deferrable {
                    initially_deferred: true,
                },
                Some(Reference::new("legacy.orders_history", false).unwrap()),
            )),
            None,
        );
        let new_table = Table::new(
            id("tbl_orders_audit_fresh_mint"),
            name("orders_audit"),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![new_trigger],
            no_row_security(),
            vec![],
            None,
            None,
        );
        let new = vec![schema_with_tables(
            "sch_sales_fresh",
            "sales",
            vec![new_table],
        )];

        let outcome = merge_schemas(&previous, new);

        let trigger = &outcome.schemas()[0].tables()[0].triggers()[0];
        assert_eq!(trigger.id().as_str(), "trg_ri_old");
        assert!(trigger.is_constraint_trigger());
        assert!(trigger.deferrable());
        assert!(trigger.initially_deferred());
        assert_eq!(
            trigger.constraint_table().map(Reference::qualified_name),
            Some("legacy.orders_history")
        );
    }
}
