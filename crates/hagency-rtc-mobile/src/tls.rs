//! DER inputs for a rustls RootCertStore on platforms without a native CA reader.
use rustls_pki_types::CertificateDer;

/// Feed these directly to RootCertStore::add_parsable_certificates.
/// The certificates borrow the Mozilla bundle for the life of the process.
pub fn webpki_root_certs() -> impl ExactSizeIterator<Item = CertificateDer<'static>> {
    webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().cloned()
}

pub const USE_BUNDLED_ROOTS: bool = cfg!(any(target_os = "android", target_env = "ohos"));

#[cfg(test)]
mod tests {
    #[test]
    fn mozilla_bundle_loads_into_rustls() {
        let mut roots = rustls::RootCertStore::empty();
        let (accepted, rejected) = roots.add_parsable_certificates(super::webpki_root_certs());
        assert_eq!(rejected, 0);
        assert_eq!(accepted, super::webpki_root_certs().len());
        assert!(!roots.is_empty());
    }
}
