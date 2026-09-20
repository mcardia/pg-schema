//! The `cxx-qt` bridge for the undo/redo controller
//! (`specs/undo-history/tasks.md` task 5): `canUndo`/`canRedo` properties
//! for menu/shortcut enablement (spec.md's "UI triggers and enablement"
//! FR), `undo()`/`redo()` invokables, and the stamp-diff change-emission
//! signal a restore fires (spec.md's "Change-detection bridge" FR). See
//! `crate::undo_state` for the actual logic — this file converts boundary
//! types and emits the Qt-visible property/signal changes; it makes no
//! undo/redo decision of its own (mirrors every other bridge in this crate:
//! `crate::i18n_bridge`, `crate::connection_manager`,
//! `crate::definitions_model`).
//!
//! ## No `configure()` step
//!
//! Unlike this crate's other bridges — which wrap an injected
//! `Arc<dyn Port>` (a `SecretStore`, a `DbGateway`, a shared catalog
//! registry) and so start unconfigured until the composition root wires
//! one in — [`crate::undo_state::UndoHistoryState`] needs no external
//! dependency: it only wraps `pg_schema_core::history::History<WorkspaceState>`,
//! which is `Default`-constructible on its own. `UndoHistoryBridgeRust`
//! therefore derives `Default` directly and is immediately usable the
//! moment [`qobject::UndoHistoryBridge::new`] returns — no
//! `configure`/"must be called before use" panic path exists here at all.
//!
//! ## `commit` and `reset_to_baseline` are plain Rust methods, not `#[qinvokable]`
//!
//! [`qobject::UndoHistoryBridge::commit`] takes a
//! `pg_schema_core::workspace_state::WorkspaceState` — a `crates/core`
//! domain value with no Qt boundary representation (it nests `BTreeMap`s
//! keyed by a newtype), so QML has no way to construct one and no reason
//! to. It is the entry point *other Rust code* pushes a new snapshot
//! through — model-editing's "one snapshot per confirmed edit",
//! diagram-layout's move/arrangement-reset snapshots, and this task's own
//! bridge unit tests below — mirroring how `configure` on the sibling
//! bridges is a plain method QML never calls either
//! (`crate::i18n_bridge`'s "Configuring before use" section applies the
//! identical reasoning to a different kind of plain-Rust entry point).
//!
//! [`qobject::UndoHistoryBridge::reset_to_baseline`] (ADR-011's
//! reset-on-sync) is a plain Rust method for the same reason, not because
//! its parameters are Qt-unrepresentable — it takes none — but because of
//! *who* calls it: a successful sync is a backend event live-sync's own
//! composition wiring (a later feature) observes and reacts to in Rust,
//! never a QML user action, so this bridge exposes no QML-callable surface
//! for it at all. `undo`/`redo` stay `#[qinvokable]`: those genuinely are
//! user actions QML triggers (task 6's Edit-menu entries and Ctrl+Z/
//! Ctrl+Shift+Z shortcuts).
//!
//! ## The stamp-diff signal's payload shape
//!
//! `restored(changedModelIds, changedLayoutIds)` carries two `QStringList`s
//! — the model and layout `AggregateId`s
//! `pg_schema_core::workspace_state::WorkspaceState::changed_since`
//! reported, independently, exactly as
//! `pg_schema_core::workspace_state::WorkspaceStateDiff` already splits
//! them. `QStringList` (not the more generic `QList<QVariant>` this crate's
//! `i18n_bridge` uses for a list of *structured* rows) is the natural fit
//! here: every element is already a bare string identifier, and
//! `QStringList` is what QML/JS sees as a plain array of strings with no
//! further per-element unpacking needed — `docs/standards/CXX-QT.md`'s
//! "Use `cxx_qt_lib` types ... at the boundary; convert to/from domain
//! types at the bridge edge" applied literally: [`AggregateId`] (a
//! `crates/core` domain newtype) is converted to `QString` only at
//! [`aggregate_ids_to_qstringlist`], the one place this file touches it.
//! Two independent lists were chosen over one combined/tagged list so a
//! future model view-model and a future layout view-model can each bind to
//! (or be handed) only the half of the payload it cares about, with no
//! client-side filtering by a "kind" field.
//!
//! ## Emission is decided by `crate::undo_state`, computed by `core`
//!
//! [`qobject::UndoHistoryBridge::undo`]/[`qobject::UndoHistoryBridge::redo`]
//! call [`crate::undo_state::UndoHistoryState::undo`]/`::redo`, which
//! return `Some(diff)` only on an actual (non-no-op) move — the *outgoing*
//! state (current before the move) diffed against the *incoming* one
//! (current after), via
//! `pg_schema_core::workspace_state::WorkspaceState::changed_since` called
//! from `crate::undo_state` (see that module's own doc for the exact
//! sequence). This file never calls `changed_since` itself and never
//! re-derives "what changed" from the two states on its own — it only
//! decides, from the `Option` it receives, whether to call
//! [`Self::emit_restored`] at all. A no-op (bottom/top) returns `None`:
//! `restored` is not emitted, and — because no cursor move happened —
//! `canUndo`/`canRedo` cannot have changed either (spec.md: "the UI never
//! offers it").
//!
//! ## `canUndo`/`canRedo` notify only on an actual change
//!
//! [`qobject::UndoHistoryBridge::sync_availability`] simply re-derives both
//! properties from [`UndoHistoryState`] after every mutating call and hands
//! them, unconditionally, to the generated `set_can_undo`/`set_can_redo`
//! setters — the only sanctioned way to mutate a `#[qproperty]`
//! (`docs/standards/CXX-QT.md`: "mutate only via the generated setters").
//! No manual equality guard is needed here: `cxx-qt`'s own generated setter
//! already compares against the current value and returns early — no
//! write, no change-notify signal — when the new value is unchanged
//! (verified against `cxx-qt-gen`'s own generated-setter test fixture).
//! This differs from `crate::i18n_bridge`'s `bump_revision`, which *is*
//! load-bearing: `revision` is bumped to a genuinely new value on every
//! call (`wrapping_add(1)`), so nothing downstream of it can rely on the
//! generated setter's equality check to suppress a no-op bump — the guard
//! there decides *whether to call the setter at all*. Here, by contrast,
//! `can_undo`/`can_redo` are simply re-read and re-set every time; the
//! generated setter's own guard is what makes a call on an unchanged value
//! (e.g. a third `commit` once `canUndo` is already `true`, or `undo`'s own
//! no-op path at the bottom) free of any extra notification.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
    }

    extern "RustQt" {
        /// The undo/redo controller — see the module doc above for the
        /// full contract. `canUndo`/`canRedo` back the Edit-menu entries
        /// and Ctrl+Z/Ctrl+Shift+Z shortcut enablement (task 6, a later
        /// task, binds the actual QML).
        #[qobject]
        #[qml_element]
        #[qproperty(bool, can_undo, cxx_name = "canUndo")]
        #[qproperty(bool, can_redo, cxx_name = "canRedo")]
        type UndoHistoryBridge = super::UndoHistoryBridgeRust;

        /// Moves one step back in the workspace history. A no-op — no
        /// property change, no `restored` signal — at the bottom (spec.md
        /// exception: "Undo at the bottom ... is a no-op; the UI never
        /// offers it").
        #[cxx_name = "undo"]
        #[qinvokable]
        fn undo(self: Pin<&mut UndoHistoryBridge>);

        /// Moves one step forward — see [`undo`](UndoHistoryBridge::undo)'s
        /// doc; symmetric at the top.
        #[cxx_name = "redo"]
        #[qinvokable]
        fn redo(self: Pin<&mut UndoHistoryBridge>);
    }

    unsafe extern "RustQt" {
        /// A completed (non-no-op) undo/redo restore: the model and layout
        /// `AggregateId`s (as plain strings)
        /// `pg_schema_core::workspace_state::WorkspaceState::changed_since`
        /// reported, independently — see the module doc's "stamp-diff
        /// signal's payload shape" section. Never fired for a no-op move.
        #[cxx_name = "restored"]
        #[qsignal]
        fn restored(
            self: Pin<&mut UndoHistoryBridge>,
            changed_model_ids: &QStringList,
            changed_layout_ids: &QStringList,
        );
    }

    impl cxx_qt::Threading for UndoHistoryBridge {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new `UndoHistoryBridge` on the heap, immediately
        /// usable — see the module doc's "No `configure()` step" section.
        #[cxx_name = "make_unique"]
        fn undo_history_bridge_new() -> UniquePtr<UndoHistoryBridge>;
    }
}

