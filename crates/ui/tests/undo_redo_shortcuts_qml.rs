//! The undo/redo Ctrl+Z / Ctrl+Shift+Z routing test (`specs/undo-history/
//! tasks.md` task 6, plan.md's own test-strategy row: "QML test: Ctrl+Z
//! routing — workspace vs focused text field; disabled entries inert").
//! Proves spec.md's acceptance criteria 5 ("its menu entry and shortcut are
//! disabled — triggering them does nothing") and 6 ("with focus inside an
//! active text-editing control ... the field's own editing undo applies
//! instead") through a real, offscreen `QQmlApplicationEngine` loading the
//! actual shipped `crates/ui/qml/UndoRedoController.qml` component — not an
//! ad hoc mimic of it (unlike `crates/ui/tests/i18n_qml_smoke.rs`'s own
//! `SettingsDialog.qml` stand-in, which avoids the real `Dialog` only
//! because reaching its nested `ComboBox` needs `objectName`-based
//! `findChild` lookups this project's QML never sets — no such obstacle
//! exists here: `UndoRedoController` is a plain, non-visual `QtObject`
//! exposing two `Action` properties directly).
//!
//! ## Why this test sends real, synthetic key events
//!
//! `UndoRedoController.qml`'s own module doc argues that acceptance
//! criterion 6 is satisfied by construction: Qt Quick's own two-phase key
//! dispatch gives a focused, editable `TextField`/`TextArea` first refusal
//! over any `Action`/`Shortcut`-context match, via the `ShortcutOverride`
//! event such a control accepts before Qt's shortcut map is ever consulted.
//! That claim is a statement about Qt's own engine behavior, not about code
//! this crate writes — the only way to actually prove it, rather than merely
//! assert it in a comment, is to deliver a real Ctrl+Z to a real, focused
//! `TextField` inside a real `QQuickWindow` and observe whether the
//! workspace bridge moved. `crates/ui/src/qml_test_qobject_variant.rs`'s
//! [`ui::qml_test_qobject_variant::send_undo_shortcut`]/
//! [`ui::qml_test_qobject_variant::send_redo_shortcut`] do exactly that,
//! built on the public, documented `QTest::keyClick(QWindow*, Qt::Key,
//! Qt::KeyboardModifiers)` — the same low-level entry point `QtTest`'s own
//! `TestCase.keyClick` QML type uses, which drives Qt's real
//! `ShortcutOverride`-then-shortcut-map-then-plain-key-event pipeline, not a
//! hand-rolled approximation of it (see that file's own header,
//! `qml_test_qobject_variant.h`, for the full C++-side rationale). This
//! sidesteps the alternative of calling `Action.trigger()` directly, whose
//! own enabled-vs-programmatic-trigger semantics this crate has no need to
//! take a position on (`UndoRedoController.qml`'s own doc): a real key event
//! delivered through Qt's real dispatch answers both criteria 5 and 6 with
//! the exact same mechanism, with no such ambiguity.
//!
//! ## Two documents, one process, one `QGuiApplication`
//!
//! Qt allows only one `QGuiApplication` per process, and a plain `cargo
//! test` run executes every `#[test]` in one integration-test file inside
//! the same process by default — `crates/ui/tests/i18n_qml_smoke.rs`'s own
//! module doc has the full rationale, verified empirically before that file
//! settled on merging its own proofs into one `#[test]`. This file follows
//! the same rule: exactly one `#[test]` function, in its own new file (never
//! added to `i18n_qml_smoke.rs`, which already owns its one
//! `QGuiApplication`-constructing test).
//!
//! Within that single test, **two** QML documents are loaded into the
//! **same** engine — [`OUTSIDE_TEXT_FIELD_QML`] (a plain, non-text-editing
//! `Item`) and [`INSIDE_TEXT_FIELD_QML`] (a `TextField`) — rather than one
//! document with a runtime focus toggle. Nothing this crate exposes lets
//! Rust invoke an arbitrary QML function on an already-loaded document (no
//! generic `QMetaObject::invokeMethod` binding exists here, mirroring
//! `crates/ui/tests/i18n_qml_smoke.rs`'s own "no `objectName`-based
//! `findChild`" constraint), so switching which control holds focus
//! mid-test is only reachable by loading a *second* document whose own
//! `Component.onCompleted` already places focus where a given assertion
//! needs it. Both documents share the *same* `UndoHistoryBridge`,
//! `TranslationBridge`, and [`QmlSmokeProbe`] instances (handed to each
//! `load_data` call's own `set_initial_properties`), so the workspace
//! history built up against the first document carries forward, unbroken,
//! into the second, and every value either document reports lands in the
//! same probe.
//!
//! ## Cascade amendments (post-first-pass)
//!
//! This file was reviewed after its first landing; three gaps were found in
//! the *test*, not the production QML, and closed here — no production-code
//! change resulted. All three reuse the *existing*
//! [`ui::qml_smoke_probe::qobject::QmlSmokeProbe`], wired into both
//! documents exactly the way `i18n_qml_smoke.rs` already wires it: no new
//! probe, no new bridge file, no `build.rs` change.
//!
//! - **The task line's own "enablement binding" deliverable had zero direct
//!   coverage.** Nothing asserted `undoAction.enabled`/`redoAction.enabled`
//!   themselves tracked `bridge.canUndo`/`canRedo` — only the *downstream*
//!   effect (whether the bridge moved) was checked. [`OUTSIDE_TEXT_FIELD_QML`]
//!   now reports both `Action`s' `enabled` and resolved `text` through the
//!   probe on every change, and the test asserts them across the same
//!   commit/undo/redo sequence criterion 5 already exercises.
//! - **The two inert-shortcut arms (criterion 5) could not falsify a broken
//!   enablement gate.** `History::undo`/`redo` are themselves no-ops at the
//!   bottom/top of the stack, independent of whether the `Action`'s
//!   `enabled` gate ever ran — so "canUndo/canRedo did not change" is
//!   consistent with *either* "the gate correctly blocked `onTriggered`" or
//!   "the gate is broken, `onTriggered` fired anyway, and the no-op came
//!   from `History` instead." [`OUTSIDE_TEXT_FIELD_QML`] now also reports a
//!   `triggered`-fired counter per `Action` (via `Connections`), and the two
//!   inert arms assert that counter stayed put — a direct observation of
//!   whether `onTriggered` ran at all, not an inference from its side
//!   effect.
//! - **The deferral half of criterion 6 proved only the negative** (the
//!   workspace bridge did not move) **, never the positive spec.md itself
//!   names** ("the field's own editing undo applies instead").
//!   [`INSIDE_TEXT_FIELD_QML`]'s already-seeded `field.insert(0, "x")` now
//!   also reports `field.text` through the probe, and the test asserts it
//!   actually reverts to `""` after `send_undo_shortcut(inside_window)` —
//!   proof the key genuinely reached the field's own undo, not merely that
//!   it matched no shortcut and was silently dropped.
//!
//! A fourth, unrelated bug in [`load_root`] itself (not a coverage gap) was
//! fixed in the same pass — see that function's own doc.

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::workspace_state::{
    AggregateId, LayoutVersion, ModelVersion, Stamp, WorkspaceState,
};
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::{
    qobject_to_qvariant, send_redo_shortcut, send_undo_shortcut, show_window_for_key_injection,
};
use ui::undo_bridge::qobject::UndoHistoryBridge;

