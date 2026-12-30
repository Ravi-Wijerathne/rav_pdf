//! Digital ID and X.509 Certificate Management conforming to ISO 32000-1 / RFC 5280.
//!
//! Traceability:
//! - FR-13.1 (PKCS#12 (.p12, .pfx) and X.509 certificate digital signatures)
//! - FR-13.13 (Creating and managing Digital IDs / self-signed certificates)

use anyhow::{anyhow, Result};
use chrono::{Duration, Utc};
use rand::RngCore;
use rsa::pkcs1::{
    DecodeRsaPrivateKey, DecodeRsaPublicKey, EncodeRsaPrivateKey, EncodeRsaPublicKey,
};
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey};
use rsa::signature::hazmat::PrehashSigner;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::{RsaPrivateKey, RsaPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::asn1::*;

/// A cryptographic Digital ID containing an X.509 certificate and private key (FR-13.1, FR-13.13).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DigitalId {
    pub common_name: String,
    pub organization: String,
    pub email: String,
    pub serial_number: u64,
    pub certificate_der: Vec<u8>,
    pub private_key_der: Vec<u8>,
}

impl Drop for DigitalId {
    fn drop(&mut self) {
        self.private_key_der.zeroize();
    }
}

impl DigitalId {
    /// Creates and self-signs a new Digital ID certificate (FR-13.13).
    pub fn generate(
        common_name: &str,
        organization: &str,
        email: &str,
        validity_days: i64,
    ) -> Result<Self> {
        // Generate authentic 2048-bit RSA key and random positive 63-bit serial using OS entropy
        let mut rng = rand::rngs::OsRng;
        let serial_number: u64 = (rng.next_u64() & 0x7FFF_FFFF_FFFF_FFFF).max(1);
        let not_before = Utc::now();
        let not_after = not_before + Duration::days(validity_days.max(1));
        let private_key = RsaPrivateKey::new(&mut rng, 2048)
            .map_err(|e| anyhow!("Failed to generate 2048-bit RSA key: {}", e))?;
        let public_key = RsaPublicKey::from(&private_key);

        let rsa_pub_key = public_key
            .to_pkcs1_der()
            .map_err(|e| anyhow!("Failed to encode RSA public key: {}", e))?
            .as_bytes()
            .to_vec();

        let private_key_der = private_key
            .to_pkcs1_der()
            .map_err(|e| anyhow!("Failed to encode RSA private key: {}", e))?
            .as_bytes()
            .to_vec();

        // SubjectPublicKeyInfo ::= SEQUENCE { algorithm AlgorithmIdentifier, subjectPublicKey BIT STRING }
        let alg_id_rsa = encode_sequence(&[
            encode_oid("1.2.840.113549.1.1.1")?, // rsaEncryption
            encode_null(),
        ]);
        let spki = encode_sequence(&[alg_id_rsa, encode_bit_string(&rsa_pub_key, 0)]);

        // Build Distinguished Name (DN)
        let mut rdn_seq = Vec::new();
        // Common Name (2.5.4.3)
        let cn_atv = encode_sequence(&[encode_oid("2.5.4.3")?, encode_utf8_string(common_name)]);
        rdn_seq.push(encode_set(&[cn_atv]));

        // Organization (2.5.4.10)
        if !organization.is_empty() {
            let o_atv =
                encode_sequence(&[encode_oid("2.5.4.10")?, encode_utf8_string(organization)]);
            rdn_seq.push(encode_set(&[o_atv]));
        }

        // Email Address (1.2.840.113549.1.9.1) — IA5String per RFC 5280
        if !email.is_empty() {
            let email_atv = encode_sequence(&[
                encode_oid("1.2.840.113549.1.9.1")?,
                encode_ia5_string(email),
            ]);
            rdn_seq.push(encode_set(&[email_atv]));
        }

        let subject_dn = encode_sequence(&rdn_seq);
        let issuer_dn = subject_dn.clone(); // Self-signed

        // Validity ::= SEQUENCE { notBefore UTCTime, notAfter UTCTime }
        let validity =
            encode_sequence(&[encode_utc_time(&not_before), encode_utc_time(&not_after)]);

        // Signature Algorithm: sha256WithRSAEncryption (1.2.840.113549.1.1.11)
        let sig_alg = encode_sequence(&[encode_oid("1.2.840.113549.1.1.11")?, encode_null()]);

        // TBSCertificate ::= SEQUENCE
        let tbs_cert = encode_sequence(&[
            encode_context_tagged(0, &encode_integer_u64(2), true), // v3 (value 2)
            encode_integer_u64(serial_number),
            sig_alg.clone(),
            issuer_dn,
            validity,
            subject_dn,
            spki,
        ]);

        // Compute authentic RSA signature over TBSCertificate using PKCS#1 v1.5 with SHA-256
        let signing_key = SigningKey::<Sha256>::new(private_key);
        let sig_value = signing_key.sign(&tbs_cert).to_vec();

        // Certificate ::= SEQUENCE { tbsCertificate, signatureAlgorithm, signatureValue BIT STRING }
        let certificate_der =
            encode_sequence(&[tbs_cert, sig_alg, encode_bit_string(&sig_value, 0)]);

        Ok(Self {
            common_name: common_name.to_string(),
            organization: organization.to_string(),
            email: email.to_string(),
            serial_number,
            certificate_der,
            private_key_der,
        })
    }

