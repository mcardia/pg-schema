//! The app-level session registry: tracks which
//! [`ConnectionDefinition`](crate::connection::ConnectionDefinition)s (keyed
//! by [`DefinitionId`]) currently have a live [`DbSession`] open, and drives
//! the connect/disconnect state transitions between them — plan.md: "A live
//! session opened here is
//! registered in an app-level session registry (core) that later features
//! (import, sync, browse) consume through the `DbGateway` port — this
//! feature owns the registry's first version."
//!
//! ## What this registry does and does not do
//!
//! `connect` here does **not** call `DbGateway::open_session` itself: that
//! call already happened (task 6's port), and its `on_complete` callback is
//! exactly where a caller (the UI bridge, task 17) hands the freshly opened
//! session to this registry — plan.md's "a live session opened **here** is
//! registered" is passive voice for a reason. This keeps the registry a
//! small, synchronous bookkeeping component — "is a session currently held
//! for this definition, and which one" — rather than an async orchestrator
//! duplicating what `DbGateway`'s fire-and-forget contract (task 6) already
//! covers. The one operation the registry *does* perform against the port is
//! `disconnect`'s own close-out: it owns exactly one `DbGateway` reference
//! (constructor-injected, mirroring `CredentialLifecycle`'s dependency
//! injection) so a caller need not separately remember to route a removed
//! session through `DbGateway::disconnect`.
//!
//! ## One session per definition
//!
//! `connect` rejects a second attempt while one is already registered for
//! the same id ([`SessionRegistryError::AlreadyConnected`]) — nothing in the
//! spec or plan calls for concurrent sessions against the same saved
//! definition, and one-session-per-definition is the simpler invariant to
//! hold. The redundant session passed to a rejected `connect` is still
//! routed through `DbGateway::disconnect` before the error is returned
//! (rather than silently dropped): dropping a live `DbSession` without ever
//! reaching the gateway would leak the underlying connection, the same
//! invariant `ports::db_gateway`'s cancellation contract already holds
//! adapters to for a cancelled `open_session`.
//!
//! ## Surfacing unsolicited mid-session disconnects
//!
//! The spec's connect/disconnect exception: "A connection dropped
//! mid-session changes state to disconnected with a notice." `connect`
//! wires this by calling the session's `on_unsolicited_disconnect` — the
//! additive `DbSession` method this task introduces, see
//! `ports::db_gateway` — with a listener that, if the adapter ever invokes
//! it, removes the definition's entry here (state flips back to
//! [`SessionState::Disconnected`]) and then calls the caller-supplied
//! `on_unsolicited_disconnect` notice: the caller (UI) hears about it the
//! same fire-and-forget way it hears about every other `DbGateway` outcome.
//!
//! A generation counter guards against a late/stale notice — from a session
//! that has already been explicitly disconnected — firing anyway and
//! wrongly disturbing whatever is registered for that id now. This is a real
//! race once a genuinely concurrent adapter is in the picture, exactly as
//! `ports::db_gateway` already documents for the cancellation contract's own
//! "the callback may still fire" case: each `connect` mints a fresh
//! generation, the listener captures it, and only clears the entry (and
//! forwards the notice) if the entry still on file carries that same
//! generation. The fake `DbGateway` (`ports::fakes`) is synchronous, so it
//! cannot reproduce the deeper "a stale notice from a session already
//! superseded by a fresh `connect` for the same id" race — that is a
//! genuine concurrent-adapter concern left to task 16's integration tests;
//! what *is* reproducible and tested here is the simpler case, a stale
//! notice arriving after an explicit `disconnect` for the same id.
//!
//! Unlike the redundant-session case above, this path never calls
//! `DbGateway::disconnect` again: firing the listener is itself the
//! adapter's guarantee that it has already fully released the connection's
//! own resources (see `ports::db_gateway::DbSession::on_unsolicited_disconnect`)
//! — there is nothing left for a second close to do, and no live connection
//! is leaked by skipping it.
//!
//! ## Atomicity of `connect`
//!
//! The "already registered" check and the insertion must happen under a
//! single lock acquisition, not two independent ones — otherwise two
//! concurrent `connect` calls for the same id can both observe "nothing
//! registered yet" and both proceed to insert, silently orphaning whichever
//! `Entry` loses the second `HashMap::insert` (its session never reaches
//! `DbGateway::disconnect` at all, not even as a rejected duplicate). This
//! is enforced via `HashMap::entry`: `entries.entry(id)` claims the slot
//! (occupied or vacant) and the whole decision — reject-and-close, or
//! insert — happens while that one `MutexGuard` is still held.
//!
//! The insert and the `on_unsolicited_disconnect` registration are ordered
//! deliberately: the entry is inserted into the map *first*, and only then,
//! still under the same lock, is the listener registered on the
//! newly-inserted session. Registering the listener before the entry is
//! visible would open a window in which a drop the adapter notices between
//! those two steps finds nothing to remove (`entries.get(&id)` is `None`)
//! and silently no-ops, after which the insert proceeds anyway — leaving the
//! id `Connected` forever for a session that is already gone, with the
//! caller never told. Insert-then-register closes that window: any firing
//! that can reach `entries` (which requires the same lock) necessarily
//! happens after the entry is already there.
//!
//! Holding the `entries` lock across the `on_unsolicited_disconnect` call
//! itself is safe only because of what `ports::db_gateway` requires of that
//! method's implementations: registering a listener "must never block,
//! never perform I/O, and never invoke it synchronously from within this
//! call." Given that guarantee, the call cannot re-enter this registry (or
//! deadlock against it) while the lock is held — it is a plain, terminating
//! store. If that contract ever loosened to allow synchronous invocation,
//! this ordering would need to release the lock before registering instead
//! (accepting the narrower race back for the broader liveness guarantee);
//! as written today, the stricter contract is what makes the tighter,
//! window-free ordering sound.
//!
//! ## Thread safety
//!
//! The internal map lives behind an `Arc<Mutex<_>>` (not a bare `Mutex` on
//! the struct) so the `on_unsolicited_disconnect` listener — `'static`,
//! callable from whatever thread the adapter's background runtime invokes it
//! on (ADR-006) — can hold its own clone of the map without borrowing
//! `self`. The listener never invokes the caller's notice while still
//! holding the map's lock (the same reentrancy lesson already learned in
//! `ports::fakes::Scriptable::drain`): a notice handler that itself calls
//! back into this registry (e.g. reconnecting immediately) must not
//! deadlock.

