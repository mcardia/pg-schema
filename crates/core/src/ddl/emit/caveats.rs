//! The script's own caveats, [`super::super::assemble`]'s last part
//! (`specs/ddl-generation/tasks.md` task 16): what a statement of
//! [`super::emit`] cannot express, what PostgreSQL 14–17 refuse or may
//! refuse in it, and what it destroys.

use std::collections::HashSet;

use super::alter::{self, Base};
use super::{
    Target, cloned_index, cloned_trigger, inherited_check, owning_parts, partition_parent, query,
    standard_body,
};
use crate::ddl::change::{Change, ChangeOp, ChangeSet, Warning, WarningKind};
use crate::editing::EntityKind;
use crate::model::{
    Argument, ArgumentMode, Column, ColumnGenerationRule, ColumnOrExpression, CompositeType,
    Constraint, ConstraintKind, DomainType, Extension, Function, Index, Language, MatchType,
    MaterializedView, Procedure, RlsPolicy, SchemaModel, Sequence, Table, Trigger, TriggerEvent,
    TriggerLevel, TriggerTiming, View,
};

/// The caveats of the script [`super::emit`] writes for `changes` between
/// these models ([`super::super::assemble`]): for each change, in change
/// order, the caveats about its statements, then
/// [`WarningKind::ColumnOrderDiffers`] for each table it concerns, in the
/// target model's order.
///
/// A create names each warned state its entity holds. An alter names each
/// warned state its target entity holds and its base entity does not, the
/// states it introduces, since an introspected base holds none that
/// PostgreSQL refuses, and a base already holding a PostgreSQL 15 form
/// shows a server that accepts it; then what its statements risk:
/// [`WarningKind::Rebuild`] and the alter-only kinds. A drop names nothing
/// but a deferred view's [`WarningKind::DeferredViewCollation`]: what a drop
/// destroys is the drop itself (spec.md, Non-goals: destructive-change
/// confirmation belongs to FR-007). A change whose entity emits nothing
/// names nothing, except what that silence loses
/// ([`WarningKind::PartitionIndexRenamed`],
/// [`WarningKind::ClonedTriggerStateLost`]).
///
/// What a caveat cannot see: a dependency held only in expression or body
/// text is not one ([`super::super::order`](fn@super::super::order),
/// `docs/decisions.md`, `routine-text-dependencies-unordered`), and an
/// expression the user edited is compared as stored
/// (`docs/decisions.md`, `edited-expression-text-compared-as-stored`);
/// neither is warned, both remedies being the operator's.
pub(in crate::ddl) fn caveats(
    changes: &ChangeSet,
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> Vec<Warning> {
    let all = changes.changes();
    let target = Target::of(all, target_schemas, target_extensions);
    let base = Base::new(all, base_schemas, base_extensions, &target);
    let mut deferred = vec![false; all.len()];
    for closing in changes.deferred_closings() {
        deferred[closing.change()] = true;
    }
    let created = Created::of(all);
    let mut warnings = Vec::new();
    for (position, change) in all.iter().enumerate() {
        let kinds = match change.op() {
            ChangeOp::Create => create_caveats(change, &target, &created, deferred[position]),
            ChangeOp::Alter => alter::alter_caveats(change, &target, &base, deferred[position]),
            ChangeOp::Drop => alter::drop_caveats(change, &base, deferred[position]),
        };
        warnings.extend(
            kinds
                .into_iter()
                .map(|kind| Warning::new(kind, change.identity().clone())),
        );
    }
    warnings.extend(alter::column_order_caveats(all, &target, &base));
    warnings
}

/// What the change set creates, as its creates address it.
struct Created<'c> {
    /// `(schema, table, column)` of each column it creates.
    columns: HashSet<(&'c str, &'c str, &'c str)>,
    extensions: usize,
}

impl<'c> Created<'c> {
    fn of(changes: &'c [Change]) -> Self {
        let creates = changes.iter().filter(|c| c.op() == ChangeOp::Create);
        let columns = creates
            .clone()
            .filter(|c| c.identity().kind() == EntityKind::Column)
            .filter_map(|c| {
                let identity = c.identity();
                Some((
                    identity.schema().as_str(),
                    identity.parent_table()?.as_str(),
                    identity.name().as_str(),
                ))
            })
            .collect();
        let extensions = creates
            .filter(|c| c.identity().kind() == EntityKind::Extension)
            .count();
        Self {
            columns,
            extensions,
        }
    }
}

/// The caveats of a create ([`caveats`]).
fn create_caveats(
    change: &Change,
    target: &Target,
    created: &Created,
    deferred: bool,
) -> Vec<WarningKind> {
    let identity = change.identity();
    let named = identity.name();
    if identity.kind() == EntityKind::Extension {
        return if created.extensions > 1 {
            vec![WarningKind::ExtensionOrderUnmodeled]
        } else {
            Vec::new()
        };
    }
    let target_schemas = target.schemas;
    let Some(schema) = target_schemas
        .iter()
        .find(|schema| schema.name() == identity.schema())
    else {
        return Vec::new();
    };
    let table = |name| schema.tables().iter().find(|table| table.name() == name);
    let member_table = || identity.parent_table().and_then(table);
    let kinds = match identity.kind() {
        EntityKind::Sequence => schema
            .sequences()
            .iter()
            .find(|sequence| sequence.name() == named)
            .map(|sequence| sequence_states(target_schemas, schema, sequence)),
        EntityKind::Domain => schema
            .domain_types()
            .iter()
            .find(|domain| domain.name() == named)
            .map(|domain| with_searched(domain_states(domain), domain_names(domain))),
        EntityKind::Composite => schema
            .composite_types()
            .iter()
            .find(|composite| composite.name() == named)
            .map(|composite| with_searched(Vec::new(), composite_names(composite))),
        EntityKind::Table => table(named).map(table_states),
        EntityKind::Column => member_table().and_then(|table| {
            let column = table.columns().iter().find(|c| c.name() == named)?;
            if table.partition_membership().is_some() {
                return None;
            }
            let mut kinds = with_searched(column_states(table, column), column_names(column));
            let table_created = target
                .created_tables
                .contains(&(schema.name().as_str(), table.name().as_str()));
            if !table_created {
                kinds.extend(added_column_caveats(schema, table, column, created));
            }
            Some(kinds)
        }),
        EntityKind::Constraint => member_table().and_then(|table| {
            let constraint = table.constraints().iter().find(|c| c.name() == named)?;
            if inherited_check(target_schemas, table, constraint) {
                return None;
            }
            let mut kinds = with_searched(
                constraint_states(table, constraint),
                constraint_names(constraint),
            );
            if matches!(constraint.kind(), ConstraintKind::Check(_))
                && orphan(target_schemas, table)
            {
                kinds.push(WarningKind::PartitionParentOutsideModel);
            }
            Some(kinds)
        }),
        EntityKind::Index => identity.parent_table().and_then(|owner| {
            if let Some(table) = table(owner) {
                let index = table.indexes().iter().find(|i| i.name() == named)?;
                if cloned_index(target_schemas, table, index) {
                    let renamed = !is_clone_name(table.name().as_str(), index.name().as_str());
                    return Some(renamed_clone(renamed));
                }
                let mut kinds = with_searched(index_states(index), index_names(index));
                if orphan(target_schemas, table) {
                    kinds.push(WarningKind::PartitionParentOutsideModel);
                }
                return Some(kinds);
            }
            let view = schema
                .materialized_views()
                .iter()
                .find(|view| view.name() == owner)?;
            let index = view.indexes().iter().find(|i| i.name() == named)?;
            Some(with_searched(index_states(index), index_names(index)))
        }),
        EntityKind::Trigger => member_table().and_then(|table| {
            let trigger = table.triggers().iter().find(|t| t.name() == named)?;
            if cloned_trigger(target_schemas, table, trigger) {
                let lost = trigger.comment().is_some() || !trigger.enabled();
                return Some(lost_trigger_state(lost));
            }
            let mut kinds = trigger_states(trigger);
            if trigger.level() == TriggerLevel::Row && orphan(target_schemas, table) {
                kinds.push(WarningKind::PartitionParentOutsideModel);
            }
            Some(kinds)
        }),
        EntityKind::RlsPolicy => member_table().and_then(|table| {
            let policy = table.rls_policies().iter().find(|p| p.name() == named)?;
            Some(policy_states(policy))
        }),
        EntityKind::View => schema
            .views()
            .iter()
            .find(|view| view.name() == named)
            .map(|view| {
                let mut kinds = view_states(view);
                kinds.extend(deferred_view(deferred, view));
                kinds
            }),
        EntityKind::MaterializedView => schema
            .materialized_views()
            .iter()
            .find(|view| view.name() == named)
            .map(materialized_view_states),
        EntityKind::Function => schema
            .functions()
            .iter()
            .find(|function| function.name() == named && function.id() == identity.id())
            .map(|function| {
                let mut kinds = function_states(function);
                kinds.extend(without_library(function.language(), true));
                kinds
            }),
        EntityKind::Procedure => schema
            .procedures()
            .iter()
            .find(|procedure| procedure.name() == named && procedure.id() == identity.id())
            .map(|procedure| {
                let mut kinds = procedure_states(procedure);
                kinds.extend(without_library(procedure.language(), true));
                kinds
            }),
        _ => None,
    };
    kinds.unwrap_or_default()
}

/// What a column added to a table that exists risks: `NOT NULL` with
/// nothing to fill it, and a generated column before another one added
/// with it ([`caveats`]).
fn added_column_caveats(
    schema: &SchemaModel,
    table: &Table,
    column: &Column,
    created: &Created,
) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    if column.not_null() && matches!(column.generation_rule(), ColumnGenerationRule::None) {
        kinds.push(WarningKind::NotNullOnExistingRows);
    }
    let generated = matches!(
        column.generation_rule(),
        ColumnGenerationRule::GeneratedExpression(_)
    );
    let added_after = table
        .columns()
        .iter()
        .skip_while(|other| other.name() != column.name())
        .skip(1)
        .any(|later| {
            created.columns.contains(&(
                schema.name().as_str(),
                table.name().as_str(),
                later.name().as_str(),
            ))
        });
    if generated && added_after {
        kinds.push(WarningKind::GeneratedColumnBeforeAddedColumn);
    }
    kinds
}

