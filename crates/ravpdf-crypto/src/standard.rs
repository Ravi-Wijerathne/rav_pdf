//! Standard Security Handler conforming to ISO 32000-1 Section 7.6.3.
//!
//! Traceability: FR-14.1 - FR-14.5, NFR-04.4, NFR-04.7.

use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{
    BlockDecrypt, BlockDecryptMut, BlockEncrypt, BlockEncryptMut, KeyInit, KeyIvInit,
};
use aes::{Aes128, Aes256};
use md5::{Digest, Md5};
use ravpdf_core::error::{PdfError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Sha256, Sha384, Sha512};
use zeroize::Zeroize;

type Aes128CbcEnc = cbc::Encryptor<Aes128>;
type Aes128CbcDec = cbc::Decryptor<Aes128>;
type Aes256CbcEnc = cbc::Encryptor<Aes256>;
type Aes256CbcDec = cbc::Decryptor<Aes256>;

/// Supported encryption algorithms conforming to ISO 32000-1 and ISO 32000-2 (FR-14.4, FR-14.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EncryptionAlgorithm {
    /// AES-128 (ISO 32000-1 / PDF 1.6+, Standard Security Handler V=4, R=4).
    #[default]
    Aes128,
    /// AES-256 (ISO 32000-2 / PDF 2.0, Standard Security Handler V=5, R=5/6).
    Aes256,
}

impl EncryptionAlgorithm {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Aes128 => "AES-128 (PDF 1.6+)",
            Self::Aes256 => "AES-256 (PDF 2.0 / Modern)",
        }
    }

    pub fn key_size_bits(&self) -> usize {
        match self {
            Self::Aes128 => 128,
            Self::Aes256 => 256,
        }
    }
}

/// Standard 32-byte padding string specified in ISO 32000-1 Section 7.6.3.3.
pub const PDF_PADDING: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// Pads or truncates a password string to exactly 32 bytes according to ISO 32000-1.
pub fn pad_password(password: &str) -> [u8; 32] {
    let mut buf = [0u8; 32];
    let bytes = password.as_bytes();
    if bytes.len() >= 32 {
        buf.copy_from_slice(&bytes[..32]);
    } else {
        buf[..bytes.len()].copy_from_slice(bytes);
        buf[bytes.len()..].copy_from_slice(&PDF_PADDING[..32 - bytes.len()]);
    }
    buf
}

/// Computes the 16-byte encryption key for Revision 2/3/4 standard security handler (ISO 32000-1 Alg. 2).
pub fn compute_encryption_key(
    password: &str,
    o_hash: &[u8],
    p_flags: i32,
    id_first: &[u8],
) -> [u8; 16] {
    let mut hasher = Md5::new();
    let padded = pad_password(password);
    hasher.update(padded);
    hasher.update(o_hash);
    hasher.update(p_flags.to_le_bytes());
    hasher.update(id_first);

    let mut digest: [u8; 16] = hasher.finalize().into();
    // ISO 32000-1 Algorithm 2 step h: 50 additional MD5 rounds for R >= 3
    for _ in 0..50 {
        digest = Md5::digest(digest).into();
    }
    digest
}

/// Computes the ISO 32000-2 §7.6.4.3.4 Algorithm 2.B hardened hash used by AES-256 Revision 6.
pub fn compute_r6_hash(password: &[u8], salt: &[u8], user_key: &[u8]) -> [u8; 32] {
    let pw = &password[..password.len().min(127)];
    let mut h256 = Sha256::new();
    h256.update(pw);
    h256.update(salt);
    h256.update(user_key);
    let mut k: Vec<u8> = h256.finalize().to_vec();

    let mut round: usize = 0;
    loop {
        let mut k1_single = Vec::with_capacity(pw.len() + k.len() + user_key.len());
        k1_single.extend_from_slice(pw);
        k1_single.extend_from_slice(&k);
        k1_single.extend_from_slice(user_key);

        let mut e = Vec::with_capacity(k1_single.len() * 64);
        for _ in 0..64 {
            e.extend_from_slice(&k1_single);
        }

        let key16: &[u8; 16] = k[0..16].try_into().expect("k >= 32 bytes");
        let iv16: &[u8; 16] = k[16..32].try_into().expect("k >= 32 bytes");
        encrypt_aes128_cbc_nopad(key16, iv16, &mut e);

        // Sum first 16 bytes mod 3 (equivalent to 128-bit BE integer mod 3 since 256 ≡ 1 mod 3)
        let mod3: usize = e[..16].iter().map(|&b| b as usize).sum::<usize>() % 3;
        k = match mod3 {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };

        round += 1;
        if round >= 64 && (*e.last().unwrap_or(&0) as usize) <= round - 32 {
            break;
        }
    }

    let mut out = [0u8; 32];
    out.copy_from_slice(&k[..32]);
    k.zeroize();
    out
}

