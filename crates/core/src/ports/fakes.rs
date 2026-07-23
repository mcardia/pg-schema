//! In-memory fakes for the three port traits, colocated with the ports
//! module per docs/standards/TESTING.md ("Unit tests live in `#[cfg(test)]`
//! modules colocated with the code under test") — this whole module is
//! test-only support code, compiled into no release artifact. Later tasks
//! reuse these directly: task 7 (credential lifecycle rules over
//! `FakeSecretStore`), task 8 (session registry over `FakeDbGateway`).

use super::db_gateway::{
    CancellationHandle, DbGateway, DbSession, DisconnectNotice, SessionOutcomeCallback,
    TestOutcomeCallback,
};
use super::definition_store::{DefinitionStore, DefinitionStoreError};
use super::secret::Secret;
use super::secret_store::{SecretStore, SecretStoreError};
use crate::connection::{
    ConnectionDefinition, ConnectionFailure, DefinitionId, DefinitionsCollection, TestOutcome,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// In-memory `SecretStore`: a `HashMap` keyed by `DefinitionId`, with an
/// availability toggle and an access-denial toggle so task 7's credential
/// lifecycle / degradation-state tests can simulate both ADR-004 exception
/// paths ("no keyring daemon running", "the user declined the access
/// prompt") without any real D-Bus dependency. `deny_access` gates all
/// three operations uniformly (not just `store`): `SecretStoreError::
/// AccessDenied`'s own doc is generic ("the store is reachable but refused
/// this operation"), and a future test may well want to exercise a
/// declined access prompt on `retrieve` (spec: "the app prompts on
/// connect") just as plausibly as on `store` (spec: "save proceeds without
/// the password").
pub(crate) struct FakeSecretStore {
    secrets: Mutex<HashMap<DefinitionId, Secret>>,
    available: Mutex<bool>,
    deny_access: Mutex<bool>,
}

impl FakeSecretStore {
    /// A fake store that starts available and grants access.
    pub(crate) fn new() -> Self {
        Self {
            secrets: Mutex::new(HashMap::new()),
            available: Mutex::new(true),
            deny_access: Mutex::new(false),
        }
    }

    /// Simulates no persistent secret store being reachable at all
    /// (ADR-004 degradation).
    pub(crate) fn set_available(&self, available: bool) {
        *self.available.lock().unwrap() = available;
    }

    /// Simulates the user declining the keyring access prompt (spec:
    /// "Keyring access denied by the user — save proceeds without the
    /// password"), for every operation.
    pub(crate) fn set_deny_access(&self, deny: bool) {
        *self.deny_access.lock().unwrap() = deny;
    }
}

impl Default for FakeSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for FakeSecretStore {
    fn is_available(&self) -> bool {
        *self.available.lock().unwrap()
    }

    fn store(&self, id: DefinitionId, password: Secret) -> Result<(), SecretStoreError> {
        if !self.is_available() {
            return Err(SecretStoreError::Unavailable);
        }
        if *self.deny_access.lock().unwrap() {
            return Err(SecretStoreError::AccessDenied);
        }
        self.secrets.lock().unwrap().insert(id, password);
        Ok(())
    }

    fn retrieve(&self, id: DefinitionId) -> Result<Option<Secret>, SecretStoreError> {
        if !self.is_available() {
            return Err(SecretStoreError::Unavailable);
        }
        if *self.deny_access.lock().unwrap() {
            return Err(SecretStoreError::AccessDenied);
        }
        Ok(self.secrets.lock().unwrap().get(&id).cloned())
    }

    fn delete(&self, id: DefinitionId) -> Result<(), SecretStoreError> {
        if !self.is_available() {
            return Err(SecretStoreError::Unavailable);
        }
        if *self.deny_access.lock().unwrap() {
            return Err(SecretStoreError::AccessDenied);
        }
        self.secrets.lock().unwrap().remove(&id);
        Ok(())
    }
}

/// In-memory `DefinitionStore`: holds one collection snapshot, replaced
/// wholesale on `save` and handed back by value (cloned) on `load` — good
/// enough for tasks 7/8/9's tests, which only need the load/save round
/// trip to work, not real file I/O (that is adapter-config's integration
/// tests, tasks 10/11).
///
/// Mirrors the port's additive `take_recovery_warning` (task 11): this
/// fake never encounters a real corrupt file, so nothing sets a warning on
/// its own, but `simulate_recovery_warning` lets a test script one anyway
/// — keeping this fake capable of exercising every port-level signal a
/// real implementation can produce.
pub(crate) struct FakeDefinitionStore {
    collection: Mutex<DefinitionsCollection>,
    recovery_warning: Mutex<Option<String>>,
}

impl FakeDefinitionStore {
    pub(crate) fn new() -> Self {
        Self {
            collection: Mutex::new(DefinitionsCollection::new()),
            recovery_warning: Mutex::new(None),
        }
    }

    /// Scripts a recovery warning for the next `take_recovery_warning` call
    /// to return, as if a corrupt-file recovery had just happened.
    pub(crate) fn simulate_recovery_warning(&self, reason: &str) {
        *self.recovery_warning.lock().unwrap() = Some(reason.to_string());
    }
}

impl Default for FakeDefinitionStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DefinitionStore for FakeDefinitionStore {
    fn load(&self) -> Result<DefinitionsCollection, DefinitionStoreError> {
        Ok(self.collection.lock().unwrap().clone())
    }

    fn save(&self, collection: &DefinitionsCollection) -> Result<(), DefinitionStoreError> {
        *self.collection.lock().unwrap() = collection.clone();
        Ok(())
    }

    fn take_recovery_warning(&self) -> Option<String> {
        self.recovery_warning.lock().unwrap().take()
    }

    /// Mirrors the real adapter's peek: reads the same slot
    /// `take_recovery_warning` drains, without draining it — a scripted
    /// warning stays visible to `has_recovery_warning` across any number of
    /// calls until something actually calls `take_recovery_warning`.
    fn has_recovery_warning(&self) -> bool {
        self.recovery_warning.lock().unwrap().is_some()
    }
}

/// How a fake `DbGateway` operation delivers its scripted outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// Invoke the callback inline, before the call returns — the default
    /// for tests that only care about the outcome, not cancellation.
    Immediate,
    /// Hold the callback back until `FakeDbGateway::drain_pending` runs,
    /// so a test can call `cancel()` on the returned handle first. This is
    /// what turns "cancel before delivery" into an observed behavior
    /// rather than a foregone conclusion.
    Deferred,
}

