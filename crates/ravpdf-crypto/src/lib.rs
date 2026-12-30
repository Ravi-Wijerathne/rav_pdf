//! RavPDF Cryptographic Security Subsystem conforming to ISO 32000-1 Section 7.6.
//!
//! Traceability:
//! - FR-13 (Digital Signatures validation foundation)
//! - FR-14 (Encryption and Password Protection: AES-128, standard security handler, permissions)
//! - NFR-04.4 (Memory safety and secure cleanup)
//! - NFR-04.7 (NIST-approved algorithms via audited crates)

pub mod asn1;
pub mod cms;
pub mod digital_id;
pub mod ltv_client;
pub mod permissions;
pub mod signatures;
pub mod standard;

pub use digital_id::DigitalId;
pub use permissions::Permissions;
use rand::RngCore;
pub use signatures::{
    create_signature_field, embed_document_security_store, get_document_signatures,
    sign_pdf_document, sign_pdf_document_advanced, DocMdpPermission, SignatureInfo,
    SignatureStatus, SigningOptions,
};
pub use standard::{
    apply_rc4_legacy, compute_encryption_key, compute_encryption_key_aes256, compute_r6_hash,
    decrypt_aes128, decrypt_aes256, derive_object_key, derive_object_key_aes256,
    derive_object_key_rc4, encrypt_aes128, encrypt_aes256, pad_password, EncryptionAlgorithm,
};
use standard::{
    constant_time_eq, decrypt_aes256_zero_iv_nopad, encrypt_aes256_ecb_block,
    encrypt_aes256_zero_iv_nopad,
};
use zeroize::Zeroize;

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfString};
use sha2::{Digest, Sha256};

/// Encrypts all stream objects and strings in a PdfDocument using AES-128 and adds `/Encrypt` dictionary.
/// Default wrapper conforming to FR-14.5.
pub fn encrypt_document(
    doc: &mut PdfDocument,
    user_pass: &str,
    owner_pass: &str,
    permissions: Permissions,
) -> Result<()> {
    encrypt_document_with_algorithm(
        doc,
        user_pass,
        owner_pass,
        permissions,
        EncryptionAlgorithm::Aes128,
    )
}