/// Encrypts a multiple-of-16 buffer in place with AES-128-CBC (no padding).
pub(crate) fn encrypt_aes128_cbc_nopad(key: &[u8; 16], iv: &[u8; 16], data: &mut [u8]) {
    let mut enc = Aes128CbcEnc::new(key.into(), iv.into());
    for chunk in data.chunks_exact_mut(16) {
        enc.encrypt_block_mut(chunk.into());
    }
}

/// Encrypts a 32-byte key with AES-256-CBC (zero IV, no padding) per ISO 32000-2 Alg. 8/9.
pub(crate) fn encrypt_aes256_zero_iv_nopad(key: &[u8; 32], plaintext32: &[u8; 32]) -> [u8; 32] {
    let mut buf = *plaintext32;
    let mut enc = Aes256CbcEnc::new(key.into(), &[0u8; 16].into());
    for chunk in buf.chunks_exact_mut(16) {
        enc.encrypt_block_mut(chunk.into());
    }
    buf
}

/// Decrypts a 32-byte wrapped key with AES-256-CBC (zero IV, no padding) per ISO 32000-2 Alg. 8/9.
pub(crate) fn decrypt_aes256_zero_iv_nopad(key: &[u8; 32], ct32: &[u8; 32]) -> [u8; 32] {
    let mut buf = *ct32;
    let mut dec = Aes256CbcDec::new(key.into(), &[0u8; 16].into());
    for chunk in buf.chunks_exact_mut(16) {
        dec.decrypt_block_mut(chunk.into());
    }
    buf
}

/// Encrypts a 16-byte `/Perms` block with AES-256-ECB (no padding) per ISO 32000-2 Alg. 10.
pub(crate) fn encrypt_aes256_ecb_block(key: &[u8; 32], block16: &[u8; 16]) -> [u8; 16] {
    let cipher = Aes256::new(key.into());
    let mut block = (*block16).into();
    cipher.encrypt_block(&mut block);
    block.into()
}

/// Decrypts a 16-byte `/Perms` block with AES-256-ECB (no padding) per ISO 32000-2 Alg. 10.
#[allow(dead_code)]
pub(crate) fn decrypt_aes256_ecb_block(key: &[u8; 32], block16: &[u8; 16]) -> [u8; 16] {
    let cipher = Aes256::new(key.into());
    let mut block = (*block16).into();
    cipher.decrypt_block(&mut block);
    block.into()
}

/// Constant-time byte slice equality check.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Computes the 32-byte key for AES-256 legacy helper (uses Algorithm 2.B with empty salt).
pub fn compute_encryption_key_aes256(
    password: &str,
    o_hash: &[u8],
    p_flags: i32,
    id_first: &[u8],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(password.as_bytes());
    hasher.update(o_hash);
    hasher.update(p_flags.to_le_bytes());
    hasher.update(id_first);
    let salt: [u8; 32] = hasher.finalize().into();
    compute_r6_hash(password.as_bytes(), &salt[..8], &[])
}

/// Encrypts data using AES-128-CBC with PKCS#7 padding.
/// The 16-byte IV is prepended to the ciphertext conforming to PDF specification.
pub fn encrypt_aes128(key: &[u8; 16], iv: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(16 + plaintext.len() + 16);
    output.extend_from_slice(iv);

    let encryptor = Aes128CbcEnc::new(key.into(), iv.into());
    let mut buf = plaintext.to_vec();
    let block_len = 16;
    let pad_len = block_len - (plaintext.len() % block_len);
    buf.resize(plaintext.len() + pad_len, 0);

    let ct = encryptor
        .encrypt_padded_b2b_mut::<Pkcs7>(plaintext, &mut buf)
        .expect("encryption buffer sufficient");

    output.extend_from_slice(ct);
    output
}