/// One callback held back by a `Deferred` delivery, together with the
/// cancellation flag shared with the handle the caller already holds.
struct Pending<O> {
    cancelled: Arc<AtomicBool>,
    outcome: O,
    callback: Box<dyn FnOnce(O) + Send>,
}

/// Shared machinery behind one scriptable, cancellable fake operation kind
/// (`test_connection` or `open_session`): outcomes scripted per definition
/// name, delivered either immediately or held pending an explicit drain.
struct Scriptable<O> {
    scripted: Mutex<HashMap<String, (O, Delivery)>>,
    pending: Mutex<Vec<Pending<O>>>,
}

impl<O> Default for Scriptable<O> {
    fn default() -> Self {
        Self {
            scripted: Mutex::new(HashMap::new()),
            pending: Mutex::new(Vec::new()),
        }
    }
}

impl<O: Clone + Send + 'static> Scriptable<O> {
    fn script(&self, name: &str, outcome: O, delivery: Delivery) {
        self.scripted
            .lock()
            .unwrap()
            .insert(name.to_string(), (outcome, delivery));
    }

    /// Resolves the scripted outcome for `name` and either invokes
    /// `callback` immediately or holds it pending `drain`, per the
    /// scripted `Delivery`. Returns the cancellation flag shared with the
    /// handle handed back to the caller.
    ///
    /// Panics if nothing was scripted for `name`: a fake only has a
    /// meaningful outcome to return once a test scripts one, so an
    /// unscripted call is a test-authoring mistake, not a runtime
    /// condition to handle gracefully.
    fn dispatch(&self, name: &str, callback: Box<dyn FnOnce(O) + Send>) -> Arc<AtomicBool> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (outcome, delivery) = self
            .scripted
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or_else(|| panic!("no outcome scripted for definition name {name:?}"));
        match delivery {
            Delivery::Immediate => callback(outcome),
            Delivery::Deferred => self.pending.lock().unwrap().push(Pending {
                cancelled: Arc::clone(&cancelled),
                outcome,
                callback,
            }),
        }
        cancelled
    }

    /// Delivers every pending deferred outcome, skipping (dropping,
    /// without ever invoking its callback) any whose handle was cancelled
    /// first.
    ///
    /// Collects the due entries into an owned `Vec` in their own
    /// statement first, so the `pending` lock is released before any
    /// callback runs, rather than held for the whole loop. Invoking
    /// callbacks while still holding that lock would deadlock the first
    /// time a callback re-entered `dispatch`/`drain` on this same
    /// `Scriptable` (`std::sync::Mutex` is not reentrant on one thread) —
    /// exactly the kind of follow-up call task 7/8's tests, which reuse
    /// this fake directly, are liable to make from inside a completion
    /// callback.
    fn drain(&self) {
        let due: Vec<Pending<O>> = self.pending.lock().unwrap().drain(..).collect();
        for pending in due {
            if !pending.cancelled.load(Ordering::SeqCst) {
                (pending.callback)(pending.outcome);
            }
        }
    }
}

