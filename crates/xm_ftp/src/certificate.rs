//! The check of the certificate of an FTPS server: the usual one, against the
//! certificates the system trusts, which also says why a certificate is refused and
//! lets through the one the user accepted.

use std::fmt::Write;
use std::sync::{Arc, Mutex, PoisonError};

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, Error, RootCertStore, SignatureScheme};

/// A certificate that was refused: why, for the user, and its fingerprint.
pub(crate) type Refused = Arc<Mutex<Option<(String, String)>>>;

#[derive(Debug)]
pub(crate) struct Checked {
    usual: Arc<WebPkiServerVerifier>,
    /// The fingerprint of a certificate the user accepted, though it is not valid.
    accepted: Option<String>,
    refused: Refused,
}

impl Checked {
    /// The check against the certificates the system trusts, and `more`. Fails where
    /// there are none to check against.
    pub(crate) fn new(
        provider: Arc<CryptoProvider>,
        more: &[CertificateDer<'static>],
        accepted: Option<&str>,
    ) -> Result<(Arc<Self>, Refused), String> {
        let mut roots = RootCertStore::empty();
        let system = rustls_native_certs::load_native_certs();
        roots.add_parsable_certificates(system.certs);
        roots.add_parsable_certificates(more.iter().cloned());
        let usual = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider);
        let usual = usual.build().map_err(|error| {
            format!("The certificates this system trusts could not be read: {error}.")
        })?;
        let refused = Refused::default();
        let checked = Self {
            usual,
            accepted: accepted.map(str::to_owned),
            refused: refused.clone(),
        };
        Ok((Arc::new(checked), refused))
    }
}

impl ServerCertVerifier for Checked {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let usual = self.usual.as_ref();
        let error = match usual.verify_server_cert(certificate, intermediates, name, ocsp, now) {
            Ok(valid) => return Ok(valid),
            Err(error) => error,
        };
        let fingerprint = fingerprint(certificate);
        if self.accepted.as_deref() == Some(&fingerprint) {
            return Ok(ServerCertVerified::assertion());
        }
        let refused = Some((why(&error), fingerprint));
        *self.refused.lock().unwrap_or_else(PoisonError::into_inner) = refused;
        Err(error)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.usual
            .verify_tls12_signature(message, certificate, signed)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.usual
            .verify_tls13_signature(message, certificate, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.usual.supported_verify_schemes()
    }
}

/// The SHA-256 of a certificate, as it is usually shown: `AB:CD:...`.
pub(crate) fn fingerprint(certificate: &CertificateDer<'_>) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, certificate.as_ref());
    let mut shown = String::new();
    for (index, byte) in digest.as_ref().iter().enumerate() {
        let colon = if index == 0 { "" } else { ":" };
        let _ = write!(shown, "{colon}{byte:02X}");
    }
    shown
}

/// Why a certificate is not valid, for the user.
fn why(error: &Error) -> String {
    let Error::InvalidCertificate(error) = error else {
        return format!("The certificate of the server could not be checked: {error}.");
    };
    let why = match error {
        CertificateError::Expired | CertificateError::ExpiredContext { .. } => "it has expired",
        CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
            "it is not valid yet"
        }
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
            "it is for a server of another name"
        }
        CertificateError::UnknownIssuer => "it is not signed by anyone this system trusts",
        CertificateError::Revoked => "it was revoked",
        _ => return format!("The certificate of the server is not valid: {error:?}."),
    };
    format!("The certificate of the server is not valid: {why}.")
}
