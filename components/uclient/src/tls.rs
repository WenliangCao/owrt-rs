//! Use the same rustls/ring provider as httpd. The client verifier and
//! per-client trust cache are independent of any listener's key material.
use super::{Distrust, Error};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{self, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, SignatureScheme,
    SupportedCipherSuite,
};
use std::fs::{File, read_dir};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

// The published bundle is under 200 KiB. Bound custom trust stores too,
// including the count of tiny files and total bytes actually consumed.
const ROOT_BYTES: u64 = 4 * 1024 * 1024;
const ROOT_FILES: usize = 1024;

struct Trust {
    roots: RootCertStore,
    files: usize,
    bytes: u64,
}

impl Trust {
    fn add(&mut self, path: &Path) -> Result<(), Error> {
        self.files += 1;
        if self.files > ROOT_FILES {
            return Err(Error::Certificate(Distrust::Other));
        }
        let file = File::open(path).map_err(unusable)?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err(Error::Certificate(Distrust::Other));
        }
        let limit = ROOT_BYTES - self.bytes + 1;
        let mut bounded = file.take(limit);
        {
            let mut reader = BufReader::new(&mut bounded);
            if reader.fill_buf().map_err(unusable)?.first() == Some(&0x30) {
                let mut der = Vec::new();
                reader.read_to_end(&mut der).map_err(unusable)?;
                self.roots
                    .add(CertificateDer::from(der))
                    .map_err(unusable)?;
            } else {
                // A bundle may include obsolete algorithms; rustls ignores
                // unusable anchors rather than weakening verification.
                for cert in CertificateDer::pem_reader_iter(reader) {
                    let _ = self.roots.add(cert.map_err(unusable)?);
                }
            }
        }
        self.bytes += limit - bounded.limit();
        if self.bytes > ROOT_BYTES {
            return Err(Error::Certificate(Distrust::Other));
        }
        Ok(())
    }

    fn load(custom: &[PathBuf]) -> Result<RootCertStore, Error> {
        let mut trust = Self {
            roots: RootCertStore::empty(),
            files: 0,
            bytes: 0,
        };
        if custom.is_empty() {
            for entry in read_dir("/etc/ssl/certs").map_err(unusable)? {
                let path = entry.map_err(unusable)?.path();
                if path.extension().is_some_and(|ext| ext == "crt") {
                    trust.add(&path)?;
                }
            }
        } else {
            for filename in custom {
                trust.add(filename)?;
            }
        }
        if trust.roots.is_empty() {
            return Err(Error::Certificate(Distrust::Other));
        }
        Ok(trust.roots)
    }
}

fn unusable<E>(_: E) -> Error {
    Error::Certificate(Distrust::Other)
}

/// The certificate failure behind a handshake error, if it was one.
pub(crate) fn distrust(error: &rustls::Error) -> Option<Distrust> {
    use rustls::CertificateError as C;
    Some(match error {
        rustls::Error::InvalidCertificate(reason) => match reason {
            C::Expired | C::ExpiredContext { .. } => Distrust::Expired,
            C::NotValidYet | C::NotValidYetContext { .. } => Distrust::NotYetValid,
            C::Revoked => Distrust::Revoked,
            C::UnknownIssuer => Distrust::Issuer,
            C::NotValidForName | C::NotValidForNameContext { .. } => Distrust::Hostname,
            _ => Distrust::Other,
        },
        rustls::Error::NoCertificatesPresented | rustls::Error::UnsupportedNameType => {
            Distrust::Other
        }
        _ => return None,
    })
}

/// Lazy HTTP client TLS configuration. A fresh value uses OpenWrt's
/// /etc/ssl/certs/*.crt store, TLS 1.2/1.3, and rustls chain and host checks.
#[derive(Default)]
pub struct Tls {
    files: Vec<PathBuf>,
    suites: Option<Vec<SupportedCipherSuite>>,
    unchecked_origin: bool,
    verified: Option<Arc<ClientConfig>>,
    unchecked: Option<Arc<ClientConfig>>,
}

impl Tls {
    /// Add a PEM bundle or DER root, replacing system defaults on first
    /// use. Loaded at the next HTTPS request, never on a plain HTTP launch.
    pub fn add_ca_file(&mut self, file: impl Into<PathBuf>) -> Result<(), Error> {
        if self.files.len() >= ROOT_FILES {
            return Err(Error::Certificate(Distrust::Other));
        }
        self.files.push(file.into());
        self.verified = None;
        Ok(())
    }