/// A no-op sink — mirrors `crates/ui/tests/i18n_qml_smoke.rs`'s own
/// identically-named/identically-justified fixture: this test never drives a
/// settings-style override change through the bridge's own persistence path,
/// only the resolved active language, which needs no persister attached.
struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

/// A window hosting a single, plain `Item` (no text-editing behavior of its
/// own) that grabs active focus on load — the "outside a text field" half of
/// acceptance criteria 5 and 6. Mounts the real, shipped
/// `UndoRedoController.qml` component directly, and reports both `Action`s'
/// `enabled`/`text` plus a per-`Action` `triggered`-fired counter through
/// the probe (see the module doc's "Cascade amendments" section) — every
/// report uses `root.probe.record(key, value)`, the same `QmlSmokeProbe`
/// invokable `crates/ui/tests/i18n_qml_smoke.rs`'s own test document already
/// calls.
const OUTSIDE_TEXT_FIELD_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 100
    height: 100

    required property UndoHistoryBridge bridge
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    property int undoTriggeredCount: 0
    property int redoTriggeredCount: 0

    property bool undoEnabled: controller.undoAction.enabled
    property string undoText: controller.undoAction.text
    property bool redoEnabled: controller.redoAction.enabled
    property string redoText: controller.redoAction.text

    onUndoEnabledChanged: root.probe.record("undo-enabled", root.undoEnabled ? "true" : "false")
    onUndoTextChanged: root.probe.record("undo-text", root.undoText)
    onRedoEnabledChanged: root.probe.record("redo-enabled", root.redoEnabled ? "true" : "false")
    onRedoTextChanged: root.probe.record("redo-text", root.redoText)

    UndoRedoController {
        id: controller
        bridge: root.bridge
        translationBridge: root.translationBridge
    }

    Connections {
        target: controller.undoAction
        function onTriggered() {
            root.undoTriggeredCount += 1;
            root.probe.record("undo-triggered-count", root.undoTriggeredCount.toString());
        }
    }

    Connections {
        target: controller.redoAction
        function onTriggered() {
            root.redoTriggeredCount += 1;
            root.probe.record("redo-triggered-count", root.redoTriggeredCount.toString());
        }
    }

    Item {
        id: plainItem
        anchors.fill: parent
        Component.onCompleted: plainItem.forceActiveFocus()
    }

    Component.onCompleted: {
        root.probe.record("undo-enabled", root.undoEnabled ? "true" : "false");
        root.probe.record("undo-text", root.undoText);
        root.probe.record("redo-enabled", root.redoEnabled ? "true" : "false");
        root.probe.record("redo-text", root.redoText);
        root.probe.record("undo-triggered-count", root.undoTriggeredCount.toString());
        root.probe.record("redo-triggered-count", root.redoTriggeredCount.toString());
    }
}
"#;