use std::collections::BTreeSet;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QStringList};

use pg_schema_core::workspace_state::{AggregateId, WorkspaceState, WorkspaceStateDiff};

use crate::undo_state::UndoHistoryState;

/// The one place `AggregateId` (a `crates/core` domain newtype) is
/// converted to a Qt boundary type — see the module doc's "stamp-diff
/// signal's payload shape" section. `BTreeSet`'s own iteration order (the
/// id's `Ord` — a plain string compare, `AggregateId`'s own derive) makes
/// the resulting list order deterministic, which is incidental here (QML
/// never depends on element order for a set of changed ids) but pins the
/// bridge unit tests below to an exact, reproducible sequence rather than
/// an unordered comparison.
fn aggregate_ids_to_qstringlist(ids: &BTreeSet<AggregateId>) -> QStringList {
    ids.iter().map(|id| QString::from(id.as_str())).collect()
}

/// The backing Rust struct for [`qobject::UndoHistoryBridge`] — fully
/// `Default`-constructible, no `configure` step (see the module doc).
#[derive(Default)]
pub struct UndoHistoryBridgeRust {
    confirmed_workspace: Option<crate::confirmed_workspace::ConfirmedWorkspace>,
    state: UndoHistoryState,
    can_undo: bool,
    can_redo: bool,
    /// Shared with [`crate::project_bridge`] so dirty-state re-reads the
    /// live workspace after commit / undo / redo without this QObject
    /// reaching that sibling directly.
    current_slot: Option<Arc<Mutex<WorkspaceState>>>,
}