use crate::connection::DefinitionId;
use crate::ports::{DbGateway, DbSession, DisconnectNotice};
use std::collections::HashMap;
use std::collections::hash_map::Entry as MapEntry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use thiserror::Error;

/// Whether a live session is currently registered for a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// No live session is registered for this definition.
    Disconnected,
    /// A live session is registered for this definition.
    Connected,
}

/// Errors from operating on a [`SessionRegistry`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SessionRegistryError {
    /// `connect` was called for a definition that already has a session
    /// registered.
    #[error("a session is already connected for definition {0:?}")]
    AlreadyConnected(DefinitionId),
    /// `disconnect` was called for a definition with no session registered.
    #[error("no session is connected for definition {0:?}")]
    NotConnected(DefinitionId),
}

/// One registered session together with the generation it was registered
/// under — see the module's "Surfacing unsolicited mid-session disconnects"
/// section for why.
struct Entry {
    generation: u64,
    session: Box<dyn DbSession>,
}

/// The app-level live-session registry — see the module documentation.
///
/// Holds `gateway` as an `Arc<dyn DbGateway>`, not a borrowed `&'a dyn
/// DbGateway` (this type's original shape, through task 8) — settled at
/// task 17 together with the identical question for `CredentialLifecycle`
/// (`crate::credentials`'s own doc has the full rationale). The short
/// version: this registry ends up owned by the `cxx-qt` bridge's backing
/// struct, itself heap-owned by the generated QObject with no stack frame to
/// borrow a port from, and the same `Arc<dyn DbGateway>` the composition root
/// (task 20) constructs once must also reach the bridge invokables that call
/// `DbGateway::test_connection` directly — a borrowed `&'a dyn DbGateway`
/// cannot be that shared, cloneable handle. `DbGateway: Send + Sync`
/// (`crate::ports`) already makes `Arc<dyn DbGateway>` sound to hand to
/// however many owners need it.
pub struct SessionRegistry {
    gateway: Arc<dyn DbGateway>,
    entries: Arc<Mutex<HashMap<DefinitionId, Entry>>>,
    next_generation: AtomicU64,
}

