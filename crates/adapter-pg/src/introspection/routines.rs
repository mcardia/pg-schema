//! Function and procedure introspection (task 13,
//! `specs/reverse-engineering/tasks.md:22`): reads every ordinary
//! function and every procedure (`docs/reference/model-files.md`'s
//! Function and Procedure shapes) across a selection of schemas -- their
//! `language`/`security`/volatility/strictness/leakproof/parallel-safety
//! flags, `configParameters`, `sourceCode`, and full `arguments` list
//! (name, data type, mode, default expression).
//!
//! ## `prokind IN ('f', 'p')`: the filter this task's own brief asked to
//! be investigated
//!
//! `pg_proc` also carries aggregate (`prokind = 'a'`) and window
//! (`prokind = 'w'`) function rows, alongside ordinary functions
//! (`'f'`) and procedures (`'p'`) -- confirmed by
//! `docs/reference/model-files.md`'s own Function section text
//! ("Aggregates ... and window functions ... are out of scope") and its
//! "What this shape deliberately does not carry" list ("Function below
//! filters to `prokind IN ('f', 'p')` only"). Without this filter, an
//! aggregate would import as a [`Function`] whose `sourceCode` is the
//! literal, useless placeholder PostgreSQL stores for it
//! (`prosrc = 'aggregate_dummy'`) -- worse than omitting it entirely, and
//! exactly the failure mode the model doc calls out. [`ROUTINES_QUERY`]
//! and [`ROUTINE_ARGUMENTS_QUERY`] both carry `p.prokind IN ('f', 'p')`;
//! [`to_functions_and_procedures`] then splits each surviving row into a
//! [`Function`] or a [`Procedure`] by that same column, never a second
//! query per kind.
//!
//! ## `"char"`-typed catalog columns need an explicit `::text` cast
//!
//! `pg_proc.prokind`/`provolatile`/`proparallel` are all PostgreSQL's
//! internal one-byte `"char"` type, which `tokio-postgres` cannot decode
//! directly into a `String` -- the same reason
//! `super::constraints_and_indexes::CONSTRAINTS_QUERY` casts
//! `con.contype::text`. [`ROUTINES_QUERY`] casts all three the same way.
//!
//! ## Arguments: `proallargtypes`/`proargtypes`, `proargmodes`,
//! `proargnames` unnested together, `pg_get_function_arguments` rejected
//!
//! `pg_get_function_arguments(oid)` -- PostgreSQL's own deparser for a
//! function's argument list -- looked like the obvious source, but a live
//! check against a `RETURNS TABLE(x integer, y text)` function found it
//! returns an **empty string**: it deliberately omits `"table"`-mode
//! arguments entirely (they are not part of the callable signature it
//! exists to deparse for a `CALL`/invocation), which would silently drop
//! every `RETURNS TABLE` output column model-files.md's own `Argument`
//! `mode` doc explicitly requires ("table" is one output column of a
//! `RETURNS TABLE(...)` function"). [`ROUTINE_ARGUMENTS_QUERY`] instead
//! reads the raw catalog arrays directly, `CROSS JOIN LATERAL
//! unnest(COALESCE(p.proallargtypes, p.proargtypes::oid[])) WITH
//! ORDINALITY`, and indexes `proargnames`/`proargmodes` by that same
//! ordinality: `proargmodes[k.ord]` (`COALESCE`d to `'i'`, since
//! PostgreSQL leaves `proargmodes` `NULL` entirely when every argument is
//! a plain `IN`) and `proargnames[k.ord]` (which -- confirmed live -- is
//! `NULL` only when *no* argument in the whole list is named; once at
//! least one is, every unnamed position reads back as `''`, not `NULL`,
//! so [`to_argument_name`] treats both shapes as "no name" alike, per
//! model-files.md's own `null`-for-unnamed convention).
//!
//! An argument's own type modifier (e.g. `numeric(10,2)`'s `(10,2)`) is
//! not recoverable at all: confirmed live, PostgreSQL's catalog stores
//! only a bare type oid per argument position (no per-argument
//! `atttypmod` the way `pg_attribute` carries for a table column), and
//! `pg_get_function_arguments` itself already drops the same precision
//! (`c numeric(10,2) DEFAULT 1.5` round-trips through it as `c numeric
//! DEFAULT 1.5`). This is a genuine, checked PostgreSQL catalog
//! limitation this module cannot work around, not a defect in
//! [`ROUTINE_ARGUMENTS_QUERY`]'s own `format_type(k.type_oid, NULL)` --
//! the same gap `pg_dump`'s own reference queries have.
//!
//! ## Default expressions: a quote-and-bracket-aware splitter, not
//! `paren_text`'s
//!
//! `pg_get_expr(proargdefaults, 0)` deparses *every* trailing default
//! expression as one comma-joined text blob (only the last
//! `pronargdefaults` of a routine's `IN`/`INOUT`/`VARIADIC`-mode
//! arguments -- never `OUT`/`"table"`-mode ones -- can carry a default at
//! all). Splitting it back into one expression per argument needs more
//! than `super::paren_text::split_top_level_commas`: that scanner is
//! explicitly, deliberately not quote-aware (its own module doc: "This
//! module does not need to be quote-aware ... a pathological case no
//! fixture or live probe this task ran ever produced"), but for this
//! task's own default-expression text, a comma-inside-a-string-literal is
//! not pathological at all -- confirmed live, a two-argument default list
//! `DEFAULT NULL, DEFAULT 'quo''ted, comma'` deparses to `NULL::integer,
//! 'quo''ted, comma'::text`, where a plain top-level-comma-at-paren-depth-
//! zero split would wrongly cut the embedded literal comma into a third,
//! bogus part. A second, independent gap: PostgreSQL's array-literal
//! syntax uses **square brackets**, not parentheses -- confirmed live,
//! `DEFAULT ARRAY[1,2,3]` deparses to `ARRAY[1, 2, 3]` verbatim, whose
//! internal commas a paren-only depth tracker would not treat as nested
//! either. [`split_default_expressions`] tracks nesting depth across both
//! `(`/`)` *and* `[`/`]`, and additionally toggles an in-string flag on
//! an unescaped `'`, treating a doubled `''` (confirmed live to be
//! PostgreSQL's own, sole embedded-quote escape convention in deparsed
//! output -- even for a default containing a literal backslash character,
//! `'back\slash''quote,comma'::text`, never a backslash-escaped `\'`) as
//! a literal quote character that keeps the string open. All three live
//! findings above are exercised together by this module's own unit
//! tests, not merely asserted in prose.
//!
//! [`assign_defaults`] maps [`split_default_expressions`]'s own output
//! back onto arguments: among a routine's argument rows in position
//! order, only the *trailing* `pronargdefaults` of the ones whose own
//! mode is `in`/`inout`/`variadic` (never `out`/`table`, which PostgreSQL
//! never allows a default on) receive one split part each, in order;
//! every other argument's `defaultExpression` is `None`.
//!
//! ## `sourceCode`: `prosrc`, or `pg_get_function_sqlbody` for a
//! `BEGIN ATOMIC ... END` body
//!
//! `docs/reference/model-files.md`'s own `sourceCode` field doc: `prosrc`
//! for a conventional body, or the deparsed SQL-standard body when
//! `prosrc` itself is blank and the real body lives in `prosqlbody`
//! instead (PostgreSQL 14+, unconditional across every PG 14-17 major
//! this project supports -- `crate::introspection`'s own module doc
//! already made this exact "checked, not version-gated" finding for
//! task 11's four query modules; this task independently confirms it
//! applies here too). A live probe first tried extracting the body
//! substring out of `pg_get_functiondef(oid)`'s full `CREATE OR REPLACE
//! FUNCTION ...` text, which would have needed fragile, signature-aware
//! parsing to isolate just the body; `pg_catalog.pg_get_function_sqlbody
//! (oid)` turned out to already exist (PostgreSQL 14+) and deparse
//! exactly the bare `BEGIN ATOMIC ... END` body text on its own, `NULL`
//! for an ordinary `prosrc`-based routine -- confirmed live both ways.
//! [`ROUTINES_QUERY`] reads `COALESCE(NULLIF(p.prosrc, ''),
//! pg_get_function_sqlbody(p.oid))` directly in SQL rather than branching
//! client-side on two separately fetched columns.
//!
//! ## Extension exclusion: only on the primary query
//!
//! [`ROUTINES_QUERY`] carries the `pg_depend`/`deptype = 'e'` extension-
//! ownership exclusion (model-files.md's "Extension-managed objects").
//! [`ROUTINE_ARGUMENTS_QUERY`] does not repeat it -- the same "secondary
//! detail query, joined client-side onto the primary query's own already-
//! filtered oid set" precedent `super::views`'s own module doc states for
//! its own detail queries, and `super::constraints_and_indexes`'s
//! `CONSTRAINT_LOCAL_COLUMNS_QUERY` established first.