/// The `CancellationHandle` returned by `FakeDbGateway`'s operations. Wraps
/// the `Arc<AtomicBool>` flag shared with the (possibly still pending)
/// delivery, so `cancel()`/`is_cancelled()` observe and control exactly
/// the state `Scriptable::drain` checks.
struct FakeCancellationHandle {
    cancelled: Arc<AtomicBool>,
}

impl CancellationHandle for FakeCancellationHandle {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// The shared storage slot behind one fake session's
/// `on_unsolicited_disconnect` listener. Cloning shares the same slot (an
/// `Arc` internally), which is exactly how `FakeDbGateway` reaches into a
/// session it already handed away to a caller (task 8's session registry):
/// the gateway keeps its own clone, keyed by definition name, so a test can
/// fire the listener via `FakeDbGateway::simulate_unsolicited_disconnect`
/// without needing the caller to hand the session itself back.
#[derive(Clone, Default)]
struct DisconnectTrigger(Arc<Mutex<Option<DisconnectNotice>>>);

impl DisconnectTrigger {
    fn register(&self, listener: DisconnectNotice) {
        *self.0.lock().unwrap() = Some(listener);
    }

    /// Invokes the registered listener, if any, consuming it so a second
    /// `fire` is a no-op. Mirrors `on_unsolicited_disconnect`'s own
    /// "at most once" contract.
    fn fire(&self) {
        if let Some(listener) = self.0.lock().unwrap().take() {
            listener();
        }
    }
}

/// A fake `DbSession`: behaviorless beyond storing whatever listener
/// `on_unsolicited_disconnect` registers, via a [`DisconnectTrigger`] shared
/// with the `FakeDbGateway` that created it — matching the port's own
/// `DbSession` contract at this feature's scope (see `ports::db_gateway`).
struct FakeDbSession {
    trigger: DisconnectTrigger,
}

impl DbSession for FakeDbSession {
    fn on_unsolicited_disconnect(&self, listener: DisconnectNotice) {
        self.trigger.register(listener);
    }
}

/// In-memory `DbGateway`: pre-programmed per-definition-name outcomes for
/// `test_connection` and `open_session`, each independently scriptable as
/// immediate or deferred, plus cancellation observability via the returned
/// `CancellationHandle`. The credential parameter the port now carries
/// (see `db_gateway`'s "Credential channel" doc) is accepted but ignored
/// here: outcomes are scripted per definition name only, since no current
/// test needs the fake to behave differently depending on the credential
/// it was handed.
pub(crate) struct FakeDbGateway {
    test_connection: Scriptable<Result<TestOutcome, ConnectionFailure>>,
    open_session: Scriptable<Result<(), ConnectionFailure>>,
    /// The `DisconnectTrigger` behind the most recently opened session for
    /// each definition name, so `simulate_unsolicited_disconnect` can reach
    /// it after the session itself has been handed away to a caller. Only
    /// ever grows/overwrites per name — a fake's test-support bookkeeping,
    /// not a model of real connection lifetime. `Arc`-wrapped (not a bare
    /// `Mutex` field) so `open_session`'s `'static` completion closure can
    /// hold its own clone rather than borrowing `self` — the closure may
    /// outlive this method call by a wide margin under `Delivery::Deferred`.
    live_sessions: Arc<Mutex<HashMap<String, DisconnectTrigger>>>,
    /// How many times `disconnect` has been called — lets a test assert
    /// that a session was actually routed through the gateway to close it,
    /// rather than merely dropped.
    disconnect_calls: Mutex<u32>,
}

impl FakeDbGateway {
    pub(crate) fn new() -> Self {
        Self {
            test_connection: Scriptable::default(),
            open_session: Scriptable::default(),
            live_sessions: Arc::new(Mutex::new(HashMap::new())),
            disconnect_calls: Mutex::new(0),
        }
    }

