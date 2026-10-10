//! Refuse a rename when an affected SQL field cannot be rebound safely.

use super::Rename;
use crate::model::{ColumnOrExpression, ConstraintKind, DataType, SchemaModel};

impl Rename {
    /// The entity and field requiring a SQL-aware rewrite, before mutation.
    pub(crate) fn unsupported(&self, schemas: &[SchemaModel]) -> Option<(String, String)> {
        for schema in schemas {
            let scope = self
                .original_scopes
                .get(schema.id())
                .map_or(schema.name().as_str(), String::as_str);
            for view in schema.views() {
                if self.dependent(view.dependencies())
                    || self.sql(view.definition().as_str(), scope, &[])
                {
                    return Some((view.id().as_str().into(), "definition".into()));
                }
                for (i, c) in view.columns().iter().enumerate() {
                    if self.data_type(c.data_type().as_str())
                        && self.retarget_data_type(c.data_type()).is_none()
                    {
                        return Some((view.id().as_str().into(), format!("columns[{i}].dataType")));
                    }
                    if self.column_name_drift(view.dependencies(), c.name().as_str()) {
                        return Some((view.id().as_str().into(), format!("columns[{i}].name")));
                    }
                }
            }
            for view in schema.materialized_views() {
                if self.dependent(view.dependencies())
                    || self.sql(view.definition().as_str(), scope, &[])
                {
                    return Some((view.id().as_str().into(), "definition".into()));
                }
                for (i, c) in view.columns().iter().enumerate() {
                    if self.data_type(c.data_type().as_str())
                        && self.retarget_data_type(c.data_type()).is_none()
                    {
                        return Some((view.id().as_str().into(), format!("columns[{i}].dataType")));
                    }
                    if self.column_name_drift(view.dependencies(), c.name().as_str()) {
                        return Some((view.id().as_str().into(), format!("columns[{i}].name")));
                    }
                }
                for index in view.indexes() {
                    if index
                        .predicate()
                        .is_some_and(|sql| self.sql(sql, scope, &[]))
                    {
                        return Some((index.id().as_str().into(), "predicate".into()));
                    }
                    for (i, column) in index.columns().iter().enumerate() {
                        if let ColumnOrExpression::Expression(sql) = column.target()
                            && self.sql(sql, scope, &[])
                        {
                            return Some((
                                index.id().as_str().into(),
                                format!("columns[{i}].expression"),
                            ));
                        }
                    }
                }
            }
            for table in schema.tables() {
                let names: Vec<&str> = self
                    .columns
                    .get(table.id())
                    .into_iter()
                    .flat_map(|m| m.keys().map(String::as_str))
                    .collect();
                let affected = |text: &str| self.sql(text, scope, &names);
                for column in table.columns() {
                    if self.data_type(column.data_type().as_str())
                        && self.retarget_data_type(column.data_type()).is_none()
                    {
                        return Some((column.id().as_str().into(), "dataType".into()));
                    }
                    for (field, value) in [
                        ("defaultExpression", column.default_expression()),
                        ("generatedExpression", column.generated_expression()),
                    ] {
                        if value.is_some_and(affected) {
                            return Some((column.id().as_str().into(), field.into()));
                        }
                    }
                }
                for constraint in table.constraints() {
                    let field = match constraint.kind() {
                        ConstraintKind::Check(c) if affected(c.expression()) => {
                            Some("expression".to_owned())
                        }
                        ConstraintKind::Exclusion {
                            elements,
                            predicate,
                            ..
                        } => {
                            if predicate.as_deref().is_some_and(affected) {
                                Some("predicate".into())
                            } else {
                                elements
                                    .iter()
                                    .enumerate()
                                    .find_map(|(i, e)| match e.target() {
                                        ColumnOrExpression::Expression(sql) if affected(sql) => {
                                            Some(format!("elements[{i}].expression"))
                                        }
                                        _ => None,
                                    })
                            }
                        }
                        _ => None,
                    };
                    if let Some(field) = field {
                        return Some((constraint.id().as_str().into(), field));
                    }
                }
                for index in table.indexes() {
                    if index.predicate().is_some_and(affected) {
                        return Some((index.id().as_str().into(), "predicate".into()));
                    }
                    for (i, column) in index.columns().iter().enumerate() {
                        if let ColumnOrExpression::Expression(sql) = column.target()
                            && affected(sql)
                        {
                            return Some((
                                index.id().as_str().into(),
                                format!("columns[{i}].expression"),
                            ));
                        }
                    }
                }
                for trigger in table.triggers() {
                    if trigger.when_expression().is_some_and(affected) {
                        return Some((trigger.id().as_str().into(), "whenExpression".into()));
                    }
                    if !names.is_empty() && !trigger.function().external() {
                        for function_schema in schemas {
                            for function in function_schema.functions() {
                                let qualified = format!(
                                    "{}.{}",
                                    function_schema.name().as_str(),
                                    function.name().as_str()
                                );
                                if trigger.function().qualified_name() == qualified
                                    && names.iter().any(|name| {
                                        references_column(function.source_code().as_str(), name)
                                    })
                                {
                                    return Some((
                                        function.id().as_str().into(),
                                        "sourceCode".into(),
                                    ));
                                }
                            }
                        }
                    }
                }
                for policy in table.rls_policies() {
                    for (field, value) in [
                        ("usingExpression", policy.using_expression()),
                        ("withCheckExpression", policy.with_check_expression()),
                    ] {
                        if value.is_some_and(affected) {
                            return Some((policy.id().as_str().into(), field.into()));
                        }
                    }
                }
                if let Some(keys) = table.partition_key() {
                    for (i, key) in keys.iter().enumerate() {
                        // An entry naming a renamed column is rewritten to the
                        // new name as a bare entry, so it is refused when
                        // PostgreSQL would print that name quoted. Any other
                        // entry is refused when its text mentions a renamed
                        // name.
                        let refused = match self
                            .columns
                            .get(table.id())
                            .and_then(|renames| renames.get(key))
                        {
                            Some(new_name) => !is_bare_identifier(new_name),
                            None => affected(key),
                        };
                        if refused {
                            return Some((
                                table.id().as_str().into(),
                                format!("partitionKey[{i}]"),
                            ));
                        }
                    }
                }
            }
            for domain in schema.domain_types() {
                if self.data_type(domain.base_type().as_str()) {
                    return Some((domain.id().as_str().into(), "baseType".into()));
                }
                if domain
                    .default_expression()
                    .is_some_and(|sql| self.sql(sql, scope, &[]))
                {
                    return Some((domain.id().as_str().into(), "defaultExpression".into()));
                }
                for (i, check) in domain.check_constraints().iter().enumerate() {
                    if self.sql(check.expression(), scope, &[]) {
                        return Some((
                            domain.id().as_str().into(),
                            format!("checkConstraints[{i}].expression"),
                        ));
                    }
                }
            }
            for composite in schema.composite_types() {
                for (i, attribute) in composite.attributes().iter().enumerate() {
                    if self.data_type(attribute.data_type().as_str()) {
                        return Some((
                            composite.id().as_str().into(),
                            format!("attributes[{i}].dataType"),
                        ));
                    }
                }
            }
            for function in schema.functions() {
                if self.data_type(function.return_type().as_str()) {
                    return Some((function.id().as_str().into(), "returnType".into()));
                }
                for (i, arg) in function.arguments().iter().enumerate() {
                    if arg
                        .default_expression()
                        .is_some_and(|sql| self.sql(sql, scope, &[]))
                    {
                        return Some((
                            function.id().as_str().into(),
                            format!("arguments[{i}].defaultExpression"),
                        ));
                    }
                    if self.data_type(arg.data_type().as_str()) {
                        return Some((
                            function.id().as_str().into(),
                            format!("arguments[{i}].dataType"),
                        ));
                    }
                }
                if self.sql(function.source_code().as_str(), scope, &[]) {
                    return Some((function.id().as_str().into(), "sourceCode".into()));
                }
            }
            for procedure in schema.procedures() {
                for (i, arg) in procedure.arguments().iter().enumerate() {
                    if arg
                        .default_expression()
                        .is_some_and(|sql| self.sql(sql, scope, &[]))
                    {
                        return Some((
                            procedure.id().as_str().into(),
                            format!("arguments[{i}].defaultExpression"),
                        ));
                    }
                    if self.data_type(arg.data_type().as_str()) {
                        return Some((
                            procedure.id().as_str().into(),
                            format!("arguments[{i}].dataType"),
                        ));
                    }
                }
                if self.sql(procedure.source_code().as_str(), scope, &[]) {
                    return Some((procedure.id().as_str().into(), "sourceCode".into()));
                }
            }
        }
        None
    }