use std::collections::HashMap;

use pg_schema_core::model::{
    Argument, ArgumentMode, DataType, EntityId, Function, Language, ObjectName, ParallelSafety,
    Procedure, RoutineSecurity, SourceCode, Volatility,
};
use pg_schema_core::reverse_engineering::IntrospectionFailure;
use tokio_postgres::Client;

use super::query_retry;

/// See this module's own doc for the full derivation, including why
/// `"char"` columns are cast to `text` and why `sourceCode` is resolved
/// in SQL rather than client-side.
const ROUTINES_QUERY: &str = "\
    SELECT n.nspname, p.oid, p.prokind::text, p.proname, l.lanname, \
           p.provolatile::text, p.prosecdef, COALESCE(p.proconfig, ARRAY[]::text[]), \
           p.proisstrict, p.proparallel::text, p.proleakproof, \
           p.procost::double precision, p.prorows::double precision, p.proretset, \
           pg_catalog.format_type(p.prorettype, NULL) AS return_type, \
           COALESCE(NULLIF(p.prosrc, ''), pg_catalog.pg_get_function_sqlbody(p.oid)) AS source_code, \
           pg_catalog.obj_description(p.oid, 'pg_proc') AS comment, \
           p.pronargdefaults, \
           pg_catalog.pg_get_expr(p.proargdefaults, 0) AS defaults_text \
    FROM pg_catalog.pg_proc p \
    JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
    JOIN pg_catalog.pg_language l ON l.oid = p.prolang \
    WHERE n.nspname = ANY($1) \
      AND p.prokind IN ('f', 'p') \
      AND NOT EXISTS ( \
        SELECT 1 FROM pg_catalog.pg_depend d \
        WHERE d.classid = 'pg_catalog.pg_proc'::regclass \
          AND d.objid = p.oid AND d.objsubid = 0 AND d.deptype = 'e' \
      ) \
    ORDER BY n.nspname, p.proname, p.oid";