/// Whether `table` is a partition whose parent the target model does not
/// hold, so that nothing it takes from its parent is recognized
/// ([`WarningKind::PartitionParentOutsideModel`]).
fn orphan(target_schemas: &[SchemaModel], table: &Table) -> bool {
    table.partition_membership().is_some() && partition_parent(target_schemas, table).is_none()
}

pub(super) fn renamed_clone(renamed: bool) -> Vec<WarningKind> {
    if renamed {
        vec![WarningKind::PartitionIndexRenamed]
    } else {
        Vec::new()
    }
}

pub(super) fn lost_trigger_state(lost: bool) -> Vec<WarningKind> {
    if lost {
        vec![WarningKind::ClonedTriggerStateLost]
    } else {
        Vec::new()
    }
}

/// [`WarningKind::DeferredViewCollation`] for a deferred view with
/// columns.
pub(super) fn deferred_view(deferred: bool, view: &View) -> Option<WarningKind> {
    (deferred && !view.columns().is_empty()).then_some(WarningKind::DeferredViewCollation)
}

/// [`WarningKind::RoutineWithoutLibrary`] for a `c` routine whose
/// statement is written.
pub(super) fn without_library(language: &Language, stated: bool) -> Option<WarningKind> {
    (stated && language.as_str() == "c").then_some(WarningKind::RoutineWithoutLibrary)
}

