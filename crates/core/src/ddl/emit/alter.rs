//! The [`ChangeOp::Alter`] and [`ChangeOp::Drop`] statements of
//! [`super::emit`] (`specs/ddl-generation/tasks.md` task 14), read from the
//! base model as well as the target one.

use std::collections::{HashMap, HashSet};

use super::caveats::{
    column_names, column_states, composite_names, constraint_names, constraint_states,
    deferred_view, domain_names, domain_states, function_states, index_names, index_states,
    introduced, key_column, lost_trigger_state, materialized_view_states, owned_across,
    policy_states, procedure_states, renamed_clone, searched, trigger_states, view_states,
    without_library,
};
use super::{
    Part, Target, add_column, add_constraint, cloned_index, cloned_trigger, constraint_definition,
    create_composite, create_domain, create_enum, create_function, create_index,
    create_materialized_view, create_policy, create_procedure, create_trigger, create_view,
    function_statement, generation, identifier_list, inherited_check, owning_column,
    partition_parent, placeholder_view, procedure_statement, qualified, quote_identifier,
    quote_literal, referenced_relation, signature, view_statement,
};
use crate::ddl::change::{
    Change, ChangeOp, EntityIdentity, Warning, WarningKind, comparable_kind, same_members,
};
use crate::editing::{EntityKind, input_argument_types};
use crate::model::{
    Argument, Column, ColumnGenerationRule, ColumnOrExpression, CompositeAttribute, CompositeType,
    Constraint, ConstraintKind, Deferrability, DomainCheckConstraint, DomainType, EnumType,
    ExclusionElement, Extension, Function, IdentityGeneration, Index, IndexColumn,
    MaterializedView, ObjectName, OperatorClass, Procedure, Reference, RlsPolicy, SchemaModel,
    Sequence, Table, Trigger, View, ViewColumn,
};

/// Every rename of the change set has run: the names a comparison maps a
/// base entity's references to ([`Renames`]).
const FINAL: usize = usize::MAX;

/// A key's schema and table, as its change addresses them, and its column
/// names in the target model ([`Base::key_site`]).
type KeyOn = (String, String, HashSet<String>);

/// What a change does to a key a foreign key may stand on
/// ([`Base::key_site`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    Drop,
    Rebuild,
    Create,
}

/// Where the foreign keys standing on one table's column set drop and are
/// added back ([`Base::standing_spans`]): positions in the change set.
#[derive(Debug, Clone, Copy)]
struct StandingSpan {
    first: usize,
    re_added: usize,
    /// A site that takes the key away, the one its foreign keys are read
    /// from.
    member: usize,
}

/// The base model and what the change set does to it, as the alter and
/// drop statements read them ([`super::emit`], Alters and Drops).
pub(super) struct Base<'m> {
    /// The change set, in the order it is emitted.
    changes: &'m [Change],
    schemas: &'m [SchemaModel],
    extensions: &'m [Extension],
    renames: Renames,
    /// Each type of the base model by its `format_type()` spelling: its
    /// schema and name.
    types: HashMap<String, (&'m str, &'m str)>,
    /// The type spellings, in the base model, of the types the change set
    /// drops.
    dropped_types: HashSet<String>,
    /// `(schema, table, column)` of each column the change set drops, as
    /// the drop addresses it.
    dropped_columns: HashSet<(String, String, String)>,
    /// `(schema, name)` of each table the change set drops.
    dropped_tables: HashSet<(String, String)>,
    /// `(schema, name)` of each view and materialized view the change set
    /// drops.
    dropped_views: HashSet<(String, String)>,
    /// `(schema, name)` of each materialized view the change set rebuilds,
    /// as its alter addresses it.
    rebuilt_views: HashSet<(String, String)>,
    /// `(schema, table, base name)` of each constraint the change set drops
    /// or rebuilds as a foreign key, as its change addresses it: what a key
    /// rebuilt or dropped under it no longer finds standing
    /// ([`Base::standing_foreign_keys`]).
    released_constraints: HashSet<(String, String, String)>,
    /// Where the foreign keys standing on a key taken away drop and are
    /// added back ([`Base::standing_spans`]).
    standing: Vec<StandingSpan>,
}

impl<'m> Base<'m> {
    pub(super) fn new(
        changes: &'m [Change],
        schemas: &'m [SchemaModel],
        extensions: &'m [Extension],
        target: &Target<'m>,
    ) -> Self {
        let mut base = Self {
            changes,
            schemas,
            extensions,
            renames: Renames::of(changes),
            types: HashMap::new(),
            dropped_types: HashSet::new(),
            dropped_columns: HashSet::new(),
            dropped_tables: HashSet::new(),
            dropped_views: HashSet::new(),
            rebuilt_views: HashSet::new(),
            released_constraints: HashSet::new(),
            standing: Vec::new(),
        };
        for schema in schemas {
            let schema_name = schema.name().as_str();
            let names = schema
                .enum_types()
                .iter()
                .map(EnumType::name)
                .chain(schema.domain_types().iter().map(DomainType::name))
                .chain(schema.composite_types().iter().map(CompositeType::name))
                .chain(schema.tables().iter().map(Table::name))
                .chain(schema.views().iter().map(View::name))
                .chain(
                    schema
                        .materialized_views()
                        .iter()
                        .map(MaterializedView::name),
                );
            for type_name in names {
                base.types.insert(
                    spelled(schema_name, type_name.as_str()),
                    (schema_name, type_name.as_str()),
                );
            }
        }
        for change in changes {
            let identity = change.identity();
            let key = || {
                (
                    identity.schema().as_str().to_owned(),
                    identity.name().as_str().to_owned(),
                )
            };
            match (change.op(), identity.kind()) {
                (ChangeOp::Drop, EntityKind::Column) => {
                    if let Some(table) = identity.parent_table() {
                        base.dropped_columns.insert((
                            identity.schema().as_str().to_owned(),
                            table.as_str().to_owned(),
                            identity.name().as_str().to_owned(),
                        ));
                    }
                }
                (ChangeOp::Drop, kind) => {
                    if kind == EntityKind::Table {
                        base.dropped_tables.insert(key());
                    }
                    if matches!(kind, EntityKind::View | EntityKind::MaterializedView) {
                        base.dropped_views.insert(key());
                    }
                    if let Some(schema) = base.schema(identity.schema().as_str()) {
                        let is_type = matches!(
                            kind,
                            EntityKind::Enum
                                | EntityKind::Domain
                                | EntityKind::Composite
                                | EntityKind::Table
                                | EntityKind::View
                                | EntityKind::MaterializedView
                        );
                        if is_type {
                            let dropped = spelled(schema.name().as_str(), identity.name().as_str());
                            base.dropped_types.insert(dropped);
                        }
                    }
                }
                (ChangeOp::Alter, EntityKind::MaterializedView) => {
                    let pair = target
                        .schemas
                        .iter()
                        .find(|schema| schema.name() == identity.schema())
                        .and_then(|schema| {
                            let view = schema
                                .materialized_views()
                                .iter()
                                .find(|view| view.name() == identity.name())?;
                            let was = base.schema_member(change, |s| s.materialized_views())?;
                            Some((was, view))
                        });
                    if pair.is_some_and(|(was, view)| base.rebuilds_materialized_view(was, view)) {
                        base.rebuilt_views.insert(key());
                    }
                }
                _ => {}
            }
        }
        let released: Vec<(String, String, String)> = changes
            .iter()
            .filter(|change| {
                change.identity().kind() == EntityKind::Constraint
                    && (change.op() == ChangeOp::Drop
                        || rebuilds_foreign_key(change, target, &base))
            })
            .filter_map(|change| {
                let identity = change.identity();
                Some((
                    identity.schema().as_str().to_owned(),
                    identity.parent_table()?.as_str().to_owned(),
                    base_name(change).as_str().to_owned(),
                ))
            })
            .collect();
        base.released_constraints.extend(released);
        base.standing = base.standing_spans(target);
        base
    }

    /// Whether `identity` is an index of a materialized view the change set
    /// rebuilds, which the rebuild creates ([`super::emit`], Alters).
    pub(super) fn rebuilds_owner_of(&self, identity: &EntityIdentity) -> bool {
        identity.kind() == EntityKind::Index
            && identity.parent_table().is_some_and(|owner| {
                self.rebuilt_views.contains(&(
                    identity.schema().as_str().to_owned(),
                    owner.as_str().to_owned(),
                ))
            })
    }

