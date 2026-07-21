//! [`OperatorClass`]: an index column entry's or exclusion element's
//! explicit operator class, plus its PostgreSQL 13+ parameters
//! (`docs/reference/model-files.md`'s `operatorClass`/
//! `operatorClassParameters` field pair on Index's `columns` entries and
//! Constraint: exclusion's `elements` entries). PostgreSQL's own grammar
//! requires the class name before parameters can be given — `col
//! (param=val)` alone, without a preceding class name, is not legal
//! syntax — so grouping the two here keeps that combination
//! unrepresentable (ADR-003's "illegal states unrepresentable"), the same
//! principle [`super::Deferrability`] applies to
//! `deferrable`/`initiallyDeferred`. The two accessors
//! ([`super::IndexColumn::operator_class`]/
//! [`super::ExclusionElement::operator_class`] project the bare name, and
//! a sibling `operator_class_parameters` accessor projects the
//! parameters) still expose the document's two flat, independently typed
//! JSON fields — this grouping is an internal representation choice a
//! consumer never has to know about, matching the house pattern
//! ([`super::ColumnGenerationRule`], [`super::table::Partitioning`]).

use std::collections::BTreeMap;

/// An explicit operator class name (`col opclass_name`) plus any
/// PostgreSQL 13+ parameters given for it (`col opclass_name(param=val,
/// ...)`), confirmed live: `CREATE INDEX ... USING gist (title
/// gist_trgm_ops(siglen=32))` reads back with `indclass` resolving to the
/// bare `gist_trgm_ops` name and `{siglen=32}` in the index relation's own
/// `pg_attribute.attoptions` — two catalog facts kept separately, mirrored
/// here as two fields on one type rather than one embedded string (module
/// docs above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorClass {
    name: String,
    parameters: BTreeMap<String, String>,
}

impl OperatorClass {
    /// Builds an operator class reference from its bare name and any
    /// parameters (empty when the class takes none or none are set).
    pub fn new(name: impl Into<String>, parameters: BTreeMap<String, String>) -> Self {
        Self {
            name: name.into(),
            parameters,
        }
    }

    /// The bare class name (`indclass`'s own resolved name), independent
    /// of any parameters.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The class's own parameters (`pg_attribute.attoptions` on the
    /// index relation) — model-files.md's `operatorClassParameters`
    /// before the "empty means absent" projection callers apply
    /// (`super::IndexColumn::operator_class_parameters`,
    /// `super::ExclusionElement::operator_class_parameters`). May be
    /// empty.
    pub fn parameters(&self) -> &BTreeMap<String, String> {
        &self.parameters
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_bare_operator_class_with_no_parameters() {
        let oc = OperatorClass::new("text_pattern_ops", BTreeMap::new());
        assert_eq!(oc.name(), "text_pattern_ops");
        assert!(oc.parameters().is_empty());
    }

    #[test]
    fn builds_an_operator_class_with_parameters_and_preserves_them() {
        // gist_trgm_ops(siglen=32) — confirmed live against PG 17.
        let mut parameters = BTreeMap::new();
        parameters.insert("siglen".to_string(), "32".to_string());
        let oc = OperatorClass::new("gist_trgm_ops", parameters);

        assert_eq!(oc.name(), "gist_trgm_ops");
        assert_eq!(oc.parameters().get("siglen"), Some(&"32".to_string()));
    }
}