/// `kinds`, then [`WarningKind::ResolvedThroughSearchPath`] where `names`
/// holds a name.
fn with_searched(mut kinds: Vec<WarningKind>, names: Vec<&str>) -> Vec<WarningKind> {
    if !names.is_empty() {
        kinds.push(WarningKind::ResolvedThroughSearchPath);
    }
    kinds
}

/// [`WarningKind::ResolvedThroughSearchPath`] for an alter whose target
/// names a collation, operator class, or operator its base does not name
/// alike.
pub(super) fn searched(base: Vec<&str>, target: Vec<&str>) -> Option<WarningKind> {
    (!target.is_empty() && base != target).then_some(WarningKind::ResolvedThroughSearchPath)
}

/// The kinds of `target` that `base` does not hold: the states an alter
/// introduces ([`caveats`]). [`searched`] keeps the same rule for
/// [`WarningKind::ResolvedThroughSearchPath`]: a restatement whose base
/// already named the same collations, operator classes, and operators,
/// and so already resolved them through `search_path`, does not raise it.
pub(super) fn introduced(base: Vec<WarningKind>, target: Vec<WarningKind>) -> Vec<WarningKind> {
    target
        .into_iter()
        .filter(|kind| !base.contains(kind))
        .collect()
}

/// Whether the last line of `text`, the text after its last line feed or
/// carriage return, holds `--`, which would make the rest of the statement
/// written on that line a comment. The text is not parsed, so `--` inside
/// a quoted literal is counted too.
fn ends_in_line_comment(text: &str) -> bool {
    text.rsplit(['\n', '\r'])
        .next()
        .is_some_and(|line| line.contains("--"))
}

