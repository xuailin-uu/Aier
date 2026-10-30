use crate::error::{AppErrorDto, AppResult};
use windows::{Win32::Security::Cryptography::*, core::w};
fn failure() -> AppErrorDto {
    AppErrorDto::new(
        "capture.certificate_store_failed",
        "无法访问当前用户的受信任根证书，请检查权限或取消的系统确认",
    )
}
struct Store(HCERTSTORE);
impl Drop for Store {
    fn drop(&mut self) {
        unsafe {
            let _ = CertCloseStore(Some(self.0), 0);
        }
    }
}
struct Context(*const CERT_CONTEXT);
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            let _ = CertFreeCertificateContext(Some(self.0));
        }
    }
}
pub fn trust(der: &[u8], install: Option<bool>) -> AppResult<bool> {
    // SAFETY: fixed current-user ROOT store only; all DER buffers and search
    // contexts outlive the calls. Owned handles are released on every path.
    unsafe {
        let store = Store(
            CertOpenStore(
                CERT_STORE_PROV_SYSTEM_W,
                X509_ASN_ENCODING,
                None,
                CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_CURRENT_USER)
                    | CERT_STORE_OPEN_EXISTING_FLAG,
                Some(w!("ROOT").as_ptr().cast()),
            )
            .map_err(|_| failure())?,
        );
        let template = CertCreateCertificateContext(X509_ASN_ENCODING, der);
        if template.is_null() {
            return Err(failure());
        }
        let template = Context(template);
        let found = CertFindCertificateInStore(
            store.0,
            X509_ASN_ENCODING,
            0,
            CERT_FIND_EXISTING,
            Some(template.0.cast()),
            None,
        );
        let exists = !found.is_null();
        if exists {
            if install == Some(false) {
                // Delete consumes the context, including its failure path.
                CertDeleteCertificateFromStore(found).map_err(|_| failure())?;
                tracing::info!("removed current-user Developer Toolbox capture certificate");
                return Ok(false);
            }
            let _found = Context(found);
        }
        if install == Some(true) && !exists {
            CertAddEncodedCertificateToStore(
                Some(store.0),
                X509_ASN_ENCODING,
                der,
                CERT_STORE_ADD_NEW,
                None,
            )
            .map_err(|_| failure())?;
            tracing::info!("installed current-user Developer Toolbox capture certificate");
            return Ok(true);
        }
        Ok(exists)
    }
}
