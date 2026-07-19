//! `Oo7SecretStore`: the `SecretStore` port implementation backed by `oo7`
//! (Freedesktop Secret Service / Flatpak Secret portal, ADR-004). `oo7`
//! selects between the two transparently inside [`oo7::Keyring::new`]: the
//! Secret Service D-Bus path when unsandboxed, the Flatpak Secret portal
//! when running inside a Flatpak sandbox — this adapter never branches on
//! that itself.
//!
//! ## Sync-over-async
//!
//! The `SecretStore` port (`pg_schema_core::ports::secret_store`) is
//! deliberately sync — a design already fixed at task 6, not revisited
//! here. `oo7` is async throughout, built (default features) on `tokio`
//! rather than `async-std`, which keeps this adapter on the same async
//! runtime family ADR-006 already sanctions for the workspace rather than
//! introducing a second one.
//!
//! Bridging the two is *not* a bare `pollster`-style poll loop: `oo7`'s
//! `tokio` backend drives `zbus`'s D-Bus socket I/O through a real Tokio
//! reactor (timers, the async `UnixStream`), which only exists while a
//! `tokio::runtime::Runtime` is actually driving it — a hand-rolled waker
//! that just re-polls in a spin/park loop, with no reactor underneath,
//! would never see the socket become ready. So [`Oo7SecretStore`] owns a
//! dedicated, single-threaded `tokio::runtime::Runtime` (`new_current_thread`
//! — one call in flight at a time per port method, so the extra worker
//! threads a multi-thread runtime provides buy nothing here) and drives
//! every operation to completion with `Runtime::block_on`. This runtime is
//! never shared with, or left running detached from, any other adapter's
//! own runtime (a future `adapter-pg`, task 13+, owns its own per ADR-006's
//! "two event loops must never entangle" rule generalized to a third,
//! independent one here) — it lives and dies with this
//! `Oo7SecretStore` value.
//!
//! Blocking the calling thread for the duration of a keyring operation is
//! exactly what the port's sync signature already commits callers to; it is
//! not a compromise introduced here. Every operation this module performs is
//! either a fast local D-Bus round trip or a user-interactive unlock prompt
//! that blocks on human input regardless of how the call reaching it was
//! made — unlike `DbGateway`'s network-facing, potentially long-running
//! operations (task 6), which is why that port carries an explicit
//! cancellation handle and this one does not.
//!
//! **Precondition — never call from inside a tokio runtime.**
//! `Runtime::block_on` panics ("Cannot start a runtime from within a
//! runtime") whenever the *calling thread* is already executing inside any
//! tokio runtime's context, regardless of which `Runtime` instance is
//! targeted — so "this runtime is never shared" (above) does not, by
//! itself, rule this out. No guard (e.g. `tokio::runtime::Handle::
//! try_current()`) is added here: tokio's own panic already names the
//! problem, nothing in the workspace can trigger it yet, and adding a check
//! to every call for a precondition nothing can currently violate is
//! premature (YAGNI). The rule that keeps it that way lives one layer up,
//! at `crates/core/src/ports/db_gateway.rs`'s "Credential channel" section:
//! "This port orchestrates, it does not resolve: a `DbGateway`
//! implementation must never call into `SecretStore` itself to fetch a
//! credential... The caller... resolves the secret... and passes it in
//! explicitly." As long as that rule holds, no `SecretStore` call
//! originates from inside `adapter-pg`'s own background runtime (task
//! 13+). The one caller that could get this wrong is task 17's UI bridge
//! (`crates/ui`), which settled its own `&dyn` vs `Arc` port-ownership
//! question in favor of `Arc` (`pg_schema_core::credentials`'s and
//! `pg_schema_core::session`'s own module docs) and actively honors this
//! precondition by construction: every `SecretStore` call the bridge makes
//! (via `CredentialLifecycle`) happens synchronously, directly inside a
//! `#[qinvokable]`'s call stack on the Qt thread — never spawned onto, or
//! called out from inside, any tokio runtime (`crates/ui`'s own crate-root
//! doc has the full rationale, including why this holds even though
//! `DbGateway` results *do* need marshaling back onto that same thread).
//!
//! ## Reconnecting per call
//!
//! Each `SecretStore` method independently calls [`Oo7SecretStore::connect`]
//! rather than
//! caching one `oo7::Keyring` for the adapter's lifetime. `Keyring::new()`
//! only resolves a local D-Bus session-bus connection and the default
//! collection — cheap relative to a save/edit/delete happening on explicit
//! user action, never a hot loop — and reconnecting avoids having to detect
//! and recover from a stale handle (the daemon restarting, the session bus
//! dropping) with no invalidate-and-retry state machine to get wrong. A
//! future profiling result showing this matters is the trigger to revisit
//! it, not a guess made now (YAGNI).
//!
//! ## Locked collection
//!
//! A reachable, running Secret Service whose default collection is
//! *locked* (GNOME Keyring's "Lock" action; KWallet's own auto-lock; a
//! login keyring whose password differs from the login password) is a
//! real, common desktop state distinct from "no store at all" — and `oo7`
//! reports it inconsistently across its own operations for the D-Bus
//! backend: `Collection::search_items`/`Collection::items` silently return
//! an *empty* result on a locked collection, never an `Err`
//! (`oo7-0.6.0/src/dbus/collection.rs:16-19`: "Using `Collection::
//! search_items` or `Collection::items` will return no items if the
//! collection is locked"), which `Keyring::search_items` and (since it is
//! built on `search_items`) `Keyring::delete` inherit unchanged — while
//! `Keyring::create_item` on the same locked collection instead triggers an
//! interactive unlock prompt. Left unhandled, that is three different
//! behaviors for one state: `retrieve`/`delete` would silently report "no
//! password was ever stored" (indistinguishable from a genuinely empty
//! entry — violating the port's own "distinct from an operation failure"
//! contract, `pg_schema_core::ports::secret_store`), `is_available` would
//! report `true` (hiding the ADR-004 degradation notice), and `store` would
//! block on an unlock prompt none of the other three operations show any
//! sign of.
//!
//! [`Oo7SecretStore::connect`] closes all three at once: after resolving
//! the keyring, it calls [`oo7::Keyring::is_locked`] (implemented for both
//! backends, never itself prompting) and maps `true` to
//! `SecretStoreError::Unavailable` before any caller-specific operation
//! runs — so `is_available`, `store`, `retrieve`, and `delete` all observe
//! the same, honest "session-only" outcome for a locked collection. This
//! maps to `Unavailable`, not `AccessDenied`: the user has not declined
//! anything (no prompt has even been shown), so `AccessDenied` — the
//! spec's "the user declined the access prompt" exception — does not apply;
//! *prompting* the user to unlock is a later UI concern this adapter
//! deliberately does not take on itself (parallel to why it carries no
//! cancellation handle, above).
//!
//! No integration test here exercises a live locked collection: `oo7::
//! Keyring::new` only ever resolves the *default* collection (there is no
//! API to target a disposable, non-default one), so a live lock/unlock
//! cycle would lock the developer's own real login keyring for the
//! duration of the test — out of proportion for what this task needs, and
//! exactly the kind of live-session disruption the round-trip test's own
//! `Cleanup` guard exists to avoid for stored items. Coverage rests on
//! `oo7`'s own documented contract (cited above) plus this adapter's
//! uniform `is_locked` gate; a future task with access to a disposable
//! Secret Service (e.g. a container image, should one become available)
//! could add a live assertion.
//!
//! ## Absence detection and the connect timeout
//!
//! `oo7`'s own D-Bus module documents that a method call already fails
//! after 30 seconds if the daemon never responds (e.g. a dismissed prompt
//! left hanging) — no call here can hang forever even without any timeout
//! of this module's own. [`Oo7SecretStore::connect`] still wraps
//! [`oo7::Keyring::new`] in a tighter, explicit `tokio::time::timeout`
//! ([`CONNECT_TIMEOUT`]): that call resolves the session bus and the
//! default collection, a phase that never itself prompts the user, so
//! there is no reason to let a wedged daemon hold the ADR-004 degradation
//! decision open for 30 seconds when a few are ample. A timeout here, like
//! any other connection failure, maps to `SecretStoreError::Unavailable` —
//! never a panic, never surfaced as a distinct error kind the port doesn't
//! have.
//!
//! Every path that reaches `SecretStoreError::Unavailable` — a timeout, a
//! mapped connection error, or a locked collection — emits the ADR-004
//! degradation `WARN` through a shared, latched helper
//! ([`Oo7SecretStore::warn_unavailable_once`]) rather than logging
//! unconditionally: this adapter's own "reconnect per call" design means
//! every single `SecretStore` call would otherwise re-log the identical,
//! standing condition for an entire session on a system with no keyring at
//! all (ADR-004's own accepted case: "minimal WMs, headless"). The latch
//! resets the moment a call actually succeeds, so a later, genuinely new
//! degradation still gets its own fresh `WARN`.
//!
//! ## Attribute scheme
//!
//! Every item this adapter creates carries exactly three Secret Service
//! attributes (see [`attributes_for`]):
//! - `xdg:schema` ([`oo7::XDG_SCHEMA_ATTRIBUTE`]) = `"org.pg_schema.Connection"`
//!   ([`SCHEMA`]) — the conventional Secret-Service schema attribute,
//!   surfaced by keyring UIs (Seahorse, KWalletManager) that group items by
//!   it.
//! - `application` = `"pg-schema"` ([`APPLICATION`]) — an explicit namespace
//!   so pg-schema's own items are never confused with another application's
//!   items in the same collection, independent of the schema attribute
//!   already providing that in practice. This is *not* the Flatpak/D-Bus
//!   application id (a packaging-spec decision, AGENTS.md documentation
//!   queue) — just this adapter's own lookup namespace, chosen here because
//!   the task calls for one and no packaging id exists yet to reuse.
//! - `definition-id` = the decimal [`pg_schema_core::connection::DefinitionId`]
//!   — the actual per-connection lookup key.
//!
//! The secret payload itself is always stored as an `oo7::Secret::Text`
//! (via `oo7::Secret`'s `From<&str>`), decoded back with a UTF-8-lossy
//! conversion on retrieval — this adapter never writes anything but text
//! through this path, so a lossy fallback only matters defensively, never
//! in practice.
//!
//! Secret material is never logged or `Debug`-printed anywhere in this
//! module (docs/standards/logging-errors.md): [`pg_schema_core::ports::Secret`]
//! already redacts its own `Debug`, and every `#[tracing::instrument]` below
//! explicitly `skip`s the password argument rather than relying on that
//! alone.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pg_schema_core::connection::DefinitionId;
use pg_schema_core::ports::{Secret, SecretStore, SecretStoreError};

