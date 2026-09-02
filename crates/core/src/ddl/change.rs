//! Change-set types and the [`diff`] API skeleton
//! (`specs/ddl-generation/tasks.md` task 1).
//!
//! [`EntityIdentity`] is the C4 identity carriage FR-007 later reuses:
//! C4 addressing (`schema` + `kind` + `name`, as [`ObjectName`]) plus the
//! model's stable [`EntityId`] (OID-anchored survivors) and the same
//! parent-table context [`crate::editing::EntityRef`] already requires
//! for table-scoped kinds. Addressing rules are reused from
//! [`EntityRef`] — this type does not mint a second `EntityKind`.

use crate::editing::{EntityKind, EntityRef, EntityRefError};
use crate::model::{EntityId, Extension, ObjectName, SchemaModel};

/// One create / alter / drop in a [`ChangeSet`] (C4 `ChangeOp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeOp {
    Create,
    Alter,
    Drop,
}

/// Addressing plus stable merge identity for one change (C4 `EntityIdentity`).
///
/// Field-level shape is the C4 inference-log refinement: schema + kind +
/// name from PostgreSQL addressing, [`EntityId`] so live-sync can match
/// OID-anchored survivors, and `parent_table` so a table-scoped kind
/// cannot look schema-scoped (`orders.id`). [`EntityKind::Schema`] uses
/// the same identifier for schema and name
/// ([`EntityIdentity::for_schema`]). [`EntityKind::Extension`] takes the
/// install schema as its addressing schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityIdentity {
    id: EntityId,
    addressing: EntityRef,
}

impl EntityIdentity {
    /// Schema-scoped or database-scoped identity. Rejects a table-scoped
    /// [`EntityKind`] — use [`EntityIdentity::with_parent_table`]. Rejects
    /// [`EntityKind::Schema`] — use [`EntityIdentity::for_schema`].
    pub fn new(
        id: EntityId,
        schema: ObjectName,
        name: ObjectName,
        kind: EntityKind,
    ) -> Result<Self, EntityRefError> {
        Ok(Self {
            id,
            addressing: EntityRef::new(schema, name, kind)?,
        })
    }

    /// Table-scoped identity. Rejects a kind that is not table-scoped —
    /// use [`EntityIdentity::new`].
    pub fn with_parent_table(
        id: EntityId,
        schema: ObjectName,
        parent_table: ObjectName,
        name: ObjectName,
        kind: EntityKind,
    ) -> Result<Self, EntityRefError> {
        Ok(Self {
            id,
            addressing: EntityRef::with_parent_table(schema, parent_table, name, kind)?,
        })
    }

    /// A schema as its own identity — `schema` and `name` are the same
    /// identifier because the entity *is* the schema.
    pub fn for_schema(id: EntityId, name: ObjectName) -> Self {
        Self {
            id,
            addressing: EntityRef::for_schema(name),
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn schema(&self) -> &ObjectName {
        self.addressing.schema()
    }

    pub fn name(&self) -> &ObjectName {
        self.addressing.name()
    }

    pub fn kind(&self) -> EntityKind {
        self.addressing.kind()
    }

    pub fn parent_table(&self) -> Option<&ObjectName> {
        self.addressing.parent_table()
    }
}

/// One typed operation against a named entity (C4 `Change`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    identity: EntityIdentity,
    op: ChangeOp,
}

impl Change {
    pub fn new(identity: EntityIdentity, op: ChangeOp) -> Self {
        Self { identity, op }
    }

    pub fn identity(&self) -> &EntityIdentity {
        &self.identity
    }

    pub fn op(&self) -> ChangeOp {
        self.op
    }
}

/// Pairwise-diff result consumed later by emission and by FR-007
/// (C4 `ChangeSet`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSet {
    changes: Vec<Change>,
}

impl ChangeSet {
    pub fn new(changes: Vec<Change>) -> Self {
        Self { changes }
    }

