//! The credential the app generates for `relate serve`: random bytes from the
//! operating system, written as base64url. No crate: `/dev/urandom` on Unix,
//! `BCryptGenRandom` with the system's preferred generator on Windows.

use crate::settings::SecretValue;

/// How many random bytes a credential holds: 256 bits.
const CREDENTIAL_BYTES: usize = 32;

/// A new credential: 32 random bytes from the operating system, as base64url
/// with no padding (43 characters). Panics only when the operating system
/// gives no random bytes, which leaves no safe credential to make.
pub fn generate_credential() -> SecretValue {
    let mut bytes = [0u8; CREDENTIAL_BYTES];
    fill_random(&mut bytes).expect("the operating system gives random bytes");
    let text = base64url(&bytes);
    bytes.fill(0);
    SecretValue::new(text)
}

/// `bytes` as base64url (RFC 4648, section 5) with no padding: only
/// `A–Z a–z 0–9 - _`, so it is safe in `USER:PASSWORD` and in a URL.
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let sextets = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for sextet in &sextets[..chunk.len() + 1] {
            out.push(char::from(ALPHABET[*sextet as usize]));
        }
    }
    out
}

#[cfg(unix)]
fn fill_random(bytes: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(bytes)
}

#[cfg(windows)]
fn fill_random(bytes: &mut [u8]) -> std::io::Result<()> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    // SAFETY: the buffer is valid for its length; no algorithm handle is
    // needed with the system's preferred generator.
    let status = unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_ok() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "BCryptGenRandom failed with status {:#x}",
            status.0
        )))
    }
}

#[cfg(not(any(unix, windows)))]
fn fill_random(_bytes: &mut [u8]) -> std::io::Result<()> {
    Err(std::io::Error::other("no random source on this platform"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_matches_the_rfc_vectors_without_padding() {
        // RFC 4648, section 10, with the padding left off.
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(b"fooba"), "Zm9vYmE");
        assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
        // The two characters that differ from standard base64.
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn credentials_are_43_url_safe_characters_and_differ() {
        let one = generate_credential();
        let two = generate_credential();
        assert_eq!(one.expose().len(), 43);
        assert!(
            one.expose()
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert_ne!(one, two);
    }
}
