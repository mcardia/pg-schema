//! The `DbGateway` port: test a connection, open a live session, and
//! disconnect — with cancellation of an in-flight attempt (plan.md:
//! "DbGateway (test-connection, open-session, cancel; results as domain
//! types including the categorized failure enum...)"; ADR-006).
//!
//! ## Why operations return a handle instead of blocking
//!
//! ADR-006 keeps the domain core "sync and pure" while the real adapter
//! (tasks 13-16) drives `tokio-postgres` on a background runtime; the two
//! event loops (Qt's and tokio's) must never entangle, and a connection
//! attempt must be cancellable so "the UI returns to idle without
//! blocking" (spec acceptance criterion). A plain blocking
//! `fn(...) -> Result<...>` trait method cannot satisfy both at once: once
//! called, nothing else can reach in to cancel it before it returns.
//!
//! So every operation here is fire-and-forget: it returns immediately with
//! a [`CancellationHandle`] (plan.md: "every operation returns a
//! cancellation handle"), and the eventual outcome — one of the domain
//! result types task 5 already fixed — is delivered later through the
//! caller-supplied `on_complete` callback. This keeps the trait itself
//! free of `Future`/`async fn`/any runtime type, so nothing here requires
//! tokio even in a crate that implements it (the pure-core guard holds);
//! the real adapter satisfies the contract by spawning the work on its own
//! background runtime and invoking the callback from there, while a fake
//! may invoke it inline. A cancelled operation is not modelled as a fifth
//! `ConnectionFailure` variant either (task 5 fixed that enum to exactly
//! the four spec-mandated categories) — see "The cancellation contract,
//! precisely" below for exactly what cancelling does and does not
//! guarantee.
//!
//! The exact delivery mechanism (a boxed callback, here) is this task's one
//! genuinely unpinned architectural call: plan.md and ADR-006 fix that
//! operations return a handle and that results are the task-5 domain
//! types, but neither text specifies callback vs. channel. A callback
//! needs no extra dependency and is trivially inlinable by a fake, so it
//! was chosen over a channel-based contract; nothing here forecloses an
//! adapter internally bridging it to a channel of its own.
//!
//! ## The cancellation contract, precisely
//!
//! Cancelling is a **best-effort request against the callback, not a hard
//! guarantee either way**: once a genuinely concurrent adapter (task 16)
//! is in the picture, an unavoidable race exists between `cancel()` being
//! called and the underlying operation finishing on its own background
//! thread. This port therefore guarantees only what every implementation
//! can actually be held to:
//!
//! - The callback **may still fire** after `cancel()` returns, if the
//!   operation had already reached its outcome before the adapter noticed
//!   the cancellation flag — the caller must be prepared to ignore a late
//!   callback rather than rely on cancellation suppressing it.
//! - The callback **may never fire** at all — a well-behaved adapter that
//!   notices cancellation in time is not obliged to invoke it.
//! - What every implementation **must** guarantee, with no race excusing
//!   it: if `open_session` was cancelled but the underlying connection
//!   completes successfully anyway, the implementation closes that
//!   connection itself before discarding the outcome. No caller will ever
//!   receive that session to close it directly — the callback that would
//!   have delivered it is exactly the one cancellation may suppress — so
//!   the adapter is the only party in a position to prevent a leak.
//!   Cancelling must never leak a live PostgreSQL connection, even though
//!   it may or may not still invoke the callback. Task 16 tests this
//!   against a real adapter (mid-attempt cancel).
//!
//! `test_connection` never keeps a connection open on success in the first
//! place (see its own doc below), so it has no equivalent session to leak;
//! the adapter still closes whatever transient connection it used to run
//! `SELECT version()`, regardless of cancellation, the same as any other
//! attempt.
//!
//! ## Credential channel
//!
//! `test_connection` and `open_session` both take `credential:
//! Option<Secret>` — `None` covers passwordless authentication (`trust`/
//! `peer`) and the not-yet-prompted case (spec: connecting without a
//! stored password prompts for it). The parameter is **owned**
//! (`Option<Secret>`, not `Option<&Secret>`): both operations are
//! fire-and-forget (see above), so the credential must still be usable
//! once the synchronous call has already returned and the work continues
//! on the adapter's own background thread — a borrow cannot outlive that
//! call, any more than the `'static` `on_complete` callback could borrow
//! anything short-lived either. `Secret` is cheaply `Clone`, so an owned
//! parameter costs a caller nothing it could not already afford.
//!
//! This port **orchestrates, it does not resolve**: a `DbGateway`
//! implementation must never call into `SecretStore` itself to fetch a
//! credential — that would be an adapter-to-adapter dependency the
//! hexagonal shape (ADR-003) does not sanction. The caller (task 7's
//! credential lifecycle rules, or task 17's UI bridge acting on a
//! just-typed password) resolves the secret — from a freshly typed value
//! or via `SecretStore::retrieve` — and passes it in explicitly.
//!
//! ## Unsolicited disconnects (task 8)
//!
//! The spec's connect/disconnect exception: "A connection dropped
//! mid-session changes state to disconnected with a notice." A session,
//! once open, may live indefinitely, and this notice is unrelated to any
//! one `open_session` call's own outcome (already fully delivered by the
//! time such a drop could happen) — so it needs its own, separately-timed,
//! one-shot channel, attached to the thing whose lifetime spans exactly the
//! period during which such a drop is meaningful: the [`DbSession`] itself.
//! `DbSession::on_unsolicited_disconnect` is that channel — an additive
//! extension of the trait (it previously declared no methods at all, so
//! this widens the contract without breaking any already-committed
//! signature) registered by task 8's session registry
//! (`crate::session::SessionRegistry`) right after a session is handed to
//! it, and invoked by whichever adapter thread first notices the drop.
//!
//! ## Recovering a concrete session (reverse-engineering task 10)
//!
//! `crate::reverse_engineering::Introspector`'s operations take the exact
//! same opaque `&dyn DbSession` this port's own callers already hold
//! (`reverse_engineering`'s own module doc: "the same session type the
//! caller ... already holds via this port, so no second
//! session-establishment step exists"), and that same doc names the open
//! question this section settles: "How a concrete `Introspector`
//! implementation recovers a queryable connection from that opaque
//! reference ... is left to whichever adapter-pg task first implements
//! this port."
//!
//! [`DbSession`]'s supertrait bound is `Send + std::any::Any` rather than
//! plain `Send` for exactly this: Rust's stable trait-upcasting coercion
//! (stabilized 1.86, well below this workspace's pinned toolchain) lets
//! any caller holding a `&dyn DbSession` coerce it straight to `&dyn
//! std::any::Any` (`session as &dyn std::any::Any`) and then
//! `downcast_ref::<ConcreteSession>()` it — with **zero code required at
//! any `impl DbSession` site**, existing or future: the standard
//! library's blanket `impl<T: 'static> Any for T` already covers every
//! implementor, since every one of them is already `'static` (`Box<dyn
//! DbSession>`'s elided lifetime already defaults to `'static`
//! everywhere this port is used). This was chosen deliberately over the
//! more familiar `fn as_any(&self) -> &dyn Any` accessor method: that
//! shape would force every current and future `impl DbSession` (five
//! across three crates as of this task, `crate::ports::fakes`,
//! `crate::reverse_engineering::{orchestrator,fakes}`'s test fakes,
//! `crates/adapter-pg`'s real `PgSession`, `crates/ui`'s test fake) to
//! carry an identical one-line `{ self }` body, which the supertrait
//! makes structurally unnecessary — DRY, and a strictly smaller diff for
//! this additive trait extension (same "additive, non-breaking" shape as
//! `on_unsolicited_disconnect` above).
//!
//! This keeps `core` exactly as pure as before: `std::any::Any` is a
//! standard-library trait, not an adapter or `tokio` type, so the ADR-003
//! pure-core guard (docs/standards/TESTING.md) still holds — `core` gains
//! a downcast *mechanism*, never a dependency on any adapter's concrete
//! session type. The adapter that actually performs the downcast
//! (`crates/adapter-pg`'s own `gateway::recover_client`, recovering its
//! own concrete `PgSession`) lives entirely on the adapter side of this
//! boundary, as the pure-core guard requires.
//!
//! `Introspector::extract` (a later task) needs the exact same recovery,
//! reusing this same mechanism — nothing about it is specific to
//! `discover_schemas`.

