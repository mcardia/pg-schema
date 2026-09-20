//! Column defaults that textually name the target sequence, found by a
//! direct model walk rather than a graph query — mirrors
//! `impact::columns`'s own rationale (module docs, `impact.rs`): the
//! graph only ever records a `SequenceOwnedBy` edge when the sequence
//! carries `OWNED BY` (`record_sequence_edges`), so an *unowned*
//! sequence whose default-bearing column merely names it via
//! `nextval`/`currval`/`setval`/cast-to-`regclass` has no edge to query
//! and would otherwise go unreported (and, left unreported, un-detached
//! — a dangling default survives the sequence's own removal).
//!
//! Runs unconditionally for every sequence target, owned or not:
//! `push_unique` (`impact.rs`) dedupes a column already reported via the
//! `SequenceOwnedBy` graph edge, so the two paths never double-count.

use super::{DependencyKind, Dependent, EntityKind, EntityRef, push_unique};
use crate::editing::rename::references_sequence_default;
use crate::model::SchemaModel;

pub(super) fn collect(
    schemas: &[SchemaModel],
    target: &EntityRef,
    dependents: &mut Vec<Dependent>,
) {
    let sequence_schema = target.schema().as_str();
    let sequence_name = target.name().as_str();
    for schema in schemas {
        for table in schema.tables() {
            for column in table.columns() {
                let Some(default) = column.default_expression() else {
                    continue;
                };
                if !references_sequence_default(
                    default,
                    sequence_schema,
                    sequence_name,
                    schema.name().as_str(),
                ) {
                    continue;
                }
                push_unique(
                    dependents,
                    Dependent::new(
                        EntityRef::with_parent_table(
                            schema.name().clone(),
                            table.name().clone(),
                            column.name().clone(),
                            EntityKind::Column,
                        )
                        .expect("Column is table-scoped"),
                        DependencyKind::SequenceDefault,
                    ),
                );
            }
        }
    }
}
