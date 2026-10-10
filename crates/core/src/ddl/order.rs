//! Dependency-safe [`order`] of a [`ChangeSet`] over the cross-reference
//! graph of its two models (`specs/ddl-generation/tasks.md` task 8).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use thiserror::Error;

use super::change::{Change, ChangeOp, ChangeSet, EntityIdentity};
use super::emit::{
    quote_identifier, rebuilt_constraints_and_indexes, rebuilt_foreign_keys, reshaped_types,
};
use crate::editing::{EntityKind, input_argument_types};
use crate::model::{
    ConstraintKind, DataType, EntityId, Extension, Index, ObjectName, Reference, SchemaModel, Table,
};

/// Changes whose dependencies form a cycle no deferred closing statement
/// breaks, so no order applies them all (C4 `OrderingError`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{} changes cannot be ordered: their dependencies form a cycle", cycle.len())]
pub struct OrderingError {
    cycle: Vec<EntityIdentity>,
}

impl OrderingError {
    /// The identities of the changes of every cycle left ([`order`],
    /// Errors), in the change set's order; a change that only waits on a
    /// cycle is not among them.
    pub fn cycle(&self) -> &[EntityIdentity] {
        &self.cycle
    }
}

/// A change emitted as two statements: its opening at its own position in
/// [`ChangeSet::changes`] and its closing later ([`order`], Deferral).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeferredClosing {
    change: usize,
    after: usize,
}

impl DeferredClosing {
    /// The position of the deferred change in [`ChangeSet::changes`].
    pub fn change(&self) -> usize {
        self.change
    }

    /// The position of the change its closing runs right after, at or
    /// after [`DeferredClosing::change`] — never before what the closing
    /// needs, never after what needs it. Closings after one change run in
    /// [`ChangeSet::deferred_closings`]' order.
    pub fn after(&self) -> usize {
        self.after
    }
}

/// Orders `changes`, the [`super::diff`] of the base and target models,
/// so that applying them in turn never needs an object before it exists
/// nor drops one something still uses (spec.md, Dependency-safe ordering).
/// The result holds the same changes and the same warnings; only the
/// order of the changes moves, and the closings it defers are listed in
/// [`ChangeSet::deferred_closings`].
///
/// The models are the input because a change carries only an identity:
/// what an entity references is read from the target model for a create
/// or an alter and from the base model for a drop or an alter.
///
/// Edges. An entity needs, in the model that holds it:
/// - its schema, and every extension: the model lists no extension's
///   objects, yet any object may use one (a column typed `public.citext`,
///   an index's operator class), so every extension is created before and
///   dropped after every object of every schema;
/// - an extension, its install schema;
/// - a column, constraint, index, trigger, or RLS policy, its table or
///   materialized view; a constraint, index, trigger, or policy, every
///   column of that table, a superset of the columns its key, expression,
///   `UPDATE OF` list, or clause names;
/// - a foreign key, every primary key, unique constraint, and unique index
///   of the referenced table, one of which backs the referenced columns;
/// - a trigger, every function of its function's qualified name, and a
///   constraint trigger its constraint table;
/// - a created column, the column before it in its table: `ADD COLUMN`
///   appends, so the columns are added in the model's order (`attnum`,
///   `docs/reference/model-files.md`, Table `columns`), and a column held
///   back by a type it needs holds back the columns after it. An alter or
///   drop of a column needs no neighbour, since neither moves a column, and
///   such a need would make a cycle of two columns retyped across a type
///   name that changes kind;
/// - a column, every sequence whose `ownedBy` names it: the sequence then
///   exists when the column's default names it, and outlives the alter or
///   drop that removes that default, in any schema;
/// - a created table, the types and owned sequences its columns need: its
///   `CREATE TABLE` lists its columns ([`super::emit`](fn@super::emit)).
///   An alter or drop of a table takes on none of them, since neither
///   lists a column, and on the base side such a need would make a cycle
///   of a table renamed into the name of a dropped type that a dropped
///   column of it used;
/// - a partition, its parent table's columns, which need that table;
/// - a view or materialized view, every table, view, or materialized view
///   in its `dependencies`, and every column of each such table, a
///   superset of the columns its query reads;
/// - a column, a view's or materialized view's column, a domain's base
///   type, a composite's attribute, and a function's or procedure's
///   argument or return type, the enum, domain, composite, table, view, or
///   materialized view its `dataType` names: the `dataType` with every
///   trailing `[]` removed, equal to that type's schema-qualified name
///   spelled as `format_type()` prints it (`docs/reference/model-files.md`,
///   `dataType` convention).
///
/// A create or alter then follows the creates and alters of what its
/// target entity needs, and a drop or alter precedes the drops of what its
/// base entity needed. A drop also precedes the alters of what its base
/// entity needed when that is a column, constraint, index, function, view,
/// or materialized view, whose alter may change what a reader sees (a
/// column retyped, a key rebuilt, a routine replaced, a view's columns
/// changed) and so fails while the reader stands; and when it is an enum,
/// domain, or composite whose alter [`super::emit`](fn@super::emit) makes
/// a rebuild, or a composite whose alter retypes an attribute, which
/// PostgreSQL refuses while a column uses the type. A foreign key's alter
/// that [`super::emit`](fn@super::emit) makes a rebuild likewise precedes
/// the rebuild of a key of the table it referenced, since PostgreSQL drops
/// no key a foreign key stands on; a foreign key that stands, unchanged or
/// altered in place, is dropped before the first rebuild or drop of a key
/// on its referenced columns and added back once a key there stands again,
/// by the statements of those changes ([`super::emit`](fn@super::emit),
/// Rebuilds and Drops), with no edge of its own. No drop orders against
/// any other alter of a schema, extension, table, sequence, enum, domain,
/// or composite: there an edge would make a cycle of a schema comment, a
/// table's row security, or an enum value added beside a view altered to
/// stop reading a dropped table or column. A reader altered, not dropped,
/// to stop using such a type — a column retyped away from it — draws no
/// edge, since a reader whose alter keeps the type follows the type's: its
/// alter can come after the type's and fail ([`super::emit`](fn@super::emit),
/// Rebuilds).
///
/// A drop or alter — the base entity of a renamed one's being its
/// [`Change::reconciled_from`] — also precedes every other create or alter
/// that takes a name its base entity held in a catalog name space:
/// `pg_class` (tables, views, materialized views, sequences, composites,
/// indexes, and
/// the primary key, unique, and exclusion constraints that own an index),
/// `pg_type` (tables, views, materialized views, composites, enums, and
/// domains), or `pg_proc` (functions and procedures, by name and input
/// argument types) — the kind change of `diff`'s Kind changes, an index
/// name moving to a constraint, or a rename into a dropped name. An
/// entity that keeps its name takes it in both models, which lists no
/// other entity under that name, so it orders against nothing.
///
/// Matching: a change addresses its entity by kind, schema, table, and
/// name ([`EntityIdentity`]); an extension by its name alone. A base
/// entity under a renamed schema, table, or materialized view is addressed
/// by its owner's target name, as `diff` addresses it ([`super::diff`],
/// Renames), while its references keep their base names; a renamed schema
/// itself keeps its base name, the name its `reconciled_from` holds. Of the entities
/// at an address — an overload family's members share one — a change
/// matches the one carrying its identity's [`crate::model::EntityId`], the
/// base entity of a renamed one the one carrying its `reconciled_from`
/// id, and the base entity of any other alter the one with its target
/// entity's input argument types, the key `diff` paired them by.
///
/// Order: within those edges the diff's order stands — of the changes
/// ready at each step, the earliest in the change set goes first — so the
/// result is deterministic and moves only what an edge moves.
///
/// What no edge sees: a dependency held only in expression or body text —
/// a column default's `nextval` of a sequence no `ownedBy` ties to that
/// column, a view's or check's function call, a routine body — is not in
/// the graph; those changes keep the diff's relative order, which creates
/// a schema's routines after its relations and drops them before. A CHECK,
/// a column default, an index expression, an RLS policy, or a view that
/// calls a function of the model is therefore created before that
/// function, and the function is dropped while its user still exists, so
/// a script for such a model is not dependency-safe
/// (`specs/ddl-generation/spec.md:39`). PostgreSQL resolves a SQL-standard
/// (`BEGIN ATOMIC`) routine body at creation, and the model holds no
/// dependency list for a routine to supply the missing edges
/// (`docs/decisions.md`, `routine-text-dependencies-unordered`).
///
/// A sequence also needs, in the model that holds it, the column its
/// `ownedBy` names, which needs the sequence in turn: `OWNED BY` is the
/// sequence's closing statement (Deferral). An altered sequence therefore
/// takes its new owner before the drop of the column it was owned by, which
/// would otherwise drop it. A dropped sequence's base ownership adds no
/// edge: dropping a column or table already drops the sequences it owns,
/// and whether the sequence's own drop is then rendered is task 14's.
///
/// Deferral (`specs/ddl-generation/spec.md`, Dependency-safe ordering:
/// cycles are broken by deferring the closing statement). Every
/// constraint, index, trigger, policy, and column is already its own
/// change, so a cycle of mutual foreign keys never forms: each key and
/// each foreign key follows both tables. Where the edges above do form a
/// cycle, every view and sequence change in it, and every alter in it that
/// [`super::emit`](fn@super::emit) renders as a foreign key's rebuild, is
/// emitted as two statements: an opening at its own position and a closing
/// that runs later ([`ChangeSet::deferred_closings`]). What a view reads —
/// its `dependencies` and their columns — the column a sequence is owned
/// by, and the keys a rebuilt foreign key references are, on the target
/// side, needs of the closing; on the base side, what a view read and the
/// keys a rebuilt foreign key referenced are released at its opening, and
/// an altered sequence's owning column at its closing. Every other need is
/// the opening's on the target side and the closing's on the base side.
/// Readers of a view follow its closing; users of its row type and of a
/// sequence follow its opening, and a reader's drop precedes the opening of
/// an alter of what it read. A drop
/// frees its names at its closing, a rename at its opening, and a creator
/// takes its names at its opening. Per operation,
/// the statements are task 12–14's to render, as `pg_dump` breaks view
/// cycles:
/// - a view's opening creates it, or replaces its query, with a query that
///   reads nothing and yields its columns as typed placeholders; its
///   closing gives the target query, or, for a drop, drops it. An alter
///   that retypes, renames, drops or reorders the view's columns has no
///   in-place opening, since `CREATE OR REPLACE VIEW` can do none of
///   those; task 14 renders such an opening in the alter's
///   rebuild-with-warning form;
/// - a sequence's opening creates or alters it without `OWNED BY`; its
///   closing sets `OWNED BY`;
/// - a rebuilt foreign key's opening is its `DROP CONSTRAINT`, its closing
///   its `ADD CONSTRAINT`.
///
/// The cycles are found again after each round of deferral, until none
/// remains or every change in one that can be deferred is. Then
/// each deferral is undone in turn, by position, wherever the changes still
/// order without it, so every deferral left breaks a cycle — not
/// necessarily with the fewest deferrals. This breaks the false cycles of
/// the column superset above — a view reading a table one of whose columns
/// is typed by the view's row type — the cycles of a view altered to
/// stop reading a dropped relation while it follows a column it reads
/// that is retyped, or a new relation that takes the dropped one's name,
/// and the cycle of a foreign key rebuilt from a dropped table onto a
/// created one whose key takes back the dropped key's name — a referenced
/// table renamed under a new id — which drops before the old key and is
/// added after the new one, as does a foreign key rebuilt together with a
/// key it references.
///
/// Errors: a cycle no deferral breaks — mutually reading views in a
/// hand-edited model, or a materialized view, which has no `OR REPLACE`
/// form, reading a table one of whose columns is typed by its row type —
/// is an [`OrderingError`] naming the changes of every such cycle and no
/// change that only waits on one; a partial order is never returned.
pub fn order(
    changes: ChangeSet,
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Result<ChangeSet, OrderingError> {
    let renames = Renames::of(changes.changes());
    let base = Side::of(base_schemas, base_extensions, &renames);
    let target = Side::of(target_schemas, target_extensions, &Renames::default());
    let reshaped_types = reshaped_types(
        changes.changes(),
        base_schemas,
        base_extensions,
        target_schemas,
        target_extensions,
    );
    let rebuilt_foreign_keys = rebuilt_foreign_keys(
        changes.changes(),
        base_schemas,
        base_extensions,
        target_schemas,
        target_extensions,
    );
    let rebuilt_members = rebuilt_constraints_and_indexes(
        changes.changes(),
        base_schemas,
        base_extensions,
        target_schemas,
        target_extensions,
    );
    let dependencies = dependencies(
        changes.changes(),
        &base,
        &target,
        Rebuilds {
            types: &reshaped_types,
            foreign_keys: &rebuilt_foreign_keys,
            members: &rebuilt_members,
        },
    );
    let deferrable: Vec<bool> = changes
        .changes()
        .iter()
        .zip(rebuilt_foreign_keys)
        .map(|(change, rebuilt)| {
            rebuilt
                || matches!(
                    change.identity().kind(),
                    EntityKind::View | EntityKind::Sequence
                )
        })
        .collect();
    let (positions, closings) = sequence(changes.changes(), &dependencies, &deferrable)?;
    Ok(changes.reordered(&positions, closings))
}

/// The change positions in order and their deferred closings, deferring
/// round by round the `deferrable` changes ([`order`], Deferral).
fn sequence(
    changes: &[Change],
    dependencies: &[Dependency],
    deferrable: &[bool],
) -> Result<(Vec<usize>, Vec<DeferredClosing>), OrderingError> {
    let mut deferred = vec![false; changes.len()];
    let mut nodes = loop {
        let edges = edges(dependencies, &deferred);
        let left = match topological(&deferred, &edges) {
            Ok(nodes) => break nodes,
            Err(left) => left,
        };
        let cycle = cyclic(&left, &edges);
        let mut deferring = false;
        for &position in &cycle {
            if deferrable[position] && !deferred[position] {
                deferred[position] = true;
                deferring = true;
            }
        }
        if !deferring {
            return Err(OrderingError {
                cycle: cycle
                    .into_iter()
                    .map(|position| changes[position].identity().clone())
                    .collect(),
            });
        }
    };
    for position in 0..changes.len() {
        if !deferred[position] {
            continue;
        }
        deferred[position] = false;
        match topological(&deferred, &edges(dependencies, &deferred)) {
            Ok(fewer) => nodes = fewer,
            Err(_) => deferred[position] = true,
        }
    }
    Ok(emission(&nodes))
}

/// One of the two statements of a deferred change ([`order`], Deferral).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Opening,
    Closing,
}

/// A statement of a change: its position and part.
type Statement = (usize, Part);

/// `(before, after)`: the first statement must run before the second.
type Dependency = (Statement, Statement);

/// The graph node of a statement: `2 × position` for the opening, and for
/// a deferred change's closing the node after it; a change not deferred
/// is one node.
fn node(deferred: &[bool], (position, part): Statement) -> usize {
    if part == Part::Closing && deferred[position] {
        2 * position + 1
    } else {
        2 * position
    }
}

/// Every `(before, after)` pair of graph nodes ([`node`]) under the
/// `deferred` changes: each dependency, and each deferred change's opening
/// before its closing.
fn edges(dependencies: &[Dependency], deferred: &[bool]) -> HashSet<(usize, usize)> {
    let split = deferred
        .iter()
        .enumerate()
        .filter(|&(_, &split)| split)
        .map(|(position, _)| ((position, Part::Opening), (position, Part::Closing)));
    dependencies
        .iter()
        .copied()
        .chain(split)
        .map(|(before, after)| (node(deferred, before), node(deferred, after)))
        .filter(|(before, after)| before != after)
        .collect()
}

/// Whether a need of a change of `kind` is read by its closing when it is
/// deferred ([`order`], Deferral): a view's `dependencies` and their
/// columns, a sequence's owning column, a rebuilt foreign key's referenced
/// keys.
fn read_by_closing(kind: EntityKind, lookup: Lookup) -> bool {
    match kind {
        EntityKind::Constraint => lookup == Lookup::Key,
        _ => matches!(lookup, Lookup::Relation | Lookup::Columns | Lookup::Column),
    }
}

/// The positions of the changes in the order of `nodes`, and each
/// deferred closing after the change it follows.
fn emission(nodes: &[usize]) -> (Vec<usize>, Vec<DeferredClosing>) {
    let mut positions = Vec::new();
    let mut emitted_at = HashMap::new();
    let mut closings = Vec::new();
    for &node in nodes {
        let position = node / 2;
        if node % 2 == 0 {
            emitted_at.insert(position, positions.len());
            positions.push(position);
        } else {
            closings.push(DeferredClosing {
                change: emitted_at[&position],
                after: positions.len() - 1,
            });
        }
    }
    (positions, closings)
}

/// Kahn's algorithm over the nodes of the changes ([`node`]), the earliest
/// ready node first. `Err` holds the nodes no order reaches.
fn topological(
    deferred: &[bool],
    edges: &HashSet<(usize, usize)>,
) -> Result<Vec<usize>, Vec<usize>> {
    let count = 2 * deferred.len();
    let live: Vec<usize> = (0..count)
        .filter(|&node| node % 2 == 0 || deferred[node / 2])
        .collect();
    let mut successors = vec![Vec::new(); count];
    let mut waiting = vec![0usize; count];
    for &(before, after) in edges {
        successors[before].push(after);
        waiting[after] += 1;
    }
    let mut ready: BinaryHeap<Reverse<usize>> = live
        .iter()
        .copied()
        .filter(|&node| waiting[node] == 0)
        .map(Reverse)
        .collect();
    let mut nodes = Vec::with_capacity(live.len());
    while let Some(Reverse(next)) = ready.pop() {
        nodes.push(next);
        for &after in &successors[next] {
            waiting[after] -= 1;
            if waiting[after] == 0 {
                ready.push(Reverse(after));
            }
        }
    }
    if nodes.len() == live.len() {
        Ok(nodes)
    } else {
        Err(live.into_iter().filter(|&node| waiting[node] > 0).collect())
    }
}

/// The positions, ascending, of the changes with a node in a cycle among
/// the `left` nodes: Kosaraju's strongly connected components of the
/// subgraph, those of more than one node. A node only waiting on a cycle
/// is in none.
fn cyclic(left: &[usize], edges: &HashSet<(usize, usize)>) -> Vec<usize> {
    let inside: HashSet<usize> = left.iter().copied().collect();
    let mut forward: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut backward: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(before, after) in edges {
        if inside.contains(&before) && inside.contains(&after) {
            forward.entry(before).or_default().push(after);
            backward.entry(after).or_default().push(before);
        }
    }
    let no_successors = Vec::new();
    let mut visited = HashSet::new();
    let mut finished = Vec::with_capacity(left.len());
    for &start in left {
        if !visited.insert(start) {
            continue;
        }
        let mut stack = vec![(start, 0usize)];
        while let Some(top) = stack.last_mut() {
            let (node, next) = *top;
            let successors = forward.get(&node).unwrap_or(&no_successors);
            if let Some(&successor) = successors.get(next) {
                top.1 += 1;
                if visited.insert(successor) {
                    stack.push((successor, 0));
                }
            } else {
                finished.push(node);
                stack.pop();
            }
        }
    }
    let mut assigned = HashSet::new();
    let mut positions = Vec::new();
    for &root in finished.iter().rev() {
        if !assigned.insert(root) {
            continue;
        }
        let mut component = vec![root];
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            for &predecessor in backward.get(&node).unwrap_or(&no_successors) {
                if assigned.insert(predecessor) {
                    component.push(predecessor);
                    stack.push(predecessor);
                }
            }
        }
        if component.len() > 1 {
            positions.extend(component.into_iter().map(|node| node / 2));
        }
    }
    positions.sort_unstable();
    positions.dedup();
    positions
}

/// For each change, what [`super::emit`](fn@super::emit) makes of it that
/// [`dependencies`] reads.
#[derive(Clone, Copy)]
struct Rebuilds<'r> {
    /// Whether it alters a type so that a column still using it makes it
    /// fail.
    types: &'r [bool],
    /// Whether it rebuilds a foreign key.
    foreign_keys: &'r [bool],
    /// Whether it rebuilds a constraint or an index, a key among them: of
    /// what a foreign key needs, only the keys it references are
    /// constraints or indexes.
    members: &'r [bool],
}

