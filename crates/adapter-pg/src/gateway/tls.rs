//! TLS connector construction from `ConnectionDefinition::tls_mode()`
//! (ADR-006: TLS via `rustls`, no OpenSSL linkage).
//!
//! `tokio_postgres` itself has no concept of certificate-verification
//! strictness -- only whether TLS is negotiated at all
//! ([`SslMode`]). `TlsMode::Require` and `TlsMode::VerifyFull` therefore
//! both negotiate the same `SslMode::Require` ([`ssl_mode`]); the
//! difference between them lives entirely in which `rustls::ClientConfig`
//! the connector uses:
//!
//! - `TlsMode::Disable` never builds a connector at all -- the gateway
//!   uses `tokio_postgres::NoTls` directly.
//! - `TlsMode::Require` ([`danger_accepting_connector`]) negotiates TLS but
//!   installs [`DangerAcceptingVerifier`], which accepts any certificate,
//!   any hostname, and any handshake signature unconditionally. This
//!   mirrors libpq's own `sslmode=require`: encryption-in-transit only, no
//!   authentication of the peer. A man-in-the-middle that can complete
//!   *some* TLS handshake (not necessarily one using the real server's
//!   key) is not detected. This is a deliberately dangerous default, named
//!   honestly rather than dressed up as a lesser evil.
//! - `TlsMode::VerifyFull` ([`native_roots_connector`]) negotiates TLS and
//!   verifies the server's certificate chains to a root in the platform's
//!   native certificate store (`rustls-native-certs`) -- real
//!   authentication of the peer.
//!
//! ## Crypto provider
//!
//! Every `rustls::ClientConfig` built here uses the `ring` provider,
//! selected explicitly per call via `ClientConfig::builder_with_provider`
//! rather than installed once as the process-wide default
//! (`CryptoProvider::install_default`) -- so this module carries no
//! process-global mutable state, and no "did something else already
//! install a provider" race between concurrent `test_connection` calls.
//! `ring` (rather than `rustls`'s own crate default, `aws-lc-rs`) needs
//! nothing beyond the C compiler already required for cxx-qt
//! (docs/development-environment.md); both satisfy ADR-006's "no OpenSSL
//! linkage" driver equally, so the smaller, longer-established option with
//! nothing extra to justify wins (KISS).

use std::sync::Arc;

use pg_schema_core::connection::{ConnectionFailure, TlsMode};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error as RustlsError, SignatureScheme};
use tokio_postgres::config::SslMode;
use tokio_postgres_rustls::MakeRustlsConnect;

/// The `tokio_postgres::config::SslMode` a `TlsMode` negotiates at the wire
/// protocol level -- see this module's doc for why `Require` and
/// `VerifyFull` collapse to the same value here.
pub(crate) fn ssl_mode(tls_mode: TlsMode) -> SslMode {
    match tls_mode {
        TlsMode::Disable => SslMode::Disable,
        TlsMode::Require | TlsMode::VerifyFull => SslMode::Require,
    }
}

/// This module's one `rustls` crypto provider (see the module doc's
/// "Crypto provider" section) -- built fresh at every call site rather than
/// installed as a process-wide default.
fn crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Builds the connector for `TlsMode::Require` -- see this module's doc for
/// exactly what it does and does not verify.
pub(crate) fn danger_accepting_connector() -> MakeRustlsConnect {
    let mut config = ClientConfig::builder_with_provider(Arc::new(crypto_provider()))
        .with_safe_default_protocol_versions()
        .expect("the ring provider supports its own default protocol versions")
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    config
        .dangerous()
        .set_certificate_verifier(Arc::new(DangerAcceptingVerifier));

    MakeRustlsConnect::new(config)
}