    /// Scripts the outcome `test_connection` reports for a definition
    /// named `name`.
    pub(crate) fn script_test_connection(
        &self,
        name: &str,
        outcome: Result<TestOutcome, ConnectionFailure>,
        delivery: Delivery,
    ) {
        self.test_connection.script(name, outcome, delivery);
    }

    /// Scripts whether `open_session` succeeds (a fresh `FakeDbSession` is
    /// handed back) or fails with `failure`, for a definition named
    /// `name`.
    pub(crate) fn script_open_session(
        &self,
        name: &str,
        outcome: Result<(), ConnectionFailure>,
        delivery: Delivery,
    ) {
        self.open_session.script(name, outcome, delivery);
    }

    /// Delivers every deferred outcome scripted so far, for both
    /// operation kinds, skipping any whose handle was cancelled first.
    pub(crate) fn drain_pending(&self) {
        self.test_connection.drain();
        self.open_session.drain();
    }

    /// Simulates the most recently opened fake session for the definition
    /// named `name` dropping unexpectedly (spec: "a connection dropped
    /// mid-session"), firing whatever `on_unsolicited_disconnect` listener
    /// its holder (task 8's `SessionRegistry`) registered on it — a no-op if
    /// none was registered, or if it already fired once. Panics if no
    /// session was ever successfully opened for `name`: mirrors
    /// `Scriptable::dispatch`'s "unscripted call is a test-authoring
    /// mistake" stance.
    pub(crate) fn simulate_unsolicited_disconnect(&self, name: &str) {
        let trigger = self
            .live_sessions
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or_else(|| panic!("no session ever opened for definition name {name:?}"));
        trigger.fire();
    }

    /// How many times `disconnect` has been called.
    pub(crate) fn disconnect_call_count(&self) -> u32 {
        *self.disconnect_calls.lock().unwrap()
    }
}

impl Default for FakeDbGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl DbGateway for FakeDbGateway {
    fn test_connection(
        &self,
        definition: &ConnectionDefinition,
        _credential: Option<Secret>,
        on_complete: TestOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        let cancelled = self
            .test_connection
            .dispatch(definition.name().as_str(), on_complete);
        Box::new(FakeCancellationHandle { cancelled })
    }

    fn open_session(
        &self,
        definition: &ConnectionDefinition,
        _credential: Option<Secret>,
        on_complete: SessionOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        let name = definition.name().as_str().to_string();
        let live_sessions = Arc::clone(&self.live_sessions);
        let wrapped: Box<dyn FnOnce(Result<(), ConnectionFailure>) + Send> =
            Box::new(move |result| {
                on_complete(result.map(|()| {
                    let trigger = DisconnectTrigger::default();
                    live_sessions.lock().unwrap().insert(name, trigger.clone());
                    Box::new(FakeDbSession { trigger }) as Box<dyn DbSession>
                }))
            });
        let cancelled = self
            .open_session
            .dispatch(definition.name().as_str(), wrapped);
        Box::new(FakeCancellationHandle { cancelled })
    }

    fn disconnect(&self, _session: Box<dyn DbSession>) {
        // The fake holds no real connection to release; disconnect only
        // records that it was called, so a caller (task 8's registry) can
        // be tested for actually routing a removed session through the
        // gateway rather than merely dropping it.
        *self.disconnect_calls.lock().unwrap() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{
        ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
    };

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

    /// A captured callback outcome (`Arc<Mutex<_>>` rather than
    /// `Rc<RefCell<_>>` because the callback type is `+ Send`) paired with
    /// the callback itself.
    type Captured<T> = (Arc<Mutex<Option<T>>>, Box<dyn FnOnce(T) + Send>);

    /// Captures the single value a `FnOnce` callback is invoked with, for
    /// assertion after the call.
    fn capture<T: Send + 'static>() -> Captured<T> {
        let slot = Arc::new(Mutex::new(None));
        let slot_for_closure = Arc::clone(&slot);
        let callback: Box<dyn FnOnce(T) + Send> = Box::new(move |value: T| {
            *slot_for_closure.lock().unwrap() = Some(value);
        });
        (slot, callback)
    }

