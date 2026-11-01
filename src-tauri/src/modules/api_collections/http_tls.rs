use super::{domain::error, http_service::RunContext, protocol::CollectionProtocol};
use crate::error::AppResult;
use std::sync::Arc;

pub(super) async fn configuration(
    context: &Arc<RunContext>,
    verify: bool,
    protocol: CollectionProtocol,
) -> AppResult<Arc<rustls::ClientConfig>> {
    #[cfg(test)]
    let mut roots = context.test_roots.clone();
    #[cfg(not(test))]
    let mut roots = Vec::<rustls::pki_types::CertificateDer<'static>>::new();
    if let Some(ca) = context
        .route
        .lock()
        .as_ref()
        .and_then(|route| route.ca.clone())
    {
        roots.push(ca);
    }
    context
        .blocking(move || {
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let verifier: Arc<dyn rustls::client::danger::ServerCertVerifier> = if verify {
                let verifier = if roots.is_empty() {
                    rustls_platform_verifier::Verifier::new(provider.clone())
                } else {
                    rustls_platform_verifier::Verifier::new_with_extra_roots(
                        roots,
                        provider.clone(),
                    )
                };
                Arc::new(verifier.map_err(|_| error("tls_unavailable", "无法初始化系统证书校验"))?)
            } else {
                Arc::new(UnverifiedCertificate {
                    provider: provider.clone(),
                })
            };
            let builder = rustls::ClientConfig::builder_with_provider(provider);
            let builder = if protocol == CollectionProtocol::Http3 {
                builder.with_protocol_versions(&[&rustls::version::TLS13])
            } else {
                builder.with_safe_default_protocol_versions()
            }
            .map_err(|_| error("tls_unavailable", "TLS 协议不可用"))?;
            let mut config = builder
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth();
            config.resumption = rustls::client::Resumption::disabled();
            config.alpn_protocols = match protocol {
                CollectionProtocol::Auto => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
                CollectionProtocol::Http11 => vec![b"http/1.1".to_vec()],
                CollectionProtocol::Http2 => vec![b"h2".to_vec()],
                CollectionProtocol::Http3 => vec![b"h3".to_vec()],
            };
            Ok(Arc::new(config))
        })
        .await
}

/// Certificate validation can be disabled for this execution only. Handshake
/// signatures still prove possession of the supplied certificate's key.
#[derive(Debug)]
struct UnverifiedCertificate {
    provider: Arc<rustls::crypto::CryptoProvider>,
}
impl rustls::client::danger::ServerCertVerifier for UnverifiedCertificate {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
