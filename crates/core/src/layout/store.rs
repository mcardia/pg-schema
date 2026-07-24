//! `LayoutStore` — the model aspect that saves and restores a model's
//! diagram-layout state (`specs/diagram-layout/tasks.md` task 11): every
//! node position the placement engine (tasks 3-6) has computed or the user
//! has dragged, plus the one [`LayoutMode`] flag governing every schema
//! diagram in the model (`docs/reference/model-files.md`'s Layout data
//! section, registered by task 1).
//!
//! ## Mirrors `DefinitionStore`'s shape
//!
//! This port is deliberately the same shape as
//! [`crate::ports::DefinitionStore`] (connection-management, already
//! shipped): `load`/`save` over a plain domain aggregate, a
//! `String`-only error type with no `std::io::Error`/`serde_json::Error`
//! payload (those are adapter types that must never leak into the pure
//! core — the pure-core guard, `docs/standards/TESTING.md`), and the same
//! additive one-shot `take_recovery_warning`/non-consuming
//! `has_recovery_warning` pair, both defaulting to `None`/`false` so a
//! fake or an implementation that can never go corrupt need not override
//! them. See `crate::ports::definition_store`'s own module doc for the
//! full reasoning behind that shape; it applies here unchanged.
//!
//! A corrupt (or, per the next section, missing) layout file is never
//! surfaced as a `load` error: the future adapter-fs implementation
//! (`specs/project-save-load/`, not yet built) recovers internally —
//! treats it as an empty snapshot and runs the placement engine fresh —
//! and separately signals the recovery via `take_recovery_warning`,
//! exactly like `DefinitionStore`'s own corrupt-file recovery.
//! `LayoutStoreError` therefore covers only failures the adapter cannot
//! itself recover from (e.g. the project directory is unreadable).
//!
//! ## Where this port's own needs genuinely differ from `DefinitionStore`'s
//!
//! Connection-management's spec.md names only *corruption* as a recovery
//! trigger ("A corrupt definitions file starts the app with an empty list
//! plus a warning ... never a crash"), and `DefinitionStore::
//! take_recovery_warning`'s own doc is explicit that "a missing file is
//! never a recovery" — the ordinary, unwarned case of the app's first
//! run. Diagram-layout's spec.md words its own Layout persistence
//! exception more broadly: "Missing or corrupt layout data: automatic
//! layout with a warning — never a crash" — and
//! `docs/reference/model-files.md`'s Layout data section explicitly
//! bundles "absent, unparsable, or failing validation" together as the
//! three triggers for what it names outright as "`LayoutStore`'s
//! corrupt-data fallback". Taken literally, that would make even a
//! brand-new project's very first `load` (no layout file has ever been
//! written yet) a "missing data" event worth warning about — which would
//! contradict model-files.md's own Node position section in the same
//! breath: "A node with no entry yet ... including every node right after
//! a fresh import — is not an error." The two clauses read together
//! resolve to the same posture `DefinitionStore` already established: an
//! *ordinary* empty result (nothing has ever been saved) is not a
//! recovery and gets no warning, matching [`LayoutSnapshot::new`]'s own
//! doc; the "missing" spec.md's exception actually warns about is a
//! layout file an *existing* project's own manifest expected to find but
//! could not — functionally the same anomaly as a corrupt one, from a
//! reader's point of view. That distinction is a fact about the on-disk
//! project structure (does a manifest entry for this file exist?), which
//! this port cannot see and does not attempt to encode: like
//! `DefinitionStore`, it only supplies the generic one-shot channel wide
//! enough to carry either signal, and leaves *which* real-world case
//! counts as a recovery worth warning about to the adapter that will
//! actually read the filesystem (project-save-load).
//!
//! ## What this port is deliberately not
//!
//! - **Not the file envelope.** The JSON file's name, top-level
//!   structure, per-schema grouping, and versioning are
//!   project-save-load task 1's to define (model-files.md's Layout data
//!   section, Reserved sections) — [`LayoutSnapshot`] is an in-memory
//!   aggregate a future adapter serializes however it decides to, later.
//!   Accordingly this crate gains no `serde`/`serde_json` dependency here
//!   (pure-core guard) — plain hand-validated Rust types only, the same
//!   style as `crate::connection::definition`.
//! - **Not connector geometry.** model-files.md states outright: "Only
//!   node positions and the mode flag persist. The routing engine's
//!   computed connector paths never do" — routing recomputes locally
//!   around whatever positions and obstacles it finds on load (tasks
//!   7-10), so a saved path would only be extra state to invalidate on
//!   the next change.
//! - **Not the mode policy.** [`LayoutSnapshot`] stores and retrieves the
//!   [`LayoutMode`] flag's *current value* only. Deciding *when* preserve
//!   vs. automatic applies as the model changes is task 12's
//!   layout-mode policy service, not this one's.
//! - **Not snapshot/undo integration.** Wiring moves and resets through
//!   the ADR-011 snapshot service is task 13's.