/// A window hosting a single, focused `TextField` with genuinely undoable
/// content of its own — the "inside a text field" half of acceptance
/// criterion 6. Mounts the same real `UndoRedoController.qml` component and
/// reports `field.text` through the probe on every change (see the module
/// doc's "Cascade amendments" section) — the positive half of criterion 6's
/// "the field's own editing undo applies instead."
const INSIDE_TEXT_FIELD_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 100
    height: 100

    required property UndoHistoryBridge bridge
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    UndoRedoController {
        bridge: root.bridge
        translationBridge: root.translationBridge
    }

    TextField {
        id: field
        anchors.fill: parent
        onTextChanged: root.probe.record("field-text", field.text)
        Component.onCompleted: {
            field.forceActiveFocus();
            // A real edit, so the field's own internal undo stack is
            // genuinely non-empty, and so `field.text` has a value to revert
            // *from* -- the positive-control assertion below reads exactly
            // this transition back out through the probe.
            field.insert(0, "x");
        }
    }
}
"#;

/// Builds a real, `configure`d `TranslationBridge` over the real shipped
/// catalogs — mirrors `crates/ui/tests/i18n_qml_smoke.rs`'s own
/// `configured_bridge` exactly (duplicated rather than shared: both files
/// are independent integration-test binaries, and this is a handful of
/// lines, not a shared crate's worth — the same "duplicated ... rather than
/// shared across the crate boundary" call `crates/ui/src/
/// qml_test_qobject_variant.h`'s own module doc makes for an unrelated pair
/// of small helpers).
fn configured_translation_bridge() -> cxx::UniquePtr<TranslationBridge> {
    let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
    let resolver = Arc::new(Resolver::new());
    let persister: Arc<dyn LanguageOverridePersister> = Arc::new(NoopPersister);

    let mut bridge = TranslationBridge::new();
    bridge.pin_mut().configure(
        registry,
        resolver,
        LanguageOverride::Specific("en".to_string()),
        None,
        persister,
    );
    bridge
}

/// A `WorkspaceState` with one model aggregate at `stamp` — mirrors
/// `crates/ui/src/undo_bridge.rs`'s own test helper of the same shape
/// (duplicated for the same reason as [`configured_translation_bridge`]
/// above: an integration test cannot reach a sibling file's `#[cfg(test)]`
/// module).
fn state(stamp: u64) -> WorkspaceState {
    WorkspaceState {
        model: ModelVersion::new().set(AggregateId::new("t1"), Stamp::new(stamp)),
        layout: LayoutVersion::new(),
    }
}

