//! Shared, hermetic (no Docker, no other process) test fixtures for the
//! `gateway` module's own unit tests: a handful of minimal, real loopback
//! TCP listeners standing in for the specific PostgreSQL server behaviors
//! this task needs to reproduce deterministically -- a refused port, a
//! server that declines TLS, a server that accepts but never responds, and
//! a server that demands a password. `#[cfg(test)]`-only; never compiled
//! into the adapter itself.

#![cfg(test)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Binds an ephemeral loopback port and immediately drops the listener, so
/// nothing is listening there afterward -- a subsequent connection attempt
/// fails with a real, OS-reported connection refusal, no Docker or other
/// process required.
pub(crate) fn refused_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    listener
        .local_addr()
        .expect("a bound socket has a local address")
        .port()
}

/// Spawns a background thread that accepts exactly one connection, reads
/// the fixed 8-byte `SSLRequest` packet `tokio_postgres` sends under
/// `SslMode::Require`, then replies with the single `b'N'` byte a real
/// PostgreSQL server that was never built with, or configured for, TLS
/// sends back (`tokio_postgres::connect_tls`'s own "server does not
/// support TLS" path). Reproduces that real code path without a container.
pub(crate) fn spawn_tls_declining_server() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");
        let mut request = [0u8; 8];
        stream
            .read_exact(&mut request)
            .expect("read the fixed-size SSLRequest packet");
        stream
            .write_all(b"N")
            .expect("tell the client TLS is not supported");
    });

    (port, handle)
}

/// Spawns a background thread that accepts exactly one connection, reads
/// the `SSLRequest` packet, signals `reached_hang_point` once it has, then
/// blocks reading further input forever -- simulating a server that has
/// accepted the TCP connection but never answers the TLS negotiation, a
/// stable point at which to exercise cancellation mid-connect.
/// `observed_close` fires once the *server* side sees the socket close --
/// which only happens once the *client* has actually torn its half of the
/// connection down -- the observable proof that cancelling released the
/// half-open socket instead of leaking it.
pub(crate) fn spawn_hanging_server() -> (
    u16,
    mpsc::Receiver<()>,
    mpsc::Receiver<()>,
    thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();
    let (ready_tx, ready_rx) = mpsc::channel();
    let (closed_tx, closed_rx) = mpsc::channel();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");
        let mut request = [0u8; 8];
        stream
            .read_exact(&mut request)
            .expect("read the fixed-size SSLRequest packet");
        let _ = ready_tx.send(());

        let mut probe = [0u8; 1];
        // Blocks until the client closes its side (cancellation tearing
        // down the half-open connect -- what this helper exists to
        // observe) or genuinely sends a byte (it never does in these
        // tests); either way this unblocks.
        let _ = stream.read(&mut probe);
        let _ = closed_tx.send(());
    });

    (port, ready_rx, closed_rx, handle)
}

/// Spawns a background thread that accepts exactly one connection, reads
/// and discards the client's `StartupMessage` (a 4-byte big-endian total
/// length, itself included, followed by that many more bytes -- read
/// generically by length, never parsed field-by-field, since this fixture
/// only needs to consume it, not inspect it), then replies with a real
/// PostgreSQL `AuthenticationCleartextPassword` message (tag `b'R'`,
/// length 8, auth-type code 3 -- `postgres_protocol::message::backend`'s
/// own wire format). Reproduces, without a container, the exact server
/// behavior that makes `tokio_postgres::connect_raw`'s `authenticate`
/// return `Error::config("password missing")` when no credential was
/// configured (`connect_raw.rs:173-181`): the server demanding a
/// credential the client was never given, entirely a client-side decision
/// made before anything is sent back, so this fixture never needs to
/// react to anything past its own one reply.
pub(crate) fn spawn_password_required_server() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");

        let mut length_bytes = [0u8; 4];
        stream
            .read_exact(&mut length_bytes)
            .expect("read the StartupMessage's 4-byte length prefix");
        let total_length = u32::from_be_bytes(length_bytes) as usize;
        let mut rest = vec![0u8; total_length - length_bytes.len()];
        stream
            .read_exact(&mut rest)
            .expect("read (and discard) the remainder of the StartupMessage");

        let mut response = Vec::with_capacity(9);
        response.push(b'R');
        response.extend_from_slice(&8i32.to_be_bytes());
        response.extend_from_slice(&3i32.to_be_bytes());
        stream
            .write_all(&response)
            .expect("send AuthenticationCleartextPassword");
    });

    (port, handle)
}