fn commented(texts: impl IntoIterator<Item = impl AsRef<str>>) -> Option<WarningKind> {
    texts
        .into_iter()
        .any(|text| ends_in_line_comment(text.as_ref()))
        .then_some(WarningKind::TextEndsInLineComment)
}

/// The warned states of a sequence: an unlogged one, and an owner in
/// another schema.
pub(super) fn sequence_states(
    target_schemas: &[SchemaModel],
    schema: &SchemaModel,
    sequence: &Sequence,
) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    if sequence.unlogged() {
        kinds.push(WarningKind::RequiresPostgres15);
    }
    if owned_across(target_schemas, schema, sequence) {
        kinds.push(WarningKind::OwnedByAcrossSchemas);
    }
    kinds
}

/// Whether a sequence's owning column sits in a table of another schema.
pub(super) fn owned_across(
    target_schemas: &[SchemaModel],
    schema: &SchemaModel,
    sequence: &Sequence,
) -> bool {
    sequence.owned_by().is_some_and(|owner| {
        let parts = owning_parts(target_schemas, owner);
        parts.len() > 1 && parts[0] != schema.name().as_str()
    })
}

pub(super) fn domain_states(domain: &DomainType) -> Vec<WarningKind> {
    let checks = domain.check_constraints().iter().map(|c| c.expression());
    commented(domain.default_expression().into_iter().chain(checks))
        .into_iter()
        .collect()
}

pub(super) fn domain_names(domain: &DomainType) -> Vec<&str> {
    domain.collation().into_iter().collect()
}

pub(super) fn composite_names(composite: &CompositeType) -> Vec<&str> {
    composite
        .attributes()
        .iter()
        .filter_map(|attribute| attribute.collation())
        .collect()
}

/// The warned states of a table: a partition key PostgreSQL rejects, and
/// a key entry or bound ending in a line comment.
fn table_states(table: &Table) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    if invalid_partition_key(table) {
        kinds.push(WarningKind::PartitionKeyInvalid);
    }
    let key = table.partition_key().unwrap_or_default();
    let bound = table.partition_bound();
    kinds.extend(commented(key.iter().map(String::as_str).chain(bound)));
    kinds
}

/// Whether a partitioned table's key is empty, holds a blank entry, or
/// holds an entry that is a lone identifier naming no column of it. An
/// expression entry is not read, the core holding no SQL parser.
fn invalid_partition_key(table: &Table) -> bool {
    let Some(key) = table.partition_key() else {
        return false;
    };
    key.is_empty()
        || key.iter().any(|entry| {
            let entry = entry.trim();
            entry.is_empty()
                || key_column(entry).is_some_and(|column| {
                    !table.columns().iter().any(|c| c.name().as_str() == column)
                })
        })
}

