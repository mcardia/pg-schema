//! [`Function`]: `docs/reference/model-files.md`'s Function shape — only
//! `pg_proc.prokind = 'f'` ("functions and procedures" per FR-002;
//! aggregates and window functions are excluded, What this shape
//! deliberately does not carry above). [`super::Procedure`] shares
//! [`super::Argument`]/[`super::Language`]/[`super::RoutineSecurity`]/
//! [`super::SourceCode`] (`routine.rs`) but has neither a return type nor
//! a volatility category, so [`Volatility`] and [`ParallelSafety`] live
//! here rather than in the shared file.

use super::{Argument, DataType, EntityId, Language, ObjectName, RoutineSecurity, SourceCode};

/// `IMMUTABLE`/`STABLE`/`VOLATILE` (model-files.md's `volatility`). A
/// closed set — every variant is always valid, so no runtime validation
/// applies beyond the type system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Volatility {
    Immutable,
    Stable,
    Volatile,
}

/// `PARALLEL SAFE`/`RESTRICTED`/`UNSAFE` (model-files.md's
/// `parallelSafety`). Same rationale as [`Volatility`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelSafety {
    Safe,
    Restricted,
    Unsafe,
}

/// A PostgreSQL function (`pg_proc.prokind = 'f'`, module docs above):
/// `id`, `name`, its `arguments`, `returnType`/`returnsSet`, `language`,
/// `volatility`, `security`, `configParameters`, `strict`,
/// `parallelSafety`, `leakproof`, `estimatedCost`/`estimatedRows`,
/// `sourceCode`, and an optional comment. `estimatedRows` is a required
/// `f64` (never `Option`) precisely because model-files.md requires the
/// catalog's own `0` for a non-set-returning function to be carried
/// verbatim rather than substituted with `null` — an `Option` here would
/// make that substitution representable, the opposite of what the
/// document requires. Every component is already valid on the way in, so
/// construction is infallible.
///
/// `PartialEq` only, not `Eq` — `estimatedCost`/`estimatedRows` are `f64`
/// (model-files.md's plain JSON `number` for `COST`/`ROWS`), and `f64`
/// itself has no total order/`Eq` impl (`NaN != NaN`), the only type in
/// this module without one.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    id: EntityId,
    name: ObjectName,
    arguments: Vec<Argument>,
    return_type: DataType,
    returns_set: bool,
    language: Language,
    volatility: Volatility,
    security: RoutineSecurity,
    config_parameters: Vec<String>,
    strict: bool,
    parallel_safety: ParallelSafety,
    leakproof: bool,
    estimated_cost: f64,
    estimated_rows: f64,
    source_code: SourceCode,
    comment: Option<String>,
}

impl Function {
    // Flat record, no cross-field relationship to group away — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        arguments: Vec<Argument>,
        return_type: DataType,
        returns_set: bool,
        language: Language,
        volatility: Volatility,
        security: RoutineSecurity,
        config_parameters: Vec<String>,
        strict: bool,
        parallel_safety: ParallelSafety,
        leakproof: bool,
        estimated_cost: f64,
        estimated_rows: f64,
        source_code: SourceCode,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            arguments,
            return_type,
            returns_set,
            language,
            volatility,
            security,
            config_parameters,
            strict,
            parallel_safety,
            leakproof,
            estimated_cost,
            estimated_rows,
            source_code,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// This function's arguments, in declaration order.
    pub fn arguments(&self) -> &[Argument] {
        &self.arguments
    }

    /// `dataType` convention above, including `trigger` for trigger
    /// functions and `record` for a `RETURNS TABLE(...)` function
    /// (model-files.md — see `returnsSet` for why `returnType` alone
    /// cannot distinguish that from a genuine `record`-returning
    /// function).
    pub fn return_type(&self) -> &DataType {
        &self.return_type
    }

    /// `SETOF` in the return-type clause, or an equivalent `RETURNS
    /// TABLE(...)` (`pg_proc.proretset`).
    pub fn returns_set(&self) -> bool {
        self.returns_set
    }

    pub fn language(&self) -> &Language {
        &self.language
    }

    pub fn volatility(&self) -> Volatility {
        self.volatility
    }

    pub fn security(&self) -> RoutineSecurity {
        self.security
    }

