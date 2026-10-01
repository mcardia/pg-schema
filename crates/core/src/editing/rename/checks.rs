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

    /// A qualified `dataType` naming the schema this rename targets is
    /// structured enough to retarget rather than refuse (unlike a raw SQL
    /// body: `dataType` is `format_type()` output — one type reference,
    /// never decomposed — so the schema segment can be swapped in place,
    /// per [`crate::model::DataType`]'s own doc). `None` when this is not
    /// a schema rename (`Rename::table`/relation-rename callers never set
    /// [`Rename::new_schema_name`], so a table/relation rename keeps
    /// refusing a matching `dataType` exactly as before — narrowing this
    /// to schema renames only, matching the reported regression), when
    /// `text` does not, at its very start, name one of `self.type_names`'
    /// entries — every one of which shares this same renamed schema,
    /// since `Rename::schema` is `type_names`' only populator on this
    /// path — or when `new_schema` is not [`is_bare_identifier`]: this
    /// composition only ever grafts `new_schema` in unquoted (docs
    /// there), so a name `format_type()` would itself have to quote
    /// (an uppercase letter, a space, a reserved word, …) can only be
    /// composed correctly by quoting it — a decision this function
    /// deliberately leaves unmade — so retargeting refuses rather than
    /// writing a `dataType` `format_type()` would never produce
    /// (`docs/reference/model-files.md`'s `dataType` contract).
    pub(super) fn retarget_data_type(&self, text: &DataType) -> Option<DataType> {
        let new_schema = self.new_schema_name.as_deref()?;
        if !is_bare_identifier(new_schema) {
            return None;
        }
        let text = text.as_str();
        self.type_names.iter().find_map(|(schema, name)| {
            let name_start = qualified_type_name_start(text, schema, name)?;
            DataType::new(format!("{new_schema}.{}", &text[name_start..])).ok()
        })
    }

    fn sql(&self, text: &str, scope: &str, columns: &[&str]) -> bool {
        if self.sql_names.is_empty()
            && self.type_names.is_empty()
            && self.column_sql_names.is_empty()
            && columns.is_empty()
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
                self.sql_names.iter().any(|(schema, name)| {
                    qualified(&names, schema, name) || (schema == scope && names == [name.clone()])
                })
            })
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
/// special-cases it. It has two callers, and each writes a new name in
/// unquoted, so this is exactly the set of names those compositions can
/// produce correctly — still leaving unsettled *how* a name outside this
/// set should be quoted, which is deliberately not this function's job:
///
/// - [`Rename::retarget_data_type`] grafts a renamed schema into a
///   `dataType`;
/// - [`Rename::unsupported`]'s partition-key check refuses a column
///   rename whose new name a `pg_get_partkeydef()` entry would print
///   quoted, because the entry is rewritten to the bare new name.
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
fn is_bare_identifier(name: &str) -> bool {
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

/// The byte offset in `text` — a `dataType` field — where the unqualified
/// type name begins, when `text` opens with a qualified reference to
/// exactly `schema.name` (either segment bare or double-quoted, the same
/// two identifier forms [`identifiers`]/[`qualified`] recognize). `None`
/// when `text` does not open with that reference.
///
/// A dedicated, narrow parser rather than a reuse of [`identifiers`]:
/// `dataType` never carries leading whitespace, a comment, or a string
/// literal ([`crate::model::DataType`]'s own doc — `format_type()`
/// output, never decomposed), so the general SQL scan's machinery (which
/// exists to skip exactly those) does not apply here, and the qualified
/// reference — when present — is always at the very start (never a
/// later, unrelated occurrence the way a token could appear mid-SQL-body).
/// Returning only the name's start, not a matched span, is deliberate:
/// [`Rename::retarget_data_type`] grafts the renamed schema onto
/// `&text[start..]` verbatim, which already carries the unqualified name
/// exactly as written through to any trailing array-bracket suffix — only
/// the schema segment is ever renamed.
fn qualified_type_name_start(text: &str, schema: &str, name: &str) -> Option<usize> {
    fn segment<'a>(text: &'a str, expected: &str) -> Option<&'a str> {
        if let Some(rest) = text.strip_prefix('"') {
            let (quoted, rest) = rest.split_once('"')?;
            (quoted == expected).then_some(rest)
        } else {
            let rest = text.strip_prefix(expected)?;
            let extends_the_identifier = rest
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$');
            (!extends_the_identifier).then_some(rest)
        }
    }
    let after_schema = segment(text, schema)?;
    let after_dot = after_schema.strip_prefix('.')?;
    segment(after_dot, name)?;
    Some(text.len() - after_dot.len())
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