/// The column a key entry names when it is a lone identifier: unquoted,
/// folded to lower case as PostgreSQL folds it, or double-quoted with each
/// `""` read as `"`; `None` for any other entry.
pub(super) fn key_column(entry: &str) -> Option<String> {
    let mut chars = entry.chars();
    let first = chars.next()?;
    let simple = (first.is_alphabetic() || first == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    if simple {
        return Some(entry.to_ascii_lowercase());
    }
    let inner = entry.strip_prefix('"')?.strip_suffix('"')?;
    let lone_quote = inner.replace("\"\"", "").contains('"');
    (!inner.is_empty() && !lone_quote).then(|| inner.replace("\"\"", "\""))
}

/// The warned states of a column: a default or generation expression
/// ending in a line comment, and an identity sequence the column cannot
/// state.
pub(super) fn column_states(table: &Table, column: &Column) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    let expression = match column.generation_rule() {
        ColumnGenerationRule::DefaultExpression(expression)
        | ColumnGenerationRule::GeneratedExpression(expression) => Some(expression.as_str()),
        _ => None,
    };
    kinds.extend(commented(expression));
    if let ColumnGenerationRule::Identity(_, sequence) = column.generation_rule() {
        if sequence.data_type() != column.data_type() {
            kinds.push(WarningKind::IdentityOptionsUnstated);
        }
        if sequence.unlogged() != table.unlogged() {
            kinds.push(WarningKind::IdentityPersistenceUnstated);
        }
    }
    kinds
}

pub(super) fn column_names(column: &Column) -> Vec<&str> {
    column.collation().into_iter().collect()
}

/// The warned states of a constraint of `table`.
pub(super) fn constraint_states(table: &Table, constraint: &Constraint) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    match constraint.kind() {
        ConstraintKind::Unique {
            nulls_not_distinct: true,
            ..
        } => kinds.push(WarningKind::RequiresPostgres15),
        ConstraintKind::ForeignKey {
            on_delete,
            match_type,
            not_valid,
            ..
        } => {
            if on_delete.set_columns().is_some() {
                kinds.push(WarningKind::RequiresPostgres15);
            }
            if *match_type == MatchType::Partial {
                kinds.push(WarningKind::MatchPartial);
            }
            if *not_valid && table.partitioning().is_some() {
                kinds.push(WarningKind::NotValidForeignKeyOnPartitionedTable);
            }
        }
        ConstraintKind::Check(details) => kinds.extend(commented([details.expression()])),
        ConstraintKind::Exclusion {
            elements,
            predicate,
            ..
        } => {
            let expressions = elements.iter().filter_map(|e| expression_of(e.target()));
            kinds.extend(commented(expressions.chain(predicate.as_deref())));
        }
        _ => {}
    }
    kinds
}

fn expression_of(target: &ColumnOrExpression) -> Option<&str> {
    match target {
        ColumnOrExpression::Expression(expression) => Some(expression),
        ColumnOrExpression::Column(_) => None,
    }
}

pub(super) fn constraint_names(constraint: &Constraint) -> Vec<&str> {
    match constraint.kind() {
        ConstraintKind::Exclusion { elements, .. } => elements
            .iter()
            .flat_map(|element| {
                [element.collation(), element.operator_class()]
                    .into_iter()
                    .flatten()
                    .chain([element.operator()])
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn index_states(index: &Index) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    if index.nulls_not_distinct() {
        kinds.push(WarningKind::RequiresPostgres15);
    }
    let expressions = index
        .columns()
        .iter()
        .filter_map(|c| expression_of(c.target()));
    kinds.extend(commented(expressions.chain(index.predicate())));
    kinds
}

pub(super) fn index_names(index: &Index) -> Vec<&str> {
    index
        .columns()
        .iter()
        .flat_map(|column| [column.collation(), column.operator_class()])
        .flatten()
        .collect()
}

pub(super) fn view_states(view: &View) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    if view.security_invoker() {
        kinds.push(WarningKind::RequiresPostgres15);
    }
    kinds.extend(commented([query(view.definition().as_str())]));
    kinds
}

pub(super) fn materialized_view_states(view: &MaterializedView) -> Vec<WarningKind> {
    commented([query(view.definition().as_str())])
        .into_iter()
        .collect()
}

/// The warned states a function and a procedure share: a SQL-standard
/// body not spelled as introspection reads one, and an argument default
/// or a bare body ending in a line comment.
fn routine_states(language: &Language, source: &str, arguments: &[Argument]) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    let standard = standard_body(language, source);
    if language.as_str() == "sql" && !standard && spelled_as_standard(source) {
        kinds.push(WarningKind::SqlBodySpelling);
    }
    let defaults = arguments.iter().filter_map(Argument::default_expression);
    let bare = standard.then_some(source);
    kinds.extend(commented(defaults.chain(bare)));
    kinds
}

pub(super) fn function_states(function: &Function) -> Vec<WarningKind> {
    let mut kinds = routine_states(
        function.language(),
        function.source_code().as_str(),
        function.arguments(),
    );
    let cost = function.estimated_cost();
    if !(cost.is_finite() && cost > 0.0) {
        kinds.push(WarningKind::InvalidRoutineCost);
    }
    kinds
}

pub(super) fn procedure_states(procedure: &Procedure) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    if procedure
        .arguments()
        .iter()
        .any(|argument| argument.mode() == ArgumentMode::Table)
    {
        kinds.push(WarningKind::ProcedureTableArgumentDropped);
    }
    kinds.extend(routine_states(
        procedure.language(),
        procedure.source_code().as_str(),
        procedure.arguments(),
    ));
    kinds
}