use super::secret::Secret;
use crate::connection::{ConnectionDefinition, ConnectionFailure, TestOutcome};
use std::any::Any;

/// The completion callback `test_connection` invokes with its outcome,
/// unless cancellation suppressed it (see the module's cancellation
/// contract).
pub type TestOutcomeCallback = Box<dyn FnOnce(Result<TestOutcome, ConnectionFailure>) + Send>;

/// The completion callback `open_session` invokes with its outcome, unless
/// cancellation suppressed it (see the module's cancellation contract).
pub type SessionOutcomeCallback =
    Box<dyn FnOnce(Result<Box<dyn DbSession>, ConnectionFailure>) + Send>;

/// The one-shot notice a [`DbSession`] invokes, at most once, if its
/// underlying connection drops unexpectedly — see the module's "Unsolicited
/// disconnects" section.
pub type DisconnectNotice = Box<dyn FnOnce() + Send>;

/// A handle to one in-flight, cancellable `DbGateway` operation. See the
/// module's "cancellation contract" section for exactly what `cancel`
/// does and does not guarantee.
pub trait CancellationHandle: Send {
    /// Requests cancellation. Idempotent: cancelling an operation that has
    /// already completed or already been cancelled is a no-op.
    ///
    /// This is a best-effort request against the completion callback, not
    /// a guarantee either way: the callback may still fire (the operation
    /// may have already reached its outcome before this call), or it may
    /// never fire. The one thing every implementation must still
    /// guarantee regardless of that race: an `open_session` whose
    /// underlying connection completes after this call must be closed by
    /// the implementation itself — never left open with no caller left to
    /// close it.
    fn cancel(&self);

