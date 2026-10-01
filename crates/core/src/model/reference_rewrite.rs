//! The one place an entity is rebuilt with a different `external` flag on
//! its [`Reference`]-typed fields.
//!
//! Every entity type is an immutable value (this module's parent docs):
//! none exposes a setter for a reference's `external` bool, so a flag is
//! changed by rebuilding the owning entity from its public constructor and
//! accessors, with [`Reference::with_external`] on the reference. That
//! rebuild lives here once, over a *resolver*, and the two callers that
//! need it share it:
//!
//! - the importer's assembly, whose resolver is the import selection's
//!   [`super::CrossReferenceGraph`] (a two-way derivation: the flag becomes
//!   whatever the graph resolves);
//! - the editor's commit, whose resolver is the project reader's own lookup
//!   and flips one way only (`external: true` to `false`, when the target
//!   has entered the model).
//!
//! ## The resolver
//!
//! A resolver is called once for every [`Reference`] of an entity, with the
//! [`ReferenceSite`] that says which field the reference sits in, the id of
//! the *top-level* entity being rebuilt (the table of a table's constraint,
//! the extension of its install schema), the id of the entity that *owns*
//! the reference (the constraint or trigger itself, or the top-level entity
//! when it owns the field directly) and the reference. It returns the
//! `external` value the reference must carry. Returning the value the
//! reference already has leaves it untouched.
//!
//! ## What a rewrite returns
//!
//! Each `rewrite_*` function returns `Some(rebuilt)` only when at least one
//! reference of the entity changed, and `None` otherwise: an entity with no
//! changed reference is never rebuilt, which is also why a caller that needs
//! a value in either case takes `unwrap_or_else(|| entity.clone())` (the
//! importer does). The rebuild is lossless: every field other than a changed
//! reference is carried over, so a rewrite that flips one reference differs
//! from its input in that reference only.

use super::{
    Constraint, ConstraintKind, ConstraintTriggerDetails, Deferrability, EntityId, Extension,
    MaterializedView, PartitionMembership, Reference, Sequence, Table, Trigger, View,
};

/// The field a [`Reference`] sits in. The eight sites are exactly the
/// reference fields `docs/reference/model-files.md` names, and the reader
/// resolves each against the namespace its site fixes (`project::semantic`'s
/// reference index).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ReferenceSite {
    /// An extension's `installSchema`.
    InstallSchema,
    /// A sequence's `ownedBy` (a `schema.table.column` name).
    OwnedBy,
    /// A table's `partitionOf` parent.
    PartitionParent,
    /// A foreign key's `referencedTable`.
    ForeignKeyTable,
    /// A trigger's `function`.
    TriggerFunction,
    /// A constraint trigger's `constraintTable`.
    ConstraintTable,
    /// An entry of a view's `dependencies`.
    ViewDependency,
    /// An entry of a materialized view's `dependencies`.
    MaterializedViewDependency,
}

/// The resolver closure type (module docs above): site, top-level entity
/// id, owning entity id, reference; returns the `external` value to carry.
pub(crate) type Resolver<'a> =
    &'a mut dyn FnMut(ReferenceSite, &EntityId, &EntityId, &Reference) -> bool;

/// `Some(reference with the resolved flag)` when the resolver changes it.
fn rewritten(
    resolve: &mut dyn FnMut(ReferenceSite, &EntityId, &EntityId, &Reference) -> bool,
    site: ReferenceSite,
    top: &EntityId,
    owner: &EntityId,
    reference: &Reference,
) -> Option<Reference> {
    let external = resolve(site, top, owner, reference);
    (external != reference.external()).then(|| reference.with_external(external))
}

/// `Some(references)` with every changed entry replaced, `None` when none
/// changed. The resolver is called once per entry, in order.
fn rewritten_all(
    resolve: &mut dyn FnMut(ReferenceSite, &EntityId, &EntityId, &Reference) -> bool,
    site: ReferenceSite,
    top: &EntityId,
    references: &[Reference],
) -> Option<Vec<Reference>> {
    let mut changed: Option<Vec<Reference>> = None;
    for (position, reference) in references.iter().enumerate() {
        if let Some(replacement) = rewritten(resolve, site, top, top, reference) {
            changed.get_or_insert_with(|| references.to_vec())[position] = replacement;
        }
    }
    changed
}