    /// The view/matview is renamed on its own, or the relation it
    /// structurally depends on is (schema/table/view/matview rename):
    /// a dependency reference whose target name changed cannot be
    /// safely rewritten inside the dependent's SQL body.
    fn dependent(&self, refs: &[crate::model::Reference]) -> bool {
        refs.iter().any(|r| {
            !r.external()
                && self
                    .relations
                    .get(r.qualified_name())
                    .is_some_and(|new| new != r.qualified_name())
        })
    }

    /// A dependent view/matview's own derived output column shares the
    /// pre-rename name of a column being renamed on a relation it
    /// structurally depends on. `SELECT *`, and an unaliased
    /// `SELECT <column>`, both leave the view's stored output column
    /// bearing that exact name, so a match here is precisely the case
    /// where `columns[].name` would silently drift out of sync with
    /// the real definition if the rename proceeded — even when nothing
    /// in the raw SQL text (checked separately via `sql`) literally
    /// names the column, as `*` does not. Scoped to the dependency's
    /// own renamed columns (not "this relation has any renamed column
    /// at all") so a view that reads other, unrenamed columns of the
    /// same table is unaffected.
    fn column_name_drift(&self, refs: &[crate::model::Reference], name: &str) -> bool {
        refs.iter().any(|r| {
            !r.external()
                && self
                    .incoming_columns
                    .get(r.qualified_name())
                    .is_some_and(|renamed| renamed.contains_key(name))
        })
    }

