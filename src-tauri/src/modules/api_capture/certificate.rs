use super::domain::CaptureCertificateStatus;
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::protection::{DataProtector, UserDataProtector},
};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};
use zeroize::Zeroizing;

pub const SUBJECT: &str = "Developer Toolbox Local Capture CA";
pub struct Authority {
    pub der: Vec<u8>,
    issuer: Issuer<'static, KeyPair>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Material {
    version: u8,
    cert: Vec<u8>,
    key: Vec<u8>,
}
fn failure() -> AppErrorDto {
    AppErrorDto::new(
        "capture.certificate_failed",
        "无法读取或生成调试证书，请检查当前用户的数据保护与文件权限",
    )
}
impl Authority {
    pub fn load(path: &Path, create: bool) -> AppResult<Option<Arc<Self>>> {
        let protector = UserDataProtector;
        if !protector.is_available() {
            return if create {
                Err(AppErrorDto::new(
                    "platform.unsupported",
                    "证书管理仅支持 Windows",
                ))
            } else {
                Ok(None)
            };
        }
        if path.exists() {
            let meta = std::fs::symlink_metadata(path).map_err(|_| failure())?;
            if !meta.is_file() || meta.len() > 64 * 1024 {
                return Err(failure());
            }
            let bytes = std::fs::read(path).map_err(|_| failure())?;
            let plain = Zeroizing::new(protector.unprotect(&bytes)?);
            let mut stored: Material = serde_json::from_slice(&plain).map_err(|_| failure())?;
            let key = Zeroizing::new(std::mem::take(&mut stored.key));
            if stored.version != 1 {
                return Err(failure());
            }
            let key = KeyPair::try_from(key.as_slice()).map_err(|_| failure())?;
            let issuer = Issuer::from_ca_cert_der(&CertificateDer::from(stored.cert.clone()), key)
                .map_err(|_| failure())?;
            return Ok(Some(Arc::new(Self {
                der: stored.cert,
                issuer,
            })));
        }
        if !create {
            return Ok(None);
        }
        let ca = Self::generate()?;
        let mut material = Material {
            version: 1,
            cert: ca.der.clone(),
            key: ca.issuer.key().serialize_der(),
        };
        let plain = Zeroizing::new(serde_json::to_vec(&material).map_err(|_| failure())?);
        use zeroize::Zeroize;
        material.key.zeroize();
        let protected = protector.protect(&plain)?;
        let parent = path.parent().ok_or_else(failure)?;
        std::fs::create_dir_all(parent).map_err(|_| failure())?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|_| failure())?;
        use std::io::Write;
        temporary.write_all(&protected).map_err(|_| failure())?;
        temporary.as_file().sync_all().map_err(|_| failure())?;
        temporary.persist_noclobber(path).map_err(|_| failure())?;
        Ok(Some(Arc::new(ca)))
    }
    pub fn generate() -> AppResult<Self> {
        let key = KeyPair::generate().map_err(|_| failure())?;
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.distinguished_name.push(DnType::CommonName, SUBJECT);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        // Fixed validity keeps persisted certificates stable; leaf certificates are short lived.
        params.not_before = rcgen::date_time_ymd(2026, 1, 1);
        params.not_after = rcgen::date_time_ymd(2031, 1, 1);
        let cert = params.self_signed(&key).map_err(|_| failure())?;
        Ok(Self {
            der: cert.der().to_vec(),
            issuer: Issuer::new(params, key),
        })
    }
    pub fn server_config(&self, host: &str) -> AppResult<Arc<rustls::ServerConfig>> {
        let key = KeyPair::generate().map_err(|_| failure())?;
        let mut params = CertificateParams::new(vec![host.to_owned()]).map_err(|_| failure())?;
        params.distinguished_name.push(DnType::CommonName, host);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let now = chrono::Utc::now();
        use chrono::Datelike;
        let start = now - chrono::Duration::days(1);
        let end = now + chrono::Duration::days(7);
        params.not_before =
            rcgen::date_time_ymd(start.year(), start.month() as u8, start.day() as u8);
        params.not_after = rcgen::date_time_ymd(end.year(), end.month() as u8, end.day() as u8);
        let cert = params
            .signed_by(&key, &self.issuer)
            .map_err(|_| failure())?;
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| failure())?
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone(), CertificateDer::from(self.der.clone())],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .map_err(|_| failure())?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }
    pub fn status(&self) -> AppResult<CaptureCertificateStatus> {
        Ok(CaptureCertificateStatus {
            available: true,
            installed: trust(&self.der, None)?,
            fingerprint: Sha256::digest(&self.der)
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(":"),
            subject: SUBJECT.into(),
        })
    }
}
#[cfg(windows)]
pub fn trust(der: &[u8], install: Option<bool>) -> AppResult<bool> {
    crate::infrastructure::platform::windows::capture_certificate::trust(der, install)
}
#[cfg(not(windows))]
pub fn trust(_der: &[u8], _install: Option<bool>) -> AppResult<bool> {
    Err(AppErrorDto::new(
        "platform.unsupported",
        "证书管理仅支持 Windows",
    ))
}