    /// `SET name = value` clauses fixed at the function itself
    /// (`pg_proc.proconfig`), each entry exactly as PostgreSQL stores it
    /// — the severe case model-files.md calls out: a `SECURITY DEFINER`
    /// function regenerated without its pinned `search_path` here is a
    /// privilege-escalation regression.
    pub fn config_parameters(&self) -> &[String] {
        &self.config_parameters
    }

    /// `STRICT` / `RETURNS NULL ON NULL INPUT` (`pg_proc.proisstrict`).
    pub fn strict(&self) -> bool {
        self.strict
    }

    pub fn parallel_safety(&self) -> ParallelSafety {
        self.parallel_safety
    }

    /// `LEAKPROOF` (`pg_proc.proleakproof`).
    pub fn leakproof(&self) -> bool {
        self.leakproof
    }

    /// `COST` (`pg_proc.procost`).
    pub fn estimated_cost(&self) -> f64 {
        self.estimated_cost
    }

    /// `ROWS` (`pg_proc.prorows`) — meaningful only when `returns_set` is
    /// `true`; PostgreSQL stores `0` for a function that does not return
    /// a set, carried verbatim here rather than substituted with `null`
    /// (module docs above).
    pub fn estimated_rows(&self) -> f64 {
        self.estimated_rows
    }

    pub fn source_code(&self) -> &SourceCode {
        &self.source_code
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Argument, ArgumentMode, DataType, EntityId, Language, ObjectName, RoutineSecurity,
        SourceCode,
    };
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn language(value: &str) -> Language {
        Language::new(value).unwrap()
    }

    fn source_code(value: &str) -> SourceCode {
        SourceCode::new(value).unwrap()
    }

    #[test]
    fn builds_a_sql_function_and_exposes_its_fields() {
        // fixtures/acme.sql's own sales.order_total.
        let function = Function::new(
            id("fn_sales_order_total"),
            name("order_total"),
            vec![
                Argument::new(
                    Some(name("p_order_id")),
                    data_type("bigint"),
                    ArgumentMode::In,
                    None,
                ),
                Argument::new(
                    Some(name("p_order_date")),
                    data_type("date"),
                    ArgumentMode::In,
                    None,
                ),
            ],
            data_type("numeric"),
            false,
            language("sql"),
            Volatility::Stable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            source_code(
                "SELECT COALESCE(sum(quantity * unit_price), 0) FROM sales.order_items WHERE order_id = p_order_id AND order_date = p_order_date;",
            ),
            None,
        );

        assert_eq!(function.arguments().len(), 2);
        assert_eq!(function.return_type().as_str(), "numeric");
        assert!(!function.returns_set());
        assert_eq!(function.language().as_str(), "sql");
        assert_eq!(function.volatility(), Volatility::Stable);
        assert_eq!(function.security(), RoutineSecurity::Invoker);
        assert!(function.config_parameters().is_empty());
        assert!(!function.strict());
        assert_eq!(function.parallel_safety(), ParallelSafety::Unsafe);
        assert!(!function.leakproof());
        assert_eq!(function.estimated_cost(), 100.0);
        assert_eq!(function.estimated_rows(), 0.0);
        assert!(function.source_code().as_str().starts_with("SELECT"));
    }

    #[test]
    fn a_returns_table_function_carries_table_mode_arguments_and_a_record_return_type() {
        // RETURNS TABLE(x int, y text) — confirmed live: proretset = t,
        // format_type(prorettype) = 'record', proargmodes contains 't'
        // entries for x/y. `returnType` alone cannot distinguish this
        // from a genuine `record`-returning function — that is exactly
        // why `returnsSet` and "table"-mode arguments both exist
        // (model-files.md).
        let function = Function::new(
            id("fn_x"),
            name("tbl_fn"),
            vec![
                Argument::new(
                    Some(name("x")),
                    data_type("integer"),
                    ArgumentMode::In,
                    None,
                ),
                Argument::new(
                    Some(name("a")),
                    data_type("integer"),
                    ArgumentMode::Table,
                    None,
                ),
                Argument::new(
                    Some(name("b")),
                    data_type("text"),
                    ArgumentMode::Table,
                    None,
                ),
            ],
            data_type("record"),
            true,
            language("sql"),
            Volatility::Volatile,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            1000.0,
            source_code("SELECT x, 'y'"),
            None,
        );

        assert!(function.returns_set());
        assert_eq!(function.return_type().as_str(), "record");
        let table_mode_count = function
            .arguments()
            .iter()
            .filter(|a| a.mode() == ArgumentMode::Table)
            .count();
        assert_eq!(table_mode_count, 2);
    }