impl qobject::UndoHistoryBridge {
    pub fn configure_confirmed_workspace(
        mut self: Pin<&mut Self>,
        workspace: crate::confirmed_workspace::ConfirmedWorkspace,
    ) {
        self.as_mut().rust_mut().confirmed_workspace = Some(workspace);
    }

    pub fn refresh_confirmed_workspace(self: Pin<&mut Self>) {
        self.sync_availability();
    }
    /// Constructs a new, immediately usable instance on the heap — see the
    /// module doc's "No `configure()` step" section.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::undo_history_bridge_new()
    }

    /// Commits `state` as the new current workspace snapshot — see the
    /// module doc's "`commit` and `reset_to_baseline` are plain Rust
    /// methods" section. Always followed by [`Self::sync_availability`]: a
    /// commit always discards any redo branch (`canRedo` can only go to
    /// `false`) and, past the first entry, always makes `canUndo` `true`.
    /// Logged at DEBUG, not INFO: this is a mechanical per-edit push, not
    /// itself the user action (the caller that decided to commit — e.g. a
    /// confirmed model edit — logs its own INFO milestone upstream, per
    /// docs/standards/logging-errors.md).
    pub fn commit(mut self: Pin<&mut Self>, state: WorkspaceState) {
        if self.confirmed_workspace.is_some() {
            self.sync_availability();
            return;
        }
        self.as_mut().state_mut().commit(state);
        self.as_mut().publish_current();
        self.as_mut().sync_availability();
        tracing::debug!("workspace snapshot committed to undo history");
    }

    /// Hands `slot` to this bridge so every subsequent commit / undo /
    /// redo / reset publishes the current workspace into it. Called once
    /// from the composition root alongside
    /// [`crate::project_bridge::qobject::ProjectBridge::configure`].
    pub fn share_current_workspace(mut self: Pin<&mut Self>, slot: Arc<Mutex<WorkspaceState>>) {
        self.as_mut().rust_mut().current_slot = Some(slot);
        self.as_mut().publish_current();
    }

    /// Moves one step back — see the module doc's "Emission is decided by
    /// `crate::undo_state`, computed by `core`" section. On an actual
    /// restore (never a no-op), logs at INFO per
    /// docs/standards/logging-errors.md's "crates/ui: user-action
    /// milestones at INFO", with the changed aggregate counts — the same
    /// counts `restored`'s own payload carries, not the ids themselves
    /// (never log user data at INFO or above).
    pub fn undo(mut self: Pin<&mut Self>) {
        if let Some(workspace) = self.confirmed_workspace.clone() {
            let previous = workspace.current().map(|snapshot| snapshot.version);
            let restored = workspace.undo();
            self.as_mut().sync_availability();
            if restored {
                let diff = workspace
                    .current()
                    .map(|snapshot| {
                        snapshot
                            .version
                            .changed_since(&previous.unwrap_or_default())
                    })
                    .unwrap_or_default();
                tracing::info!(
                    changed_model = diff.model.len(),
                    changed_layout = diff.layout.len(),
                    "workspace undo"
                );
                self.as_mut().emit_restored(&diff);
            }
            return;
        }
        let outcome = self.as_mut().state_mut().undo();
        self.as_mut().publish_current();
        self.as_mut().sync_availability();
        if let Some(diff) = outcome {
            tracing::info!(
                changed_model = diff.model.len(),
                changed_layout = diff.layout.len(),
                "workspace undo"
            );
            self.as_mut().emit_restored(&diff);
        }
    }

    /// Moves one step forward — see [`Self::undo`]'s doc; symmetric at the
    /// top, including its logging.
    pub fn redo(mut self: Pin<&mut Self>) {
        if let Some(workspace) = self.confirmed_workspace.clone() {
            let previous = workspace.current().map(|snapshot| snapshot.version);
            let restored = workspace.redo();
            self.as_mut().sync_availability();
            if restored {
                let diff = workspace
                    .current()
                    .map(|snapshot| {
                        snapshot
                            .version
                            .changed_since(&previous.unwrap_or_default())
                    })
                    .unwrap_or_default();
                tracing::info!(
                    changed_model = diff.model.len(),
                    changed_layout = diff.layout.len(),
                    "workspace redo"
                );
                self.as_mut().emit_restored(&diff);
            }
            return;
        }
        let outcome = self.as_mut().state_mut().redo();
        self.as_mut().publish_current();
        self.as_mut().sync_availability();
        if let Some(diff) = outcome {
            tracing::info!(
                changed_model = diff.model.len(),
                changed_layout = diff.layout.len(),
                "workspace redo"
            );
            self.as_mut().emit_restored(&diff);
        }
    }

    /// ADR-011's reset-on-sync: clears the history and makes the current
    /// state the new baseline. `canUndo`/`canRedo` become `false`. A plain
    /// Rust method, not a `#[qinvokable]` — see the module doc's "`commit`
    /// and `reset_to_baseline` are plain Rust methods" section: live-sync's
    /// own composition wiring (a later feature) calls this directly on a
    /// successful apply (spec.md: "Reset on successful sync"), never QML.
    pub fn reset_to_baseline(mut self: Pin<&mut Self>) {
        if let Some(workspace) = &self.confirmed_workspace {
            workspace.reset_to_baseline();
            self.sync_availability();
            return;
        }
        self.as_mut().state_mut().reset_to_baseline();
        self.as_mut().publish_current();
        self.as_mut().sync_availability();
        tracing::info!("undo history reset to baseline");
    }

    fn state(&self) -> &UndoHistoryState {
        &self.state
    }

    fn state_mut(self: Pin<&mut Self>) -> &mut UndoHistoryState {
        &mut self.rust_mut().get_mut().state
    }

    /// Re-derives `canUndo`/`canRedo` from [`UndoHistoryState`] and hands
    /// them, unconditionally, to the generated `set_can_undo`/
    /// `set_can_redo` setters — see the module doc's "`canUndo`/`canRedo`
    /// notify only on an actual change" section for why no manual equality
    /// guard is needed here.
    fn publish_current(self: Pin<&mut Self>) {
        let Some(slot) = self.current_slot.clone() else {
            return;
        };
        let current = self.state.current().cloned().unwrap_or_default();
        if let Ok(mut guard) = slot.lock() {
            *guard = current;
        }
    }

    fn sync_availability(mut self: Pin<&mut Self>) {
        let can_undo = self.confirmed_workspace.as_ref().map_or_else(
            || self.as_ref().state().can_undo(),
            |workspace| workspace.can_undo(),
        );
        let can_redo = self.confirmed_workspace.as_ref().map_or_else(
            || self.as_ref().state().can_redo(),
            |workspace| workspace.can_redo(),
        );
        self.as_mut().set_can_undo(can_undo);
        self.as_mut().set_can_redo(can_redo);
    }

    /// Converts `diff` to the two `QStringList`s [`aggregate_ids_to_qstringlist`]
    /// builds and emits `restored` — the only place this file emits that
    /// signal.
    fn emit_restored(mut self: Pin<&mut Self>, diff: &WorkspaceStateDiff) {
        let changed_model_ids = aggregate_ids_to_qstringlist(&diff.model);
        let changed_layout_ids = aggregate_ids_to_qstringlist(&diff.layout);
        self.as_mut()
            .restored(&changed_model_ids, &changed_layout_ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::workspace_state::{LayoutVersion, ModelVersion, Stamp};

    // -- aggregate_ids_to_qstringlist: the Qt-boundary marshalling, tested
    // as a free function with no QObject involved (mirrors
    // `crate::i18n_bridge`'s own `qvariant_map_to_fluent_args`/
    // `available_languages_for` precedent). --------------------------------

    fn qstringlist_to_vec(list: &QStringList) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_empty_set_becomes_an_empty_qstringlist() {
        let list = aggregate_ids_to_qstringlist(&BTreeSet::new());

        assert!(qstringlist_to_vec(&list).is_empty());
    }

    #[test]
    fn every_id_appears_in_sorted_order() {
        let ids = BTreeSet::from([
            AggregateId::new("t2"),
            AggregateId::new("t1"),
            AggregateId::new("t10"),
        ]);

        let list = aggregate_ids_to_qstringlist(&ids);

        assert_eq!(
            qstringlist_to_vec(&list),
            vec!["t1".to_string(), "t10".to_string(), "t2".to_string()],
            "BTreeSet<AggregateId>'s own Ord (a plain string compare) drives the order"
        );
    }

    // -- the real #[qobject], constructed directly with no QGuiApplication
    // (mirrors `crates/app/src/composition.rs`'s own
    // `definitions_model_surfaces_the_recovery_warning_to_its_first_caller_only`
    // precedent: plain QObject construction, property reads, and invokable
    // calls need no running Qt application or event loop). -----------------

    fn state(model_stamps: &[(&str, u64)], layout_stamps: &[(&str, u64)]) -> WorkspaceState {
        let model = model_stamps
            .iter()
            .fold(ModelVersion::new(), |v, (id, stamp)| {
                v.set(AggregateId::new(*id), Stamp::new(*stamp))
            });
        let layout = layout_stamps
            .iter()
            .fold(LayoutVersion::new(), |v, (id, stamp)| {
                v.set(AggregateId::new(*id), Stamp::new(*stamp))
            });
        WorkspaceState { model, layout }
    }

    #[test]
    fn a_fresh_bridge_has_can_undo_and_can_redo_both_false() {
        let bridge = qobject::UndoHistoryBridge::new();

        assert!(!bridge.can_undo());
        assert!(!bridge.can_redo());
    }

    #[test]
    fn a_second_commit_flips_can_undo_to_true() {
        let mut bridge = qobject::UndoHistoryBridge::new();

        bridge.pin_mut().commit(state(&[("t1", 1)], &[]));
        assert!(!bridge.can_undo(), "one entry alone has nothing before it");

        bridge.pin_mut().commit(state(&[("t1", 2)], &[]));
        assert!(bridge.can_undo());
        assert!(
            !bridge.can_redo(),
            "a commit always discards the redo branch"
        );
    }

    #[test]
    fn undo_then_redo_walk_can_undo_and_can_redo_back_and_forth() {
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().commit(state(&[("t1", 1)], &[]));
        bridge.pin_mut().commit(state(&[("t1", 2)], &[]));

        bridge.pin_mut().undo();
        assert!(!bridge.can_undo(), "back at the bottom entry");
        assert!(bridge.can_redo());

        bridge.pin_mut().redo();
        assert!(bridge.can_undo());
        assert!(!bridge.can_redo(), "back at the top entry");
    }

    #[test]
    fn undo_at_the_bottom_is_a_no_op_that_leaves_availability_untouched() {
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().commit(state(&[("t1", 1)], &[]));

        bridge.pin_mut().undo();

        assert!(!bridge.can_undo());
        assert!(!bridge.can_redo());
    }

    #[test]
    fn reset_to_baseline_disables_both_after_a_deep_history() {
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().commit(state(&[("t1", 1)], &[]));
        bridge.pin_mut().commit(state(&[("t1", 2)], &[]));
        bridge.pin_mut().commit(state(&[("t1", 3)], &[]));
        bridge.pin_mut().undo();
        assert!(
            bridge.can_redo(),
            "sanity: a redo branch exists before reset"
        );

        bridge.pin_mut().reset_to_baseline();

        assert!(!bridge.can_undo(), "ADR-011: undo unavailable after reset");
        assert!(!bridge.can_redo(), "ADR-011: redo unavailable after reset");
    }

    // -- the `restored` signal itself: connect a Rust closure and capture
    // what it actually emits — proves the invokable's emission decision and
    // `emit_restored`'s marshalling together, through the real signal path
    // (`QMetaObjectConnectionGuard`, per docs/standards/CXX-QT.md). A
    // direct/auto connection on a single, event-loop-free thread delivers
    // synchronously, so the closure has already run by the time `undo()`
    // returns. -------------------------------------------------------------

    #[test]
    fn a_no_op_undo_never_emits_restored() {
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().commit(state(&[("t1", 1)], &[]));

        let emitted = std::sync::Arc::new(std::sync::Mutex::new(false));
        let emitted_clone = std::sync::Arc::clone(&emitted);
        let _guard = bridge.pin_mut().on_restored(move |_, _, _| {
            *emitted_clone.lock().unwrap() = true;
        });

        bridge.pin_mut().undo();

        assert!(
            !*emitted.lock().unwrap(),
            "a no-op undo/redo must never emit `restored`"
        );
    }

    /// What `on_restored` captured for a single emission — a type alias
    /// only to keep the test below under clippy's `type_complexity` line
    /// length, no semantic meaning beyond that.
    type CapturedRestored = std::sync::Arc<std::sync::Mutex<Option<(Vec<String>, Vec<String>)>>>;

    #[test]
    fn undo_emits_restored_with_exactly_the_changed_aggregate_ids() {
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().commit(state(&[("t1", 1)], &[("n1", 1)]));
        bridge.pin_mut().commit(state(&[("t1", 2)], &[("n1", 1)])); // only the model bumped

        let captured: CapturedRestored = std::sync::Arc::new(std::sync::Mutex::new(None));
        let captured_clone = std::sync::Arc::clone(&captured);
        let _guard = bridge
            .pin_mut()
            .on_restored(move |_, model_ids, layout_ids| {
                let model: Vec<String> = model_ids.iter().map(|s| s.to_string()).collect();
                let layout: Vec<String> = layout_ids.iter().map(|s| s.to_string()).collect();
                *captured_clone.lock().unwrap() = Some((model, layout));
            });

        bridge.pin_mut().undo();

        let (model_ids, layout_ids) = captured
            .lock()
            .unwrap()
            .clone()
            .expect("undo() must have fired restored synchronously before returning");
        assert_eq!(model_ids, vec!["t1".to_string()]);
        assert!(layout_ids.is_empty());
    }

    /// The sibling of [`undo_emits_restored_with_exactly_the_changed_aggregate_ids`]
    /// where BOTH halves of the payload are non-empty — that test alone
    /// left `changedLayoutIds` empty, which cannot distinguish "the layout
    /// list is marshalled correctly" from "the layout list is always
    /// empty." Commits two states differing in both a model aggregate and a
    /// layout aggregate, and asserts each captured list independently.
    #[test]
    fn undo_emits_restored_with_both_model_and_layout_ids_when_both_changed() {
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().commit(state(&[("t1", 1)], &[("n1", 1)]));
        bridge.pin_mut().commit(state(&[("t1", 2)], &[("n1", 2)])); // both bumped

        let captured: CapturedRestored = std::sync::Arc::new(std::sync::Mutex::new(None));
        let captured_clone = std::sync::Arc::clone(&captured);
        let _guard = bridge
            .pin_mut()
            .on_restored(move |_, model_ids, layout_ids| {
                let model: Vec<String> = model_ids.iter().map(|s| s.to_string()).collect();
                let layout: Vec<String> = layout_ids.iter().map(|s| s.to_string()).collect();
                *captured_clone.lock().unwrap() = Some((model, layout));
            });

        bridge.pin_mut().undo();

        let (model_ids, layout_ids) = captured
            .lock()
            .unwrap()
            .clone()
            .expect("undo() must have fired restored synchronously before returning");
        assert_eq!(model_ids, vec!["t1".to_string()]);
        assert_eq!(layout_ids, vec!["n1".to_string()]);
    }

    // -- the `confirmed_workspace`-wired path (`bootstrap.rs`'s production
    // configuration): `undo()`/`redo()` must emit `restored` here too, not
    // only on the fallback `UndoHistoryState` path above — a stage-2
    // cascade finding on `plans/plan-readiness-fixes-code-quality.md` step
    // 1. ---------------------------------------------------------------

    fn confirmed_workspace_with_one_model_change() -> crate::confirmed_workspace::ConfirmedWorkspace
    {
        use pg_schema_core::layout::LayoutSnapshot;
        use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};

        let table = Table::new(
            EntityId::new("table").unwrap(),
            ObjectName::new("people").unwrap(),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        );
        let schema = SchemaModel::new(
            EntityId::new("schema").unwrap(),
            ObjectName::new("hr").unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let workspace = crate::confirmed_workspace::ConfirmedWorkspace::default();
        workspace.install(vec![schema.clone()], Vec::new(), LayoutSnapshot::new());
        // A second commit so undo() below has an actual step to restore —
        // mirrors `crate::confirmed_workspace`'s own `baseline()` +
        // `commit_model` fixtures.
        workspace.commit_model(vec![schema], Vec::new(), &[]);
        workspace
    }

    #[test]
    fn a_confirmed_workspace_undo_still_emits_restored() {
        let workspace = confirmed_workspace_with_one_model_change();
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().configure_confirmed_workspace(workspace);

        let captured: CapturedRestored = std::sync::Arc::new(std::sync::Mutex::new(None));
        let captured_clone = std::sync::Arc::clone(&captured);
        let _guard = bridge
            .pin_mut()
            .on_restored(move |_, model_ids, layout_ids| {
                let model: Vec<String> = model_ids.iter().map(|s| s.to_string()).collect();
                let layout: Vec<String> = layout_ids.iter().map(|s| s.to_string()).collect();
                *captured_clone.lock().unwrap() = Some((model, layout));
            });

        bridge.pin_mut().undo();

        assert!(
            captured.lock().unwrap().is_some(),
            "the confirmed_workspace-wired undo() must still emit restored synchronously, \
             exactly like the fallback UndoHistoryState path does"
        );
    }

    #[test]
    fn a_confirmed_workspace_redo_still_emits_restored() {
        let workspace = confirmed_workspace_with_one_model_change();
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().configure_confirmed_workspace(workspace);
        bridge.pin_mut().undo();

        let captured: CapturedRestored = std::sync::Arc::new(std::sync::Mutex::new(None));
        let captured_clone = std::sync::Arc::clone(&captured);
        let _guard = bridge
            .pin_mut()
            .on_restored(move |_, model_ids, layout_ids| {
                let model: Vec<String> = model_ids.iter().map(|s| s.to_string()).collect();
                let layout: Vec<String> = layout_ids.iter().map(|s| s.to_string()).collect();
                *captured_clone.lock().unwrap() = Some((model, layout));
            });

        bridge.pin_mut().redo();

        assert!(
            captured.lock().unwrap().is_some(),
            "the confirmed_workspace-wired redo() must still emit restored synchronously, \
             exactly like the fallback UndoHistoryState path does"
        );
    }

    #[test]
    fn a_confirmed_workspace_no_op_undo_never_emits_restored() {
        let workspace = crate::confirmed_workspace::ConfirmedWorkspace::default();
        let mut bridge = qobject::UndoHistoryBridge::new();
        bridge.pin_mut().configure_confirmed_workspace(workspace);

        let emitted = std::sync::Arc::new(std::sync::Mutex::new(false));
        let emitted_clone = std::sync::Arc::clone(&emitted);
        let _guard = bridge.pin_mut().on_restored(move |_, _, _| {
            *emitted_clone.lock().unwrap() = true;
        });

        bridge.pin_mut().undo();

        assert!(
            !*emitted.lock().unwrap(),
            "a no-op confirmed_workspace undo (nothing installed yet) must never emit restored"
        );
    }
}