    /// The base schema a change addresses by `addressed`, its target name
    /// when it is renamed.
    fn schema(&self, addressed: &str) -> Option<&'m SchemaModel> {
        self.schemas
            .iter()
            .find(|schema| self.renames.schema(schema.name().as_str(), FINAL) == addressed)
    }

    /// The base entity of a schema-scoped change: in the base schema it
    /// addresses, the member named as its base entity is.
    fn schema_member<T: Named>(
        &self,
        change: &Change,
        members: impl Fn(&'m SchemaModel) -> &'m [T],
    ) -> Option<&'m T> {
        let schema = self.schema(change.identity().schema().as_str())?;
        let named = base_name(change);
        members(schema).iter().find(|member| member.name() == named)
    }

    /// The base table or materialized view a member change addresses, and
    /// its schema.
    fn owner<T: Named>(
        &self,
        identity: &EntityIdentity,
        relations: impl Fn(&'m SchemaModel) -> &'m [T],
    ) -> Option<(&'m SchemaModel, &'m T)> {
        let schema = self.schema(identity.schema().as_str())?;
        let addressed = identity.parent_table()?.as_str();
        let owner = relations(schema).iter().find(|relation| {
            self.renames
                .relation(schema.name().as_str(), relation.name().as_str(), FINAL)
                == addressed
        })?;
        Some((schema, owner))
    }

    /// Whether a materialized view alter has no in-place form: its query,
    /// its columns' names or types, or what it reads changed ([`super::emit`],
    /// Alters).
    fn rebuilds_materialized_view(
        &self,
        base: &MaterializedView,
        target: &MaterializedView,
    ) -> bool {
        base.definition() != target.definition()
            || !self.same_view_columns(base.columns(), target.columns())
            || !self.same_references(base.dependencies(), target.dependencies())
    }

    /// Whether a domain alter has no in-place form: its base type, renamed,
    /// or its collation changes, or it loses a check with no name
    /// ([`super::emit`], Rebuilds).
    fn rebuilds_domain(&self, was: &DomainType, domain: &DomainType) -> bool {
        let retyped = self.data_type(was.base_type().as_str(), FINAL)
            != domain.base_type().as_str()
            || was.collation() != domain.collation();
        retyped
            || domain_check_changes(was, domain)
                .removed
                .iter()
                .any(|check| check.name().is_none())
    }

    /// Whether a kept composite attribute's type, renamed, or collation
    /// changes ([`super::emit`], Alters).
    fn retypes_attribute(&self, was: &CompositeAttribute, attribute: &CompositeAttribute) -> bool {
        self.data_type(was.data_type().as_str(), FINAL) != attribute.data_type().as_str()
            || was.collation() != attribute.collation()
    }

    /// Whether a composite alter is a rebuild or retypes a kept attribute,
    /// either of which PostgreSQL refuses while a column uses the composite
    /// (`cannot alter type … because column … uses it`).
    fn reshapes_composite(&self, was: &CompositeType, composite: &CompositeType) -> bool {
        !attributes_in_order(was, composite)
            || was.attributes().iter().any(|old| {
                composite
                    .attributes()
                    .iter()
                    .find(|a| a.name() == old.name())
                    .is_some_and(|attribute| self.retypes_attribute(old, attribute))
            })
    }

    fn same_view_columns(&self, base: &[ViewColumn], target: &[ViewColumn]) -> bool {
        base.len() == target.len()
            && base
                .iter()
                .zip(target)
                .all(|(was, column)| self.same_view_column(was, column))
    }

    fn same_view_column(&self, base: &ViewColumn, target: &ViewColumn) -> bool {
        base.name() == target.name()
            && self.data_type(base.data_type().as_str(), FINAL) == target.data_type().as_str()
    }

    /// Order-free, by qualified name with renames applied.
    fn same_references(&self, base: &[Reference], target: &[Reference]) -> bool {
        let base: Vec<String> = base.iter().map(|r| self.reference(r, FINAL)).collect();
        let target: Vec<&str> = target.iter().map(Reference::qualified_name).collect();
        same_members(
            &base.iter().map(String::as_str).collect::<Vec<_>>(),
            &target,
        )
    }

    /// A base data type spelled as it reads once the renames before `at`
    /// have run: the type the base model holds under it, renamed, with its
    /// array suffix; any other spelling as it is.
    fn data_type(&self, data_type: &str, at: usize) -> String {
        let element = element_type(data_type);
        match self.types.get(element) {
            Some(&(schema, type_name)) => format!(
                "{}{}",
                self.qualified_at(schema, type_name, at),
                &data_type[element.len()..]
            ),
            None => data_type.to_owned(),
        }
    }

    /// `schema.name` of a base object, quoted, as it reads once the renames
    /// before `at` have run.
    fn qualified_at(&self, schema: &str, object: &str, at: usize) -> String {
        spelled(
            self.renames.schema(schema, at),
            self.renames.relation(schema, object, at),
        )
    }

    /// A base reference's qualified name with the renames before `at`
    /// applied: `schema.object` or `schema.table.column` of the base model;
    /// any other name as it is.
    fn reference(&self, reference: &Reference, at: usize) -> String {
        let qualified_name = reference.qualified_name();
        let Some((schema, rest)) = self.split_schema(qualified_name) else {
            return qualified_name.to_owned();
        };
        let schema_name = schema.name().as_str();
        let renamed_schema = self.renames.schema(schema_name, at);
        let column = schema.tables().iter().find_map(|table| {
            let column = rest
                .strip_prefix(table.name().as_str())?
                .strip_prefix('.')?;
            let held = table.columns().iter().any(|c| c.name().as_str() == column);
            held.then_some((table.name().as_str(), column))
        });
        if let Some((table, column)) = column {
            return format!(
                "{renamed_schema}.{}.{}",
                self.renames.relation(schema_name, table, at),
                self.renames.column(schema_name, table, column, at)
            );
        }
        let object = if schema.functions().iter().any(|f| f.name().as_str() == rest) {
            self.renames.function(schema_name, rest, at)
        } else {
            self.renames.relation(schema_name, rest, at)
        };
        format!("{renamed_schema}.{object}")
    }

    /// A base relation reference spelled `schema.relation`, quoted, as it
    /// reads once the renames before `at` have run; for a relation the
    /// base model does not hold, the name split at its first dot.
    fn relation_at(&self, reference: &Reference, at: usize) -> String {
        match self.split_schema(reference.qualified_name()) {
            Some((schema, object)) => self.qualified_at(schema.name().as_str(), object, at),
            None => referenced_relation(self.schemas, reference),
        }
    }

    /// The base schema whose name, then a dot, opens `qualified_name`, the
    /// longest such, and the rest of the name.
    fn split_schema<'q>(&self, qualified_name: &'q str) -> Option<(&'m SchemaModel, &'q str)> {
        self.schemas
            .iter()
            .filter_map(|schema| {
                let rest = qualified_name
                    .strip_prefix(schema.name().as_str())?
                    .strip_prefix('.')?;
                Some((schema, rest))
            })
            .max_by_key(|(schema, _)| schema.name().as_str().len())
    }

    /// A base column name of the table `table` of `schema`, renamed.
    fn column(&self, schema: &str, table: &str, column: &str) -> String {
        self.renames.column(schema, table, column, FINAL).to_owned()
    }

    /// A foreign key of the base table `table` of the base schema `schema`
    /// with every name it holds — its columns, its `ON DELETE SET` columns,
    /// and its referenced table and columns — as it reads once the renames
    /// before `at` have run; any other kind as it is.
    fn foreign_key_at(
        &self,
        schema: &str,
        table: &str,
        kind: &ConstraintKind,
        at: usize,
    ) -> ConstraintKind {
        let own = |columns: &[String]| -> Vec<String> {
            columns
                .iter()
                .map(|c| self.renames.column(schema, table, c, at).to_owned())
                .collect()
        };
        let mut mapped = kind.clone();
        if let ConstraintKind::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            on_delete,
            ..
        } = &mut mapped
        {
            *columns = own(columns);
            if let crate::model::DeleteAction::SetNull { columns: Some(set) }
            | crate::model::DeleteAction::SetDefault { columns: Some(set) } = on_delete
            {
                *set = own(set);
            }
            if let Some((referenced_schema, rest)) =
                self.split_schema(referenced_table.qualified_name())
            {
                let referenced_schema = referenced_schema.name().as_str();
                *referenced_columns = referenced_columns
                    .iter()
                    .map(|c| {
                        self.renames
                            .column(referenced_schema, rest, c, at)
                            .to_owned()
                    })
                    .collect();
            }
            let renamed = self.reference(referenced_table, at);
            *referenced_table =
                Reference::new(renamed, false).expect("a renamed qualified name is non-blank");
        }
        mapped
    }

    /// The `DROP CONSTRAINT` and the `ADD CONSTRAINT` of each foreign key
    /// standing on a base key of `key` columns of the base table that
    /// `member`, a change of a member of it, addresses: each base foreign
    /// key referencing that table by those columns, as a set, that the
    /// change set neither drops nor rebuilds, as it reads at position `at`
    /// ([`Base::as_it_stands`]).
    fn standing_foreign_keys(
        &self,
        target_schemas: &[SchemaModel],
        member: &EntityIdentity,
        key: &[&str],
        at: usize,
    ) -> (Vec<String>, Vec<String>) {
        let Some((key_schema, key_table)) = self.owner(member, |s: &SchemaModel| s.tables()) else {
            return (Vec::new(), Vec::new());
        };
        let key: HashSet<&str> = key.iter().copied().collect();
        let stands_on_key = |kind: &ConstraintKind| {
            let ConstraintKind::ForeignKey {
                referenced_table,
                referenced_columns,
                ..
            } = kind
            else {
                return false;
            };
            let referenced: HashSet<&str> = referenced_columns.iter().map(String::as_str).collect();
            referenced == key
                && self
                    .split_schema(referenced_table.qualified_name())
                    .is_some_and(|(schema, table)| {
                        schema.name() == key_schema.name() && table == key_table.name().as_str()
                    })
        };
        let (mut drops, mut adds) = (Vec::new(), Vec::new());
        for schema in self.schemas {
            let schema_name = schema.name().as_str();
            for table in schema.tables() {
                let table_name = table.name().as_str();
                for foreign_key in table.constraints() {
                    let released = (
                        self.renames.schema(schema_name, FINAL).to_owned(),
                        self.renames
                            .relation(schema_name, table_name, FINAL)
                            .to_owned(),
                        foreign_key.name().as_str().to_owned(),
                    );
                    if !stands_on_key(foreign_key.kind())
                        || self.released_constraints.contains(&released)
                    {
                        continue;
                    }
                    let spelled_table = self.qualified_at(schema_name, table_name, at);
                    let (name, kind) =
                        self.as_it_stands(target_schemas, schema_name, table, foreign_key, at);
                    let name = quote_identifier(&name);
                    drops.push(format!(
                        "ALTER TABLE {spelled_table} DROP CONSTRAINT {name}"
                    ));
                    adds.push(format!(
                        "ALTER TABLE {spelled_table} ADD CONSTRAINT {name} {}",
                        constraint_definition(target_schemas, &kind)
                    ));
                }
            }
        }
        (drops, adds)
    }

    /// The name and kind of a base foreign key of the base table `table`
    /// of the base schema `schema` that the change set neither drops nor
    /// rebuilds, as they read at position `at`: as the base model holds
    /// them, its names renamed ([`Base::foreign_key_at`]); once its own
    /// alter in place has run, under its target name, validity, and
    /// deferrability. A key rebuilt under it runs before that alter, a key
    /// dropped under it after ([`crate::ddl::order`](fn@crate::ddl::order),
    /// Edges).
    fn as_it_stands(
        &self,
        target_schemas: &[SchemaModel],
        schema: &str,
        table: &Table,
        foreign_key: &Constraint,
        at: usize,
    ) -> (String, ConstraintKind) {
        let table_name = table.name().as_str();
        let mut kind = self.foreign_key_at(schema, table_name, foreign_key.kind(), at);
        let addressed_schema = self.renames.schema(schema, FINAL);
        let addressed_table = self.renames.relation(schema, table_name, FINAL);
        let altered = self.changes.iter().take(at).find(|change| {
            let identity = change.identity();
            change.op() == ChangeOp::Alter
                && identity.kind() == EntityKind::Constraint
                && identity.schema().as_str() == addressed_schema
                && identity
                    .parent_table()
                    .is_some_and(|owner| owner.as_str() == addressed_table)
                && base_name(change) == foreign_key.name()
        });
        let Some(altered) = altered else {
            return (foreign_key.name().as_str().to_owned(), kind);
        };
        let identity = altered.identity();
        let target_kind = target_schemas
            .iter()
            .find(|s| s.name() == identity.schema())
            .and_then(|s| {
                let owner = identity.parent_table()?;
                s.tables().iter().find(|t| t.name() == owner)
            })
            .and_then(|t| t.constraints().iter().find(|c| c.name() == identity.name()))
            .map(Constraint::kind);
        if let (
            Some(ConstraintKind::ForeignKey {
                deferrability: new_deferrability,
                not_valid: new_not_valid,
                ..
            }),
            ConstraintKind::ForeignKey {
                deferrability,
                not_valid,
                ..
            },
        ) = (target_kind, &mut kind)
        {
            *deferrability = *new_deferrability;
            *not_valid = *new_not_valid;
        }
        (identity.name().as_str().to_owned(), kind)
    }

    /// The base columns of the key a drop drops or a rebuild rebuilds, when
    /// a foreign key may stand on it: a primary key or unique constraint
    /// ([`key_columns`]), or a unique index ([`index_key_columns`]) that is
    /// not a partition's clone, whose statements are its parent's
    /// ([`super::emit`], Partitions).
    fn base_key_columns(&self, change: &Change) -> Option<Vec<&'m str>> {
        let identity = change.identity();
        let (_, table) = OwnerLookup::<Table>::owner_of(self, identity)?;
        let named = base_name(change);
        match identity.kind() {
            EntityKind::Constraint => table
                .constraints()
                .iter()
                .find(|c| c.name() == named)
                .and_then(key_columns),
            EntityKind::Index => table
                .indexes()
                .iter()
                .find(|i| i.name() == named)
                .filter(|index| !cloned_index(self.schemas, table, index))
                .and_then(index_key_columns),
            _ => None,
        }
    }

    /// What `change` does to a key a foreign key may stand on: takes it
    /// away, as a drop or a rebuild ([`rebuilds_constraint_or_index`])
    /// does, or creates one; and the key's table, as the change addresses
    /// it, and its column names in the target model.
    fn key_site(&self, target: &Target, change: &Change) -> Option<(Site, KeyOn)> {
        let identity = change.identity();
        let owner = identity.parent_table()?;
        let based = |site: Site| -> Option<(Site, HashSet<String>)> {
            let (schema, table) = OwnerLookup::<Table>::owner_of(self, identity)?;
            let columns = self
                .base_key_columns(change)?
                .into_iter()
                .map(|c| self.column(schema.name().as_str(), table.name().as_str(), c))
                .collect();
            Some((site, columns))
        };
        let (site, columns) = match change.op() {
            ChangeOp::Drop => based(Site::Drop)?,
            ChangeOp::Alter if rebuilds_constraint_or_index(change, target, self) => {
                based(Site::Rebuild)?
            }
            ChangeOp::Alter => return None,
            ChangeOp::Create => {
                let table = target
                    .schemas
                    .iter()
                    .find(|s| s.name() == identity.schema())?
                    .tables()
                    .iter()
                    .find(|t| t.name() == owner)?;
                let columns = match identity.kind() {
                    EntityKind::Constraint => table
                        .constraints()
                        .iter()
                        .find(|c| c.name() == identity.name())
                        .and_then(key_columns),
                    EntityKind::Index => table
                        .indexes()
                        .iter()
                        .find(|i| i.name() == identity.name())
                        .and_then(index_key_columns),
                    _ => None,
                }?;
                (
                    Site::Create,
                    columns.into_iter().map(str::to_owned).collect(),
                )
            }
        };
        Some((
            site,
            (
                identity.schema().as_str().to_owned(),
                owner.as_str().to_owned(),
                columns,
            ),
        ))
    }

    /// For each table and column set the change set takes a key away
    /// from, by a drop or a rebuild ([`Base::key_site`]), where the
    /// foreign keys standing there drop, once, and are added back, once
    /// ([`replaced_keys`]): they drop before the first site that takes a
    /// key away; they are added back after the last such site where it is
    /// a rebuild, which leaves a key standing, or no create follows it, and
    /// otherwise after the first create that follows it.
    fn standing_spans(&self, target: &Target) -> Vec<StandingSpan> {
        let mut groups: Vec<(KeyOn, Vec<(usize, Site)>)> = Vec::new();
        for (position, change) in self.changes.iter().enumerate() {
            let Some((site, key)) = self.key_site(target, change) else {
                continue;
            };
            match groups.iter_mut().find(|(grouped, _)| *grouped == key) {
                Some((_, sites)) => sites.push((position, site)),
                None => groups.push((key, vec![(position, site)])),
            }
        }
        groups
            .into_iter()
            .filter_map(|(_, sites)| {
                let removals: Vec<(usize, Site)> = sites
                    .iter()
                    .copied()
                    .filter(|&(_, site)| site != Site::Create)
                    .collect();
                let &(first, _) = removals.first()?;
                let &(last, last_site) = removals.last()?;
                let created_after = sites
                    .iter()
                    .find(|&&(position, site)| site == Site::Create && position > last)
                    .map(|&(position, _)| position);
                let re_added = match created_after {
                    Some(position) if last_site != Site::Rebuild => position,
                    _ => last,
                };
                Some(StandingSpan {
                    first,
                    re_added,
                    member: first,
                })
            })
            .collect()
    }

    /// Whether a column of a base table that the change set does not drop
    /// is typed by the base type `type_name` of the base schema `schema`, or
    /// by an array of it ([`WarningKind::TypeInUse`]). A dropped table's
    /// columns are dropped changes of their own ([`super::emit`], Drops).
    fn kept_reader(&self, schema: &SchemaModel, type_name: &ObjectName) -> bool {
        let typed = spelled(schema.name().as_str(), type_name.as_str());
        self.schemas.iter().any(|reader_schema| {
            let schema_name = reader_schema.name().as_str();
            let addressed = self.renames.schema(schema_name, FINAL).to_owned();
            reader_schema.tables().iter().any(|table| {
                let renamed = self
                    .renames
                    .relation(schema_name, table.name().as_str(), FINAL);
                table.columns().iter().any(|column| {
                    let gone = (
                        addressed.clone(),
                        renamed.to_owned(),
                        column.name().as_str().to_owned(),
                    );
                    element_type(column.data_type().as_str()) == typed
                        && !self.dropped_columns.contains(&gone)
                })
            })
        })
    }

    /// Whether a base view or materialized view the change set does not
    /// drop reads the table its target model names `schema.table`
    /// ([`WarningKind::ColumnRetypedUnderView`]).
    fn standing_reader(&self, schema: &str, table: &str) -> bool {
        let read = format!("{schema}.{table}");
        self.schemas.iter().any(|view_schema| {
            let schema_name = view_schema.name().as_str();
            let addressed = self.renames.schema(schema_name, FINAL);
            let reads = |name: &ObjectName, dependencies: &[Reference]| {
                let key = (addressed.to_owned(), name.as_str().to_owned());
                !self.dropped_views.contains(&key)
                    && dependencies
                        .iter()
                        .any(|dependency| self.reference(dependency, FINAL) == read)
            };
            view_schema
                .views()
                .iter()
                .any(|view| reads(view.name(), view.dependencies()))
                || view_schema
                    .materialized_views()
                    .iter()
                    .any(|view| reads(view.name(), view.dependencies()))
        })
    }

    /// The base table the target model names `table` in the schema it
    /// names `schema`, and the base schema holding it.
    fn table_named(&self, schema: &str, table: &str) -> Option<(&'m SchemaModel, &'m Table)> {
        let base_schema = self.schema(schema)?;
        let base_table = base_schema.tables().iter().find(|candidate| {
            self.renames.relation(
                base_schema.name().as_str(),
                candidate.name().as_str(),
                FINAL,
            ) == table
        })?;
        Some((base_schema, base_table))
    }
}

/// A type spelling without its array suffixes.
fn element_type(data_type: &str) -> &str {
    let mut element = data_type;
    while let Some(stripped) = element.strip_suffix("[]") {
        element = stripped;
    }
    element
}

/// An entity matched by name.
trait Named {
    fn name(&self) -> &ObjectName;
}

macro_rules! named {
    ($($entity:ty),*) => {
        $(impl Named for $entity {
            fn name(&self) -> &ObjectName {
                <$entity>::name(self)
            }
        })*
    };
}

