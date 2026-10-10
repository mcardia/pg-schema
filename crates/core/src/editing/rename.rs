//! Preserve explicit model references when their identity's name changes.
//! Maps are built from actual entities, never by splitting or replacing SQL.

use std::collections::BTreeMap;

use crate::model::{
    Column, ColumnOrExpression, CompositeType, Constraint, ConstraintKind,
    ConstraintTriggerDetails, Deferrability, DeleteAction, DomainType, EntityId, EnumType,
    ExclusionElement, Extension, Function, Index, IndexColumn, MaterializedView, ObjectName,
    OperatorClass, PartitionMembership, Partitioning, Procedure, Reference, SchemaModel, Sequence,
    Table, Trigger, View, ViewColumn,
};

mod checks;

pub(crate) use checks::is_bare_identifier;

use super::validation::input_argument_types;

/// Conservative column dependency check shared with deletion impact
/// analysis. Consumed by `editing::impact::columns` (model-editing task 14)
/// to find CHECK/exclusion/index-predicate expressions that mention a
/// column being deleted.
pub(super) fn references_column(text: &str, column: &str) -> bool {
    checks::references_column(text, column)
}

/// Conservative `nextval`/regclass sequence-reference check shared with
/// deletion impact analysis. Consumed by `editing::impact::cascade`
/// (model-editing cascade sequence-default requirement) to decide
/// whether a sequence-removal detach actually clears a column's
/// default.
pub(super) fn references_sequence_default(
    text: &str,
    schema: &str,
    sequence: &str,
    scope: &str,
) -> bool {
    checks::references_sequence_default(text, schema, sequence, scope)
}

#[derive(Default)]
pub(super) struct Rename {
    relations: BTreeMap<String, String>,
    routines: BTreeMap<String, String>,
    columns: BTreeMap<EntityId, BTreeMap<String, String>>,
    incoming_columns: BTreeMap<String, BTreeMap<String, String>>,
    column_sql_names: Vec<(String, String, Vec<String>)>,
    sql_names: Vec<(String, String)>,
    type_names: Vec<(String, String)>,
    original_scopes: BTreeMap<EntityId, String>,
    /// The renamed schema's old and new names, set only by
    /// [`Rename::schema`]. Every detection that is "qualified by the old
    /// schema" — a SQL text's `old.` qualifier, a `dataType`'s leading
    /// `old.` segment — keys on this pair, so it reaches objects the model
    /// does not hold (an extension's types and functions, a function of an
    /// unselected schema) as well as modeled ones. `retarget_data_type`
    /// also gates on it: a table, relation or type rename never sets it and
    /// keeps refusing a matching `dataType`.
    renamed_schema: Option<(String, String)>,
}

impl Rename {
    /// A schema renamed on its own. Raw SQL is never rewritten: a text that
    /// qualifies an object with the old schema name is refused, and a
    /// `dataType` that opens with it is retargeted when the new name is bare
    /// and refused otherwise (`checks.rs`). Both detections key on the name
    /// pair, not on the schema's modeled entities, so an object the model
    /// does not hold (an extension's type, an unselected function) is found
    /// like a modeled one. `sql_names` still lists the modeled relations and
    /// routines, whose unqualified mentions inside the schema also bind to it.
    pub(super) fn schema(old: &SchemaModel, new: &ObjectName) -> Self {
        let mut rename = Self::default();
        let old_name = old.name().as_str();
        let new_name = new.as_str();
        if old_name == new_name {
            return rename;
        }
        rename.renamed_schema = Some((old_name.to_owned(), new_name.to_owned()));
        rename
            .original_scopes
            .insert(old.id().clone(), old_name.to_owned());
        for name in old
            .tables()
            .iter()
            .map(Table::name)
            .chain(old.views().iter().map(View::name))
            .chain(old.materialized_views().iter().map(MaterializedView::name))
            .chain(old.sequences().iter().map(Sequence::name))
        {
            rename
                .sql_names
                .push((old_name.to_owned(), name.as_str().to_owned()));
            rename.relations.insert(
                format!("{old_name}.{}", name.as_str()),
                format!("{new_name}.{}", name.as_str()),
            );
        }
        for table in old.tables() {
            for column in table.columns() {
                rename.relations.insert(
                    format!(
                        "{old_name}.{}.{}",
                        table.name().as_str(),
                        column.name().as_str()
                    ),
                    format!(
                        "{new_name}.{}.{}",
                        table.name().as_str(),
                        column.name().as_str()
                    ),
                );
            }
        }
        for name in old
            .functions()
            .iter()
            .map(|f| f.name())
            .chain(old.procedures().iter().map(|p| p.name()))
        {
            rename
                .sql_names
                .push((old_name.to_owned(), name.as_str().to_owned()));
            rename.routines.insert(
                format!("{old_name}.{}", name.as_str()),
                format!("{new_name}.{}", name.as_str()),
            );
        }
        rename
    }