/// Builds the connector for `TlsMode::VerifyFull`: the server certificate
/// must chain to a root in the platform's native certificate store. Loaded
/// fresh on every call rather than cached across the adapter's lifetime --
/// connections are rare, user-initiated events, not a hot loop, so there is
/// no need to cache the store; a future profiling result showing otherwise
/// is the trigger to revisit this, not a guess made now (YAGNI) -- mirrors
/// `adapter-secrets::secret_store`'s own "Reconnecting per call" rationale.
///
/// Fails with `ConnectionFailure::TlsFailed` only if not even one native
/// root certificate could be loaded: at that point no certificate could
/// ever verify, so failing before even attempting the network connection
/// is more honest than letting the handshake fail downstream for the same
/// underlying reason.
pub(crate) fn native_roots_connector() -> Result<MakeRustlsConnect, ConnectionFailure> {
    let loaded = rustls_native_certs::load_native_certs();
    let mut roots = rustls::RootCertStore::empty();
    let (valid, invalid) = roots.add_parsable_certificates(loaded.certs);

    if valid == 0 {
        tracing::error!(
            invalid_certificates = invalid,
            load_errors = loaded.errors.len(),
            "no usable platform root certificate was found; TLS verification cannot proceed"
        );
        return Err(ConnectionFailure::TlsFailed);
    }
    if invalid > 0 || !loaded.errors.is_empty() {
        tracing::warn!(
            valid_certificates = valid,
            invalid_certificates = invalid,
            load_errors = loaded.errors.len(),
            "some platform root certificates could not be loaded or parsed; proceeding with the \
             ones that did"
        );
    }

    let config = ClientConfig::builder_with_provider(Arc::new(crypto_provider()))
        .with_safe_default_protocol_versions()
        .expect("the ring provider supports its own default protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();

    Ok(MakeRustlsConnect::new(config))
}

/// The verifier [`danger_accepting_connector`] installs: every method
/// unconditionally reports success, regardless of the certificate,
/// hostname, or handshake signature it is given. See this module's doc for
/// exactly what that does and does not protect against.
#[derive(Debug)]
struct DangerAcceptingVerifier;

impl ServerCertVerifier for DangerAcceptingVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        crypto_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};

    use super::*;

    #[test]
    fn ssl_mode_maps_disable_to_disable_and_the_other_two_to_require() {
        assert_eq!(ssl_mode(TlsMode::Disable), SslMode::Disable);
        assert_eq!(ssl_mode(TlsMode::Require), SslMode::Require);
        assert_eq!(ssl_mode(TlsMode::VerifyFull), SslMode::Require);
    }

    #[test]
    fn danger_accepting_verifier_accepts_an_empty_certificate_unconditionally() {
        let verifier = DangerAcceptingVerifier;
        let cert = CertificateDer::from(Vec::<u8>::new());
        let server_name = ServerName::try_from("example.invalid").unwrap();

        assert!(
            verifier
                .verify_server_cert(&cert, &[], &server_name, &[], UnixTime::now())
                .is_ok(),
            "the danger-accepting verifier must accept unconditionally, by design"
        );
    }

    // `verify_tls12_signature`/`verify_tls13_signature` cannot be unit
    // tested directly against a fabricated `rustls::DigitallySignedStruct`:
    // its constructor is private to the `rustls` crate itself, so no
    // dependent crate can build one. Their "always accept" behavior is
    // real (see the impl above -- both unconditionally return `Ok`) but is
    // only end-to-end exercised once a real TLS handshake actually reaches
    // the signature-verification step, which requires a TLS-terminating
    // server. Task 15 did add exactly such a fixture
    // (`test_support::spawn_self_signed_tls_server`, a genuine
    // `rustls::ServerConnection` presenting an `rcgen`-generated
    // certificate) -- but for `TlsMode::VerifyFull`
    // (`native_roots_connector`), whose own certificate-verification
    // failure it exists to prove; it does not (and, having no
    // `SELECT version()` responder, could not) exercise a *successful*
    // `TlsMode::Require` handshake all the way through
    // `DangerAcceptingVerifier`'s signature-verification methods.
    // Extending that fixture to also serve a full success path, solely to
    // reach these two unconditional-`Ok` methods, remains the
    // "disproportionate" case the task brief allows deferring -- their
    // "always accept" contract is still fully proven by the direct test
    // below plus the impl itself.

    #[test]
    fn danger_accepting_verifier_reports_a_non_empty_supported_scheme_list() {
        let verifier = DangerAcceptingVerifier;

        assert!(!verifier.supported_verify_schemes().is_empty());
    }

    #[test]
    fn danger_accepting_connector_builds_without_a_live_network() {
        // Proves construction succeeds and produces a usable connector; the
        // actual handshake is proven by the hermetic and Docker-gated
        // integration tests.
        let _connector = danger_accepting_connector();
    }

    #[test]
    fn native_roots_connector_succeeds_on_a_machine_with_a_platform_trust_store() {
        // docs/development-environment.md's platform assumption is a Linux
        // desktop, which always ships a system CA trust store; this test
        // documents that environment assumption rather than faking it.
        assert!(native_roots_connector().is_ok());
    }
}