    fn data_type(&self, text: &str) -> bool {
        if let Some((old, _)) = &self.renamed_schema
            && opens_with_schema_qualifier(text, old)
        {
            return true;
        }
        if self.type_names.is_empty() {
            return false;
        }
        let Some(tokens) = identifiers(text) else {
            return true;
        };
        self.type_names
            .iter()
            .any(|(schema, name)| qualified(&tokens, schema, name))
    }

    /// A `dataType` that opens with the schema this rename targets is
    /// structured enough to retarget rather than refuse (unlike a raw SQL
    /// body: `dataType` is `format_type()` output — one type reference,
    /// never decomposed — so the schema segment can be swapped in place,
    /// per [`crate::model::DataType`]'s own doc). The leading segment is
    /// replaced and the rest of the text, the unqualified type name and any
    /// array or modifier suffix, is carried over verbatim.
    ///
    /// `None` when this is not a schema rename (a table, relation or type
    /// rename never sets [`Rename::renamed_schema`], so it keeps refusing a
    /// matching `dataType`), when `text` does not open with `old.` written
    /// with nothing between the segment and the dot, or when the new name is
    /// not [`is_bare_identifier`]: this composition only ever grafts the new
    /// name in unquoted (docs there), so a name `format_type()` would itself
    /// have to quote can only be composed correctly by quoting it — a
    /// decision this function deliberately leaves unmade — and retargeting
    /// refuses rather than writing a `dataType` `format_type()` would never
    /// produce (`docs/reference/model-files.md`'s `dataType` contract).
    pub(super) fn retarget_data_type(&self, text: &DataType) -> Option<DataType> {
        let (old, new) = self.renamed_schema.as_ref()?;
        if !is_bare_identifier(new) {
            return None;
        }
        let text = text.as_str();
        let rest = segment(text, old)?.strip_prefix('.')?;
        DataType::new(format!("{new}.{rest}")).ok()
    }

    /// Whether `text`, found in schema `scope`, mentions anything the rename
    /// changes: a renamed column, a modeled relation or routine (qualified,
    /// or bare inside its own schema), a type this rename retypes, or — in a
    /// schema rename — any object qualified by the old schema, modeled or
    /// not. Text the tokenizer cannot read is a possible mention.
    fn sql(&self, text: &str, scope: &str, columns: &[&str]) -> bool {
        let old_schema = self.renamed_schema.as_ref().map(|(old, _)| old.as_str());
        if self.sql_names.is_empty()
            && self.type_names.is_empty()
            && self.column_sql_names.is_empty()
            && columns.is_empty()
            && old_schema.is_none_or(|old| !may_name(text, old))
        {
            return false;
        }
        let Some(tokens) = identifiers(text) else {
            return true;
        };
        tokens.iter().any(|token| columns.contains(&token.as_str()))
            || self
                .column_sql_names
                .iter()
                .any(|(schema, relation, names)| {
                    (qualified(&tokens, schema, relation)
                        || (schema == scope && tokens.iter().any(|token| token == relation)))
                        && tokens.iter().any(|token| names.contains(token))
                })
            || tokens.iter().enumerate().any(|(i, token)| {
                let Some(literal) = token.strip_prefix("<literal>") else {
                    return false;
                };
                if !regclass_context(&tokens, i) {
                    return false;
                }
                let Some(names) = identifiers(literal) else {
                    return true;
                };
                old_schema.is_some_and(|old| opens_with_schema(&names, old))
                    || self.sql_names.iter().any(|(schema, name)| {
                        qualified(&names, schema, name)
                            || (schema == scope && names == [name.clone()])
                    })
            })
            || old_schema.is_some_and(|old| tokens.windows(2).any(|t| t[0] == old && t[1] == "."))
            || self.sql_names.iter().any(|(schema, name)| {
                qualified(&tokens, schema, name)
                    || (schema == scope && tokens.iter().any(|token| token == name))
            })
            || self
                .type_names
                .iter()
                .any(|(schema, name)| qualified(&tokens, schema, name))
    }
}

