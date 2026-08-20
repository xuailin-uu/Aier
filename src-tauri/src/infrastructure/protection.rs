use crate::error::{AppErrorDto, AppResult};

pub trait DataProtector: Send + Sync {
    fn protect(&self, plaintext: &[u8]) -> AppResult<Vec<u8>>;
    fn unprotect(&self, ciphertext: &[u8]) -> AppResult<Vec<u8>>;
    fn is_available(&self) -> bool;
}

#[derive(Default)]
pub struct UserDataProtector;

#[cfg(windows)]
impl DataProtector for UserDataProtector {
    fn protect(&self, plaintext: &[u8]) -> AppResult<Vec<u8>> {
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
        };
        use windows::core::PCWSTR;

        let length = u32::try_from(plaintext.len()).map_err(|_| {
            AppErrorDto::new("storage.payload_too_large", "待保护的数据超过允许大小")
        })?;
        let input = CRYPT_INTEGER_BLOB {
            cbData: length,
            pbData: plaintext.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();

        // SAFETY: DPAPI only reads `input` for the duration of the call and allocates
        // `output.pbData` with LocalAlloc. The pointer is copied before LocalFree.
        unsafe {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|error| {
                tracing::error!(%error, "DPAPI protect failed");
                AppErrorDto::new("storage.protection_failed", "无法保护本地敏感数据")
            })?;

            let protected =
                std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            Ok(protected)
        }
    }

    fn unprotect(&self, ciphertext: &[u8]) -> AppResult<Vec<u8>> {
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
        };

        let length = u32::try_from(ciphertext.len()).map_err(|_| {
            AppErrorDto::new("storage.payload_too_large", "受保护的数据超过允许大小")
        })?;
        let input = CRYPT_INTEGER_BLOB {
            cbData: length,
            pbData: ciphertext.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();

        // SAFETY: The input slice remains valid for the call and the DPAPI-owned
        // output buffer is copied before being released with LocalFree.
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|error| {
                tracing::error!(%error, "DPAPI unprotect failed");
                AppErrorDto::new("storage.unprotect_failed", "无法读取本地敏感数据")
            })?;

            let plaintext =
                std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            Ok(plaintext)
        }
    }

    fn is_available(&self) -> bool {
        true
    }
}

#[cfg(not(windows))]
impl DataProtector for UserDataProtector {
    fn protect(&self, _plaintext: &[u8]) -> AppResult<Vec<u8>> {
        Err(AppErrorDto::new(
            "platform.unsupported",
            "本地敏感数据保护仅支持 Windows",
        ))
    }

    fn unprotect(&self, _ciphertext: &[u8]) -> AppResult<Vec<u8>> {
        Err(AppErrorDto::new(
            "platform.unsupported",
            "本地敏感数据保护仅支持 Windows",
        ))
    }

    fn is_available(&self) -> bool {
        false
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct TestDataProtector;

#[cfg(test)]
impl DataProtector for TestDataProtector {
    fn protect(&self, plaintext: &[u8]) -> AppResult<Vec<u8>> {
        Ok(plaintext.iter().map(|byte| byte ^ 0xA5).collect())
    }

    fn unprotect(&self, ciphertext: &[u8]) -> AppResult<Vec<u8>> {
        Ok(ciphertext.iter().map(|byte| byte ^ 0xA5).collect())
    }

    fn is_available(&self) -> bool {
        true
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::{DataProtector, UserDataProtector};

    #[test]
    fn dpapi_round_trip_uses_current_user_scope() {
        let protector = UserDataProtector;
        let plaintext = "终端历史 C:\\Users\\测试".as_bytes();
        let protected = protector.protect(plaintext).expect("protect with DPAPI");
        assert_ne!(protected, plaintext);
        assert_eq!(
            protector
                .unprotect(&protected)
                .expect("unprotect with DPAPI"),
            plaintext
        );
    }
}