impl SessionRegistry {
    /// Builds a registry over `gateway`, used to close sessions removed by
    /// `disconnect` (and any rejected as redundant by `connect`).
    pub fn new(gateway: Arc<dyn DbGateway>) -> Self {
        Self {
            gateway,
            entries: Arc::new(Mutex::new(HashMap::new())),
            next_generation: AtomicU64::new(0),
        }
    }

    /// Registers `session` — already opened via `DbGateway::open_session` —
    /// as the live session for `id`, transitioning it to
    /// [`SessionState::Connected`]. Wires `on_unsolicited_disconnect` so this
    /// id flips back to [`SessionState::Disconnected`] and
    /// `on_unsolicited_disconnect` fires if the session ever drops
    /// unexpectedly (see the module's "Surfacing unsolicited mid-session
    /// disconnects" section).
    ///
    /// Rejects the call with [`SessionRegistryError::AlreadyConnected`] if a
    /// session is already registered for `id`, routing `session` through
    /// `DbGateway::disconnect` first rather than dropping it (see the
    /// module's "One session per definition" section). The check and the
    /// insertion happen under one lock acquisition, so this rejection is
    /// exact even when two `connect` calls for the same `id` race each other
    /// (see the module's "Atomicity of `connect`" section).
    pub fn connect(
        &self,
        id: DefinitionId,
        session: Box<dyn DbSession>,
        on_unsolicited_disconnect: DisconnectNotice,
    ) -> Result<(), SessionRegistryError> {
        let mut entries = self.entries.lock().unwrap();
        match entries.entry(id) {
            MapEntry::Occupied(_) => {
                // Release the lock before calling into the gateway — arbitrary
                // caller-visible code must never run while this registry's own
                // lock is held (the module's "Thread safety" reentrancy rule).
                drop(entries);
                self.gateway.disconnect(session);
                Err(SessionRegistryError::AlreadyConnected(id))
            }
            MapEntry::Vacant(vacant) => {
                let generation = self.next_generation.fetch_add(1, Ordering::SeqCst);
                // Insert first, so the entry is already visible to anyone who
                // can reach `entries` (which requires this same lock) before
                // the listener below is registered — see "Atomicity of
                // `connect`" for why this ordering, not the reverse, is what
                // closes the register-before-insert window.
                let inserted = vacant.insert(Entry {
                    generation,
                    session,
                });
                let entries_for_listener = Arc::clone(&self.entries);
                inserted
                    .session
                    .on_unsolicited_disconnect(Box::new(move || {
                        let still_current = {
                            let mut entries = entries_for_listener.lock().unwrap();
                            let still_current = entries
                                .get(&id)
                                .is_some_and(|entry| entry.generation == generation);
                            if still_current {
                                entries.remove(&id);
                            }
                            still_current
                        };
                        if still_current {
                            on_unsolicited_disconnect();
                        }
                    }));
                Ok(())
            }
        }
    }