fn regclass_context(tokens: &[String], i: usize) -> bool {
    let call = i >= 2
        && tokens[i - 1] == "("
        && matches!(
            tokens[i - 2].as_str(),
            "nextval" | "currval" | "setval" | "to_regclass"
        );
    let tail = &tokens[i + 1..];
    let cast = i >= 2
        && tokens[i - 2..i] == ["cast", "("]
        && (tail.starts_with(&["as".into(), "regclass".into(), ")".into()])
            || tail.starts_with(&[
                "as".into(),
                "pg_catalog".into(),
                ".".into(),
                "regclass".into(),
                ")".into(),
            ]));
    call || cast
        || (tail.starts_with(&[":".into(), ":".into()])
            && (tail.get(2).is_some_and(|t| t == "regclass")
                || tail
                    .get(2..5)
                    .is_some_and(|t| t == ["pg_catalog", ".", "regclass"])))
}

/// Detect column identifiers while excluding comments and string literals.
/// Malformed SQL is conservatively treated as a possible dependency.
pub(super) fn references_column(text: &str, column: &str) -> bool {
    identifiers(text).is_none_or(|tokens| tokens.iter().any(|token| token == column))
}

/// Whether `text` (a column's `defaultExpression`) is a genuine
/// `nextval`/`currval`/`setval`/cast-to-`regclass` reference to
/// `schema.sequence` — the same [`regclass_context`] literal-context
/// check `Rename::sql`'s scan uses, reused rather than re-parsed, so a
/// sequence name that merely appears inside an unrelated literal (a
/// comment, a different default's string constant) does not match.
/// `scope` is the schema the default expression itself lives in, so an
/// unqualified `'sequence'::regclass` only matches when the sequence is
/// local to that same schema — the identical rule [`Rename::sql`]
/// applies to its own `sql_names` scope check.
///
/// Consumed by `editing::impact::cascade` (model-editing cascade
/// sequence-default requirement) to detach only a default that truly
/// names the sequence being removed — an `OWNED BY` link alone, with an
/// absent or unrelated default, leaves the column untouched. Malformed
/// SQL fails closed to "no match": unlike [`references_column`]'s
/// rename-refusal use (where "maybe a dependency" safely blocks the
/// rename), here a false positive would destructively clear a default,
/// so ambiguity must never trigger a detach.
pub(super) fn references_sequence_default(
    text: &str,
    schema: &str,
    sequence: &str,
    scope: &str,
) -> bool {
    let Some(tokens) = identifiers(text) else {
        return false;
    };
    tokens.iter().enumerate().any(|(i, token)| {
        let Some(literal) = token.strip_prefix("<literal>") else {
            return false;
        };
        if !regclass_context(&tokens, i) {
            return false;
        }
        let Some(names) = identifiers(literal) else {
            return false;
        };
        qualified(&names, schema, sequence) || (schema == scope && names == [sequence.to_owned()])
    })
}