/// Every `(before, after)` pair of change statements ([`order`], Edges and
/// Deferral), whichever changes are deferred.
fn dependencies(
    changes: &[Change],
    base: &Side,
    target: &Side,
    rebuilds: Rebuilds,
) -> Vec<Dependency> {
    let reshaped_types = rebuilds.types;
    let targets = target_entities(changes, target);
    let bases: Vec<Vec<usize>> = changes
        .iter()
        .zip(&targets)
        .map(
            |(change, matched)| match (change.op(), change.reconciled_from()) {
                (ChangeOp::Create, _) => Vec::new(),
                (ChangeOp::Drop, _) => base.at(change.identity()),
                (ChangeOp::Alter, Some(renamed)) => base.at(renamed),
                (ChangeOp::Alter, None) => base.paired(change.identity(), target, matched),
            },
        )
        .collect();
    let made = makers(&targets, target);
    let mut dropped = vec![Vec::new(); base.entities.len()];
    let mut reshaped = vec![Vec::new(); base.entities.len()];
    for (position, (change, entities)) in changes.iter().zip(&bases).enumerate() {
        for &entity in entities {
            match change.op() {
                ChangeOp::Drop => dropped[entity].push(position),
                ChangeOp::Alter
                    if reshaped_types[position]
                        || reshapes_for_readers(base.entities[entity].address.kind) =>
                {
                    reshaped[entity].push(position);
                }
                ChangeOp::Create | ChangeOp::Alter => {}
            }
        }
    }
    let mut dependencies = Vec::new();
    let mut add = |before: Statement, after: Statement| dependencies.push((before, after));
    for (position, entities) in targets.iter().enumerate() {
        let creating = changes[position].op() == ChangeOp::Create;
        let kind = changes[position].identity().kind();
        for &entity in entities {
            let create_needs = creating.then_some(&target.create_needs[entity]);
            for &(needed, lookup) in target.needs[entity]
                .iter()
                .chain(create_needs.into_iter().flatten())
            {
                let provided = if lookup == Lookup::Relation {
                    Part::Closing
                } else {
                    Part::Opening
                };
                let needing = if read_by_closing(kind, lookup) {
                    Part::Closing
                } else {
                    Part::Opening
                };
                if lookup == Lookup::Preceding && changes[position].op() != ChangeOp::Create {
                    continue;
                }
                for &provider in &made[needed] {
                    add((provider, provided), (position, needing));
                }
            }
        }
    }
    for (position, entities) in bases.iter().enumerate() {
        let dropping = changes[position].op() == ChangeOp::Drop;
        for &entity in entities {
            for &(needed, lookup) in &base.needs[entity] {
                if lookup == Lookup::Preceding || (lookup == Lookup::Column && dropping) {
                    continue;
                }
                let releasing = match lookup {
                    Lookup::Relation | Lookup::Columns | Lookup::Key => Part::Opening,
                    _ => Part::Closing,
                };
                for &provider in &dropped[needed] {
                    add((position, releasing), (provider, Part::Closing));
                }
                for &provider in &reshaped[needed] {
                    if dropping || (rebuilds.foreign_keys[position] && rebuilds.members[provider]) {
                        add((position, releasing), (provider, Part::Opening));
                    }
                }
            }
        }
    }
    let mut takers: HashMap<&CatalogName, Vec<usize>> = HashMap::new();
    for (position, entities) in targets.iter().enumerate() {
        for &entity in entities {
            for catalog_name in &target.entities[entity].names {
                takers.entry(catalog_name).or_default().push(position);
            }
        }
    }
    for (position, entities) in bases.iter().enumerate() {
        let freeing = match changes[position].op() {
            ChangeOp::Drop => Part::Closing,
            ChangeOp::Create | ChangeOp::Alter => Part::Opening,
        };
        for &entity in entities {
            for catalog_name in &base.entities[entity].names {
                for &taker in takers.get(catalog_name).into_iter().flatten() {
                    add((position, freeing), (taker, Part::Opening));
                }
            }
        }
    }
    dependencies
}

/// For each change, the target entities it matches ([`order`],
/// Matching); none for a drop.
fn target_entities(changes: &[Change], target: &Side) -> Vec<Vec<usize>> {
    changes
        .iter()
        .map(|change| match change.op() {
            ChangeOp::Drop => Vec::new(),
            ChangeOp::Create | ChangeOp::Alter => target.at(change.identity()),
        })
        .collect()
}

/// For each target entity, the positions of the changes that create or
/// alter it, from [`target_entities`].
fn makers(targets: &[Vec<usize>], target: &Side) -> Vec<Vec<usize>> {
    let mut made = vec![Vec::new(); target.entities.len()];
    for (position, entities) in targets.iter().enumerate() {
        for &entity in entities {
            made[entity].push(position);
        }
    }
    made
}

/// For each change of `changes`, the positions of the changes that create
/// or alter what its target entity needs ([`order`], Edges), and none for
/// a drop: the target side of the edges [`order`] draws, read as if
/// nothing were deferred ([`super::filter_selection`](fn@super::filter_selection)).
/// A created table's [`Entity::create_needs`] are left out: they are its
/// columns' needs, and its columns' changes go with it.
pub(super) fn prerequisites(
    changes: &[Change],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Vec<Vec<usize>> {
    let target = Side::of(target_schemas, target_extensions, &Renames::default());
    let targets = target_entities(changes, &target);
    let made = makers(&targets, &target);
    targets
        .iter()
        .map(|entities| {
            entities
                .iter()
                .flat_map(|&entity| &target.needs[entity])
                .flat_map(|&(needed, _)| made[needed].iter().copied())
                .collect()
        })
        .collect()
}

/// Whether an alter of an entity of `kind` can change what a reader of it
/// sees — a column's type, a key rebuilt, a routine replaced, a view's
/// columns — so that a reader still in place makes it fail ([`order`],
/// Edges). A type's alter does so only as `reshaped_types` tells.
fn reshapes_for_readers(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::Column
            | EntityKind::Constraint
            | EntityKind::Index
            | EntityKind::Function
            | EntityKind::View
            | EntityKind::MaterializedView
    )
}

/// How a change addresses an entity: an extension by its name alone,
/// every other kind by kind, schema, table, and name ([`order`],
/// Matching).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Address {
    kind: EntityKind,
    schema: String,
    table: Option<String>,
    name: String,
}

impl Address {
    fn of(identity: &EntityIdentity) -> Self {
        let schema = match identity.kind() {
            EntityKind::Extension => String::new(),
            _ => identity.schema().as_str().to_owned(),
        };
        Self {
            kind: identity.kind(),
            schema,
            table: identity
                .parent_table()
                .map(|table| table.as_str().to_owned()),
            name: identity.name().as_str().to_owned(),
        }
    }
}

/// What one entity provides or needs, keyed by base-or-target names of
/// its own model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Lookup {
    /// A schema, by name.
    Schema,
    /// A table, view, or materialized view, by `schema.name`.
    Relation,
    /// Every column of a table, by `schema.table`.
    Columns,
    /// One column, by `schema.table.column`.
    Column,
    /// Every primary key, unique constraint, and unique index of a table,
    /// by `schema.table`.
    Key,
    /// The sequences owned by a column, by `schema.table.column`.
    Owned,
    /// A column as the predecessor of its table's next column, by
    /// `schema.table.column`: a created column follows the change of the
    /// column before it ([`order`], Edges).
    Preceding,
    /// A function, by `schema.name`.
    Function,
    /// A type, by its `format_type()` spelling.
    Type,
    /// Every extension.
    Extension,
}

type Need = (Lookup, String);

/// A catalog name space a name is unique within ([`order`], Edges).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Catalog {
    Class,
    Type,
    Proc,
}

/// A name within a catalog name space: the schema as the change addresses
/// it, the name, and a routine's input argument types.
type CatalogName = (Catalog, String, String, Vec<String>);

/// One model entity as ordering sees it.
struct Entity {
    address: Address,
    id: EntityId,
    /// A routine's input argument types; empty for every other kind.
    signature: Vec<String>,
    names: Vec<CatalogName>,
    provides: Vec<Need>,
    needs: Vec<Need>,
    /// What its create needs besides `needs`: a table's columns' needs,
    /// since the create lists its columns ([`order`], Edges).
    create_needs: Vec<Need>,
}

impl Entity {
    fn new(kind: EntityKind, schema: &str, table: Option<&str>, name: &str, id: &EntityId) -> Self {
        Self {
            address: Address {
                kind,
                schema: schema.to_owned(),
                table: table.map(str::to_owned),
                name: name.to_owned(),
            },
            id: id.clone(),
            signature: Vec::new(),
            names: Vec::new(),
            provides: Vec::new(),
            needs: Vec::new(),
            create_needs: Vec::new(),
        }
    }

    /// Takes its own name in `catalog`, in the schema it is addressed by.
    fn named(mut self, catalog: Catalog) -> Self {
        let catalog_name = (
            catalog,
            self.address.schema.clone(),
            self.address.name.clone(),
            self.signature.clone(),
        );
        self.names.push(catalog_name);
        self
    }

    /// A function or procedure: keyed by its input argument types, and
    /// named in `pg_proc` with them.
    fn routine(mut self, input_types: Vec<&str>) -> Self {
        self.signature = input_types.into_iter().map(str::to_owned).collect();
        self.named(Catalog::Proc)
    }

    fn provides(mut self, lookup: Lookup, key: impl Into<String>) -> Self {
        self.provides.push((lookup, key.into()));
        self
    }

    fn needs(mut self, lookup: Lookup, key: impl Into<String>) -> Self {
        self.needs.push((lookup, key.into()));
        self
    }

    fn needs_references<'r>(
        self,
        lookup: Lookup,
        references: impl IntoIterator<Item = &'r Reference>,
    ) -> Self {
        references.into_iter().fold(self, |entity, reference| {
            entity.needs(lookup, reference.qualified_name())
        })
    }

    /// The type each `dataType` names, if the model holds it ([`order`],
    /// Edges); a built-in or extension type matches no provider.
    fn needs_types<'t>(self, data_types: impl IntoIterator<Item = &'t DataType>) -> Self {
        data_types.into_iter().fold(self, |entity, data_type| {
            let mut spelled = data_type.as_str();
            while let Some(element) = spelled.strip_suffix("[]") {
                spelled = element;
            }
            entity.needs(Lookup::Type, spelled)
        })
    }

    /// Takes on, for its create alone, the types and owned sequences that
    /// `listed` need: the entities its create lists, a table's columns
    /// ([`order`], Edges).
    fn creates_with(mut self, listed: &[Entity]) -> Self {
        let needs = listed.iter().flat_map(|entity| &entity.needs);
        self.create_needs.extend(
            needs
                .filter(|(lookup, _)| matches!(lookup, Lookup::Type | Lookup::Owned))
                .cloned(),
        );
        self
    }
}

/// `schema.name` as `format_type()` prints a type there: each identifier
/// bare when `quote_identifier()` leaves it so, else double-quoted with
/// its quotes doubled.
fn type_spelling(schema: &str, name: &str) -> String {
    format!("{}.{}", quote_identifier(schema), quote_identifier(name))
}

/// The schema, table, and materialized view renames of a change set
/// (reconciled alters), from base name to target name; a member of a
/// renamed owner is addressed by the owner's target name.
#[derive(Default)]
struct Renames {
    schemas: HashMap<String, String>,
    relations: HashMap<(String, String), String>,
}

impl Renames {
    fn of(changes: &[Change]) -> Self {
        let mut renames = Self::default();
        for change in changes {
            let Some(base) = change.reconciled_from() else {
                continue;
            };
            let target = change.identity().name().as_str().to_owned();
            match change.identity().kind() {
                EntityKind::Schema => {
                    renames
                        .schemas
                        .insert(base.name().as_str().to_owned(), target);
                }
                EntityKind::Table | EntityKind::MaterializedView => {
                    let key = (
                        base.schema().as_str().to_owned(),
                        base.name().as_str().to_owned(),
                    );
                    renames.relations.insert(key, target);
                }
                _ => {}
            }
        }
        renames
    }

    fn schema<'n>(&'n self, name: &'n str) -> &'n str {
        self.schemas.get(name).map_or(name, String::as_str)
    }

    fn relation<'n>(&'n self, schema: &str, name: &'n str) -> &'n str {
        self.relations
            .get(&(schema.to_owned(), name.to_owned()))
            .map_or(name, String::as_str)
    }
}

/// One model's entities, what each needs and by which lookup, and where
/// each is addressed.
struct Side {
    entities: Vec<Entity>,
    needs: Vec<Vec<(usize, Lookup)>>,
    /// [`Entity::create_needs`], resolved as `needs` are.
    create_needs: Vec<Vec<(usize, Lookup)>>,
    addresses: HashMap<Address, Vec<usize>>,
}

impl Side {
    fn of(schemas: &[SchemaModel], extensions: &[Extension], renames: &Renames) -> Self {
        let mut entities = Vec::new();
        for schema in schemas {
            collect_schema(&mut entities, schema, renames);
        }
        for extension in extensions {
            entities.push(
                Entity::new(
                    EntityKind::Extension,
                    "",
                    None,
                    extension.name().as_str(),
                    extension.id(),
                )
                .provides(Lookup::Extension, "")
                .needs(Lookup::Schema, extension.install_schema().qualified_name()),
            );
        }
        let mut providers: HashMap<&Need, Vec<usize>> = HashMap::new();
        for (position, entity) in entities.iter().enumerate() {
            for provided in &entity.provides {
                providers.entry(provided).or_default().push(position);
            }
        }
        let resolve = |needs: &[Need]| -> Vec<(usize, Lookup)> {
            needs
                .iter()
                .flat_map(|need| {
                    let providers = providers.get(need).into_iter().flatten();
                    providers.map(move |&provider| (provider, need.0))
                })
                .collect()
        };
        let needs = entities
            .iter()
            .map(|entity| resolve(&entity.needs))
            .collect();
        let create_needs = entities
            .iter()
            .map(|entity| resolve(&entity.create_needs))
            .collect();
        let mut addresses: HashMap<Address, Vec<usize>> = HashMap::new();
        for (position, entity) in entities.iter().enumerate() {
            addresses
                .entry(entity.address.clone())
                .or_default()
                .push(position);
        }
        Self {
            entities,
            needs,
            create_needs,
            addresses,
        }
    }

    fn addressed(&self, identity: &EntityIdentity) -> impl Iterator<Item = usize> + '_ {
        self.addresses
            .get(&Address::of(identity))
            .into_iter()
            .flatten()
            .copied()
    }

    /// The entity `identity` addresses and identifies ([`order`],
    /// Matching).
    fn at(&self, identity: &EntityIdentity) -> Vec<usize> {
        self.addressed(identity)
            .filter(|&entity| self.entities[entity].id == *identity.id())
            .collect()
    }

    /// The base entity a paired alter's `identity` addresses: the one with
    /// the input argument types of a `target` entity it `matched`
    /// ([`order`], Matching).
    fn paired(&self, identity: &EntityIdentity, target: &Side, matched: &[usize]) -> Vec<usize> {
        self.addressed(identity)
            .filter(|&entity| {
                matched.iter().any(|&other| {
                    target.entities[other].signature == self.entities[entity].signature
                })
            })
            .collect()
    }
}

fn collect_schema(entities: &mut Vec<Entity>, schema: &SchemaModel, renames: &Renames) {
    let base = schema.name().as_str();
    let at = renames.schema(base);
    entities.push(
        Entity::new(EntityKind::Schema, base, None, base, schema.id())
            .provides(Lookup::Schema, base),
    );
    let member = |kind: EntityKind, name: &ObjectName, id: &EntityId| {
        Entity::new(kind, at, None, name.as_str(), id)
            .needs(Lookup::Schema, base)
            .needs(Lookup::Extension, "")
    };
    let qualified = |name: &ObjectName| format!("{base}.{}", name.as_str());
    let spelled = |name: &ObjectName| type_spelling(base, name.as_str());
    for sequence in schema.sequences() {
        let entity =
            member(EntityKind::Sequence, sequence.name(), sequence.id()).named(Catalog::Class);
        entities.push(match sequence.owned_by() {
            Some(owner) => entity
                .provides(Lookup::Owned, owner.qualified_name())
                .needs(Lookup::Column, owner.qualified_name()),
            None => entity,
        });
    }
    for enum_type in schema.enum_types() {
        entities.push(
            member(EntityKind::Enum, enum_type.name(), enum_type.id())
                .named(Catalog::Type)
                .provides(Lookup::Type, spelled(enum_type.name())),
        );
    }
    for domain in schema.domain_types() {
        entities.push(
            member(EntityKind::Domain, domain.name(), domain.id())
                .named(Catalog::Type)
                .provides(Lookup::Type, spelled(domain.name()))
                .needs_types([domain.base_type()]),
        );
    }
    for composite in schema.composite_types() {
        entities.push(
            member(EntityKind::Composite, composite.name(), composite.id())
                .named(Catalog::Class)
                .named(Catalog::Type)
                .provides(Lookup::Type, spelled(composite.name()))
                .needs_types(composite.attributes().iter().map(|a| a.data_type())),
        );
    }
    for table in schema.tables() {
        let mut members = Vec::new();
        collect_table_members(&mut members, table, at, &qualified(table.name()), renames);
        let columns = &members[..table.columns().len()];
        entities.push(
            member(EntityKind::Table, table.name(), table.id())
                .named(Catalog::Class)
                .named(Catalog::Type)
                .provides(Lookup::Relation, qualified(table.name()))
                .provides(Lookup::Type, spelled(table.name()))
                .needs_references(Lookup::Columns, table.partition_of())
                .creates_with(columns),
        );
        entities.append(&mut members);
    }
    for view in schema.views() {
        entities.push(
            member(EntityKind::View, view.name(), view.id())
                .named(Catalog::Class)
                .named(Catalog::Type)
                .provides(Lookup::Relation, qualified(view.name()))
                .provides(Lookup::Type, spelled(view.name()))
                .needs_references(Lookup::Relation, view.dependencies())
                .needs_references(Lookup::Columns, view.dependencies())
                .needs_types(view.columns().iter().map(|c| c.data_type())),
        );
    }
    for materialized_view in schema.materialized_views() {
        let name = materialized_view.name();
        entities.push(
            member(EntityKind::MaterializedView, name, materialized_view.id())
                .named(Catalog::Class)
                .named(Catalog::Type)
                .provides(Lookup::Relation, qualified(name))
                .provides(Lookup::Type, spelled(name))
                .needs_references(Lookup::Relation, materialized_view.dependencies())
                .needs_references(Lookup::Columns, materialized_view.dependencies())
                .needs_types(materialized_view.columns().iter().map(|c| c.data_type())),
        );
        let owner = renames.relation(at, name.as_str());
        for index in materialized_view.indexes() {
            entities.push(index_entity(index, at, owner, &qualified(name)));
        }
    }
    for function in schema.functions() {
        entities.push(
            member(EntityKind::Function, function.name(), function.id())
                .routine(input_argument_types(function.arguments()))
                .provides(Lookup::Function, qualified(function.name()))
                .needs_types(function.arguments().iter().map(|a| a.data_type()))
                .needs_types([function.return_type()]),
        );
    }
    for procedure in schema.procedures() {
        entities.push(
            member(EntityKind::Procedure, procedure.name(), procedure.id())
                .routine(input_argument_types(procedure.arguments()))
                .needs_types(procedure.arguments().iter().map(|a| a.data_type())),
        );
    }
}

/// A table's columns, constraints, indexes, triggers, and RLS policies;
/// `at` is the schema and the table's owner name as changes address them,
/// `qualified` its `schema.table` in its own model.
fn collect_table_members(
    entities: &mut Vec<Entity>,
    table: &Table,
    at: &str,
    qualified: &str,
    renames: &Renames,
) {
    let owner = renames.relation(at, table.name().as_str());
    let member = |kind: EntityKind, name: &ObjectName, id: &EntityId| {
        Entity::new(kind, at, Some(owner), name.as_str(), id)
            .needs(Lookup::Relation, qualified)
            .needs(Lookup::Extension, "")
    };
    let mut preceding: Option<String> = None;
    for column in table.columns() {
        let column_name = format!("{qualified}.{}", column.name().as_str());
        let entity = member(EntityKind::Column, column.name(), column.id())
            .provides(Lookup::Columns, qualified)
            .provides(Lookup::Column, column_name.clone())
            .provides(Lookup::Preceding, column_name.clone())
            .needs(Lookup::Owned, column_name.clone())
            .needs_types([column.data_type()]);
        entities.push(match preceding.replace(column_name) {
            Some(before) => entity.needs(Lookup::Preceding, before),
            None => entity,
        });
    }
    for constraint in table.constraints() {
        let entity = member(EntityKind::Constraint, constraint.name(), constraint.id())
            .needs(Lookup::Columns, qualified);
        entities.push(match constraint.kind() {
            ConstraintKind::PrimaryKey { .. } | ConstraintKind::Unique { .. } => entity
                .named(Catalog::Class)
                .provides(Lookup::Key, qualified),
            ConstraintKind::Exclusion { .. } => entity.named(Catalog::Class),
            ConstraintKind::ForeignKey {
                referenced_table, ..
            } => entity.needs(Lookup::Key, referenced_table.qualified_name()),
            ConstraintKind::Check(_) => entity,
        });
    }
    for index in table.indexes() {
        entities.push(index_entity(index, at, owner, qualified));
    }
    for trigger in table.triggers() {
        entities.push(
            member(EntityKind::Trigger, trigger.name(), trigger.id())
                .needs(Lookup::Columns, qualified)
                .needs(Lookup::Function, trigger.function().qualified_name())
                .needs_references(Lookup::Relation, trigger.constraint_table()),
        );
    }
    for policy in table.rls_policies() {
        entities.push(
            member(EntityKind::RlsPolicy, policy.name(), policy.id())
                .needs(Lookup::Columns, qualified),
        );
    }
}