use super::super::model::EntityId;
use super::placement::Position;
use std::collections::BTreeMap;
use thiserror::Error;

/// The per-model layout-mode flag
/// (`docs/reference/model-files.md`'s Layout-mode flag section): *preserve
/// my layout* vs *accept automatic changes* (spec.md's Layout-mode flag
/// functional requirement). Exactly one value governs the whole model —
/// never one per schema diagram. [`LayoutSnapshot`] carries only the
/// flag's *current value*; the policy of *when* to apply it (task 12,
/// "applied on model change") is deliberately not this type's concern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    /// User-owned positions are respected; the placement engine only
    /// computes positions for nodes that have none yet.
    Preserve,
    /// The placement engine may re-place every node for an optimal
    /// layout.
    Automatic,
}

impl Default for LayoutMode {
    /// A newly created project starts at `Preserve` — model-files.md's
    /// Layout-mode flag section: "A newly created project starts at
    /// `\"preserve\"`, the stated default."
    fn default() -> Self {
        Self::Preserve
    }
}

/// One node's persisted position: the storage counterpart of
/// [`super::placement::Position`] plus the two extra facts
/// `docs/reference/model-files.md`'s Node position section requires for
/// round-tripping through storage — which node the position belongs to
/// (`entity_id`, matching that section's `nodeId`) and whether the user
/// has ever dragged it (`user_owned`, matching `userOwned`).
///
/// Reuses [`super::placement::Position`] rather than a flat `x`/`y` pair:
/// it is already this diagram's established coordinate type, in the same
/// logical-unit space model-files.md's `x`/`y` describe, and every other
/// caller that already produces or consumes a `Position` — the placement
/// engine (tasks 3-6) — gets a stored position back without a conversion
/// step.
#[derive(Debug, Clone, PartialEq)]
pub struct NodePosition {
    entity_id: EntityId,
    position: Position,
    user_owned: bool,
}

impl NodePosition {
    pub fn new(entity_id: EntityId, position: Position, user_owned: bool) -> Self {
        Self {
            entity_id,
            position,
            user_owned,
        }
    }

    pub fn entity_id(&self) -> &EntityId {
        &self.entity_id
    }

    pub fn position(&self) -> Position {
        self.position
    }

    /// `true` once the user has dragged this node (spec.md's acceptance
    /// criterion: "those positions become user-owned"); `false` for a
    /// position the placement engine computed and the user has never
    /// touched. In [`LayoutMode::Preserve`], the engine never moves a
    /// `true` entry; a `false` entry may be freely recomputed.
    pub fn user_owned(&self) -> bool {
        self.user_owned
    }
}

/// The whole model's layout state: every node position diagram-layout has
/// computed or the user has placed, across however many schema diagrams
/// the model has, plus the one [`LayoutMode`] flag governing all of them.
/// This is the in-memory aggregate [`LayoutStore::load`]/[`LayoutStore::
/// save`] carry — the on-disk envelope (one file vs. per-schema grouping,
/// file name, versioning) is explicitly project-save-load's to decide
/// (module docs above), so this type makes no attempt to group positions
/// by schema; it holds one flat collection keyed by [`EntityId`], which
/// already disambiguates nodes across schemas (model-files.md's Identity
/// conventions).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayoutSnapshot {
    positions: BTreeMap<EntityId, NodePosition>,
    layout_mode: LayoutMode,
}