    pub(super) fn table(schema: &ObjectName, old: &Table, new: &Table) -> Self {
        let mut rename = Self::default();
        let old_name = format!("{}.{}", schema.as_str(), old.name().as_str());
        let new_name = format!("{}.{}", schema.as_str(), new.name().as_str());
        if old.name() != new.name() {
            rename
                .sql_names
                .push((schema.as_str().to_owned(), old.name().as_str().to_owned()));
            rename
                .type_names
                .push((schema.as_str().to_owned(), old.name().as_str().to_owned()));
        }
        rename.relations.insert(old_name.clone(), new_name.clone());
        let mut columns = BTreeMap::new();
        for old_column in old.columns() {
            if let Some(new_column) = new.columns().iter().find(|c| c.id() == old_column.id()) {
                let old_column_name = old_column.name().as_str();
                let new_column_name = new_column.name().as_str();
                rename.relations.insert(
                    format!("{old_name}.{old_column_name}"),
                    format!("{new_name}.{new_column_name}"),
                );
                if old_column_name != new_column_name {
                    columns.insert(old_column_name.to_owned(), new_column_name.to_owned());
                }
            }
        }
        rename.columns.insert(new.id().clone(), columns.clone());
        if !columns.is_empty() {
            rename.column_sql_names.push((
                schema.as_str().into(),
                old.name().as_str().into(),
                columns.keys().cloned().collect(),
            ));
        }
        rename.incoming_columns.insert(old_name, columns);
        rename
    }

    /// A relation renamed on its own (view, materialized view): another
    /// view or materialized view's own [`Reference`] dependency on it is
    /// never silently rewritten. `unsupported` (`checks.rs`) refuses the
    /// whole rename first, via `dependent`, whenever such a dependency
    /// exists, because the dependent's SQL body cannot be safely
    /// rewritten to the new name; raw SQL mentioning it elsewhere is
    /// separately detected and refused via `sql_names`.
    pub(super) fn view(schema: &ObjectName, old: &View, new: &View) -> Self {
        Self::relation_rename(schema, old.name(), new.name())
    }

    pub(super) fn materialized_view(
        schema: &ObjectName,
        old: &MaterializedView,
        new: &MaterializedView,
    ) -> Self {
        Self::relation_rename(schema, old.name(), new.name())
    }

    /// A function renamed on its own. Raw SQL calling it elsewhere is
    /// detected and refused via `sql_names`.
    ///
    /// A trigger's structured [`Reference`] names a function by schema and
    /// name only, and PostgreSQL binds a trigger to the overload that takes
    /// no input arguments. The reference is rewritten via `routines` only
    /// when the renamed function is the function the reference binds to:
    /// when no other function in `functions` (the schema's functions before
    /// the edit) carries the old name, or when the renamed function takes
    /// no input arguments. Otherwise the reference names a sibling overload
    /// and stays as it is.
    pub(super) fn function(
        schema: &ObjectName,
        old: &Function,
        new: &Function,
        functions: &[Function],
    ) -> Self {
        let has_namesake = functions
            .iter()
            .any(|other| other.id() != old.id() && other.name() == old.name());
        let rebinds_triggers = !has_namesake || input_argument_types(old.arguments()).is_empty();
        Self::routine_rename(schema, old.name(), new.name(), rebinds_triggers)
    }

    /// A procedure renamed on its own: nothing in the model holds a
    /// structured [`Reference`] to a procedure (unlike a trigger's
    /// function), so only raw-SQL mentions (e.g. `CALL`) need detecting.
    pub(super) fn procedure(schema: &ObjectName, old: &Procedure, new: &Procedure) -> Self {
        Self::text_only_rename(schema, old.name(), new.name())
    }

