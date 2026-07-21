//! Shared shape between [`super::Function`] and [`super::Procedure`]:
//! [`Argument`] (model-files.md's Function "Argument" sub-object, reused
//! verbatim by Procedure), [`Language`], [`RoutineSecurity`], and
//! [`SourceCode`] — matching the house pattern of a dedicated file for a
//! shape shared by more than one entity file ([`super::ColumnOrExpression`],
//! [`super::OperatorClass`]).

use super::{DataType, ObjectName, is_blank};
use thiserror::Error;

/// An argument's passing mode (model-files.md's Function `Argument`
/// sub-object, `mode`). `"table"` is one output column of a `RETURNS
/// TABLE(...)` function — confirmed live via `proargmodes` carrying `'t'`
/// entries for each `RETURNS TABLE` column, distinct from an ordinary
/// `record`-returning function ([`super::Function`]'s own module docs).
/// A closed set — every variant is always valid, so no runtime
/// validation applies beyond the type system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentMode {
    In,
    Out,
    InOut,
    Variadic,
    Table,
}

/// One argument of a [`super::Function`] or [`super::Procedure`]: an
/// optional `name` (`null` for an unnamed positional argument), its
/// `dataType`, `mode`, and an optional default expression. Every
/// component is already valid on the way in, so construction is
/// infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    name: Option<ObjectName>,
    data_type: DataType,
    mode: ArgumentMode,
    default_expression: Option<String>,
}

impl Argument {
    pub fn new(
        name: Option<ObjectName>,
        data_type: DataType,
        mode: ArgumentMode,
        default_expression: Option<String>,
    ) -> Self {
        Self {
            name,
            data_type,
            mode,
            default_expression,
        }
    }

    /// `null` for an unnamed positional argument.
    pub fn name(&self) -> Option<&ObjectName> {
        self.name.as_ref()
    }

    pub fn data_type(&self) -> &DataType {
        &self.data_type
    }

    pub fn mode(&self) -> ArgumentMode {
        self.mode
    }

    pub fn default_expression(&self) -> Option<&str> {
        self.default_expression.as_deref()
    }
}

/// [`Language`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LanguageError {
    /// The language was empty (or only whitespace).
    #[error("routine language must not be blank")]
    Blank,
}

/// A registered procedural language (`sql`, `plpgsql`, or any other
/// registered language, model-files.md), carried verbatim
/// (`crate::model`'s docs: never trimmed once accepted). Its own type
/// because model-files.md marks it non-blank and it is shared by both
/// `Function.language` and `Procedure.language`, the same rationale
/// [`super::AccessMethod`] follows for its own two call sites.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Language(String);