/// An index of the table or materialized view `qualified`, addressed
/// under `owner` in schema `at`.
fn index_entity(index: &Index, at: &str, owner: &str, qualified: &str) -> Entity {
    let entity = Entity::new(
        EntityKind::Index,
        at,
        Some(owner),
        index.name().as_str(),
        index.id(),
    )
    .named(Catalog::Class)
    .needs(Lookup::Relation, qualified)
    .needs(Lookup::Extension, "")
    .needs(Lookup::Columns, qualified);
    if index.unique() {
        entity.provides(Lookup::Key, qualified)
    } else {
        entity
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddl::{Change, WarningKind, diff};
    use crate::model::{
        AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, Column, ColumnGenerationRule,
        ColumnOrExpression, CompositeAttribute, CompositeType, Constraint, ConstraintKind,
        ConstraintTriggerDetails, DataType, Deferrability, Definition, DeleteAction, DomainType,
        EnumType, ExclusionElement, ExtensionVersion, Function, Index, IndexColumn, Language,
        MatchType, MaterializedView, ObjectName, ParallelSafety, PartitionMembership,
        PolicyCommand, Procedure, Reference, ReferentialAction, RlsPolicy, RoutineSecurity,
        RowSecurity, Sequence, SourceCode, Table, Trigger, TriggerEvent, TriggerLevel,
        TriggerTiming, View, ViewColumn, Volatility,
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

    fn reference(qualified_name: &str) -> Reference {
        Reference::new(qualified_name, false).unwrap()
    }

    fn column(name_value: &str, type_value: &str) -> Column {
        Column::new(
            id(&format!("col_{name_value}")),
            name(name_value),
            data_type(type_value),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        )
    }

    fn primary_key(name_value: &str, column_name: &str) -> Constraint {
        Constraint::new(
            id(&format!("con_{name_value}")),
            name(name_value),
            ConstraintKind::PrimaryKey {
                columns: vec![column_name.to_string()],
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        )
    }

    fn foreign_key(name_value: &str, column_name: &str, referenced: &str) -> Constraint {
        Constraint::new(
            id(&format!("con_{name_value}")),
            name(name_value),
            ConstraintKind::ForeignKey {
                columns: vec![column_name.to_string()],
                referenced_table: reference(referenced),
                referenced_columns: vec!["id".to_string()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        )
    }

    fn index(name_value: &str, column_name: &str, unique: bool) -> Index {
        Index::new(
            id(&format!("idx_{name_value}")),
            name(name_value),
            unique,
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

    fn trigger_enabled(name_value: &str, function: &str, enabled: bool) -> Trigger {
        Trigger::new(
            id(&format!("trg_{name_value}")),
            name(name_value),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            reference(function),
            vec![],
            None,
            None,
            None,
            None,
            enabled,
            None,
            None,
        )
    }

    fn trigger(name_value: &str, function: &str, constraint_table: Option<&str>) -> Trigger {
        Trigger::new(
            id(&format!("trg_{name_value}")),
            name(name_value),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            reference(function),
            vec![],
            None,
            None,
            None,
            None,
            true,
            constraint_table.map(|table| {
                ConstraintTriggerDetails::new(Deferrability::NotDeferrable, Some(reference(table)))
            }),
            None,
        )
    }

    fn policy(name_value: &str) -> RlsPolicy {
        RlsPolicy::new(
            id(&format!("pol_{name_value}")),
            name(name_value),
            true,
            PolicyCommand::All,
            vec![],
            Some("true".to_string()),
            None,
            None,
        )
    }

    #[derive(Default)]
    struct TableParts {
        columns: Vec<Column>,
        constraints: Vec<Constraint>,
        indexes: Vec<Index>,
        triggers: Vec<Trigger>,
        policies: Vec<RlsPolicy>,
        partition_of: Option<String>,
    }

    fn table(id_value: &str, name_value: &str, parts: TableParts) -> Table {
        Table::new(
            id(id_value),
            name(name_value),
            None,
            false,
            parts.columns,
            parts.constraints,
            parts.indexes,
            parts.triggers,
            RowSecurity::new(false, false),
            parts.policies,
            None,
            parts
                .partition_of
                .map(|parent| PartitionMembership::new(reference(&parent), "DEFAULT", true)),
        )
    }

    fn plain_table(name_value: &str, columns: &[(&str, &str)]) -> Table {
        table(
            &format!("tbl_{name_value}"),
            name_value,
            TableParts {
                columns: columns.iter().map(|&(n, t)| column(n, t)).collect(),
                ..TableParts::default()
            },
        )
    }

    fn view_columns(types: &[&str]) -> Vec<ViewColumn> {
        types
            .iter()
            .enumerate()
            .map(|(position, type_value)| {
                ViewColumn::new(name(&format!("c{position}")), data_type(type_value), None)
            })
            .collect()
    }

    fn view(id_value: &str, name_value: &str, reads: &[&str], types: &[&str]) -> View {
        View::new(
            id(id_value),
            name(name_value),
            view_columns(types),
            Definition::new(format!("SELECT /* {} */ 1", reads.join(", "))).unwrap(),
            reads.iter().map(|qualified| reference(qualified)).collect(),
            None,
            false,
            false,
            None,
        )
    }

    fn materialized_view(name_value: &str, reads: &[&str], types: &[&str]) -> MaterializedView {
        indexed_materialized_view(
            &format!("mv_{name_value}"),
            name_value,
            reads,
            types,
            vec![],
        )
    }

    fn indexed_materialized_view(
        id_value: &str,
        name_value: &str,
        reads: &[&str],
        types: &[&str],
        indexes: Vec<Index>,
    ) -> MaterializedView {
        MaterializedView::new(
            id(id_value),
            name(name_value),
            view_columns(types),
            Definition::new("SELECT 1").unwrap(),
            reads.iter().map(|qualified| reference(qualified)).collect(),
            true,
            indexes,
            None,
        )
    }

    fn input_arguments(types: &[&str]) -> Vec<Argument> {
        types
            .iter()
            .map(|type_value| Argument::new(None, data_type(type_value), ArgumentMode::In, None))
            .collect()
    }

    fn function(id_value: &str, name_value: &str, arguments: &[&str], returns: &str) -> Function {
        Function::new(
            id(id_value),
            name(name_value),
            input_arguments(arguments),
            data_type(returns),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn procedure(id_value: &str, name_value: &str, arguments: &[&str]) -> Procedure {
        Procedure::new(
            id(id_value),
            name(name_value),
            input_arguments(arguments),
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn enum_type(id_value: &str, name_value: &str) -> EnumType {
        EnumType::new(id(id_value), name(name_value), vec!["a".to_string()], None)
    }

    fn domain(id_value: &str, name_value: &str, base: &str) -> DomainType {
        DomainType::new(
            id(id_value),
            name(name_value),
            data_type(base),
            None,
            false,
            None,
            vec![],
            None,
        )
    }

    fn composite(id_value: &str, name_value: &str, types: &[&str]) -> CompositeType {
        CompositeType::new(
            id(id_value),
            name(name_value),
            types
                .iter()
                .enumerate()
                .map(|(position, type_value)| {
                    CompositeAttribute::new(
                        name(&format!("a{position}")),
                        data_type(type_value),
                        None,
                        None,
                    )
                })
                .collect(),
            None,
        )
    }

    fn sequence(id_value: &str, name_value: &str, owned_by: Option<&str>) -> Sequence {
        Sequence::new(
            id(id_value),
            name(name_value),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            owned_by.map(reference),
            None,
        )
    }

    fn extension(name_value: &str, install_schema: &str) -> Extension {
        Extension::new(
            id(&format!("ext_{name_value}")),
            name(name_value),
            ExtensionVersion::new("1.6").unwrap(),
            true,
            reference(install_schema),
            None,
        )
    }

    #[derive(Default)]
    struct Parts {
        sequences: Vec<Sequence>,
        enums: Vec<EnumType>,
        domains: Vec<DomainType>,
        composites: Vec<CompositeType>,
        tables: Vec<Table>,
        views: Vec<View>,
        materialized_views: Vec<MaterializedView>,
        functions: Vec<Function>,
        procedures: Vec<Procedure>,
    }

    fn schema(name_value: &str, parts: Parts) -> SchemaModel {
        schema_with_id(&format!("sch_{name_value}"), name_value, parts)
    }

    fn schema_with_id(id_value: &str, name_value: &str, parts: Parts) -> SchemaModel {
        SchemaModel::new(
            id(id_value),
            name(name_value),
            None,
            parts.sequences,
            parts.enums,
            parts.domains,
            parts.composites,
            parts.tables,
            parts.views,
            parts.materialized_views,
            parts.functions,
            parts.procedures,
        )
    }

    /// `"<kind> <schema>.[<table>.]<name>"`.
    fn identity_label(identity: &EntityIdentity) -> String {
        let table = identity
            .parent_table()
            .map(|table| format!("{}.", table.as_str()))
            .unwrap_or_default();
        format!(
            "{:?} {}.{table}{}",
            identity.kind(),
            identity.schema().as_str(),
            identity.name().as_str()
        )
    }

    /// `"<op> <kind> <schema>.[<table>.]<name>"`.
    fn label(change: &Change) -> String {
        format!("{:?} {}", change.op(), identity_label(change.identity()))
    }

    fn labels(change_set: &ChangeSet) -> Vec<String> {
        change_set.changes().iter().map(label).collect()
    }

    fn ordered(
        base: &[SchemaModel],
        base_extensions: &[Extension],
        target: &[SchemaModel],
        target_extensions: &[Extension],
    ) -> ChangeSet {
        order(
            diff(base, base_extensions, target, target_extensions),
            base,
            base_extensions,
            target,
            target_extensions,
        )
        .expect("an acyclic pair of models orders")
    }

    fn created(target: &[SchemaModel]) -> ChangeSet {
        ordered(&[], &[], target, &[])
    }

    fn dropped(base: &[SchemaModel]) -> ChangeSet {
        ordered(base, &[], &[], &[])
    }

    #[track_caller]
    fn assert_before(change_set: &ChangeSet, first: &str, then: &str) {
        let labels = labels(change_set);
        let position = |wanted: &str| {
            labels
                .iter()
                .position(|label| label == wanted)
                .unwrap_or_else(|| panic!("{wanted} is not in {labels:#?}"))
        };
        assert!(
            position(first) < position(then),
            "{first} must precede {then}: {labels:#?}"
        );
    }

    fn pk_table(name_value: &str) -> Table {
        table(
            &format!("tbl_{name_value}"),
            name_value,
            TableParts {
                columns: vec![column("id", "integer")],
                constraints: vec![primary_key(&format!("{name_value}_pkey"), "id")],
                ..TableParts::default()
            },
        )
    }

    #[test]
    fn extensions_precede_and_outlive_every_object_that_may_use_them() {
        let model = vec![schema(
            "public",
            Parts {
                tables: vec![plain_table("notes", &[("body", "public.citext")])],
                ..Parts::default()
            },
        )];
        let extensions = vec![extension("citext", "public")];
        let full = ordered(&[], &[], &model, &extensions);
        assert_before(
            &full,
            "Create Schema public.public",
            "Create Extension public.citext",
        );
        assert_before(
            &full,
            "Create Extension public.citext",
            "Create Table public.notes",
        );
        assert_before(
            &full,
            "Create Extension public.citext",
            "Create Column public.notes.body",
        );
        let removed = ordered(&model, &extensions, &[], &[]);
        assert_before(
            &removed,
            "Drop Column public.notes.body",
            "Drop Extension public.citext",
        );
        assert_before(
            &removed,
            "Drop Extension public.citext",
            "Drop Schema public.public",
        );
        let unchanged_table = vec![schema(
            "public",
            Parts {
                tables: vec![plain_table("notes", &[("id", "integer")])],
                ..Parts::default()
            },
        )];
        let extended = |columns: Vec<Column>, indexes: Vec<Index>| {
            vec![schema(
                "public",
                Parts {
                    tables: vec![table(
                        "tbl_notes",
                        "notes",
                        TableParts {
                            columns,
                            indexes,
                            ..TableParts::default()
                        },
                    )],
                    ..Parts::default()
                },
            )]
        };
        let with_column = extended(
            vec![column("id", "integer"), column("body", "public.citext")],
            vec![],
        );
        assert_before(
            &ordered(&unchanged_table, &[], &with_column, &extensions),
            "Create Extension public.citext",
            "Create Column public.notes.body",
        );
        let with_index = extended(
            vec![column("id", "integer")],
            vec![index("notes_id", "id", false)],
        );
        assert_before(
            &ordered(&unchanged_table, &[], &with_index, &extensions),
            "Create Extension public.citext",
            "Create Index public.notes.notes_id",
        );
    }

    #[test]
    fn a_relocated_extension_leaves_its_schema_before_that_schema_is_dropped() {
        let base = vec![
            schema("new", Parts::default()),
            schema("old", Parts::default()),
        ];
        let target = vec![schema("new", Parts::default())];
        let relocated = ordered(
            &base,
            &[extension("citext", "old")],
            &target,
            &[extension("citext", "new")],
        );
        assert_before(
            &relocated,
            "Alter Extension new.citext",
            "Drop Schema old.old",
        );
    }

    #[test]
    fn a_dropped_schema_waits_for_its_members_held_back_by_their_readers() {
        let base = vec![
            schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", &[("c", "integer")])],
                    ..Parts::default()
                },
            ),
            schema(
                "b",
                Parts {
                    views: vec![view("v_b", "v", &["a.t"], &["integer"])],
                    ..Parts::default()
                },
            ),
        ];
        let removed = dropped(&base);
        assert_before(&removed, "Drop View b.v", "Drop Table a.t");
        assert_before(&removed, "Drop Table a.t", "Drop Schema a.a");
    }

    fn serial_table(default: Option<&str>) -> Table {
        let rule = default.map_or(ColumnGenerationRule::None, |sequence| {
            ColumnGenerationRule::DefaultExpression(format!("nextval('{sequence}'::regclass)"))
        });
        table(
            "tbl_t",
            "t",
            TableParts {
                columns: vec![Column::new(
                    id("col_id"),
                    name("id"),
                    data_type("integer"),
                    None,
                    true,
                    rule,
                    None,
                )],
                ..TableParts::default()
            },
        )
    }

    #[test]
    fn an_owned_sequence_precedes_its_column_and_outlives_its_default() {
        let owned = || Parts {
            sequences: vec![sequence("seq_s", "s", Some("a.t.id"))],
            ..Parts::default()
        };
        let owner = |default: Option<&str>| Parts {
            tables: vec![serial_table(default)],
            ..Parts::default()
        };
        let cross_create = vec![schema("a", owner(Some("b.s"))), schema("b", owned())];
        assert_before(
            &created(&cross_create),
            "Create Sequence b.s",
            "Create Column a.t.id",
        );
        let cross_drop = vec![schema("b", owned()), schema("a", owner(Some("b.s")))];
        assert_before(
            &dropped(&cross_drop),
            "Drop Column a.t.id",
            "Drop Sequence b.s",
        );
        let kept_base = vec![schema(
            "a",
            Parts {
                tables: vec![serial_table(Some("a.s"))],
                ..owned()
            },
        )];
        let kept_target = vec![schema("a", owner(None))];
        assert_before(
            &ordered(&kept_base, &[], &kept_target, &[]),
            "Alter Column a.t.id",
            "Drop Sequence a.s",
        );
    }

    #[test]
    fn a_reader_is_dropped_before_what_it_read_is_reshaped() {
        let retyped = |type_value: &str, reader: bool| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", &[("id", "integer"), ("c", type_value)])],
                    views: reader
                        .then(|| view("v_v", "v", &["a.t"], &["integer"]))
                        .into_iter()
                        .collect(),
                    ..Parts::default()
                },
            )]
        };
        assert_before(
            &ordered(
                &retyped("integer", true),
                &[],
                &retyped("bigint", false),
                &[],
            ),
            "Drop View a.v",
            "Alter Column a.t.c",
        );
        let keyed = |key_column: &str, with_fk: bool| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![
                        table(
                            "tbl_t",
                            "t",
                            TableParts {
                                columns: vec![column("id", "integer"), column("id2", "integer")],
                                constraints: vec![primary_key("t_pkey", key_column)],
                                ..TableParts::default()
                            },
                        ),
                        table(
                            "tbl_u",
                            "u",
                            TableParts {
                                columns: vec![column("fk", "integer")],
                                constraints: with_fk
                                    .then(|| foreign_key("u_fk", "fk", "a.t"))
                                    .into_iter()
                                    .collect(),
                                ..TableParts::default()
                            },
                        ),
                    ],
                    ..Parts::default()
                },
            )]
        };
        assert_before(
            &ordered(&keyed("id", true), &[], &keyed("id2", false), &[]),
            "Drop Constraint a.u.u_fk",
            "Alter Constraint a.t.t_pkey",
        );
        let indexed = |key_column: &str, with_fk: bool| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![
                        table(
                            "tbl_t",
                            "t",
                            TableParts {
                                columns: vec![column("id", "integer"), column("id2", "integer")],
                                indexes: vec![index("t_key", key_column, true)],
                                ..TableParts::default()
                            },
                        ),
                        table(
                            "tbl_u",
                            "u",
                            TableParts {
                                columns: vec![column("fk", "integer")],
                                constraints: with_fk
                                    .then(|| foreign_key("u_fk", "fk", "a.t"))
                                    .into_iter()
                                    .collect(),
                                ..TableParts::default()
                            },
                        ),
                    ],
                    ..Parts::default()
                },
            )]
        };
        assert_before(
            &ordered(&indexed("id", true), &[], &indexed("id2", false), &[]),
            "Drop Constraint a.u.u_fk",
            "Alter Index a.t.t_key",
        );
        let triggered = |returns: &str, with_trigger: bool| {
            vec![
                schema(
                    "a",
                    Parts {
                        functions: vec![function("fn_f", "f", &[], returns)],
                        ..Parts::default()
                    },
                ),
                schema(
                    "b",
                    Parts {
                        tables: vec![table(
                            "tbl_t",
                            "t",
                            TableParts {
                                columns: vec![column("id", "integer")],
                                triggers: with_trigger
                                    .then(|| trigger("t_trg", "a.f", None))
                                    .into_iter()
                                    .collect(),
                                ..TableParts::default()
                            },
                        )],
                        ..Parts::default()
                    },
                ),
            ]
        };
        assert_before(
            &ordered(
                &triggered("trigger", true),
                &[],
                &triggered("event_trigger", false),
                &[],
            ),
            "Drop Trigger b.t.t_trg",
            "Alter Function a.f",
        );
        let materialized = |types: &[&str], reader: bool| {
            vec![
                schema(
                    "a",
                    Parts {
                        materialized_views: vec![materialized_view("m", &[], types)],
                        ..Parts::default()
                    },
                ),
                schema(
                    "b",
                    Parts {
                        views: reader
                            .then(|| view("v_w", "w", &["a.m"], &["integer"]))
                            .into_iter()
                            .collect(),
                        ..Parts::default()
                    },
                ),
            ]
        };
        assert_before(
            &ordered(
                &materialized(&["integer"], true),
                &[],
                &materialized(&["bigint"], false),
                &[],
            ),
            "Drop View b.w",
            "Alter MaterializedView a.m",
        );
        let read_view = |types: &[&str], reader: bool| {
            let mut views = vec![view("v_r", "r", &[], types)];
            if reader {
                views.push(view("v_w", "w", &["a.r"], &["integer"]));
            }
            vec![schema(
                "a",
                Parts {
                    views,
                    ..Parts::default()
                },
            )]
        };
        assert_before(
            &ordered(
                &read_view(&["integer"], true),
                &[],
                &read_view(&["bigint"], false),
                &[],
            ),
            "Drop View a.w",
            "Alter View a.r",
        );
    }

    #[test]
    fn a_drop_orders_against_no_alter_of_a_schema_table_or_type() {
        let commented = |comment: Option<&str>, parts: Parts| {
            vec![SchemaModel::new(
                id("sch_a"),
                name("a"),
                comment.map(str::to_owned),
                parts.sequences,
                parts.enums,
                parts.domains,
                parts.composites,
                parts.tables,
                parts.views,
                parts.materialized_views,
                parts.functions,
                parts.procedures,
            )]
        };
        let reading = |reads: &[&str]| vec![view("v_v", "v", reads, &["integer"])];
        let schema_comment = (
            commented(
                None,
                Parts {
                    tables: vec![plain_table("t", &[("id", "integer")])],
                    views: reading(&["a.t"]),
                    ..Parts::default()
                },
            ),
            commented(
                Some("changed"),
                Parts {
                    views: reading(&[]),
                    ..Parts::default()
                },
            ),
        );
        let table_comment = |comment: Option<&str>, columns: &[(&str, &str)], types: &[&str]| {
            commented(
                None,
                Parts {
                    tables: vec![Table::new(
                        id("tbl_t"),
                        name("t"),
                        comment.map(str::to_owned),
                        false,
                        columns.iter().map(|&(n, t)| column(n, t)).collect(),
                        vec![],
                        vec![],
                        vec![],
                        RowSecurity::new(false, false),
                        vec![],
                        None,
                        None,
                    )],
                    views: vec![view("v_v", "v", &["a.t"], types)],
                    ..Parts::default()
                },
            )
        };
        let table_alter = (
            table_comment(None, &[("id", "integer"), ("c", "integer")], &["integer"]),
            table_comment(Some("changed"), &[("id", "integer")], &["bigint"]),
        );
        let enum_value = |labels: &[&str], columns: &[(&str, &str)], types: &[&str]| {
            commented(
                None,
                Parts {
                    enums: vec![EnumType::new(
                        id("enm_e"),
                        name("e"),
                        labels.iter().map(|&label| label.to_owned()).collect(),
                        None,
                    )],
                    tables: vec![plain_table("t", columns)],
                    views: vec![view("v_v", "v", &["a.t"], types)],
                    ..Parts::default()
                },
            )
        };
        let enum_alter = (
            enum_value(&["x"], &[("id", "integer"), ("c", "a.e")], &["a.e"]),
            enum_value(&["x", "y"], &[("id", "integer")], &["a.e", "integer"]),
        );
        for (base, target) in [schema_comment, table_alter, enum_alter] {
            let changes = diff(&base, &[], &target, &[]);
            assert!(
                changes.changes().iter().any(|c| c.op() == ChangeOp::Drop)
                    && changes.changes().iter().any(|c| c.op() == ChangeOp::Alter),
                "{:#?}",
                labels(&changes)
            );
            order(changes, &base, &[], &target, &[])
                .expect("an alter of a schema, table, or type orders beside a reader's drop");
        }
    }

    #[test]
    fn a_type_name_holding_a_double_quote_is_matched_with_it_doubled() {
        let model = vec![
            schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", &[("c", "b.\"x\"\"y\"")])],
                    ..Parts::default()
                },
            ),
            schema(
                "b",
                Parts {
                    enums: vec![enum_type("enm_xy", "x\"y")],
                    ..Parts::default()
                },
            ),
        ];
        assert_before(
            &created(&model),
            "Create Enum b.x\"y",
            "Create Column a.t.c",
        );
    }

    #[test]
    fn a_sequence_and_a_type_of_one_name_share_no_catalog_name() {
        let target = vec![schema(
            "a",
            Parts {
                sequences: vec![sequence("seq_x", "x", None)],
                ..Parts::default()
            },
        )];
        let enum_x = Parts {
            enums: vec![enum_type("enm_x", "x")],
            ..Parts::default()
        };
        let domain_x = Parts {
            domains: vec![domain("dom_x", "x", "integer")],
            ..Parts::default()
        };
        for base in [enum_x, domain_x] {
            let base = vec![schema("a", base)];
            let changed = ordered(&base, &[], &target, &[]);
            assert_eq!(labels(&changed), labels(&diff(&base, &[], &target, &[])));
            assert_eq!(labels(&changed)[0], "Create Sequence a.x");
        }
    }

    #[test]
    fn a_view_is_dropped_before_and_created_after_the_columns_it_reads() {
        let kept = |columns: &[(&str, &str)], view_types: Option<&[&str]>| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", columns)],
                    views: view_types
                        .map(|types| view("v_v", "v", &["a.t"], types))
                        .into_iter()
                        .collect(),
                    ..Parts::default()
                },
            )]
        };
        let wide = [("id", "integer"), ("c", "integer")];
        let narrow = [("id", "integer")];
        assert_before(
            &ordered(
                &kept(&wide, Some(&["integer"])),
                &[],
                &kept(&narrow, None),
                &[],
            ),
            "Drop View a.v",
            "Drop Column a.t.c",
        );
        assert_before(
            &ordered(
                &kept(&wide, Some(&["integer"])),
                &[],
                &kept(&narrow, Some(&["bigint"])),
                &[],
            ),
            "Alter View a.v",
            "Drop Column a.t.c",
        );
        let reading = vec![
            schema(
                "a",
                Parts {
                    views: vec![view("v_v", "v", &["b.t"], &["integer"])],
                    ..Parts::default()
                },
            ),
            schema(
                "b",
                Parts {
                    tables: vec![plain_table("t", &wide)],
                    ..Parts::default()
                },
            ),
        ];
        assert_before(&created(&reading), "Create Column b.t.c", "Create View a.v");
    }

    #[test]
    fn a_materialized_view_is_dropped_before_the_columns_it_reads() {
        let kept = |columns: &[(&str, &str)], reader: bool| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", columns)],
                    materialized_views: reader
                        .then(|| materialized_view("m", &["a.t"], &["integer"]))
                        .into_iter()
                        .collect(),
                    ..Parts::default()
                },
            )]
        };
        assert_before(
            &ordered(
                &kept(&[("id", "integer"), ("c", "integer")], true),
                &[],
                &kept(&[("id", "integer")], false),
                &[],
            ),
            "Drop MaterializedView a.m",
            "Drop Column a.t.c",
        );
    }

    #[test]
    fn table_members_are_dropped_before_the_columns() {
        let with_members = |parts: TableParts| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![table("tbl_t", "t", parts)],
                    functions: vec![function("fn_f", "f", &[], "trigger")],
                    ..Parts::default()
                },
            )]
        };
        let columns = || vec![column("c1", "integer"), column("c2", "integer")];
        let check = Constraint::new(
            id("con_t_c2_check"),
            name("t_c2_check"),
            ConstraintKind::Check(CheckConstraintDetails::new("(c2 > 0)", false, false).unwrap()),
        );
        let target = with_members(TableParts {
            columns: vec![column("c1", "integer")],
            ..TableParts::default()
        });
        let one_member_each = [
            (
                TableParts {
                    columns: columns(),
                    constraints: vec![check],
                    ..TableParts::default()
                },
                "Drop Constraint a.t.t_c2_check",
            ),
            (
                TableParts {
                    columns: columns(),
                    indexes: vec![index("t_c2", "c2", false)],
                    ..TableParts::default()
                },
                "Drop Index a.t.t_c2",
            ),
            (
                TableParts {
                    columns: columns(),
                    triggers: vec![trigger("t_trg", "a.f", None)],
                    ..TableParts::default()
                },
                "Drop Trigger a.t.t_trg",
            ),
            (
                TableParts {
                    columns: columns(),
                    policies: vec![policy("t_pol")],
                    ..TableParts::default()
                },
                "Drop RlsPolicy a.t.t_pol",
            ),
        ];
        for (base, member) in one_member_each {
            let changed = ordered(&with_members(base), &[], &target, &[]);
            assert_before(&changed, member, "Drop Column a.t.c2");
        }
    }

    #[test]
    fn a_foreign_key_follows_the_key_it_references() {
        let model = vec![
            schema(
                "a",
                Parts {
                    tables: vec![table(
                        "tbl_t",
                        "t",
                        TableParts {
                            columns: vec![column("u_id", "integer"), column("w_id", "integer")],
                            constraints: vec![
                                foreign_key("t_u_fk", "u_id", "b.u"),
                                foreign_key("t_w_fk", "w_id", "b.w"),
                            ],
                            ..TableParts::default()
                        },
                    )],
                    ..Parts::default()
                },
            ),
            schema(
                "b",
                Parts {
                    tables: vec![
                        pk_table("u"),
                        table(
                            "tbl_w",
                            "w",
                            TableParts {
                                columns: vec![column("id", "integer")],
                                indexes: vec![index("w_id_key", "id", true)],
                                ..TableParts::default()
                            },
                        ),
                    ],
                    ..Parts::default()
                },
            ),
        ];
        let full = created(&model);
        assert_before(
            &full,
            "Create Constraint b.u.u_pkey",
            "Create Constraint a.t.t_u_fk",
        );
        assert_before(
            &full,
            "Create Index b.w.w_id_key",
            "Create Constraint a.t.t_w_fk",
        );
        let removed = dropped(&model);
        assert_before(
            &removed,
            "Drop Constraint a.t.t_u_fk",
            "Drop Constraint b.u.u_pkey",
        );
    }

    #[test]
    fn a_trigger_follows_its_function_and_its_constraint_table() {
        let model = vec![
            schema(
                "a",
                Parts {
                    tables: vec![table(
                        "tbl_t",
                        "t",
                        TableParts {
                            columns: vec![column("id", "integer")],
                            triggers: vec![trigger("t_audit", "a.audit", Some("b.u"))],
                            policies: vec![policy("t_all")],
                            ..TableParts::default()
                        },
                    )],
                    functions: vec![function("fn_audit", "audit", &[], "trigger")],
                    ..Parts::default()
                },
            ),
            schema(
                "b",
                Parts {
                    tables: vec![plain_table("u", &[("id", "integer")])],
                    ..Parts::default()
                },
            ),
        ];
        let full = created(&model);
        assert_before(
            &full,
            "Create Function a.audit",
            "Create Trigger a.t.t_audit",
        );
        assert_before(&full, "Create Table b.u", "Create Trigger a.t.t_audit");
        let removed = dropped(&model);
        assert_before(
            &removed,
            "Drop Trigger a.t.t_audit",
            "Drop Function a.audit",
        );
    }

    #[test]
    fn a_partition_follows_its_parent_and_the_parent_columns() {
        let model = vec![schema(
            "a",
            Parts {
                tables: vec![
                    table(
                        "tbl_p1",
                        "p1",
                        TableParts {
                            columns: vec![column("id", "integer")],
                            partition_of: Some("a.p".to_string()),
                            ..TableParts::default()
                        },
                    ),
                    plain_table("p", &[("id", "integer")]),
                ],
                ..Parts::default()
            },
        )];
        let full = created(&model);
        assert_before(&full, "Create Table a.p", "Create Table a.p1");
        assert_before(&full, "Create Column a.p.id", "Create Table a.p1");
        assert_before(&dropped(&model), "Drop Table a.p1", "Drop Table a.p");
    }

    #[test]
    fn a_view_follows_the_relations_it_reads() {
        let model = vec![schema(
            "a",
            Parts {
                views: vec![
                    view("v_1", "v1", &["a.v2"], &["integer"]),
                    view("v_2", "v2", &["a.m2"], &["integer"]),
                ],
                materialized_views: vec![
                    indexed_materialized_view(
                        "mv_m1",
                        "m1",
                        &["a.m2"],
                        &["integer"],
                        vec![index("m1_idx", "c0", false)],
                    ),
                    materialized_view("m2", &["a.t"], &["integer"]),
                ],
                tables: vec![plain_table("t", &[("id", "integer")])],
                ..Parts::default()
            },
        )];
        let full = created(&model);
        assert_before(&full, "Create View a.v2", "Create View a.v1");
        assert_before(&full, "Create MaterializedView a.m2", "Create View a.v2");
        assert_before(
            &full,
            "Create MaterializedView a.m2",
            "Create MaterializedView a.m1",
        );
        assert_before(
            &full,
            "Create MaterializedView a.m1",
            "Create Index a.m1.m1_idx",
        );
        assert_before(&dropped(&model), "Drop View a.v1", "Drop View a.v2");
    }

    #[test]
    fn altered_entities_follow_what_they_read_without_a_cycle() {
        let pair = |column_type: &str| {
            vec![schema(
                "a",
                Parts {
                    views: vec![
                        view("v_1", "v1", &["a.v2"], &[column_type]),
                        view("v_2", "v2", &[], &[column_type]),
                    ],
                    ..Parts::default()
                },
            )]
        };
        let changed = ordered(&pair("integer"), &[], &pair("bigint"), &[]);
        assert_before(&changed, "Alter View a.v2", "Alter View a.v1");
    }

    #[test]
    fn an_overload_family_member_replaced_beside_an_altered_trigger_orders() {
        let with = |argument: &str, enabled: bool| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![table(
                        "tbl_t",
                        "t",
                        TableParts {
                            columns: vec![column("id", "integer")],
                            triggers: vec![trigger_enabled("t_trg", "a.f", enabled)],
                            ..TableParts::default()
                        },
                    )],
                    functions: vec![
                        function("fn_f", "f", &[], "trigger"),
                        function(&format!("fn_f_{argument}"), "f", &[argument], "integer"),
                    ],
                    ..Parts::default()
                },
            )]
        };
        let changed = ordered(&with("integer", true), &[], &with("text", false), &[]);
        assert_before(&changed, "Alter Trigger a.t.t_trg", "Drop Function a.f");
        assert_before(&changed, "Create Function a.f", "Alter Trigger a.t.t_trg");
    }

    #[test]
    fn altered_members_of_one_overload_family_order_without_a_cycle() {
        let family = |returns: &str| {
            vec![schema(
                "a",
                Parts {
                    functions: vec![
                        function("fn_f_integer", "f", &["integer"], returns),
                        function("fn_f_text", "f", &["text"], returns),
                    ],
                    ..Parts::default()
                },
            )]
        };
        let base = family("integer");
        let target = family("bigint");
        let changed = order(diff(&base, &[], &target, &[]), &base, &[], &target, &[])
            .expect("two altered overloads share no catalog name");
        assert_eq!(
            labels(&changed),
            ["Alter Function a.f", "Alter Function a.f"]
        );
    }

    #[test]
    fn a_type_precedes_every_object_typed_by_it() {
        let model = vec![
            schema(
                "a",
                Parts {
                    domains: vec![
                        domain("dom_d1", "d1", "a.d2"),
                        domain("dom_d2", "d2", "integer"),
                    ],
                    composites: vec![
                        composite("cmp_c1", "c1", &["a.c2[]"]),
                        composite("cmp_c2", "c2", &["text"]),
                    ],
                    tables: vec![plain_table(
                        "t",
                        &[
                            ("status", "b.\"Status\""),
                            ("u_row", "b.u"),
                            ("v_row", "a.v"),
                            ("m_row", "a.m"),
                        ],
                    )],
                    views: vec![view("v_v", "v", &[], &["b.e"])],
                    materialized_views: vec![materialized_view("m", &[], &["b.e"])],
                    functions: vec![function("fn_f", "f", &["b.e"], "b.e2")],
                    procedures: vec![procedure("prc_p", "p", &["b.e3[]"])],
                    ..Parts::default()
                },
            ),
            schema(
                "b",
                Parts {
                    enums: vec![
                        enum_type("enm_status", "Status"),
                        enum_type("enm_e", "e"),
                        enum_type("enm_e2", "e2"),
                        enum_type("enm_e3", "e3"),
                    ],
                    tables: vec![plain_table("u", &[("id", "integer")])],
                    ..Parts::default()
                },
            ),
        ];
        let full = created(&model);
        assert_before(&full, "Create Domain a.d2", "Create Domain a.d1");
        assert_before(&full, "Create Composite a.c2", "Create Composite a.c1");
        assert_before(&full, "Create Enum b.Status", "Create Column a.t.status");
        assert_before(&full, "Create Table b.u", "Create Column a.t.u_row");
        assert_before(&full, "Create View a.v", "Create Column a.t.v_row");
        assert_before(
            &full,
            "Create MaterializedView a.m",
            "Create Column a.t.m_row",
        );
        assert_before(&full, "Create Enum b.e", "Create View a.v");
        assert_before(&full, "Create Enum b.e", "Create MaterializedView a.m");
        assert_before(&full, "Create Enum b.e", "Create Function a.f");
        assert_before(&full, "Create Enum b.e2", "Create Function a.f");
        assert_before(&full, "Create Enum b.e3", "Create Procedure a.p");
        assert_before(
            &dropped(&model),
            "Drop Column a.t.status",
            "Drop Enum b.Status",
        );
    }

    #[test]
    fn created_columns_keep_their_table_order_behind_a_column_held_back_by_its_type() {
        let created_columns = |change_set: &ChangeSet| -> Vec<String> {
            labels(change_set)
                .into_iter()
                .filter(|label| label.starts_with("Create Column a.t."))
                .collect()
        };
        let target = |columns: &[(&str, &str)]| {
            vec![
                schema(
                    "a",
                    Parts {
                        tables: vec![plain_table("t", columns)],
                        ..Parts::default()
                    },
                ),
                schema(
                    "b",
                    Parts {
                        enums: vec![enum_type("enm_e", "e")],
                        tables: vec![plain_table("u", &[("id", "integer")])],
                        ..Parts::default()
                    },
                ),
            ]
        };
        let full = created(&target(&[
            ("first", "integer"),
            ("by_enum", "b.e"),
            ("middle", "text"),
            ("by_row", "b.u"),
            ("last", "integer"),
        ]));
        assert_eq!(
            created_columns(&full),
            [
                "Create Column a.t.first",
                "Create Column a.t.by_enum",
                "Create Column a.t.middle",
                "Create Column a.t.by_row",
                "Create Column a.t.last",
            ]
        );
        assert_before(&full, "Create Enum b.e", "Create Column a.t.by_enum");
        assert_before(&full, "Create Table b.u", "Create Column a.t.by_row");

        let base = vec![schema(
            "a",
            Parts {
                tables: vec![plain_table("t", &[("first", "integer")])],
                ..Parts::default()
            },
        )];
        let added = ordered(
            &base,
            &[],
            &target(&[("first", "integer"), ("by_enum", "b.e"), ("last", "text")]),
            &[],
        );
        assert_eq!(
            created_columns(&added),
            ["Create Column a.t.by_enum", "Create Column a.t.last"]
        );
        assert_before(&added, "Create Enum b.e", "Create Column a.t.by_enum");
    }

    #[test]
    fn a_created_table_follows_the_types_and_sequences_its_columns_need() {
        let model = |columns: &[(&str, &str)], other: Parts| {
            vec![
                schema(
                    "a",
                    Parts {
                        tables: vec![plain_table("t", columns)],
                        ..Parts::default()
                    },
                ),
                schema("b", other),
            ]
        };
        let typed = created(&model(
            &[("status", "b.mood")],
            Parts {
                enums: vec![enum_type("enm_mood", "mood")],
                ..Parts::default()
            },
        ));
        assert_before(&typed, "Create Enum b.mood", "Create Table a.t");
        assert_before(&typed, "Create Table a.t", "Create Column a.t.status");
        let owned = created(&model(
            &[("n", "bigint")],
            Parts {
                sequences: vec![sequence("seq_n", "n_seq", Some("a.t.n"))],
                ..Parts::default()
            },
        ));
        assert_before(&owned, "Create Sequence b.n_seq", "Create Table a.t");
    }

    /// A table alter takes on none of its columns' needs: here such a
    /// need on the base side would make the rename wait for the drop of
    /// the type it frees the name of, and that drop wait for the rename.
    #[test]
    fn an_altered_table_takes_on_no_need_of_its_columns() {
        let base = vec![schema(
            "a",
            Parts {
                enums: vec![enum_type("enm_foo", "foo")],
                tables: vec![table(
                    "tbl_bar",
                    "bar",
                    TableParts {
                        columns: vec![column("c", "a.foo")],
                        ..TableParts::default()
                    },
                )],
                ..Parts::default()
            },
        )];
        let target = vec![schema(
            "a",
            Parts {
                tables: vec![table("tbl_bar", "foo", TableParts::default())],
                ..Parts::default()
            },
        )];
        let renamed = ordered(&base, &[], &target, &[]);
        assert_before(&renamed, "Drop Enum a.foo", "Alter Table a.foo");
        assert_before(&renamed, "Drop Column a.foo.c", "Drop Enum a.foo");
        // On the target side such a need would make the rename wait for
        // the enum that takes the name it frees, and that enum wait for
        // the rename.
        let base = vec![schema(
            "a",
            Parts {
                tables: vec![table(
                    "tbl_t",
                    "e",
                    TableParts {
                        columns: vec![column("c", "integer")],
                        ..TableParts::default()
                    },
                )],
                ..Parts::default()
            },
        )];
        let target = vec![schema(
            "a",
            Parts {
                enums: vec![enum_type("enm_e", "e")],
                tables: vec![table(
                    "tbl_t",
                    "t2",
                    TableParts {
                        columns: vec![column("c", "a.e")],
                        ..TableParts::default()
                    },
                )],
                ..Parts::default()
            },
        )];
        let freed = ordered(&base, &[], &target, &[]);
        assert_before(&freed, "Alter Table a.t2", "Create Enum a.e");
        assert_before(&freed, "Create Enum a.e", "Alter Column a.t2.c");
    }

    #[test]
    fn an_altered_or_dropped_column_needs_no_neighbour() {
        let model = |columns: &[(&str, &str)], as_domain: bool| {
            let mut types = Parts::default();
            if as_domain {
                types.domains = vec![domain("dom_x", "x", "integer")];
            } else {
                types.enums = vec![enum_type("enm_x", "x")];
            }
            vec![
                schema(
                    "a",
                    Parts {
                        tables: vec![plain_table("t", columns)],
                        ..Parts::default()
                    },
                ),
                schema("b", types),
            ]
        };
        let swapped = ordered(
            &model(&[("c1", "integer"), ("c2", "b.x")], false),
            &[],
            &model(&[("c1", "b.x"), ("c2", "integer")], true),
            &[],
        );
        assert_before(&swapped, "Alter Column a.t.c2", "Drop Enum b.x");
        assert_before(&swapped, "Create Domain b.x", "Alter Column a.t.c1");
        let dropped_before = ordered(
            &model(&[("c1", "b.x"), ("c2", "integer")], false),
            &[],
            &model(&[("c2", "b.x")], true),
            &[],
        );
        assert_before(&dropped_before, "Drop Column a.t.c1", "Drop Enum b.x");
        assert_before(&dropped_before, "Create Domain b.x", "Alter Column a.t.c2");
    }

    #[test]
    fn a_drop_precedes_a_create_of_the_same_name_in_a_shared_catalog_name_space() {
        let table_t = |indexes: Vec<Index>, constraints: Vec<Constraint>| {
            table(
                "tbl_t",
                "t",
                TableParts {
                    columns: vec![column("id", "integer")],
                    constraints,
                    indexes,
                    ..TableParts::default()
                },
            )
        };
        let exclusion = Constraint::new(
            id("con_t_excl"),
            name("t_excl"),
            ConstraintKind::Exclusion {
                using: AccessMethod::new("gist").unwrap(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column("id".to_string()),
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
        let sequence_x = || Parts {
            sequences: vec![sequence("seq_x", "x", None)],
            ..Parts::default()
        };
        let enum_x = || Parts {
            enums: vec![enum_type("enm_x", "x")],
            ..Parts::default()
        };
        let cases: Vec<(Parts, Parts, &str, &str)> = vec![
            (
                Parts {
                    views: vec![view("v_x", "x", &[], &["integer"])],
                    ..Parts::default()
                },
                Parts {
                    tables: vec![plain_table("x", &[])],
                    ..Parts::default()
                },
                "Drop View a.x",
                "Create Table a.x",
            ),
            (
                Parts {
                    tables: vec![plain_table("x", &[])],
                    ..Parts::default()
                },
                sequence_x(),
                "Drop Table a.x",
                "Create Sequence a.x",
            ),
            (
                Parts {
                    tables: vec![plain_table("x", &[])],
                    ..Parts::default()
                },
                enum_x(),
                "Drop Table a.x",
                "Create Enum a.x",
            ),
            (
                Parts {
                    views: vec![view("v_x", "x", &[], &["integer"])],
                    ..Parts::default()
                },
                sequence_x(),
                "Drop View a.x",
                "Create Sequence a.x",
            ),
            (
                Parts {
                    views: vec![view("v_x", "x", &[], &["integer"])],
                    ..Parts::default()
                },
                enum_x(),
                "Drop View a.x",
                "Create Enum a.x",
            ),
            (
                Parts {
                    materialized_views: vec![materialized_view("x", &[], &["integer"])],
                    ..Parts::default()
                },
                sequence_x(),
                "Drop MaterializedView a.x",
                "Create Sequence a.x",
            ),
            (
                Parts {
                    materialized_views: vec![materialized_view("x", &[], &["integer"])],
                    ..Parts::default()
                },
                enum_x(),
                "Drop MaterializedView a.x",
                "Create Enum a.x",
            ),
            (
                Parts {
                    composites: vec![composite("cmp_x", "x", &["text"])],
                    ..Parts::default()
                },
                sequence_x(),
                "Drop Composite a.x",
                "Create Sequence a.x",
            ),
            (
                Parts {
                    composites: vec![composite("cmp_x", "x", &["text"])],
                    ..Parts::default()
                },
                enum_x(),
                "Drop Composite a.x",
                "Create Enum a.x",
            ),
            (
                Parts {
                    domains: vec![domain("dom_x", "x", "integer")],
                    ..Parts::default()
                },
                enum_x(),
                "Drop Domain a.x",
                "Create Enum a.x",
            ),
            (
                Parts {
                    tables: vec![table_t(vec![index("x", "id", false)], vec![])],
                    ..Parts::default()
                },
                Parts {
                    tables: vec![table_t(vec![], vec![])],
                    ..sequence_x()
                },
                "Drop Index a.t.x",
                "Create Sequence a.x",
            ),
            (
                Parts {
                    tables: vec![table_t(vec![index("t_pkey", "id", true)], vec![])],
                    ..Parts::default()
                },
                Parts {
                    tables: vec![table_t(vec![], vec![primary_key("t_pkey", "id")])],
                    ..Parts::default()
                },
                "Drop Index a.t.t_pkey",
                "Create Constraint a.t.t_pkey",
            ),
            (
                Parts {
                    tables: vec![table_t(vec![index("t_excl", "id", false)], vec![])],
                    ..Parts::default()
                },
                Parts {
                    tables: vec![table_t(vec![], vec![exclusion])],
                    ..Parts::default()
                },
                "Drop Index a.t.t_excl",
                "Create Constraint a.t.t_excl",
            ),
            (
                Parts {
                    procedures: vec![procedure("prc_x", "x", &["integer"])],
                    ..Parts::default()
                },
                Parts {
                    functions: vec![function("fn_x", "x", &["integer"], "integer")],
                    ..Parts::default()
                },
                "Drop Procedure a.x",
                "Create Function a.x",
            ),
        ];
        for (base, target, dropped, created) in cases {
            let changed = ordered(&[schema("a", base)], &[], &[schema("a", target)], &[]);
            assert_before(&changed, dropped, created);
        }
    }

    #[test]
    fn a_renamed_entity_takes_its_new_name_after_the_drop_and_frees_the_old_one_first() {
        let pair = |base: Parts, target: Parts| {
            ordered(&[schema("a", base)], &[], &[schema("a", target)], &[])
        };
        let takes = pair(
            Parts {
                tables: vec![table("tbl_1", "old", TableParts::default())],
                views: vec![view("v_x", "new", &[], &["integer"])],
                ..Parts::default()
            },
            Parts {
                tables: vec![table("tbl_1", "new", TableParts::default())],
                ..Parts::default()
            },
        );
        assert_before(&takes, "Drop View a.new", "Alter Table a.new");
        let frees = pair(
            Parts {
                views: vec![view("v_1", "old", &[], &["integer"])],
                ..Parts::default()
            },
            Parts {
                tables: vec![plain_table("old", &[])],
                views: vec![view("v_1", "new", &[], &["integer"])],
                ..Parts::default()
            },
        );
        assert_before(&frees, "Alter View a.new", "Create Table a.old");
    }

    #[test]
    fn an_alter_releases_what_it_stops_reading_before_that_is_dropped() {
        let base = vec![schema(
            "a",
            Parts {
                tables: vec![plain_table("t", &[("id", "integer")])],
                views: vec![view("v_v", "v", &["a.t"], &["integer"])],
                ..Parts::default()
            },
        )];
        let target = vec![schema(
            "a",
            Parts {
                views: vec![view("v_v", "v", &[], &["integer"])],
                ..Parts::default()
            },
        )];
        assert_before(
            &ordered(&base, &[], &target, &[]),
            "Alter View a.v",
            "Drop Table a.t",
        );
    }

    #[test]
    fn a_renamed_entity_precedes_what_reads_its_new_name() {
        let base = vec![schema(
            "a",
            Parts {
                views: vec![view("v_1", "old", &[], &["integer"])],
                ..Parts::default()
            },
        )];
        let target = vec![schema(
            "a",
            Parts {
                views: vec![
                    view("v_w", "w", &["a.new"], &["integer"]),
                    view("v_1", "new", &[], &["integer"]),
                ],
                ..Parts::default()
            },
        )];
        assert_before(
            &ordered(&base, &[], &target, &[]),
            "Alter View a.new",
            "Create View a.w",
        );
    }

    #[test]
    fn members_of_a_renamed_owner_are_found_under_their_base_names() {
        let renamed_schema = ordered(
            &[schema_with_id(
                "sch_1",
                "old",
                Parts {
                    tables: vec![plain_table("t", &[("id", "integer")])],
                    views: vec![view("v_v", "v", &["old.t"], &["integer"])],
                    ..Parts::default()
                },
            )],
            &[],
            &[schema_with_id("sch_1", "new", Parts::default())],
            &[],
        );
        assert_before(&renamed_schema, "Drop View new.v", "Drop Table new.t");
        let renamed_table = ordered(
            &[schema(
                "a",
                Parts {
                    tables: vec![table(
                        "tbl_1",
                        "old",
                        TableParts {
                            columns: vec![column("c1", "integer"), column("c2", "integer")],
                            indexes: vec![index("old_c2", "c2", false)],
                            ..TableParts::default()
                        },
                    )],
                    ..Parts::default()
                },
            )],
            &[],
            &[schema(
                "a",
                Parts {
                    tables: vec![table(
                        "tbl_1",
                        "new",
                        TableParts {
                            columns: vec![column("c1", "integer")],
                            ..TableParts::default()
                        },
                    )],
                    ..Parts::default()
                },
            )],
            &[],
        );
        assert_before(
            &renamed_table,
            "Drop Index a.new.old_c2",
            "Drop Column a.new.c2",
        );
        let renamed_materialized_view = ordered(
            &[schema(
                "a",
                Parts {
                    materialized_views: vec![indexed_materialized_view(
                        "mv_1",
                        "old",
                        &[],
                        &["integer"],
                        vec![index("x", "c0", false)],
                    )],
                    ..Parts::default()
                },
            )],
            &[],
            &[schema(
                "a",
                Parts {
                    sequences: vec![sequence("seq_x", "x", None)],
                    materialized_views: vec![indexed_materialized_view(
                        "mv_1",
                        "new",
                        &[],
                        &["integer"],
                        vec![],
                    )],
                    ..Parts::default()
                },
            )],
            &[],
        );
        assert_before(
            &renamed_materialized_view,
            "Drop Index a.new.x",
            "Create Sequence a.x",
        );
    }

    /// `billing.invoice`, renamed `table_name` with the id `table_id`, its
    /// key `invoice_pkey` keeping its name, as PostgreSQL's rename keeps
    /// it, and two foreign keys referencing it by its new name.
    fn referenced_table_renamed(table_id: &str, table_name: &str) -> Vec<SchemaModel> {
        let referenced = format!("billing.{table_name}");
        let referrer = |name_value: &str| {
            table(
                &format!("tbl_{name_value}"),
                name_value,
                TableParts {
                    columns: vec![column("invoice_id", "integer")],
                    constraints: vec![foreign_key(
                        &format!("{name_value}_invoice_id_fkey"),
                        "invoice_id",
                        &referenced,
                    )],
                    ..TableParts::default()
                },
            )
        };
        vec![schema(
            "billing",
            Parts {
                tables: vec![
                    table(
                        table_id,
                        table_name,
                        TableParts {
                            columns: vec![column("id", "integer")],
                            constraints: vec![primary_key("invoice_pkey", "id")],
                            ..TableParts::default()
                        },
                    ),
                    referrer("invoice_line"),
                    referrer("payment"),
                ],
                ..Parts::default()
            },
        )]
    }

    // A referenced table renamed under a new id is a drop and a create
    // whose key takes back the dropped key's name, so the drop must come
    // first; each foreign key, rebuilt from the old table to the new one,
    // drops before the old key and adds after the new one: its rebuild is
    // deferred, its `ADD CONSTRAINT` the closing. Reconciled, the rename
    // carries the key and the foreign keys, and nothing is deferred.
    #[test]
    fn a_foreign_key_rebuilt_around_a_key_recreated_under_its_name_defers_its_add() {
        let base = referenced_table_renamed("tbl_invoice", "invoice");
        let target = referenced_table_renamed("tbl_probe_renamed", "probe_renamed");
        let rebuilt = ordered(&base, &[], &target, &[]);
        let referrers = [
            "Alter Constraint billing.invoice_line.invoice_line_invoice_id_fkey",
            "Alter Constraint billing.payment.payment_invoice_id_fkey",
        ];
        assert_eq!(deferred(&rebuilt), referrers);
        for referrer in referrers {
            assert_steps(
                &rebuilt,
                &[
                    referrer,
                    "Drop Constraint billing.invoice.invoice_pkey",
                    "Create Constraint billing.probe_renamed.invoice_pkey",
                    &format!("Close {referrer}"),
                ],
            );
        }

        let reconciled = ordered(
            &base,
            &[],
            &referenced_table_renamed("tbl_invoice", "probe_renamed"),
            &[],
        );
        assert_eq!(deferred(&reconciled), Vec::<String>::new());
        assert_eq!(
            labels(&reconciled),
            [
                "Alter Table billing.probe_renamed",
                referrers[0],
                referrers[1]
            ]
        );
    }

    // Only a foreign key's rebuild may be deferred: a foreign key altered
    // in place (renamed, validated), a rebuilt primary key or unique
    // constraint, and a changed check are not, while a foreign key whose
    // definition changes is.
    #[test]
    fn only_a_foreign_keys_rebuild_is_deferrable() {
        let fk = |name_value: &str, not_valid: bool, on_delete: DeleteAction| {
            Constraint::new(
                id("con_fk"),
                name(name_value),
                ConstraintKind::ForeignKey {
                    columns: vec!["a".to_string()],
                    referenced_table: reference("a.p"),
                    referenced_columns: vec!["id".to_string()],
                    on_delete,
                    on_update: ReferentialAction::NoAction,
                    match_type: MatchType::Simple,
                    deferrability: Deferrability::NotDeferrable,
                    not_valid,
                },
            )
        };
        let keyed = |columns: &[&str], unique: bool| {
            let columns: Vec<String> = columns.iter().map(|c| (*c).to_string()).collect();
            let kind = if unique {
                ConstraintKind::Unique {
                    columns,
                    include: vec![],
                    nulls_not_distinct: false,
                    deferrability: Deferrability::NotDeferrable,
                }
            } else {
                ConstraintKind::PrimaryKey {
                    columns,
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                }
            };
            Constraint::new(id("con_key"), name("t_key"), kind)
        };
        let check = |expression: &str| {
            Constraint::new(
                id("con_ck"),
                name("t_ck"),
                ConstraintKind::Check(
                    CheckConstraintDetails::new(expression, false, false).unwrap(),
                ),
            )
        };
        let model = |constraint: Constraint| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![
                        pk_table("p"),
                        table(
                            "tbl_t",
                            "t",
                            TableParts {
                                columns: vec![column("id", "integer"), column("a", "integer")],
                                constraints: vec![constraint],
                                ..TableParts::default()
                            },
                        ),
                    ],
                    ..Parts::default()
                },
            )]
        };
        let cases = [
            (
                "foreign key renamed",
                fk("t_fk", false, DeleteAction::NoAction),
                fk("t_fk2", false, DeleteAction::NoAction),
                false,
            ),
            (
                "foreign key validated",
                fk("t_fk", true, DeleteAction::NoAction),
                fk("t_fk", false, DeleteAction::NoAction),
                false,
            ),
            (
                "primary key rebuilt",
                keyed(&["id"], false),
                keyed(&["id", "a"], false),
                false,
            ),
            (
                "unique rebuilt",
                keyed(&["a"], true),
                keyed(&["a", "id"], true),
                false,
            ),
            ("check changed", check("(a > 0)"), check("(a > 1)"), false),
            (
                "foreign key rebuilt",
                fk("t_fk", false, DeleteAction::NoAction),
                fk("t_fk", false, DeleteAction::Cascade),
                true,
            ),
        ];
        let mut wrong = Vec::new();
        for (case, was, now, deferrable) in cases {
            let (base, target) = (model(was), model(now));
            let changes = diff(&base, &[], &target, &[]);
            assert_eq!(
                labels(&changes).len(),
                1,
                "{case}: one constraint alter: {:#?}",
                labels(&changes)
            );
            if rebuilt_foreign_keys(changes.changes(), &base, &[], &target, &[]) != [deferrable] {
                wrong.push(case);
            }
        }
        assert_eq!(wrong, Vec::<&str>::new(), "deferrable wrongly decided");
    }

    #[test]
    fn a_renamed_schema_alter_finds_its_base_entity() {
        let base = vec![schema_with_id("sch_1", "old", Parts::default())];
        let target = vec![schema_with_id("sch_1", "new", Parts::default())];
        let changes = diff(&base, &[], &target, &[]);
        let renamed = changes
            .changes()
            .iter()
            .find_map(|change| match change.identity().kind() {
                EntityKind::Schema => change.reconciled_from(),
                _ => None,
            })
            .expect("the schema rename is a reconciled alter");
        let side = Side::of(&base, &[], &Renames::of(changes.changes()));
        let found = side.at(renamed);
        assert_eq!(found.len(), 1, "{:?}", Address::of(renamed));
        assert_eq!(side.entities[found[0]].address.kind, EntityKind::Schema);
    }

    #[test]
    fn the_diff_order_stands_wherever_no_dependency_moves_a_change() {
        let model = vec![schema(
            "a",
            Parts {
                enums: vec![enum_type("enm_e", "e")],
                tables: vec![
                    plain_table("t1", &[("id", "integer"), ("e", "a.e")]),
                    plain_table("t2", &[("id", "integer")]),
                ],
                views: vec![
                    view("v_1", "v1", &["a.v2"], &["integer"]),
                    view("v_2", "v2", &["a.t2"], &["integer"]),
                    view("v_3", "v3", &["a.t1"], &["integer"]),
                ],
                ..Parts::default()
            },
        )];
        assert_eq!(
            labels(&created(&model)),
            [
                "Create Schema a.a",
                "Create Enum a.e",
                "Create Table a.t1",
                "Create Column a.t1.id",
                "Create Column a.t1.e",
                "Create Table a.t2",
                "Create Column a.t2.id",
                "Create View a.v2",
                "Create View a.v1",
                "Create View a.v3",
            ]
        );
    }

    /// `"<kind> <name>"` of each identity an [`OrderingError`] names.
    fn named(error: &OrderingError) -> Vec<String> {
        error
            .cycle()
            .iter()
            .map(|identity| format!("{:?} {}", identity.kind(), identity.name().as_str()))
            .collect()
    }

    #[test]
    fn an_unbreakable_cycle_is_an_error_naming_only_its_members() {
        let model = vec![schema(
            "a",
            Parts {
                tables: vec![plain_table("t", &[])],
                views: vec![
                    view("v_1", "v1", &["a.v2"], &["integer"]),
                    view("v_2", "v2", &["a.v1"], &["integer"]),
                    view("v_3", "v3", &["a.v1"], &["integer"]),
                ],
                ..Parts::default()
            },
        )];
        let error = order(diff(&[], &[], &model, &[]), &[], &[], &model, &[])
            .expect_err("mutually reading views cannot be ordered");
        assert_eq!(named(&error), ["View v1", "View v2"]);
        let materialized = vec![schema(
            "a",
            Parts {
                tables: vec![plain_table("t", &[("id", "integer"), ("cx", "a.m")])],
                materialized_views: vec![materialized_view("m", &["a.t"], &["integer"])],
                views: vec![view("v_w", "w", &["a.m"], &["integer"])],
                ..Parts::default()
            },
        )];
        let error = order(
            diff(&[], &[], &materialized, &[]),
            &[],
            &[],
            &materialized,
            &[],
        )
        .expect_err("a materialized view has no closing statement to defer");
        // `m` reads every column of `t`, and the create of `t` lists `cx`,
        // typed by `m`, so `t` and each of its columns are in the cycle.
        assert_eq!(
            named(&error),
            ["Table t", "Column id", "Column cx", "MaterializedView m"]
        );
        // The drop direction is the same false cycle of the column superset
        // (docs/decisions.md, `routine-text-dependencies-unordered`): `m`
        // never reads `cx`, so PostgreSQL drops `cx` and then `m`, but the
        // order refuses it. This pins the recorded limit, not an intent.
        let error = order(
            diff(&materialized, &[], &[], &[]),
            &materialized,
            &[],
            &[],
            &[],
        )
        .expect_err("the dropped false cycle has no closing statement to defer");
        assert_eq!(named(&error), ["MaterializedView m", "Column cx"]);
    }

    /// The labels in emission order: a change whose closing statement is
    /// deferred stands at its own position for its opening and again, as
    /// `"Close <label>"`, right after the change its closing follows.
    fn steps(change_set: &ChangeSet) -> Vec<String> {
        let labels = labels(change_set);
        let mut steps = Vec::new();
        for (position, label) in labels.iter().enumerate() {
            steps.push(label.clone());
            for closing in change_set.deferred_closings() {
                if closing.after() == position {
                    steps.push(format!("Close {}", labels[closing.change()]));
                }
            }
        }
        steps
    }

    fn deferred(change_set: &ChangeSet) -> Vec<String> {
        change_set
            .deferred_closings()
            .iter()
            .map(|closing| label(&change_set.changes()[closing.change()]))
            .collect()
    }

    #[track_caller]
    fn assert_steps(change_set: &ChangeSet, in_order: &[&str]) {
        let steps = steps(change_set);
        let positions: Vec<usize> = in_order
            .iter()
            .map(|wanted| {
                steps
                    .iter()
                    .position(|step| step == wanted)
                    .unwrap_or_else(|| panic!("{wanted} is not in {steps:#?}"))
            })
            .collect();
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{in_order:#?} must run in this order: {steps:#?}"
        );
    }

    #[test]
    fn a_view_typing_a_column_of_a_table_it_reads_defers_its_query() {
        let typed_by = |column_type: &str, composites: Vec<CompositeType>| {
            vec![schema(
                "a",
                Parts {
                    composites,
                    tables: vec![plain_table("t", &[("id", "integer"), ("cx", column_type)])],
                    views: vec![view("v_v", "v", &["a.t"], &["integer"])],
                    ..Parts::default()
                },
            )]
        };
        for model in [
            typed_by("a.v", vec![]),
            typed_by("a.v[]", vec![]),
            typed_by("a.x", vec![composite("cmp_x", "x", &["a.v"])]),
        ] {
            let full = created(&model);
            assert_eq!(deferred(&full), ["Create View a.v"]);
            assert_steps(
                &full,
                &[
                    "Create View a.v",
                    "Create Column a.t.cx",
                    "Close Create View a.v",
                ],
            );
            assert_steps(&full, &["Create Column a.t.id", "Close Create View a.v"]);
            let removed = dropped(&model);
            assert_eq!(deferred(&removed), ["Drop View a.v"]);
            assert_steps(
                &removed,
                &[
                    "Drop View a.v",
                    "Drop Column a.t.cx",
                    "Close Drop View a.v",
                    "Drop Schema a.a",
                ],
            );
            assert_steps(&removed, &["Drop View a.v", "Drop Column a.t.id"]);
        }
    }

    #[test]
    fn a_view_rewired_past_a_dropped_reader_of_a_retyped_column_defers_the_readers_drop() {
        let rewired = |column_type: &str, views: Vec<View>| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", &[("c", column_type)])],
                    views,
                    ..Parts::default()
                },
            )]
        };
        let base = rewired(
            "integer",
            vec![
                view("v_r", "r", &["a.t"], &["integer"]),
                view("v_2", "v2", &["a.r"], &["integer"]),
            ],
        );
        let target = rewired("bigint", vec![view("v_2", "v2", &["a.t"], &["integer"])]);
        let changed = ordered(&base, &[], &target, &[]);
        // Both v2 and r are deferred, and either alone breaks the cycle;
        // the undo pass tries v2's alter first, by position, so r's drop is
        // the deferral kept.
        assert_eq!(deferred(&changed), ["Drop View a.r"]);
        assert_steps(
            &changed,
            &[
                "Drop View a.r",
                "Alter Column a.t.c",
                "Alter View a.v2",
                "Close Drop View a.r",
            ],
        );
    }

    #[test]
    fn a_dropped_reader_precedes_the_opening_of_a_deferred_alter_of_what_it_read() {
        let rewired = |column_type: &str, materialized: bool, views: Vec<View>| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", &[("c", column_type)])],
                    materialized_views: materialized
                        .then(|| materialized_view("r", &["a.t"], &["integer"]))
                        .into_iter()
                        .collect(),
                    views,
                    ..Parts::default()
                },
            )]
        };
        let base = rewired(
            "integer",
            true,
            vec![
                view("v_2", "v2", &["a.r"], &["integer"]),
                view("v_w", "w", &["a.v2"], &["integer"]),
            ],
        );
        let target = rewired(
            "bigint",
            false,
            vec![view("v_2", "v2", &["a.t"], &["integer"])],
        );
        let changed = ordered(&base, &[], &target, &[]);
        assert_eq!(deferred(&changed), ["Alter View a.v2"]);
        assert_steps(&changed, &["Drop View a.w", "Alter View a.v2"]);
        assert_steps(
            &changed,
            &[
                "Alter View a.v2",
                "Drop MaterializedView a.r",
                "Alter Column a.t.c",
                "Close Alter View a.v2",
            ],
        );
    }

    #[test]
    fn a_deferred_drop_frees_its_names_at_its_closing_and_a_create_takes_them_at_its_opening() {
        let typed_by_v = |view_name: &str| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![plain_table(
                        "t",
                        &[("id", "integer"), ("cx", &format!("a.{view_name}"))],
                    )],
                    views: vec![view(
                        &format!("v_{view_name}"),
                        view_name,
                        &["a.t"],
                        &["integer"],
                    )],
                    ..Parts::default()
                },
            )]
        };
        let base = typed_by_v("v");
        let freed = vec![schema(
            "a",
            Parts {
                enums: vec![enum_type("enm_v", "v")],
                ..Parts::default()
            },
        )];
        let replaced = ordered(&base, &[], &freed, &[]);
        assert_eq!(deferred(&replaced), ["Drop View a.v"]);
        assert_steps(
            &replaced,
            &[
                "Drop View a.v",
                "Drop Column a.t.cx",
                "Close Drop View a.v",
                "Create Enum a.v",
            ],
        );
        let taken = vec![schema(
            "a",
            Parts {
                materialized_views: vec![materialized_view("x", &[], &["integer"])],
                ..Parts::default()
            },
        )];
        let taker = ordered(&taken, &[], &typed_by_v("x"), &[]);
        assert_eq!(deferred(&taker), ["Create View a.x"]);
        assert_steps(
            &taker,
            &[
                "Drop MaterializedView a.x",
                "Create View a.x",
                "Create Column a.t.cx",
                "Close Create View a.x",
            ],
        );
    }

    #[test]
    fn a_closing_never_runs_before_its_own_opening() {
        let model = vec![schema(
            "a",
            Parts {
                views: vec![
                    view("v_x", "x", &["a.u"], &["integer"]),
                    view("v_u", "u", &[], &["a.x"]),
                ],
                ..Parts::default()
            },
        )];
        let full = created(&model);
        assert_eq!(deferred(&full), ["Create View a.x"]);
        assert_steps(
            &full,
            &[
                "Create View a.x",
                "Create View a.u",
                "Close Create View a.x",
            ],
        );
    }

    #[test]
    fn a_deferred_rename_frees_its_old_name_at_its_opening() {
        let base = vec![schema(
            "a",
            Parts {
                tables: vec![plain_table("t", &[("id", "integer"), ("cx", "integer")])],
                views: vec![view("v_1", "old", &["a.t"], &["integer"])],
                ..Parts::default()
            },
        )];
        let target = vec![schema(
            "a",
            Parts {
                tables: vec![
                    plain_table("t", &[("id", "integer"), ("cx", "a.old")]),
                    plain_table("old", &[]),
                ],
                views: vec![view("v_1", "new", &["a.t"], &["integer"])],
                ..Parts::default()
            },
        )];
        let changed = ordered(&base, &[], &target, &[]);
        assert_eq!(deferred(&changed), ["Alter View a.new"]);
        assert_steps(
            &changed,
            &[
                "Alter View a.new",
                "Create Table a.old",
                "Alter Column a.t.cx",
                "Close Alter View a.new",
            ],
        );
    }

    #[test]
    fn a_view_rewired_onto_a_replacement_of_what_it_read_defers_only_its_own_query() {
        let base = vec![schema(
            "a",
            Parts {
                tables: vec![plain_table("t", &[("id", "integer")])],
                views: vec![view("v_v", "v", &["a.t"], &["integer"])],
                ..Parts::default()
            },
        )];
        let target = vec![schema(
            "a",
            Parts {
                views: vec![
                    view("v_t", "t", &[], &["integer"]),
                    view("v_v", "v", &["a.t"], &["bigint"]),
                ],
                ..Parts::default()
            },
        )];
        let changed = ordered(&base, &[], &target, &[]);
        assert_eq!(deferred(&changed), ["Alter View a.v"]);
        assert_steps(
            &changed,
            &[
                "Alter View a.v",
                "Drop Table a.t",
                "Create View a.t",
                "Close Alter View a.v",
            ],
        );
    }

    #[test]
    fn an_owned_sequence_takes_its_owner_after_the_owning_column_changes() {
        let owned = |owner: &str| Parts {
            sequences: vec![sequence("seq_s", "s", Some(owner))],
            ..Parts::default()
        };
        let cross = vec![
            schema(
                "a",
                Parts {
                    tables: vec![serial_table(Some("b.s"))],
                    ..Parts::default()
                },
            ),
            schema("b", owned("a.t.id")),
        ];
        let full = created(&cross);
        assert_eq!(deferred(&full), ["Create Sequence b.s"]);
        assert_steps(
            &full,
            &[
                "Create Sequence b.s",
                "Create Column a.t.id",
                "Close Create Sequence b.s",
            ],
        );
        assert!(deferred(&dropped(&cross)).is_empty());
        let with_table = |columns: &[(&str, &str)], parts: Parts| {
            vec![schema(
                "a",
                Parts {
                    tables: vec![plain_table("t", columns)],
                    ..parts
                },
            )]
        };
        let kept_column = ordered(
            &with_table(&[("id", "integer")], Parts::default()),
            &[],
            &with_table(&[("id", "integer")], owned("a.t.id")),
            &[],
        );
        assert_eq!(labels(&kept_column), ["Create Sequence a.s"]);
        assert!(deferred(&kept_column).is_empty());
        let retyped_column = ordered(
            &with_table(&[("id", "integer")], Parts::default()),
            &[],
            &with_table(&[("id", "bigint")], owned("a.t.id")),
            &[],
        );
        assert_eq!(deferred(&retyped_column), ["Create Sequence a.s"]);
        assert_steps(
            &retyped_column,
            &["Alter Column a.t.id", "Close Create Sequence a.s"],
        );
        let moved_owner = ordered(
            &with_table(&[("id", "integer")], owned("a.t.id")),
            &[],
            &with_table(&[("id", "integer"), ("id2", "integer")], owned("a.t.id2")),
            &[],
        );
        assert_eq!(deferred(&moved_owner), ["Alter Sequence a.s"]);
        assert_steps(
            &moved_owner,
            &["Create Column a.t.id2", "Close Alter Sequence a.s"],
        );
    }

    #[test]
    fn a_surviving_sequence_takes_its_new_owner_before_its_old_owning_column_is_dropped() {
        let base = vec![schema(
            "a",
            Parts {
                tables: vec![plain_table("t1", &[("id", "integer")])],
                sequences: vec![sequence("seq_s", "s", Some("a.t1.id"))],
                ..Parts::default()
            },
        )];
        // The new owning column is typed by a view, created after every
        // table change, so only the ownership edge keeps the old owning
        // column alive until the sequence has left it.
        let moved_onto_t2 = |keep_t1: bool| {
            let t2 = plain_table("t2", &[("n", "a.w")]);
            vec![schema(
                "a",
                Parts {
                    tables: if keep_t1 {
                        vec![plain_table("t1", &[]), t2]
                    } else {
                        vec![t2]
                    },
                    views: vec![view("v_w", "w", &[], &["integer"])],
                    sequences: vec![sequence("seq_s", "s", Some("a.t2.n"))],
                    ..Parts::default()
                },
            )]
        };
        let column_dropped = ordered(&base, &[], &moved_onto_t2(true), &[]);
        assert_steps(
            &column_dropped,
            &["Close Alter Sequence a.s", "Drop Column a.t1.id"],
        );
        let table_dropped = ordered(&base, &[], &moved_onto_t2(false), &[]);
        assert_steps(
            &table_dropped,
            &[
                "Create View a.w",
                "Create Column a.t2.n",
                "Close Alter Sequence a.s",
                "Drop Column a.t1.id",
                "Drop Table a.t1",
            ],
        );
    }

    #[test]
    fn mutual_foreign_keys_follow_both_tables_and_keys_with_nothing_deferred() {
        let keyed = |name_value: &str, referenced: &str| {
            table(
                &format!("tbl_{name_value}"),
                name_value,
                TableParts {
                    columns: vec![column("id", "integer"), column("other", "integer")],
                    constraints: vec![
                        primary_key(&format!("{name_value}_pkey"), "id"),
                        foreign_key(&format!("{name_value}_fk"), "other", referenced),
                    ],
                    ..TableParts::default()
                },
            )
        };
        let model = vec![schema(
            "a",
            Parts {
                tables: vec![keyed("p", "a.q"), keyed("q", "a.p")],
                ..Parts::default()
            },
        )];
        let full = created(&model);
        assert!(deferred(&full).is_empty());
        let references = [("p_fk", "a.q.q_pkey"), ("q_fk", "a.p.p_pkey")];
        for (fk, key) in references {
            let table = &fk[..1];
            let fk = format!("Constraint a.{table}.{fk}");
            assert_before(
                &full,
                &format!("Create Constraint {key}"),
                &format!("Create {fk}"),
            );
            assert_before(&full, "Create Table a.p", &format!("Create {fk}"));
            assert_before(&full, "Create Table a.q", &format!("Create {fk}"));
        }
        let removed = dropped(&model);
        assert!(deferred(&removed).is_empty());
        for (fk, key) in references {
            let table = &fk[..1];
            assert_before(
                &removed,
                &format!("Drop Constraint a.{table}.{fk}"),
                &format!("Drop Constraint {key}"),
            );
        }
    }

    #[test]
    fn ordering_permutes_the_changes_and_keeps_the_warnings() {
        let base = vec![schema(
            "a",
            Parts {
                views: vec![view("v_x", "x", &[], &["integer"])],
                ..Parts::default()
            },
        )];
        let target = vec![schema(
            "a",
            Parts {
                views: vec![
                    view("v_w", "w", &["a.y"], &["integer"]),
                    view("v_y", "y", &[], &["integer"]),
                ],
                ..Parts::default()
            },
        )];
        let unordered = diff(&base, &[], &target, &[]);
        let ordered = order(unordered.clone(), &base, &[], &target, &[]).unwrap();
        assert_eq!(
            ordered
                .warnings()
                .iter()
                .map(|w| w.kind())
                .collect::<Vec<_>>(),
            [WarningKind::DropAddAmbiguity]
        );
        assert_eq!(ordered.warnings(), unordered.warnings());
        let mut before = labels(&unordered);
        let mut after = labels(&ordered);
        assert_ne!(
            before, after,
            "the reading view must move after the read one"
        );
        before.sort();
        after.sort();
        assert_eq!(before, after);
        assert!(
            ordered
                .changes()
                .iter()
                .all(|change| unordered.changes().contains(change))
        );
    }

    /// A deterministic range of acyclic worlds. The generator records every
    /// dependency it wires in, and that record — never [`order`]'s own
    /// graph — is the oracle: each provider's create precedes its
    /// dependent's, each dependent's drop precedes its provider's, and each
    /// drop precedes the create that takes its name in another kind.
    mod driven_range {
        use super::*;
        use std::collections::BTreeMap;

        const CASES: usize = 3000;
        const SCHEMAS: usize = 3;
        /// Label prefixes of the providers whose alter a reader's drop
        /// precedes ([`order`], Edges).
        const RESHAPED: [&str; 6] = [
            "Column ",
            "Constraint ",
            "Index ",
            "Function ",
            "View ",
            "MaterializedView ",
        ];

        /// SplitMix64 from a fixed seed: every case is reproducible.
        struct Rng(u64);

        impl Rng {
            fn next(&mut self) -> u64 {
                self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = self.0;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            }

            fn below(&mut self, bound: usize) -> usize {
                (self.next() % bound as u64) as usize
            }

            fn chance(&mut self, percent: u64) -> bool {
                self.next() % 100 < percent
            }

            fn pick(&mut self, from: &[usize]) -> Option<usize> {
                (!from.is_empty()).then(|| from[self.below(from.len())])
            }

            fn shuffle<T>(&mut self, items: &mut [T]) {
                for last in (1..items.len()).rev() {
                    items.swap(last, self.below(last + 1));
                }
            }
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Kind {
            Enum,
            Domain,
            Composite,
            Table,
            View,
            Function,
            Procedure,
            Sequence,
            /// Only injected ([`every_injected_cycle_is_broken_or_named`]).
            MaterializedView,
        }

        const GENERATED: [Kind; 7] = [
            Kind::Enum,
            Kind::Domain,
            Kind::Composite,
            Kind::Table,
            Kind::View,
            Kind::Function,
            Kind::Sequence,
        ];
        const TYPES: [Kind; 5] = [
            Kind::Enum,
            Kind::Domain,
            Kind::Composite,
            Kind::Table,
            Kind::View,
        ];

        /// One generated entity. Every index names an earlier entity, so a
        /// world is acyclic by construction.
        #[derive(Debug, Clone)]
        struct Spec {
            kind: Kind,
            schema: usize,
            name: String,
            /// Types used: a domain's base, a composite's attributes, a
            /// table's typed columns, a view's columns, a function's
            /// arguments; `true` for an array of the type.
            types: Vec<(usize, bool)>,
            returns: Option<(usize, bool)>,
            reads: Vec<usize>,
            primary_key: bool,
            unique_index: Option<bool>,
            references: Option<usize>,
            partition_of: Option<usize>,
            trigger_function: Option<usize>,
            owned_by: Option<usize>,
            /// In the target only: a table's `id` retyped, a view given one
            /// more column, or a function with no generated return type
            /// returning another — each an alter of a kept entity.
            altered: bool,
            /// The name a table's key, foreign key, index, and trigger are
            /// named after, when not its own: a table renamed keeps its
            /// members' names, as PostgreSQL's rename keeps them.
            members_named: Option<String>,
        }

        impl Spec {
            fn providers(&self) -> Vec<usize> {
                let mut providers: Vec<usize> = self.types.iter().map(|&(used, _)| used).collect();
                providers.extend(self.returns.map(|(used, _)| used));
                providers.extend(&self.reads);
                providers.extend(self.references);
                providers.extend(self.partition_of);
                providers.extend(self.trigger_function);
                providers.extend(self.owned_by);
                providers
            }

            fn qualified(&self) -> String {
                format!("s{}.{}", self.schema, self.name)
            }

            fn spelled(&self, array: bool) -> String {
                let name = if self.name.starts_with(|c: char| c.is_ascii_uppercase()) {
                    format!("\"{}\"", self.name)
                } else {
                    self.name.clone()
                };
                format!("s{}.{name}{}", self.schema, if array { "[]" } else { "" })
            }

            fn label(&self) -> String {
                kind_label(self.kind, self.schema, &self.name)
            }

            fn member(&self, kind: &str, name: &str) -> String {
                format!("{kind} s{}.{}.{name}", self.schema, self.name)
            }

            fn columns(&self) -> Vec<String> {
                let mut columns = vec!["id".to_string()];
                columns.extend((0..self.types.len()).map(|used| format!("c{used}")));
                if self.references.is_some() {
                    columns.push("fk".to_string());
                }
                columns
            }

            /// What a table's members are named after ([`Spec::members_named`]).
            fn stem(&self) -> &str {
                self.members_named.as_deref().unwrap_or(&self.name)
            }

            /// Every constraint, index, and trigger, as (label kind, name).
            fn column_users(&self) -> Vec<(&'static str, String)> {
                let stem = self.stem();
                let mut users = Vec::new();
                if self.primary_key {
                    users.push(("Constraint", format!("{stem}_pkey")));
                }
                if self.references.is_some() {
                    users.push(("Constraint", format!("{stem}_fk")));
                }
                if self.unique_index.is_some() {
                    users.push(("Index", format!("{stem}_idx")));
                }
                if self.trigger_function.is_some() {
                    users.push(("Trigger", format!("{stem}_trg")));
                }
                users
            }
        }

        fn kind_label(kind: Kind, schema: usize, name: &str) -> String {
            format!("{kind:?} s{schema}.{name}")
        }

        fn earlier(specs: &[Spec], kinds: &[Kind]) -> Vec<usize> {
            (0..specs.len())
                .filter(|&position| kinds.contains(&specs[position].kind))
                .collect()
        }

        fn type_uses(
            rng: &mut Rng,
            specs: &[Spec],
            kinds: &[Kind],
            most: usize,
        ) -> Vec<(usize, bool)> {
            let candidates = earlier(specs, kinds);
            (0..rng.below(most + 1))
                .filter_map(|_| rng.pick(&candidates).map(|used| (used, rng.chance(30))))
                .collect()
        }

        fn world(rng: &mut Rng) -> Vec<Spec> {
            let mut specs: Vec<Spec> = Vec::new();
            for position in 0..4 + rng.below(13) {
                let kind = GENERATED[rng.below(GENERATED.len())];
                let tables = earlier(&specs, &[Kind::Table]);
                let keyed: Vec<usize> = tables
                    .iter()
                    .copied()
                    .filter(|&table| specs[table].primary_key)
                    .collect();
                let mut spec = Spec {
                    kind,
                    schema: rng.below(SCHEMAS),
                    name: format!("{}{position}", if rng.chance(25) { "E" } else { "e" }),
                    types: Vec::new(),
                    returns: None,
                    reads: Vec::new(),
                    primary_key: false,
                    unique_index: None,
                    references: None,
                    partition_of: None,
                    trigger_function: None,
                    owned_by: None,
                    altered: false,
                    members_named: None,
                };
                match kind {
                    Kind::Enum | Kind::Procedure | Kind::MaterializedView => {}
                    Kind::Domain => {
                        spec.types =
                            type_uses(rng, &specs, &[Kind::Enum, Kind::Domain, Kind::Composite], 1);
                    }
                    Kind::Composite => {
                        spec.types = type_uses(
                            rng,
                            &specs,
                            &[Kind::Enum, Kind::Domain, Kind::Composite, Kind::Table],
                            2,
                        );
                    }
                    Kind::Table => {
                        spec.types = type_uses(rng, &specs, &TYPES, 2);
                        spec.primary_key = rng.chance(60);
                        spec.unique_index = rng.chance(40).then(|| rng.chance(50));
                        spec.references = if rng.chance(50) {
                            rng.pick(&keyed)
                        } else {
                            None
                        };
                        spec.partition_of = if rng.chance(25) {
                            rng.pick(&tables)
                        } else {
                            None
                        };
                        spec.trigger_function = if rng.chance(50) {
                            rng.pick(&earlier(&specs, &[Kind::Function]))
                        } else {
                            None
                        };
                    }
                    Kind::View => {
                        let relations = earlier(&specs, &[Kind::Table, Kind::View]);
                        for _ in 0..1 + rng.below(2) {
                            if let Some(read) = rng.pick(&relations)
                                && !spec.reads.contains(&read)
                            {
                                spec.reads.push(read);
                            }
                        }
                        spec.types = type_uses(rng, &specs, &TYPES, 1);
                    }
                    Kind::Function => {
                        spec.types = type_uses(rng, &specs, &TYPES, 2);
                        spec.returns = type_uses(rng, &specs, &TYPES, 1).first().copied();
                    }
                    Kind::Sequence => {
                        spec.owned_by = if rng.chance(70) {
                            rng.pick(&tables)
                        } else {
                            None
                        };
                    }
                }
                specs.push(spec);
            }
            specs
        }

        /// A random subset holding, with each entity, everything it needs.
        fn closed_subset(rng: &mut Rng, specs: &[Spec]) -> Vec<bool> {
            let mut included = vec![false; specs.len()];
            for (position, spec) in specs.iter().enumerate() {
                included[position] =
                    rng.chance(65) && spec.providers().iter().all(|&needed| included[needed]);
            }
            included
        }

        /// The kind that takes a dropped entity's name in a shared catalog
        /// name space; a function only when its input types are none, so
        /// the procedure shares its `pg_proc` key.
        fn replacement(spec: &Spec) -> Option<Kind> {
            match spec.kind {
                Kind::Table | Kind::Sequence => Some(Kind::View),
                Kind::View => Some(Kind::Table),
                Kind::Enum => Some(Kind::Domain),
                Kind::Domain => Some(Kind::Composite),
                Kind::Composite => Some(Kind::Enum),
                Kind::Function if spec.types.is_empty() => Some(Kind::Procedure),
                Kind::Function | Kind::Procedure | Kind::MaterializedView => None,
            }
        }

        fn build(spec: &Spec, specs: &[Spec], parts: &mut Parts) {
            let entity_id = format!("id_{}", spec.name);
            let spelled = |&(used, array): &(usize, bool)| specs[used].spelled(array);
            let types: Vec<String> = spec.types.iter().map(spelled).collect();
            let types: Vec<&str> = types.iter().map(String::as_str).collect();
            match spec.kind {
                Kind::Enum => parts.enums.push(enum_type(&entity_id, &spec.name)),
                Kind::Domain => parts.domains.push(domain(
                    &entity_id,
                    &spec.name,
                    types.first().copied().unwrap_or("integer"),
                )),
                Kind::Composite => {
                    let attributes = if types.is_empty() {
                        vec!["text"]
                    } else {
                        types
                    };
                    parts
                        .composites
                        .push(composite(&entity_id, &spec.name, &attributes));
                }
                Kind::Table => parts
                    .tables
                    .push(build_table(spec, specs, &entity_id, &types)),
                Kind::MaterializedView => {
                    let reads: Vec<String> = spec
                        .reads
                        .iter()
                        .map(|&read| specs[read].qualified())
                        .collect();
                    let reads: Vec<&str> = reads.iter().map(String::as_str).collect();
                    parts.materialized_views.push(materialized_view(
                        &spec.name,
                        &reads,
                        &["integer"],
                    ));
                }
                Kind::View => {
                    let reads: Vec<String> = spec
                        .reads
                        .iter()
                        .map(|&read| specs[read].qualified())
                        .collect();
                    let reads: Vec<&str> = reads.iter().map(String::as_str).collect();
                    let mut columns = if types.is_empty() {
                        vec!["integer"]
                    } else {
                        types
                    };
                    if spec.altered {
                        columns.push("bigint");
                    }
                    parts
                        .views
                        .push(view(&entity_id, &spec.name, &reads, &columns));
                }
                Kind::Function => {
                    let unspelled = if spec.altered { "bigint" } else { "integer" };
                    let returns = spec.returns.as_ref().map_or(unspelled.to_string(), spelled);
                    parts
                        .functions
                        .push(function(&entity_id, &spec.name, &types, &returns));
                }
                Kind::Procedure => parts
                    .procedures
                    .push(procedure(&entity_id, &spec.name, &[])),
                Kind::Sequence => {
                    let owner = spec
                        .owned_by
                        .map(|table| format!("{}.id", specs[table].qualified()));
                    parts
                        .sequences
                        .push(sequence(&entity_id, &spec.name, owner.as_deref()));
                }
            }
        }

        fn build_table(spec: &Spec, specs: &[Spec], entity_id: &str, types: &[&str]) -> Table {
            let id_type = if spec.altered { "bigint" } else { "integer" };
            let mut columns = vec![column("id", id_type)];
            columns.extend(
                types
                    .iter()
                    .enumerate()
                    .map(|(used, type_value)| column(&format!("c{used}"), type_value)),
            );
            let stem = spec.stem();
            let mut constraints = Vec::new();
            if spec.primary_key {
                constraints.push(primary_key(&format!("{stem}_pkey"), "id"));
            }
            if let Some(referenced) = spec.references {
                columns.push(column("fk", "integer"));
                constraints.push(foreign_key(
                    &format!("{stem}_fk"),
                    "fk",
                    &specs[referenced].qualified(),
                ));
            }
            table(
                entity_id,
                &spec.name,
                TableParts {
                    columns,
                    constraints,
                    indexes: spec
                        .unique_index
                        .map(|unique| index(&format!("{stem}_idx"), "id", unique))
                        .into_iter()
                        .collect(),
                    triggers: spec
                        .trigger_function
                        .map(|function| {
                            trigger(&format!("{stem}_trg"), &specs[function].qualified(), None)
                        })
                        .into_iter()
                        .collect(),
                    partition_of: spec.partition_of.map(|parent| specs[parent].qualified()),
                    ..TableParts::default()
                },
            )
        }

        /// The included entities and the replacements, every kind list in
        /// a shuffled model order.
        fn model(
            rng: &mut Rng,
            specs: &[Spec],
            included: &[bool],
            replaced: &[Spec],
        ) -> Vec<SchemaModel> {
            (0..SCHEMAS)
                .map(|schema_position| {
                    let mut parts = Parts::default();
                    let members = specs
                        .iter()
                        .zip(included)
                        .filter(|&(_, &kept)| kept)
                        .map(|(spec, _)| spec)
                        .chain(replaced);
                    for spec in members.filter(|spec| spec.schema == schema_position) {
                        build(spec, specs, &mut parts);
                    }
                    rng.shuffle(&mut parts.sequences);
                    rng.shuffle(&mut parts.enums);
                    rng.shuffle(&mut parts.domains);
                    rng.shuffle(&mut parts.composites);
                    rng.shuffle(&mut parts.tables);
                    rng.shuffle(&mut parts.views);
                    rng.shuffle(&mut parts.functions);
                    rng.shuffle(&mut parts.procedures);
                    schema(&format!("s{schema_position}"), parts)
                })
                .collect()
        }

        /// (provider, dependent, class), labels without the op.
        fn obligations(specs: &[Spec]) -> Vec<(String, String, &'static str)> {
            let mut obligations = Vec::new();
            for spec in specs {
                let schema_label = format!("Schema s{0}.s{0}", spec.schema);
                obligations.push((schema_label, spec.label(), "schema"));
                for (used, &(type_entity, _)) in spec.types.iter().enumerate() {
                    let user = if spec.kind == Kind::Table {
                        spec.member("Column", &format!("c{used}"))
                    } else {
                        spec.label()
                    };
                    obligations.push((specs[type_entity].label(), user, "type"));
                }
                if let Some((type_entity, _)) = spec.returns {
                    obligations.push((specs[type_entity].label(), spec.label(), "type"));
                }
                for &read in &spec.reads {
                    obligations.push((specs[read].label(), spec.label(), "reads"));
                    if specs[read].kind == Kind::Table {
                        for column in specs[read].columns() {
                            let column = specs[read].member("Column", &column);
                            obligations.push((column, spec.label(), "view columns"));
                        }
                    }
                }
                if let Some(table) = spec.owned_by {
                    obligations.push((spec.label(), specs[table].member("Column", "id"), "owned"));
                }
                if spec.kind != Kind::Table {
                    continue;
                }
                let columns = spec.columns();
                let users = spec.column_users();
                for column in &columns {
                    obligations.push((spec.label(), spec.member("Column", column), "member"));
                }
                for (kind, user) in &users {
                    obligations.push((spec.label(), spec.member(kind, user), "member"));
                    for column in &columns {
                        let column = spec.member("Column", column);
                        obligations.push((column, spec.member(kind, user), "columns"));
                    }
                }
                if let Some(referenced) = spec.references {
                    let key = &specs[referenced];
                    let pkey = key.member("Constraint", &format!("{}_pkey", key.stem()));
                    let fk = spec.member("Constraint", &format!("{}_fk", spec.stem()));
                    obligations.push((pkey, fk, "key"));
                }
                if let Some(parent) = spec.partition_of {
                    obligations.push((specs[parent].label(), spec.label(), "partition"));
                    for column in specs[parent].columns() {
                        let column = specs[parent].member("Column", &column);
                        obligations.push((column, spec.label(), "partition"));
                    }
                }
                if let Some(function) = spec.trigger_function {
                    let trigger = spec.member("Trigger", &format!("{}_trg", spec.stem()));
                    obligations.push((specs[function].label(), trigger, "trigger"));
                }
            }
            obligations
        }

        #[derive(Default)]
        struct Tally {
            /// Per class: obligations checked, and how many of those the
            /// unordered diff violated.
            classes: BTreeMap<&'static str, (usize, usize)>,
            change_sets: usize,
            changes: usize,
            moved: usize,
            deferred: usize,
        }

        impl Tally {
            fn record(&mut self, class: &'static str, unordered_violated: bool) {
                let entry = self.classes.entry(class).or_default();
                entry.0 += 1;
                entry.1 += usize::from(unordered_violated);
            }
        }

        /// Which statement of a change an obligation binds, when its
        /// closing is deferred ([`order`], Deferral); both are its one
        /// statement otherwise.
        #[derive(Clone, Copy)]
        enum Statement {
            Opening,
            Closing,
        }

        /// The obligation classes a reader meets with its closing on a
        /// create (its query) and with its opening on a drop (its release).
        const READS: [&str; 2] = ["reads", "view columns"];

        /// Each step of `steps` with its index; a deferred change's closing
        /// is the step `"Close <label>"`.
        fn step_at(steps: &[String], label: &str, statement: Statement) -> Option<usize> {
            let at = |wanted: &str| steps.iter().position(|step| step == wanted);
            let opening = at(label)?;
            match statement {
                Statement::Opening => Some(opening),
                Statement::Closing => Some(at(&format!("Close {label}")).unwrap_or(opening)),
            }
        }

        /// Asserts every obligation and collision over the emission steps
        /// of `ordered`, and that its deferred closings are exactly the
        /// generator's `expected_deferred`: (deferred change, the change
        /// its closing must follow).
        #[track_caller]
        fn verify_steps(
            tally: &mut Tally,
            raw: &[String],
            ordered: &ChangeSet,
            obligations: &[(String, String, &'static str)],
            collisions: &[(String, String)],
            expected_deferred: &[(String, String)],
        ) {
            let steps = steps(ordered);
            let mut verify =
                |first: (&str, Statement), then: (&str, Statement), class: &'static str| {
                    if let (Some(first_at), Some(then_at)) = (
                        step_at(&steps, first.0, first.1),
                        step_at(&steps, then.0, then.1),
                    ) {
                        assert!(
                            first_at < then_at,
                            "{class}: {} must precede {}: {steps:#?}",
                            first.0,
                            then.0
                        );
                        let at = |wanted: &str| raw.iter().position(|label| label == wanted);
                        tally.record(class, at(first.0) > at(then.0));
                    }
                };
            for (provider, dependent, class) in obligations {
                let read = READS.contains(class);
                let (provided, needing, releasing) = if read {
                    (Statement::Closing, Statement::Closing, Statement::Opening)
                } else {
                    (Statement::Opening, Statement::Opening, Statement::Closing)
                };
                verify(
                    (&format!("Create {provider}"), provided),
                    (&format!("Create {dependent}"), needing),
                    class,
                );
                verify(
                    (&format!("Drop {dependent}"), releasing),
                    (&format!("Drop {provider}"), Statement::Closing),
                    class,
                );
                if RESHAPED.iter().any(|kind| provider.starts_with(kind)) {
                    verify(
                        (&format!("Drop {dependent}"), releasing),
                        (&format!("Alter {provider}"), Statement::Opening),
                        "provider alters",
                    );
                }
            }
            for (dropped, created) in collisions {
                verify(
                    (&format!("Drop {dropped}"), Statement::Closing),
                    (&format!("Create {created}"), Statement::Opening),
                    "collision",
                );
            }
            let mut actual = deferred(ordered);
            let mut expected: Vec<String> = expected_deferred
                .iter()
                .map(|(change, _)| change.clone())
                .collect();
            actual.sort();
            expected.sort();
            assert_eq!(actual, expected, "deferred closings: {steps:#?}");
            for (change, followed) in expected_deferred {
                verify(
                    (followed, Statement::Opening),
                    (change, Statement::Closing),
                    "deferred closing",
                );
                verify(
                    (change, Statement::Opening),
                    (followed, Statement::Opening),
                    "deferred opening",
                );
            }
            tally.deferred += expected_deferred.len();
        }

        #[track_caller]
        fn check(
            tally: &mut Tally,
            base: &[SchemaModel],
            target: &[SchemaModel],
            obligations: &[(String, String, &'static str)],
            collisions: &[(String, String)],
            expected_deferred: &[(String, String)],
        ) {
            let unordered = diff(base, &[], target, &[]);
            let ordered = order(unordered.clone(), base, &[], target, &[])
                .unwrap_or_else(|error| panic!("an acyclic world orders: {error:?}"));
            let (raw, sorted) = (labels(&unordered), labels(&ordered));
            let mut expected = raw.clone();
            let mut actual = sorted.clone();
            expected.sort();
            actual.sort();
            assert_eq!(actual, expected, "ordering is a permutation");
            assert_eq!(ordered.warnings(), unordered.warnings());
            verify_steps(
                tally,
                &raw,
                &ordered,
                obligations,
                collisions,
                expected_deferred,
            );
            tally.change_sets += 1;
            tally.changes += sorted.len();
            tally.moved += raw.iter().zip(&sorted).filter(|(a, b)| a != b).count();
        }

        /// The sequences whose `OWNED BY` follows their owning column: each
        /// created sequence owned by the `id` column of a table that this
        /// change set creates (`base` lacks it) or alters (retypes).
        fn owned_deferrals(
            specs: &[Spec],
            base: Option<&[bool]>,
            target: &[bool],
        ) -> Vec<(String, String)> {
            let in_base = |position: usize| base.is_some_and(|included| included[position]);
            specs
                .iter()
                .enumerate()
                .filter(|&(position, _)| target[position] && !in_base(position))
                .filter_map(|(_, spec)| {
                    let table = spec.owned_by?;
                    let column = specs[table].member("Column", "id");
                    let op = if !in_base(table) {
                        "Create"
                    } else if specs[table].altered {
                        "Alter"
                    } else {
                        return None;
                    };
                    Some((format!("Create {}", spec.label()), format!("{op} {column}")))
                })
                .collect()
        }

        #[test]
        fn every_generated_dependency_and_name_collision_is_ordered() {
            let mut rng = Rng(0x0DD1_0008);
            let mut tally = Tally::default();
            for _ in 0..CASES {
                let specs = world(&mut rng);
                let obligations = obligations(&specs);
                let base_included = closed_subset(&mut rng, &specs);
                let target_included = closed_subset(&mut rng, &specs);
                let mut replaced = Vec::new();
                let mut collisions = Vec::new();
                for (position, spec) in specs.iter().enumerate() {
                    if base_included[position]
                        && !target_included[position]
                        && rng.chance(50)
                        && let Some(kind) = replacement(spec)
                    {
                        let replacing = Spec {
                            kind,
                            types: Vec::new(),
                            returns: None,
                            reads: Vec::new(),
                            primary_key: false,
                            unique_index: None,
                            references: None,
                            partition_of: None,
                            trigger_function: None,
                            owned_by: None,
                            ..spec.clone()
                        };
                        collisions.push((spec.label(), replacing.label()));
                        replaced.push(replacing);
                    }
                }
                let altered: Vec<Spec> = specs
                    .iter()
                    .map(|spec| Spec {
                        altered: rng.chance(30),
                        ..spec.clone()
                    })
                    .collect();
                let base = model(&mut rng, &specs, &base_included, &[]);
                let target = model(&mut rng, &altered, &target_included, &replaced);
                let created = owned_deferrals(&altered, None, &target_included);
                let changed = owned_deferrals(&altered, Some(&base_included), &target_included);
                check(&mut tally, &[], &target, &obligations, &[], &created);
                check(&mut tally, &base, &[], &obligations, &[], &[]);
                check(
                    &mut tally,
                    &base,
                    &target,
                    &obligations,
                    &collisions,
                    &changed,
                );
            }
            println!(
                "{} change sets, {} changes, {} moved, {} deferred closings; per class (checked, violated unordered): {:?}",
                tally.change_sets, tally.changes, tally.moved, tally.deferred, tally.classes
            );
            for class in [
                "schema",
                "member",
                "columns",
                "type",
                "reads",
                "view columns",
                "owned",
                "key",
                "partition",
                "trigger",
                "collision",
                "provider alters",
                "deferred closing",
                "deferred opening",
            ] {
                let (checked, _) = tally.classes.get(class).copied().unwrap_or_default();
                assert!(checked >= 100, "{class} checked only {checked} times");
            }
            for class in [
                "type",
                "reads",
                "view columns",
                "owned",
                "provider alters",
                "key",
                "partition",
                "trigger",
                "collision",
            ] {
                let (_, violated) = tally.classes[class];
                assert!(
                    violated >= 20,
                    "{class}: the diff order violated only {violated}"
                );
            }
        }

        /// Worlds in which one keyed table that only foreign keys reference
        /// is renamed under a new id: a drop and a create, its key, index,
        /// foreign key, and trigger keeping their names, as PostgreSQL's
        /// rename keeps them. PostgreSQL's rules are the oracle: a name in
        /// `pg_class` is free only once the old key or index holding it is
        /// dropped, and a foreign key is dropped before the keys it
        /// references and added after the keys it will reference. So each
        /// referrer's rebuilt foreign key, and nothing else, is deferred,
        /// dropping before every old key and adding after every new one,
        /// and every generated obligation of both models still holds.
        #[test]
        fn every_referenced_table_recreated_under_a_new_id_rebuilds_its_referrers() {
            let mut rng = Rng(0x0DD1_0019);
            let mut tally = Tally::default();
            let (mut worlds, mut rebuilt, mut unique_indexes) = (0, 0, 0);
            // About one world in thirty has a table only foreign keys reference.
            for _ in 0..4 * CASES {
                let specs = world(&mut rng);
                let only_referenced = |candidate: usize| {
                    specs.iter().all(|spec| {
                        let uses = spec.providers().iter().filter(|&&p| p == candidate).count();
                        uses == usize::from(spec.references == Some(candidate))
                    })
                };
                let referenced: Vec<usize> = (0..specs.len())
                    .filter(|&position| {
                        specs[position].primary_key
                            && only_referenced(position)
                            && specs.iter().any(|spec| spec.references == Some(position))
                    })
                    .collect();
                let Some(renamed) = rng.pick(&referenced) else {
                    continue;
                };
                let mut renamed_specs = specs.clone();
                renamed_specs[renamed].name = format!("r{renamed}");
                renamed_specs[renamed].members_named = Some(specs[renamed].name.clone());
                let all = vec![true; specs.len()];
                let base = model(&mut rng, &specs, &all, &[]);
                let target = model(&mut rng, &renamed_specs, &all, &[]);
                let unordered = diff(&base, &[], &target, &[]);
                let ordered = order(unordered.clone(), &base, &[], &target, &[])
                    .unwrap_or_else(|error| panic!("a re-created key orders: {error:?}"));

                let (old, new) = (&specs[renamed], &renamed_specs[renamed]);
                let pkey = format!("{}_pkey", old.name);
                let mut collisions = vec![(
                    old.member("Constraint", &pkey),
                    new.member("Constraint", &pkey),
                )];
                let mut keys = collisions.clone();
                if let Some(unique) = old.unique_index {
                    let index = format!("{}_idx", old.name);
                    let pair = (old.member("Index", &index), new.member("Index", &index));
                    collisions.push(pair.clone());
                    if unique {
                        keys.push(pair);
                        unique_indexes += 1;
                    }
                }
                let foreign_keys: Vec<String> = specs
                    .iter()
                    .filter(|spec| spec.references == Some(renamed))
                    .map(|spec| {
                        let fk = spec.member("Constraint", &format!("{}_fk", spec.name));
                        format!("Alter {fk}")
                    })
                    .collect();
                for foreign_key in &foreign_keys {
                    for (old_key, new_key) in &keys {
                        assert_steps(
                            &ordered,
                            &[
                                foreign_key,
                                &format!("Drop {old_key}"),
                                &format!("Create {new_key}"),
                                &format!("Close {foreign_key}"),
                            ],
                        );
                    }
                }
                let mut both = obligations(&specs);
                both.extend(obligations(&renamed_specs));
                let expected: Vec<(String, String)> = foreign_keys
                    .iter()
                    .map(|foreign_key| (foreign_key.clone(), format!("Create {}", keys[0].1)))
                    .collect();
                verify_steps(
                    &mut tally,
                    &labels(&unordered),
                    &ordered,
                    &both,
                    &collisions,
                    &expected,
                );
                worlds += 1;
                rebuilt += foreign_keys.len();
            }
            println!(
                "{worlds} worlds, {rebuilt} foreign keys rebuilt, {unique_indexes} unique indexes re-created; per class (checked, violated unordered): {:?}",
                tally.classes
            );
            assert!(worlds >= 300, "only {worlds} worlds");
            assert!(rebuilt >= 300, "only {rebuilt} foreign keys rebuilt");
            assert!(unique_indexes >= 50, "only {unique_indexes} unique indexes");
            let (checked, violated) = tally.classes["collision"];
            assert!(
                checked >= 300 && violated >= 100,
                "collision checked {checked}, violated unordered {violated}"
            );
        }

        /// Every (dependent, provider) label pair, without the op, of a full
        /// generation of `specs`: the generator's own record of what each
        /// change needs ([`order`], Edges, on the target side), a table's
        /// create taking on its columns' types and owned sequences.
        fn needs(specs: &[Spec]) -> Vec<(String, String)> {
            let mut needs = Vec::new();
            for (position, spec) in specs.iter().enumerate() {
                let label = spec.label();
                needs.push((label.clone(), format!("Schema s{0}.s{0}", spec.schema)));
                let types: Vec<String> = spec
                    .types
                    .iter()
                    .chain(&spec.returns)
                    .map(|&(used, _)| specs[used].label())
                    .collect();
                match spec.kind {
                    Kind::Table => {}
                    Kind::Sequence => {
                        if let Some(table) = spec.owned_by {
                            needs.push((label, specs[table].member("Column", "id")));
                        }
                        continue;
                    }
                    _ => {
                        needs.extend(types.into_iter().map(|used| (label.clone(), used)));
                        for &read in &spec.reads {
                            needs.push((label.clone(), specs[read].label()));
                            if specs[read].kind == Kind::Table {
                                for column in specs[read].columns() {
                                    let column = specs[read].member("Column", &column);
                                    needs.push((label.clone(), column));
                                }
                            }
                        }
                        continue;
                    }
                }
                let owners: Vec<String> = specs
                    .iter()
                    .filter(|other| other.owned_by == Some(position))
                    .map(Spec::label)
                    .collect();
                let columns: Vec<String> = spec
                    .columns()
                    .iter()
                    .map(|column| spec.member("Column", column))
                    .collect();
                let id_column = &columns[0];
                for sequence in &owners {
                    needs.push((label.clone(), sequence.clone()));
                    needs.push((id_column.clone(), sequence.clone()));
                }
                for (used, used_type) in types.iter().enumerate() {
                    needs.push((label.clone(), used_type.clone()));
                    needs.push((
                        spec.member("Column", &format!("c{used}")),
                        used_type.clone(),
                    ));
                }
                if let Some(parent) = spec.partition_of {
                    for column in specs[parent].columns() {
                        needs.push((label.clone(), specs[parent].member("Column", &column)));
                    }
                }
                for (at, column) in columns.iter().enumerate() {
                    needs.push((column.clone(), label.clone()));
                    if at > 0 {
                        needs.push((column.clone(), columns[at - 1].clone()));
                    }
                }
                for (kind, user) in spec.column_users() {
                    let user = spec.member(kind, &user);
                    needs.push((user.clone(), label.clone()));
                    for column in &columns {
                        needs.push((user.clone(), column.clone()));
                    }
                }
                if let Some(referenced) = spec.references {
                    let key = &specs[referenced];
                    let fk = spec.member("Constraint", &format!("{}_fk", spec.stem()));
                    needs.push((
                        fk.clone(),
                        key.member("Constraint", &format!("{}_pkey", key.stem())),
                    ));
                    if key.unique_index == Some(true) {
                        needs.push((fk, key.member("Index", &format!("{}_idx", key.stem()))));
                    }
                }
                if let Some(function) = spec.trigger_function {
                    let trigger = spec.member("Trigger", &format!("{}_trg", spec.stem()));
                    needs.push((trigger, specs[function].label()));
                }
            }
            needs
        }

        /// A selection over a full generation, narrowed by
        /// `filter_selection`: the kept changes are exactly
        /// the selected entities with the members a schema or table carries,
        /// in the generation's order; the notices are exactly the
        /// generator's needs of a kept change that lie outside, once each,
        /// in change order, a table's members left to the table's own
        /// notice; and the kept set still orders.
        #[test]
        fn every_generated_selection_keeps_its_entities_and_assumes_what_they_need() {
            use crate::ddl::{EmptyScope, Scope, filter_selection};
            let mut rng = Rng(0x0DD1_0015);
            let (mut scopes, mut schema_scopes, mut empty) = (0, 0, 0);
            let (mut kept_changes, mut notices_named, mut folded) = (0, 0, 0);
            for _ in 0..CASES {
                let specs = world(&mut rng);
                let all = vec![true; specs.len()];
                let target = model(&mut rng, &specs, &all, &[]);
                let full = diff(&[], &[], &target, &[]);
                let full_labels: Vec<String> = full
                    .changes()
                    .iter()
                    .map(|change| identity_label(change.identity()))
                    .collect();
                let mut owner_of: HashMap<String, String> = HashMap::new();
                let mut carried: Vec<Vec<String>> = Vec::new();
                for spec in &specs {
                    let mut members: Vec<String> = Vec::new();
                    if spec.kind == Kind::Table {
                        members.extend(spec.columns().iter().map(|c| spec.member("Column", c)));
                        members.extend(
                            spec.column_users()
                                .iter()
                                .map(|(kind, user)| spec.member(kind, user)),
                        );
                    }
                    for member in &members {
                        owner_of.insert(member.clone(), spec.label());
                    }
                    carried.push(members);
                }
                let mut kept: HashSet<String> = HashSet::new();
                let mut picked: Vec<String> = Vec::new();
                let scope = if rng.chance(10) {
                    let schema = rng.below(SCHEMAS);
                    kept.insert(format!("Schema s{schema}.s{schema}"));
                    for (spec, members) in specs.iter().zip(&carried) {
                        if spec.schema == schema {
                            kept.insert(spec.label());
                            kept.extend(members.iter().cloned());
                        }
                    }
                    schema_scopes += 1;
                    Some(Scope::Schema(name(&format!("s{schema}"))))
                } else if rng.chance(3) {
                    Some(Scope::Selection(Vec::new()))
                } else {
                    None
                };
                let scope = scope.unwrap_or_else(|| {
                    for schema in 0..SCHEMAS {
                        if rng.chance(10) {
                            picked.push(format!("Schema s{schema}.s{schema}"));
                            kept.insert(format!("Schema s{schema}.s{schema}"));
                            for (spec, members) in specs.iter().zip(&carried) {
                                if spec.schema == schema {
                                    kept.insert(spec.label());
                                    kept.extend(members.iter().cloned());
                                }
                            }
                        }
                    }
                    for (spec, members) in specs.iter().zip(&carried) {
                        if rng.chance(30) {
                            picked.push(spec.label());
                            kept.insert(spec.label());
                            kept.extend(members.iter().cloned());
                        } else {
                            for member in members {
                                if rng.chance(15) {
                                    picked.push(member.clone());
                                    kept.insert(member.clone());
                                }
                            }
                        }
                    }
                    Scope::Selection(
                        picked
                            .iter()
                            .map(|wanted| {
                                let at = full_labels
                                    .iter()
                                    .position(|label| label == wanted)
                                    .unwrap_or_else(|| panic!("{wanted} is generated"));
                                full.changes()[at].identity().clone()
                            })
                            .collect(),
                    )
                });
                scopes += 1;
                let result = filter_selection(full.clone(), &scope, &target, &[]);
                if kept.is_empty() {
                    assert_eq!(result, Err(EmptyScope));
                    empty += 1;
                    continue;
                }
                let (selected, notices) =
                    result.unwrap_or_else(|_| panic!("a scope keeping {kept:?} is not empty"));
                let expected_kept: Vec<&String> = full_labels
                    .iter()
                    .filter(|label| kept.contains(*label))
                    .collect();
                let actual_kept: Vec<String> = selected
                    .changes()
                    .iter()
                    .map(|change| identity_label(change.identity()))
                    .collect();
                assert_eq!(actual_kept.iter().collect::<Vec<_>>(), expected_kept);
                let outside: HashSet<String> = needs(&specs)
                    .into_iter()
                    .filter(|(dependent, provider)| {
                        kept.contains(dependent) && !kept.contains(provider)
                    })
                    .map(|(_, provider)| provider)
                    .collect();
                let mut expected: Vec<&String> = outside
                    .iter()
                    .filter(|provider| {
                        !owner_of
                            .get(*provider)
                            .is_some_and(|owner| outside.contains(owner))
                    })
                    .collect();
                folded += outside.len() - expected.len();
                expected.sort_by_key(|label| full_labels.iter().position(|l| l == *label));
                let actual: Vec<String> = notices
                    .iter()
                    .map(|notice| {
                        assert_eq!(notice.kind(), WarningKind::AssumedToExist);
                        identity_label(notice.subject())
                    })
                    .collect();
                assert_eq!(
                    actual.iter().collect::<Vec<_>>(),
                    expected,
                    "kept {actual_kept:#?}"
                );
                order(selected, &[], &[], &target, &[]).unwrap_or_else(|error| {
                    panic!("a kept part of an acyclic world orders: {error:?}")
                });
                kept_changes += actual_kept.len();
                notices_named += actual.len();
            }
            println!(
                "{scopes} scopes ({schema_scopes} schema scopes, {empty} empty), {kept_changes} kept changes, {notices_named} notices, {folded} members left to their table's notice"
            );
            assert!(schema_scopes >= 200, "only {schema_scopes} schema scopes");
            assert!(empty >= 50, "only {empty} empty scopes");
            assert!(notices_named >= 5000, "only {notices_named} notices");
            assert!(folded >= 1000, "only {folded} folded members");
        }

        fn injected(kind: Kind, schema: usize, name: &str) -> Spec {
            Spec {
                kind,
                schema,
                name: name.to_string(),
                types: Vec::new(),
                returns: None,
                reads: Vec::new(),
                primary_key: false,
                unique_index: None,
                references: None,
                partition_of: None,
                trigger_function: None,
                owned_by: None,
                altered: false,
                members_named: None,
            }
        }

        /// A cycle a deferred view query breaks: a view `x0` reads `table`,
        /// whose new column is typed by `x0`, by an array of it, or by a
        /// composite `x1` over it. Returns the view's position and the
        /// column's label.
        fn inject_breakable(rng: &mut Rng, specs: &mut Vec<Spec>, table: usize) -> (usize, String) {
            let view_at = specs.len();
            let mut reader = injected(Kind::View, rng.below(SCHEMAS), "x0");
            reader.reads.push(table);
            specs.push(reader);
            let typed_by = match rng.below(3) {
                0 => (view_at, false),
                1 => (view_at, true),
                _ => {
                    let mut wrapper = injected(Kind::Composite, rng.below(SCHEMAS), "x1");
                    wrapper.types.push((view_at, rng.chance(50)));
                    specs.push(wrapper);
                    (specs.len() - 1, false)
                }
            };
            specs[table].types.push(typed_by);
            let column =
                specs[table].member("Column", &format!("c{}", specs[table].types.len() - 1));
            (view_at, column)
        }

        /// A cycle no deferral breaks, with a view `x9` waiting on it:
        /// either a materialized view `x2` reading `table`, whose new
        /// column is typed by `x2` — `x2` reads every column of `table`,
        /// each of which follows `table`, whose create lists the column
        /// typed by `x2` and so follows `x2`: `table` and all its columns
        /// join the cycle — or two views `x2` and `x3` reading each other.
        /// Returns the labels of the cycle's members.
        fn inject_unbreakable(rng: &mut Rng, specs: &mut Vec<Spec>, table: usize) -> Vec<String> {
            let first = specs.len();
            let members = if rng.chance(50) {
                let mut reader = injected(Kind::MaterializedView, rng.below(SCHEMAS), "x2");
                reader.reads.push(table);
                specs.push(reader);
                specs[table].types.push((first, false));
                let mut members = vec![specs[first].label(), specs[table].label()];
                for column in specs[table].columns() {
                    members.push(specs[table].member("Column", &column));
                }
                members
            } else {
                let mut one = injected(Kind::View, rng.below(SCHEMAS), "x2");
                one.reads.extend([table, first + 1]);
                let mut other = injected(Kind::View, rng.below(SCHEMAS), "x3");
                other.reads.push(first);
                specs.extend([one, other]);
                vec![specs[first].label(), specs[first + 1].label()]
            };
            let mut waiter = injected(Kind::View, rng.below(SCHEMAS), "x9");
            waiter.reads.push(first);
            specs.push(waiter);
            members
        }

        /// Worlds with injected cycles. A breakable one orders with exactly
        /// the injected view's closing deferred past the column typed by
        /// it, and with every generated obligation met; an unbreakable one
        /// is an [`OrderingError`] naming exactly its members — never the
        /// waiting view, nor a breakable cycle of the same world.
        #[test]
        fn every_injected_cycle_is_broken_or_named() {
            let mut rng = Rng(0x0DD1_0009);
            let mut tally = Tally::default();
            let (mut broken, mut named_cycles) = (0, 0);
            for _ in 0..CASES {
                let mut specs = world(&mut rng);
                let Some(table) = rng.pick(&earlier(&specs, &[Kind::Table])) else {
                    continue;
                };
                let (view_at, column) = inject_breakable(&mut rng, &mut specs, table);
                let unbreakable = rng
                    .chance(40)
                    .then(|| inject_unbreakable(&mut rng, &mut specs, table));
                let all = vec![true; specs.len()];
                let target = model(&mut rng, &specs, &all, &[]);
                let unordered = diff(&[], &[], &target, &[]);
                let result = order(unordered.clone(), &[], &[], &target, &[]);
                if let Some(mut members) = unbreakable {
                    let error = result.expect_err("an unbreakable cycle is an error");
                    let mut actual: Vec<String> =
                        error.cycle().iter().map(identity_label).collect();
                    actual.sort();
                    members.sort();
                    assert_eq!(actual, members);
                    named_cycles += 1;
                    continue;
                }
                let ordered =
                    result.unwrap_or_else(|error| panic!("a breakable cycle orders: {error:?}"));
                let view = format!("Create {}", specs[view_at].label());
                let mut expected = owned_deferrals(&specs, None, &all);
                expected.push((view.clone(), format!("Create {column}")));
                verify_steps(
                    &mut tally,
                    &labels(&unordered),
                    &ordered,
                    &obligations(&specs),
                    &[],
                    &expected,
                );
                let removed = ordered_or_panic(&target, &[]);
                verify_steps(
                    &mut tally,
                    &labels(&diff(&target, &[], &[], &[])),
                    &removed,
                    &obligations(&specs),
                    &[],
                    &[(
                        format!("Drop {}", specs[view_at].label()),
                        format!("Drop {column}"),
                    )],
                );
                broken += 1;
            }
            println!(
                "{broken} breakable worlds ordered (created and dropped), {named_cycles} unbreakable named; per class (checked, violated unordered): {:?}",
                tally.classes
            );
            assert!(broken >= 1000, "only {broken} breakable worlds");
            assert!(
                named_cycles >= 500,
                "only {named_cycles} unbreakable worlds"
            );
            for class in ["reads", "view columns", "type", "deferred closing"] {
                let (checked, violated) = tally.classes.get(class).copied().unwrap_or_default();
                assert!(checked >= 1000, "{class} checked only {checked} times");
                assert!(
                    violated >= 100,
                    "{class}: the diff order violated only {violated}"
                );
            }
        }

        fn ordered_or_panic(base: &[SchemaModel], target: &[SchemaModel]) -> ChangeSet {
            order(diff(base, &[], target, &[]), base, &[], target, &[])
                .unwrap_or_else(|error| panic!("a breakable cycle orders: {error:?}"))
        }
    }
}