    /// Whether `cancel` has been called on this handle. Reports only that
    /// cancellation was requested — it says nothing about whether the
    /// underlying operation actually stopped, or whether its completion
    /// callback will still fire (see the module's cancellation contract).
    fn is_cancelled(&self) -> bool;
}

/// An opaque handle to one live session opened via
/// [`DbGateway::open_session`]. Beyond the one method below, it carries no
/// behavior at this feature's scope: it is otherwise a marker only
/// `disconnect` needs back, to close the specific underlying connection.
/// Later features that actually run queries over a live session
/// (reverse-engineering, data-browsing) extend this port with the
/// operations they need; this connection-management feature only owns
/// opening, holding, and closing it — plus surfacing an unsolicited drop.
///
/// `Send + Any`, not just `Send`: the module's "Recovering a concrete
/// session" section above is the full rationale for the `Any` supertrait
/// — it lets a same-crate adapter recover its own concrete session type
/// from a `&dyn DbSession` via stable trait-upcasting, with no accessor
/// method required on this trait.
pub trait DbSession: Send + Any {
    /// Registers `listener` to be invoked at most once if this session's
    /// underlying connection drops unexpectedly, without an explicit
    /// `DbGateway::disconnect` call closing it first (spec: "A connection
    /// dropped mid-session changes state to disconnected with a notice";
    /// see the module's "Unsolicited disconnects" section).
    ///
    /// Implementations must treat this purely as storage: registering a
    /// listener must never block, never perform I/O, and never invoke it
    /// synchronously from within this call — only later, from wherever the
    /// implementation detects a genuine unsolicited disconnect, on whatever
    /// thread that happens to be. Calling this again on the same session
    /// replaces whatever listener was previously registered; at most one
    /// caller (task 8's session registry) ever owns a given session, so at
    /// most one listener is ever meaningfully in play.
    ///
    /// An implementation must never invoke this listener when the session
    /// is closed via an explicit `DbGateway::disconnect` call — it exists
    /// solely to surface *unsolicited* drops, i.e. the server or network
    /// closing the connection out from under an otherwise-idle session.
    ///
    /// Firing this listener is the implementation's guarantee that it has
    /// already fully released this session's own resources — symmetric with
    /// the cancellation contract's post-cancel self-close rule above, except
    /// the cleanup happens *before* the notice here rather than racing after
    /// it. The caller (the session registry) will never call
    /// `DbGateway::disconnect` on this session afterward: there is nothing
    /// left for a second close to do, and none is coming.
    fn on_unsolicited_disconnect(&self, listener: DisconnectNotice);
}

/// Tests, opens, and closes PostgreSQL connections (ADR-006:
/// `tokio-postgres` + rustls on a background runtime, behind this port).
pub trait DbGateway: Send + Sync {
    /// Attempts a real connection plus `SELECT version()`, without keeping
    /// the connection open. `credential` is the password to authenticate
    /// with, or `None` for passwordless auth / not yet supplied (see the
    /// module's "Credential channel" section — this port never fetches a
    /// credential itself). Returns immediately with a handle to cancel the
    /// in-flight attempt; the outcome is delivered to `on_complete` per
    /// the module's cancellation contract.
    fn test_connection(
        &self,
        definition: &ConnectionDefinition,
        credential: Option<Secret>,
        on_complete: TestOutcomeCallback,
    ) -> Box<dyn CancellationHandle>;

    /// Opens a live session from `definition`, keeping the connection open
    /// on success. `credential` is the password to authenticate with, or
    /// `None` for passwordless auth / not yet supplied (see the module's
    /// "Credential channel" section). Returns immediately with a handle to
    /// cancel the in-flight attempt; the outcome is delivered to
    /// `on_complete` per the module's cancellation contract — and if the
    /// underlying connection completes after cancellation was requested,
    /// the implementation must close it before discarding the outcome (no
    /// caller will ever receive it to close directly; see "The
    /// cancellation contract, precisely" above).
    fn open_session(
        &self,
        definition: &ConnectionDefinition,
        credential: Option<Secret>,
        on_complete: SessionOutcomeCallback,
    ) -> Box<dyn CancellationHandle>;

    /// Closes a previously opened session. Non-blocking, same as
    /// `test_connection`/`open_session` (ADR-006): the implementation
    /// hands the close off to its background runtime rather than blocking
    /// the calling (Qt) thread; unlike those two operations this needs
    /// neither a handle nor a callback, since the domain has nothing
    /// further to wait for once the session has been handed back here.
    fn disconnect(&self, session: Box<dyn DbSession>);
}