named!(
    Sequence,
    EnumType,
    DomainType,
    CompositeType,
    Table,
    View,
    MaterializedView,
    Column,
    Constraint,
    Index,
    Trigger,
    RlsPolicy,
    Function,
    Procedure
);

fn names<T: Named>(entities: &[T]) -> Vec<&ObjectName> {
    entities.iter().map(Named::name).collect()
}

/// The name of a change's base entity: its `reconciled_from` for a
/// rename, else its own.
fn base_name(change: &Change) -> &ObjectName {
    change
        .reconciled_from()
        .map_or(change.identity().name(), EntityIdentity::name)
}

/// `schema.object`, each identifier quoted as needed.
fn spelled(schema: &str, object: &str) -> String {
    format!("{}.{}", quote_identifier(schema), quote_identifier(object))
}

/// The renames a change set reconciles, keyed as its changes address
/// them, each with the position of the change that renders it
/// ([`super::emit`], Renames).
#[derive(Default)]
struct Renames {
    /// Base name to target name.
    schemas: HashMap<String, (String, usize)>,
    /// `(target schema, base name)` to target name: tables, views,
    /// materialized views, sequences, enums, domains, and composites.
    relations: HashMap<(String, String), (String, usize)>,
    /// `(target schema, target table, base name)` to target name.
    columns: HashMap<(String, String, String), (String, usize)>,
    /// `(target schema, base name)` to target name.
    functions: HashMap<(String, String), (String, usize)>,
}

impl Renames {
    fn of(changes: &[Change]) -> Self {
        let mut renames = Self::default();
        for (position, change) in changes.iter().enumerate() {
            let Some(base) = change.reconciled_from() else {
                continue;
            };
            let identity = change.identity();
            let renamed = (identity.name().as_str().to_owned(), position);
            let schema = identity.schema().as_str().to_owned();
            let was = base.name().as_str().to_owned();
            match identity.kind() {
                EntityKind::Schema => {
                    renames.schemas.insert(was, renamed);
                }
                EntityKind::Table
                | EntityKind::View
                | EntityKind::MaterializedView
                | EntityKind::Sequence
                | EntityKind::Enum
                | EntityKind::Domain
                | EntityKind::Composite => {
                    renames.relations.insert((schema, was), renamed);
                }
                EntityKind::Column => {
                    if let Some(table) = identity.parent_table() {
                        let key = (schema, table.as_str().to_owned(), was);
                        renames.columns.insert(key, renamed);
                    }
                }
                EntityKind::Function => {
                    renames.functions.insert((schema, was), renamed);
                }
                _ => {}
            }
        }
        renames
    }

    /// The name `(target, position)` renames `base` to, if it has run
    /// before `at`.
    fn after<'n>(entry: Option<&'n (String, usize)>, base: &'n str, at: usize) -> &'n str {
        match entry {
            Some((target, position)) if *position < at => target,
            _ => base,
        }
    }

    fn schema<'n>(&'n self, base: &'n str, at: usize) -> &'n str {
        Self::after(self.schemas.get(base), base, at)
    }

    /// A base relation or type `object` of the base schema `schema`.
    fn relation<'n>(&'n self, schema: &str, object: &'n str, at: usize) -> &'n str {
        let key = (self.schema(schema, FINAL).to_owned(), object.to_owned());
        Self::after(self.relations.get(&key), object, at)
    }

    /// A base column of the base table `table` of the base schema `schema`.
    fn column<'n>(&'n self, schema: &str, table: &str, column: &'n str, at: usize) -> &'n str {
        let key = (
            self.schema(schema, FINAL).to_owned(),
            self.relation(schema, table, FINAL).to_owned(),
            column.to_owned(),
        );
        Self::after(self.columns.get(&key), column, at)
    }

    fn function<'n>(&'n self, schema: &str, function: &'n str, at: usize) -> &'n str {
        let key = (self.schema(schema, FINAL).to_owned(), function.to_owned());
        Self::after(self.functions.get(&key), function, at)
    }
}

/// `COMMENT ON` an object whose comment changes: the target's, or `NULL`
/// to clear it ([`super::emit`], Alters).
fn comment_change(
    object_kind: &str,
    object: &str,
    base: Option<&str>,
    target: Option<&str>,
) -> Option<String> {
    (base != target).then(|| {
        let comment = target.map_or_else(|| "NULL".to_owned(), quote_literal);
        format!("COMMENT ON {object_kind} {object} IS {comment}")
    })
}

/// Whether `change` alters an enum, domain, or composite so that a column
/// still using the type makes it fail: a rebuild, whose `DROP TYPE` or
/// `DROP DOMAIN` PostgreSQL refuses while the type has dependents, or a
/// composite attribute retyped in place ([`super::emit`], Rebuilds).
pub(super) fn reshapes_type(change: &Change, target: &Target, base: &Base) -> bool {
    let identity = change.identity();
    if change.op() != ChangeOp::Alter {
        return false;
    }
    let Some(schema) = target
        .schemas
        .iter()
        .find(|schema| schema.name() == identity.schema())
    else {
        return false;
    };
    let alter = Alter {
        change,
        target,
        base,
        schema,
        at: FINAL,
    };
    match identity.kind() {
        EntityKind::Enum => alter
            .pair(|s| s.enum_types())
            .is_some_and(|(was, enum_type)| {
                label_changes(was.values(), enum_type.values()).is_none()
            }),
        EntityKind::Domain => alter
            .pair(|s| s.domain_types())
            .is_some_and(|(was, domain)| base.rebuilds_domain(was, domain)),
        EntityKind::Composite => alter
            .pair(|s| s.composite_types())
            .is_some_and(|(was, composite)| base.reshapes_composite(was, composite)),
        _ => false,
    }
}

/// Whether `change` alters a constraint into a foreign key that is rebuilt,
/// `DROP CONSTRAINT` then `ADD CONSTRAINT` ([`super::emit`], Rebuilds): the
/// two statements [`crate::ddl::order`](fn@crate::ddl::order) may part as
/// an opening and a closing.
pub(super) fn rebuilds_foreign_key(change: &Change, target: &Target, base: &Base) -> bool {
    if change.identity().kind() != EntityKind::Constraint {
        return false;
    }
    table_member_alter(change, target, base)
        .and_then(|(alter, table)| {
            let (was, constraint) =
                alter.member(table.constraints(), |t: &Table| t.constraints())?;
            Some(
                matches!(constraint.kind(), ConstraintKind::ForeignKey { .. })
                    && alter.in_place_constraint(table, was, constraint).is_none(),
            )
        })
        .unwrap_or(false)
}

/// Whether `change` alters a constraint or an index of a table into its
/// rebuild, `DROP` then `ADD CONSTRAINT` or `CREATE INDEX`
/// ([`super::emit`], Rebuilds), rather than in place.
pub(super) fn rebuilds_constraint_or_index(change: &Change, target: &Target, base: &Base) -> bool {
    let Some((alter, table)) = table_member_alter(change, target, base) else {
        return false;
    };
    match change.identity().kind() {
        EntityKind::Constraint => alter
            .member(table.constraints(), |t: &Table| t.constraints())
            .is_some_and(|(was, constraint)| {
                alter.in_place_constraint(table, was, constraint).is_none()
            }),
        EntityKind::Index => alter
            .member(table.indexes(), |t: &Table| t.indexes())
            .is_some_and(|(was, index)| !alter.same_index(table.name(), was, index)),
        _ => false,
    }
}

/// `statements`, those of the change at position `at`, whole (a key's drop,
/// rebuild, or create is never deferred), with the foreign keys standing
/// on a key the change set takes away ([`super::emit`], Rebuilds and
/// Drops): they drop before the first change that takes a key on their
/// table and columns away, and are added back once a key there stands
/// again ([`Base::standing_spans`]). PostgreSQL refuses to drop a key
/// under a foreign key.
pub(super) fn replaced_keys(
    target: &Target,
    base: &Base,
    at: usize,
    statements: Vec<String>,
) -> Vec<String> {
    let mut drops = Vec::new();
    let mut statements = statements;
    for span in &base.standing {
        if span.first != at && span.re_added != at {
            continue;
        }
        let key = &base.changes[span.member];
        let columns = base.base_key_columns(key).unwrap_or_default();
        let (standing, adds) =
            base.standing_foreign_keys(target.schemas, key.identity(), &columns, at);
        if span.first == at {
            drops.extend(standing);
        }
        if span.re_added == at {
            statements.extend(adds);
        }
    }
    drops.into_iter().chain(statements).collect()
}

/// The alter of a member of a target table, read once every rename has
/// run, and that table; none for any other change.
fn table_member_alter<'a, 'm>(
    change: &'a Change,
    target: &'a Target<'m>,
    base: &'a Base<'m>,
) -> Option<(Alter<'a, 'm>, &'m Table)> {
    let identity = change.identity();
    if change.op() != ChangeOp::Alter {
        return None;
    }
    let schema = target
        .schemas
        .iter()
        .find(|schema| schema.name() == identity.schema())?;
    let owner = identity.parent_table()?;
    let table = schema.tables().iter().find(|table| table.name() == owner)?;
    let alter = Alter {
        change,
        target,
        base,
        schema,
        at: FINAL,
    };
    Some((alter, table))
}

/// The columns of a primary key or unique constraint, which a foreign key
/// may stand on: PostgreSQL backs a foreign key with a unique index whose
/// columns are, as a set, the ones it references.
fn key_columns(constraint: &Constraint) -> Option<Vec<&str>> {
    match constraint.kind() {
        ConstraintKind::PrimaryKey { columns, .. } | ConstraintKind::Unique { columns, .. } => {
            Some(columns.iter().map(String::as_str).collect())
        }
        _ => None,
    }
}

/// The columns of a unique index of columns alone and with no predicate,
/// which a foreign key may stand on ([`key_columns`]); PostgreSQL backs no
/// foreign key with a partial index.
fn index_key_columns(index: &Index) -> Option<Vec<&str>> {
    if !index.unique() || index.predicate().is_some() {
        return None;
    }
    index
        .columns()
        .iter()
        .map(|column| match column.target() {
            ColumnOrExpression::Column(name) => Some(name.as_str()),
            ColumnOrExpression::Expression(_) => None,
        })
        .collect()
}

