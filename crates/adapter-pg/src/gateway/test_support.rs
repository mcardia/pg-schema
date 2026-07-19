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
use std::sync::mpsc;
use std::thread;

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