impl LayoutSnapshot {
    /// An empty snapshot: no positions, mode [`LayoutMode::Preserve`] —
    /// the correct, unwarned result both for a project that has never
    /// saved layout data and for a freshly imported model
    /// (`docs/reference/model-files.md`'s Node position section: "A node
    /// with no entry yet ... including every node right after a fresh
    /// import — is not an error"; module docs above explain why this
    /// never goes through [`LayoutStore::take_recovery_warning`]).
    pub fn new() -> Self {
        Self::default()
    }

    pub fn layout_mode(&self) -> LayoutMode {
        self.layout_mode
    }

    pub fn set_layout_mode(&mut self, mode: LayoutMode) {
        self.layout_mode = mode;
    }

    /// Records `position`, replacing whatever was previously stored for
    /// its own [`NodePosition::entity_id`] — how a drag or a fresh
    /// placement-engine pass updates one node's entry.
    pub fn set_position(&mut self, position: NodePosition) {
        self.positions
            .insert(position.entity_id().clone(), position);
    }

    /// The stored position for `id`, or `None` if this node has never
    /// been positioned yet — not an error (see [`Self::new`]'s doc).
    pub fn position_of(&self, id: &EntityId) -> Option<&NodePosition> {
        self.positions.get(id)
    }

    /// Every stored position, in [`EntityId`] order (deterministic, not
    /// meaningful beyond stable iteration).
    pub fn positions(&self) -> impl Iterator<Item = &NodePosition> {
        self.positions.values()
    }

    /// The number of nodes with a stored position.
    pub fn node_count(&self) -> usize {
        self.positions.len()
    }
}

/// Failure modes a `LayoutStore` operation can report. Deliberately
/// carries no `std::io::Error`/`serde_json::Error` payload — those are
/// adapter types that must not leak into the pure core (docs/standards/
/// TESTING.md pure-core guard); the `String` detail is adapter-supplied,
/// log-only context. Mirrors [`crate::ports::DefinitionStoreError`]
/// exactly, including its scope: neither variant covers a merely missing
/// or corrupt file, which the adapter recovers from internally (module
/// docs above).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LayoutStoreError {
    /// The layout snapshot could not be loaded (beyond a recoverable
    /// missing-or-corrupt file, which the adapter handles internally per
    /// spec.md's exception).
    #[error("failed to load layout data: {0}")]
    LoadFailed(String),
    /// The layout snapshot could not be saved.
    #[error("failed to save layout data: {0}")]
    SaveFailed(String),
}

/// Loads and saves one model's layout state to durable, project-scoped
/// storage (ADR-007: layout data lives with the model, in a project's own
/// directory — never in app-level config, unlike `DefinitionStore`).
pub trait LayoutStore: Send + Sync {
    /// Loads the persisted snapshot. An empty snapshot (no error) is the
    /// correct result both the first time a project's layout is ever
    /// loaded and after the adapter recovers from missing-or-corrupt
    /// layout data — see [`LayoutSnapshot::new`]'s doc for why the first
    /// of those is never itself a recovery.
    fn load(&self) -> Result<LayoutSnapshot, LayoutStoreError>;

    /// Persists `snapshot`, replacing whatever was previously saved.
    fn save(&self, snapshot: &LayoutSnapshot) -> Result<(), LayoutStoreError>;

    /// Returns, and clears, a description of the most recent
    /// missing-or-corrupt-data recovery this store performed during
    /// `load` — `None` if no recovery has happened since the last time
    /// this was read (or ever).
    ///
    /// Defaults to always returning `None`, so implementations (and
    /// fakes) that never need to recover — because they hold no on-disk
    /// representation that can go missing or corrupt — need not override
    /// it. Mirrors [`crate::ports::DefinitionStore::
    /// take_recovery_warning`] exactly; see that method's doc for the
    /// full one-shot-channel reasoning.
    fn take_recovery_warning(&self) -> Option<String> {
        None
    }