/// The statements of an alter, or of its `part`, written once the changes
/// before position `at` have run ([`super::emit`], Alters).
pub(super) fn alter_statements(
    change: &Change,
    target: &Target,
    base: &Base,
    part: Part,
    at: usize,
) -> Vec<String> {
    let identity = change.identity();
    if identity.kind() == EntityKind::Extension {
        let named = |extension: &&Extension| extension.name() == identity.name();
        let pair = base
            .extensions
            .iter()
            .find(named)
            .zip(target.extensions.iter().find(named));
        return pair
            .map(|(was, extension)| alter_extension(base, was, extension))
            .unwrap_or_default();
    }
    let Some(schema) = target
        .schemas
        .iter()
        .find(|schema| schema.name() == identity.schema())
    else {
        return Vec::new();
    };
    let target_member = |name: &ObjectName| schema.tables().iter().find(|t| t.name() == name);
    let alter = Alter {
        change,
        target,
        base,
        schema,
        at,
    };
    match identity.kind() {
        EntityKind::Schema => base
            .schema(identity.schema().as_str())
            .map(|was| alter.schema(was))
            .unwrap_or_default(),
        EntityKind::Sequence => alter
            .pair(|s| s.sequences())
            .map(|(was, sequence)| alter.sequence(was, sequence, part))
            .unwrap_or_default(),
        EntityKind::Enum => alter
            .pair(|s| s.enum_types())
            .map(|(was, enum_type)| alter.enum_type(was, enum_type))
            .unwrap_or_default(),
        EntityKind::Domain => alter
            .pair(|s| s.domain_types())
            .map(|(was, domain)| alter.domain(was, domain))
            .unwrap_or_default(),
        EntityKind::Composite => alter
            .pair(|s| s.composite_types())
            .map(|(was, composite)| alter.composite(was, composite))
            .unwrap_or_default(),
        EntityKind::Table => alter
            .pair(|s| s.tables())
            .map(|(was, table)| alter.table(was, table))
            .unwrap_or_default(),
        EntityKind::View => alter
            .pair(|s| s.views())
            .map(|(was, view)| alter.view(was, view, part))
            .unwrap_or_default(),
        EntityKind::MaterializedView => alter
            .pair(|s| s.materialized_views())
            .map(|(was, view)| alter.materialized_view(was, view))
            .unwrap_or_default(),
        EntityKind::Function => alter
            .routine(|s| s.functions(), Function::id, Function::arguments)
            .map(|(was, function)| alter.function(was, function))
            .unwrap_or_default(),
        EntityKind::Procedure => alter
            .routine(|s| s.procedures(), Procedure::id, Procedure::arguments)
            .map(|(was, procedure)| alter.procedure(was, procedure))
            .unwrap_or_default(),
        EntityKind::Column => identity
            .parent_table()
            .and_then(target_member)
            .and_then(|table| {
                let (was, column) = alter.member(table.columns(), |t: &Table| t.columns())?;
                Some(alter.column(table, was, column))
            })
            .unwrap_or_default(),
        EntityKind::Constraint => identity
            .parent_table()
            .and_then(target_member)
            .and_then(|table| {
                let (was, constraint) =
                    alter.member(table.constraints(), |t: &Table| t.constraints())?;
                Some(alter.constraint(table, was, constraint, part))
            })
            .unwrap_or_default(),
        EntityKind::Index if base.rebuilds_owner_of(identity) => Vec::new(),
        EntityKind::Index => identity
            .parent_table()
            .and_then(|owner| match target_member(owner) {
                Some(table) => {
                    let (was, index) = alter.member(table.indexes(), |t: &Table| t.indexes())?;
                    if cloned_index(target.schemas, table, index) {
                        return Some(Vec::new());
                    }
                    Some(alter.index(owner, was, index))
                }
                None => {
                    let view = schema
                        .materialized_views()
                        .iter()
                        .find(|view| view.name() == owner)?;
                    let (was, index) =
                        alter.member(view.indexes(), |v: &MaterializedView| v.indexes())?;
                    Some(alter.index(owner, was, index))
                }
            })
            .unwrap_or_default(),
        EntityKind::Trigger => identity
            .parent_table()
            .and_then(target_member)
            .and_then(|table| {
                let (was, trigger) = alter.member(table.triggers(), |t: &Table| t.triggers())?;
                Some(alter.trigger(table, was, trigger))
            })
            .unwrap_or_default(),
        EntityKind::RlsPolicy => identity
            .parent_table()
            .and_then(target_member)
            .and_then(|table| {
                let (was, policy) =
                    alter.member(table.rls_policies(), |t: &Table| t.rls_policies())?;
                Some(alter.policy(table, was, policy))
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The caveats of an alter ([`super::caveats::caveats`]): the warned states
/// its target entity introduces, then what its statements risk.
pub(super) fn alter_caveats(
    change: &Change,
    target: &Target,
    base: &Base,
    deferred: bool,
) -> Vec<WarningKind> {
    let identity = change.identity();
    let Some(schema) = target
        .schemas
        .iter()
        .find(|schema| schema.name() == identity.schema())
    else {
        return Vec::new();
    };
    let target_member = |name: &ObjectName| schema.tables().iter().find(|t| t.name() == name);
    let alter = Alter {
        change,
        target,
        base,
        schema,
        at: FINAL,
    };
    let kinds = match identity.kind() {
        EntityKind::Sequence => alter
            .pair(|s| s.sequences())
            .map(|(was, sequence)| alter.sequence_caveats(was, sequence)),
        EntityKind::Enum => alter
            .pair(|s| s.enum_types())
            .map(|(was, enum_type)| alter.enum_caveats(was, enum_type)),
        EntityKind::Domain => alter
            .pair(|s| s.domain_types())
            .map(|(was, domain)| alter.domain_caveats(was, domain)),
        EntityKind::Composite => alter
            .pair(|s| s.composite_types())
            .map(|(was, composite)| alter.composite_caveats(was, composite)),
        EntityKind::Table => alter.pair(|s| s.tables()).map(|(was, table)| {
            if alter.keeps_partitioning(was, table) {
                Vec::new()
            } else {
                vec![WarningKind::PartitioningChanged]
            }
        }),
        EntityKind::View => alter.pair(|s| s.views()).map(|(was, view)| {
            let mut kinds = introduced(view_states(was), view_states(view));
            if !alter.keeps_view_columns(was, view) {
                kinds.push(WarningKind::Rebuild);
            }
            kinds.extend(deferred_view(deferred, view));
            kinds
        }),
        EntityKind::MaterializedView => {
            alter.pair(|s| s.materialized_views()).map(|(was, view)| {
                let mut kinds = introduced(
                    materialized_view_states(was),
                    materialized_view_states(view),
                );
                if base.rebuilds_materialized_view(was, view) {
                    kinds.push(WarningKind::Rebuild);
                }
                kinds
            })
        }
        EntityKind::Function => alter
            .routine(|s| s.functions(), Function::id, Function::arguments)
            .map(|(was, function)| {
                let replaceable = alter.replaceable_function(was, function);
                let stated = !replaceable || redefines_function(was, function);
                let mut kinds = introduced(function_states(was), function_states(function));
                kinds.extend(without_library(function.language(), stated));
                if !replaceable {
                    kinds.push(WarningKind::Rebuild);
                }
                kinds
            }),
        EntityKind::Procedure => alter
            .routine(|s| s.procedures(), Procedure::id, Procedure::arguments)
            .map(|(was, procedure)| {
                let replaceable = alter.replaceable(was.arguments(), procedure.arguments());
                let stated = !replaceable || redefines_procedure(was, procedure);
                let mut kinds = introduced(procedure_states(was), procedure_states(procedure));
                kinds.extend(without_library(procedure.language(), stated));
                if !replaceable {
                    kinds.push(WarningKind::Rebuild);
                }
                kinds
            }),
        EntityKind::Column => identity
            .parent_table()
            .and_then(target_member)
            .and_then(|table| {
                let (was, column) = alter.member(table.columns(), |t: &Table| t.columns())?;
                Some(alter.column_caveats(table, was, column))
            }),
        EntityKind::Constraint => {
            identity
                .parent_table()
                .and_then(target_member)
                .and_then(|table| {
                    let (was, constraint) =
                        alter.member(table.constraints(), |t: &Table| t.constraints())?;
                    Some(alter.constraint_caveats(table, was, constraint))
                })
        }
        EntityKind::Index => identity.parent_table().and_then(|owner| {
            let (was, index, table) = match target_member(owner) {
                Some(table) => {
                    let (was, index) = alter.member(table.indexes(), |t: &Table| t.indexes())?;
                    (was, index, Some(table))
                }
                None => {
                    let view = schema
                        .materialized_views()
                        .iter()
                        .find(|view| view.name() == owner)?;
                    let (was, index) =
                        alter.member(view.indexes(), |v: &MaterializedView| v.indexes())?;
                    (was, index, None)
                }
            };
            if table.is_some_and(|table| cloned_index(target.schemas, table, index)) {
                return Some(renamed_clone(was.name() != index.name()));
            }
            let mut kinds = introduced(index_states(was), index_states(index));
            kinds.extend(searched(index_names(was), index_names(index)));
            if !base.rebuilds_owner_of(identity) && !alter.same_index(owner, was, index) {
                kinds.push(WarningKind::Rebuild);
            }
            Some(kinds)
        }),
        EntityKind::Trigger => identity
            .parent_table()
            .and_then(target_member)
            .and_then(|table| {
                let (was, trigger) = alter.member(table.triggers(), |t: &Table| t.triggers())?;
                if cloned_trigger(target.schemas, table, trigger) {
                    let lost =
                        was.comment() != trigger.comment() || was.enabled() != trigger.enabled();
                    return Some(lost_trigger_state(lost));
                }
                let mut kinds = introduced(trigger_states(was), trigger_states(trigger));
                if alter.redefines_trigger(table, was, trigger) {
                    kinds.push(WarningKind::Rebuild);
                }
                Some(kinds)
            }),
        EntityKind::RlsPolicy => {
            identity
                .parent_table()
                .and_then(target_member)
                .and_then(|table| {
                    let (was, policy) =
                        alter.member(table.rls_policies(), |t: &Table| t.rls_policies())?;
                    let mut kinds = introduced(policy_states(was), policy_states(policy));
                    if rebuilds_policy(was, policy) {
                        kinds.push(WarningKind::Rebuild);
                    }
                    Some(kinds)
                })
        }
        _ => None,
    };
    kinds.unwrap_or_default()
}

/// The caveats of a drop ([`super::caveats::caveats`]): only a deferred
/// view's, whose opening yields its base columns as placeholders.
pub(super) fn drop_caveats(change: &Change, base: &Base, deferred: bool) -> Vec<WarningKind> {
    if change.identity().kind() != EntityKind::View {
        return Vec::new();
    }
    base.schema_member(change, |s| s.views())
        .and_then(|view| deferred_view(deferred, view))
        .into_iter()
        .collect()
}

/// [`WarningKind::ColumnOrderDiffers`] for each table of the target model
/// that its base model holds, whose columns end in another order than the
/// target's: the base's columns the change set keeps, renamed, in their
/// order, then the columns it adds or rebuilds, in change order, since
/// `ADD COLUMN` adds at the end and nothing moves a column
/// ([`super::caveats::caveats`]).
pub(super) fn column_order_caveats(
    changes: &[Change],
    target: &Target,
    base: &Base,
) -> Vec<Warning> {
    let mut warnings = Vec::new();
    for schema in target.schemas {
        let schema_name = schema.name().as_str();
        for table in schema.tables() {
            let Some((base_schema, was)) = base.table_named(schema_name, table.name().as_str())
            else {
                continue;
            };
            if ends_in_another_order(changes, schema_name, table, base, base_schema, was) {
                let identity = EntityIdentity::new(
                    table.id().clone(),
                    schema.name().clone(),
                    table.name().clone(),
                    EntityKind::Table,
                );
                warnings.extend(
                    identity
                        .ok()
                        .map(|subject| Warning::new(WarningKind::ColumnOrderDiffers, subject)),
                );
            }
        }
    }
    warnings
}

/// Whether the columns of `table`, the target of the base table `was`,
/// end in another order than its own ([`column_order_caveats`]).
fn ends_in_another_order(
    changes: &[Change],
    schema_name: &str,
    table: &Table,
    base: &Base,
    base_schema: &SchemaModel,
    was: &Table,
) -> bool {
    let table_name = table.name().as_str();
    let mut rebuilt = Vec::new();
    let mut order: Vec<String> = Vec::new();
    for old in was.columns() {
        let dropped = (
            schema_name.to_owned(),
            table_name.to_owned(),
            old.name().as_str().to_owned(),
        );
        if base.dropped_columns.contains(&dropped) {
            continue;
        }
        let renamed = base.column(
            base_schema.name().as_str(),
            was.name().as_str(),
            old.name().as_str(),
        );
        let column = table
            .columns()
            .iter()
            .find(|c| c.name().as_str() == renamed);
        if column.is_some_and(|column| rebuilds_column(old, column)) {
            rebuilt.push(renamed);
        } else {
            order.push(renamed);
        }
    }
    for change in changes {
        let identity = change.identity();
        let member = identity.kind() == EntityKind::Column
            && identity.schema().as_str() == schema_name
            && identity
                .parent_table()
                .is_some_and(|t| t.as_str() == table_name);
        let name = identity.name().as_str();
        let added = match change.op() {
            ChangeOp::Create => true,
            ChangeOp::Alter => rebuilt.iter().any(|r| r == name),
            ChangeOp::Drop => false,
        };
        if member && added {
            order.push(name.to_owned());
        }
    }
    !order
        .iter()
        .map(String::as_str)
        .eq(table.columns().iter().map(|c| c.name().as_str()))
}

impl Alter<'_, '_> {
    /// What a sequence alter risks: `SET LOGGED` or `SET UNLOGGED`, an
    /// owner restated in another schema, and a tightened bound.
    fn sequence_caveats(&self, was: &Sequence, sequence: &Sequence) -> Vec<WarningKind> {
        let mut kinds = Vec::new();
        if was.unlogged() != sequence.unlogged() {
            kinds.push(WarningKind::RequiresPostgres15);
        }
        if self.owner_changes(was, sequence)
            && owned_across(self.target.schemas, self.schema, sequence)
        {
            kinds.push(WarningKind::OwnedByAcrossSchemas);
        }
        if tightened(
            (was.min_value(), was.max_value()),
            (sequence.min_value(), sequence.max_value()),
        ) {
            kinds.push(WarningKind::SequenceBoundsAgainstCurrentValue);
        }
        kinds
    }

    fn enum_caveats(&self, was: &EnumType, enum_type: &EnumType) -> Vec<WarningKind> {
        if label_changes(was.values(), enum_type.values()).is_none() {
            let mut kinds = vec![WarningKind::Rebuild];
            kinds.extend(self.type_in_use(was.name()));
            return kinds;
        }
        let added = added_labels(was.values(), enum_type.values());
        if added.is_some_and(|added| !added.is_empty()) {
            vec![WarningKind::EnumValueAdded]
        } else {
            Vec::new()
        }
    }

    fn domain_caveats(&self, was: &DomainType, domain: &DomainType) -> Vec<WarningKind> {
        let mut kinds = introduced(domain_states(was), domain_states(domain));
        kinds.extend(searched(domain_names(was), domain_names(domain)));
        if self.base.rebuilds_domain(was, domain) {
            kinds.push(WarningKind::Rebuild);
            kinds.extend(self.type_in_use(was.name()));
        }
        kinds
    }

    fn composite_caveats(
        &self,
        was: &CompositeType,
        composite: &CompositeType,
    ) -> Vec<WarningKind> {
        let mut kinds: Vec<WarningKind> =
            searched(composite_names(was), composite_names(composite))
                .into_iter()
                .collect();
        if !attributes_in_order(was, composite) {
            kinds.push(WarningKind::Rebuild);
        }
        if self.base.reshapes_composite(was, composite) {
            kinds.extend(self.type_in_use(was.name()));
        }
        kinds
    }

    /// [`WarningKind::TypeInUse`] where a column the change set keeps uses
    /// the base type `type_name` of this alter's base schema.
    fn type_in_use(&self, type_name: &ObjectName) -> Option<WarningKind> {
        let schema = self.base.schema(self.change.identity().schema().as_str())?;
        self.base
            .kept_reader(schema, type_name)
            .then_some(WarningKind::TypeInUse)
    }

    fn column_caveats(&self, table: &Table, was: &Column, column: &Column) -> Vec<WarningKind> {
        let sets_not_null = !was.not_null() && column.not_null();
        if table.partition_membership().is_some() {
            return if sets_not_null {
                vec![WarningKind::NotNullOnExistingRows]
            } else {
                Vec::new()
            };
        }
        let base_table = OwnerLookup::<Table>::owner_of(self.base, self.change.identity())
            .map_or(table, |(_, owner)| owner);
        let mut kinds = introduced(column_states(base_table, was), column_states(table, column));
        kinds.extend(searched(column_names(was), column_names(column)));
        if rebuilds_column(was, column) {
            kinds.push(WarningKind::Rebuild);
            return kinds;
        }
        if self.base.data_type(was.data_type().as_str(), FINAL) != column.data_type().as_str() {
            kinds.push(WarningKind::ColumnRetyped);
            let schema = self.change.identity().schema().as_str();
            if self.base.standing_reader(schema, table.name().as_str()) {
                kinds.push(WarningKind::ColumnRetypedUnderView);
            }
        }
        if sets_not_null {
            kinds.push(WarningKind::NotNullOnExistingRows);
        }
        if let (
            ColumnGenerationRule::Identity(_, sequence),
            ColumnGenerationRule::Identity(_, new_sequence),
        ) = (was.generation_rule(), column.generation_rule())
        {
            let bounds = |s: &crate::model::IdentitySequence| (s.min_value(), s.max_value());
            if new_sequence.data_type() == column.data_type()
                && tightened(bounds(sequence), bounds(new_sequence))
            {
                kinds.push(WarningKind::SequenceBoundsAgainstCurrentValue);
            }
        }
        if table.partitioning().is_some() && was.not_null() && !column.not_null() {
            let kept_not_null = self.target.schemas.iter().any(|schema| {
                schema.tables().iter().any(|partition| {
                    partition_parent(self.target.schemas, partition)
                        .is_some_and(|parent| std::ptr::eq(parent, table))
                        && partition
                            .columns()
                            .iter()
                            .any(|c| c.name() == column.name() && c.not_null())
                })
            });
            if kept_not_null {
                kinds.push(WarningKind::PartitionNotNullDropped);
            }
        }
        kinds
    }

    fn constraint_caveats(
        &self,
        table: &Table,
        was: &Constraint,
        constraint: &Constraint,
    ) -> Vec<WarningKind> {
        if inherited_check(self.target.schemas, table, constraint) {
            return Vec::new();
        }
        let base_table = OwnerLookup::<Table>::owner_of(self.base, self.change.identity())
            .map_or(table, |(_, owner)| owner);
        let mut kinds = introduced(
            constraint_states(base_table, was),
            constraint_states(table, constraint),
        );
        kinds.extend(searched(
            constraint_names(was),
            constraint_names(constraint),
        ));
        if self.in_place_constraint(table, was, constraint).is_none() {
            kinds.push(WarningKind::Rebuild);
        }
        kinds
    }
}

/// Whether bounds raise their minimum or lower their maximum.
fn tightened(before: (i64, i64), after: (i64, i64)) -> bool {
    after.0 > before.0 || after.1 < before.1
}

/// An extension moved, updated, or recommented. Whether it is relocatable
/// is its version's control file's, which no statement sets
/// ([`super::emit`], Alters).
fn alter_extension(base: &Base, was: &Extension, extension: &Extension) -> Vec<String> {
    let name = quote_identifier(extension.name().as_str());
    let mut statements = Vec::new();
    let install_schema = extension.install_schema().qualified_name();
    if base
        .renames
        .schema(was.install_schema().qualified_name(), FINAL)
        != install_schema
    {
        statements.push(format!(
            "ALTER EXTENSION {name} SET SCHEMA {}",
            quote_identifier(install_schema)
        ));
    }
    if was.version() != extension.version() {
        statements.push(format!(
            "ALTER EXTENSION {name} UPDATE TO {}",
            quote_literal(extension.version().as_str())
        ));
    }
    statements.extend(comment_change(
        "EXTENSION",
        &name,
        was.comment(),
        extension.comment(),
    ));
    statements
}

/// One alter and the models it reads ([`alter_statements`]).
struct Alter<'a, 'm> {
    change: &'a Change,
    target: &'a Target<'m>,
    base: &'a Base<'m>,
    /// The target schema the change addresses.
    schema: &'m SchemaModel,
    at: usize,
}

impl<'m> Alter<'_, 'm> {
    fn qualified(&self, name: &ObjectName) -> String {
        qualified(self.schema, name)
    }

    /// Whether a table keeps its partitioning
    /// ([`WarningKind::PartitioningChanged`]): the same strategy, and a key
    /// whose lone-identifier entries name the same columns once the change
    /// set's renames have run, PostgreSQL carrying the key across
    /// `RENAME COLUMN`. An expression entry is compared as written, the
    /// core holding no SQL parser to map the columns it reads, so renaming
    /// a column an expression entry reads still counts as a change.
    fn keeps_partitioning(&self, was: &Table, table: &Table) -> bool {
        let schema = self.change.identity().schema().as_str();
        let base_schema = self
            .base
            .schema(schema)
            .map_or(schema, |s| s.name().as_str());
        let key = |t: &Table, column: &dyn Fn(String) -> String| {
            t.partitioning().map(|p| {
                let entries: Vec<Result<String, String>> = p
                    .key()
                    .iter()
                    .map(|entry| key_column(entry.trim()).map(column).ok_or(entry.clone()))
                    .collect();
                (p.strategy(), entries)
            })
        };
        let renamed = |c: String| self.base.column(base_schema, was.name().as_str(), &c);
        key(was, &renamed) == key(table, &|c| c)
    }

    /// The base and target entities of a schema-scoped alter.
    fn pair<T: Named>(
        &self,
        members: impl Fn(&'m SchemaModel) -> &'m [T],
    ) -> Option<(&'m T, &'m T)> {
        let named = self.change.identity().name();
        let entity = members(self.schema).iter().find(|m| m.name() == named)?;
        Some((self.base.schema_member(self.change, members)?, entity))
    }

    /// The base and target routines of an alter: the target by its name
    /// and id, the base by its `reconciled_from` id or by the target's
    /// input argument types, the key the diff paired them by.
    fn routine<T: Named>(
        &self,
        members: impl Fn(&'m SchemaModel) -> &'m [T],
        id: impl Fn(&T) -> &crate::model::EntityId,
        arguments: impl Fn(&T) -> &[Argument],
    ) -> Option<(&'m T, &'m T)> {
        let identity = self.change.identity();
        let routine = members(self.schema)
            .iter()
            .find(|r| r.name() == identity.name() && id(r) == identity.id())?;
        let base_schema = self.base.schema(identity.schema().as_str())?;
        let was = members(base_schema)
            .iter()
            .find(|r| match self.change.reconciled_from() {
                Some(from) => r.name() == from.name() && id(r) == from.id(),
                None => {
                    r.name() == identity.name()
                        && input_argument_types(arguments(r))
                            == input_argument_types(arguments(routine))
                }
            })?;
        Some((was, routine))
    }

    /// The base and target members of a member alter; `of` lists a base
    /// owner's members.
    fn member<O: 'm, T: Named>(
        &self,
        targets: &'m [T],
        of: impl Fn(&'m O) -> &'m [T],
    ) -> Option<(&'m T, &'m T)>
    where
        Base<'m>: OwnerLookup<'m, O>,
    {
        let identity = self.change.identity();
        let entity = targets.iter().find(|m| m.name() == identity.name())?;
        let (_, owner) = OwnerLookup::<O>::owner_of(self.base, identity)?;
        let named = base_name(self.change);
        let was = of(owner).iter().find(|m| m.name() == named)?;
        Some((was, entity))
    }

    fn schema(&self, was: &SchemaModel) -> Vec<String> {
        let target = self.schema;
        let name = quote_identifier(target.name().as_str());
        let mut statements = Vec::new();
        if was.name() != target.name() {
            statements.push(format!(
                "ALTER SCHEMA {} RENAME TO {name}",
                quote_identifier(was.name().as_str())
            ));
        }
        statements.extend(comment_change(
            "SCHEMA",
            &name,
            was.comment(),
            target.comment(),
        ));
        statements
    }

    /// `ALTER … RENAME TO` the target name, when the alter renames.
    fn rename(&self, object_kind: &str, was: &ObjectName, name: &ObjectName) -> Option<String> {
        (was != name).then(|| {
            format!(
                "ALTER {object_kind} {} RENAME TO {}",
                self.qualified(was),
                quote_identifier(name.as_str())
            )
        })
    }

    fn sequence(&self, was: &Sequence, sequence: &Sequence, part: Part) -> Vec<String> {
        let name = self.qualified(sequence.name());
        let mut statements = Vec::new();
        if part != Part::Closing {
            statements.extend(self.rename("SEQUENCE", was.name(), sequence.name()));
            let mut options = Vec::new();
            let data_type = sequence.data_type().as_str();
            if self.base.data_type(was.data_type().as_str(), FINAL) != data_type {
                options.push(format!("AS {data_type}"));
            }
            let numbered = [
                ("START WITH", was.start_value(), sequence.start_value()),
                ("INCREMENT BY", was.increment_by(), sequence.increment_by()),
                ("MINVALUE", was.min_value(), sequence.min_value()),
                ("MAXVALUE", was.max_value(), sequence.max_value()),
                ("CACHE", was.cache_size(), sequence.cache_size()),
            ];
            for (option, before, after) in numbered {
                if before != after {
                    options.push(format!("{option} {after}"));
                }
            }
            if was.cycle() != sequence.cycle() {
                options.push(
                    if sequence.cycle() {
                        "CYCLE"
                    } else {
                        "NO CYCLE"
                    }
                    .to_owned(),
                );
            }
            if !options.is_empty() {
                statements.push(format!("ALTER SEQUENCE {name} {}", options.join(" ")));
            }
            if was.unlogged() != sequence.unlogged() {
                let persistence = if sequence.unlogged() {
                    "UNLOGGED"
                } else {
                    "LOGGED"
                };
                statements.push(format!("ALTER SEQUENCE {name} SET {persistence}"));
            }
            statements.extend(comment_change(
                "SEQUENCE",
                &name,
                was.comment(),
                sequence.comment(),
            ));
        }
        if part != Part::Opening && self.owner_changes(was, sequence) {
            let owner = sequence.owned_by().map_or_else(
                || "NONE".to_owned(),
                |owner| owning_column(self.target.schemas, owner),
            );
            statements.push(format!("ALTER SEQUENCE {name} OWNED BY {owner}"));
        }
        statements
    }

    /// Whether a sequence's owner, the base one renamed, is not the
    /// target's, so that its `OWNED BY` is stated again.
    fn owner_changes(&self, was: &Sequence, sequence: &Sequence) -> bool {
        let owner = was
            .owned_by()
            .map(|owner| self.base.reference(owner, FINAL));
        owner.as_deref() != sequence.owned_by().map(Reference::qualified_name)
    }

    fn enum_type(&self, was: &EnumType, enum_type: &EnumType) -> Vec<String> {
        let name = self.qualified(enum_type.name());
        let Some(label_changes) = label_changes(was.values(), enum_type.values()) else {
            let mut statements = vec![format!("DROP TYPE {}", self.qualified(was.name()))];
            statements.extend(create_enum(self.schema, enum_type));
            return statements;
        };
        let mut statements: Vec<String> = self
            .rename("TYPE", was.name(), enum_type.name())
            .into_iter()
            .collect();
        statements.extend(
            label_changes
                .into_iter()
                .map(|label_change| format!("ALTER TYPE {name} {label_change}")),
        );
        statements.extend(comment_change(
            "TYPE",
            &name,
            was.comment(),
            enum_type.comment(),
        ));
        statements
    }

    fn domain(&self, was: &DomainType, domain: &DomainType) -> Vec<String> {
        let name = self.qualified(domain.name());
        if self.base.rebuilds_domain(was, domain) {
            let mut statements = vec![format!("DROP DOMAIN {}", self.qualified(was.name()))];
            statements.extend(create_domain(self.schema, domain));
            return statements;
        }
        let CheckChanges {
            removed,
            validated,
            added,
        } = domain_check_changes(was, domain);
        let mut statements: Vec<String> = self
            .rename("DOMAIN", was.name(), domain.name())
            .into_iter()
            .collect();
        if was.default_expression() != domain.default_expression() {
            statements.push(match domain.default_expression() {
                Some(default) => format!("ALTER DOMAIN {name} SET DEFAULT ({default})"),
                None => format!("ALTER DOMAIN {name} DROP DEFAULT"),
            });
        }
        if was.not_null() != domain.not_null() {
            let verb = if domain.not_null() { "SET" } else { "DROP" };
            statements.push(format!("ALTER DOMAIN {name} {verb} NOT NULL"));
        }
        let check_name = |check: &DomainCheckConstraint| {
            check
                .name()
                .map(|n| quote_identifier(n.as_str()))
                .unwrap_or_default()
        };
        for check in removed {
            statements.push(format!(
                "ALTER DOMAIN {name} DROP CONSTRAINT {}",
                check_name(check)
            ));
        }
        for check in validated {
            statements.push(format!(
                "ALTER DOMAIN {name} VALIDATE CONSTRAINT {}",
                check_name(check)
            ));
        }
        for check in added {
            let constraint = check
                .name()
                .map(|n| format!("CONSTRAINT {} ", quote_identifier(n.as_str())))
                .unwrap_or_default();
            let not_valid = if check.not_valid() { " NOT VALID" } else { "" };
            statements.push(format!(
                "ALTER DOMAIN {name} ADD {constraint}CHECK ({}){not_valid}",
                check.expression()
            ));
        }
        statements.extend(comment_change(
            "DOMAIN",
            &name,
            was.comment(),
            domain.comment(),
        ));
        statements
    }

    fn composite(&self, was: &CompositeType, composite: &CompositeType) -> Vec<String> {
        let name = self.qualified(composite.name());
        let attributes = composite.attributes();
        let held = |attribute: &ObjectName| attributes.iter().any(|a| a.name() == attribute);
        let (kept, added) = kept_and_added_attributes(was, composite);
        if !attributes_in_order(was, composite) {
            let mut statements = vec![format!("DROP TYPE {}", self.qualified(was.name()))];
            statements.extend(create_composite(self.schema, composite));
            return statements;
        }
        let mut statements: Vec<String> = self
            .rename("TYPE", was.name(), composite.name())
            .into_iter()
            .collect();
        let typed = |data_type: &str, collation: Option<&str>| match collation {
            Some(collation) => format!("{data_type} COLLATE {}", quote_identifier(collation)),
            None => data_type.to_owned(),
        };
        for dropped in was.attributes().iter().filter(|a| !held(a.name())) {
            statements.push(format!(
                "ALTER TYPE {name} DROP ATTRIBUTE {}",
                quote_identifier(dropped.name().as_str())
            ));
        }
        for old in &kept {
            let Some(attribute) = attributes.iter().find(|a| a.name() == old.name()) else {
                continue;
            };
            if self.base.retypes_attribute(old, attribute) {
                statements.push(format!(
                    "ALTER TYPE {name} ALTER ATTRIBUTE {} TYPE {}",
                    quote_identifier(attribute.name().as_str()),
                    typed(attribute.data_type().as_str(), attribute.collation())
                ));
            }
        }
        for attribute in &added {
            statements.push(format!(
                "ALTER TYPE {name} ADD ATTRIBUTE {} {}",
                quote_identifier(attribute.name().as_str()),
                typed(attribute.data_type().as_str(), attribute.collation())
            ));
        }
        statements.extend(comment_change(
            "TYPE",
            &name,
            was.comment(),
            composite.comment(),
        ));
        for attribute in attributes {
            let before = kept
                .iter()
                .find(|old| old.name() == attribute.name())
                .and_then(|old| old.comment());
            let commented = format!("{name}.{}", quote_identifier(attribute.name().as_str()));
            statements.extend(comment_change(
                "COLUMN",
                &commented,
                before,
                attribute.comment(),
            ));
        }
        statements
    }

    fn table(&self, was: &Table, table: &Table) -> Vec<String> {
        let name = self.qualified(table.name());
        let mut statements: Vec<String> = self
            .rename("TABLE", was.name(), table.name())
            .into_iter()
            .collect();
        if was.unlogged() != table.unlogged() {
            let persistence = if table.unlogged() {
                "UNLOGGED"
            } else {
                "LOGGED"
            };
            statements.push(format!("ALTER TABLE {name} SET {persistence}"));
        }
        let membership = |table: &Table| {
            table
                .partition_membership()
                .map(|m| (m.bound().to_owned(), m.is_default()))
        };
        let was_parent = was.partition_of().map(|p| self.base.reference(p, FINAL));
        let parent = table.partition_of().map(Reference::qualified_name);
        if was_parent.as_deref() != parent || membership(was) != membership(table) {
            if let Some(old) = was.partition_of() {
                statements.push(format!(
                    "ALTER TABLE {} DETACH PARTITION {name}",
                    self.base.relation_at(old, self.at)
                ));
            }
            if let Some(member) = table.partition_membership() {
                statements.push(format!(
                    "ALTER TABLE {} ATTACH PARTITION {name} {}",
                    referenced_relation(self.target.schemas, member.parent()),
                    member.bound()
                ));
            }
        }
        let (before, after) = (was.row_security(), table.row_security());
        if before.enabled() != after.enabled() {
            let verb = if after.enabled() { "ENABLE" } else { "DISABLE" };
            statements.push(format!("ALTER TABLE {name} {verb} ROW LEVEL SECURITY"));
        }
        if before.forced() != after.forced() {
            let verb = if after.forced() { "FORCE" } else { "NO FORCE" };
            statements.push(format!("ALTER TABLE {name} {verb} ROW LEVEL SECURITY"));
        }
        statements.extend(comment_change(
            "TABLE",
            &name,
            was.comment(),
            table.comment(),
        ));
        statements
    }

    /// What a partition's column states of its own: `DROP NOT NULL` where
    /// its base parent's column is nullable, the partition's own
    /// constraint then, `SET NOT NULL`, and `SET` or `DROP DEFAULT`, each
    /// where it changes; its default only between an expression and none
    /// ([`super::emit`], Alters).
    fn partition_column(&self, table_name: &str, was: &Column, column: &Column) -> Vec<String> {
        let name = quote_identifier(column.name().as_str());
        let alter = |action: &str| format!("ALTER TABLE {table_name} ALTER COLUMN {name} {action}");
        let mut statements = Vec::new();
        let parent_nullable = OwnerLookup::<Table>::owner_of(self.base, self.change.identity())
            .and_then(|(_, owner)| partition_parent(self.base.schemas, owner))
            .and_then(|parent| parent.columns().iter().find(|c| c.name() == was.name()))
            .is_none_or(|inherited| !inherited.not_null());
        if was.not_null() && !column.not_null() && parent_nullable {
            statements.push(alter("DROP NOT NULL"));
        }
        if !was.not_null() && column.not_null() {
            statements.push(alter("SET NOT NULL"));
        }
        match (was.generation_rule(), column.generation_rule()) {
            (before, ColumnGenerationRule::DefaultExpression(expression))
                if matches!(
                    before,
                    ColumnGenerationRule::None | ColumnGenerationRule::DefaultExpression(_)
                ) && before != column.generation_rule() =>
            {
                statements.push(alter(&format!("SET DEFAULT ({expression})")));
            }
            (ColumnGenerationRule::DefaultExpression(_), ColumnGenerationRule::None) => {
                statements.push(alter("DROP DEFAULT"));
            }
            _ => {}
        }
        statements
    }

    fn column(&self, table: &Table, was: &Column, column: &Column) -> Vec<String> {
        let table_name = self.qualified(table.name());
        let name = quote_identifier(column.name().as_str());
        let commented = format!("{table_name}.{name}");
        let comment = comment_change("COLUMN", &commented, was.comment(), column.comment());
        if table.partition_membership().is_some() {
            let mut statements = self.partition_column(&table_name, was, column);
            statements.extend(comment);
            return statements;
        }
        let (before, after) = (was.generation_rule(), column.generation_rule());
        if rebuilds_column(was, column) {
            let mut statements = vec![format!(
                "ALTER TABLE {table_name} DROP COLUMN {}",
                quote_identifier(was.name().as_str())
            )];
            statements.extend(add_column(self.schema, table, column));
            return statements;
        }
        let alter =
            |action: String| format!("ALTER TABLE {table_name} ALTER COLUMN {name} {action}");
        // A partitioned table's default is set or dropped on it alone, so
        // that each partition keeps its own.
        let only = if table.partitioning().is_some() {
            "ONLY "
        } else {
            ""
        };
        let alter_default =
            |action: String| format!("ALTER TABLE {only}{table_name} ALTER COLUMN {name} {action}");
        let mut statements = Vec::new();
        if was.name() != column.name() {
            statements.push(format!(
                "ALTER TABLE {table_name} RENAME COLUMN {} TO {name}",
                quote_identifier(was.name().as_str())
            ));
        }
        match (before, after) {
            (ColumnGenerationRule::Identity(..), ColumnGenerationRule::Identity(..)) => {}
            (ColumnGenerationRule::Identity(..), _) => {
                statements.push(alter("DROP IDENTITY".to_owned()))
            }
            (
                ColumnGenerationRule::DefaultExpression(_),
                ColumnGenerationRule::DefaultExpression(_),
            ) => {}
            (ColumnGenerationRule::DefaultExpression(_), ColumnGenerationRule::None) => {
                statements.push(alter_default("DROP DEFAULT".to_owned()));
            }
            (ColumnGenerationRule::DefaultExpression(_), _) => {
                statements.push(alter("DROP DEFAULT".to_owned()));
            }
            (ColumnGenerationRule::GeneratedExpression(_), _) => {
                statements.push(alter("DROP EXPRESSION".to_owned()));
            }
            (ColumnGenerationRule::None, _) => {}
        }
        if was.not_null() && !column.not_null() {
            statements.push(alter("DROP NOT NULL".to_owned()));
        }
        let data_type = column.data_type().as_str();
        if self.base.data_type(was.data_type().as_str(), FINAL) != data_type
            || was.collation() != column.collation()
        {
            let collation = column
                .collation()
                .map(|collation| format!(" COLLATE {}", quote_identifier(collation)))
                .unwrap_or_default();
            statements.push(alter(format!("TYPE {data_type}{collation}")));
        }
        if !was.not_null() && column.not_null() {
            statements.push(alter("SET NOT NULL".to_owned()));
        }
        match (before, after) {
            (_, ColumnGenerationRule::DefaultExpression(expression)) if before != after => {
                statements.push(alter_default(format!("SET DEFAULT ({expression})")));
            }
            (
                ColumnGenerationRule::Identity(mode, sequence),
                ColumnGenerationRule::Identity(new_mode, new_sequence),
            ) => {
                let mut actions = Vec::new();
                if mode != new_mode {
                    actions.push(format!("SET GENERATED {}", identity_mode(*new_mode)));
                }
                if new_sequence.data_type() == column.data_type() {
                    let numbered = [
                        (
                            "START WITH",
                            sequence.start_value(),
                            new_sequence.start_value(),
                        ),
                        (
                            "INCREMENT BY",
                            sequence.increment_by(),
                            new_sequence.increment_by(),
                        ),
                        ("MINVALUE", sequence.min_value(), new_sequence.min_value()),
                        ("MAXVALUE", sequence.max_value(), new_sequence.max_value()),
                        ("CACHE", sequence.cache_size(), new_sequence.cache_size()),
                    ];
                    for (option, old, new) in numbered {
                        if old != new {
                            actions.push(format!("SET {option} {new}"));
                        }
                    }
                    if sequence.cycle() != new_sequence.cycle() {
                        let cycle = if new_sequence.cycle() {
                            "SET CYCLE"
                        } else {
                            "SET NO CYCLE"
                        };
                        actions.push(cycle.to_owned());
                    }
                }
                if !actions.is_empty() {
                    statements.push(alter(actions.join(" ")));
                }
            }
            (_, ColumnGenerationRule::Identity(..)) => {
                statements.push(alter(format!("ADD{}", generation(column))));
            }
            _ => {}
        }
        statements.extend(comment);
        statements
    }

    /// A rebuild deferred opens with its `DROP CONSTRAINT` and closes with
    /// its `ADD CONSTRAINT`; only a foreign key's rebuild is deferred
    /// ([`rebuilds_foreign_key`]).
    fn constraint(
        &self,
        table: &Table,
        was: &Constraint,
        constraint: &Constraint,
        part: Part,
    ) -> Vec<String> {
        if inherited_check(self.target.schemas, table, constraint) {
            return Vec::new();
        }
        let table_name = self.qualified(table.name());
        let Some(action) = self.in_place_constraint(table, was, constraint) else {
            let drop = || {
                format!(
                    "ALTER TABLE {table_name} DROP CONSTRAINT {}",
                    quote_identifier(was.name().as_str())
                )
            };
            let add = || add_constraint(self.target.schemas, self.schema, table, constraint);
            return match part {
                Part::Opening => vec![drop()],
                Part::Closing => vec![add()],
                Part::Whole => vec![drop(), add()],
            };
        };
        let mut statements = Vec::new();
        if was.name() != constraint.name() {
            statements.push(format!(
                "ALTER TABLE {table_name} RENAME CONSTRAINT {} TO {}",
                quote_identifier(was.name().as_str()),
                quote_identifier(constraint.name().as_str())
            ));
        }
        statements.extend(action);
        statements
    }

    /// A constraint alter's in-place action, `VALIDATE CONSTRAINT` or
    /// `ALTER CONSTRAINT`, or none where only a rename or nothing changes;
    /// `None` when the constraint is rebuilt ([`super::emit`], Alters).
    fn in_place_constraint(
        &self,
        table: &Table,
        was: &Constraint,
        constraint: &Constraint,
    ) -> Option<Option<String>> {
        let table_name = self.qualified(table.name());
        let name = quote_identifier(constraint.name().as_str());
        let kind = constraint.kind();
        let mapped = self.mapped_kind(table.name().as_str(), was.kind());
        let same = |base: &ConstraintKind| comparable_kind(base) == comparable_kind(kind);
        if same(&mapped) {
            Some(None)
        } else if not_valid(&mapped) == Some(true)
            && not_valid(kind) == Some(false)
            && same(&validated(&mapped))
        {
            Some(Some(format!(
                "ALTER TABLE {table_name} VALIDATE CONSTRAINT {name}"
            )))
        } else {
            match kind {
                ConstraintKind::ForeignKey {
                    deferrability: new, ..
                } if same(&with_deferrability(&mapped, *new)) => Some(Some(format!(
                    "ALTER TABLE {table_name} ALTER CONSTRAINT {name} {}",
                    deferrability_clause(*new)
                ))),
                _ => None,
            }
        }
    }

    /// A base constraint kind with every name a rename changes renamed: its
    /// own table's columns, and a foreign key's referenced table and
    /// columns ([`super::emit`], Renames).
    fn mapped_kind(&self, table: &str, kind: &ConstraintKind) -> ConstraintKind {
        let schema = self.change.identity().schema().as_str();
        let base_schema = self
            .base
            .schema(schema)
            .map_or(schema, |s| s.name().as_str());
        let base_table = self
            .base
            .owner(self.change.identity(), |s: &SchemaModel| s.tables())
            .map_or(table, |(_, t)| t.name().as_str());
        if matches!(kind, ConstraintKind::ForeignKey { .. }) {
            return self
                .base
                .foreign_key_at(base_schema, base_table, kind, FINAL);
        }
        let own = |columns: &[String]| -> Vec<String> {
            columns
                .iter()
                .map(|c| self.base.column(base_schema, base_table, c))
                .collect()
        };
        let mut mapped = kind.clone();
        match &mut mapped {
            ConstraintKind::PrimaryKey {
                columns, include, ..
            } => {
                *columns = own(columns);
                *include = own(include);
            }
            ConstraintKind::Unique {
                columns, include, ..
            } => {
                *columns = own(columns);
                *include = own(include);
            }
            ConstraintKind::Exclusion {
                elements, include, ..
            } => {
                *include = own(include);
                *elements = elements
                    .iter()
                    .map(|element| {
                        ExclusionElement::new(
                            self.mapped_target(element.target(), base_schema, base_table),
                            element.operator_class().map(|class| {
                                OperatorClass::new(
                                    class,
                                    element
                                        .operator_class_parameters()
                                        .cloned()
                                        .unwrap_or_default(),
                                )
                            }),
                            element.sort_order(),
                            element.nulls_order(),
                            element.collation().map(str::to_owned),
                            element.operator(),
                        )
                    })
                    .collect();
            }
            ConstraintKind::ForeignKey { .. } | ConstraintKind::Check(_) => {}
        }
        mapped
    }

    fn mapped_target(
        &self,
        target: &ColumnOrExpression,
        schema: &str,
        table: &str,
    ) -> ColumnOrExpression {
        match target {
            ColumnOrExpression::Column(column) => {
                ColumnOrExpression::Column(self.base.column(schema, table, column))
            }
            expression => expression.clone(),
        }
    }

    fn index(&self, owner: &ObjectName, was: &Index, index: &Index) -> Vec<String> {
        if self.same_index(owner, was, index) {
            return self
                .rename("INDEX", was.name(), index.name())
                .into_iter()
                .collect();
        }
        vec![
            format!("DROP INDEX {}", self.qualified(was.name())),
            create_index(self.schema, owner, index),
        ]
    }

    /// Whether an index alter keeps the definition, its columns renamed, so
    /// that it is renamed at most; otherwise it is rebuilt ([`super::emit`],
    /// Alters).
    fn same_index(&self, owner: &ObjectName, was: &Index, index: &Index) -> bool {
        let schema = self.change.identity().schema().as_str();
        let base_schema = self
            .base
            .schema(schema)
            .map_or(schema, |s| s.name().as_str());
        let base_owner = self
            .base
            .owner(self.change.identity(), |s: &SchemaModel| s.tables())
            .map_or(owner.as_str(), |(_, t)| t.name().as_str());
        let columns: Vec<IndexColumn> = was
            .columns()
            .iter()
            .map(|column| {
                IndexColumn::new(
                    self.mapped_target(column.target(), base_schema, base_owner),
                    column.operator_class().map(|class| {
                        OperatorClass::new(
                            class,
                            column
                                .operator_class_parameters()
                                .cloned()
                                .unwrap_or_default(),
                        )
                    }),
                    column.sort_order(),
                    column.nulls_order(),
                    column.collation().map(str::to_owned),
                )
            })
            .collect();
        let include: Vec<String> = was
            .include()
            .iter()
            .map(|c| self.base.column(base_schema, base_owner, c))
            .collect();
        was.unique() == index.unique()
            && was.method() == index.method()
            && columns == index.columns()
            && include == index.include()
            && was.nulls_not_distinct() == index.nulls_not_distinct()
            && was.predicate() == index.predicate()
    }

    fn trigger(&self, table: &Table, was: &Trigger, trigger: &Trigger) -> Vec<String> {
        if cloned_trigger(self.target.schemas, table, trigger) {
            return Vec::new();
        }
        let table_name = self.qualified(table.name());
        let name = quote_identifier(trigger.name().as_str());
        if self.redefines_trigger(table, was, trigger) {
            let mut statements = vec![format!(
                "DROP TRIGGER {} ON {table_name}",
                quote_identifier(was.name().as_str())
            )];
            statements.extend(create_trigger(
                self.target.schemas,
                self.schema,
                table,
                trigger,
            ));
            return statements;
        }
        let mut statements = Vec::new();
        if was.name() != trigger.name() {
            statements.push(format!(
                "ALTER TRIGGER {} ON {table_name} RENAME TO {name}",
                quote_identifier(was.name().as_str())
            ));
        }
        if was.enabled() != trigger.enabled() {
            let verb = if trigger.enabled() {
                "ENABLE"
            } else {
                "DISABLE"
            };
            statements.push(format!("ALTER TABLE {table_name} {verb} TRIGGER {name}"));
        }
        let commented = format!("{name} ON {table_name}");
        statements.extend(comment_change(
            "TRIGGER",
            &commented,
            was.comment(),
            trigger.comment(),
        ));
        statements
    }

    /// Whether a trigger alter changes more than its name, enabled state,
    /// and comment, its columns, function, and constraint table renamed, so
    /// that it is rebuilt ([`super::emit`], Rebuilds).
    fn redefines_trigger(&self, table: &Table, was: &Trigger, trigger: &Trigger) -> bool {
        let schema = self.change.identity().schema().as_str();
        let base_schema = self
            .base
            .schema(schema)
            .map_or(schema, |s| s.name().as_str());
        let base_table = self
            .base
            .owner(self.change.identity(), |s: &SchemaModel| s.tables())
            .map_or(table.name().as_str(), |(_, t)| t.name().as_str());
        let columns = was.columns().map(|columns| {
            columns
                .iter()
                .map(|c| self.base.column(base_schema, base_table, c))
                .collect::<Vec<_>>()
        });
        let same_columns = match (&columns, trigger.columns()) {
            (Some(base), Some(target)) => same_members(base, target),
            (base, target) => base.as_deref() == target,
        };
        let constraint_table = was
            .constraint_table()
            .map(|r| self.base.reference(r, FINAL));
        was.timing() != trigger.timing()
            || !same_members(was.events(), trigger.events())
            || was.level() != trigger.level()
            || self.base.reference(was.function(), FINAL) != trigger.function().qualified_name()
            || was.arguments() != trigger.arguments()
            || !same_columns
            || was.when_expression() != trigger.when_expression()
            || was.old_transition_table_name() != trigger.old_transition_table_name()
            || was.new_transition_table_name() != trigger.new_transition_table_name()
            || was.is_constraint_trigger() != trigger.is_constraint_trigger()
            || was.deferrable() != trigger.deferrable()
            || was.initially_deferred() != trigger.initially_deferred()
            || constraint_table.as_deref()
                != trigger.constraint_table().map(Reference::qualified_name)
    }

    fn policy(&self, table: &Table, was: &RlsPolicy, policy: &RlsPolicy) -> Vec<String> {
        let table_name = self.qualified(table.name());
        let name = quote_identifier(policy.name().as_str());
        if rebuilds_policy(was, policy) {
            let mut statements = vec![format!(
                "DROP POLICY {} ON {table_name}",
                quote_identifier(was.name().as_str())
            )];
            statements.extend(create_policy(self.schema, table, policy));
            return statements;
        }
        let mut statements = Vec::new();
        if was.name() != policy.name() {
            statements.push(format!(
                "ALTER POLICY {} ON {table_name} RENAME TO {name}",
                quote_identifier(was.name().as_str())
            ));
        }
        let mut clauses = String::new();
        if !same_members(was.roles(), policy.roles()) {
            let roles = if policy.roles().is_empty() {
                "PUBLIC".to_owned()
            } else {
                identifier_list(policy.roles())
            };
            clauses.push_str(&format!(" TO {roles}"));
        }
        if let Some(using) = policy
            .using_expression()
            .filter(|_| was.using_expression() != policy.using_expression())
        {
            clauses.push_str(&format!(" USING ({using})"));
        }
        if let Some(check) = policy
            .with_check_expression()
            .filter(|_| was.with_check_expression() != policy.with_check_expression())
        {
            clauses.push_str(&format!(" WITH CHECK ({check})"));
        }
        if !clauses.is_empty() {
            statements.push(format!("ALTER POLICY {name} ON {table_name}{clauses}"));
        }
        let commented = format!("{name} ON {table_name}");
        statements.extend(comment_change(
            "POLICY",
            &commented,
            was.comment(),
            policy.comment(),
        ));
        statements
    }

    /// Whether a view alter keeps the base's columns, by name and type
    /// renamed, followed by new ones, the one change `CREATE OR REPLACE
    /// VIEW` makes; otherwise it is rebuilt ([`super::emit`], Rebuilds).
    fn keeps_view_columns(&self, was: &View, view: &View) -> bool {
        let columns = view.columns();
        was.columns().len() <= columns.len()
            && was
                .columns()
                .iter()
                .zip(columns)
                .all(|(old, column)| self.base.same_view_column(old, column))
    }

    fn view(&self, was: &View, view: &View, part: Part) -> Vec<String> {
        let name = self.qualified(view.name());
        let columns = view.columns();
        let placeholders = || {
            columns
                .iter()
                .map(|c| (c.name().as_str(), c.data_type().as_str().to_owned()))
        };
        if !self.keeps_view_columns(was, view) {
            let dropped = format!("DROP VIEW {}", self.qualified(was.name()));
            return match part {
                Part::Opening => vec![
                    dropped,
                    placeholder_view("CREATE VIEW", &name, placeholders()),
                ],
                Part::Closing => create_view(self.schema, view, Part::Closing),
                Part::Whole => {
                    let mut statements = vec![dropped];
                    statements.extend(create_view(self.schema, view, Part::Whole));
                    statements
                }
            };
        }
        let mut statements = Vec::new();
        if part != Part::Closing {
            statements.extend(self.rename("VIEW", was.name(), view.name()));
        }
        if part == Part::Opening {
            statements.push(placeholder_view(
                "CREATE OR REPLACE VIEW",
                &name,
                placeholders(),
            ));
            return statements;
        }
        let replaced = part == Part::Closing
            || was.definition() != view.definition()
            || was.check_option() != view.check_option()
            || was.security_barrier() != view.security_barrier()
            || was.security_invoker() != view.security_invoker()
            || was.columns().len() != columns.len()
            || !self
                .base
                .same_references(was.dependencies(), view.dependencies());
        if replaced {
            statements.push(view_statement("CREATE OR REPLACE VIEW", &name, view));
        }
        statements.extend(self.view_comments(
            "VIEW",
            &name,
            (was.comment(), view.comment()),
            was.columns(),
            columns,
        ));
        statements
    }

    /// The comment changes of a view or materialized view `name` and of its
    /// columns, matched by name.
    fn view_comments(
        &self,
        object_kind: &str,
        name: &str,
        comments: (Option<&str>, Option<&str>),
        before: &[ViewColumn],
        after: &[ViewColumn],
    ) -> Vec<String> {
        let mut statements: Vec<String> = comment_change(object_kind, name, comments.0, comments.1)
            .into_iter()
            .collect();
        for column in after {
            let old = before
                .iter()
                .find(|old| old.name() == column.name())
                .and_then(ViewColumn::comment);
            let commented = format!("{name}.{}", quote_identifier(column.name().as_str()));
            statements.extend(comment_change("COLUMN", &commented, old, column.comment()));
        }
        statements
    }

    fn materialized_view(&self, was: &MaterializedView, view: &MaterializedView) -> Vec<String> {
        let name = self.qualified(view.name());
        if self.base.rebuilds_materialized_view(was, view) {
            let mut statements = vec![format!(
                "DROP MATERIALIZED VIEW {}",
                self.qualified(was.name())
            )];
            statements.extend(create_materialized_view(self.schema, view));
            statements.extend(
                view.indexes()
                    .iter()
                    .map(|index| create_index(self.schema, view.name(), index)),
            );
            return statements;
        }
        let mut statements: Vec<String> = self
            .rename("MATERIALIZED VIEW", was.name(), view.name())
            .into_iter()
            .collect();
        if was.populated() != view.populated() {
            let data = if view.populated() {
                ""
            } else {
                " WITH NO DATA"
            };
            statements.push(format!("REFRESH MATERIALIZED VIEW {name}{data}"));
        }
        statements.extend(self.view_comments(
            "MATERIALIZED VIEW",
            &name,
            (was.comment(), view.comment()),
            was.columns(),
            view.columns(),
        ));
        statements
    }

    /// `schema.name(input types)` of a base routine, its types spelled as
    /// they read at this alter.
    fn base_signature(&self, was: &ObjectName, arguments: &[Argument]) -> String {
        let types: Vec<String> = input_argument_types(arguments)
            .into_iter()
            .map(|t| self.base.data_type(t, self.at))
            .collect();
        format!("{}({})", self.qualified(was), types.join(", "))
    }

    /// Whether `CREATE OR REPLACE` can turn the base routine's arguments
    /// into the target's: the same modes, names, and types, in order, and
    /// no default removed ([`super::emit`], Alters).
    fn replaceable(&self, before: &[Argument], after: &[Argument]) -> bool {
        before.len() == after.len()
            && before.iter().zip(after).all(|(old, new)| {
                old.mode() == new.mode()
                    && old.name() == new.name()
                    && self.base.data_type(old.data_type().as_str(), FINAL)
                        == new.data_type().as_str()
                    && (old.default_expression().is_none() || new.default_expression().is_some())
            })
    }

    /// Whether `CREATE OR REPLACE FUNCTION` can turn the base function into
    /// the target: replaceable arguments and the same return type, renamed,
    /// and set flag; otherwise it is rebuilt ([`super::emit`], Rebuilds).
    fn replaceable_function(&self, was: &Function, function: &Function) -> bool {
        self.replaceable(was.arguments(), function.arguments())
            && self.base.data_type(was.return_type().as_str(), FINAL)
                == function.return_type().as_str()
            && was.returns_set() == function.returns_set()
    }

    fn function(&self, was: &Function, function: &Function) -> Vec<String> {
        let old_signature = self.base_signature(was.name(), was.arguments());
        if !self.replaceable_function(was, function) {
            let mut statements = vec![format!("DROP FUNCTION {old_signature}")];
            statements.extend(create_function(self.schema, function));
            return statements;
        }
        let mut statements = Vec::new();
        if was.name() != function.name() {
            statements.push(format!(
                "ALTER FUNCTION {old_signature} RENAME TO {}",
                quote_identifier(function.name().as_str())
            ));
        }
        if redefines_function(was, function) {
            statements.push(function_statement(
                "CREATE OR REPLACE FUNCTION",
                self.schema,
                function,
            ));
        }
        let name = self.qualified(function.name());
        statements.extend(comment_change(
            "FUNCTION",
            &signature(&name, function.arguments()),
            was.comment(),
            function.comment(),
        ));
        statements
    }

    fn procedure(&self, was: &Procedure, procedure: &Procedure) -> Vec<String> {
        let old_signature = self.base_signature(was.name(), was.arguments());
        if !self.replaceable(was.arguments(), procedure.arguments()) {
            let mut statements = vec![format!("DROP PROCEDURE {old_signature}")];
            statements.extend(create_procedure(self.schema, procedure));
            return statements;
        }
        let mut statements = Vec::new();
        if was.name() != procedure.name() {
            statements.push(format!(
                "ALTER PROCEDURE {old_signature} RENAME TO {}",
                quote_identifier(procedure.name().as_str())
            ));
        }
        if redefines_procedure(was, procedure) {
            statements.push(procedure_statement(
                "CREATE OR REPLACE PROCEDURE",
                self.schema,
                procedure,
            ));
        }
        let name = self.qualified(procedure.name());
        statements.extend(comment_change(
            "PROCEDURE",
            &signature(&name, procedure.arguments()),
            was.comment(),
            procedure.comment(),
        ));
        statements
    }
}

/// Whether a replaceable function changes any attribute but its name and
/// comment, so that `CREATE OR REPLACE FUNCTION` states it again.
fn redefines_function(was: &Function, function: &Function) -> bool {
    new_defaults(was.arguments(), function.arguments())
        || was.language() != function.language()
        || was.volatility() != function.volatility()
        || was.security() != function.security()
        || !same_members(was.config_parameters(), function.config_parameters())
        || was.strict() != function.strict()
        || was.parallel_safety() != function.parallel_safety()
        || was.leakproof() != function.leakproof()
        || was.estimated_cost() != function.estimated_cost()
        || was.estimated_rows() != function.estimated_rows()
        || was.source_code() != function.source_code()
}

/// Whether a replaceable procedure changes any attribute but its name and
/// comment, so that `CREATE OR REPLACE PROCEDURE` states it again.
fn redefines_procedure(was: &Procedure, procedure: &Procedure) -> bool {
    new_defaults(was.arguments(), procedure.arguments())
        || was.language() != procedure.language()
        || was.security() != procedure.security()
        || !same_members(was.config_parameters(), procedure.config_parameters())
        || was.source_code() != procedure.source_code()
}

/// Whether a column alter has no in-place form: it is given a generated
/// expression, or a new one ([`super::emit`], Rebuilds).
fn rebuilds_column(was: &Column, column: &Column) -> bool {
    matches!(
        column.generation_rule(),
        ColumnGenerationRule::GeneratedExpression(_)
    ) && was.generation_rule() != column.generation_rule()
}

/// Whether a policy alter has no in-place form: its command or permissive
/// flag changes, or it loses a clause ([`super::emit`], Rebuilds).
fn rebuilds_policy(was: &RlsPolicy, policy: &RlsPolicy) -> bool {
    let cleared = |before: Option<&str>, after: Option<&str>| before.is_some() && after.is_none();
    was.permissive() != policy.permissive()
        || was.command() != policy.command()
        || cleared(was.using_expression(), policy.using_expression())
        || cleared(was.with_check_expression(), policy.with_check_expression())
}

/// Whether a replaceable routine's argument defaults change, the one part
/// of its arguments [`Alter::replaceable`] leaves to compare.
fn new_defaults(before: &[Argument], after: &[Argument]) -> bool {
    before
        .iter()
        .zip(after)
        .any(|(old, new)| old.default_expression() != new.default_expression())
}

/// The base owner — table or materialized view — a member change
/// addresses.
trait OwnerLookup<'m, O> {
    fn owner_of(&self, identity: &EntityIdentity) -> Option<(&'m SchemaModel, &'m O)>;
}

impl<'m> OwnerLookup<'m, Table> for Base<'m> {
    fn owner_of(&self, identity: &EntityIdentity) -> Option<(&'m SchemaModel, &'m Table)> {
        self.owner(identity, |schema: &'m SchemaModel| schema.tables())
    }
}

impl<'m> OwnerLookup<'m, MaterializedView> for Base<'m> {
    fn owner_of(
        &self,
        identity: &EntityIdentity,
    ) -> Option<(&'m SchemaModel, &'m MaterializedView)> {
        self.owner(identity, |schema: &'m SchemaModel| {
            schema.materialized_views()
        })
    }
}

/// A composite's base attributes the target keeps, by name, in their base
/// order, and the target's attributes the base lacks ([`super::emit`],
/// Alters).
fn kept_and_added_attributes<'c>(
    was: &'c CompositeType,
    composite: &'c CompositeType,
) -> (Vec<&'c CompositeAttribute>, Vec<&'c CompositeAttribute>) {
    let held = |attribute: &ObjectName, attributes: &[CompositeAttribute]| {
        attributes.iter().any(|a| a.name() == attribute)
    };
    let kept = was
        .attributes()
        .iter()
        .filter(|a| held(a.name(), composite.attributes()))
        .collect();
    let added = composite
        .attributes()
        .iter()
        .filter(|a| !held(a.name(), was.attributes()))
        .collect();
    (kept, added)
}

/// Whether the target lists a composite's kept attributes in their base
/// order and its added ones after them, the one order `ADD ATTRIBUTE` can
/// give; otherwise the composite is rebuilt ([`super::emit`], Rebuilds).
fn attributes_in_order(was: &CompositeType, composite: &CompositeType) -> bool {
    let (kept, added) = kept_and_added_attributes(was, composite);
    kept.iter()
        .chain(&added)
        .map(|a| a.name())
        .eq(composite.attributes().iter().map(CompositeAttribute::name))
}

/// A domain's checks matched as a multiset ([`domain_check_changes`]).
struct CheckChanges<'d> {
    /// The base's checks the target lacks.
    removed: Vec<&'d DomainCheckConstraint>,
    /// The base's `NOT VALID` named checks the target holds alike but valid.
    validated: Vec<&'d DomainCheckConstraint>,
    /// The target's checks the base lacks.
    added: Vec<&'d DomainCheckConstraint>,
}