/// The `xdg:schema` value this adapter's items declare (see the module doc's
/// "Attribute scheme" section).
const SCHEMA: &str = "org.pg_schema.Connection";

/// The `application` namespace value every item this adapter creates or
/// looks up carries.
const APPLICATION: &str = "pg-schema";

/// How long [`Oo7SecretStore::connect`] waits for [`oo7::Keyring::new`]
/// before giving up and reporting `SecretStoreError::Unavailable` (see the
/// module doc's "Absence detection" section). Generous enough for an
/// ordinary local D-Bus round trip, far short of `oo7`'s own 30-second
/// per-call ceiling. The branch this bounds (a bus that accepts a
/// connection but never completes the handshake, as opposed to one nothing
/// is listening on at all) is exercised by the feature-gated
/// `tests/keyring_connect_timeout.rs`, which asserts the wait is actually
/// this long, not merely bounded.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The message every degradation `WARN` this module emits shares (see the
/// module doc's "Absence detection and the connect timeout" section); the
/// specific trigger (timeout, connection error, locked collection) is
/// carried as a `reason` field rather than varying this text, so a log
/// search for this exact string finds every occurrence regardless of cause.
const DEGRADED_MESSAGE: &str =
    "no persistent secret store is reachable; credentials will be session-only";

/// Builds this item's Secret Service attributes: the schema and application
/// namespace (constant across every item this adapter manages) plus the
/// `definition-id` that actually distinguishes one saved connection from
/// another. See the module doc's "Attribute scheme" section.
fn attributes_for(id: DefinitionId) -> HashMap<String, String> {
    HashMap::from([
        (oo7::XDG_SCHEMA_ATTRIBUTE.to_string(), SCHEMA.to_string()),
        ("application".to_string(), APPLICATION.to_string()),
        ("definition-id".to_string(), id.value().to_string()),
    ])
}