    pub fn empty() -> Self {
        Self {
            changes: Vec::new(),
        }
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Pairwise comparison of two already-normalized models (ADR-008
/// `pg_get_*` forms on both sides). Full generation is `diff(empty, model)`;
/// a diff script is `diff(introspected, model)`.
///
/// This task lands the callable skeleton only. Per-entity pairwise
/// comparison is tasks 2–5; until then every call returns an empty
/// change set, including the empty-vs-empty pair this function is
/// tested against.
pub fn diff(
    _base_schemas: &[SchemaModel],
    _base_extensions: &[Extension],
    _target_schemas: &[SchemaModel],
    _target_extensions: &[Extension],
) -> ChangeSet {
    ChangeSet::empty()
}

/// Stateless namespace around [`diff`] (C4 `DdlEngine`). Not a stateful
/// object — ADR-003: the engine is pure functions over domain types.
pub struct DdlEngine;

impl DdlEngine {
    pub fn diff(
        base_schemas: &[SchemaModel],
        base_extensions: &[Extension],
        target_schemas: &[SchemaModel],
        target_extensions: &[Extension],
    ) -> ChangeSet {
        diff(
            base_schemas,
            base_extensions,
            target_schemas,
            target_extensions,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn identity_for(kind: EntityKind) -> EntityIdentity {
        let entity_id = id(&format!("eid_{kind:?}"));
        if kind == EntityKind::Schema {
            EntityIdentity::for_schema(entity_id, name("sales"))
        } else if kind.is_table_scoped() {
            EntityIdentity::with_parent_table(
                entity_id,
                name("sales"),
                name("orders"),
                name("item"),
                kind,
            )
            .unwrap()
        } else {
            EntityIdentity::new(entity_id, name("sales"), name("item"), kind).unwrap()
        }
    }

    #[test]
    fn change_set_holds_create_alter_and_drop() {
        let changes = ChangeSet::new(vec![
            Change::new(identity_for(EntityKind::Table), ChangeOp::Create),
            Change::new(identity_for(EntityKind::View), ChangeOp::Alter),
            Change::new(identity_for(EntityKind::Sequence), ChangeOp::Drop),
        ]);
        let ops: Vec<ChangeOp> = changes.changes().iter().map(Change::op).collect();
        assert_eq!(ops, vec![ChangeOp::Create, ChangeOp::Alter, ChangeOp::Drop]);
    }

    #[test]
    fn every_entity_kind_can_be_the_identity_of_a_change() {
        for &kind in EntityKind::ALL {
            let identity = identity_for(kind);
            assert_eq!(identity.kind(), kind);
            for op in [ChangeOp::Create, ChangeOp::Alter, ChangeOp::Drop] {
                let change = Change::new(identity.clone(), op);
                assert_eq!(change.identity().kind(), kind);
                assert_eq!(change.op(), op);
            }
        }
    }

    #[test]
    fn change_preserves_identity_fields() {
        for &kind in EntityKind::ALL {
            let identity = identity_for(kind);
            let change = Change::new(identity.clone(), ChangeOp::Alter);
            let carried = change.identity();
            assert_eq!(carried.id(), identity.id());
            assert_eq!(carried.schema(), identity.schema());
            assert_eq!(carried.name(), identity.name());
            assert_eq!(carried.kind(), kind);
            assert_eq!(carried.parent_table(), identity.parent_table());
            if kind.is_table_scoped() {
                assert_eq!(
                    carried.parent_table().map(ObjectName::as_str),
                    Some("orders"),
                    "{kind:?} must carry the parent table"
                );
            } else {
                assert!(
                    carried.parent_table().is_none(),
                    "{kind:?} must not invent a parent table"
                );
            }
        }
    }

    #[test]
    fn diff_of_two_empty_models_is_empty() {
        let via_fn = diff(&[], &[], &[], &[]);
        assert!(via_fn.is_empty());
        assert!(via_fn.changes().is_empty());

        let via_engine = DdlEngine::diff(&[], &[], &[], &[]);
        assert!(via_engine.is_empty());
        assert_eq!(via_fn, via_engine);
    }

    #[test]
    fn table_scoped_identity_requires_a_parent_table() {
        for &kind in EntityKind::ALL {
            if !kind.is_table_scoped() {
                continue;
            }
            assert_eq!(
                EntityIdentity::new(id("eid"), name("sales"), name("id"), kind),
                Err(EntityRefError::ParentTableRequired { kind })
            );
            let identity = EntityIdentity::with_parent_table(
                id("eid"),
                name("sales"),
                name("orders"),
                name("id"),
                kind,
            )
            .unwrap();
            assert_eq!(identity.id().as_str(), "eid");
            assert_eq!(identity.schema().as_str(), "sales");
            assert_eq!(identity.name().as_str(), "id");
            assert_eq!(identity.kind(), kind);
            assert_eq!(
                identity.parent_table().map(ObjectName::as_str),
                Some("orders")
            );
        }
    }

    #[test]
    fn schema_scoped_identity_rejects_a_parent_table() {
        for &kind in EntityKind::ALL {
            if kind.is_table_scoped() {
                continue;
            }
            assert_eq!(
                EntityIdentity::with_parent_table(
                    id("eid"),
                    name("sales"),
                    name("orders"),
                    name("target"),
                    kind,
                ),
                Err(EntityRefError::ParentTableNotApplicable { kind })
            );
            if kind == EntityKind::Schema {
                assert_eq!(
                    EntityIdentity::new(id("eid"), name("sales"), name("target"), kind),
                    Err(EntityRefError::SchemaIdentityMismatch)
                );
            } else {
                let identity =
                    EntityIdentity::new(id("eid"), name("sales"), name("target"), kind).unwrap();
                assert!(identity.parent_table().is_none());
            }
        }
    }

    #[test]
    fn schema_identity_uses_the_schema_name_for_both_fields() {
        let identity = EntityIdentity::for_schema(id("sch_hr"), name("hr"));
        assert_eq!(identity.id().as_str(), "sch_hr");
        assert_eq!(identity.kind(), EntityKind::Schema);
        assert_eq!(identity.schema().as_str(), "hr");
        assert_eq!(identity.name().as_str(), "hr");
        assert!(identity.parent_table().is_none());
    }

    #[test]
    fn extension_identity_uses_install_schema_as_addressing_schema() {
        let identity = EntityIdentity::new(
            id("ext_citext"),
            name("public"),
            name("citext"),
            EntityKind::Extension,
        )
        .unwrap();
        assert_eq!(identity.schema().as_str(), "public");
        assert_eq!(identity.name().as_str(), "citext");
        assert_eq!(identity.kind(), EntityKind::Extension);
        assert!(identity.parent_table().is_none());
    }
}