    #[test]
    fn a_plain_setof_function_has_a_non_record_return_type() {
        // RETURNS SETOF integer — confirmed live: proretset = t,
        // format_type(prorettype) = 'integer', no table-mode arguments.
        let function = Function::new(
            id("fn_x"),
            name("setof_fn"),
            vec![],
            data_type("integer"),
            true,
            language("sql"),
            Volatility::Volatile,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            1000.0,
            source_code("SELECT 1"),
            None,
        );

        assert!(function.returns_set());
        assert_eq!(function.return_type().as_str(), "integer");
    }

    #[test]
    fn a_non_set_returning_functions_estimated_rows_is_zero_not_absent() {
        // pg_proc.prorows stores 0 for a function that does not return a
        // set (confirmed live) — this field carries that verbatim rather
        // than substituting null (model-files.md), so `estimatedRows` is
        // a required f64, never an Option.
        let function = Function::new(
            id("fn_x"),
            name("scalar_fn"),
            vec![],
            data_type("integer"),
            false,
            language("sql"),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            source_code("SELECT 1"),
            None,
        );

        assert_eq!(function.estimated_rows(), 0.0);
    }

    #[test]
    fn a_security_definer_function_preserves_its_pinned_search_path_verbatim() {
        // The severe case model-files.md calls out: a SECURITY DEFINER
        // function regenerated without its pinned search_path is a
        // privilege-escalation regression. confirmed live via proconfig.
        let function = Function::new(
            id("fn_x"),
            name("secdef_fn"),
            vec![],
            data_type("void"),
            false,
            language("plpgsql"),
            Volatility::Volatile,
            RoutineSecurity::Definer,
            vec!["search_path=pg_catalog, pg_temp".to_string()],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            source_code("BEGIN END;"),
            None,
        );

        assert_eq!(function.security(), RoutineSecurity::Definer);
        assert_eq!(
            function.config_parameters(),
            &["search_path=pg_catalog, pg_temp".to_string()],
            "the exact pinned search_path string must survive verbatim, not merely a truthy check"
        );
    }

    #[test]
    fn a_leakproof_strict_function_carries_both_independent_flags() {
        let function = Function::new(
            id("fn_x"),
            name("leakproof_fn"),
            vec![],
            data_type("boolean"),
            false,
            language("sql"),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            vec![],
            true,
            ParallelSafety::Safe,
            true,
            100.0,
            0.0,
            source_code("SELECT true"),
            None,
        );

        assert!(function.strict());
        assert!(function.leakproof());
        assert_eq!(function.parallel_safety(), ParallelSafety::Safe);
    }

    #[test]
    fn strict_and_leakproof_are_independent_and_not_interchangeable() {
        // `strict` and `leakproof` are same-typed adjacent-in-signature
        // bools (`parallel_safety` sits between them, so this also guards
        // against the narrower "adjacent parameters only" reading of that
        // risk — cascade re-review of task 4). A function can be
        // leakproof without being strict: LEAKPROOF certifies no side-
        // channel data leak, STRICT is a null-handling shortcut: the two
        // are orthogonal PostgreSQL grammar clauses.
        let function = Function::new(
            id("fn_x"),
            name("leakproof_not_strict_fn"),
            vec![],
            data_type("boolean"),
            false,
            language("sql"),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Safe,
            true,
            100.0,
            0.0,
            source_code("SELECT true"),
            None,
        );

        assert!(!function.strict());
        assert!(function.leakproof());
    }

    #[test]
    fn every_volatility_and_parallel_safety_variant_is_distinguishable() {
        assert_ne!(Volatility::Immutable, Volatility::Stable);
        assert_ne!(Volatility::Stable, Volatility::Volatile);
        assert_ne!(ParallelSafety::Safe, ParallelSafety::Restricted);
        assert_ne!(ParallelSafety::Restricted, ParallelSafety::Unsafe);
    }
}