/// The keyring-UI-facing label for `id`'s item. Based on the id alone: the
/// `SecretStore` port carries no connection name (only `DefinitionId` and
/// the password itself, per task 6), so that is all a label can reflect
/// here.
fn label_for(id: DefinitionId) -> String {
    format!("pg-schema connection #{}", id.value())
}

/// Maps an `oo7::Error` to the two failure modes the `SecretStore` port
/// knows: `AccessDenied` for the two prompt-declined shapes `oo7` lets this
/// adapter distinguish (a dismissed Secret Service prompt; a cancelled
/// Flatpak Secret portal request), `Unavailable` for everything else — a
/// deliberately conservative default (docs/adr/adr-004: any store trouble
/// this adapter cannot specifically attribute to the user declining access
/// degrades to session-only credentials rather than surfacing a novel
/// error kind the port has no variant for).
fn map_error(error: oo7::Error) -> SecretStoreError {
    match error {
        oo7::Error::DBus(oo7::dbus::Error::Dismissed) => SecretStoreError::AccessDenied,
        oo7::Error::File(oo7::file::Error::Portal(oo7::ashpd::Error::Response(
            oo7::ashpd::desktop::ResponseError::Cancelled,
        ))) => SecretStoreError::AccessDenied,
        _ => SecretStoreError::Unavailable,
    }
}