    /// Removes the session registered for `id`, if any, closing it via
    /// `DbGateway::disconnect`. Errors with
    /// [`SessionRegistryError::NotConnected`] if none is registered.
    pub fn disconnect(&self, id: DefinitionId) -> Result<(), SessionRegistryError> {
        let entry = self
            .entries
            .lock()
            .unwrap()
            .remove(&id)
            .ok_or(SessionRegistryError::NotConnected(id))?;
        self.gateway.disconnect(entry.session);
        Ok(())
    }

    /// Whether a live session is currently registered for `id`.
    pub fn state(&self, id: DefinitionId) -> SessionState {
        if self.entries.lock().unwrap().contains_key(&id) {
            SessionState::Connected
        } else {
            SessionState::Disconnected
        }
    }

    /// Looks up the live session registered for `id` and, if one exists,
    /// calls `f` with a borrowed `&dyn DbSession` reference to it, returning
    /// `Some(f`'s result`)`; `None` if no session is registered for `id`.
    ///
    /// This is how a later port consumer (reverse-engineering's
    /// `Introspector`, `specs/reverse-engineering/tasks.md` task 21) reaches
    /// an already-connected session by definition id — every operation on
    /// [`crate::ports::Introspector`]-shaped ports (`Introspector::
    /// discover_schemas`/`extract`, `ImportOrchestrator::import`) is
    /// itself fire-and-forget: it only needs the `&dyn DbSession` borrow for
    /// the instant of the call that kicks the operation off (queuing work on
    /// the adapter's own background runtime and returning a
    /// [`crate::ports::CancellationHandle`] immediately), never across the
    /// operation's full lifetime — so a callback-scoped borrow, rather than
    /// a longer-lived handle this registry would otherwise have to hand out
    /// unsafely, is enough. `f`'s own return value (typically a
    /// `Box<dyn CancellationHandle>`) escapes this call by ordinary value,
    /// not by reference, so nothing here outlives the lock.
    ///
    /// Holds the `entries` lock for `f`'s entire duration — safe by the same
    /// reasoning the module's "Thread safety" section already establishes
    /// for `connect`'s own `on_unsolicited_disconnect` registration: `f` is
    /// expected to do nothing but kick off a fire-and-forget port call (no
    /// blocking, no I/O, no re-entry into this registry), so the lock is
    /// held only as long as that call itself takes to return, matching
    /// every other short critical section in this type. A port
    /// implementation whose `discover_schemas`/`extract`/`import` call
    /// happens to deliver its result *synchronously* from within this same
    /// call (a test double scripted for immediate delivery, for instance)
    /// is still safe: the completion closure such a call invokes never
    /// calls back into this registry either, so no reentrant lock
    /// acquisition is possible either way.
    pub fn with_session<R>(
        &self,
        id: DefinitionId,
        f: impl FnOnce(&dyn DbSession) -> R,
    ) -> Option<R> {
        let entries = self.entries.lock().unwrap();
        entries.get(&id).map(|entry| f(entry.session.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{
        ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
    };
    use crate::ports::fakes::{Delivery, FakeDbGateway};

    fn definition(name: &str) -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new(name).unwrap(),
            Host::new("db.example.com").unwrap(),
            Port::new(5432).unwrap(),
            DatabaseName::new("app").unwrap(),
            Username::new("alice").unwrap(),
            TlsMode::VerifyFull,
        )
    }

    /// Opens (synchronously, `Delivery::Immediate`) a fake session named
    /// `name` on `gateway`, scripting the outcome first, and returns the
    /// `Box<dyn DbSession>` the fake handed back.
    fn open_fake_session(gateway: &FakeDbGateway, name: &str) -> Box<dyn DbSession> {
        gateway.script_open_session(name, Ok(()), Delivery::Immediate);
        let captured: Arc<Mutex<Option<Box<dyn DbSession>>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&captured);
        let _handle = gateway.open_session(
            &definition(name),
            None,
            Box::new(move |result| {
                *slot.lock().unwrap() = result.ok();
            }),
        );
        captured.lock().unwrap().take().expect("fake session")
    }