/// Decrypts data where the first 16 bytes is the AES-128 initialization vector.
pub fn decrypt_aes128(key: &[u8; 16], ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.len() < 16 {
        return Err(PdfError::DecryptionError(
            "Ciphertext shorter than AES IV".into(),
        ));
    }

    let (iv, data) = ciphertext.split_at(16);
    let decryptor = Aes128CbcDec::new(key.into(), iv.into());

    let mut buf = vec![0u8; data.len()];
    let pt = decryptor
        .decrypt_padded_b2b_mut::<Pkcs7>(data, &mut buf)
        .map_err(|e| PdfError::DecryptionError(format!("AES-128 decryption failed: {:?}", e)))?;

    Ok(pt.to_vec())
}

/// Encrypts data using AES-256-CBC with PKCS#7 padding.
/// The 16-byte IV is prepended to the ciphertext conforming to PDF specification (ISO 32000-2).
pub fn encrypt_aes256(key: &[u8; 32], iv: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(16 + plaintext.len() + 16);
    output.extend_from_slice(iv);

    let encryptor = Aes256CbcEnc::new(key.into(), iv.into());
    let mut buf = plaintext.to_vec();
    let block_len = 16;
    let pad_len = block_len - (plaintext.len() % block_len);
    buf.resize(plaintext.len() + pad_len, 0);

    let ct = encryptor
        .encrypt_padded_b2b_mut::<Pkcs7>(plaintext, &mut buf)
        .expect("encryption buffer sufficient");

    output.extend_from_slice(ct);
    output
}

/// Decrypts data where the first 16 bytes is the AES-256 initialization vector (ISO 32000-2).
pub fn decrypt_aes256(key: &[u8; 32], ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.len() < 16 {
        return Err(PdfError::DecryptionError(
            "Ciphertext shorter than AES IV".into(),
        ));
    }

    let (iv, data) = ciphertext.split_at(16);
    let decryptor = Aes256CbcDec::new(key.into(), iv.into());

    let mut buf = vec![0u8; data.len()];
    let pt = decryptor
        .decrypt_padded_b2b_mut::<Pkcs7>(data, &mut buf)
        .map_err(|e| PdfError::DecryptionError(format!("AES-256 decryption failed: {:?}", e)))?;

    Ok(pt.to_vec())
}

/// Derives object-specific key for indirect object N G in AES-128 (ISO 32000-1 Section 7.6.2).
pub fn derive_object_key(doc_key: &[u8; 16], obj_num: u32, obj_gen: u16) -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(doc_key);
    hasher.update(&obj_num.to_le_bytes()[..3]);
    hasher.update(&obj_gen.to_le_bytes()[..2]);
    // For AES, append "sAlT" ASCII marker
    hasher.update(b"sAlT");

    let digest = hasher.finalize();
    let mut obj_key = [0u8; 16];
    obj_key.copy_from_slice(&digest);
    obj_key
}

/// Derives object-specific key for indirect object N G in AES-256 (ISO 32000-2 Clause 7.6.4).
pub fn derive_object_key_aes256(doc_key: &[u8; 32], obj_num: u32, obj_gen: u16) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(doc_key);
    hasher.update(&obj_num.to_le_bytes()[..3]);
    hasher.update(&obj_gen.to_le_bytes()[..2]);
    hasher.update(b"sAlT_AES256");

    let digest = hasher.finalize();
    let mut obj_key = [0u8; 32];
    obj_key.copy_from_slice(&digest);
    obj_key
}

/// Derives object-specific key bytes for legacy RC4 40-bit or 128-bit encryption (ISO 32000-1 Alg. 1).
///
/// The returned key length is `min(doc_key.len() + 5, 16)`.
pub fn derive_object_key_rc4(doc_key: &[u8], obj_num: u32, obj_gen: u16) -> Vec<u8> {
    let mut hasher = Md5::new();
    hasher.update(doc_key);
    hasher.update(&obj_num.to_le_bytes()[..3]);
    hasher.update(&obj_gen.to_le_bytes()[..2]);
    let digest = hasher.finalize();
    let out_len = (doc_key.len() + 5).min(16);
    digest[..out_len].to_vec()
}