/// Whether PostgreSQL's `format_type()` would render `name` unquoted: an
/// ASCII lowercase letter or underscore, followed by ASCII lowercase
/// letters, digits, or underscores, and not a word in [`NEEDS_QUOTING`].
/// `$` is deliberately excluded even though PostgreSQL's own identifier
/// grammar otherwise allows it unquoted after the first character:
/// confirmed live, `format_type()` quotes a schema named `abc$def`
/// (`"abc$def".status`) — `quote_identifier()`'s own safety check never
/// special-cases it. Two of its callers write a new name in unquoted, so
/// this is exactly the set of names those compositions can produce
/// correctly — still leaving unsettled *how* a name outside this set
/// should be quoted, which is deliberately not this function's job:
///
/// - [`Rename::retarget_data_type`] grafts a renamed schema into a
///   `dataType`;
/// - [`Rename::unsupported`]'s partition-key check refuses a column
///   rename whose new name a `pg_get_partkeydef()` entry would print
///   quoted, because the entry is rewritten to the bare new name.
///
/// The third, `ddl`'s ordering, spells a modeled type the way
/// `format_type()` prints it, to find that type in a `dataType`.
///
/// Deliberately not [`crate::editing::validation::validate_identifier`]'s
/// reserved-word check: that one is scoped, by its own docs, to
/// identifiers used as a table or column name and omits PostgreSQL's
/// column-name-keyword category (`C`) because *that* category does not
/// need quoting in *that* position. `format_type()`'s own
/// `quote_identifier()` is position-independent — confirmed live:
/// `CREATE SCHEMA "between"` plus a same-schema enum type round-tripped
/// through `format_type()` comes back `"between".status`, quoted, even
/// though `between` is exactly the column-name-keyword category
/// [`crate::editing::validation`]'s list omits. Reusing that narrower
/// list here would silently under-refuse this exact class of schema
/// name, reproducing the corruption this gate exists to prevent.
pub(crate) fn is_bare_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first.is_ascii_lowercase())
        && chars.all(|c| c == '_' || c.is_ascii_lowercase() || c.is_ascii_digit())
        && NEEDS_QUOTING.binary_search(&name).is_err()
}

/// Every PostgreSQL word `quote_identifier()` will not print bare —
/// `catcode <> 'U'` (every non-unreserved keyword category: reserved,
/// reserved-as-function-or-type, and column-name) — confirmed live
/// against PostgreSQL 17 (`select word from pg_get_keywords() where
/// catcode <> 'U' order by word`), the same PostgreSQL major
/// `crate::editing::validation::RESERVED_WORDS` is sourced from. Unlike
/// that list — scoped to the words a table/column name warning cares
/// about — this one is scoped to [`is_bare_identifier`]'s own,
/// position-independent question and is not reused for anything else.
/// Sorted, for [`is_bare_identifier`]'s binary search.
const NEEDS_QUOTING: &[&str] = &[
    "all",
    "analyse",
    "analyze",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "asymmetric",
    "authorization",
    "between",
    "bigint",
    "binary",
    "bit",
    "boolean",
    "both",
    "case",
    "cast",
    "char",
    "character",
    "check",
    "coalesce",
    "collate",
    "collation",
    "column",
    "concurrently",
    "constraint",
    "create",
    "cross",
    "current_catalog",
    "current_date",
    "current_role",
    "current_schema",
    "current_time",
    "current_timestamp",
    "current_user",
    "dec",
    "decimal",
    "default",
    "deferrable",
    "desc",
    "distinct",
    "do",
    "else",
    "end",
    "except",
    "exists",
    "extract",
    "false",
    "fetch",
    "float",
    "for",
    "foreign",
    "freeze",
    "from",
    "full",
    "grant",
    "greatest",
    "group",
    "grouping",
    "having",
    "ilike",
    "in",
    "initially",
    "inner",
    "inout",
    "int",
    "integer",
    "intersect",
    "interval",
    "into",
    "is",
    "isnull",
    "join",
    "json",
    "json_array",
    "json_arrayagg",
    "json_exists",
    "json_object",
    "json_objectagg",
    "json_query",
    "json_scalar",
    "json_serialize",
    "json_table",
    "json_value",
    "lateral",
    "leading",
    "least",
    "left",
    "like",
    "limit",
    "localtime",
    "localtimestamp",
    "merge_action",
    "national",
    "natural",
    "nchar",
    "none",
    "normalize",
    "not",
    "notnull",
    "null",
    "nullif",
    "numeric",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "out",
    "outer",
    "overlaps",
    "overlay",
    "placing",
    "position",
    "precision",
    "primary",
    "real",
    "references",
    "returning",
    "right",
    "row",
    "select",
    "session_user",
    "setof",
    "similar",
    "smallint",
    "some",
    "substring",
    "symmetric",
    "system_user",
    "table",
    "tablesample",
    "then",
    "time",
    "timestamp",
    "to",
    "trailing",
    "treat",
    "trim",
    "true",
    "union",
    "unique",
    "user",
    "using",
    "values",
    "varchar",
    "variadic",
    "verbose",
    "when",
    "where",
    "window",
    "with",
    "xmlattributes",
    "xmlconcat",
    "xmlelement",
    "xmlexists",
    "xmlforest",
    "xmlnamespaces",
    "xmlparse",
    "xmlpi",
    "xmlroot",
    "xmlserialize",
    "xmltable",
];