/// How a domain's checks change, matched as a multiset ([`super::emit`],
/// Alters).
fn domain_check_changes<'d>(was: &'d DomainType, domain: &'d DomainType) -> CheckChanges<'d> {
    let mut removed: Vec<&DomainCheckConstraint> = was.check_constraints().iter().collect();
    let mut added = Vec::new();
    for check in domain.check_constraints() {
        match removed.iter().position(|kept| *kept == check) {
            Some(position) => {
                removed.remove(position);
            }
            None => added.push(check),
        }
    }
    let mut validated = Vec::new();
    added.retain(|check| {
        let pending = removed.iter().position(|old| {
            old.name().is_some()
                && old.name() == check.name()
                && old.expression() == check.expression()
                && old.not_valid()
                && !check.not_valid()
        });
        match pending {
            Some(position) => {
                validated.push(removed.remove(position));
                false
            }
            None => true,
        }
    });
    CheckChanges {
        removed,
        validated,
        added,
    }
}

/// The `ADD VALUE` or `RENAME VALUE` actions that turn the base labels
/// into the target's, none when they are equal; `None` when the enum is
/// rebuilt ([`super::emit`], Alters and Rebuilds).
fn label_changes(base: &[String], target: &[String]) -> Option<Vec<String>> {
    if base == target {
        return Some(Vec::new());
    }
    added_labels(base, target).or_else(|| renamed_labels(base, target))
}