/// Loads `qml` as a fresh root document into `engine`, applying
/// `properties` as its initial properties, and returns the raw `*mut
/// QObject` `QQmlApplicationEngine::objectCreated` reported for it — panics
/// if loading failed.
///
/// `objectCreated`'s own documented contract is "if loading was successful,
/// `object` contains a pointer to the loaded object, otherwise the pointer
/// is null" — a load *failure* is reported as a call with a **null**
/// `qobject`, not as the signal never firing at all. An earlier version of
/// this function stored `Some(qobject as usize)` unconditionally, so a null
/// pointer became `Some(0)`, the `.expect` below saw a `Some` and passed it
/// straight through, and the failure resurfaced only much later, at
/// `show_window_for_key_injection`'s own null check, under a misleading
/// "must be a real QWindow" message that had nothing to do with the actual
/// load failure. Only a genuinely successful load (a non-null `qobject`) is
/// stored now, so a failed load correctly falls through to this function's
/// own `.expect` and its own, accurate diagnostic.
///
/// The pointer is round-tripped through a plain `usize` inside the
/// `Arc<Mutex<..>>`, not stored as the raw pointer itself: a raw pointer is
/// neither `Send` nor `Sync`, and this sidesteps needing to establish
/// whether `on_object_created`'s closure bound requires either — sound here
/// regardless, since the pointer is only ever read back on this same
/// thread, after `load_data` has already returned (Qt's `DirectConnection`
/// default delivers `objectCreated` synchronously, before `loadData`'s own
/// "the object tree defined by data is instantiated immediately" contract is
/// satisfied — the same synchronous-delivery assumption
/// `i18n_qml_smoke.rs`'s own `on_object_created` use already relies on).
fn load_root(
    mut engine: Pin<&mut QQmlApplicationEngine>,
    qml: &str,
    url: &str,
    properties: &QMap<QMapPair_QString_QVariant>,
) -> *mut cxx_qt::QObject {
    engine.as_mut().set_initial_properties(properties);

    let captured: Arc<Mutex<Option<usize>>> = Arc::new(Mutex::new(None));
    let captured_clone = Arc::clone(&captured);
    let _guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            if !qobject.is_null() {
                *captured_clone.lock().unwrap() = Some(qobject as usize);
            }
        });
    engine
        .as_mut()
        .load_data(&QByteArray::from(qml.as_bytes()), &QUrl::from(url));

    let raw = captured.lock().unwrap().expect(
        "the QML test document failed to load (QQmlApplicationEngine::objectCreated reported a \
         null object) — see stderr above for the QML engine's own diagnostic",
    );
    raw as *mut cxx_qt::QObject
}