/// The text after the leading identifier of `text` when that identifier
/// names `expected`, read the way PostgreSQL reads it: a double-quoted
/// identifier verbatim (`""` is a quote), a bare one case-folded. `None`
/// when the text opens with anything else.
///
/// A dedicated, narrow reader rather than a reuse of [`identifiers`]:
/// `dataType` never carries leading whitespace, a comment, or a string
/// literal ([`crate::model::DataType`]'s own doc — `format_type()` output,
/// never decomposed), so the general SQL scan's machinery (which exists to
/// skip exactly those) does not apply here, and a qualifier — when present —
/// is always at the very start, never a later, unrelated occurrence the way
/// a token could appear mid-SQL-body. It reads no identifier past the first.
fn segment<'a>(text: &'a str, expected: &str) -> Option<&'a str> {
    if let Some(quoted) = text.strip_prefix('"') {
        let mut name = String::new();
        let mut chars = quoted.char_indices();
        while let Some((at, c)) = chars.next() {
            if c != '"' {
                name.push(c);
            } else if quoted[at + 1..].starts_with('"') {
                name.push('"');
                chars.next();
            } else {
                return (name == expected).then(|| &quoted[at + 1..]);
            }
        }
        None
    } else {
        let end = text
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(text.len());
        (end > 0 && text[..end].to_lowercase() == expected).then(|| &text[end..])
    }
}

/// Whether `text` — a `dataType` — opens with a reference qualified by
/// `schema`: the schema's leading identifier, optional whitespace, then `.`.
/// Whitespace is tolerated here, where [`Rename::retarget_data_type`] does
/// not carry it, so hand-typed spacing is refused rather than left stale.
fn opens_with_schema_qualifier(text: &str, schema: &str) -> bool {
    segment(text, schema).is_some_and(|rest| rest.trim_start().starts_with('.'))
}

/// Whether the tokens of a regclass literal open with `schema` and a dot.
fn opens_with_schema(tokens: &[String], schema: &str) -> bool {
    tokens.len() >= 2 && tokens[0] == schema && tokens[1] == "."
}

/// Whether `text` can mention a schema named `schema`, decided without
/// tokenizing it: every maximal run of `schema` between the characters the
/// tokenizer deletes (`"`, `'`, `\`) occurs in `text`, with a per-character
/// case fold applied to both. The tokenizer only lowercases characters and
/// deletes those three, so a text from which it can produce a token, or a
/// regclass literal's token, equal to `schema` contains every such run; a
/// `\` is also dropped from `text` itself, because the tokenizer drops the
/// backslash of an `E'...'` escape (`E'ut\il'` spells `util`). `ς` is folded
/// to `σ` so the choice `str::to_lowercase` makes for a final sigma never
/// separates the two sides. A schema with no such run passes every text.
///
/// A text for which this is false cannot qualify anything with `schema`, so
/// malformed text need not be refused on its account.
fn may_name(text: &str, schema: &str) -> bool {
    fn fold(text: &str) -> String {
        text.chars()
            .filter(|c| *c != '\\')
            .flat_map(char::to_lowercase)
            .map(|c| if c == 'ς' { 'σ' } else { c })
            .collect()
    }
    let text = fold(text);
    schema
        .split(['"', '\'', '\\'])
        .filter(|run| !run.is_empty())
        .all(|run| text.contains(&fold(run)))
}

fn qualified(tokens: &[String], schema: &str, name: &str) -> bool {
    tokens
        .windows(3)
        .any(|t| t[0] == schema && t[1] == "." && t[2] == name)
}

