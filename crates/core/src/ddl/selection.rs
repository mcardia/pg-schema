//! Generation scopes: [`filter_selection`] narrows a full generation's
//! [`ChangeSet`] to a [`Scope`] and names what the scope assumes to exist
//! (`specs/ddl-generation/tasks.md` task 15). Its tests sit beside
//! [`super::emit`](fn@super::emit)'s, since a scope is seen in its script.

use thiserror::Error;

use super::change::{ChangeSet, EntityIdentity, Warning, WarningKind};
use super::order::prerequisites;
use crate::editing::EntityKind;
use crate::model::{Extension, ObjectName, SchemaModel};

/// What a generation emits (C4 `Scope`; spec.md, Generation scopes and
/// entry points).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// Every change: the Database menu's whole-model generation.
    WholeModel,
    /// The schema of this name and everything in it: a schema tab or tree
    /// section.
    Schema(ObjectName),
    /// The entities a tree or diagram selection holds, each by its
    /// [`EntityIdentity`] as a full generation's change addresses it.
    Selection(Vec<EntityIdentity>),
}

/// A scope that holds no change: an empty model, an empty selection, or
/// one that names nothing the model holds. It produces a message, not an
/// empty script (spec.md, Generation scopes and entry points).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the generation scope holds nothing to generate")]
pub struct EmptyScope;

/// Narrows `changes`, a full generation `diff(empty, model)` of the target
/// models, to the changes `scope` holds, and names as
/// [`WarningKind::AssumedToExist`] notices the prerequisites it leaves out
/// (spec.md: "the script contains exactly the selected entities …;
/// prerequisites outside the selection are not emitted but are listed as
/// informational notices"; C4 `DdlEngine.filter_selection`). The diff-script
/// flow takes no scope: its empty change set is the idempotent empty script
/// (spec.md, idempotence), never an [`EmptyScope`].
///
/// What a scope holds:
/// - [`Scope::WholeModel`]: every change;
/// - [`Scope::Schema`]: every change addressed in that schema, the schema's
///   own included, and no extension: an extension belongs to the database,
///   not to its install schema (`docs/reference/model-files.md`, Extension),
///   as `pg_dump --schema` leaves extensions out;
/// - [`Scope::Selection`]: each change whose identity a selected one equals,
///   plus the members a selected entity carries — a schema, as
///   [`Scope::Schema`] does; a table, its columns, constraints, indexes,
///   triggers, and RLS policies; a materialized view, its indexes — since a
///   table is selected whole, and `CREATE TABLE` lists its columns
///   ([`super::emit`](fn@super::emit)). A partition is a table of its own
///   and goes with its parent only when selected too.
///
/// The kept changes keep their order and the warnings whose subject one
/// of them carries as its identity. The result holds no deferred closing
/// and is ordered afterwards: [`super::order`](fn@super::order) computes
/// its [`super::DeferredClosing`]s from the changes alone, so an input's
/// closings are dropped, not remapped.
///
/// Notices: a prerequisite is a left-out change that a kept create or
/// alter needs — the target side of [`super::order`](fn@super::order)'s
/// edges, read as if nothing were deferred. It is named once, by its
/// change's identity, in change order. A member whose table or
/// materialized view is itself named is left to its owner's notice, the
/// owner being assumed as the model holds it. What those edges
/// over-approximate stays so: every extension of the model is named for
/// any kept entity of a schema, since the model lists no extension's
/// objects, and every column of a partition's parent for the partition. A
/// kept drop names nothing, the scopes being the CREATE-only flows'
/// (spec.md, In scope). A prerequisite outside the model — a reference the
/// import marked external — has no change and is never named here. A
/// prerequisite held only in expression or body text — a CHECK, default,
/// index expression, policy or view calling a model function — is not one
/// of those edges and is never named either (`docs/decisions.md`,
/// `routine-text-dependencies-unordered`).
///
/// Errors: [`EmptyScope`] when the scope keeps no change.
pub fn filter_selection(
    changes: ChangeSet,
    scope: &Scope,
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Result<(ChangeSet, Vec<Warning>), EmptyScope> {
    let keep: Vec<bool> = changes
        .changes()
        .iter()
        .map(|change| scope.holds(change.identity()))
        .collect();
    let notices = notices(&changes, &keep, target_schemas, target_extensions);
    let kept = changes.retained(&keep);
    if kept.is_empty() {
        return Err(EmptyScope);
    }
    Ok((kept, notices))
}

impl Scope {
    /// Whether a change addressed by `identity` is in this scope
    /// ([`filter_selection`]).
    fn holds(&self, identity: &EntityIdentity) -> bool {
        match self {
            Self::WholeModel => true,
            Self::Schema(schema) => in_schema(identity, schema),
            Self::Selection(selected) => selected
                .iter()
                .any(|entity| entity == identity || carries(entity, identity)),
        }
    }
}

/// Whether `identity` is addressed in `schema`, an extension never.
fn in_schema(identity: &EntityIdentity, schema: &ObjectName) -> bool {
    identity.kind() != EntityKind::Extension && identity.schema() == schema
}

/// Whether `identity` is a member `owner` carries ([`filter_selection`]).
fn carries(owner: &EntityIdentity, identity: &EntityIdentity) -> bool {
    match owner.kind() {
        EntityKind::Schema => in_schema(identity, owner.name()),
        _ => member_of_relation(owner, identity),
    }
}

/// Whether `identity` is a member of `owner`, a table or materialized view.
fn member_of_relation(owner: &EntityIdentity, identity: &EntityIdentity) -> bool {
    matches!(
        owner.kind(),
        EntityKind::Table | EntityKind::MaterializedView
    ) && identity.schema() == owner.schema()
        && identity.parent_table() == Some(owner.name())
}

/// The [`WarningKind::AssumedToExist`] notices of the changes `keep`
/// drops ([`filter_selection`], Notices).
fn notices(
    changes: &ChangeSet,
    keep: &[bool],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Vec<Warning> {
    let all = changes.changes();
    let mut needed: Vec<usize> = prerequisites(all, target_schemas, target_extensions)
        .into_iter()
        .zip(keep)
        .filter(|&(_, &kept)| kept)
        .flat_map(|(positions, _)| positions)
        .filter(|&position| !keep[position])
        .collect();
    needed.sort_unstable();
    needed.dedup();
    let named: Vec<&EntityIdentity> = needed
        .iter()
        .map(|&position| all[position].identity())
        .collect();
    named
        .iter()
        .filter(|&&identity| {
            !named
                .iter()
                .any(|&owner| member_of_relation(owner, identity))
        })
        .map(|&identity| Warning::new(WarningKind::AssumedToExist, identity.clone()))
        .collect()
}