/// The `SecretStore` port implementation backed by `oo7`. See the module
/// doc for the sync-over-async bridge, the reconnect-per-call design, the
/// locked-collection gate, and the attribute scheme every managed item
/// carries.
pub struct Oo7SecretStore {
    runtime: tokio::runtime::Runtime,
    /// Latches to `true` the first time [`Oo7SecretStore::connect`] reports
    /// `SecretStoreError::Unavailable` since the last successful connect;
    /// [`Oo7SecretStore::warn_unavailable_once`] reads and sets it,
    /// `connect` clears it on success. See the module doc's "Absence
    /// detection and the connect timeout" section.
    warned_unavailable: AtomicBool,
}

impl Oo7SecretStore {
    /// Builds the adapter: only spins up the owned background runtime (the
    /// module doc's "Sync-over-async" section) — no D-Bus connection is
    /// attempted yet, so this succeeds even with no session bus at all.
    /// Fails only if the runtime itself cannot be built (OS resource
    /// exhaustion or similar); mapped to `Unavailable` rather than
    /// introducing a distinct construction-error type, since "the local
    /// machinery to even attempt reaching the store is broken" is, from
    /// every caller's perspective, indistinguishable from the store itself
    /// being unreachable.
    pub fn new() -> Result<Self, SecretStoreError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| {
                tracing::warn!(
                    %error,
                    "failed to build the secret store adapter's background runtime"
                );
                SecretStoreError::Unavailable
            })?;
        Ok(Self {
            runtime,
            warned_unavailable: AtomicBool::new(false),
        })
    }

    /// Resolves the reachable, unlocked keyring for this call (module doc:
    /// "Reconnecting per call", "Locked collection", "Absence detection and
    /// the connect timeout"), or the `SecretStoreError` an unreachable,
    /// locked, or refused store maps to. Every method on this type routes
    /// through here first, so all four observe the same locked/unavailable
    /// state identically.
    async fn connect(&self) -> Result<oo7::Keyring, SecretStoreError> {
        let keyring = match tokio::time::timeout(CONNECT_TIMEOUT, oo7::Keyring::new()).await {
            Ok(Ok(keyring)) => keyring,
            Ok(Err(error)) => {
                let mapped = map_error(error);
                if mapped == SecretStoreError::Unavailable {
                    self.warn_unavailable_once("the connection attempt failed");
                }
                return Err(mapped);
            }
            Err(_elapsed) => {
                self.warn_unavailable_once("the connection attempt timed out");
                return Err(SecretStoreError::Unavailable);
            }
        };

        match keyring.is_locked().await {
            Ok(false) => {
                // A successful, unlocked connect ends any standing
                // degradation: the next failure (if any) is a fresh one and
                // deserves its own WARN.
                self.warned_unavailable.store(false, Ordering::SeqCst);
                Ok(keyring)
            }
            Ok(true) => {
                self.warn_unavailable_once("the default collection is locked");
                Err(SecretStoreError::Unavailable)
            }
            Err(error) => {
                let mapped = map_error(error);
                if mapped == SecretStoreError::Unavailable {
                    self.warn_unavailable_once("checking the collection's lock state failed");
                }
                Err(mapped)
            }
        }
    }

    /// Emits [`DEGRADED_MESSAGE`] at `WARN`, carrying `reason`, at most once
    /// since the last successful [`Oo7SecretStore::connect`] — see the
    /// module doc's "Absence detection and the connect timeout" section for
    /// why this is latched rather than unconditional.
    fn warn_unavailable_once(&self, reason: &'static str) {
        if !self.warned_unavailable.swap(true, Ordering::SeqCst) {
            tracing::warn!(reason, "{}", DEGRADED_MESSAGE);
        }
    }
}

impl SecretStore for Oo7SecretStore {
    #[tracing::instrument(name = "secrets.is_available", skip(self))]
    fn is_available(&self) -> bool {
        self.runtime
            .block_on(async { self.connect().await.is_ok() })
    }