/// `ADD VALUE` for each label the target inserts among the base's, which
/// it keeps in their order: after the label before it, or, first, before
/// the first base label; `None` when the target does not keep them so
/// ([`super::emit`], Alters).
fn added_labels(base: &[String], target: &[String]) -> Option<Vec<String>> {
    let mut kept = base.iter().peekable();
    let mut statements = Vec::new();
    for (position, label) in target.iter().enumerate() {
        if kept.peek() == Some(&label) {
            kept.next();
            continue;
        }
        if base.contains(label) {
            return None;
        }
        let neighbour = match (position.checked_sub(1), base.first()) {
            (Some(before), _) => format!(" AFTER {}", quote_literal(&target[before])),
            (None, Some(first)) => format!(" BEFORE {}", quote_literal(first)),
            (None, None) => String::new(),
        };
        statements.push(format!("ADD VALUE {}{neighbour}", quote_literal(label)));
    }
    kept.peek().is_none().then_some(statements)
}

/// `RENAME VALUE` for each position whose label the target replaces with
/// one the base does not hold; `None` when the lists differ otherwise
/// ([`super::emit`], Alters).
fn renamed_labels(base: &[String], target: &[String]) -> Option<Vec<String>> {
    if base.len() != target.len() {
        return None;
    }
    let mut statements = Vec::new();
    for (old, new) in base.iter().zip(target) {
        if old == new {
            continue;
        }
        if target.contains(old) || base.contains(new) {
            return None;
        }
        statements.push(format!(
            "RENAME VALUE {} TO {}",
            quote_literal(old),
            quote_literal(new)
        ));
    }
    Some(statements)
}

