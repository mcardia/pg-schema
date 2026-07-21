//! [`RlsPolicy`]: `docs/reference/model-files.md`'s Row-level security
//! policy shape. Nested under its owning [`super::Table`] (its own
//! `rowSecurityEnabled`/`rowSecurityForced` live on [`super::RowSecurity`]
//! instead — a policy can exist before RLS is switched on, so the two are
//! deliberately independent).

use super::{EntityId, ObjectName};

/// `FOR ALL`/`SELECT`/`INSERT`/`UPDATE`/`DELETE` (model-files.md's
/// `command`) — `All` also covers `pg_policy.polcmd = '*'`, confirmed
/// live. A closed set — every variant is always valid, so no runtime
/// validation applies beyond the type system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyCommand {
    All,
    Select,
    Insert,
    Update,
    Delete,
}

/// A PostgreSQL row-level security policy: `id`, `name`, `permissive`,
/// `command`, `roles` (empty means `TO PUBLIC` — model-files.md, `roles`
/// row: confirmed live via `pg_policy.polroles = {0}`), an optional
/// `usingExpression`, an optional `withCheckExpression`, and an optional
/// comment. Every component is already valid on the way in, so
/// construction is infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlsPolicy {
    id: EntityId,
    name: ObjectName,
    permissive: bool,
    command: PolicyCommand,
    roles: Vec<String>,
    using_expression: Option<String>,
    with_check_expression: Option<String>,
    comment: Option<String>,
}

impl RlsPolicy {
    // Flat record, no cross-field relationship to group away — `Table::new`'s
    // `#[allow]` comment (`table.rs`) states the general policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        permissive: bool,
        command: PolicyCommand,
        roles: Vec<String>,
        using_expression: Option<String>,
        with_check_expression: Option<String>,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            permissive,
            command,
            roles,
            using_expression,
            with_check_expression,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// `true` for `PERMISSIVE` (the default), `false` for `RESTRICTIVE`.
    pub fn permissive(&self) -> bool {
        self.permissive
    }

    pub fn command(&self) -> PolicyCommand {
        self.command
    }

    /// Role names the policy applies `TO`; empty when the policy applies
    /// `TO PUBLIC` (module docs above). Roles are outside FR-002's
    /// coverage list, so these are plain name strings, not a modeled
    /// Role entity (model-files.md).
    pub fn roles(&self) -> &[String] {
        &self.roles
    }

    pub fn using_expression(&self) -> Option<&str> {
        self.using_expression.as_deref()
    }

    pub fn with_check_expression(&self) -> Option<&str> {
        self.with_check_expression.as_deref()
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::EntityId;
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> super::super::ObjectName {
        super::super::ObjectName::new(value).unwrap()
    }

    #[test]
    fn builds_a_permissive_policy_scoped_to_an_explicit_role() {
        // fixtures/acme.sql's own customers_sales_read.
        let policy = RlsPolicy::new(
            id("pol_sales_customers_sales_read"),
            name("customers_sales_read"),
            true,
            PolicyCommand::Select,
            vec!["acme_sales".to_string()],
            Some("account_manager IS NOT NULL".to_string()),
            None,
            None,
        );

        assert!(policy.permissive());
        assert_eq!(policy.command(), PolicyCommand::Select);
        assert_eq!(policy.roles(), &["acme_sales".to_string()]);
        assert_eq!(
            policy.using_expression(),
            Some("account_manager IS NOT NULL")
        );
        assert_eq!(policy.with_check_expression(), None);
        assert_eq!(policy.comment(), None);
    }

    #[test]
    fn an_empty_roles_array_means_to_public() {
        // Omitting TO — PostgreSQL's own default — confirmed live:
        // pg_policy.polroles = {0}, which has no pg_roles entry to read a
        // name from; an empty array is unambiguous here because a policy
        // can never legally name zero explicit roles otherwise.
        let policy = RlsPolicy::new(
            id("pol_x"),
            name("pub_pol"),
            true,
            PolicyCommand::All,
            vec![],
            Some("true".to_string()),
            None,
            None,
        );

        assert!(policy.roles().is_empty());
    }

    #[test]
    fn a_restrictive_policy_can_scope_a_single_command() {
        // fixtures/acme.sql's own customers_credit_guard: AS RESTRICTIVE
        // FOR UPDATE.
        let policy = RlsPolicy::new(
            id("pol_sales_customers_credit_guard"),
            name("customers_credit_guard"),
            false,
            PolicyCommand::Update,
            vec!["acme_sales".to_string()],
            Some("credit_limit <= 100000".to_string()),
            None,
            None,
        );

        assert!(!policy.permissive());
        assert_eq!(policy.command(), PolicyCommand::Update);
    }

    #[test]
    fn an_all_command_policy_can_carry_both_using_and_with_check() {
        // fixtures/acme.sql's own customers_admin_all: FOR ALL ... USING
        // (true) WITH CHECK (true) — confirmed live: polcmd = '*'.
        let policy = RlsPolicy::new(
            id("pol_sales_customers_admin_all"),
            name("customers_admin_all"),
            true,
            PolicyCommand::All,
            vec!["acme_admin".to_string()],
            Some("true".to_string()),
            Some("true".to_string()),
            None,
        );

        assert_eq!(policy.command(), PolicyCommand::All);
        assert_eq!(policy.using_expression(), Some("true"));
        assert_eq!(policy.with_check_expression(), Some("true"));
    }

    #[test]
    fn every_policy_command_variant_is_distinguishable() {
        assert_ne!(PolicyCommand::All, PolicyCommand::Select);
        assert_ne!(PolicyCommand::Select, PolicyCommand::Insert);
        assert_ne!(PolicyCommand::Insert, PolicyCommand::Update);
        assert_ne!(PolicyCommand::Update, PolicyCommand::Delete);
    }

    #[test]
    fn a_policy_can_carry_a_comment() {
        let policy = RlsPolicy::new(
            id("pol_x"),
            name("x"),
            true,
            PolicyCommand::Select,
            vec![],
            None,
            None,
            Some("Restrict to own rows".to_string()),
        );

        assert_eq!(policy.comment(), Some("Restrict to own rows"));
    }
}