    /// A sequence renamed on its own: nothing holds a structured
    /// [`Reference`] to a sequence by name (`ownedBy` points the other
    /// way, sequence to column); only a `nextval('schema.seq')`-shaped
    /// default expression can mention it, which `sql_names` detects via
    /// the `regclass` literal-context check in `checks.rs`.
    pub(super) fn sequence(schema: &ObjectName, old: &Sequence, new: &Sequence) -> Self {
        Self::text_only_rename(schema, old.name(), new.name())
    }

    /// An enum/domain/composite renamed on its own: type references are
    /// free-text `dataType` strings, never rewritten (same as a renamed
    /// table's own `type_names` entry) — only detected and refused via
    /// `type_names`.
    pub(super) fn enum_type(schema: &ObjectName, old: &EnumType, new: &EnumType) -> Self {
        Self::type_rename(schema, old.name(), new.name())
    }

    pub(super) fn domain(schema: &ObjectName, old: &DomainType, new: &DomainType) -> Self {
        Self::type_rename(schema, old.name(), new.name())
    }

    pub(super) fn composite(schema: &ObjectName, old: &CompositeType, new: &CompositeType) -> Self {
        Self::type_rename(schema, old.name(), new.name())
    }

    fn relation_rename(schema: &ObjectName, old_name: &ObjectName, new_name: &ObjectName) -> Self {
        let mut rename = Self::default();
        if old_name == new_name {
            return rename;
        }
        let scope = schema.as_str();
        rename
            .sql_names
            .push((scope.to_owned(), old_name.as_str().to_owned()));
        rename.relations.insert(
            format!("{scope}.{}", old_name.as_str()),
            format!("{scope}.{}", new_name.as_str()),
        );
        rename
    }

    fn routine_rename(
        schema: &ObjectName,
        old_name: &ObjectName,
        new_name: &ObjectName,
        rebinds_triggers: bool,
    ) -> Self {
        let mut rename = Self::default();
        if old_name == new_name {
            return rename;
        }
        let scope = schema.as_str();
        rename
            .sql_names
            .push((scope.to_owned(), old_name.as_str().to_owned()));
        if rebinds_triggers {
            rename.routines.insert(
                format!("{scope}.{}", old_name.as_str()),
                format!("{scope}.{}", new_name.as_str()),
            );
        }
        rename
    }

    fn text_only_rename(schema: &ObjectName, old_name: &ObjectName, new_name: &ObjectName) -> Self {
        let mut rename = Self::default();
        if old_name == new_name {
            return rename;
        }
        rename
            .sql_names
            .push((schema.as_str().to_owned(), old_name.as_str().to_owned()));
        rename
    }

    fn type_rename(schema: &ObjectName, old_name: &ObjectName, new_name: &ObjectName) -> Self {
        let mut rename = Self::default();
        if old_name == new_name {
            return rename;
        }
        rename
            .type_names
            .push((schema.as_str().to_owned(), old_name.as_str().to_owned()));
        rename
    }

    pub(super) fn apply(&self, schemas: &mut [SchemaModel]) {
        for schema in schemas {
            *schema = SchemaModel::new(
                schema.id().clone(),
                schema.name().clone(),
                schema.comment().map(str::to_owned),
                schema
                    .sequences()
                    .iter()
                    .map(|s| self.rewrite_sequence(s))
                    .collect(),
                schema.enum_types().to_vec(),
                schema.domain_types().to_vec(),
                schema.composite_types().to_vec(),
                schema
                    .tables()
                    .iter()
                    .map(|t| self.rewrite_table(t))
                    .collect(),
                schema
                    .views()
                    .iter()
                    .map(|v| {
                        View::new(
                            v.id().clone(),
                            v.name().clone(),
                            v.columns()
                                .iter()
                                .map(|c| self.rewrite_view_column(c))
                                .collect(),
                            v.definition().clone(),
                            v.dependencies()
                                .iter()
                                .map(|r| mapped_reference(&self.relations, r))
                                .collect(),
                            v.check_option(),
                            v.security_barrier(),
                            v.security_invoker(),
                            v.comment().map(str::to_owned),
                        )
                    })
                    .collect(),
                schema
                    .materialized_views()
                    .iter()
                    .map(|v| {
                        MaterializedView::new(
                            v.id().clone(),
                            v.name().clone(),
                            v.columns()
                                .iter()
                                .map(|c| self.rewrite_view_column(c))
                                .collect(),
                            v.definition().clone(),
                            v.dependencies()
                                .iter()
                                .map(|r| mapped_reference(&self.relations, r))
                                .collect(),
                            v.populated(),
                            v.indexes().to_vec(),
                            v.comment().map(str::to_owned),
                        )
                    })
                    .collect(),
                schema.functions().to_vec(),
                schema.procedures().to_vec(),
            );
        }
    }

