//! Column dependencies recorded directly in constraint, index, trigger,
//! RLS policy, and sibling-column fields (specs/model-editing/spec.md:75
//! names triggers explicitly among a delete's model-internal dependents;
//! the sibling-column family is operator ruling D2, mirroring
//! PostgreSQL's own `DROP COLUMN ... CASCADE` for a default or generated
//! expression naming the column being deleted). The impact report is
//! also the cascade's source of removal identities.

use super::{DependencyKind, Dependent, EntityKind, EntityRef, push_unique, table_scoped_parent};
use crate::editing::rename::references_column;
use crate::model::{ColumnOrExpression, ConstraintKind, SchemaModel};

pub(super) fn collect(
    schemas: &[SchemaModel],
    target: &EntityRef,
    dependents: &mut Vec<Dependent>,
) {
    let Some(parent) = table_scoped_parent(schemas, target) else {
        return;
    };
    let column = target.name().as_str();
    if !parent.columns().iter().any(|c| c.name() == target.name()) {
        return;
    }
    let qualified = format!("{}.{}", target.schema().as_str(), parent.name().as_str());
    for schema in schemas {
        for table in schema.tables() {
            let local = schema.name() == target.schema() && table.id() == parent.id();
            let mut add = |name: &crate::model::ObjectName, kind, via| {
                push_unique(
                    dependents,
                    Dependent::new(
                        EntityRef::with_parent_table(
                            schema.name().clone(),
                            table.name().clone(),
                            name.clone(),
                            kind,
                        )
                        .expect(
                            "constraint, index, trigger, RLS policy, and column identities \
                             are table-scoped",
                        ),
                        via,
                    ),
                );
            };
            for constraint in table.constraints() {
                let incoming = matches!(constraint.kind(), ConstraintKind::ForeignKey { referenced_table, referenced_columns, .. }
                    if !referenced_table.external() && referenced_table.qualified_name() == qualified && referenced_columns.iter().any(|c| c == column));
                if incoming || (local && constraint_uses(constraint.kind(), column)) {
                    let via = if matches!(constraint.kind(), ConstraintKind::ForeignKey { .. }) {
                        DependencyKind::ForeignKey
                    } else {
                        DependencyKind::Constraint
                    };
                    add(constraint.name(), EntityKind::Constraint, via);
                }
            }
            if local {
                for index in table.indexes() {
                    if index.include().iter().any(|c| c == column)
                        || index
                            .columns()
                            .iter()
                            .any(|c| target_uses(c.target(), column))
                        || index
                            .predicate()
                            .is_some_and(|text| references_column(text, column))
                    {
                        add(index.name(), EntityKind::Index, DependencyKind::Index);
                    }
                }
                for trigger in table.triggers() {
                    if trigger
                        .columns()
                        .is_some_and(|cols| cols.iter().any(|c| c == column))
                        || trigger
                            .when_expression()
                            .is_some_and(|text| references_column(text, column))
                    {
                        add(trigger.name(), EntityKind::Trigger, DependencyKind::Trigger);
                    }
                }
                for policy in table.rls_policies() {
                    if policy
                        .using_expression()
                        .is_some_and(|text| references_column(text, column))
                        || policy
                            .with_check_expression()
                            .is_some_and(|text| references_column(text, column))
                    {
                        add(
                            policy.name(),
                            EntityKind::RlsPolicy,
                            DependencyKind::RlsPolicy,
                        );
                    }
                }
                // Operator ruling D2: a sibling column in the same
                // table whose default or generated expression names
                // the column being deleted — mirrors PostgreSQL's own
                // `DROP COLUMN ... CASCADE`.
                for sibling in table.columns() {
                    if sibling.name() == target.name() {
                        continue;
                    }
                    if sibling
                        .default_expression()
                        .is_some_and(|text| references_column(text, column))
                        || sibling
                            .generated_expression()
                            .is_some_and(|text| references_column(text, column))
                    {
                        add(
                            sibling.name(),
                            EntityKind::Column,
                            DependencyKind::ColumnExpression,
                        );
                    }
                }
            }
        }
    }
}

fn constraint_uses(kind: &ConstraintKind, column: &str) -> bool {
    match kind {
        ConstraintKind::PrimaryKey {
            columns, include, ..
        }
        | ConstraintKind::Unique {
            columns, include, ..
        } => columns.iter().chain(include).any(|c| c == column),
        ConstraintKind::ForeignKey { columns, .. } => columns.iter().any(|c| c == column),
        ConstraintKind::Exclusion {
            elements,
            include,
            predicate,
            ..
        } => {
            include.iter().any(|c| c == column)
                || elements.iter().any(|e| target_uses(e.target(), column))
                || predicate
                    .as_deref()
                    .is_some_and(|text| references_column(text, column))
        }
        ConstraintKind::Check(details) => references_column(details.expression(), column),
    }
}

fn target_uses(target: &ColumnOrExpression, column: &str) -> bool {
    match target {
        ColumnOrExpression::Column(name) => name == column,
        ColumnOrExpression::Expression(text) => references_column(text, column),
    }
}