/// Reads and discards a client's `StartupMessage`, then writes a full,
/// successful, passwordless (`trust`-equivalent) startup handshake reply
/// -- `AuthenticationOk` (tag `b'R'`, length 8, code 0), a `ParameterStatus`
/// (tag `b'S'`) reporting `server_version` as `reported_version`, then
/// `ReadyForQuery` (tag `b'Z'`, status `b'I'` -- idle). This is the point
/// at which a real client's own `connect()` future resolves successfully.
/// Shared by every fixture below that needs a connect attempt to actually
/// succeed before diverging on what happens next (task 16: `open_session`
/// needs a completed handshake to test post-connect behavior, unlike
/// [`spawn_hanging_server`], which never lets `connect()` resolve at all).
fn complete_passwordless_handshake(stream: &mut (impl Read + Write), reported_version: &str) {
    let mut length_bytes = [0u8; 4];
    stream
        .read_exact(&mut length_bytes)
        .expect("read the StartupMessage's 4-byte length prefix");
    let total_length = u32::from_be_bytes(length_bytes) as usize;
    let mut rest = vec![0u8; total_length - length_bytes.len()];
    stream
        .read_exact(&mut rest)
        .expect("read (and discard) the remainder of the StartupMessage");

    let mut auth_ok = Vec::with_capacity(9);
    auth_ok.push(b'R');
    auth_ok.extend_from_slice(&8i32.to_be_bytes());
    auth_ok.extend_from_slice(&0i32.to_be_bytes());
    stream.write_all(&auth_ok).expect("send AuthenticationOk");

    let mut parameter_body = Vec::new();
    parameter_body.extend_from_slice(b"server_version");
    parameter_body.push(0);
    parameter_body.extend_from_slice(reported_version.as_bytes());
    parameter_body.push(0);
    let mut parameter_status = Vec::with_capacity(5 + parameter_body.len());
    parameter_status.push(b'S');
    parameter_status.extend_from_slice(&(4 + parameter_body.len() as i32).to_be_bytes());
    parameter_status.extend_from_slice(&parameter_body);
    stream
        .write_all(&parameter_status)
        .expect("send ParameterStatus(server_version)");

    stream
        .write_all(&[b'Z', 0, 0, 0, 5, b'I'])
        .expect("send ReadyForQuery");
}

/// Spawns a background thread that completes
/// [`complete_passwordless_handshake`] reporting `server_version` as
/// `reported_version`, then blocks until the client closes its side.
/// Exists to exercise `gateway::version`'s gate hermetically: a real
/// disposable `postgres:13` container is not part of this project's
/// sanctioned image matrix (`docs/development-environment.md` pre-pulls
/// only 14-17, the PRD-supported range, and does not sanction pulling an
/// unlisted image), so this fixture reproduces, without a container, the
/// one behavior a below-minimum server actually exhibits that this task's
/// gate reads -- reporting its own major version during the startup
/// handshake, before any query is ever sent. Neither `test_connection` nor
/// `open_session` ever reaches a query for a rejected server
/// (`gateway.rs`'s `finish`/`establish_session`), so this fixture never
/// needs to answer one either.
pub(crate) fn spawn_server_reporting_version(
    reported_version: &str,
) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();
    let reported_version = reported_version.to_string();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");
        complete_passwordless_handshake(&mut stream, &reported_version);

        // The real caller (`test_connection`/`open_session`) never sends a
        // query once the version gate rejects the connection -- there is
        // nothing more to read. Block until the client closes its side,
        // the same "observe the close" idiom `spawn_hanging_server` uses,
        // so this thread does not race ahead of the assertion it exists
        // to support.
        let mut probe = [0u8; 1];
        let _ = stream.read(&mut probe);
    });

    (port, handle)
}

/// Spawns a background thread that completes
/// [`complete_passwordless_handshake`] reporting `server_version` as
/// `reported_version` -- a supported version, in every current caller --
/// signals `ready_tx` the instant it has done so (the point at which a
/// real client's own `connect()` future resolves successfully), then
/// blocks on a further read, and reports through `closed_rx` once it
/// observes the client closing its side. Exists to exercise cancelling
/// `open_session` *after* its connect handshake has already completed --
/// connection-management task 16's "post-connect-phase cancel" scenario,
/// proving the detached connection driver still tears down via client
/// drop -- as distinct from [`spawn_hanging_server`]'s mid-connect
/// cancellation, where `connect()` itself never gets the chance to
/// resolve.
pub(crate) fn spawn_server_hanging_after_handshake(
    reported_version: &str,
) -> (
    u16,
    mpsc::Receiver<()>,
    mpsc::Receiver<()>,
    thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();
    let reported_version = reported_version.to_string();
    let (ready_tx, ready_rx) = mpsc::channel();
    let (closed_tx, closed_rx) = mpsc::channel();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");
        complete_passwordless_handshake(&mut stream, &reported_version);
        let _ = ready_tx.send(());

        let mut probe = [0u8; 1];
        let _ = stream.read(&mut probe);
        let _ = closed_tx.send(());
    });

    (port, ready_rx, closed_rx, handle)
}