    /// Check the completed draft while retaining names from the previous state.
    /// Neither SQL rejection nor reference propagation exposes a partial edit.
    pub(super) fn apply_candidate(
        &self,
        schemas: &mut [SchemaModel],
        position: usize,
        updated: SchemaModel,
    ) -> Result<(), (String, String)> {
        let mut candidate = schemas.to_vec();
        candidate[position] = updated;
        if let Some(error) = self.unsupported(&candidate) {
            return Err(error);
        }
        self.apply(&mut candidate);
        schemas.clone_from_slice(&candidate);
        Ok(())
    }

    fn rewrite_table(&self, table: &Table) -> Table {
        let empty = BTreeMap::new();
        let columns = self.columns.get(table.id()).unwrap_or(&empty);
        Table::new(
            table.id().clone(),
            table.name().clone(),
            table.comment().map(str::to_owned),
            table.unlogged(),
            table
                .columns()
                .iter()
                .map(|c| self.rewrite_column(c))
                .collect(),
            table
                .constraints()
                .iter()
                .map(|c| self.constraint(c, columns))
                .collect(),
            table
                .indexes()
                .iter()
                .map(|i| rewrite_index(i, columns))
                .collect(),
            table
                .triggers()
                .iter()
                .map(|t| self.trigger(t, columns))
                .collect(),
            table.row_security(),
            table.rls_policies().to_vec(),
            table
                .partitioning()
                .map(|p| Partitioning::new(p.strategy(), mapped_columns(columns, p.key()))),
            table.partition_membership().map(|p| {
                PartitionMembership::new(
                    mapped_reference(&self.relations, p.parent()),
                    p.bound(),
                    p.is_default(),
                )
            }),
        )
    }

    /// A schema-qualified `dataType` naming the schema being renamed is
    /// retargeted to the new schema name (`checks.rs`'s
    /// `retarget_data_type`); every other field, including a `dataType`
    /// this rename cannot safely retarget (already refused earlier by
    /// [`Self::unsupported`], never reached here), is preserved verbatim.
    fn rewrite_column(&self, column: &Column) -> Column {
        let Some(retargeted) = self.retarget_data_type(column.data_type()) else {
            return column.clone();
        };
        Column::new(
            column.id().clone(),
            column.name().clone(),
            retargeted,
            column.collation().map(str::to_owned),
            column.not_null(),
            column.generation_rule().clone(),
            column.comment().map(str::to_owned),
        )
    }

    /// A view/materialized-view output column's own `dataType` retargets
    /// the identical way a table column's does (`Self::rewrite_column`):
    /// `pg_catalog.format_type()` produces both (`checks.rs`'s own
    /// per-column check now covers view/matview columns the same way it
    /// already covered table columns — R2 was not table-only).
    fn rewrite_view_column(&self, column: &ViewColumn) -> ViewColumn {
        let Some(retargeted) = self.retarget_data_type(column.data_type()) else {
            return column.clone();
        };
        ViewColumn::new(
            column.name().clone(),
            retargeted,
            column.comment().map(str::to_owned),
        )
    }

    fn constraint(&self, constraint: &Constraint, local: &BTreeMap<String, String>) -> Constraint {
        let mut kind = constraint.kind().clone();
        match &mut kind {
            ConstraintKind::PrimaryKey {
                columns, include, ..
            }
            | ConstraintKind::Unique {
                columns, include, ..
            } => {
                *columns = mapped_columns(local, columns);
                *include = mapped_columns(local, include);
            }
            ConstraintKind::ForeignKey {
                columns,
                referenced_table,
                referenced_columns,
                on_delete,
                ..
            } => {
                *columns = mapped_columns(local, columns);
                if !referenced_table.external()
                    && let Some(names) =
                        self.incoming_columns.get(referenced_table.qualified_name())
                {
                    *referenced_columns = mapped_columns(names, referenced_columns);
                }
                *referenced_table = mapped_reference(&self.relations, referenced_table);
                if let DeleteAction::SetNull {
                    columns: Some(columns),
                }
                | DeleteAction::SetDefault {
                    columns: Some(columns),
                } = on_delete
                {
                    *columns = mapped_columns(local, columns);
                }
            }
            ConstraintKind::Exclusion {
                elements, include, ..
            } => {
                *include = mapped_columns(local, include);
                *elements = elements
                    .iter()
                    .map(|e| {
                        ExclusionElement::new(
                            mapped_target(local, e.target()),
                            e.operator_class().map(|name| {
                                OperatorClass::new(
                                    name,
                                    e.operator_class_parameters().cloned().unwrap_or_default(),
                                )
                            }),
                            e.sort_order(),
                            e.nulls_order(),
                            e.collation().map(str::to_owned),
                            e.operator(),
                        )
                    })
                    .collect();
            }
            ConstraintKind::Check(_) => {}
        }
        Constraint::new(constraint.id().clone(), constraint.name().clone(), kind)
    }