fn identity_mode(mode: IdentityGeneration) -> &'static str {
    match mode {
        IdentityGeneration::Always => "ALWAYS",
        IdentityGeneration::ByDefault => "BY DEFAULT",
    }
}

/// A foreign key's or check's `NOT VALID`; `None` for any other kind.
fn not_valid(kind: &ConstraintKind) -> Option<bool> {
    match kind {
        ConstraintKind::ForeignKey { not_valid, .. } => Some(*not_valid),
        ConstraintKind::Check(details) => Some(details.not_valid()),
        _ => None,
    }
}

/// `kind` validated: a foreign key's or check's `NOT VALID` cleared.
fn validated(kind: &ConstraintKind) -> ConstraintKind {
    let mut validated = kind.clone();
    match &mut validated {
        ConstraintKind::ForeignKey { not_valid, .. } => *not_valid = false,
        ConstraintKind::Check(details) => {
            *details = crate::model::CheckConstraintDetails::new(
                details.expression(),
                false,
                details.no_inherit(),
            )
            .expect("a stored check expression is non-blank");
        }
        _ => {}
    }
    validated
}

/// `kind` with a foreign key's deferrability set to `new`, the one
/// deferrability PostgreSQL 14–17 alter in place.
fn with_deferrability(kind: &ConstraintKind, new: Deferrability) -> ConstraintKind {
    let mut changed = kind.clone();
    if let ConstraintKind::ForeignKey { deferrability, .. } = &mut changed {
        *deferrability = new;
    }
    changed
}