/// Spawns a background thread that completes
/// [`complete_passwordless_handshake`] reporting `server_version` as
/// `reported_version`, then **holds the connection open** until the caller
/// sends on the returned `mpsc::Sender`, at which point it closes its own
/// side of the connection -- simulating a genuine server-initiated
/// ("unsolicited") disconnect, unlike every other fixture in this module,
/// which instead waits for the *client* to close first. Exists to exercise
/// `gateway::session::PgSession`'s own unsolicited-disconnect detection
/// hermetically, without a real PostgreSQL server (spec: "a connection
/// dropped mid-session changes state to disconnected with a notice").
///
/// The hold-then-signal handshake is deliberate, not incidental, and must
/// not be "simplified" back into an immediate close. `PgSession::establish`
/// spawns its connection-driving task the instant it is called, and that
/// task can observe the connection ending as early as its very first poll
/// -- there is no `await` point forcing it to wait for anything else. If
/// this fixture closed its socket right after the handshake (as an earlier
/// version of it did), the driver task can race the calling test's own
/// very next statement: whichever one reaches `PgSession`'s shared lock
/// first decides the outcome. When the driver task wins, it finds no
/// listener yet registered (`session.rs`'s module doc names this exact
/// window as a deliberately unhandled, "at most once, never at least
/// once" edge of the port's contract -- not a bug to paper over here), and
/// the test's subsequent `on_unsolicited_disconnect` call then finds the
/// session already marked closed and drops the very listener it was about
/// to store, without ever calling it. That is a genuine, reproducible
/// flake (confirmed by deliberately widening the window with a short
/// sleep between `establish` and registration, which fails the test
/// reliably) -- not a timing curiosity to wait out with a longer timeout
/// or a retry.
///
/// Holding the socket open removes the race structurally rather than just
/// narrowing it: nothing on the wire changes, so the driver task's
/// connection future stays pending, no matter how the OS schedules either
/// thread, until *this* fixture actually shuts its socket down -- which
/// only happens after the caller has sent on the returned channel. Callers
/// must therefore register their `on_unsolicited_disconnect` listener
/// first and only send afterward (see `session.rs`'s
/// `a_server_initiated_disconnect_fires_the_listener_exactly_once`), which
/// makes "registration happens-before disconnect" a program-order
/// guarantee instead of a scheduler-dependent probability.
pub(crate) fn spawn_server_that_disconnects_after_handshake(
    reported_version: &str,
) -> (u16, mpsc::Sender<()>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();
    let reported_version = reported_version.to_string();
    let (disconnect_tx, disconnect_rx) = mpsc::channel();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");
        complete_passwordless_handshake(&mut stream, &reported_version);

        // Hold this end open -- deliberately, see the doc comment above --
        // until the caller says it is safe to simulate the disconnect.
        let _ = disconnect_rx.recv();

        let _ = stream.shutdown(std::net::Shutdown::Both);
    });

    (port, disconnect_tx, handle)
}

/// Spawns a background thread that answers the `SSLRequest` handshake
/// affirmatively (`b'S'` -- TLS supported, unlike
/// [`spawn_tls_declining_server`]'s `b'N'`), then completes a real TLS
/// server handshake (genuine `rustls::ServerConnection`, not a hand-rolled
/// fake) presenting a self-signed certificate for `"localhost"` --
/// generated fresh per call via `rcgen`, never a committed fixture file,
/// so nothing here can ever go stale against a future `rcgen`/`rustls`
/// version. Exercises the `TlsMode::VerifyFull`
/// (`gateway::tls::native_roots_connector`) certificate-verification-
/// failure shape hermetically: a self-signed certificate never chains to
/// any root in the platform trust store, and its only SAN is the DNS name
/// `"localhost"`, not the IP address these tests connect through -- either
/// mismatch alone fails verification, so this one fixture reproduces both
/// of the shapes the task brief names ("self-signed, hostname mismatch").
/// `tokio_postgres` funnels every such failure into the exact same
/// `Kind::Tls` category as the outright-SSL-refusal shape
/// [`spawn_tls_declining_server`] covers (`gateway/error.rs`'s own module
/// doc has the full completeness argument), so `ConnectionFailure::TlsFailed`
/// is the expected outcome here too.
///
/// A five-second read timeout is set on the accepted socket as a defensive
/// bound: a genuine TLS 1.3 handshake against a real `rustls` client
/// should never need it, but this fixture is meaningfully more complex
/// than this module's other ones, so failing fast with a clear I/O error
/// (surfaced only as a discarded `Result` here -- see below) is preferable
/// to a hung test thread if some future change ever breaks that
/// assumption.
///
/// The handshake's own outcome on this (server) side is not asserted:
/// `complete_io` naturally errors once the client aborts having rejected
/// the certificate, which is the expected shape of that rejection from the
/// server's own vantage point, not a fixture bug -- the client's reported
/// `ConnectionFailure` is what the test using this fixture actually
/// asserts.
pub(crate) fn spawn_self_signed_tls_server() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral loopback port");
    let port = listener.local_addr().unwrap().port();

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener
            .accept()
            .expect("accept the one expected connection");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set a defensive read timeout on the accepted socket");

        let mut request = [0u8; 8];
        stream
            .read_exact(&mut request)
            .expect("read the fixed-size SSLRequest packet");
        stream
            .write_all(b"S")
            .expect("tell the client TLS is supported");

        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
                .expect("generate a fresh self-signed certificate");
        let server_config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("the ring provider supports its own default protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], signing_key.into())
        .expect("install the self-signed certificate and key");

        let mut connection = rustls::ServerConnection::new(Arc::new(server_config))
            .expect("build the server-side TLS connection state");
        let _ = connection.complete_io(&mut stream);
    });

    (port, handle)
}
