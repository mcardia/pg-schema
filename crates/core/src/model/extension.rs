//! [`Extension`]: `docs/reference/model-files.md`'s Extension shape —
//! database-scoped, not schema-scoped (that document's own words:
//! `pg_extension` has exactly one row per installed extension for the
//! whole database, so a per-schema model file has nowhere to hang a
//! schema's worth of extension fields onto). This crate's own `model.rs`
//! module doc, and `schema_model.rs`'s own doc, both document this
//! omission explicitly — [`super::SchemaModel`] carries no `extensions`
//! field, and none is added here; this type exists purely so
//! `specs/project-save-load/`'s manifest writer (task 4) and reader have
//! a real domain type to build a manifest's own `extensions` array from
//! (`specs/project-save-load/tasks.md` task 3), matching the exact facts
//! model-files.md's Extension section already commits to and the field
//! names/shape its Manifest section's own "Extension entry" table fixes.
//!
//! [`ExtensionVersion`] follows the house pattern for every other
//! catalog-sourced non-blank string this module validates (`EntityId`,
//! `ObjectName`, `DataType`, `AccessMethod`, [`super::Definition`],
//! `Reference`'s qualified name — `view.rs`'s own module doc names this
//! list) rather than a bare `String`: model-files.md marks
//! `pg_extension.extversion` non-blank, and it is PostgreSQL's own opaque
//! version string, "never assumed to be semantic-versioning-comparable" —
//! its own newtype keeps that non-comparability honest rather than
//! implying an ordering `PartialOrd`/`Ord` would suggest.

use super::{EntityId, ObjectName, Reference, is_blank};
use thiserror::Error;

/// [`ExtensionVersion`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExtensionVersionError {
    /// The version string was empty (or only whitespace).
    #[error("extension version must not be blank")]
    Blank,
}

/// An extension's own opaque version string (`pg_extension.extversion`,
/// e.g. `"1.7"`), carried verbatim (`crate::model`'s docs: never trimmed
/// once accepted) — deliberately not comparable (no `PartialOrd`/`Ord`):
/// model-files.md states this value is "never assumed to be
/// semantic-versioning-comparable," and PostgreSQL itself treats it as an
/// opaque string when resolving `ALTER EXTENSION ... UPDATE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionVersion(String);

impl ExtensionVersion {
    /// Builds an extension version from anything string-like, rejecting a
    /// blank value.
    pub fn new(value: impl Into<String>) -> Result<Self, ExtensionVersionError> {
        let value = value.into();
        if is_blank(&value) {
            Err(ExtensionVersionError::Blank)
        } else {
            Ok(Self(value))
        }
    }

    /// The version string, exactly as constructed.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A PostgreSQL extension the source database had installed at import
/// time (`CREATE EXTENSION`) — model-files.md's Extension section: `id`,
/// `name` (`pg_extension.extname`), `version` (`extversion`),
/// `relocatable` (`extrelocatable` — whether `ALTER EXTENSION ... SET
/// SCHEMA` is legal for it), `installSchema` (`extnamespace`, the one
/// [`Reference`] in this whole document that names a schema itself rather
/// than an object inside one — no `.object` suffix), and `comment`
/// (`COMMENT ON EXTENSION`, or `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension {
    id: EntityId,
    name: ObjectName,
    version: ExtensionVersion,
    relocatable: bool,
    install_schema: Reference,
    comment: Option<String>,
}

impl Extension {
    pub fn new(
        id: EntityId,
        name: ObjectName,
        version: ExtensionVersion,
        relocatable: bool,
        install_schema: Reference,
        comment: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            version,
            relocatable,
            install_schema,
            comment,
        }
    }

    pub fn id(&self) -> &EntityId {
        &self.id
    }

    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    pub fn version(&self) -> &ExtensionVersion {
        &self.version
    }

    /// `pg_extension.extrelocatable` — whether `ALTER EXTENSION ... SET
    /// SCHEMA` is legal for this extension.
    pub fn relocatable(&self) -> bool {
        self.relocatable
    }

    /// The schema this extension is installed into (`extnamespace`), as a
    /// reference naming the schema itself (model-files.md's Manifest
    /// section: "the one case in this document where a reference points
    /// at a schema rather than at an object inside one").
    pub fn install_schema(&self) -> &Reference {
        &self.install_schema
    }

    /// `COMMENT ON EXTENSION`, or `None` if none.
    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{EntityId, ObjectName, Reference};
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn version(value: &str) -> ExtensionVersion {
        ExtensionVersion::new(value).unwrap()
    }

    #[test]
    fn extension_version_builds_from_a_non_blank_value() {
        assert_eq!(version("1.6").as_str(), "1.6");
    }

    #[test]
    fn extension_version_rejects_an_empty_value() {
        assert_eq!(ExtensionVersion::new(""), Err(ExtensionVersionError::Blank));
    }

    #[test]
    fn extension_version_rejects_a_whitespace_only_value() {
        assert_eq!(
            ExtensionVersion::new("   "),
            Err(ExtensionVersionError::Blank)
        );
    }

    #[test]
    fn builds_citext_from_fixtures_acme_sql_and_exposes_its_fields() {
        // fixtures/acme.sql's own citext, installed in `public` -- outside
        // the fixture's own four imported schemas, hence external
        // (model-files.md's Manifest Example).
        let extension = Extension::new(
            id("ext_citext"),
            name("citext"),
            version("1.6"),
            true,
            Reference::new("public", true).unwrap(),
            Some("data type for case-insensitive character strings".to_string()),
        );

        assert_eq!(extension.name().as_str(), "citext");
        assert_eq!(extension.version().as_str(), "1.6");
        assert!(extension.relocatable());
        assert_eq!(extension.install_schema().qualified_name(), "public");
        assert!(extension.install_schema().external());
        assert_eq!(
            extension.comment(),
            Some("data type for case-insensitive character strings")
        );
    }

    #[test]
    fn an_extension_installed_into_a_selected_schema_is_internal() {
        let extension = Extension::new(
            id("ext_pgcrypto"),
            name("pgcrypto"),
            version("1.3"),
            true,
            Reference::new("public", false).unwrap(),
            Some("cryptographic functions".to_string()),
        );

        assert!(!extension.install_schema().external());
    }

    #[test]
    fn an_extension_with_no_comment_exposes_none() {
        let extension = Extension::new(
            id("ext_btree_gist"),
            name("btree_gist"),
            version("1.7"),
            true,
            Reference::new("public", true).unwrap(),
            None,
        );

        assert_eq!(extension.comment(), None);
    }

    #[test]
    fn a_non_relocatable_extension_round_trips() {
        let extension = Extension::new(
            id("ext_x"),
            name("x"),
            version("1.0"),
            false,
            Reference::new("public", false).unwrap(),
            None,
        );

        assert!(!extension.relocatable());
    }
}