    /// Non-consuming peek at whether a recovery warning is currently
    /// pending — never drains it, unlike [`Self::take_recovery_warning`].
    /// Mirrors [`crate::ports::DefinitionStore::has_recovery_warning`]
    /// exactly; see that method's doc for the full reasoning.
    ///
    /// Defaults to `false`, matching [`Self::take_recovery_warning`]'s
    /// own default of `None`.
    fn has_recovery_warning(&self) -> bool {
        false
    }
}

/// In-memory `LayoutStore`, for testing this port ahead of the real
/// adapter-fs implementation (project-save-load, not yet built) — the
/// same role `crate::ports::fakes::FakeDefinitionStore` plays for
/// `DefinitionStore`. Holds one snapshot, replaced wholesale on `save`
/// and handed back by value (cloned) on `load`; `simulate_recovery_warning`
/// scripts a one-shot warning as if a recovery had just happened, and
/// `set_available` toggles a genuine, unrecoverable adapter failure
/// (`crate::ports::fakes::FakeSecretStore`'s own `set_available` toggle
/// pattern for how this codebase simulates that kind of failure in a
/// fake) — distinct from, and never itself producing, a recovery
/// warning.
#[cfg(test)]
pub(crate) struct FakeLayoutStore {
    snapshot: std::sync::Mutex<LayoutSnapshot>,
    recovery_warning: std::sync::Mutex<Option<String>>,
    available: std::sync::Mutex<bool>,
}

#[cfg(test)]
impl FakeLayoutStore {
    /// A fake store that starts available, holding an empty snapshot.
    pub(crate) fn new() -> Self {
        Self {
            snapshot: std::sync::Mutex::new(LayoutSnapshot::new()),
            recovery_warning: std::sync::Mutex::new(None),
            available: std::sync::Mutex::new(true),
        }
    }

    /// Scripts a recovery warning for the next `take_recovery_warning`
    /// call to return, as if a missing-or-corrupt-data recovery had just
    /// happened.
    pub(crate) fn simulate_recovery_warning(&self, reason: &str) {
        *self.recovery_warning.lock().unwrap() = Some(reason.to_string());
    }

    /// Simulates a genuine, unrecoverable adapter failure (e.g. the
    /// project directory is unreadable/unwritable) — distinct from a
    /// missing-or-corrupt-data recovery, which `load` never surfaces as
    /// an error (module docs above).
    pub(crate) fn set_available(&self, available: bool) {
        *self.available.lock().unwrap() = available;
    }
}

#[cfg(test)]
impl Default for FakeLayoutStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl LayoutStore for FakeLayoutStore {
    fn load(&self) -> Result<LayoutSnapshot, LayoutStoreError> {
        if !*self.available.lock().unwrap() {
            return Err(LayoutStoreError::LoadFailed(
                "layout store unavailable".to_string(),
            ));
        }
        Ok(self.snapshot.lock().unwrap().clone())
    }

    fn save(&self, snapshot: &LayoutSnapshot) -> Result<(), LayoutStoreError> {
        if !*self.available.lock().unwrap() {
            return Err(LayoutStoreError::SaveFailed(
                "layout store unavailable".to_string(),
            ));
        }
        *self.snapshot.lock().unwrap() = snapshot.clone();
        Ok(())
    }

    fn take_recovery_warning(&self) -> Option<String> {
        self.recovery_warning.lock().unwrap().take()
    }