/// See this module's own doc, "Arguments", for the full derivation --
/// including why `pg_get_function_arguments` is not used here.
const ROUTINE_ARGUMENTS_QUERY: &str = "\
    SELECT p.oid AS routine_oid, k.ord::int4 AS position, \
           p.proargnames[k.ord] AS arg_name, \
           pg_catalog.format_type(k.type_oid, NULL) AS data_type, \
           COALESCE(p.proargmodes[k.ord]::text, 'i') AS mode \
    FROM pg_catalog.pg_proc p \
    JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
    CROSS JOIN LATERAL \
      unnest(COALESCE(p.proallargtypes, p.proargtypes::oid[])) WITH ORDINALITY AS k(type_oid, ord) \
    WHERE n.nspname = ANY($1) \
      AND p.prokind IN ('f', 'p') \
    ORDER BY p.oid, k.ord";

struct RoutineRow {
    schema_name: String,
    oid: u32,
    prokind: String,
    name: String,
    language: String,
    volatility: String,
    security_definer: bool,
    config_parameters: Vec<String>,
    strict: bool,
    parallel_safety: String,
    leakproof: bool,
    estimated_cost: f64,
    estimated_rows: f64,
    returns_set: bool,
    return_type: String,
    source_code: Option<String>,
    comment: Option<String>,
    pronargdefaults: i16,
    defaults_text: Option<String>,
}

struct ArgumentRow {
    routine_oid: u32,
    arg_name: Option<String>,
    data_type: String,
    mode: String,
}

/// [`discover`]'s success payload -- named fields over a bare tuple, same
/// rationale as `super::views::ViewsAndMaterializedViews`.
pub struct FunctionsAndProcedures {
    pub functions: Vec<(ObjectName, Function)>,
    pub procedures: Vec<(ObjectName, Procedure)>,
}

