//! Signature check for downloaded installers.
//!
//! Every installer is published with a `<installer>.sig` text file. It names the version, file and
//! SHA-256, followed by an ECDSA P-256 signature over those lines. A leaked GitHub account can
//! replace release files, but cannot sign them. Binding the version also stops an old, vulnerable
//! installer from being offered again as an update.

use crate::backend::gcal::sha256;
use base64::prelude::*;
use windows::Win32::Security::Cryptography::{
    BCryptDestroyKey, BCryptExportKey, BCryptFinalizeKeyPair, BCryptGenerateKeyPair,
    BCryptImportKeyPair, BCryptSignHash, BCryptVerifySignature, BCRYPT_ECCPRIVATE_BLOB,
    BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE,
};
use windows_core::PCWSTR;

/// Public half of the release key. The private half is never in this repository; see
/// `examples/sign_release.rs`. Replacing this value locks out every older install.
pub const RELEASE_PUBLIC_KEY: &str = "RUNTMSAAAAC7hY8lAY4NTj/dVB2GR+uRPFkY4c3Ioc/LnpDcPxU3EqS7hY4k6tctno8J8a563m+q+6PeUsJjhJ6ZIIV39v4u";

const HEADER: &str = "selabar-release-v1";

struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyKey(self.0);
        }
    }
}

fn import(kind: PCWSTR, key_b64: &str) -> Result<Key, String> {
    let blob = BASE64_STANDARD
        .decode(key_b64.trim())
        .map_err(|_| "kunci bukan base64 yang valid".to_string())?;
    let mut h = BCRYPT_KEY_HANDLE::default();
    unsafe { BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, kind, &mut h, &blob, 0) }
        .ok()
        .map_err(|e| format!("kunci tidak valid: {e}"))?;
    Ok(Key(h))
}

fn export(key: &Key, kind: PCWSTR) -> Result<String, String> {
    let mut len = 0u32;
    unsafe { BCryptExportKey(key.0, None, kind, None, &mut len, 0) }
        .ok()
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; len as usize];
    unsafe { BCryptExportKey(key.0, None, kind, Some(&mut buf), &mut len, 0) }
        .ok()
        .map_err(|e| e.to_string())?;
    Ok(BASE64_STANDARD.encode(&buf[..len as usize]))
}

/// Returns `(private, public)`, both base64.
pub fn generate_key() -> Result<(String, String), String> {
    let mut h = BCRYPT_KEY_HANDLE::default();
    unsafe { BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut h, 256, 0) }
        .ok()
        .map_err(|e| e.to_string())?;
    let key = Key(h);
    unsafe { BCryptFinalizeKeyPair(key.0, 0) }
        .ok()
        .map_err(|e| e.to_string())?;
    Ok((export(&key, BCRYPT_ECCPRIVATE_BLOB)?, export(&key, BCRYPT_ECCPUBLIC_BLOB)?))
}

pub fn public_key_of(private_b64: &str) -> Result<String, String> {
    export(&import(BCRYPT_ECCPRIVATE_BLOB, private_b64)?, BCRYPT_ECCPUBLIC_BLOB)
}

fn manifest(version: &str, file: &str, bytes: &[u8]) -> String {
    let hash: String = sha256(bytes).iter().map(|b| format!("{b:02x}")).collect();
    format!("{HEADER}\nversion={version}\nfile={file}\nsize={}\nsha256={hash}\n", bytes.len())
}

/// Builds the contents of the `.sig` file.
pub fn sign(private_b64: &str, version: &str, file: &str, bytes: &[u8]) -> Result<String, String> {
    let body = manifest(version, file, bytes);
    let key = import(BCRYPT_ECCPRIVATE_BLOB, private_b64)?;
    let mut sig = [0u8; 64];
    let mut len = 0u32;
    unsafe {
        BCryptSignHash(
            key.0,
            None,
            &sha256(body.as_bytes()),
            Some(&mut sig),
            &mut len,
            BCRYPT_FLAGS(0),
        )
    }
    .ok()
    .map_err(|e| e.to_string())?;
    Ok(format!("{body}signature={}\n", BASE64_STANDARD.encode(&sig[..len as usize])))
}

/// Accepts `bytes` only when the signed text names exactly this version, file and content.
pub fn verify(
    public_b64: &str,
    sig_file: &str,
    version: &str,
    file: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let text = sig_file.replace("\r\n", "\n");
    let (body, sig_line) = text
        .split_once("signature=")
        .ok_or_else(|| "file tanda tangan rusak".to_string())?;
    let sig = BASE64_STANDARD
        .decode(sig_line.trim())
        .map_err(|_| "file tanda tangan rusak".to_string())?;
    let key = import(BCRYPT_ECCPUBLIC_BLOB, public_b64)?;
    unsafe { BCryptVerifySignature(key.0, None, &sha256(body.as_bytes()), &sig, BCRYPT_FLAGS(0)) }
        .ok()
        .map_err(|_| "tanda tangan installer tidak asli".to_string())?;
    if body != manifest(version, file, bytes) {
        return Err("installer tidak sama dengan yang ditandatangani".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: &str = "0.4.2";
    const F: &str = "SelaBar-v0.4.2-Setup.exe";

    #[test]
    fn only_the_exact_signed_installer_is_accepted() {
        let (private, public) = generate_key().unwrap();
        assert_eq!(public_key_of(&private).unwrap(), public);
        let sig = sign(&private, V, F, b"MZ installer").unwrap();
        let check = |sig: &str, v: &str, f: &str, b: &[u8]| verify(&public, sig, v, f, b);

        assert!(check(&sig, V, F, b"MZ installer").is_ok());
        assert!(check(&sig.replace('\n', "\r\n"), V, F, b"MZ installer").is_ok());

        assert!(check(&sig, V, F, b"MZ installex").is_err(), "changed file");
        assert!(check(&sig, "0.4.3", F, b"MZ installer").is_err(), "old installer as new version");
        assert!(check(&sig, V, "Lain.exe", b"MZ installer").is_err(), "renamed file");
        let forged = sig.replace("version=0.4.2", "version=0.4.3");
        assert!(check(&forged, "0.4.3", F, b"MZ installer").is_err(), "edited text");
        let (other, _) = generate_key().unwrap();
        let by_other = sign(&other, V, F, b"MZ installer").unwrap();
        assert!(check(&by_other, V, F, b"MZ installer").is_err(), "someone else's key");
        for junk in ["", "signature=", "Not Found", "signature=AAAA"] {
            assert!(check(junk, V, F, b"MZ installer").is_err(), "{junk:?}");
        }
    }

    #[test]
    fn embedded_public_key_is_usable() {
        import(BCRYPT_ECCPUBLIC_BLOB, RELEASE_PUBLIC_KEY).expect("embedded key must import");
    }
}