/// `extension` with its `installSchema` rewritten, or `None` when unchanged.
pub(crate) fn rewrite_extension_references(
    extension: &Extension,
    resolve: Resolver<'_>,
) -> Option<Extension> {
    let install_schema = rewritten(
        resolve,
        ReferenceSite::InstallSchema,
        extension.id(),
        extension.id(),
        extension.install_schema(),
    )?;
    Some(Extension::new(
        extension.id().clone(),
        extension.name().clone(),
        extension.version().clone(),
        extension.relocatable(),
        install_schema,
        extension.comment().map(str::to_string),
    ))
}

/// `sequence` with its `ownedBy` rewritten, or `None` when unchanged.
pub(crate) fn rewrite_sequence_references(
    sequence: &Sequence,
    resolve: Resolver<'_>,
) -> Option<Sequence> {
    let owned_by = rewritten(
        resolve,
        ReferenceSite::OwnedBy,
        sequence.id(),
        sequence.id(),
        sequence.owned_by()?,
    )?;
    Some(Sequence::new(
        sequence.id().clone(),
        sequence.name().clone(),
        sequence.data_type().clone(),
        sequence.unlogged(),
        sequence.start_value(),
        sequence.increment_by(),
        sequence.min_value(),
        sequence.max_value(),
        sequence.cache_size(),
        sequence.cycle(),
        Some(owned_by),
        sequence.comment().map(str::to_string),
    ))
}

/// `view` with its `dependencies` rewritten, or `None` when unchanged.
pub(crate) fn rewrite_view_references(view: &View, resolve: Resolver<'_>) -> Option<View> {
    let dependencies = rewritten_all(
        resolve,
        ReferenceSite::ViewDependency,
        view.id(),
        view.dependencies(),
    )?;
    Some(View::new(
        view.id().clone(),
        view.name().clone(),
        view.columns().to_vec(),
        view.definition().clone(),
        dependencies,
        view.check_option(),
        view.security_barrier(),
        view.security_invoker(),
        view.comment().map(str::to_string),
    ))
}

/// `materialized_view` with its `dependencies` rewritten, or `None` when
/// unchanged.
pub(crate) fn rewrite_materialized_view_references(
    materialized_view: &MaterializedView,
    resolve: Resolver<'_>,
) -> Option<MaterializedView> {
    let dependencies = rewritten_all(
        resolve,
        ReferenceSite::MaterializedViewDependency,
        materialized_view.id(),
        materialized_view.dependencies(),
    )?;
    Some(MaterializedView::new(
        materialized_view.id().clone(),
        materialized_view.name().clone(),
        materialized_view.columns().to_vec(),
        materialized_view.definition().clone(),
        dependencies,
        materialized_view.populated(),
        materialized_view.indexes().to_vec(),
        materialized_view.comment().map(str::to_string),
    ))
}

/// `table` with the references of its constraints, triggers and partition
/// membership rewritten, or `None` when none changed. Every other field
/// (columns, indexes, row security, RLS policies, partitioning) is carried
/// over.
pub(crate) fn rewrite_table_references(table: &Table, resolve: Resolver<'_>) -> Option<Table> {
    let top = table.id();
    let membership = table
        .partition_membership()
        .and_then(|membership| rewrite_partition_membership(membership, top, resolve));
    let constraints: Vec<Option<Constraint>> = table
        .constraints()
        .iter()
        .map(|constraint| rewrite_constraint(constraint, top, resolve))
        .collect();
    let triggers: Vec<Option<Trigger>> = table
        .triggers()
        .iter()
        .map(|trigger| rewrite_trigger(trigger, top, resolve))
        .collect();
    if membership.is_none()
        && constraints.iter().all(Option::is_none)
        && triggers.iter().all(Option::is_none)
    {
        return None;
    }
    Some(Table::new(
        table.id().clone(),
        table.name().clone(),
        table.comment().map(str::to_string),
        table.unlogged(),
        table.columns().to_vec(),
        constraints
            .into_iter()
            .zip(table.constraints())
            .map(|(rebuilt, original)| rebuilt.unwrap_or_else(|| original.clone()))
            .collect(),
        table.indexes().to_vec(),
        triggers
            .into_iter()
            .zip(table.triggers())
            .map(|(rebuilt, original)| rebuilt.unwrap_or_else(|| original.clone()))
            .collect(),
        table.row_security(),
        table.rls_policies().to_vec(),
        table.partitioning().cloned(),
        membership.or_else(|| table.partition_membership().cloned()),
    ))
}