    mod secret_store {
        use super::*;

        #[test]
        fn store_then_retrieve_round_trips_the_password() {
            let store = FakeSecretStore::new();
            let id = DefinitionId::new(1);

            store.store(id, Secret::new("s3cret")).unwrap();

            assert_eq!(store.retrieve(id).unwrap(), Some(Secret::new("s3cret")));
        }

        #[test]
        fn retrieve_of_an_id_with_no_stored_password_is_ok_none() {
            let store = FakeSecretStore::new();
            let id = DefinitionId::new(1);

            assert_eq!(store.retrieve(id).unwrap(), None);
        }

        #[test]
        fn delete_removes_a_previously_stored_password() {
            let store = FakeSecretStore::new();
            let id = DefinitionId::new(1);
            store.store(id, Secret::new("s3cret")).unwrap();

            store.delete(id).unwrap();

            assert_eq!(store.retrieve(id).unwrap(), None);
        }

        #[test]
        fn deleting_an_id_with_nothing_stored_is_not_an_error() {
            let store = FakeSecretStore::new();

            assert!(store.delete(DefinitionId::new(1)).is_ok());
        }

        #[test]
        fn is_available_defaults_to_true() {
            let store = FakeSecretStore::new();

            assert!(store.is_available());
        }

        #[test]
        fn unavailable_store_rejects_every_operation() {
            let store = FakeSecretStore::new();
            let id = DefinitionId::new(1);
            store.set_available(false);

            assert!(!store.is_available());
            assert_eq!(
                store.store(id, Secret::new("s3cret")),
                Err(SecretStoreError::Unavailable)
            );
            assert_eq!(store.retrieve(id), Err(SecretStoreError::Unavailable));
            assert_eq!(store.delete(id), Err(SecretStoreError::Unavailable));
        }

        #[test]
        fn denying_access_rejects_store_but_leaves_the_store_available() {
            let store = FakeSecretStore::new();
            store.set_deny_access(true);

            assert!(store.is_available());
            assert_eq!(
                store.store(DefinitionId::new(1), Secret::new("s3cret")),
                Err(SecretStoreError::AccessDenied)
            );
        }

        #[test]
        fn denying_access_also_rejects_retrieve_and_delete() {
            let store = FakeSecretStore::new();
            let id = DefinitionId::new(1);
            store.store(id, Secret::new("s3cret")).unwrap();

            store.set_deny_access(true);

            assert_eq!(store.retrieve(id), Err(SecretStoreError::AccessDenied));
            assert_eq!(store.delete(id), Err(SecretStoreError::AccessDenied));
        }
    }

    mod definition_store {
        use super::*;

        #[test]
        fn a_fresh_store_loads_an_empty_collection() {
            let store = FakeDefinitionStore::new();

            assert!(store.load().unwrap().list().is_empty());
        }

        #[test]
        fn save_then_load_round_trips_the_collection() {
            let store = FakeDefinitionStore::new();
            let mut collection = DefinitionsCollection::new();
            collection.add(definition("prod")).unwrap();

            store.save(&collection).unwrap();
            let loaded = store.load().unwrap();

            assert_eq!(loaded.list().len(), 1);
            assert_eq!(loaded.list()[0].1.name().as_str(), "prod");
        }

        #[test]
        fn save_replaces_whatever_was_previously_saved() {
            let store = FakeDefinitionStore::new();
            let mut first = DefinitionsCollection::new();
            first.add(definition("prod")).unwrap();
            store.save(&first).unwrap();

            let mut second = DefinitionsCollection::new();
            second.add(definition("staging")).unwrap();
            store.save(&second).unwrap();

            let loaded = store.load().unwrap();
            assert_eq!(loaded.list().len(), 1);
            assert_eq!(loaded.list()[0].1.name().as_str(), "staging");
        }

        #[test]
        fn a_fresh_store_has_no_recovery_warning() {
            let store = FakeDefinitionStore::new();

            assert_eq!(store.take_recovery_warning(), None);
        }

