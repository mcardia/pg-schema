//! [`Procedure`]: `docs/reference/model-files.md`'s Procedure shape — the
//! same shape as [`super::Function`] minus `returnType`/`returnsSet`/
//! `volatility`/`strict`/`parallelSafety`/`leakproof`/`estimatedCost`/
//! `estimatedRows`: `CREATE PROCEDURE`'s grammar has no return type,
//! volatility category, or `STRICT`/`PARALLEL`/`LEAKPROOF`/`COST`/`ROWS`
//! clause at all (confirmed live against `pg_proc`, though the catalog
//! still carries default values in those columns for a procedure row —
//! this document does not surface them). This type therefore has no
//! fields or accessors for any of them, matching
//! [`super::MaterializedView`]'s own "not same shape in full" precedent.

use super::{Argument, EntityId, Language, ObjectName, RoutineSecurity, SourceCode};

/// A PostgreSQL procedure: `id`, `name`, its `arguments`, `language`,
/// `security`, `configParameters`, `sourceCode`, and an optional comment
/// (module docs above). Every component is already valid on the way in,
/// so construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Procedure {
    id: EntityId,
    name: ObjectName,
    arguments: Vec<Argument>,
    language: Language,
    security: RoutineSecurity,
    config_parameters: Vec<String>,
    source_code: SourceCode,
    comment: Option<String>,
}

impl Procedure {
    // Flat record, no cross-field relationship to group away — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        arguments: Vec<Argument>,
        language: Language,
        security: RoutineSecurity,
        config_parameters: Vec<String>,
        source_code: SourceCode,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            arguments,
            language,
            security,
            config_parameters,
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

    /// This procedure's arguments, in declaration order — same shape as
    /// [`super::Function::arguments`].
    pub fn arguments(&self) -> &[Argument] {
        &self.arguments
    }

    pub fn language(&self) -> &Language {
        &self.language
    }

    pub fn security(&self) -> RoutineSecurity {
        self.security
    }

    /// `SET name = value` clauses (`pg_proc.proconfig`) — carries over
    /// unchanged from Function; `SECURITY DEFINER ... SET search_path` is
    /// equally legal, and equally security-relevant, on a procedure
    /// (model-files.md).
    pub fn config_parameters(&self) -> &[String] {
        &self.config_parameters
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
    fn builds_a_procedure_and_exposes_its_fields() {
        // fixtures/acme.sql's own sales.archive_orders.
        let procedure = Procedure::new(
            id("prc_sales_archive_orders"),
            name("archive_orders"),
            vec![Argument::new(
                Some(name("p_before")),
                data_type("date"),
                ArgumentMode::In,
                None,
            )],
            language("plpgsql"),
            RoutineSecurity::Invoker,
            vec![],
            source_code(
                "BEGIN\n  UPDATE sales.orders\n  SET status = 'cancelled'\n  WHERE status = 'draft' AND order_date < p_before;\nEND;",
            ),
            None,
        );

        assert_eq!(procedure.arguments().len(), 1);
        assert_eq!(procedure.language().as_str(), "plpgsql");
        assert_eq!(procedure.security(), RoutineSecurity::Invoker);
        assert!(procedure.config_parameters().is_empty());
        assert!(procedure.source_code().as_str().starts_with("BEGIN"));
        assert_eq!(procedure.comment(), None);
    }

    #[test]
    fn a_security_definer_procedure_preserves_its_pinned_search_path() {
        // configParameters (proconfig) carries over unchanged for a
        // procedure — SECURITY DEFINER ... SET search_path is equally
        // legal and equally security-relevant here (model-files.md).
        let procedure = Procedure::new(
            id("prc_x"),
            name("secdef_proc"),
            vec![],
            language("plpgsql"),
            RoutineSecurity::Definer,
            vec!["search_path=pg_catalog, pg_temp".to_string()],
            source_code("BEGIN END;"),
            None,
        );

        assert_eq!(procedure.security(), RoutineSecurity::Definer);
        assert_eq!(
            procedure.config_parameters(),
            &["search_path=pg_catalog, pg_temp".to_string()]
        );
    }

    #[test]
    fn a_procedure_can_carry_a_comment() {
        let procedure = Procedure::new(
            id("prc_x"),
            name("x"),
            vec![],
            language("sql"),
            RoutineSecurity::Invoker,
            vec![],
            source_code("SELECT 1"),
            Some("Archives old records".to_string()),
        );

        assert_eq!(procedure.comment(), Some("Archives old records"));
    }
}