impl Language {
    /// Builds a language from anything string-like, rejecting a blank
    /// value.
    pub fn new(value: impl Into<String>) -> Result<Self, LanguageError> {
        let value = value.into();
        if is_blank(&value) {
            Err(LanguageError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The language's string form, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `SECURITY INVOKER` / `SECURITY DEFINER` (model-files.md's `security`),
/// shared by `Function` and `Procedure`. A closed set — every variant is
/// always valid, so no runtime validation applies beyond the type
/// system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineSecurity {
    Invoker,
    Definer,
}

/// [`SourceCode`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SourceCodeError {
    /// The source code was empty (or only whitespace).
    #[error("routine source code must not be blank")]
    Blank,
}

/// A function or procedure's body (model-files.md's `sourceCode`):
/// `pg_proc.prosrc` for a conventional body, or the deparsed SQL-standard
/// body for a routine declared `BEGIN ATOMIC ... END` (PostgreSQL 14+,
/// where `prosrc` itself is blank and the body lives in
/// `pg_proc.prosqlbody` instead, confirmed live) — resolving which
/// catalog column backs this string is an introspection concern, this
/// type only fixes that the resolved body is non-blank, matching every
/// other catalog-sourced non-blank string this module validates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCode(String);

impl SourceCode {
    /// Builds source code from anything string-like, rejecting a blank
    /// value.
    pub fn new(value: impl Into<String>) -> Result<Self, SourceCodeError> {
        let value = value.into();
        if is_blank(&value) {
            Err(SourceCodeError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The routine's body, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DataType, ObjectName};
    use super::*;

    fn data_type(value: &str) -> DataType {
        DataType::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn source_code(value: &str) -> SourceCode {
        SourceCode::new(value).unwrap()
    }

    #[test]
    fn builds_a_named_in_argument() {
        let argument = Argument::new(
            Some(name("p_order_id")),
            data_type("bigint"),
            ArgumentMode::In,
            None,
        );

        assert_eq!(argument.name().map(ObjectName::as_str), Some("p_order_id"));
        assert_eq!(argument.data_type().as_str(), "bigint");
        assert_eq!(argument.mode(), ArgumentMode::In);
        assert_eq!(argument.default_expression(), None);
    }

    #[test]
    fn builds_an_unnamed_positional_argument() {
        let argument = Argument::new(None, data_type("integer"), ArgumentMode::In, None);

        assert_eq!(argument.name(), None);
    }

    #[test]
    fn builds_an_argument_with_a_default_expression() {
        let argument = Argument::new(
            Some(name("p_limit")),
            data_type("integer"),
            ArgumentMode::In,
            Some("10".to_string()),
        );

        assert_eq!(argument.default_expression(), Some("10"));
    }

    #[test]
    fn a_table_mode_argument_represents_one_returns_table_output_column() {
        // RETURNS TABLE(x int, y text) — confirmed live: proargmodes
        // carries 't' entries for each output column, distinguishing this
        // from a genuine `record`-returning function (Function's own
        // module docs elaborate).
        let argument = Argument::new(
            Some(name("y")),
            data_type("text"),
            ArgumentMode::Table,
            None,
        );

        assert_eq!(argument.mode(), ArgumentMode::Table);
    }

    #[test]
    fn every_argument_mode_is_distinguishable() {
        assert_ne!(ArgumentMode::In, ArgumentMode::Out);
        assert_ne!(ArgumentMode::Out, ArgumentMode::InOut);
        assert_ne!(ArgumentMode::InOut, ArgumentMode::Variadic);
        assert_ne!(ArgumentMode::Variadic, ArgumentMode::Table);
    }

    #[test]
    fn rejects_a_blank_language() {
        assert_eq!(Language::new(""), Err(LanguageError::Blank));
    }

    #[test]
    fn rejects_a_whitespace_only_language() {
        assert_eq!(Language::new("   "), Err(LanguageError::Blank));
    }

    #[test]
    fn preserves_a_languages_surrounding_whitespace_verbatim_once_accepted() {
        let language = Language::new("  plpgsql  ").unwrap();
        assert_eq!(language.as_str(), "  plpgsql  ");
    }

    #[test]
    fn builds_from_a_non_blank_language() {
        assert_eq!(Language::new("sql").unwrap().as_str(), "sql");
    }

    #[test]
    fn routine_security_invoker_and_definer_are_distinguishable() {
        assert_ne!(RoutineSecurity::Invoker, RoutineSecurity::Definer);
    }

    #[test]
    fn rejects_a_blank_source_code() {
        assert_eq!(SourceCode::new(""), Err(SourceCodeError::Blank));
    }

    #[test]
    fn rejects_a_whitespace_only_source_code() {
        assert_eq!(SourceCode::new("   "), Err(SourceCodeError::Blank));
    }

    #[test]
    fn preserves_source_codes_surrounding_whitespace_verbatim_once_accepted() {
        let code = source_code("  SELECT 1;  ");
        assert_eq!(code.as_str(), "  SELECT 1;  ");
    }

    #[test]
    fn builds_source_code_from_a_begin_atomic_deparsed_body() {
        // PostgreSQL 14+'s SQL-standard body: prosrc is blank, the body
        // lives in prosqlbody instead (confirmed live) — this type only
        // fixes that the resolved body string is non-blank, the choice
        // of which catalog column backs it is an introspection concern.
        let code = source_code("SELECT (x + 1)");
        assert_eq!(code.as_str(), "SELECT (x + 1)");
    }
}