        #[test]
        fn take_recovery_warning_returns_the_scripted_reason_exactly_once() {
            let store = FakeDefinitionStore::new();
            store.simulate_recovery_warning("connections.json was corrupt");

            assert_eq!(
                store.take_recovery_warning(),
                Some("connections.json was corrupt".to_string())
            );
            assert_eq!(
                store.take_recovery_warning(),
                None,
                "a taken warning must not be reported again"
            );
        }

        #[test]
        fn a_fresh_store_has_no_pending_recovery_warning() {
            let store = FakeDefinitionStore::new();

            assert!(!store.has_recovery_warning());
        }

        #[test]
        fn has_recovery_warning_peeks_without_draining() {
            let store = FakeDefinitionStore::new();
            store.simulate_recovery_warning("connections.json was corrupt");

            assert!(store.has_recovery_warning());
            assert!(
                store.has_recovery_warning(),
                "peeking must be repeatable -- it must never drain the warning"
            );

            assert_eq!(
                store.take_recovery_warning(),
                Some("connections.json was corrupt".to_string()),
                "the warning must still be there for the real, one-shot reader"
            );
            assert!(
                !store.has_recovery_warning(),
                "once taken, the peek must reflect that nothing is pending anymore"
            );
        }
    }

    mod db_gateway {
        use super::*;

        #[test]
        fn test_connection_delivers_the_scripted_success_immediately() {
            let gateway = FakeDbGateway::new();
            gateway.script_test_connection(
                "prod",
                Ok(TestOutcome::new("16.2")),
                Delivery::Immediate,
            );
            let (result, callback) = capture();

            let _handle = gateway.test_connection(&definition("prod"), None, callback);

            assert_eq!(*result.lock().unwrap(), Some(Ok(TestOutcome::new("16.2"))));
        }

        #[test]
        fn test_connection_accepts_an_explicit_credential() {
            let gateway = FakeDbGateway::new();
            gateway.script_test_connection(
                "prod",
                Ok(TestOutcome::new("16.2")),
                Delivery::Immediate,
            );
            let (result, callback) = capture();

            let _handle =
                gateway.test_connection(&definition("prod"), Some(Secret::new("s3cret")), callback);

            assert_eq!(*result.lock().unwrap(), Some(Ok(TestOutcome::new("16.2"))));
        }

        #[test]
        fn test_connection_delivers_the_scripted_failure_immediately() {
            let gateway = FakeDbGateway::new();
            gateway.script_test_connection(
                "prod",
                Err(ConnectionFailure::AuthFailed),
                Delivery::Immediate,
            );
            let (result, callback) = capture();

            let _handle = gateway.test_connection(&definition("prod"), None, callback);

            assert_eq!(
                *result.lock().unwrap(),
                Some(Err(ConnectionFailure::AuthFailed))
            );
        }

        #[test]
        fn cancelling_a_deferred_test_connection_before_drain_prevents_delivery() {
            let gateway = FakeDbGateway::new();
            gateway.script_test_connection(
                "prod",
                Ok(TestOutcome::new("16.2")),
                Delivery::Deferred,
            );
            let (result, callback) = capture();

            let handle = gateway.test_connection(&definition("prod"), None, callback);
            handle.cancel();
            gateway.drain_pending();

            assert!(handle.is_cancelled());
            assert_eq!(
                *result.lock().unwrap(),
                None,
                "a cancelled operation must never invoke its callback"
            );
        }

        #[test]
        fn draining_a_deferred_test_connection_without_cancelling_delivers_it() {
            let gateway = FakeDbGateway::new();
            gateway.script_test_connection(
                "prod",
                Ok(TestOutcome::new("16.2")),
                Delivery::Deferred,
            );
            let (result, callback) = capture();

            let handle = gateway.test_connection(&definition("prod"), None, callback);
            gateway.drain_pending();

            assert!(!handle.is_cancelled());
            assert_eq!(*result.lock().unwrap(), Some(Ok(TestOutcome::new("16.2"))));
        }

        #[test]
        fn each_operation_gets_its_own_independent_cancellation_handle() {
            let gateway = FakeDbGateway::new();
            gateway.script_test_connection(
                "prod",
                Ok(TestOutcome::new("16.2")),
                Delivery::Deferred,
            );
            let (_result_one, callback_one) = capture();
            let (_result_two, callback_two) = capture();

            let handle_one = gateway.test_connection(&definition("prod"), None, callback_one);
            let handle_two = gateway.test_connection(&definition("prod"), None, callback_two);
            handle_one.cancel();

            assert!(handle_one.is_cancelled());
            assert!(!handle_two.is_cancelled());
        }