    #[tracing::instrument(name = "secrets.store", skip(self, id, password), fields(definition_id = id.value()))]
    fn store(&self, id: DefinitionId, password: Secret) -> Result<(), SecretStoreError> {
        self.runtime.block_on(async {
            let keyring = self.connect().await?;
            keyring
                .create_item(
                    &label_for(id),
                    &attributes_for(id),
                    password.expose_secret(),
                    true,
                )
                .await
                .map_err(map_error)
        })
    }

    #[tracing::instrument(name = "secrets.retrieve", skip(self, id), fields(definition_id = id.value()))]
    fn retrieve(&self, id: DefinitionId) -> Result<Option<Secret>, SecretStoreError> {
        self.runtime.block_on(async {
            let keyring = self.connect().await?;
            let items = keyring
                .search_items(&attributes_for(id))
                .await
                .map_err(map_error)?;
            let Some(item) = items.into_iter().next() else {
                return Ok(None);
            };
            let secret = item.secret().await.map_err(map_error)?;
            Ok(Some(Secret::new(
                String::from_utf8_lossy(secret.as_bytes()).into_owned(),
            )))
        })
    }

    #[tracing::instrument(name = "secrets.delete", skip(self, id), fields(definition_id = id.value()))]
    fn delete(&self, id: DefinitionId) -> Result<(), SecretStoreError> {
        self.runtime.block_on(async {
            let keyring = self.connect().await?;
            keyring.delete(&attributes_for(id)).await.map_err(map_error)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::connection::DefinitionId;
    use pg_schema_core::ports::SecretStoreError;

    mod attributes {
        use super::*;

        #[test]
        fn include_the_schema_application_and_definition_id() {
            let attrs = attributes_for(DefinitionId::new(42));

            assert_eq!(
                attrs.get(oo7::XDG_SCHEMA_ATTRIBUTE),
                Some(&SCHEMA.to_string())
            );
            assert_eq!(attrs.get("application"), Some(&"pg-schema".to_string()));
            assert_eq!(attrs.get("definition-id"), Some(&"42".to_string()));
            assert_eq!(attrs.len(), 3, "no attribute beyond these three");
        }

        #[test]
        fn differ_only_in_definition_id_across_ids() {
            let a = attributes_for(DefinitionId::new(1));
            let b = attributes_for(DefinitionId::new(2));

            assert_ne!(a, b);
            assert_eq!(
                a.get(oo7::XDG_SCHEMA_ATTRIBUTE),
                b.get(oo7::XDG_SCHEMA_ATTRIBUTE),
                "schema stays constant across ids"
            );
            assert_eq!(
                a.get("application"),
                b.get("application"),
                "application namespace stays constant across ids"
            );
        }
    }

    mod error_mapping {
        use super::*;

        #[test]
        fn a_dismissed_dbus_prompt_is_access_denied() {
            let error = oo7::Error::DBus(oo7::dbus::Error::Dismissed);

            assert_eq!(map_error(error), SecretStoreError::AccessDenied);
        }

        #[test]
        fn a_cancelled_portal_response_is_access_denied() {
            let error = oo7::Error::File(oo7::file::Error::Portal(oo7::ashpd::Error::Response(
                oo7::ashpd::desktop::ResponseError::Cancelled,
            )));

            assert_eq!(map_error(error), SecretStoreError::AccessDenied);
        }

        #[test]
        fn a_missing_collection_is_unavailable() {
            let error = oo7::Error::DBus(oo7::dbus::Error::NotFound("default".to_string()));

            assert_eq!(map_error(error), SecretStoreError::Unavailable);
        }

        #[test]
        fn a_locked_file_backend_is_unavailable() {
            let error = oo7::Error::File(oo7::file::Error::Locked);

            assert_eq!(map_error(error), SecretStoreError::Unavailable);
        }

        #[test]
        fn an_io_failure_is_unavailable() {
            let error = oo7::Error::DBus(oo7::dbus::Error::IO(std::io::Error::from(
                std::io::ErrorKind::NotConnected,
            )));

            assert_eq!(map_error(error), SecretStoreError::Unavailable);
        }

        #[test]
        fn a_generic_portal_failure_is_unavailable() {
            let error = oo7::Error::File(oo7::file::Error::Portal(oo7::ashpd::Error::NoResponse));

            assert_eq!(map_error(error), SecretStoreError::Unavailable);
        }
    }

    #[test]
    fn new_builds_the_adapter_without_touching_any_keyring() {
        // Constructing the adapter only spins up the owned background
        // runtime (secret_store's module doc); no D-Bus connection is
        // attempted until a `SecretStore` method is actually called, so this
        // must succeed even with no session bus at all.
        assert!(Oo7SecretStore::new().is_ok());
    }
}