    fn trigger(&self, trigger: &Trigger, columns: &BTreeMap<String, String>) -> Trigger {
        let details = trigger.is_constraint_trigger().then(|| {
            ConstraintTriggerDetails::new(
                if trigger.deferrable() {
                    Deferrability::Deferrable {
                        initially_deferred: trigger.initially_deferred(),
                    }
                } else {
                    Deferrability::NotDeferrable
                },
                trigger
                    .constraint_table()
                    .map(|r| mapped_reference(&self.relations, r)),
            )
        });
        Trigger::new(
            trigger.id().clone(),
            trigger.name().clone(),
            trigger.timing(),
            trigger.events().to_vec(),
            trigger.level(),
            mapped_reference(&self.routines, trigger.function()),
            trigger.arguments().to_vec(),
            trigger.columns().map(|c| mapped_columns(columns, c)),
            trigger.when_expression().map(str::to_owned),
            trigger.old_transition_table_name().cloned(),
            trigger.new_transition_table_name().cloned(),
            trigger.enabled(),
            details,
            trigger.comment().map(str::to_owned),
        )
    }

    fn rewrite_sequence(&self, sequence: &Sequence) -> Sequence {
        Sequence::new(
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
            sequence
                .owned_by()
                .map(|r| mapped_reference(&self.relations, r)),
            sequence.comment().map(str::to_owned),
        )
    }
}

pub(super) fn schema_extensions(extensions: &mut [Extension], old: &ObjectName, new: &ObjectName) {
    let names = BTreeMap::from([(old.as_str().to_owned(), new.as_str().to_owned())]);
    for extension in extensions {
        *extension = Extension::new(
            extension.id().clone(),
            extension.name().clone(),
            extension.version().clone(),
            extension.relocatable(),
            mapped_reference(&names, extension.install_schema()),
            extension.comment().map(str::to_owned),
        );
    }
}

fn mapped_reference(names: &BTreeMap<String, String>, reference: &Reference) -> Reference {
    if !reference.external()
        && let Some(name) = names.get(reference.qualified_name())
    {
        Reference::new(name.clone(), false)
            .expect("qualified names constructed from model names are nonblank")
    } else {
        reference.clone()
    }
}

fn mapped_columns(names: &BTreeMap<String, String>, columns: &[String]) -> Vec<String> {
    columns
        .iter()
        .map(|column| names.get(column).unwrap_or(column).clone())
        .collect()
}

fn mapped_target(
    names: &BTreeMap<String, String>,
    target: &ColumnOrExpression,
) -> ColumnOrExpression {
    match target {
        ColumnOrExpression::Column(name) => {
            ColumnOrExpression::Column(names.get(name).unwrap_or(name).clone())
        }
        ColumnOrExpression::Expression(_) => target.clone(),
    }
}

fn rewrite_index(index: &Index, columns: &BTreeMap<String, String>) -> Index {
    Index::new(
        index.id().clone(),
        index.name().clone(),
        index.unique(),
        index.method().clone(),
        index
            .columns()
            .iter()
            .map(|c| {
                IndexColumn::new(
                    mapped_target(columns, c.target()),
                    c.operator_class().map(|name| {
                        OperatorClass::new(
                            name,
                            c.operator_class_parameters().cloned().unwrap_or_default(),
                        )
                    }),
                    c.sort_order(),
                    c.nulls_order(),
                    c.collation().map(str::to_owned),
                )
            })
            .collect(),
        mapped_columns(columns, index.include()),
        index.nulls_not_distinct(),
        index.predicate().map(str::to_owned),
    )
}