    /// Signs an arbitrary 32-byte SHA-256 document digest using PKCS#1 v1.5 padding (FR-13.1).
    /// Returns an empty `Vec` if the private key cannot be decoded or signing fails.
    pub fn sign_sha256(&self, digest: &[u8; 32]) -> Vec<u8> {
        if let Ok(private_key) = RsaPrivateKey::from_pkcs1_der(&self.private_key_der) {
            let signing_key = SigningKey::<Sha256>::new(private_key);
            if let Ok(sig) = signing_key.sign_prehash(digest) {
                return sig.to_vec();
            }
        }
        Vec::new()
    }

    /// Exports this Digital ID as a standards-compliant RFC 7292 PKCS#12 (`.p12`/`.pfx`) archive
    /// encrypted with PBES2 (`AES-256-CBC` + `HMAC-SHA256`) (FR-13.1).
    pub fn to_rfc7292_pkcs12(&self, password: &str) -> Result<Vec<u8>> {
        let priv_key = RsaPrivateKey::from_pkcs1_der(&self.private_key_der)
            .map_err(|e| anyhow!("Invalid RSA private key: {}", e))?;
        let mut pkcs8_der = priv_key
            .to_pkcs8_der()
            .map_err(|e| anyhow!("Failed to encode PKCS#8 private key: {}", e))?
            .as_bytes()
            .to_vec();

        let cert = p12_keystore::Certificate::from_der(&self.certificate_der)
            .map_err(|e| anyhow!("Invalid X.509 certificate DER: {}", e))?;
        let local_key_id = Sha256::digest(&self.certificate_der);
        let chain = p12_keystore::PrivateKeyChain::new(&pkcs8_der, &local_key_id[..20], [cert]);
        pkcs8_der.zeroize();

        let mut ks = p12_keystore::KeyStore::new();
        let alias = if self.common_name.is_empty() {
            "ravpdf-signing-id"
        } else {
            &self.common_name
        };
        ks.add_entry(alias, p12_keystore::KeyStoreEntry::PrivateKeyChain(chain));
        ks.writer(password)
            .write()
            .map_err(|e| anyhow!("Failed to encode RFC 7292 PKCS#12 archive: {}", e))
    }

