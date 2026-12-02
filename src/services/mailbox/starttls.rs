use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::crypto::{CryptoProvider, aws_lc_rs};
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::sign::CertifiedKey;
use tokio_rustls::rustls::version::{TLS12, TLS13};
use tokio_rustls::rustls::{Error as TlsError, ServerConfig};
use tokio_rustls::server::TlsStream;

/// Checks that the certificate and private key can be read, parse, and belong together.
pub fn validate_certificate(certificate_path: &str, private_key_path: &str) -> laravel::Result<()> {
    let (certificate, private_key) = match (std::fs::read(certificate_path), std::fs::read(private_key_path)) {
        (Ok(certificate), Ok(private_key)) => (certificate, private_key),
        _ => {
            return Err(laravel::Error::msg(
                "SMTP TLS certificate and private key must be readable.",
            ));
        }
    };

    let (Some(chain), Some(key)) = (
        certificate_chain(&certificate),
        PrivateKeyDer::from_pem_slice(&private_key).ok(),
    ) else {
        return Err(laravel::Error::msg("SMTP TLS certificate or private key is invalid."));
    };

    match CertifiedKey::from_der(chain, key, &provider()) {
        Ok(certified) if certified.keys_match().is_ok() => Ok(()),
        Err(TlsError::InconsistentKeys(_)) | Ok(_) => Err(laravel::Error::msg(
            "SMTP TLS private key does not match the certificate.",
        )),
        Err(_) => Err(laravel::Error::msg("SMTP TLS certificate or private key is invalid.")),
    }
}

/// The server side of a STARTTLS upgrade, offering TLS 1.2 and 1.3.
pub fn acceptor(certificate_path: &str, private_key_path: &str) -> laravel::Result<TlsAcceptor> {
    let invalid = || laravel::Error::msg("SMTP TLS certificate or private key is invalid.");
    let certificate = std::fs::read(certificate_path).map_err(|_| invalid())?;
    let chain = certificate_chain(&certificate).ok_or_else(invalid)?;
    let key = PrivateKeyDer::from_pem_file(private_key_path).map_err(|_| invalid())?;

    let config = ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&TLS12, &TLS13])
        .map_err(|error| laravel::Error::msg(error.to_string()))?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// Upgrades the connection to TLS, giving up after `timeout_seconds`.
pub async fn enable<S>(acceptor: &TlsAcceptor, connection: S, timeout_seconds: u64) -> laravel::Result<TlsStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    match tokio::time::timeout(Duration::from_secs(timeout_seconds), acceptor.accept(connection)).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(error)) => Err(laravel::Error::msg(error.to_string())),
        Err(_) => Err(laravel::Error::msg("SMTP STARTTLS handshake timed out.")),
    }
}

fn certificate_chain(pem: &[u8]) -> Option<Vec<CertificateDer<'static>>> {
    let chain: Vec<_> = CertificateDer::pem_slice_iter(pem).collect::<Result<_, _>>().ok()?;

    (!chain.is_empty()).then_some(chain)
}

fn provider() -> CryptoProvider {
    aws_lc_rs::default_provider()
}