/// `membership` with `parent` (`partitionOf`) rewritten, or `None`.
fn rewrite_partition_membership(
    membership: &PartitionMembership,
    top: &EntityId,
    resolve: Resolver<'_>,
) -> Option<PartitionMembership> {
    let parent = rewritten(
        resolve,
        ReferenceSite::PartitionParent,
        top,
        top,
        membership.parent(),
    )?;
    Some(PartitionMembership::new(
        parent,
        membership.bound().to_string(),
        membership.is_default(),
    ))
}

/// `constraint` with a foreign key's `referenced_table` rewritten, or
/// `None`: only [`ConstraintKind::ForeignKey`] carries a [`Reference`].
fn rewrite_constraint(
    constraint: &Constraint,
    top: &EntityId,
    resolve: Resolver<'_>,
) -> Option<Constraint> {
    let ConstraintKind::ForeignKey {
        columns,
        referenced_table,
        referenced_columns,
        on_delete,
        on_update,
        match_type,
        deferrability,
        not_valid,
    } = constraint.kind()
    else {
        return None;
    };
    let referenced_table = rewritten(
        resolve,
        ReferenceSite::ForeignKeyTable,
        top,
        constraint.id(),
        referenced_table,
    )?;
    Some(Constraint::new(
        constraint.id().clone(),
        constraint.name().clone(),
        ConstraintKind::ForeignKey {
            columns: columns.clone(),
            referenced_table,
            referenced_columns: referenced_columns.clone(),
            on_delete: on_delete.clone(),
            on_update: *on_update,
            match_type: *match_type,
            deferrability: *deferrability,
            not_valid: *not_valid,
        },
    ))
}