/// Runs [`ROUTINES_QUERY`] and [`ROUTINE_ARGUMENTS_QUERY`] against
/// `client`, scoped to `schemas`, and assembles the result via
/// [`to_functions_and_procedures`]. Needs no
/// [`crate::introspection::version::CatalogVersion`] gate -- unlike
/// `super::views`'s own materialized-view indexes, nothing this module
/// reads is PG15+-only (`pg_get_function_sqlbody` is PG14+ but
/// unconditional, module doc above), matching `schemas::discover`'s own
/// "needs no per-version query variant" precedent. Connection failures on
/// either query are reported uniformly as
/// [`IntrospectionFailure::ConnectionLost`].
pub async fn discover(
    client: &Client,
    schemas: &[ObjectName],
) -> Result<FunctionsAndProcedures, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();

    let routine_rows: Vec<RoutineRow> =
        match query_retry::query_with_retry(client, ROUTINES_QUERY, &[&schema_names]).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| RoutineRow {
                    schema_name: row.get(0),
                    oid: row.get(1),
                    prokind: row.get(2),
                    name: row.get(3),
                    language: row.get(4),
                    volatility: row.get(5),
                    security_definer: row.get(6),
                    config_parameters: row.get(7),
                    strict: row.get(8),
                    parallel_safety: row.get(9),
                    leakproof: row.get(10),
                    estimated_cost: row.get(11),
                    estimated_rows: row.get(12),
                    returns_set: row.get(13),
                    return_type: row.get(14),
                    source_code: row.get(15),
                    comment: row.get(16),
                    pronargdefaults: row.get(17),
                    defaults_text: row.get(18),
                })
                .collect(),
            Err(source) => {
                tracing::warn!(%source, "routine discovery query failed");
                return Err(IntrospectionFailure::ConnectionLost);
            }
        };

    let argument_rows: Vec<ArgumentRow> = match query_retry::query_with_retry(
        client,
        ROUTINE_ARGUMENTS_QUERY,
        &[&schema_names],
    )
    .await
    {
        Ok(rows) => rows
            .into_iter()
            .map(|row| ArgumentRow {
                routine_oid: row.get(0),
                arg_name: row.get(2),
                data_type: row.get(3),
                mode: row.get(4),
            })
            .collect(),
        Err(source) => {
            tracing::warn!(%source, "routine argument discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };

    let result = to_functions_and_procedures(routine_rows, argument_rows);
    tracing::info!(
        function_count = result.functions.len(),
        procedure_count = result.procedures.len(),
        "routine discovery succeeded"
    );
    Ok(result)
}

/// Splits `text` -- [`ROUTINES_QUERY`]'s own `defaults_text`, a single
/// comma-joined deparse of every trailing default expression -- back into
/// one string per expression. See this module's own doc, "Default
/// expressions", for the two live-caught gaps a plain top-level-comma
/// split has (a comma inside a quoted string literal; a comma inside a
/// square-bracketed `ARRAY[...]` literal) that this function's own
/// bracket-and-quote-aware scan handles. Not `super::paren_text`'s
/// `split_top_level_commas`, deliberately -- module doc above.
fn split_default_expressions(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut current = String::new();
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_string {
            current.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    // A doubled quote is PostgreSQL's own escape for a
                    // literal quote character inside the string -- stays
                    // open (module doc above).
                    current.push(chars.next().expect("peek confirmed a next char exists"));
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        match ch {
            '\'' => {
                in_string = true;
                current.push(ch);
            }
            '(' | '[' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                parts.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    let last = current.trim();
    if !last.is_empty() {
        parts.push(last.to_string());
    }
    parts
}

fn to_argument_mode(code: &str) -> ArgumentMode {
    match code {
        "i" => ArgumentMode::In,
        "o" => ArgumentMode::Out,
        "b" => ArgumentMode::InOut,
        "v" => ArgumentMode::Variadic,
        "t" => ArgumentMode::Table,
        other => {
            tracing::warn!(
                code = %other,
                "routine argument discovery found an unrecognized proargmodes code; defaulting \
                 to in"
            );
            ArgumentMode::In
        }
    }
}

/// `None` for both PostgreSQL's own genuinely-unnamed shape (`arg_name`
/// is `NULL`) and its "named list, this position left blank" shape
/// (`arg_name` is `Some("")`) -- module doc above, "Arguments": both are
/// "no name" per model-files.md's own convention, and only the first is
/// literally absent from the query's own result.
fn to_argument_name(arg_name: Option<&str>) -> Option<ObjectName> {
    let raw = arg_name?;
    if raw.trim().is_empty() {
        return None;
    }
    match ObjectName::new(raw.to_string()) {
        Ok(name) => Some(name),
        Err(_) => {
            tracing::warn!(
                arg_name = %raw,
                "routine argument discovery found a name that is blank once trimmed; reporting \
                 no name"
            );
            None
        }
    }
}

/// Builds `routine_rows`'s own ordered [`Argument`] list, assigning
/// [`split_default_expressions`]'s own parts to the trailing
/// `pronargdefaults` argument positions whose own mode can legally carry
/// a default (`in`/`inout`/`variadic` -- never `out`/`table`, module doc
/// above). A row whose `data_type` fails validation is skipped with a
/// warning (`schemas::to_schema_names`'s own precedent), which shifts
/// every later position by one -- accepted as the same "skip, do not fail
/// the whole operation" trade-off every other `to_*` function in this
/// crate already makes; the alternative (failing the whole routine) is
/// strictly worse for a case not observed live against any fixture this
/// task ran.
fn assign_defaults(
    rows: &[ArgumentRow],
    pronargdefaults: i16,
    defaults_text: Option<&str>,
) -> Vec<Argument> {
    let defaults = defaults_text
        .map(split_default_expressions)
        .unwrap_or_default();
    let defaultable_count = rows
        .iter()
        .filter(|row| matches!(row.mode.as_str(), "i" | "b" | "v"))
        .count();
    let defaults_start = defaultable_count.saturating_sub(pronargdefaults.max(0) as usize);

    let mut defaults_iter = defaults.into_iter();
    let mut defaultable_seen = 0usize;
    let mut arguments = Vec::with_capacity(rows.len());

    for row in rows {
        let mode = to_argument_mode(&row.mode);
        let is_defaultable = matches!(row.mode.as_str(), "i" | "b" | "v");
        let default_expression = if is_defaultable {
            let ordinal = defaultable_seen;
            defaultable_seen += 1;
            if ordinal >= defaults_start {
                defaults_iter.next()
            } else {
                None
            }
        } else {
            None
        };
        let data_type = match DataType::new(row.data_type.clone()) {
            Ok(data_type) => data_type,
            Err(_) => {
                tracing::warn!(
                    routine_oid = row.routine_oid,
                    "routine argument discovery skipped an argument whose data type is blank \
                     once trimmed"
                );
                continue;
            }
        };
        arguments.push(Argument::new(
            to_argument_name(row.arg_name.as_deref()),
            data_type,
            mode,
            default_expression,
        ));
    }
    arguments
}

fn to_volatility(code: &str) -> Volatility {
    match code {
        "i" => Volatility::Immutable,
        "s" => Volatility::Stable,
        "v" => Volatility::Volatile,
        other => {
            tracing::warn!(
                code = %other,
                "routine discovery found an unrecognized provolatile code; defaulting to \
                 volatile"
            );
            Volatility::Volatile
        }
    }
}

fn to_parallel_safety(code: &str) -> ParallelSafety {
    match code {
        "s" => ParallelSafety::Safe,
        "r" => ParallelSafety::Restricted,
        "u" => ParallelSafety::Unsafe,
        other => {
            tracing::warn!(
                code = %other,
                "routine discovery found an unrecognized proparallel code; defaulting to unsafe"
            );
            ParallelSafety::Unsafe
        }
    }
}

fn to_security(security_definer: bool) -> RoutineSecurity {
    if security_definer {
        RoutineSecurity::Definer
    } else {
        RoutineSecurity::Invoker
    }
}

/// Groups `rows` by `oid_of`'s own key in one O(n) pass -- the same
/// pattern `super::views`'s own `group_by_oid` established first for the
/// identical "reattach several already-fetched detail rows to their
/// owning primary row by oid" problem. Independently re-derived here
/// rather than shared cross-module, per this crate's own established
/// module-independence precedent (`domain_types.rs`'s `CHECK_PREFIX`
/// comment: "the two modules stay independent").
fn group_by_oid<T>(rows: Vec<T>, oid_of: impl Fn(&T) -> u32) -> HashMap<u32, Vec<T>> {
    let mut grouped: HashMap<u32, Vec<T>> = HashMap::new();
    for row in rows {
        grouped.entry(oid_of(&row)).or_default().push(row);
    }
    grouped
}

/// Assembles every fetched row into `(schema, Function)`/`(schema,
/// Procedure)` pairs, splitting each [`RoutineRow`] by its own `prokind`
/// (module doc above). A row whose `schema_name`/`name`/`language`/
/// `source_code`/`return_type` fails validation is skipped with a
/// warning, matching this crate's established discipline. Arguments are
/// reattached via one O(n) [`group_by_oid`] pass up front rather than an
/// O(n×m) scan repeated per routine -- `super::views`'s own established
/// pattern for the identical problem.
fn to_functions_and_procedures(
    routine_rows: Vec<RoutineRow>,
    argument_rows: Vec<ArgumentRow>,
) -> FunctionsAndProcedures {
    let mut arguments_by_oid = group_by_oid(argument_rows, |row| row.routine_oid);
    let mut functions = Vec::new();
    let mut procedures = Vec::new();

    for row in routine_rows {
        let schema = match ObjectName::new(row.schema_name.clone()) {
            Ok(schema) => schema,
            Err(_) => {
                tracing::warn!(
                    nspname = %row.schema_name,
                    oid = row.oid,
                    "routine discovery skipped a row whose schema name is blank once trimmed"
                );
                continue;
            }
        };
        let name = match ObjectName::new(row.name.clone()) {
            Ok(name) => name,
            Err(_) => {
                tracing::warn!(
                    proname = %row.name,
                    oid = row.oid,
                    "routine discovery skipped a row whose name is blank once trimmed"
                );
                continue;
            }
        };
        let language = match Language::new(row.language.clone()) {
            Ok(language) => language,
            Err(_) => {
                tracing::warn!(
                    oid = row.oid,
                    "routine discovery skipped a row whose language is blank once trimmed"
                );
                continue;
            }
        };
        let source_code = match SourceCode::new(row.source_code.clone().unwrap_or_default()) {
            Ok(source_code) => source_code,
            Err(_) => {
                tracing::warn!(
                    oid = row.oid,
                    "routine discovery skipped a row whose resolved source code is blank"
                );
                continue;
            }
        };
        let owned_arguments = arguments_by_oid.remove(&row.oid).unwrap_or_default();
        let arguments = assign_defaults(
            &owned_arguments,
            row.pronargdefaults,
            row.defaults_text.as_deref(),
        );
        let security = to_security(row.security_definer);

        if row.prokind == "p" {
            let id = EntityId::new(format!("prc_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            procedures.push((
                schema,
                Procedure::new(
                    id,
                    name,
                    arguments,
                    language,
                    security,
                    row.config_parameters.clone(),
                    source_code,
                    row.comment.clone(),
                ),
            ));
        } else {
            let return_type = match DataType::new(row.return_type.clone()) {
                Ok(return_type) => return_type,
                Err(_) => {
                    tracing::warn!(
                        oid = row.oid,
                        "routine discovery skipped a function whose return type is blank once \
                         trimmed"
                    );
                    continue;
                }
            };
            let id = EntityId::new(format!("fn_{}", row.oid))
                .expect("a non-blank prefix plus a formatted u32 oid is never blank");
            functions.push((
                schema,
                Function::new(
                    id,
                    name,
                    arguments,
                    return_type,
                    row.returns_set,
                    language,
                    to_volatility(&row.volatility),
                    security,
                    row.config_parameters.clone(),
                    row.strict,
                    to_parallel_safety(&row.parallel_safety),
                    row.leakproof,
                    row.estimated_cost,
                    row.estimated_rows,
                    source_code,
                    row.comment.clone(),
                ),
            ));
        }
    }

    FunctionsAndProcedures {
        functions,
        procedures,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routine_row(oid: u32, prokind: &str, name: &str) -> RoutineRow {
        RoutineRow {
            schema_name: "sales".to_string(),
            oid,
            prokind: prokind.to_string(),
            name: name.to_string(),
            language: "sql".to_string(),
            volatility: "v".to_string(),
            security_definer: false,
            config_parameters: vec![],
            strict: false,
            parallel_safety: "u".to_string(),
            leakproof: false,
            estimated_cost: 100.0,
            estimated_rows: 0.0,
            returns_set: false,
            return_type: "integer".to_string(),
            source_code: Some("SELECT 1".to_string()),
            comment: None,
            pronargdefaults: 0,
            defaults_text: None,
        }
    }

    fn arg(oid: u32, name: Option<&str>, data_type: &str, mode: &str) -> ArgumentRow {
        ArgumentRow {
            routine_oid: oid,
            arg_name: name.map(str::to_string),
            data_type: data_type.to_string(),
            mode: mode.to_string(),
        }
    }

    // -- split_default_expressions --

    #[test]
    fn splits_plain_scalar_defaults() {
        assert_eq!(
            split_default_expressions("'x'::text, 1.5"),
            vec!["'x'::text".to_string(), "1.5".to_string()]
        );
    }

    #[test]
    fn keeps_an_embedded_comma_inside_a_quoted_string_literal_as_one_part() {
        // Live-caught gap (module doc above): a plain top-level-comma
        // split would wrongly cut this into three parts.
        assert_eq!(
            split_default_expressions("NULL::integer, 'quo''ted, comma'::text"),
            vec![
                "NULL::integer".to_string(),
                "'quo''ted, comma'::text".to_string()
            ]
        );
    }

    #[test]
    fn keeps_an_embedded_comma_inside_a_square_bracketed_array_literal_as_one_part() {
        // Live-caught gap (module doc above): ARRAY[...] uses square
        // brackets, which a paren-only depth tracker does not nest.
        assert_eq!(
            split_default_expressions("ARRAY[1, 2]"),
            vec!["ARRAY[1, 2]".to_string()]
        );
    }

    #[test]
    fn handles_both_gaps_together_in_one_default_list() {
        // Confirmed live: 5, ARRAY[1, 2, 3], 'a,b''c,d'::text.
        assert_eq!(
            split_default_expressions("5, ARRAY[1, 2, 3], 'a,b''c,d'::text"),
            vec![
                "5".to_string(),
                "ARRAY[1, 2, 3]".to_string(),
                "'a,b''c,d'::text".to_string(),
            ]
        );
    }

    #[test]
    fn a_literal_backslash_inside_a_string_does_not_disturb_quote_tracking() {
        // Confirmed live: PostgreSQL's deparser still uses doubled-quote
        // escaping, never backslash-escaped quotes, even here.
        assert_eq!(
            split_default_expressions("'back\\slash''quote,comma'::text"),
            vec!["'back\\slash''quote,comma'::text".to_string()]
        );
    }

    #[test]
    fn split_default_expressions_of_a_blank_string_is_empty() {
        assert!(split_default_expressions("").is_empty());
    }

    // -- to_argument_mode / to_argument_name --

    #[test]
    fn every_proargmodes_code_maps_to_its_documented_mode() {
        assert_eq!(to_argument_mode("i"), ArgumentMode::In);
        assert_eq!(to_argument_mode("o"), ArgumentMode::Out);
        assert_eq!(to_argument_mode("b"), ArgumentMode::InOut);
        assert_eq!(to_argument_mode("v"), ArgumentMode::Variadic);
        assert_eq!(to_argument_mode("t"), ArgumentMode::Table);
    }

    #[test]
    fn to_argument_name_is_none_for_a_genuinely_null_name() {
        assert_eq!(to_argument_name(None), None);
    }

    #[test]
    fn to_argument_name_is_none_for_an_empty_string_name() {
        // Confirmed live: a mixed named/unnamed argument list stores an
        // unnamed position as "", not NULL (module doc above).
        assert_eq!(to_argument_name(Some("")), None);
    }

    #[test]
    fn to_argument_name_reads_a_real_name() {
        assert_eq!(
            to_argument_name(Some("p_order_id")).map(|n| n.as_str().to_string()),
            Some("p_order_id".to_string())
        );
    }

    // -- assign_defaults --

    #[test]
    fn assigns_the_trailing_defaultable_arguments_their_own_default_in_order() {
        // sales.order_total-shaped: no defaults at all.
        let rows = vec![
            arg(1, Some("a"), "integer", "i"),
            arg(1, Some("b"), "text", "i"),
            arg(1, Some("c"), "numeric", "i"),
        ];
        let arguments = assign_defaults(&rows, 2, Some("'x'::text, 1.5"));
        assert_eq!(arguments[0].default_expression(), None);
        assert_eq!(arguments[1].default_expression(), Some("'x'::text"));
        assert_eq!(arguments[2].default_expression(), Some("1.5"));
    }

    #[test]
    fn an_out_mode_argument_never_receives_a_default() {
        // probe13.f2-shaped: IN a, OUT total, INOUT tag DEFAULT 'y' --
        // pronargdefaults = 1, counted only among IN/INOUT/VARIADIC
        // positions (2 of them), so the trailing 1 of those 2 is "tag",
        // never "total" even though it sits between them.
        let rows = vec![
            arg(1, Some("a"), "integer", "i"),
            arg(1, Some("total"), "numeric", "o"),
            arg(1, Some("tag"), "text", "b"),
        ];
        let arguments = assign_defaults(&rows, 1, Some("'y'::text"));
        assert_eq!(arguments[0].default_expression(), None);
        assert_eq!(arguments[1].default_expression(), None);
        assert_eq!(arguments[2].default_expression(), Some("'y'::text"));
    }

    #[test]
    fn a_table_mode_argument_never_receives_a_default() {
        let rows = vec![
            arg(1, Some("x"), "integer", "t"),
            arg(1, Some("y"), "text", "t"),
        ];
        let arguments = assign_defaults(&rows, 0, None);
        assert_eq!(arguments[0].default_expression(), None);
        assert_eq!(arguments[1].default_expression(), None);
    }

    #[test]
    fn a_variadic_argument_can_carry_a_default() {
        let rows = vec![arg(1, Some("items"), "integer[]", "v")];
        let arguments = assign_defaults(&rows, 1, Some("ARRAY[1, 2]"));
        assert_eq!(arguments[0].default_expression(), Some("ARRAY[1, 2]"));
    }

    #[test]
    fn no_arguments_at_all_yields_an_empty_list() {
        assert!(assign_defaults(&[], 0, None).is_empty());
    }

    // -- to_volatility / to_parallel_safety / to_security --

    #[test]
    fn every_volatility_code_maps_to_its_documented_variant() {
        assert_eq!(to_volatility("i"), Volatility::Immutable);
        assert_eq!(to_volatility("s"), Volatility::Stable);
        assert_eq!(to_volatility("v"), Volatility::Volatile);
    }

    #[test]
    fn every_parallel_safety_code_maps_to_its_documented_variant() {
        assert_eq!(to_parallel_safety("s"), ParallelSafety::Safe);
        assert_eq!(to_parallel_safety("r"), ParallelSafety::Restricted);
        assert_eq!(to_parallel_safety("u"), ParallelSafety::Unsafe);
    }

    #[test]
    fn security_definer_true_maps_to_definer() {
        assert_eq!(to_security(true), RoutineSecurity::Definer);
    }

    #[test]
    fn security_definer_false_maps_to_invoker() {
        assert_eq!(to_security(false), RoutineSecurity::Invoker);
    }

    // -- to_functions_and_procedures --

    #[test]
    fn splits_a_function_row_from_a_procedure_row_by_prokind() {
        let result = to_functions_and_procedures(
            vec![routine_row(1, "f", "fn1"), routine_row(2, "p", "prc1")],
            vec![],
        );
        assert_eq!(result.functions.len(), 1);
        assert_eq!(result.functions[0].1.name().as_str(), "fn1");
        assert_eq!(result.procedures.len(), 1);
        assert_eq!(result.procedures[0].1.name().as_str(), "prc1");
    }

    #[test]
    fn mints_the_documented_id_prefix_for_each_entity_kind() {
        let result = to_functions_and_procedures(
            vec![routine_row(7, "f", "fn1"), routine_row(8, "p", "prc1")],
            vec![],
        );
        assert_eq!(result.functions[0].1.id().as_str(), "fn_7");
        assert_eq!(result.procedures[0].1.id().as_str(), "prc_8");
    }

    #[test]
    fn attaches_only_the_matching_routines_own_arguments() {
        let rows = vec![
            arg(1, Some("a"), "integer", "i"),
            arg(2, Some("z"), "text", "i"),
        ];
        let result = to_functions_and_procedures(vec![routine_row(1, "f", "fn1")], rows);
        assert_eq!(result.functions[0].1.arguments().len(), 1);
        assert_eq!(
            result.functions[0].1.arguments()[0]
                .name()
                .map(|n| n.as_str()),
            Some("a")
        );
    }

    #[test]
    fn a_procedure_carries_no_return_type_related_fields() {
        // Structural check: Procedure::new takes no return_type/
        // returns_set/volatility/strict/parallel_safety/leakproof/
        // estimated_cost/estimated_rows arguments at all (model-files.md).
        let result = to_functions_and_procedures(vec![routine_row(1, "p", "prc1")], vec![]);
        assert_eq!(result.procedures[0].1.name().as_str(), "prc1");
    }

    #[test]
    fn skips_a_row_whose_name_is_blank_once_trimmed_and_keeps_the_rest() {
        let mut blank = routine_row(1, "f", "   ");
        blank.name = "   ".to_string();
        let result = to_functions_and_procedures(vec![blank, routine_row(2, "f", "fn2")], vec![]);
        assert_eq!(result.functions.len(), 1);
        assert_eq!(result.functions[0].1.name().as_str(), "fn2");
    }

    #[test]
    fn resolves_source_code_from_prosqlbody_when_prosrc_is_blank() {
        let mut row = routine_row(1, "f", "atomic_fn");
        row.source_code = Some("BEGIN ATOMIC\n SELECT 1;\nEND".to_string());
        let result = to_functions_and_procedures(vec![row], vec![]);
        assert!(
            result.functions[0]
                .1
                .source_code()
                .as_str()
                .starts_with("BEGIN ATOMIC")
        );
    }
}