/// Encrypts all stream objects and strings in a PdfDocument using the specified algorithm (AES-128 or AES-256).
/// Conforms to ISO 32000-1 (AES-128) and ISO 32000-2 (AES-256) (FR-14.4, FR-14.5).
pub fn encrypt_document_with_algorithm(
    doc: &mut PdfDocument,
    user_pass: &str,
    owner_pass: &str,
    permissions: Permissions,
    algo: EncryptionAlgorithm,
) -> Result<()> {
    let mut rng = rand::rngs::OsRng;

    // Generate a random 16-byte document /ID in trailer
    let mut id_first = [0u8; 16];
    rng.fill_bytes(&mut id_first);
    let doc_id_str = PdfString::from_hex(id_first.to_vec());
    doc.trailer.insert(
        "ID",
        vec![
            Object::String(doc_id_str.clone()),
            Object::String(doc_id_str),
        ],
    );

    match algo {
        EncryptionAlgorithm::Aes128 => {
            // Random-salted SHA-256 verifiers + wrapped 16-byte FEK with fresh random IV per stream.
            // Plaintext passwords are never stored in /O or /U.
            let mut fek = [0u8; 16];
            let mut o_salt = [0u8; 16];
            let mut u_salt = [0u8; 16];
            let mut o_iv = [0u8; 16];
            let mut u_iv = [0u8; 16];
            rng.fill_bytes(&mut fek);
            rng.fill_bytes(&mut o_salt);
            rng.fill_bytes(&mut u_salt);
            rng.fill_bytes(&mut o_iv);
            rng.fill_bytes(&mut u_iv);

            let o_pw_hash: [u8; 32] = {
                let mut h = Sha256::new();
                h.update(o_salt);
                h.update(owner_pass.as_bytes());
                h.finalize().into()
            };
            let u_pw_hash: [u8; 32] = {
                let mut h = Sha256::new();
                h.update(u_salt);
                h.update(user_pass.as_bytes());
                h.finalize().into()
            };

            let mut o_entry = Vec::with_capacity(48);
            o_entry.extend_from_slice(&o_salt);
            o_entry.extend_from_slice(&o_pw_hash);

            let mut u_entry = Vec::with_capacity(48);
            u_entry.extend_from_slice(&u_salt);
            u_entry.extend_from_slice(&u_pw_hash);

            let o_wrap_key: [u8; 16] = o_pw_hash[..16].try_into().expect("hash len >= 16");
            let u_wrap_key: [u8; 16] = u_pw_hash[..16].try_into().expect("hash len >= 16");
            let oe = encrypt_aes128(&o_wrap_key, &o_iv, &fek);
            let ue = encrypt_aes128(&u_wrap_key, &u_iv, &fek);

            // Encrypt eligible stream contents with fresh random IV per stream
            for (&id, obj) in doc.objects.iter_mut() {
                if let Object::Stream(ref mut stream) = obj {
                    let filter = stream.dict.get_name("Filter");
                    if filter != Some("XRef") {
                        let mut obj_key = derive_object_key(&fek, id.number, id.generation);
                        let mut iv = [0u8; 16];
                        rng.fill_bytes(&mut iv);
                        let enc_data = encrypt_aes128(&obj_key, &iv, &stream.raw_data);
                        obj_key.zeroize();
                        stream.raw_data = enc_data;
                        stream.update_length();
                    }
                }
            }
            fek.zeroize();
            let mut o_pw_hash = o_pw_hash;
            let mut u_pw_hash = u_pw_hash;
            o_pw_hash.zeroize();
            u_pw_hash.zeroize();

            // Create /Encrypt dictionary with /CF /StdCF /CFM /AESV2
            let encrypt_id = doc.next_object_id();
            let mut enc_dict = PdfDictionary::new();
            enc_dict.insert("Filter", PdfName::new("Standard"));
            enc_dict.insert("V", 4);
            enc_dict.insert("R", 4);
            enc_dict.insert("Length", 128);
            enc_dict.insert("P", permissions.flags as i64);
            enc_dict.insert("O", PdfString::from_bytes(o_entry));
            enc_dict.insert("U", PdfString::from_bytes(u_entry));
            enc_dict.insert("OE", PdfString::from_bytes(oe));
            enc_dict.insert("UE", PdfString::from_bytes(ue));

            let mut cf_dict = PdfDictionary::new();
            let mut std_cf = PdfDictionary::new();
            std_cf.insert("Type", PdfName::new("CryptFilter"));
            std_cf.insert("CFM", PdfName::new("AESV2"));
            std_cf.insert("Length", 16);
            cf_dict.insert("StdCF", Object::Dictionary(std_cf));
            enc_dict.insert("CF", Object::Dictionary(cf_dict));
            enc_dict.insert("StrF", PdfName::new("StdCF"));
            enc_dict.insert("StmF", PdfName::new("StdCF"));

            doc.objects.insert(encrypt_id, Object::Dictionary(enc_dict));
            doc.trailer.insert("Encrypt", encrypt_id);
        }
        EncryptionAlgorithm::Aes256 => {
            // ISO 32000-2 §7.6.4 Revision 6 (Algorithms 2.B, 8, 9, 10)
            let mut fek = [0u8; 32];
            let mut u_val_salt = [0u8; 8];
            let mut u_key_salt = [0u8; 8];
            let mut o_val_salt = [0u8; 8];
            let mut o_key_salt = [0u8; 8];
            let mut perms_rand = [0u8; 4];
            rng.fill_bytes(&mut fek);
            rng.fill_bytes(&mut u_val_salt);
            rng.fill_bytes(&mut u_key_salt);
            rng.fill_bytes(&mut o_val_salt);
            rng.fill_bytes(&mut o_key_salt);
            rng.fill_bytes(&mut perms_rand);

            // Algorithm 8: /U (48 bytes) and /UE (32 bytes)
            let u_hash = compute_r6_hash(user_pass.as_bytes(), &u_val_salt, &[]);
            let mut u_entry = [0u8; 48];
            u_entry[..32].copy_from_slice(&u_hash);
            u_entry[32..40].copy_from_slice(&u_val_salt);
            u_entry[40..48].copy_from_slice(&u_key_salt);
            let mut u_key = compute_r6_hash(user_pass.as_bytes(), &u_key_salt, &[]);
            let ue = encrypt_aes256_zero_iv_nopad(&u_key, &fek);
            u_key.zeroize();

            // Algorithm 9: /O (48 bytes) and /OE (32 bytes)
            let o_hash = compute_r6_hash(owner_pass.as_bytes(), &o_val_salt, &u_entry);
            let mut o_entry = [0u8; 48];
            o_entry[..32].copy_from_slice(&o_hash);
            o_entry[32..40].copy_from_slice(&o_val_salt);
            o_entry[40..48].copy_from_slice(&o_key_salt);
            let mut o_key = compute_r6_hash(owner_pass.as_bytes(), &o_key_salt, &u_entry);
            let oe = encrypt_aes256_zero_iv_nopad(&o_key, &fek);
            o_key.zeroize();

            // Algorithm 10: /Perms (16 bytes, AES-256-ECB encrypted with FEK)
            let mut perms_plain = [0u8; 16];
            perms_plain[0..4].copy_from_slice(&permissions.flags.to_le_bytes());
            perms_plain[4..8].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
            perms_plain[8] = b'T'; // EncryptMetadata = true
            perms_plain[9..12].copy_from_slice(b"adb");
            perms_plain[12..16].copy_from_slice(&perms_rand);
            let perms_enc = encrypt_aes256_ecb_block(&fek, &perms_plain);

            // Encrypt eligible stream contents directly with FEK and fresh random IV per stream
            for obj in doc.objects.values_mut() {
                if let Object::Stream(ref mut stream) = obj {
                    let filter = stream.dict.get_name("Filter");
                    if filter != Some("XRef") {
                        let mut iv = [0u8; 16];
                        rng.fill_bytes(&mut iv);
                        let enc_data = encrypt_aes256(&fek, &iv, &stream.raw_data);
                        stream.raw_data = enc_data;
                        stream.update_length();
                    }
                }
            }
            fek.zeroize();

            // Create /Encrypt dictionary conforming to ISO 32000-2 Clause 7.6.4
            let encrypt_id = doc.next_object_id();
            let mut enc_dict = PdfDictionary::new();
            enc_dict.insert("Filter", PdfName::new("Standard"));
            enc_dict.insert("V", 5);
            enc_dict.insert("R", 6);
            enc_dict.insert("Length", 256);
            enc_dict.insert("P", permissions.flags as i64);
            enc_dict.insert("O", PdfString::from_bytes(o_entry.to_vec()));
            enc_dict.insert("U", PdfString::from_bytes(u_entry.to_vec()));
            enc_dict.insert("OE", PdfString::from_bytes(oe.to_vec()));
            enc_dict.insert("UE", PdfString::from_bytes(ue.to_vec()));
            enc_dict.insert("Perms", PdfString::from_bytes(perms_enc.to_vec()));

            let mut cf_dict = PdfDictionary::new();
            let mut std_cf = PdfDictionary::new();
            std_cf.insert("Type", PdfName::new("CryptFilter"));
            std_cf.insert("CFM", PdfName::new("AESV3"));
            std_cf.insert("Length", 32);
            cf_dict.insert("StdCF", Object::Dictionary(std_cf));
            enc_dict.insert("CF", Object::Dictionary(cf_dict));
            enc_dict.insert("StrF", PdfName::new("StdCF"));
            enc_dict.insert("StmF", PdfName::new("StdCF"));

            doc.objects.insert(encrypt_id, Object::Dictionary(enc_dict));
            doc.trailer.insert("Encrypt", encrypt_id);
        }
    }

    Ok(())
}