    fn has_recovery_warning(&self) -> bool {
        self.recovery_warning.lock().unwrap().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_position(id: &str, x: f64, y: f64, user_owned: bool) -> NodePosition {
        NodePosition::new(EntityId::new(id).unwrap(), Position::new(x, y), user_owned)
    }

    mod layout_mode {
        use super::*;

        #[test]
        fn default_is_preserve() {
            assert_eq!(LayoutMode::default(), LayoutMode::Preserve);
        }
    }

    mod node_position {
        use super::*;

        #[test]
        fn exposes_the_fields_it_was_built_with() {
            let position = sample_position("tbl_sales_orders", 240.0, 96.0, true);

            assert_eq!(position.entity_id().as_str(), "tbl_sales_orders");
            assert_eq!(position.position(), Position::new(240.0, 96.0));
            assert!(position.user_owned());
        }
    }

    mod layout_snapshot {
        use super::*;

        #[test]
        fn a_fresh_snapshot_is_empty_and_defaults_to_preserve() {
            let snapshot = LayoutSnapshot::new();

            assert_eq!(snapshot.node_count(), 0);
            assert_eq!(snapshot.layout_mode(), LayoutMode::Preserve);
        }

        #[test]
        fn position_of_an_unpositioned_node_is_none() {
            let snapshot = LayoutSnapshot::new();

            assert_eq!(
                snapshot.position_of(&EntityId::new("tbl_sales_orders").unwrap()),
                None
            );
        }

        #[test]
        fn set_position_stores_a_retrievable_entry() {
            let mut snapshot = LayoutSnapshot::new();
            let position = sample_position("tbl_sales_orders", 240.0, 96.0, true);

            snapshot.set_position(position.clone());

            assert_eq!(
                snapshot.position_of(&EntityId::new("tbl_sales_orders").unwrap()),
                Some(&position)
            );
            assert_eq!(snapshot.node_count(), 1);
        }

        #[test]
        fn set_position_replaces_a_previous_entry_for_the_same_node() {
            let mut snapshot = LayoutSnapshot::new();
            snapshot.set_position(sample_position("tbl_sales_orders", 0.0, 0.0, false));

            snapshot.set_position(sample_position("tbl_sales_orders", 50.0, 60.0, true));

            let id = EntityId::new("tbl_sales_orders").unwrap();
            assert_eq!(snapshot.node_count(), 1);
            assert_eq!(
                snapshot.position_of(&id).unwrap().position(),
                Position::new(50.0, 60.0)
            );
            assert!(snapshot.position_of(&id).unwrap().user_owned());
        }

        #[test]
        fn set_layout_mode_changes_the_flag_without_touching_positions() {
            let mut snapshot = LayoutSnapshot::new();
            snapshot.set_position(sample_position("tbl_sales_orders", 0.0, 0.0, true));

            snapshot.set_layout_mode(LayoutMode::Automatic);

            assert_eq!(snapshot.layout_mode(), LayoutMode::Automatic);
            assert_eq!(snapshot.node_count(), 1);
        }

        #[test]
        fn positions_yields_every_stored_position() {
            let mut snapshot = LayoutSnapshot::new();
            let orders = sample_position("tbl_sales_orders", 240.0, 96.0, true);
            let customers = sample_position("tbl_customers", 10.0, 20.0, false);
            snapshot.set_position(orders.clone());
            snapshot.set_position(customers.clone());

            let positions: Vec<&NodePosition> = snapshot.positions().collect();

            assert_eq!(positions.len(), 2);
            assert!(positions.contains(&&orders));
            assert!(positions.contains(&&customers));
        }
    }

    mod fake_layout_store {
        use super::*;

        #[test]
        fn a_fresh_store_loads_an_empty_snapshot_with_no_error() {
            let store = FakeLayoutStore::new();

            let loaded = store.load().unwrap();

            assert_eq!(loaded.node_count(), 0);
            assert_eq!(loaded.layout_mode(), LayoutMode::Preserve);
        }

        #[test]
        fn save_then_load_round_trips_positions_and_the_mode_flag_exactly() {
            let store = FakeLayoutStore::new();
            let mut snapshot = LayoutSnapshot::new();
            snapshot.set_position(sample_position("tbl_sales_orders", 240.0, 96.0, true));
            snapshot.set_position(sample_position("tbl_customers", 10.0, 20.0, false));
            snapshot.set_layout_mode(LayoutMode::Automatic);

            store.save(&snapshot).unwrap();
            let loaded = store.load().unwrap();

            assert_eq!(
                loaded, snapshot,
                "the round trip must preserve every field exactly"
            );
            assert_eq!(loaded.layout_mode(), LayoutMode::Automatic);
            let orders = loaded
                .position_of(&EntityId::new("tbl_sales_orders").unwrap())
                .unwrap();
            assert_eq!(orders.position(), Position::new(240.0, 96.0));
            assert!(orders.user_owned());
            let customers = loaded
                .position_of(&EntityId::new("tbl_customers").unwrap())
                .unwrap();
            assert_eq!(customers.position(), Position::new(10.0, 20.0));
            assert!(!customers.user_owned());
        }

        #[test]
        fn save_replaces_whatever_was_previously_saved() {
            let store = FakeLayoutStore::new();
            let mut first = LayoutSnapshot::new();
            first.set_position(sample_position("tbl_sales_orders", 0.0, 0.0, false));
            store.save(&first).unwrap();

            let mut second = LayoutSnapshot::new();
            second.set_position(sample_position("tbl_customers", 5.0, 5.0, true));
            store.save(&second).unwrap();

            let loaded = store.load().unwrap();
            assert_eq!(loaded.node_count(), 1);
            assert!(
                loaded
                    .position_of(&EntityId::new("tbl_customers").unwrap())
                    .is_some()
            );
            assert!(
                loaded
                    .position_of(&EntityId::new("tbl_sales_orders").unwrap())
                    .is_none()
            );
        }

        #[test]
        fn a_fresh_store_has_no_recovery_warning() {
            let store = FakeLayoutStore::new();

            assert_eq!(store.take_recovery_warning(), None);
            assert!(!store.has_recovery_warning());
        }

        #[test]
        fn take_recovery_warning_returns_the_scripted_reason_exactly_once() {
            let store = FakeLayoutStore::new();
            store.simulate_recovery_warning("layout.json was corrupt");

            assert_eq!(
                store.take_recovery_warning(),
                Some("layout.json was corrupt".to_string())
            );
            assert_eq!(
                store.take_recovery_warning(),
                None,
                "a taken warning must not be reported again"
            );
        }

        #[test]
        fn has_recovery_warning_peeks_without_draining() {
            let store = FakeLayoutStore::new();
            store.simulate_recovery_warning("layout.json was corrupt");

            assert!(store.has_recovery_warning());
            assert!(
                store.has_recovery_warning(),
                "peeking must be repeatable -- it must never drain the warning"
            );

            assert_eq!(
                store.take_recovery_warning(),
                Some("layout.json was corrupt".to_string()),
                "the warning must still be there for the real, one-shot reader"
            );
            assert!(
                !store.has_recovery_warning(),
                "once taken, the peek must reflect that nothing is pending anymore"
            );
        }

        #[test]
        fn an_unavailable_store_fails_load_with_a_genuine_error() {
            let store = FakeLayoutStore::new();
            store.set_available(false);

            assert_eq!(
                store.load(),
                Err(LayoutStoreError::LoadFailed(
                    "layout store unavailable".to_string()
                ))
            );
        }

        #[test]
        fn an_unavailable_store_fails_save_with_a_genuine_error() {
            let store = FakeLayoutStore::new();
            store.set_available(false);

            assert_eq!(
                store.save(&LayoutSnapshot::new()),
                Err(LayoutStoreError::SaveFailed(
                    "layout store unavailable".to_string()
                ))
            );
        }

        #[test]
        fn missing_data_on_a_fresh_store_is_never_reported_as_a_recovery() {
            // A never-saved store's `load` is the ordinary first-run case
            // (LayoutSnapshot::new's own doc), not a recovery: it must
            // succeed with an empty snapshot and never touch the
            // recovery-warning channel.
            let store = FakeLayoutStore::new();

            let loaded = store.load();

            assert!(loaded.is_ok());
            assert!(!store.has_recovery_warning());
        }
    }
}