/// SQL tokens; literal contents are retained only for regclass context checks.
/// Punctuation is retained so qualification cannot bridge operators.
fn identifiers(text: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i..].starts_with(&['-', '-']) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if chars[i..].starts_with(&['/', '*']) {
            i += 2;
            let mut depth = 1;
            while i < chars.len() && depth > 0 {
                if chars[i..].starts_with(&['/', '*']) {
                    depth += 1;
                    i += 2;
                } else if chars[i..].starts_with(&['*', '/']) {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth != 0 {
                return None;
            }
            continue;
        }
        let escape = matches!(chars[i], 'e' | 'E') && chars.get(i + 1) == Some(&'\'');
        if escape {
            i += 1;
        }
        if chars[i] == '\'' {
            i += 1;
            let mut literal = String::new();
            loop {
                let c = *chars.get(i)?;
                i += 1;
                if escape && c == '\\' {
                    literal.push(*chars.get(i)?);
                    i += 1;
                } else if c == '\'' {
                    if chars.get(i) == Some(&'\'') {
                        literal.push('\'');
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    literal.push(c);
                }
            }
            tokens.push(format!("<literal>{literal}"));
            continue;
        }
        if chars[i] == '$' {
            let start = i;
            let mut end = i + 1;
            while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            if chars.get(end) == Some(&'$') {
                let delimiter = &chars[start..=end];
                i = end + 1;
                let body = i;
                while i < chars.len() && !chars[i..].starts_with(delimiter) {
                    i += 1;
                }
                if i == chars.len() {
                    return None;
                }
                tokens.push(format!(
                    "<literal>{}",
                    chars[body..i].iter().collect::<String>()
                ));
                i += delimiter.len();
                continue;
            }
        }
        if chars[i] == '"' {
            i += 1;
            let mut name = String::new();
            loop {
                let c = *chars.get(i)?;
                i += 1;
                if c == '"' {
                    if chars.get(i) == Some(&'"') {
                        name.push('"');
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    name.push(c);
                }
            }
            tokens.push(name);
        } else if chars[i].is_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$')) {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect::<String>().to_lowercase());
        } else {
            tokens.push(chars[i].to_string());
            i += 1;
        }
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regclass_literals_establish_dependencies_only_in_reference_contexts() {
        let rename = Rename {
            sql_names: vec![("sales".into(), "seq".into())],
            ..Rename::default()
        };
        for sql in [
            "nextval('sales.seq'::regclass)",
            "nextval('sales.seq')",
            "'sales.seq'::pg_catalog.regclass",
            "nextval(CAST('sales.seq' AS regclass))",
            "CAST('sales.seq' AS pg_catalog.regclass)",
        ] {
            assert!(rename.sql(sql, "sales", &[]), "{sql}");
        }
        assert!(!rename.sql("SELECT 'sales.seq'", "sales", &[]));
        assert!(!rename.sql("CAST('sales.seq' AS text)", "sales", &[]));
    }

    #[test]
    fn references_sequence_default_matches_only_genuine_regclass_reference_context() {
        for text in [
            "nextval('sales.invoice_seq'::regclass)",
            "nextval('sales.invoice_seq')",
            "CAST('sales.invoice_seq' AS pg_catalog.regclass)",
        ] {
            assert!(
                references_sequence_default(text, "sales", "invoice_seq", "sales"),
                "{text}"
            );
        }
        // Unqualified literal only resolves when the sequence's own
        // schema matches the default expression's scope.
        assert!(references_sequence_default(
            "nextval('invoice_seq'::regclass)",
            "sales",
            "invoice_seq",
            "sales",
        ));
        assert!(!references_sequence_default(
            "nextval('invoice_seq'::regclass)",
            "sales",
            "invoice_seq",
            "hr",
        ));
        // A different sequence, a non-reference context, and text that
        // merely mentions the name never match.
        assert!(!references_sequence_default(
            "nextval('sales.other_seq'::regclass)",
            "sales",
            "invoice_seq",
            "sales",
        ));
        assert!(!references_sequence_default(
            "'sales.invoice_seq'",
            "sales",
            "invoice_seq",
            "sales",
        ));
        assert!(!references_sequence_default(
            "CAST('sales.invoice_seq' AS text)",
            "sales",
            "invoice_seq",
            "sales",
        ));
        assert!(!references_sequence_default(
            "0",
            "sales",
            "invoice_seq",
            "sales",
        ));
    }

    #[test]
    fn routine_sql_detects_column_dependencies_without_catalog_edges() {
        let rename = Rename {
            incoming_columns: std::collections::BTreeMap::from([(
                "sales.orders".into(),
                std::collections::BTreeMap::from([("id".into(), "renamed".into())]),
            )]),
            column_sql_names: vec![("sales".into(), "orders".into(), vec!["id".into()])],
            ..Rename::default()
        };
        assert!(rename.sql("SELECT id FROM sales.orders", "sales", &[]));
    }

    #[test]
    fn identifiers_ignore_literals_comments_and_keep_quoted_identifier_case() {
        let rename = Rename::default();
        for sql in [
            "'id'",
            "E'id\\\' id'",
            "$$id$$",
            "$body$id$body$",
            "/* id /* id */ */ 1",
            "1 -- id",
            "identifier",
            "\"ID\"",
        ] {
            assert!(!rename.sql(sql, "sales", &["id"]), "{sql}");
        }
        for sql in ["abs(id)", "OLD.id > 0", "\"id\" > 0", "ID > 0"] {
            assert!(rename.sql(sql, "sales", &["id"]), "{sql}");
        }
    }

    #[test]
    fn modeled_type_detection_supports_quoted_names_arrays_and_modifiers() {
        let rename = Rename {
            type_names: vec![
                ("sales".into(), "status".into()),
                ("Sales.Team".into(), "Order State".into()),
            ],
            ..Rename::default()
        };
        for ty in [
            "sales.status",
            "sales.status[][]",
            "sales . status [ ]",
            "\"Sales.Team\".\"Order State\"[]",
        ] {
            assert!(rename.data_type(ty), "{ty}");
        }
        for ty in [
            "other.status[]",
            "sales.status_extra",
            "integer",
            "numeric(10, 2)",
            "\"SALES\".status",
        ] {
            assert!(!rename.data_type(ty), "{ty}");
        }
    }

    #[test]
    fn may_name_folds_case_splits_at_deleted_characters_and_drops_backslashes() {
        // Each text can produce a token equal to the schema, so it passes.
        for (text, schema) in [
            ("UTIL.f(", "util"),
            ("\"util\".f()", "util"),
            ("\"a\"\"b\".f()", "a\"b"),
            ("'a''b.seq'", "a'b"),
            ("ΣΣ.f()", "σς"),
            ("σς.f()", "σς"),
            ("σσ.f()", "σς"),
            ("ÜNÏ.f()", "ünï"),
            ("nextval(E'ut\\il.seq')", "util"),
            ("\"my util\".f()", "my util"),
            ("anything", "\""),
            ("anything", ""),
        ] {
            assert!(may_name(text, schema), "{text:?} may name {schema:?}");
        }
        // No token of these can equal the schema.
        for (text, schema) in [
            ("zzz", "util"),
            ("ut il", "util"),
            ("/* zzz", "util"),
            ("a", "a\"b"),
            ("b", "a\"b"),
            ("my  util", "my util"),
        ] {
            assert!(!may_name(text, schema), "{text:?} cannot name {schema:?}");
        }
    }

    #[test]
    fn schema_qualifier_is_read_the_way_postgresql_reads_the_leading_identifier() {
        for (text, schema, rest) in [
            ("public.citext", "public", Some(".citext")),
            ("PUBLIC.citext[]", "public", Some(".citext[]")),
            ("\"public\".citext", "public", Some(".citext")),
            ("\"a\"\"b\".t", "a\"b", Some(".t")),
            ("\"my util\".t", "my util", Some(".t")),
            ("ΣΣ.t", "σς", Some(".t")),
            ("util . t", "util", Some(" . t")),
            ("util", "util", Some("")),
            ("\"Util\".t", "util", None),
            ("Util.t", "Util", None),
            ("utilx.t", "util", None),
            ("xutil.t", "util", None),
            ("\"util.t\"", "util", None),
            ("\"util", "util", None),
            ("", "util", None),
            ("integer", "util", None),
        ] {
            assert_eq!(segment(text, schema), rest, "{text:?} / {schema:?}");
        }
        assert!(opens_with_schema_qualifier("util . t", "util"));
        assert!(opens_with_schema_qualifier("util.t[]", "util"));
        assert!(!opens_with_schema_qualifier("util", "util"));
        assert!(!opens_with_schema_qualifier("numeric(10, 2)", "numeric_x"));
        assert!(!opens_with_schema_qualifier("other.util", "util"));
    }

    #[test]
    fn bare_identifier_accepts_only_what_format_type_would_leave_unquoted() {
        for safe in ["warehouse", "_warehouse", "warehouse2", "ware_house"] {
            assert!(is_bare_identifier(safe), "{safe}");
        }
        // Driven by the independent closeout: an uppercase letter, an
        // embedded space, and a reserved word (category R/T) all force
        // `format_type()` to quote.
        for unsafe_name in ["Warehouse", "ware house", "select"] {
            assert!(!is_bare_identifier(unsafe_name), "{unsafe_name}");
        }
        // A PostgreSQL column-name keyword (category C) — omitted from
        // `crate::editing::validation::RESERVED_WORDS` on purpose for
        // that module's own, narrower question, but still quoted by
        // `format_type()` — and `$`, otherwise a legal unquoted
        // identifier character PostgreSQL's own `quote_identifier()`
        // still quotes (this function's own doc comment cites both
        // live-confirmed cases).
        for still_unsafe in ["between", "abc$def", "1warehouse", ""] {
            assert!(!is_bare_identifier(still_unsafe), "{still_unsafe:?}");
        }
    }
}