    /// A notice callback plus a shared flag recording whether it fired.
    fn notice() -> (Arc<Mutex<bool>>, DisconnectNotice) {
        let fired = Arc::new(Mutex::new(false));
        let flag = Arc::clone(&fired);
        let callback: DisconnectNotice = Box::new(move || {
            *flag.lock().unwrap() = true;
        });
        (fired, callback)
    }

    #[test]
    fn state_of_an_unregistered_definition_is_disconnected() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);

        assert_eq!(
            registry.state(DefinitionId::new(1)),
            SessionState::Disconnected
        );
    }

    #[test]
    fn connect_transitions_the_definition_to_connected() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session = open_fake_session(&gateway, "prod");
        let (_fired, notice) = notice();

        registry.connect(id, session, notice).unwrap();

        assert_eq!(registry.state(id), SessionState::Connected);
    }

    #[test]
    fn connecting_one_definition_does_not_affect_another() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let prod_id = DefinitionId::new(1);
        let staging_id = DefinitionId::new(2);
        let session = open_fake_session(&gateway, "prod");
        let (_fired, notice) = notice();

        registry.connect(prod_id, session, notice).unwrap();

        assert_eq!(registry.state(prod_id), SessionState::Connected);
        assert_eq!(registry.state(staging_id), SessionState::Disconnected);
    }

    #[test]
    fn connect_rejects_a_session_already_registered_for_the_same_id_and_closes_the_redundant_one() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let first = open_fake_session(&gateway, "prod");
        let (_fired_first, notice_first) = notice();
        registry.connect(id, first, notice_first).unwrap();

        let second = open_fake_session(&gateway, "prod");
        let (_fired_second, notice_second) = notice();
        let result = registry.connect(id, second, notice_second);

        assert_eq!(result, Err(SessionRegistryError::AlreadyConnected(id)));
        assert_eq!(
            gateway.disconnect_call_count(),
            1,
            "the redundant session must be closed via the gateway, not dropped"
        );
        assert_eq!(
            registry.state(id),
            SessionState::Connected,
            "the original session must remain registered"
        );
    }

    #[test]
    fn disconnect_transitions_back_to_disconnected_and_closes_the_session() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session = open_fake_session(&gateway, "prod");
        let (_fired, notice) = notice();
        registry.connect(id, session, notice).unwrap();

        registry.disconnect(id).unwrap();

        assert_eq!(registry.state(id), SessionState::Disconnected);
        assert_eq!(gateway.disconnect_call_count(), 1);
    }

    #[test]
    fn disconnect_of_an_unregistered_definition_is_an_error() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);

        let result = registry.disconnect(id);

        assert_eq!(result, Err(SessionRegistryError::NotConnected(id)));
    }

    #[test]
    fn an_unsolicited_disconnect_transitions_to_disconnected_and_fires_the_notice() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session = open_fake_session(&gateway, "prod");
        let (fired, notice) = notice();
        registry.connect(id, session, notice).unwrap();

        gateway.simulate_unsolicited_disconnect("prod");

        assert_eq!(registry.state(id), SessionState::Disconnected);
        assert!(*fired.lock().unwrap(), "the notice must fire");
        assert_eq!(
            gateway.disconnect_call_count(),
            0,
            "an unsolicited disconnect must not route through DbGateway::disconnect — \
             the adapter has already released the connection's own resources"
        );
    }

    #[test]
    fn an_unsolicited_disconnect_after_an_explicit_disconnect_does_not_refire_the_notice() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session = open_fake_session(&gateway, "prod");
        let (fired, notice) = notice();
        registry.connect(id, session, notice).unwrap();
        registry.disconnect(id).unwrap();

        // A stale notice from the already-disconnected session firing late
        // must not resurrect the entry or invoke the notice again.
        gateway.simulate_unsolicited_disconnect("prod");

        assert_eq!(registry.state(id), SessionState::Disconnected);
        assert!(
            !*fired.lock().unwrap(),
            "an explicitly disconnected session's stale notice must not fire"
        );
    }

    #[test]
    fn reconnecting_after_an_unsolicited_disconnect_succeeds() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session = open_fake_session(&gateway, "prod");
        let (_fired, on_disconnect) = notice();
        registry.connect(id, session, on_disconnect).unwrap();
        gateway.simulate_unsolicited_disconnect("prod");

        let session = open_fake_session(&gateway, "prod");
        let (_fired_again, on_disconnect_again) = notice();
        let result = registry.connect(id, session, on_disconnect_again);

        assert!(result.is_ok());
        assert_eq!(registry.state(id), SessionState::Connected);
    }

    /// Regression test for the check-then-insert race a cascade review
    /// caught in the original `connect` (two independent lock acquisitions):
    /// two threads racing `connect` for the same id, synchronized on a
    /// `Barrier` so both reach the critical section together, must still
    /// admit exactly one winner — never two, never zero.
    #[test]
    fn exactly_one_of_two_concurrent_connects_for_the_same_id_wins() {
        use std::sync::Barrier;
        use std::thread;

        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session_one = open_fake_session(&gateway, "one");
        let session_two = open_fake_session(&gateway, "two");
        let (_fired_one, notice_one) = notice();
        let (_fired_two, notice_two) = notice();
        let barrier = Barrier::new(2);

        let (result_one, result_two) = thread::scope(|scope| {
            let handle_one = scope.spawn(|| {
                barrier.wait();
                registry.connect(id, session_one, notice_one)
            });
            let handle_two = scope.spawn(|| {
                barrier.wait();
                registry.connect(id, session_two, notice_two)
            });
            (handle_one.join().unwrap(), handle_two.join().unwrap())
        });

        let (winner, loser): (
            Result<(), SessionRegistryError>,
            Result<(), SessionRegistryError>,
        ) = match (result_one, result_two) {
            (Ok(()), Err(loser_error)) => (Ok(()), Err(loser_error)),
            (Err(loser_error), Ok(())) => (Ok(()), Err(loser_error)),
            (Ok(()), Ok(())) => panic!(
                "two concurrent connects for the same id both succeeded — \
                 the loser's session was silently orphaned"
            ),
            (Err(_), Err(_)) => panic!("one of the two racing connects must win"),
        };
        assert!(winner.is_ok());
        assert_eq!(loser, Err(SessionRegistryError::AlreadyConnected(id)));
        assert_eq!(
            gateway.disconnect_call_count(),
            1,
            "the loser's session must be routed through the gateway, not dropped"
        );
        assert_eq!(registry.state(id), SessionState::Connected);

        // The survivor must be a real, working entry (not a phantom left
        // behind by the race) — an explicit disconnect on it must succeed
        // and route through the gateway exactly once more.
        registry.disconnect(id).unwrap();
        assert_eq!(gateway.disconnect_call_count(), 2);
    }

    #[test]
    fn with_session_is_none_for_an_unregistered_definition() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);

        let result = registry.with_session(DefinitionId::new(1), |_session| "called");

        assert_eq!(result, None);
    }

    #[test]
    fn with_session_calls_f_with_the_registered_session_and_returns_its_result() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session = open_fake_session(&gateway, "prod");
        let (_fired, notice) = notice();
        registry.connect(id, session, notice).unwrap();

        let result = registry.with_session(id, |_session| 42);

        assert_eq!(result, Some(42));
    }

    #[test]
    fn with_session_never_reaches_a_session_disconnected_in_the_meantime() {
        let gateway = Arc::new(FakeDbGateway::new());
        let registry = SessionRegistry::new(Arc::clone(&gateway) as Arc<dyn DbGateway>);
        let id = DefinitionId::new(1);
        let session = open_fake_session(&gateway, "prod");
        let (_fired, notice) = notice();
        registry.connect(id, session, notice).unwrap();
        registry.disconnect(id).unwrap();

        let result = registry.with_session(id, |_session| "called");

        assert_eq!(result, None);
    }
}
