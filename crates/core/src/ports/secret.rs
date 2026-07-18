//! `Secret`: a redacting wrapper around a credential value (a PostgreSQL
//! password), shared by the `SecretStore` and `DbGateway` ports. Wrapping
//! the password in its own type — rather than passing a bare `String`
//! around, as an earlier revision of this task did — makes the
//! ADR-004/docs/standards/logging-errors.md "never log secrets" rule
//! structurally harder to violate: any future struct that embeds a
//! `Secret` and derives `Debug` still gets the redacted text, not the
//! password, because `Debug` is implemented here once, by hand, instead of
//! relying on every embedding site to remember not to derive it carelessly.

use std::fmt;

/// A credential value, held in memory only — persistence is
/// `SecretStore`'s job, this type just carries the value between the
/// caller that resolved it and the port that needs it. `Debug` is
/// hand-implemented to always redact; `Display` is deliberately not
/// implemented at all, since the only legitimate uses of the contained
/// value are handing it to a driver (`DbGateway`) or a keyring
/// (`SecretStore`) — never printing or interpolating it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wraps `value` as a `Secret`.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the wrapped value. Named `expose_secret` rather than
    /// `as_str`/`value` so every call site reads, at the point of use, as
    /// a deliberate decision to handle the raw credential — it should
    /// only ever be handed to a driver or a keyring, never logged or
    /// embedded in another type's `Debug`/`Display` output.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::Secret;

    #[test]
    fn debug_output_never_includes_the_wrapped_value() {
        let secret = Secret::new("s3cret-p4ssw0rd");

        let debug_output = format!("{secret:?}");

        assert!(!debug_output.contains("s3cret-p4ssw0rd"));
        assert_eq!(debug_output, "Secret(<redacted>)");
    }

    #[test]
    fn expose_secret_returns_the_wrapped_value() {
        let secret = Secret::new("s3cret-p4ssw0rd");

        assert_eq!(secret.expose_secret(), "s3cret-p4ssw0rd");
    }

    #[test]
    fn equality_compares_the_wrapped_value() {
        assert_eq!(Secret::new("a"), Secret::new("a"));
        assert_ne!(Secret::new("a"), Secret::new("b"));
    }
}