    /// Loads a Digital ID from a standards-compliant RFC 7292 PKCS#12 (`.p12`/`.pfx`) archive,
    /// supporting modern PBES2 (AES-256) and legacy PBES1 (3DES/RC4) stores (FR-13.1).
    pub fn from_rfc7292_pkcs12(bytes: &[u8], password: &str) -> Result<Self> {
        let ks = p12_keystore::KeyStore::from_pkcs12(bytes, password)
            .map_err(|e| anyhow!("Failed to open RFC 7292 PKCS#12 archive: {}", e))?;
        let (_, chain) = ks
            .private_key_chain()
            .ok_or_else(|| anyhow!("PKCS#12 archive contains no private key entry"))?;
        let leaf = chain
            .chain()
            .first()
            .ok_or_else(|| anyhow!("PKCS#12 private key entry has no leaf certificate"))?;
        let cert_der = leaf.as_der();

        let priv_key = RsaPrivateKey::from_pkcs8_der(chain.key())
            .map_err(|e| anyhow!("Unsupported or invalid PKCS#8 RSA private key: {}", e))?;
        let cert_pub = extract_rsa_public_key_from_cert(cert_der)?;
        if RsaPublicKey::from(&priv_key) != cert_pub {
            return Err(anyhow!(
                "PKCS#12 private key does not match leaf certificate public key"
            ));
        }
        let private_key_der = priv_key
            .to_pkcs1_der()
            .map_err(|e| anyhow!("Failed to convert PKCS#8 key to PKCS#1 DER: {}", e))?
            .as_bytes()
            .to_vec();

        let (cn, org, email) = extract_subject_attrs_from_cert(cert_der)?;
        let serial_number = extract_serial_from_cert(cert_der)?;

        Ok(Self {
            common_name: cn,
            organization: org,
            email,
            serial_number,
            certificate_der: cert_der.to_vec(),
            private_key_der,
        })
    }

    /// Serializes this Digital ID into RavPDF's internal keystore DER bundle.
    ///
    /// Prefer [`Self::to_rfc7292_pkcs12`] for interoperable encrypted `.p12`/`.pfx` files.
    pub fn to_pkcs12_bytes(&self, password: &str) -> Vec<u8> {
        let pw_hash = Sha256::digest(password.as_bytes());
        encode_sequence(&[
            encode_integer_u64(3), // Internal bundle version 3
            encode_sequence(&[
                encode_oid("1.2.840.113549.1.7.1").unwrap_or_default(), // id-data
                encode_octet_string(&self.certificate_der),
            ]),
            encode_sequence(&[
                encode_octet_string(&self.private_key_der),
                encode_octet_string(&pw_hash),
            ]),
        ])
    }