/// `trigger` with `function` and a constraint trigger's `constraint_table`
/// rewritten, or `None`. `Trigger` exposes its constraint-trigger facet
/// only through [`Trigger::is_constraint_trigger`], [`Trigger::deferrable`],
/// [`Trigger::initially_deferred`] and [`Trigger::constraint_table`], which
/// is enough to rebuild it exactly: `is_constraint_trigger() == false` means
/// no details; otherwise the deferrable pair round-trips losslessly back to
/// [`Deferrability`], a type with no state the pair cannot represent.
fn rewrite_trigger(trigger: &Trigger, top: &EntityId, resolve: Resolver<'_>) -> Option<Trigger> {
    let function = rewritten(
        resolve,
        ReferenceSite::TriggerFunction,
        top,
        trigger.id(),
        trigger.function(),
    );
    let constraint_table = trigger.constraint_table().and_then(|reference| {
        rewritten(
            resolve,
            ReferenceSite::ConstraintTable,
            top,
            trigger.id(),
            reference,
        )
    });
    if function.is_none() && constraint_table.is_none() {
        return None;
    }
    let constraint_trigger = trigger.is_constraint_trigger().then(|| {
        let deferrability = if trigger.deferrable() {
            Deferrability::Deferrable {
                initially_deferred: trigger.initially_deferred(),
            }
        } else {
            Deferrability::NotDeferrable
        };
        ConstraintTriggerDetails::new(
            deferrability,
            constraint_table.or_else(|| trigger.constraint_table().cloned()),
        )
    });
    Some(Trigger::new(
        trigger.id().clone(),
        trigger.name().clone(),
        trigger.timing(),
        trigger.events().to_vec(),
        trigger.level(),
        function.unwrap_or_else(|| trigger.function().clone()),
        trigger.arguments().to_vec(),
        trigger.columns().map(<[String]>::to_vec),
        trigger.when_expression().map(str::to_string),
        trigger.old_transition_table_name().cloned(),
        trigger.new_transition_table_name().cloned(),
        trigger.enabled(),
        constraint_trigger,
        trigger.comment().map(str::to_string),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AccessMethod, CheckOption, Column, ColumnGenerationRule, ColumnOrExpression, DataType,
        Definition, DeleteAction, ExtensionVersion, Index, IndexColumn, MatchType, NullsOrder,
        ObjectName, PartitionStrategy, Partitioning, PolicyCommand, ReferentialAction, RlsPolicy,
        RowSecurity, SortOrder, TriggerEvent, TriggerLevel, TriggerTiming, ViewColumn,
    };

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn reference(qualified_name: &str, external: bool) -> Reference {
        Reference::new(qualified_name, external).unwrap()
    }

    fn column() -> Column {
        Column::new(
            id("col_id"),
            name("id"),
            DataType::new("integer").unwrap(),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        )
    }

    /// A foreign key whose every non-reference field is non-default, and
    /// differs between the `external` and `!external` constructions (the
    /// two foreign keys of [`busy_table`] sit on opposite sides), so a
    /// rebuild that hard-codes or drops any of them is visible.
    fn foreign_key(constraint_id: &str, target: &str, external: bool) -> Constraint {
        Constraint::new(
            id(constraint_id),
            name(constraint_id),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into(), "tenant".into()],
                referenced_table: reference(target, external),
                referenced_columns: vec!["ref_id".into(), "ref_tenant".into()],
                on_delete: if external {
                    DeleteAction::SetNull {
                        columns: Some(vec!["id".into()]),
                    }
                } else {
                    DeleteAction::Cascade
                },
                on_update: if external {
                    ReferentialAction::Cascade
                } else {
                    ReferentialAction::SetNull
                },
                match_type: if external {
                    MatchType::Full
                } else {
                    MatchType::Partial
                },
                deferrability: Deferrability::Deferrable {
                    initially_deferred: external,
                },
                not_valid: external,
            },
        )
    }

    /// An index whose every field is non-default and driven by `flag`.
    fn rich_index(index_id: &str, flag: bool) -> Index {
        Index::new(
            id(index_id),
            name(index_id),
            flag,
            AccessMethod::new("gin").unwrap(),
            vec![
                IndexColumn::new(
                    ColumnOrExpression::Column("id".into()),
                    None,
                    Some(SortOrder::Desc),
                    Some(NullsOrder::First),
                    Some("C".into()),
                ),
                IndexColumn::new(
                    ColumnOrExpression::Expression("lower(name)".into()),
                    None,
                    Some(SortOrder::Asc),
                    Some(NullsOrder::Last),
                    None,
                ),
            ],
            vec!["included".into()],
            !flag,
            Some("id > 0".into()),
        )
    }

    fn trigger(
        trigger_id: &str,
        function_external: bool,
        constraint_table: Option<bool>,
    ) -> Trigger {
        Trigger::new(
            id(trigger_id),
            name(trigger_id),
            if function_external {
                TriggerTiming::Before
            } else {
                TriggerTiming::InsteadOf
            },
            vec![TriggerEvent::Insert, TriggerEvent::Truncate],
            if function_external {
                TriggerLevel::Statement
            } else {
                TriggerLevel::Row
            },
            reference("util.audit", function_external),
            vec!["arg".into()],
            Some(vec!["id".into()]),
            Some("true".into()),
            Some(name("old_rows")),
            Some(name("new_rows")),
            !function_external,
            constraint_table.map(|external| {
                ConstraintTriggerDetails::new(
                    Deferrability::Deferrable {
                        initially_deferred: external,
                    },
                    Some(reference("sales.other", external)),
                )
            }),
            Some("a comment".into()),
        )
    }

    /// A table with every reference site a table owns: two foreign keys, an
    /// ordinary and a constraint trigger, and a partition parent.
    fn busy_table(external: bool) -> Table {
        Table::new(
            id("tbl_busy"),
            name("busy"),
            Some("busy table".into()),
            external,
            vec![column()],
            vec![
                foreign_key("con_a", "sales.a", external),
                foreign_key("con_b", "sales.b", !external),
            ],
            vec![
                rich_index("idx_a", external),
                rich_index("idx_b", !external),
            ],
            vec![
                trigger("trg_plain", external, None),
                trigger("trg_constraint", !external, Some(external)),
            ],
            RowSecurity::new(external, !external),
            vec![
                RlsPolicy::new(
                    id("pol_a"),
                    name("pol_a"),
                    external,
                    PolicyCommand::Update,
                    vec!["reader".into()],
                    Some("id > 0".into()),
                    Some("id < 10".into()),
                    Some("a policy".into()),
                ),
                RlsPolicy::new(
                    id("pol_b"),
                    name("pol_b"),
                    !external,
                    PolicyCommand::Select,
                    Vec::new(),
                    None,
                    None,
                    None,
                ),
            ],
            Some(Partitioning::new(
                PartitionStrategy::Hash,
                vec!["id".into(), "tenant".into()],
            )),
            Some(PartitionMembership::new(
                reference("sales.parent", external),
                "FOR VALUES IN (1)",
                external,
            )),
        )
    }

    fn view(external: bool) -> View {
        View::new(
            id("vw_v"),
            name("v"),
            vec![ViewColumn::new(
                name("total"),
                DataType::new("bigint").unwrap(),
                None,
            )],
            Definition::new("SELECT 1").unwrap(),
            vec![
                reference("sales.a", external),
                reference("sales.b", !external),
            ],
            Some(if external {
                CheckOption::Cascaded
            } else {
                CheckOption::Local
            }),
            external,
            !external,
            Some("a view".into()),
        )
    }

    fn materialized_view(external: bool) -> MaterializedView {
        MaterializedView::new(
            id("mv_m"),
            name("m"),
            vec![ViewColumn::new(
                name("total"),
                DataType::new("bigint").unwrap(),
                None,
            )],
            Definition::new("SELECT 1").unwrap(),
            vec![
                reference("sales.a", external),
                reference("sales.b", !external),
            ],
            !external,
            vec![rich_index("idx_m", external)],
            Some("a matview".into()),
        )
    }

    fn sequence(external: bool) -> Sequence {
        Sequence::new(
            id("seq_s"),
            name("s"),
            DataType::new("bigint").unwrap(),
            !external,
            5,
            2,
            1,
            1000,
            3,
            external,
            Some(reference("sales.t.c", external)),
            Some("a sequence".into()),
        )
    }

    fn extension(external: bool) -> Extension {
        Extension::new(
            id("ext_citext"),
            name("citext"),
            ExtensionVersion::new("1.6").unwrap(),
            external,
            reference("public", external),
            Some("an extension".into()),
        )
    }

    fn identity(_: ReferenceSite, _: &EntityId, _: &EntityId, reference: &Reference) -> bool {
        reference.external()
    }

    fn toggle(_: ReferenceSite, _: &EntityId, _: &EntityId, reference: &Reference) -> bool {
        !reference.external()
    }

    #[test]
    fn an_identity_resolver_rebuilds_no_entity() {
        for external in [false, true] {
            assert_eq!(
                rewrite_table_references(&busy_table(external), &mut identity),
                None
            );
            assert_eq!(
                rewrite_view_references(&view(external), &mut identity),
                None
            );
            assert_eq!(
                rewrite_materialized_view_references(&materialized_view(external), &mut identity),
                None
            );
            assert_eq!(
                rewrite_sequence_references(&sequence(external), &mut identity),
                None
            );
            assert_eq!(
                rewrite_extension_references(&extension(external), &mut identity),
                None
            );
        }
        let ownerless = Sequence::new(
            id("seq_free"),
            name("free"),
            DataType::new("bigint").unwrap(),
            false,
            1,
            1,
            1,
            10,
            1,
            false,
            None,
            None,
        );
        assert_eq!(rewrite_sequence_references(&ownerless, &mut toggle), None);
    }

    /// A rebuild is lossless: toggling every reference of an entity and then
    /// toggling them back reproduces the entity exactly, so the rebuild
    /// carried every other field over.
    #[test]
    fn a_rebuild_is_lossless_for_every_entity_kind() {
        for external in [false, true] {
            let table = busy_table(external);
            let flipped = rewrite_table_references(&table, &mut toggle).unwrap();
            assert_ne!(flipped, table);
            assert_eq!(
                rewrite_table_references(&flipped, &mut toggle).unwrap(),
                table
            );

            let v = view(external);
            let flipped = rewrite_view_references(&v, &mut toggle).unwrap();
            assert_ne!(flipped, v);
            assert_eq!(rewrite_view_references(&flipped, &mut toggle).unwrap(), v);

            let m = materialized_view(external);
            let flipped = rewrite_materialized_view_references(&m, &mut toggle).unwrap();
            assert_ne!(flipped, m);
            assert_eq!(
                rewrite_materialized_view_references(&flipped, &mut toggle).unwrap(),
                m
            );

            let s = sequence(external);
            let flipped = rewrite_sequence_references(&s, &mut toggle).unwrap();
            assert_ne!(flipped, s);
            assert_eq!(
                rewrite_sequence_references(&flipped, &mut toggle).unwrap(),
                s
            );

            let e = extension(external);
            let flipped = rewrite_extension_references(&e, &mut toggle).unwrap();
            assert_ne!(flipped, e);
            assert_eq!(
                rewrite_extension_references(&flipped, &mut toggle).unwrap(),
                e
            );
        }
    }

    #[test]
    fn only_the_entity_with_a_changed_reference_is_rebuilt_and_only_that_reference_changes() {
        let table = busy_table(true);
        let only_con_a =
            |site: ReferenceSite, _: &EntityId, owner: &EntityId, reference: &Reference| {
                if site == ReferenceSite::ForeignKeyTable && owner == &id("con_a") {
                    !reference.external()
                } else {
                    reference.external()
                }
            };

        let rebuilt = rewrite_table_references(&table, &mut { only_con_a }).unwrap();

        let ConstraintKind::ForeignKey {
            referenced_table: first,
            ..
        } = rebuilt.constraints()[0].kind()
        else {
            unreachable!()
        };
        assert!(!first.external());
        assert_eq!(&rebuilt.constraints()[1], &table.constraints()[1]);
        assert_eq!(rebuilt.triggers(), table.triggers());
        assert_eq!(rebuilt.partition_membership(), table.partition_membership());
        assert_eq!(rebuilt.columns(), table.columns());
        // The untouched siblings of the rebuilt table are not rebuilt.
        assert_eq!(
            rewrite_view_references(&view(true), &mut { only_con_a }),
            None
        );
    }

    #[test]
    fn the_resolver_receives_the_site_the_top_level_id_and_the_owning_id() {
        let table = busy_table(true);
        let mut seen: Vec<(ReferenceSite, String, String, String)> = Vec::new();
        let mut record =
            |site: ReferenceSite, top: &EntityId, owner: &EntityId, reference: &Reference| {
                seen.push((
                    site,
                    top.as_str().to_string(),
                    owner.as_str().to_string(),
                    reference.qualified_name().to_string(),
                ));
                reference.external()
            };

        assert_eq!(rewrite_table_references(&table, &mut record), None);

        let site = |expected: ReferenceSite| -> Vec<(String, String, String)> {
            seen.iter()
                .filter(|(site, ..)| *site == expected)
                .map(|(_, top, owner, name)| (top.clone(), owner.clone(), name.clone()))
                .collect()
        };
        let top = "tbl_busy".to_string();
        assert_eq!(
            site(ReferenceSite::ForeignKeyTable),
            vec![
                (top.clone(), "con_a".into(), "sales.a".into()),
                (top.clone(), "con_b".into(), "sales.b".into()),
            ]
        );
        assert_eq!(
            site(ReferenceSite::TriggerFunction),
            vec![
                (top.clone(), "trg_plain".into(), "util.audit".into()),
                (top.clone(), "trg_constraint".into(), "util.audit".into()),
            ]
        );
        assert_eq!(
            site(ReferenceSite::ConstraintTable),
            vec![(top.clone(), "trg_constraint".into(), "sales.other".into())]
        );
        assert_eq!(
            site(ReferenceSite::PartitionParent),
            vec![(top.clone(), top, "sales.parent".into())]
        );
        let mut view_seen = Vec::new();
        let mut record_view =
            |site: ReferenceSite, top: &EntityId, owner: &EntityId, reference: &Reference| {
                view_seen.push((site, top.as_str().to_string(), owner.as_str().to_string()));
                reference.external()
            };
        assert_eq!(rewrite_view_references(&view(true), &mut record_view), None);
        assert_eq!(
            view_seen,
            vec![
                (ReferenceSite::ViewDependency, "vw_v".into(), "vw_v".into()),
                (ReferenceSite::ViewDependency, "vw_v".into(), "vw_v".into()),
            ]
        );
    }
}