/// Whether a body reads as a SQL-standard one in another spelling: its
/// first word `RETURN`, or its first two `BEGIN ATOMIC`, in any case.
fn spelled_as_standard(source: &str) -> bool {
    let mut words = source.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    let keyword = |word: &str, keyword: &str| {
        word.get(..keyword.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(keyword))
            && !word[keyword.len()..]
                .starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$')
    };
    keyword(first, "return")
        || (first.eq_ignore_ascii_case("begin")
            && words.next().is_some_and(|w| keyword(w, "atomic")))
}

pub(super) fn trigger_states(trigger: &Trigger) -> Vec<WarningKind> {
    let mut kinds = Vec::new();
    let updates = trigger.events().contains(&TriggerEvent::Update);
    if trigger
        .columns()
        .is_some_and(|columns| columns.is_empty() || !updates)
    {
        kinds.push(WarningKind::TriggerColumnsWithoutUpdate);
    }
    if trigger.timing() == TriggerTiming::InsteadOf {
        kinds.push(WarningKind::InsteadOfTriggerOnTable);
    }
    kinds.extend(commented(trigger.when_expression()));
    kinds
}

pub(super) fn policy_states(policy: &RlsPolicy) -> Vec<WarningKind> {
    commented(
        policy
            .using_expression()
            .into_iter()
            .chain(policy.with_check_expression()),
    )
    .into_iter()
    .collect()
}

/// PostgreSQL's `NAMEDATALEN`: an identifier holds at most one byte less.
const NAMEDATALEN: usize = 64;

/// The bytes `pg_mbcliplen` may cut from each of the two names
/// `makeObjectName` clips to a character boundary: a UTF-8 character
/// holds at most four.
const CLIP_SLACK: usize = 3;

/// Whether `name`, the name of a clone of its parent's index onto the
/// partition `relation`, has the shape PostgreSQL 14–17 give such a
/// clone: `makeObjectName` of the relation, a non-empty middle, and the
/// `ChooseRelationName` label `idx`, `idx1`, `idx2`, … — that is
/// `<relation>_<middle>_idx` or `<relation>_<middle>_idx<N>`, the relation
/// cut to a non-empty prefix only when `makeObjectName` truncated the name
/// to `NAMEDATALEN - 1` bytes, less what each clip to a character boundary
/// may cut.
///
/// The middle is not checked. PostgreSQL builds it from the parent
/// index's own attribute names (`ChooseIndexColumnNames`): an expression
/// column's name is the one `FigureIndexColname` drew from the expression
/// (`lower` for `lower(a)`), and an attribute keeps the column name it had
/// when the index was created, `RENAME COLUMN` on the parent not renaming
/// it. Neither is in the model, the core holding no SQL parser and an
/// introspected parent no history, so any middle is taken as generated,
/// and a clone the user renamed to a name of this shape is not warned.
pub(super) fn is_clone_name(relation: &str, name: &str) -> bool {
    let Some((rest, label)) = name.rsplit_once('_') else {
        return false;
    };
    let labelled = label
        .strip_prefix("idx")
        .is_some_and(|number| number.chars().all(|c| c.is_ascii_digit()));
    let truncated = name.len() + 2 * CLIP_SLACK >= NAMEDATALEN - 1;
    labelled
        && rest.match_indices('_').any(|(at, _)| {
            let (prefix, middle) = (&rest[..at], &rest[at + 1..]);
            !prefix.is_empty()
                && !middle.is_empty()
                && (prefix == relation || truncated && relation.starts_with(prefix))
        })
}