        #[test]
        fn cancel_is_idempotent() {
            let gateway = FakeDbGateway::new();
            gateway.script_test_connection(
                "prod",
                Ok(TestOutcome::new("16.2")),
                Delivery::Deferred,
            );
            let (_result, callback) = capture();

            let handle = gateway.test_connection(&definition("prod"), None, callback);
            handle.cancel();
            handle.cancel();

            assert!(handle.is_cancelled());
        }

        #[test]
        #[should_panic(expected = "no outcome scripted")]
        fn test_connection_panics_if_nothing_was_scripted_for_the_definition() {
            let gateway = FakeDbGateway::new();
            let (_result, callback) = capture();

            let _ = gateway.test_connection(&definition("unscripted"), None, callback);
        }

        #[test]
        fn open_session_delivers_a_session_that_disconnect_accepts() {
            let gateway = FakeDbGateway::new();
            gateway.script_open_session("prod", Ok(()), Delivery::Immediate);
            let (result, callback) = capture();

            let _handle = gateway.open_session(&definition("prod"), None, callback);

            let session = result.lock().unwrap().take().unwrap().unwrap();
            gateway.disconnect(session);
        }

        #[test]
        fn open_session_delivers_the_scripted_failure() {
            let gateway = FakeDbGateway::new();
            gateway.script_open_session(
                "prod",
                Err(ConnectionFailure::NetworkUnreachable),
                Delivery::Immediate,
            );
            let (result, callback) = capture();

            let _handle = gateway.open_session(&definition("prod"), None, callback);

            assert_eq!(
                result.lock().unwrap().take().unwrap().err(),
                Some(ConnectionFailure::NetworkUnreachable)
            );
        }

        #[test]
        fn cancelling_a_deferred_open_session_before_drain_prevents_delivery() {
            let gateway = FakeDbGateway::new();
            gateway.script_open_session("prod", Ok(()), Delivery::Deferred);
            let (result, callback) = capture();

            let handle = gateway.open_session(&definition("prod"), None, callback);
            handle.cancel();
            gateway.drain_pending();

            assert!(handle.is_cancelled());
            assert!(
                result.lock().unwrap().is_none(),
                "a cancelled operation must never invoke its callback"
            );
        }

        #[test]
        fn draining_a_deferred_open_session_without_cancelling_delivers_a_session() {
            let gateway = FakeDbGateway::new();
            gateway.script_open_session("prod", Ok(()), Delivery::Deferred);
            let (result, callback) = capture();

            let handle = gateway.open_session(&definition("prod"), None, callback);
            gateway.drain_pending();

            assert!(!handle.is_cancelled());
            let session = result.lock().unwrap().take().unwrap().unwrap();
            gateway.disconnect(session);
        }
    }

    mod scriptable {
        use super::*;

        #[test]
        fn drain_does_not_deadlock_when_a_callback_reenters_dispatch_and_drain() {
            let scriptable = Arc::new(Scriptable::<i32>::default());
            scriptable.script("first", 1, Delivery::Deferred);
            scriptable.script("second", 2, Delivery::Deferred);

            let reentrant = Arc::clone(&scriptable);
            let (second_result, second_callback) = capture::<i32>();
            let first_callback: Box<dyn FnOnce(i32) + Send> = Box::new(move |_first_value| {
                // Re-enters `dispatch` (locks `pending` to queue "second")
                // and then `drain` (locks `pending` again to collect it),
                // both from inside this callback — itself invoked by the
                // still-running outer `drain()` call below. Before the F5
                // fix, that outer `drain()` held the `pending` guard for
                // its entire loop body, so both calls here would hang
                // forever on the non-reentrant `std::sync::Mutex`; the fix
                // releases the lock before invoking any callback, so both
                // succeed immediately.
                let _second_handle = reentrant.dispatch("second", second_callback);
                reentrant.drain();
            });
            scriptable.dispatch("first", first_callback);

            scriptable.drain();

            assert_eq!(
                *second_result.lock().unwrap(),
                Some(2),
                "a callback must be able to re-enter dispatch/drain on the \
                 same Scriptable without deadlocking"
            );
        }
    }
}
