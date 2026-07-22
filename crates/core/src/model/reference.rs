//! [`Reference`]: the cross-entity pointer shape (Modeling conventions:
//! References between entities) — `qualifiedName` plus `external`,
//! deliberately not `id`, since a reference is self-describing and needs
//! no companion lookup. This task uses it for
//! [`super::table::PartitionMembership::parent`] (the only pointer a
//! table/column/data-type entity carries); constraints, triggers, and
//! views add their own `Reference`-typed fields in the tasks that own
//! those entities.

use super::is_blank;
use thiserror::Error;

/// [`Reference`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReferenceError {
    /// The qualified name was empty (or only whitespace).
    #[error("reference qualified name must not be blank")]
    BlankQualifiedName,
}

/// A pointer from one entity to another, within or outside the imported
/// selection (model-files.md: References between entities). `external` is
/// `false` when the target has its own entry somewhere in this project,
/// `true` when it lies outside the selected schemas.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Reference {
    qualified_name: String,
    external: bool,
}

impl Reference {
    /// Builds a reference, rejecting a blank qualified name.
    pub fn new(qualified_name: impl Into<String>, external: bool) -> Result<Self, ReferenceError> {
        let qualified_name = qualified_name.into();
        if is_blank(&qualified_name) {
            Err(ReferenceError::BlankQualifiedName)
        } else {
            Ok(Self {
                qualified_name,
                external,
            })
        }
    }

    /// `schema.object` (or `schema.object.column`), PostgreSQL vocabulary
    /// — never a companion lookup token.
    pub fn qualified_name(&self) -> &str {
        &self.qualified_name
    }

    /// `true` when the target lies outside the selected schemas.
    pub fn external(&self) -> bool {
        self.external
    }

    /// Returns a copy of this reference with `external` replaced,
    /// `qualified_name` unchanged — the narrow transform import assembly
    /// (`specs/reverse-engineering/tasks.md` task 7's
    /// `reverse_engineering::orchestrator`) uses to fold
    /// [`super::CrossReferenceGraph`]'s resolved `external` value back
    /// into an entity's own stored `Reference` field, without a general
    /// setter this type's immutable-value-type style otherwise avoids.
    pub fn with_external(&self, external: bool) -> Self {
        Self {
            qualified_name: self.qualified_name.clone(),
            external,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_an_internal_reference() {
        let r = Reference::new("sales.orders", false).unwrap();
        assert_eq!(r.qualified_name(), "sales.orders");
        assert!(!r.external());
    }

    #[test]
    fn builds_an_external_reference() {
        let r = Reference::new("other_app.legacy_table", true).unwrap();
        assert!(r.external());
    }

    #[test]
    fn rejects_a_blank_qualified_name() {
        assert_eq!(
            Reference::new("", false),
            Err(ReferenceError::BlankQualifiedName)
        );
    }

    #[test]
    fn rejects_a_whitespace_only_qualified_name() {
        assert_eq!(
            Reference::new("   ", false),
            Err(ReferenceError::BlankQualifiedName)
        );
    }

    #[test]
    fn preserves_surrounding_whitespace_verbatim_once_accepted() {
        let r = Reference::new("  padded_but_meaningful  ", false).unwrap();
        assert_eq!(r.qualified_name(), "  padded_but_meaningful  ");
    }

    #[test]
    fn with_external_replaces_only_the_external_flag() {
        let r = Reference::new("sales.orders", false).unwrap();
        let corrected = r.with_external(true);
        assert_eq!(corrected.qualified_name(), "sales.orders");
        assert!(corrected.external());
        // `with_external` returns a new value rather than mutating in
        // place (this codebase's immutable-value-type style) — the
        // original is left untouched.
        assert!(!r.external());
    }

    #[test]
    fn with_external_is_a_no_op_when_the_flag_already_matches() {
        let r = Reference::new("other_app.legacy_customers", true).unwrap();
        let corrected = r.with_external(true);
        assert_eq!(corrected, r);
    }
}