    /// Discard trust and session caches, e.g. after changing root files.
    pub fn reload(&mut self) {
        self.verified = None;
        self.unchecked = None;
    }

    /// Restrict to supported suites in this OpenWrt colon-separated list.
    /// Unsupported entries cannot enable additional algorithms.
    pub fn ciphers(&mut self, list: &str) -> Result<(), Error> {
        let provider = crypto::ring::default_provider();
        let mut suites = Vec::new();
        for name in list.split(':').filter(|s| s.len() <= 96) {
            let name = name.replace('-', "_");
            if let Some(suite) = provider.cipher_suites.iter().find(|suite| {
                let id = format!("{:?}", suite.suite());
                id == name
                    || id.strip_prefix("TLS13_").is_some_and(|suffix| {
                        name.strip_prefix("TLS_") == Some(suffix)
                            || name.strip_prefix("TLS1_3_") == Some(suffix)
                    })
            }) && !suites.contains(suite)
            {
                suites.push(*suite);
            }
        }
        if suites.is_empty() {
            return Err(Error::Ciphers);
        }
        self.suites = Some(suites);
        self.reload();
        Ok(())
    }

    // Only the explicit legacy CLI option can opt out. Never used as error
    // recovery, for a CONNECT proxy, or by default in the library.
    pub(crate) fn no_check_certificate(&mut self) {
        self.unchecked_origin = true;
    }

    pub(crate) fn connection(
        &mut self,
        host: &str,
        proxy: bool,
    ) -> Result<ClientConnection, Error> {
        let no_check = self.unchecked_origin && !proxy;
        let cache = if no_check {
            &mut self.unchecked
        } else {
            &mut self.verified
        };
        let config = match cache {
            Some(config) => config.clone(),
            None => {
                let mut provider = crypto::ring::default_provider();
                if let Some(suites) = &self.suites {
                    provider.cipher_suites.clone_from(suites);
                }
                let algorithms = provider.signature_verification_algorithms;
                let versions = ClientConfig::builder_with_provider(Arc::new(provider));
                let builder = if no_check {
                    // OpenWrt's libustream-mbedtls explicitly limits this
                    // legacy CLI mode to TLS 1.2.
                    versions.with_protocol_versions(&[&rustls::version::TLS12])
                } else {
                    versions.with_safe_default_protocol_versions()
                }
                .map_err(|_| Error::Ciphers)?;
                let config = if no_check {
                    builder
                        .dangerous()
                        .with_custom_certificate_verifier(Arc::new(ExplicitOptOut(algorithms)))
                } else {
                    builder.with_root_certificates(Trust::load(&self.files)?)
                }
                .with_no_client_auth();
                let config = Arc::new(config);
                *cache = Some(config.clone());
                config
            }
        };
        let name = ServerName::try_from(host.to_owned()).map_err(unusable)?;
        ClientConnection::new(config, name).map_err(|_| Error::Ciphers)
    }
}

// --no-check-certificate waives peer identity, NOT handshake signatures.
// Do not replace these with unconditional HandshakeSignatureValid assertions.
#[derive(Debug)]
struct ExplicitOptOut(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for ExplicitOptOut {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls12_signature(msg, cert, sig, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls13_signature(msg, cert, sig, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::{Distrust, distrust};
    use rustls::{CertificateError as C, Error};

    #[test]
    fn refusals_name_the_failed_check() {
        let reason = |why| distrust(&Error::InvalidCertificate(why));
        for (why, expected) in [
            (C::Expired, Distrust::Expired),
            (C::NotValidYet, Distrust::NotYetValid),
            (C::Revoked, Distrust::Revoked),
            (C::UnknownIssuer, Distrust::Issuer),
            (C::NotValidForName, Distrust::Hostname),
            (C::BadEncoding, Distrust::Other),
        ] {
            assert_eq!(reason(why), Some(expected));
        }
        // A protocol failure must keep its network status, not become 5.
        assert_eq!(distrust(&Error::DecryptError), None);
        assert!(Distrust::NotYetValid.reason().unwrap().contains("time"));
        assert_eq!(Distrust::Other.reason(), None);
    }
}
