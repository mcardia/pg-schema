//! Wires the i18n translation bridge into the composition root
//! (`specs/i18n/tasks.md` task 9): the one place `crates/app` maps between
//! `ui::i18n::selector::LanguageOverride` and
//! `adapter_config::LanguageOverrideValue` — `docs/reference/app-config.md`'s
//! own "wiring boundary" for the "Language override" concern ("the two
//! enums meet and get mapped to each other"), since neither `ui` nor
//! `adapter-config` may depend on the other
//! (`crates/adapter-config/src/language_override.rs`'s own module doc). The
//! converse direction is equally true and is why
//! `ui::i18n::bridge_state::LanguageOverridePersister` exists at all: a
//! dependency-inversion seam `ui` defines and this crate implements, rather
//! than `ui` importing `adapter-config` directly (that module's own
//! "Persisting a settings-driven override change" section has the full
//! rationale).
//!
//! [`ConfigLanguageOverridePersister`] is the real `LanguageOverridePersister`
//! implementation `main()` hands to `TranslationBridge::configure`: every
//! settings-driven override change reaches it exactly once
//! (`ui::i18n::bridge_state::TranslationBridgeState::set_override`'s own
//! contract), and it persists through the real
//! `adapter_config::JsonLanguageOverrideStore`. A save failure is logged at
//! ERROR (`docs/standards/logging-errors.md`: "an operation failed ...
//! includes actionable detail") and otherwise swallowed — the trait's own
//! contract forbids panicking, and spec.md's "Settings language picker"
//! exception only covers a corrupt/missing *load* falling back to "system"
//! silently, not a *save* failure; no acceptance criterion asks for a new
//! UI-facing notice on a save failure, so this stays a log-only path.

use adapter_config::{JsonLanguageOverrideStore, LanguageOverrideValue};
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::selector::LanguageOverride;

/// `adapter_config::LanguageOverrideValue` → `ui::i18n::selector::LanguageOverride`,
/// one to one — the initial value `main()` feeds to
/// `TranslationBridge::configure`, after loading it via
/// `JsonLanguageOverrideStore::load`.
pub fn to_ui_override(value: LanguageOverrideValue) -> LanguageOverride {
    match value {
        LanguageOverrideValue::System => LanguageOverride::System,
        LanguageOverrideValue::Specific(identifier) => LanguageOverride::Specific(identifier),
    }
}

/// The converse mapping, `ui` → `adapter_config` — every settings-driven
/// change [`ConfigLanguageOverridePersister::persist`] saves.
fn to_adapter_value(override_: &LanguageOverride) -> LanguageOverrideValue {
    match override_ {
        LanguageOverride::System => LanguageOverrideValue::System,
        LanguageOverride::Specific(identifier) => {
            LanguageOverrideValue::Specific(identifier.clone())
        }
    }
}

/// Wraps the real `JsonLanguageOverrideStore` as a
/// `ui::i18n::bridge_state::LanguageOverridePersister` — see the module doc
/// for the full rationale.
pub struct ConfigLanguageOverridePersister {
    store: JsonLanguageOverrideStore,
}

impl ConfigLanguageOverridePersister {
    pub fn new(store: JsonLanguageOverrideStore) -> Self {
        Self { store }
    }
}

impl LanguageOverridePersister for ConfigLanguageOverridePersister {
    fn persist(&self, override_: &LanguageOverride) {
        let value = to_adapter_value(override_);
        if let Err(error) = self.store.save(&value) {
            tracing::error!(
                error = %error,
                "failed to persist the language override; the choice will not survive a restart",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cxx_qt_lib::QString;

    use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
    use ui::i18n::resolver::Resolver;
    use ui::i18n_bridge::qobject::TranslationBridge;

    use super::*;

    #[test]
    fn to_ui_override_maps_system_and_specific_one_to_one() {
        assert_eq!(
            to_ui_override(LanguageOverrideValue::System),
            LanguageOverride::System
        );
        assert_eq!(
            to_ui_override(LanguageOverrideValue::Specific("pt-BR".to_string())),
            LanguageOverride::Specific("pt-BR".to_string())
        );
    }

    #[test]
    fn to_adapter_value_maps_system_and_specific_one_to_one() {
        assert_eq!(
            to_adapter_value(&LanguageOverride::System),
            LanguageOverrideValue::System
        );
        assert_eq!(
            to_adapter_value(&LanguageOverride::Specific("pt-BR".to_string())),
            LanguageOverrideValue::Specific("pt-BR".to_string())
        );
    }

    #[test]
    fn persist_writes_through_to_the_real_store() {
        let tmp = tempfile::tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(tmp.path());
        let persister = ConfigLanguageOverridePersister::new(store);

        persister.persist(&LanguageOverride::Specific("pt-BR".to_string()));

        let reloaded = JsonLanguageOverrideStore::new(tmp.path()).load().unwrap();
        assert_eq!(
            reloaded,
            LanguageOverrideValue::Specific("pt-BR".to_string())
        );
    }

    #[test]
    fn persist_of_system_writes_the_sentinel_through_to_the_real_store() {
        let tmp = tempfile::tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(tmp.path());
        // Pre-seed a specific value so a `System` persist is a real,
        // observable overwrite, not a no-op against an already-default file.
        store
            .save(&LanguageOverrideValue::Specific("pt-BR".to_string()))
            .unwrap();
        let persister =
            ConfigLanguageOverridePersister::new(JsonLanguageOverrideStore::new(tmp.path()));

        persister.persist(&LanguageOverride::System);

        let reloaded = JsonLanguageOverrideStore::new(tmp.path()).load().unwrap();
        assert_eq!(reloaded, LanguageOverrideValue::System);
    }

    /// End-to-end: a real `TranslationBridge` QObject, `configure`d with a
    /// real `ConfigLanguageOverridePersister`, actually persists a
    /// settings-driven change through to disk — mirrors
    /// `crates/app/src/composition.rs`'s own precedent for constructing a
    /// real QObject in exactly this kind of cross-boundary regression
    /// fence (a pure-state-level test cannot prove `configure` actually
    /// threads the persister through correctly).
    #[test]
    fn configuring_the_real_translation_bridge_persists_a_settings_driven_change_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let store = JsonLanguageOverrideStore::new(tmp.path());
        let persister: Arc<dyn LanguageOverridePersister> =
            Arc::new(ConfigLanguageOverridePersister::new(store));
        let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
        let resolver = Arc::new(Resolver::new());

        let mut bridge = TranslationBridge::new();
        bridge.pin_mut().configure(
            registry,
            resolver,
            LanguageOverride::System,
            Some("en".to_string()),
            persister,
        );

        bridge
            .pin_mut()
            .set_language_override_specific(&QString::from("pt-BR"));

        let reloaded = JsonLanguageOverrideStore::new(tmp.path()).load().unwrap();
        assert_eq!(
            reloaded,
            LanguageOverrideValue::Specific("pt-BR".to_string()),
            "the settings-driven change made through the real QObject must reach disk"
        );
    }
}