/// `ALTER CONSTRAINT`'s clause, every part stated.
fn deferrability_clause(deferrability: Deferrability) -> &'static str {
    match deferrability {
        Deferrability::NotDeferrable => "NOT DEFERRABLE",
        Deferrability::Deferrable {
            initially_deferred: false,
        } => "DEFERRABLE INITIALLY IMMEDIATE",
        Deferrability::Deferrable {
            initially_deferred: true,
        } => "DEFERRABLE INITIALLY DEFERRED",
    }
}

/// The statements of a drop, or of its `part`, written once the changes
/// before position `at` have run ([`super::emit`], Drops).
pub(super) fn drop_statements(change: &Change, base: &Base, part: Part, at: usize) -> Vec<String> {
    let identity = change.identity();
    let named = identity.name();
    if identity.kind() == EntityKind::Extension {
        return base
            .extensions
            .iter()
            .find(|extension| extension.name() == named)
            .map(|extension| {
                vec![format!(
                    "DROP EXTENSION {}",
                    quote_identifier(extension.name().as_str())
                )]
            })
            .unwrap_or_default();
    }
    let Some(schema) = base.schema(identity.schema().as_str()) else {
        return Vec::new();
    };
    let schema_name = schema.name().as_str();
    let object = |object_kind: &str| {
        vec![format!(
            "DROP {object_kind} {}",
            base.qualified_at(schema_name, named.as_str(), at)
        )]
    };
    let held = |names: &[&ObjectName]| names.contains(&named);
    match identity.kind() {
        EntityKind::Schema => vec![format!(
            "DROP SCHEMA {}",
            quote_identifier(base.renames.schema(schema_name, at))
        )],
        EntityKind::Sequence => schema
            .sequences()
            .iter()
            .find(|sequence| sequence.name() == named)
            .filter(|sequence| part != Part::Opening && !owner_dropped(base, sequence))
            .map(|_| object("SEQUENCE"))
            .unwrap_or_default(),
        EntityKind::Enum if held(&names(schema.enum_types())) => object("TYPE"),
        EntityKind::Composite if held(&names(schema.composite_types())) => object("TYPE"),
        EntityKind::Domain if held(&names(schema.domain_types())) => object("DOMAIN"),
        EntityKind::Table if held(&names(schema.tables())) => object("TABLE"),
        EntityKind::MaterializedView if held(&names(schema.materialized_views())) => {
            object("MATERIALIZED VIEW")
        }
        EntityKind::View => schema
            .views()
            .iter()
            .find(|view| view.name() == named)
            .map(|view| match part {
                Part::Opening => {
                    let columns = view.columns().iter().map(|c| {
                        (
                            c.name().as_str(),
                            base.data_type(c.data_type().as_str(), at),
                        )
                    });
                    vec![placeholder_view(
                        "CREATE OR REPLACE VIEW",
                        &base.qualified_at(schema_name, named.as_str(), at),
                        columns,
                    )]
                }
                Part::Closing | Part::Whole => object("VIEW"),
            })
            .unwrap_or_default(),
        EntityKind::Function => schema
            .functions()
            .iter()
            .find(|function| function.name() == named && function.id() == identity.id())
            .map(|function| {
                drop_routine(
                    base,
                    "FUNCTION",
                    schema_name,
                    function.name(),
                    function.arguments(),
                    at,
                )
            })
            .unwrap_or_default(),
        EntityKind::Procedure => schema
            .procedures()
            .iter()
            .find(|procedure| procedure.name() == named && procedure.id() == identity.id())
            .map(|procedure| {
                drop_routine(
                    base,
                    "PROCEDURE",
                    schema_name,
                    procedure.name(),
                    procedure.arguments(),
                    at,
                )
            })
            .unwrap_or_default(),
        EntityKind::Index => drop_index(base, identity, schema_name, at),
        EntityKind::Column
        | EntityKind::Constraint
        | EntityKind::Trigger
        | EntityKind::RlsPolicy => drop_table_member(base, identity, at).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Whether the change set drops the column a sequence is owned by, which
/// drops the sequence with it, whether that column's drop or its table's
/// renders it ([`super::emit`], Drops).
fn owner_dropped(base: &Base, sequence: &Sequence) -> bool {
    let Some(owner) = sequence.owned_by() else {
        return false;
    };
    let renamed = base.reference(owner, FINAL);
    let Some((schema, rest)) = renamed.split_once('.') else {
        return false;
    };
    let Some((table, column)) = rest.rsplit_once('.') else {
        return false;
    };
    base.dropped_columns
        .contains(&(schema.to_owned(), table.to_owned(), column.to_owned()))
}

fn drop_routine(
    base: &Base,
    object_kind: &str,
    schema: &str,
    name: &ObjectName,
    arguments: &[Argument],
    at: usize,
) -> Vec<String> {
    let types: Vec<String> = input_argument_types(arguments)
        .into_iter()
        .map(|t| base.data_type(t, at))
        .collect();
    vec![format!(
        "DROP {object_kind} {}({})",
        base.qualified_at(schema, name.as_str(), at),
        types.join(", ")
    )]
}

/// `DROP INDEX`, unless it is a partition's clone of its parent's, which
/// PostgreSQL drops with the parent's ([`super::emit`], Drops).
fn drop_index(base: &Base, identity: &EntityIdentity, schema: &str, at: usize) -> Vec<String> {
    let named = identity.name();
    let index = match OwnerLookup::<Table>::owner_of(base, identity) {
        Some((_, table)) => {
            let index = table.indexes().iter().find(|i| i.name() == named);
            if index.is_some_and(|index| cloned_index(base.schemas, table, index)) {
                return Vec::new();
            }
            index
        }
        None => OwnerLookup::<MaterializedView>::owner_of(base, identity)
            .and_then(|(_, view)| view.indexes().iter().find(|i| i.name() == named)),
    };
    index
        .map(|index| {
            vec![format!(
                "DROP INDEX {}",
                spelled(base.renames.schema(schema, at), index.name().as_str())
            )]
        })
        .unwrap_or_default()
}

/// The drop of a column, constraint, trigger, or policy of a table, unless
/// PostgreSQL removes it with what the partition takes it from, or, for a
/// column of a table the change set drops, nothing waits on it
/// ([`super::emit`], Drops).
fn drop_table_member(base: &Base, identity: &EntityIdentity, at: usize) -> Option<Vec<String>> {
    let (schema, table) = OwnerLookup::<Table>::owner_of(base, identity)?;
    let schema_name = schema.name().as_str();
    let table_name = base.qualified_at(schema_name, table.name().as_str(), at);
    let named = identity.name();
    let name = quote_identifier(named.as_str());
    match identity.kind() {
        EntityKind::Column => {
            let column = table.columns().iter().find(|c| c.name() == named)?;
            if table.partition_membership().is_some() {
                return None;
            }
            let table_dropped = base.dropped_tables.contains(&(
                identity.schema().as_str().to_owned(),
                table.name().as_str().to_owned(),
            ));
            let element = element_type(column.data_type().as_str());
            if table_dropped && !base.dropped_types.contains(element) {
                return None;
            }
            Some(vec![format!("ALTER TABLE {table_name} DROP COLUMN {name}")])
        }
        EntityKind::Constraint => {
            let constraint = table.constraints().iter().find(|c| c.name() == named)?;
            if inherited_check(base.schemas, table, constraint) {
                return None;
            }
            Some(vec![format!(
                "ALTER TABLE {table_name} DROP CONSTRAINT {name}"
            )])
        }
        EntityKind::Trigger => {
            let trigger = table.triggers().iter().find(|t| t.name() == named)?;
            if cloned_trigger(base.schemas, table, trigger) {
                return None;
            }
            Some(vec![format!("DROP TRIGGER {name} ON {table_name}")])
        }
        EntityKind::RlsPolicy => {
            table.rls_policies().iter().find(|p| p.name() == named)?;
            Some(vec![format!("DROP POLICY {name} ON {table_name}")])
        }
        _ => None,
    }
}