/// Reads back `key` from `probe`, panicking with a clear message if nothing
/// was ever recorded under it — every call site below expects a value to
/// already be present (the QML side records eagerly, in `Component.onCompleted`
/// and on every subsequent change), so a missing key is this test's own bug,
/// not a legitimate "not yet reported" state to tolerate silently.
fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn ctrl_z_and_ctrl_shift_z_route_to_workspace_undo_outside_a_text_field_and_defer_to_it_inside_one()
{
    // SAFETY: see `crates/ui/tests/i18n_qml_smoke.rs`'s own identical
    // `QT_QPA_PLATFORM` note — one `#[test]` in this file, one process under
    // `cargo-nextest` (TESTING.md's primary runner) regardless.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut translation_bridge = configured_translation_bridge();
    let mut undo_bridge = UndoHistoryBridge::new();
    let mut probe = QmlSmokeProbe::new();

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };
    let _app = app; // keep the application object alive for the engine below

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("bridge"),
        qobject_to_qvariant(undo_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );

    // --- Document A: a plain Item outside any text-editing control --------
    let outside_window = load_root(
        engine.as_mut(),
        OUTSIDE_TEXT_FIELD_QML,
        "file:///undo_redo_shortcuts_outside.qml",
        &initial_properties,
    );
    assert!(
        unsafe { show_window_for_key_injection(outside_window) },
        "the outside-text-field document's root must be a real QWindow"
    );

    // The i18n binding renders real, non-empty catalog text at runtime (the
    // static completeness/no-literal-strings gates only prove the *key*
    // exists) — checked once, since neither label changes across this
    // sequence.
    assert_eq!(recorded(&mut probe, "undo-text"), "Undo");
    assert_eq!(recorded(&mut probe, "redo-text"), "Redo");

    // (criterion 5, enablement binding) A fresh bridge has nothing to undo
    // or redo — both Actions must report disabled through the real QML
    // binding, not merely through the Rust-side bridge state.
    assert!(!undo_bridge.can_undo());
    assert!(!undo_bridge.can_redo());
    assert_eq!(recorded(&mut probe, "undo-enabled"), "false");
    assert_eq!(recorded(&mut probe, "redo-enabled"), "false");

    // (criterion 5, inert arm 1) The shortcut must be inert -- and,
    // decisively, `onTriggered` itself must never have fired (not merely
    // "the bridge happened not to move", which `History::undo`'s own
    // bottom-of-stack no-op would leave equally true even if the enablement
    // gate were broken).
    unsafe { send_undo_shortcut(outside_window) };
    assert!(
        !undo_bridge.can_undo(),
        "a disabled undo shortcut must stay inert — canUndo must not have flipped"
    );
    assert_eq!(
        recorded(&mut probe, "undo-triggered-count"),
        "0",
        "the undo Action's onTriggered must never have fired while disabled"
    );

    // Make undo/redo available: two commits, cursor at the top.
    undo_bridge.pin_mut().commit(state(1));
    undo_bridge.pin_mut().commit(state(2));
    assert!(undo_bridge.can_undo());
    assert!(!undo_bridge.can_redo());
    assert_eq!(recorded(&mut probe, "undo-enabled"), "true");
    assert_eq!(recorded(&mut probe, "redo-enabled"), "false");

    // (criterion 6, working half) Outside a text field, Ctrl+Z routes to
    // workspace undo.
    unsafe { send_undo_shortcut(outside_window) };
    assert!(
        !undo_bridge.can_undo(),
        "workspace undo must have fired — canUndo must have flipped to false"
    );
    assert!(undo_bridge.can_redo());
    assert_eq!(
        recorded(&mut probe, "undo-triggered-count"),
        "1",
        "the undo Action's onTriggered must have fired exactly once"
    );
    assert_eq!(recorded(&mut probe, "undo-enabled"), "false");
    assert_eq!(recorded(&mut probe, "redo-enabled"), "true");

    // Outside a text field, Ctrl+Shift+Z routes to workspace redo.
    unsafe { send_redo_shortcut(outside_window) };
    assert!(undo_bridge.can_undo());
    assert!(
        !undo_bridge.can_redo(),
        "workspace redo must have fired — canRedo must have flipped to false"
    );
    assert_eq!(recorded(&mut probe, "redo-triggered-count"), "1");
    assert_eq!(recorded(&mut probe, "undo-enabled"), "true");
    assert_eq!(recorded(&mut probe, "redo-enabled"), "false");

    // (criterion 5, inert arm 2) Nothing left to redo — inert, and,
    // decisively, `onTriggered` must not have fired again (still "1", not
    // "2") even though this arm runs against a non-empty, 2-entry history
    // (the exact case that distinguishes this proof from a vacuous one over
    // an empty history).
    unsafe { send_redo_shortcut(outside_window) };
    assert!(undo_bridge.can_undo());
    assert!(
        !undo_bridge.can_redo(),
        "a disabled redo shortcut must stay inert — canRedo must not have flipped"
    );
    assert_eq!(
        recorded(&mut probe, "redo-triggered-count"),
        "1",
        "the redo Action's onTriggered must not have fired again while disabled"
    );

    // Build a history with both directions simultaneously available before
    // moving to the focused-text-field document: commit a third entry, then
    // step back one directly through the Rust bridge (not through the QML
    // engine — this is test setup, not part of what is under test). Cursor
    // now sits in the middle of a 3-entry history: canUndo and canRedo are
    // both true, so the same document can prove deferral for undo *and*
    // redo without a third QML document.
    undo_bridge.pin_mut().commit(state(3));
    undo_bridge.pin_mut().undo();
    assert!(
        undo_bridge.can_undo(),
        "sanity: one entry precedes this one"
    );
    assert!(undo_bridge.can_redo(), "sanity: one entry follows this one");

    // --- Document B: a focused TextField with its own undoable edit -------
    let inside_window = load_root(
        engine.as_mut(),
        INSIDE_TEXT_FIELD_QML,
        "file:///undo_redo_shortcuts_inside.qml",
        &initial_properties,
    );
    assert!(
        unsafe { show_window_for_key_injection(inside_window) },
        "the focused-text-field document's root must be a real QWindow"
    );
    assert_eq!(
        recorded(&mut probe, "field-text"),
        "x",
        "sanity: the field's own seeded edit must have landed before any shortcut is sent"
    );

    // (criterion 6, deferral half — undo) With the TextField focused, Ctrl+Z
    // must be left to the field's own editing undo: the workspace bridge
    // must NOT move (canUndo/canRedo stay exactly where they were), *and*
    // the field's own text must actually revert — the positive control a
    // pure "the bridge did not move" assertion cannot provide on its own (a
    // key that matched no shortcut context at all and was silently dropped
    // would look identical to a correctly deferred one under that
    // assertion alone).
    unsafe { send_undo_shortcut(inside_window) };
    assert!(
        undo_bridge.can_undo(),
        "workspace undo must not have fired while a text field has focus"
    );
    assert!(
        undo_bridge.can_redo(),
        "workspace undo must not have fired while a text field has focus"
    );
    assert_eq!(
        recorded(&mut probe, "field-text"),
        "",
        "the field's own editing undo must actually have reverted its text — proof the key \
         reached the field rather than being silently dropped"
    );

    // Same deferral, for Ctrl+Shift+Z / redo.
    unsafe { send_redo_shortcut(inside_window) };
    assert!(
        undo_bridge.can_undo(),
        "workspace redo must not have fired while a text field has focus"
    );
    assert!(
        undo_bridge.can_redo(),
        "workspace redo must not have fired while a text field has focus"
    );
}