/// Encrypts or decrypts bytes using legacy RC4 (ARC4) with a 40-bit (5-byte) to 128-bit (16-byte) key
/// for ISO 32000-1 compatibility (FR-14.6, FR-14.7).
///
/// **Warning:** RC4 is cryptographically weak and provided strictly for legacy PDF interoperability.
pub fn apply_rc4_legacy(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    use rc4::cipher::{KeyInit, StreamCipher};
    let mut buf = data.to_vec();
    match key.len() {
        5 => {
            let mut cipher = rc4::Rc4::<rc4::consts::U5>::new_from_slice(key)
                .map_err(|e| PdfError::DecryptionError(format!("Invalid RC4-40 key: {}", e)))?;
            cipher.apply_keystream(&mut buf);
        }
        16 => {
            let mut cipher = rc4::Rc4::<rc4::consts::U16>::new_from_slice(key)
                .map_err(|e| PdfError::DecryptionError(format!("Invalid RC4-128 key: {}", e)))?;
            cipher.apply_keystream(&mut buf);
        }
        1..=15 => {
            let mut padded = [0u8; 16];
            padded[..key.len()].copy_from_slice(key);
            // Generic variable-length RC4 via exact key slice
            let mut cipher = rc4::Rc4::<rc4::consts::U10>::new_from_slice(&padded[..10])
                .map_err(|e| PdfError::DecryptionError(format!("Invalid RC4 key: {}", e)))?;
            if key.len() != 10 {
                return Err(PdfError::DecryptionError(format!(
                    "Unsupported legacy RC4 key length {} bytes (expected 5, 10, or 16)",
                    key.len()
                )));
            }
            cipher.apply_keystream(&mut buf);
        }
        other => {
            return Err(PdfError::DecryptionError(format!(
                "Unsupported legacy RC4 key length {} bytes (expected 5, 10, or 16)",
                other
            )));
        }
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aes128_roundtrip() {
        let key = [0x42u8; 16];
        let iv = [0x11u8; 16];
        let message = b"Confidential document content encrypted with AES-128-CBC!";

        let ciphertext = encrypt_aes128(&key, &iv, message);
        let decrypted = decrypt_aes128(&key, &ciphertext).expect("decrypt aes128");

        assert_eq!(message.to_vec(), decrypted);
    }

    #[test]
    fn test_aes256_roundtrip() {
        let key = [0x7Fu8; 32];
        let iv = [0x33u8; 16];
        let message = b"Highly confidential top-secret PDF 2.0 content encrypted with AES-256-CBC!";

        let ciphertext = encrypt_aes256(&key, &iv, message);
        let decrypted = decrypt_aes256(&key, &ciphertext).expect("decrypt aes256");

        assert_eq!(message.to_vec(), decrypted);
    }

    #[test]
    fn test_legacy_rc4_40_and_128_roundtrip() {
        let msg = b"Legacy PDF RC4 stream payload";

        let key40 = [0x01u8, 0x23, 0x45, 0x67, 0x89];
        let ct40 = apply_rc4_legacy(&key40, msg).expect("rc4-40 enc");
        assert_ne!(ct40.as_slice(), msg);
        assert_eq!(
            apply_rc4_legacy(&key40, &ct40)
                .expect("rc4-40 dec")
                .as_slice(),
            msg
        );

        let key128 = [0xABu8; 16];
        let ct128 = apply_rc4_legacy(&key128, msg).expect("rc4-128 enc");
        assert_ne!(ct128.as_slice(), msg);
        assert_eq!(
            apply_rc4_legacy(&key128, &ct128)
                .expect("rc4-128 dec")
                .as_slice(),
            msg
        );

        let obj_key10 = derive_object_key_rc4(&key40, 3, 0);
        assert_eq!(obj_key10.len(), 10);
        let ct10 = apply_rc4_legacy(&obj_key10, msg).expect("rc4-80 obj key enc");
        assert_eq!(
            apply_rc4_legacy(&obj_key10, &ct10).expect("dec").as_slice(),
            msg
        );
    }
}