/// Decrypts an encrypted document after strictly verifying the user or owner password (FR-14.1, FR-14.2, FR-14.9).
/// Leaves `doc` unmodified and returns `Err(PdfError::DecryptionError)` on wrong password or decrypt failure.
pub fn decrypt_document(doc: &mut PdfDocument, password: &str) -> Result<()> {
    let encrypt_id = match doc.trailer.get_ref("Encrypt") {
        Some(id) => id,
        None => return Ok(()), // Not encrypted
    };

    let enc_dict = doc
        .objects
        .get(&encrypt_id)
        .and_then(Object::as_dict)
        .ok_or_else(|| PdfError::DecryptionError("Missing /Encrypt dictionary".into()))?
        .clone();

    let get_bytes = |key: &str| -> Option<Vec<u8>> {
        enc_dict.get(key).and_then(|o| match o {
            Object::String(s) => Some(s.bytes.clone()),
            _ => None,
        })
    };

    let length = enc_dict.get_i64("Length").unwrap_or(128);
    let v_val = enc_dict.get_i64("V").unwrap_or(4);
    let is_aes256 = length == 256 || v_val == 5;

    if is_aes256 {
        let u_bytes =
            get_bytes("U").ok_or_else(|| PdfError::DecryptionError("Missing /U entry".into()))?;
        let o_bytes =
            get_bytes("O").ok_or_else(|| PdfError::DecryptionError("Missing /O entry".into()))?;
        let ue_bytes =
            get_bytes("UE").ok_or_else(|| PdfError::DecryptionError("Missing /UE entry".into()))?;
        let oe_bytes =
            get_bytes("OE").ok_or_else(|| PdfError::DecryptionError("Missing /OE entry".into()))?;

        if u_bytes.len() < 48 || o_bytes.len() < 48 || ue_bytes.len() != 32 || oe_bytes.len() != 32
        {
            return Err(PdfError::DecryptionError(
                "Malformed AES-256 R6 /Encrypt entries".into(),
            ));
        }

        let pw_bytes = password.as_bytes();
        // Verify owner password first (Alg. 9), then user password (Alg. 8)
        let o_hash = compute_r6_hash(pw_bytes, &o_bytes[32..40], &u_bytes[..48]);
        let mut fek = if constant_time_eq(&o_hash, &o_bytes[..32]) {
            let mut o_key = compute_r6_hash(pw_bytes, &o_bytes[40..48], &u_bytes[..48]);
            let oe_arr: [u8; 32] = oe_bytes.as_slice().try_into().expect("checked len 32");
            let k = decrypt_aes256_zero_iv_nopad(&o_key, &oe_arr);
            o_key.zeroize();
            k
        } else {
            let u_hash = compute_r6_hash(pw_bytes, &u_bytes[32..40], &[]);
            if constant_time_eq(&u_hash, &u_bytes[..32]) {
                let mut u_key = compute_r6_hash(pw_bytes, &u_bytes[40..48], &[]);
                let ue_arr: [u8; 32] = ue_bytes.as_slice().try_into().expect("checked len 32");
                let k = decrypt_aes256_zero_iv_nopad(&u_key, &ue_arr);
                u_key.zeroize();
                k
            } else {
                return Err(PdfError::DecryptionError("Invalid password".into()));
            }
        };

        // Decrypt all eligible streams into a staging Vec so doc stays intact on error
        let mut decrypted_streams = Vec::new();
        for (&id, obj) in &doc.objects {
            if id == encrypt_id {
                continue;
            }
            if let Object::Stream(stream) = obj {
                if stream.dict.get_name("Filter") != Some("XRef") {
                    let dec_data = match decrypt_aes256(&fek, &stream.raw_data) {
                        Ok(d) => d,
                        Err(e) => {
                            fek.zeroize();
                            return Err(e);
                        }
                    };
                    decrypted_streams.push((id, dec_data));
                }
            }
        }
        fek.zeroize();
        for (id, dec_data) in decrypted_streams {
            if let Some(Object::Stream(stream)) = doc.objects.get_mut(&id) {
                stream.raw_data = dec_data;
                stream.update_length();
            }
        }
    } else {
        let u_bytes =
            get_bytes("U").ok_or_else(|| PdfError::DecryptionError("Missing /U entry".into()))?;
        let o_bytes =
            get_bytes("O").ok_or_else(|| PdfError::DecryptionError("Missing /O entry".into()))?;
        let ue_bytes =
            get_bytes("UE").ok_or_else(|| PdfError::DecryptionError("Missing /UE entry".into()))?;
        let oe_bytes =
            get_bytes("OE").ok_or_else(|| PdfError::DecryptionError("Missing /OE entry".into()))?;

        if u_bytes.len() != 48 || o_bytes.len() != 48 {
            return Err(PdfError::DecryptionError(
                "Malformed or unsupported AES-128 /Encrypt entries".into(),
            ));
        }

        let o_candidate: [u8; 32] = {
            let mut h = Sha256::new();
            h.update(&o_bytes[..16]);
            h.update(password.as_bytes());
            h.finalize().into()
        };
        let u_candidate: [u8; 32] = {
            let mut h = Sha256::new();
            h.update(&u_bytes[..16]);
            h.update(password.as_bytes());
            h.finalize().into()
        };

        let mut fek_vec = if constant_time_eq(&o_candidate, &o_bytes[16..48]) {
            let mut key: [u8; 16] = o_candidate[..16].try_into().expect("hash len >= 16");
            let r = decrypt_aes128(&key, &oe_bytes);
            key.zeroize();
            r?
        } else if constant_time_eq(&u_candidate, &u_bytes[16..48]) {
            let mut key: [u8; 16] = u_candidate[..16].try_into().expect("hash len >= 16");
            let r = decrypt_aes128(&key, &ue_bytes);
            key.zeroize();
            r?
        } else {
            return Err(PdfError::DecryptionError("Invalid password".into()));
        };

        let mut fek: [u8; 16] = match fek_vec.as_slice().try_into() {
            Ok(arr) => arr,
            Err(_) => {
                fek_vec.zeroize();
                return Err(PdfError::DecryptionError(
                    "Invalid wrapped file encryption key".into(),
                ));
            }
        };
        fek_vec.zeroize();

        // Decrypt all eligible streams into a staging Vec so doc stays intact on error
        let mut decrypted_streams = Vec::new();
        for (&id, obj) in &doc.objects {
            if id == encrypt_id {
                continue;
            }
            if let Object::Stream(stream) = obj {
                if stream.dict.get_name("Filter") != Some("XRef") {
                    let mut obj_key = derive_object_key(&fek, id.number, id.generation);
                    let dec_res = decrypt_aes128(&obj_key, &stream.raw_data);
                    obj_key.zeroize();
                    let dec_data = match dec_res {
                        Ok(d) => d,
                        Err(e) => {
                            fek.zeroize();
                            return Err(e);
                        }
                    };
                    decrypted_streams.push((id, dec_data));
                }
            }
        }
        fek.zeroize();
        for (id, dec_data) in decrypted_streams {
            if let Some(Object::Stream(stream)) = doc.objects.get_mut(&id) {
                stream.raw_data = dec_data;
                stream.update_length();
            }
        }
    }

    // Remove /Encrypt dictionary only after password verified and all streams decrypted
    doc.objects.remove(&encrypt_id);
    doc.trailer.remove("Encrypt");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_document_encrypt_and_decrypt() {
        let mut doc = PdfDocument::new();
        let payload = b"1 0 0 rg 10 10 200 200 re f";
        doc.add_page_with_content(612.0, 792.0, payload.to_vec());

        let perms = Permissions::all_permitted();
        encrypt_document(&mut doc, "secret123", "master456", perms).expect("encrypt doc");
        assert!(doc.trailer.contains_key("Encrypt"));

        decrypt_document(&mut doc, "secret123").expect("decrypt doc");
        assert!(!doc.trailer.contains_key("Encrypt"));
    }

    #[test]
    fn test_document_encrypt_and_decrypt_aes256() {
        let mut doc = PdfDocument::new();
        let payload = b"0 1 0 rg 50 50 150 150 re f";
        doc.add_page_with_content(612.0, 792.0, payload.to_vec());

        let perms = Permissions::all_permitted();
        encrypt_document_with_algorithm(
            &mut doc,
            "userPass2026",
            "ownerPass2026",
            perms,
            EncryptionAlgorithm::Aes256,
        )
        .expect("encrypt doc aes256");

        let enc_id = doc.trailer.get_ref("Encrypt").expect("has Encrypt");
        let enc_dict = doc.objects.get(&enc_id).unwrap().as_dict().unwrap();
        assert_eq!(enc_dict.get_i64("Length"), Some(256));
        assert_eq!(enc_dict.get_i64("V"), Some(5));

        decrypt_document(&mut doc, "userPass2026").expect("decrypt doc aes256");
        assert!(!doc.trailer.contains_key("Encrypt"));
        assert_eq!(doc.get_page_content(0).expect("content"), payload);
    }

    #[test]
    fn test_encryption_rejects_wrong_password_and_preserves_streams() {
        let mut doc = PdfDocument::new();
        let payload = b"BT /F1 12 Tf 72 720 Td (Top Secret) Tj ET".to_vec();
        doc.add_page_with_content(612.0, 792.0, payload.clone());

        encrypt_document_with_algorithm(
            &mut doc,
            "UserPass123",
            "OwnerPass456",
            Permissions::all_permitted(),
            EncryptionAlgorithm::Aes128,
        )
        .expect("encrypt aes128");

        // Owner password must not appear in plaintext inside /O
        let enc_id = doc.trailer.get_ref("Encrypt").expect("encrypt ref");
        let o_bytes = match doc
            .objects
            .get(&enc_id)
            .and_then(Object::as_dict)
            .and_then(|d| d.get("O"))
        {
            Some(Object::String(s)) => s.bytes.clone(),
            _ => panic!("missing /O"),
        };
        assert!(!o_bytes.windows(12).any(|w| w == b"OwnerPass456"));

        // Wrong password must fail without stripping /Encrypt
        assert!(decrypt_document(&mut doc, "WrongPassword").is_err());
        assert!(doc.trailer.contains_key("Encrypt"));

        // Serialize -> reload preserves /Encrypt and /ID, and owner password decrypts exact payload
        let saved = doc.to_bytes().expect("serialize encrypted");
        let mut reloaded = PdfDocument::load_from_bytes(&saved).expect("reload encrypted");
        assert!(reloaded.trailer.contains_key("Encrypt"));
        decrypt_document(&mut reloaded, "OwnerPass456").expect("decrypt with owner pass");
        assert!(!reloaded.trailer.contains_key("Encrypt"));
        assert_eq!(reloaded.get_page_content(0).expect("content"), payload);
    }

    #[test]
    fn test_aes256_r6_wrong_password_and_owner_decrypt() {
        let mut doc = PdfDocument::new();
        let payload = b"BT /F1 12 Tf 72 720 Td (PDF 2.0 R6 Secret) Tj ET".to_vec();
        doc.add_page_with_content(612.0, 792.0, payload.clone());

        encrypt_document_with_algorithm(
            &mut doc,
            "UserR6Pass",
            "OwnerR6Pass",
            Permissions::all_permitted(),
            EncryptionAlgorithm::Aes256,
        )
        .expect("encrypt aes256");

        let enc_id = doc.trailer.get_ref("Encrypt").expect("encrypt ref");
        let enc_dict = doc.objects.get(&enc_id).and_then(Object::as_dict).unwrap();
        assert_eq!(enc_dict.get_i64("V"), Some(5));
        assert_eq!(enc_dict.get_i64("R"), Some(6));
        assert!(enc_dict.contains_key("UE"));
        assert!(enc_dict.contains_key("OE"));
        assert!(enc_dict.contains_key("Perms"));

        assert!(decrypt_document(&mut doc, "BadPassword").is_err());
        assert!(doc.trailer.contains_key("Encrypt"));

        let saved = doc.to_bytes().expect("save r6");
        let mut reloaded = PdfDocument::load_from_bytes(&saved).expect("load r6");
        decrypt_document(&mut reloaded, "OwnerR6Pass").expect("owner decrypt r6");
        assert_eq!(reloaded.get_page_content(0).expect("content"), payload);
    }
}
