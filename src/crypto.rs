//! OS-backed token encryption for BuffCord multi-account sessions.
//! On Windows, uses DPAPI (`CryptProtectData` / `CryptUnprotectData`), tying stored
//! Discord session tokens directly to the active Windows user profile with zero
//! hardcoded secrets.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

#[cfg(target_os = "windows")]
const ENTROPY: &[u8] = b"Buffer.BuffCord.TokenVault.v2";

/// Encrypt a sensitive string (Discord session token) into a base64 representation.
pub fn protect_string(plaintext: &str) -> Result<String, String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    let encrypted = protect_bytes(plaintext.as_bytes())?;
    Ok(BASE64.encode(encrypted))
}

/// Decrypt a base64 string previously produced by [`protect_string`].
pub fn unprotect_string(ciphertext_b64: &str) -> Result<String, String> {
    if ciphertext_b64.is_empty() {
        return Ok(String::new());
    }
    let raw = BASE64
        .decode(ciphertext_b64)
        .map_err(|e| format!("Invalid base64 token payload: {e}"))?;
    let decrypted = unprotect_bytes(&raw)?;
    String::from_utf8(decrypted).map_err(|e| format!("Decrypted token is not UTF-8: {e}"))
}

#[cfg(target_os = "windows")]
fn protect_bytes(input: &[u8]) -> Result<Vec<u8>, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut in_buf = input.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: in_buf.len() as u32,
        pbData: in_buf.as_mut_ptr(),
    };
    let mut entropy_buf = ENTROPY.to_vec();
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_buf.len() as u32,
        pbData: entropy_buf.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptProtectData(
            &in_blob,
            PCWSTR::null(),
            Some(&entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI CryptProtectData failed: {e}"))?;

        let result =
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        Ok(result)
    }
}

#[cfg(target_os = "windows")]
fn unprotect_bytes(input: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut in_buf = input.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: in_buf.len() as u32,
        pbData: in_buf.as_mut_ptr(),
    };
    let mut entropy_buf = ENTROPY.to_vec();
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_buf.len() as u32,
        pbData: entropy_buf.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            Some(&entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI CryptUnprotectData failed: {e}"))?;

        let result =
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        Ok(result)
    }
}

#[cfg(not(target_os = "windows"))]
fn protect_bytes(input: &[u8]) -> Result<Vec<u8>, String> {
    Ok(input.iter().map(|b| b ^ 0xA5).collect())
}

#[cfg(not(target_os = "windows"))]
fn unprotect_bytes(input: &[u8]) -> Result<Vec<u8>, String> {
    Ok(input.iter().map(|b| b ^ 0xA5).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_token_encryption() {
        let sample = "mfa.example_session_token_value_12345";
        let encrypted = protect_string(sample).expect("encrypt should succeed");
        assert_ne!(encrypted, sample);
        let decrypted = unprotect_string(&encrypted).expect("decrypt should succeed");
        assert_eq!(decrypted, sample);
    }

    #[test]
    fn empty_token_roundtrip() {
        assert_eq!(protect_string("").unwrap(), "");
        assert_eq!(unprotect_string("").unwrap(), "");
    }
}
