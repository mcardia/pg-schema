import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The settings dialog (`specs/i18n/tasks.md` task 9): created by this
// feature — plan.md: "the settings dialog is created by this feature — i18n
// executes before theming, which later adds its own control to the same
// dialog." Today's only content is the language picker: "system" plus
// every catalog `TranslationBridge::availableLanguages` currently lists,
// each shown by its own self-declared `catalog-language-name`
// (docs/reference/translations.md's Drop-in contract).
//
// A brand-new surface, not one of connection-management's pre-existing,
// interim-English dialogs (QT-QML.md: that exception names only
// connection-management's own position-1 surfaces) — every user-visible
// string here is a catalog key from day one.
//
// Every text binding below reads `translationBridge.revision` first (the
// live-retranslate idiom plan.md's bridge singleton establishes: "every QML
// text binding references revision so bumping it ... re-evaluates all
// visible text"), so a live language switch re-renders this dialog's own
// copy too, not only the surfaces task 10 migrates later.
Dialog {
    id: root

    required property TranslationBridge translationBridge

    // The picker's own identifier for "follow the system locale" — matches
    // `TranslationBridge::currentLanguageOverride`'s own vocabulary exactly
    // (`crates/ui/src/i18n_bridge.rs`'s `SYSTEM_OVERRIDE_IDENTIFIER`).
    readonly property string systemIdentifier: "system"

    // One-shot, read when the dialog opens: spec.md's stale-override
    // exception ("fall back to system behavior with a notice") is a
    // startup-time condition that can only become true again after a fresh
    // app start with a newly-stale persisted value. Picking any entry below
    // (system or a live catalog) always resolves to a non-stale override,
    // so clearing this locally the moment the user picks anything is exact,
    // not an approximation: this picker only ever offers currently
    // registered identifiers or "system", and neither can ever be stale.
    property bool staleOverride: false

    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("settings-dialog-title");
    }
    modal: true
    standardButtons: Dialog.Close

    // The picker's own selection source (i18n task 9's F2 polish, closed by
    // task 11): while the persisted override is stale, `currentLanguageOverride()`
    // still reports the raw, no-longer-registered identifier, which
    // `indexOfValue` below can never find in a model that only ever lists
    // "system" plus currently-registered catalogs — visually leaving the
    // combo unselected even though the resolved behavior is already
    // "system" (spec.md's own stale-override fallback). Substituting
    // `systemIdentifier` here whenever the override is stale — checked
    // fresh, not cached — makes the combo visually default to "System" to
    // match, both at initial construction and after any later rebuild.
    function effectiveOverrideIdentifier() {
        return root.translationBridge.hasStaleLanguageOverride() ? root.systemIdentifier : root.translationBridge.currentLanguageOverride();
    }

    onOpened: {
        root.staleOverride = root.translationBridge.hasStaleLanguageOverride();
        languageCombo.currentIndex = languageCombo.indexOfValue(root.effectiveOverrideIdentifier());
    }

    // "system" first, then every registered catalog
    // (`TranslationBridge::availableLanguages`) — spec.md: "Settings offer
    // 'system' plus every registered catalog." The "system" label is its
    // own `tr()` lookup, done here rather than on the Rust side, so the i18n
    // completeness gate's QML scanner (`crates/ui/tests/i18n_completeness_gate.rs`)
    // sees the literal reference the same way it sees every other key in
    // this file.
    function languageOptions() {
        root.translationBridge.revision;
        const systemOption = {
            "identifier": root.systemIdentifier,
            "displayName": root.translationBridge.tr("settings-language-system-option")
        };
        const catalogs = root.translationBridge.availableLanguages();
        return [systemOption].concat(catalogs);
    }

    contentItem: ColumnLayout {
        spacing: 8

        Label {
            id: staleOverrideLabel

            Layout.fillWidth: true
            visible: root.staleOverride
            text: {
                root.translationBridge.revision;
                return root.translationBridge.tr("settings-language-stale-override-notice");
            }
            wrapMode: Text.WordWrap
        }

        Label {
            id: languagePickerLabel

            text: {
                root.translationBridge.revision;
                return root.translationBridge.tr("settings-language-picker-label");
            }
        }

        ComboBox {
            id: languageCombo

            Layout.fillWidth: true
            textRole: "displayName"
            valueRole: "identifier"
            model: root.languageOptions()

            // Fires on the initial binding evaluation too (Component
            // completion), not only on a later live switch — this single
            // handler both preselects the picker on open and re-syncs it
            // whenever `languageOptions()` rebuilds the model on a
            // `revision` bump.
            onModelChanged: languageCombo.currentIndex = languageCombo.indexOfValue(root.effectiveOverrideIdentifier())

            onActivated: {
                const identifier = languageCombo.currentValue;
                if (identifier === root.systemIdentifier) {
                    root.translationBridge.setLanguageOverrideSystem();
                } else {
                    root.translationBridge.setLanguageOverrideSpecific(identifier);
                }
                root.staleOverride = false;
            }
        }
    }
}
