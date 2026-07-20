//! The real system-locale detection seam `crate::i18n::selector`'s own
//! module doc names as task 6's job: "Real system-locale detection (Qt's
//! `QLocale::system`, per plan.md) is wired by the `cxx-qt` bridge (task 6)
//! ... `resolve_active_language` takes the already-detected locale as a
//! plain `Option<&str>` parameter". This module is that wiring, and nothing
//! more — a two-line C++ helper (`i18n_system_locale.h`, since `cxx-qt-lib`
//! 0.9.1 ships no `QLocale` binding of its own: verified, no `qlocale*`
//! file anywhere under its `src`/`include` trees) plus the pure
//! normalization this file's own tests exercise without ever touching Qt.
//!
//! ## Flat, top-level placement (not nested under `i18n/`)
//!
//! This file and [`crate::i18n_bridge`] sit at `crates/ui/src/`, not inside
//! the `i18n/` module tree their names would otherwise suggest —
//! `cxx-qt-build`'s `QmlModule` requires every `.rs` file registered with it
//! to live in one single directory (a documented `cxx-qt-build` limitation
//! working around a Qt bug, <https://bugreports.qt.io/browse/QTBUG-93443>;
//! this crate's `build.rs` passes both files to the same `QmlModule` as
//! `definitions_model.rs`/`connection_manager.rs`, which already occupy that
//! one directory: `src/`). The rest of the `i18n` module tree
//! ([`crate::i18n::catalog`], [`crate::i18n::resolver`],
//! [`crate::i18n::selector`], [`crate::i18n::bridge_state`]) has no `cxx-qt`
//! bridge macro of its own and is therefore never passed to `cxx-qt-build`
//! at all, so the restriction never applies to it and it stays nested.
//!
//! ## Observability at the seam
//!
//! A recorded forward obligation from task 3's own cascade: "if the real
//! seam can emit a non-BCP-47 string, consider whether that deserves a WARN
//! at the seam." [`normalize_detected_locale`] answers that here, not in
//! `crate::i18n::selector`: an empty tag (an unset/invalid `$LANG`, worst
//! case) is `crate::i18n::selector`'s "undetectable system locale"
//! exception, but nothing about *how* it became empty is visible once it is
//! just `None` — so this is reported at WARN right here, at the boundary,
//! where the raw string is still in hand. A non-empty tag that still fails
//! to parse as BCP 47 is passed through unchanged rather than discarded —
//! `crate::i18n::selector`'s own `resolve_by_locale` already tolerates a
//! malformed tag safely (its own
//! `a_malformed_detected_locale_string_is_a_no_match_not_an_undetectable_locale`
//! test pins this down: `NoMatch`, not `UndetectableLocale`) — but the WARN
//! here still gives an operator a trail back to "the desktop environment
//! itself reported something odd," which the selector's own generic
//! `NoMatch` classification cannot distinguish from an ordinary,
//! unremarkable "no catalog for this locale" outcome.

use std::str::FromStr;

use unic_langid::LanguageIdentifier;

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[namespace = "pgschema_ui"]
    unsafe extern "C++" {
        include!("ui/src/i18n_system_locale.h");

        /// `QLocale::system().bcp47Name()` — see `i18n_system_locale.h`.
        #[cxx_name = "systemLocaleBcp47Name"]
        fn system_locale_bcp47_name() -> QString;
    }
}

/// Normalizes a raw locale-tag reading (from [`detect_system_locale`], or a
/// test) into the `Option<String>` shape
/// [`crate::i18n::selector::resolve_active_language`] expects: an empty tag
/// becomes `None` (spec.md's "Undetectable system locale" exception),
/// logged at WARN; anything else passes through as `Some`, also logged at
/// WARN first if it does not parse as a well-formed BCP 47 tag (see the
/// module doc's "Observability at the seam" section) —
/// `crate::i18n::selector` handles that case safely on its own, so this is
/// purely an extra diagnostic, never a rejection.
pub fn normalize_detected_locale(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        tracing::warn!(
            "the system locale seam (QLocale::system().bcp47Name()) reported an empty tag; \
             treating the system locale as undetectable",
        );
        return None;
    }
    if LanguageIdentifier::from_str(trimmed).is_err() {
        tracing::warn!(
            raw = %trimmed,
            "the system locale seam reported a tag that does not parse as BCP 47; passing it \
             through for the language selector's own no-match handling",
        );
    }
    Some(trimmed.to_string())
}

/// Reads the real system locale via `QLocale::system().bcp47Name()` and
/// normalizes it — the concrete `detected_locale` input
/// `crate::i18n_bridge::qobject::TranslationBridge::refresh_system_locale`
/// feeds to
/// `crate::i18n::bridge_state::TranslationBridgeState::set_detected_locale`.
pub fn detect_system_locale() -> Option<String> {
    normalize_detected_locale(&ffi::system_locale_bcp47_name().to_string())
}

#[cfg(test)]
mod tests {
    use super::normalize_detected_locale;

    #[test]
    fn an_empty_reading_normalizes_to_none() {
        assert_eq!(normalize_detected_locale(""), None);
    }

    #[test]
    fn a_reading_that_is_only_whitespace_normalizes_to_none() {
        assert_eq!(normalize_detected_locale("   "), None);
    }

    #[test]
    fn a_well_formed_tag_passes_through_unchanged() {
        assert_eq!(
            normalize_detected_locale("pt-BR"),
            Some("pt-BR".to_string())
        );
    }

    #[test]
    fn a_tag_that_does_not_parse_as_bcp_47_still_passes_through() {
        // `crate::i18n::selector::resolve_by_locale` already tolerates this
        // safely (`NoMatch`, not a panic) -- this module only adds a WARN,
        // never a rejection.
        assert_eq!(
            normalize_detected_locale("not a locale!!"),
            Some("not a locale!!".to_string())
        );
    }

    #[test]
    fn surrounding_whitespace_is_trimmed() {
        assert_eq!(
            normalize_detected_locale("  en-GB  "),
            Some("en-GB".to_string())
        );
    }
}