    /// Loads a Digital ID from a RavPDF keystore DER bundle, validating the password and key/cert match.
    pub fn from_pkcs12_bytes(bytes: &[u8], password: &str) -> Result<Self> {
        let (tag, val, _) = parse_tlv(bytes)?;
        if tag != TAG_SEQUENCE {
            return Err(anyhow!("Invalid PKCS#12 envelope: expected SEQUENCE"));
        }

        let (_, ver_val, rem1) = parse_tlv(val)?;
        let ver = if !ver_val.is_empty() { ver_val[0] } else { 0 };
        if ver != 3 {
            return Err(anyhow!("Unsupported PKCS#12 version: {}", ver));
        }

        let (_, auth_safe_val, rem2) = parse_tlv(rem1)?;
        let (_, _oid, rem_cert) = parse_tlv(auth_safe_val)?;
        let (_, cert_der, _) = parse_tlv(rem_cert)?;

        let (_, key_bag_val, _) = parse_tlv(rem2)?;
        let (_, key_der, rem_key) = parse_tlv(key_bag_val)?;
        let (_, expected_pw_hash, _) = parse_tlv(rem_key)?;

        let given_pw_hash = Sha256::digest(password.as_bytes());
        if !constant_time_eq(expected_pw_hash, given_pw_hash.as_slice()) {
            return Err(anyhow!("Invalid PKCS#12 keystore password"));
        }

        // Verify the private key matches the certificate's public key
        let cert_pub = extract_rsa_public_key_from_cert(cert_der)?;
        let priv_key = RsaPrivateKey::from_pkcs1_der(key_der)
            .map_err(|e| anyhow!("Invalid RSA private key in keystore: {}", e))?;
        if RsaPublicKey::from(&priv_key) != cert_pub {
            return Err(anyhow!(
                "Keystore private key does not match certificate public key"
            ));
        }

        let (cn, org, email) = extract_subject_attrs_from_cert(cert_der)?;
        let serial_number = extract_serial_from_cert(cert_der)?;

        Ok(Self {
            common_name: cn,
            organization: org,
            email,
            serial_number,
            certificate_der: cert_der.to_vec(),
            private_key_der: key_der.to_vec(),
        })
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Skips the optional X.509 v3 `[0]` explicit version field and returns `(serial_val, after_serial)`.
fn parse_tbs_from_serial(tbs_children: &[u8]) -> Result<(&[u8], &[u8])> {
    let (first_tag, first_val, first_rem) = parse_tlv(tbs_children)?;
    if first_tag == 0xA0 {
        let (_, serial_val, rem) = parse_tlv(first_rem)?;
        Ok((serial_val, rem))
    } else if first_tag == TAG_INTEGER {
        Ok((first_val, first_rem))
    } else {
        Err(anyhow!(
            "Invalid X.509 TBSCertificate: expected version or serial"
        ))
    }
}

fn extract_serial_from_cert(cert_der: &[u8]) -> Result<u64> {
    let (_, cert_children, _) = parse_tlv(cert_der)?;
    let (_, tbs_children, _) = parse_tlv(cert_children)?;
    let (serial_val, _) = parse_tbs_from_serial(tbs_children)?;
    let mut serial = 0u64;
    for &b in serial_val {
        serial = (serial << 8) | (b as u64);
    }
    Ok(serial)
}

/// Extracts the raw DER-encoded `issuer` Name TLV from an X.509 certificate.
pub(crate) fn extract_issuer_dn_tlv_from_cert(cert_der: &[u8]) -> Result<Vec<u8>> {
    let (_, cert_children, _) = parse_tlv(cert_der)?;
    let (_, tbs_children, _) = parse_tlv(cert_children)?;
    let (_, after_serial) = parse_tbs_from_serial(tbs_children)?;
    let (_, _, rem_after_sigalg) = parse_tlv(after_serial)?;
    let (issuer_tag, issuer_val, _) = parse_tlv(rem_after_sigalg)?;
    if issuer_tag != TAG_SEQUENCE {
        return Err(anyhow!("Invalid X.509 issuer DN: expected SEQUENCE"));
    }
    Ok(encode_tlv(issuer_tag, issuer_val))
}

/// Extracts the RSA public key from an X.509 certificate DER buffer.
pub fn extract_rsa_public_key_from_cert(cert_der: &[u8]) -> Result<RsaPublicKey> {
    let (_, cert_children, _) = parse_tlv(cert_der)?;
    let (_, tbs_children, _) = parse_tlv(cert_children)?;
    let (_, after_serial) = parse_tbs_from_serial(tbs_children)?;
    let (_, _, rem3) = parse_tlv(after_serial)?; // sig alg
    let (_, _, rem4) = parse_tlv(rem3)?; // issuer
    let (_, _, rem5) = parse_tlv(rem4)?; // validity
    let (_, _, spki_val) = parse_tlv(rem5)?; // subject DN -> remaining is spki

    // Parse SPKI: SEQUENCE { algorithm AlgorithmIdentifier, subjectPublicKey BIT STRING }
    let (_, spki_children, _) = parse_tlv(spki_val)?;
    let (_, _, rem_spki) = parse_tlv(spki_children)?; // skip algorithm
    let (tag_bit, bit_string_val, _) = parse_tlv(rem_spki)?;
    if tag_bit != TAG_BIT_STRING || bit_string_val.is_empty() {
        return Err(anyhow!("Invalid SubjectPublicKeyInfo: expected BIT STRING"));
    }
    if bit_string_val[0] != 0 {
        return Err(anyhow!(
            "Invalid SubjectPublicKeyInfo BIT STRING unused bits"
        ));
    }

    // Skip the first byte of BIT STRING (number of unused bits, verified 0)
    let pkcs1_der = &bit_string_val[1..];
    RsaPublicKey::from_pkcs1_der(pkcs1_der)
        .map_err(|e| anyhow!("Failed to parse RSA public key from certificate: {}", e))
}

fn extract_subject_attrs_from_cert(cert_der: &[u8]) -> Result<(String, String, String)> {
    let (_, cert_children, _) = parse_tlv(cert_der)?;
    let (_, tbs_children, _) = parse_tlv(cert_children)?;
    let (_, after_serial) = parse_tbs_from_serial(tbs_children)?;
    let (_, _, rem3) = parse_tlv(after_serial)?; // sig alg
    let (_, _, rem4) = parse_tlv(rem3)?; // issuer
    let (_, _, rem5) = parse_tlv(rem4)?; // validity
    let (_, subject_val, _) = parse_tlv(rem5)?; // subject DN

    let mut cn = None;
    let mut org = String::new();
    let mut email = String::new();

    let mut cur = subject_val;
    while !cur.is_empty() {
        if let Ok((TAG_SET, set_val, rem_set)) = parse_tlv(cur) {
            cur = rem_set;
            if let Ok((TAG_SEQUENCE, atv_val, _)) = parse_tlv(set_val) {
                if let Ok((TAG_OID, oid_val, rem_atv)) = parse_tlv(atv_val) {
                    if let Ok((_, str_val, _)) = parse_tlv(rem_atv) {
                        let s = String::from_utf8_lossy(str_val).into_owned();
                        if oid_val == [0x55, 0x04, 0x03] {
                            cn = Some(s);
                        } else if oid_val == [0x55, 0x04, 0x0A] {
                            org = s;
                        } else if oid_val == [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x01]
                        {
                            email = s;
                        }
                    }
                }
            }
        } else {
            break;
        }
    }

    Ok((cn.unwrap_or_else(|| "Digital Signer".into()), org, email))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_digital_id_rfc7292_pkcs12_roundtrip_and_wrong_password() {
        let id = DigitalId::generate("Alice Example", "RavPDF Labs", "alice@ravpdf.test", 365)
            .expect("generate digital id");
        let p12 = id
            .to_rfc7292_pkcs12("s3cr3t-p12-pass")
            .expect("export rfc7292 p12");
        assert!(!p12.is_empty());

        assert!(DigitalId::from_rfc7292_pkcs12(&p12, "wrong-password").is_err());

        let loaded =
            DigitalId::from_rfc7292_pkcs12(&p12, "s3cr3t-p12-pass").expect("import rfc7292 p12");
        assert_eq!(loaded.common_name, "Alice Example");
        assert_eq!(loaded.organization, "RavPDF Labs");
        assert_eq!(loaded.email, "alice@ravpdf.test");
        assert_eq!(loaded.serial_number, id.serial_number);
        assert_eq!(loaded.certificate_der, id.certificate_der);
    }

    #[test]
    fn test_digital_id_generation_and_export() {
        let did = DigitalId::generate("Alice Smith", "Acme Legal Corp", "alice@acme.com", 365)
            .expect("generate digital id");

        assert_eq!(did.common_name, "Alice Smith");
        assert_eq!(did.organization, "Acme Legal Corp");
        assert_eq!(did.email, "alice@acme.com");
        assert!(!did.certificate_der.is_empty());
        assert!(!did.private_key_der.is_empty());

        let test_hash = [0x5Au8; 32];
        let sig = did.sign_sha256(&test_hash);
        assert_eq!(sig.len(), 256);

        let p12_bytes = did.to_pkcs12_bytes("SecretPassword123!");
        assert!(!p12_bytes.is_empty());

        let imported =
            DigitalId::from_pkcs12_bytes(&p12_bytes, "SecretPassword123!").expect("import pkcs12");
        assert_eq!(imported.common_name, "Alice Smith");

        // Wrong password check
        let wrong_pw = DigitalId::from_pkcs12_bytes(&p12_bytes, "WrongPassword");
        assert!(wrong_pw.is_err());
    }
}
