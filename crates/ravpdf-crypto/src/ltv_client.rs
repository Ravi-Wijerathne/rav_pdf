//! HTTPS/TLS Network Clients for RFC 3161 Timestamping, CRL Fetching, and OCSP Queries.
//!
//! Uses `ureq` with `rustls` + `webpki-roots` (no OpenSSL C dependency, NFR-04.7).
//!
//! Traceability:
//! - FR-13.8 (Long-Term Validation: CRL/OCSP retrieval)
//! - FR-13.9 (RFC 3161 Time Stamp Authority client)
//! - FR-13.12 (Revocation and trust verification network layer)

use anyhow::{anyhow, Result};
use std::io::Read;
use std::time::Duration;

use crate::asn1::{
    encode_integer_u64, encode_null, encode_octet_string, encode_oid, encode_sequence,
};

const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024; // 16 MiB cap (NFR-04.2)

fn build_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(timeout_secs.min(30)))
        .timeout_read(Duration::from_secs(timeout_secs.min(60)))
        .build()
}

/// Builds a DER-encoded RFC 3161 `TimeStampReq` for a SHA-256 message imprint (FR-13.9).
pub fn build_rfc3161_timestamp_req(
    sha256_digest: &[u8; 32],
    nonce: Option<u64>,
    cert_req: bool,
) -> Result<Vec<u8>> {
    // MessageImprint ::= SEQUENCE { hashAlgorithm AlgorithmIdentifier, hashedMessage OCTET STRING }
    let alg_id_sha256 = encode_sequence(&[
        encode_oid("2.16.840.1.101.3.4.2.1")?, // id-sha256
        encode_null(),
    ]);
    let imprint = encode_sequence(&[alg_id_sha256, encode_octet_string(sha256_digest)]);

    let mut fields = vec![
        encode_integer_u64(1), // version v1(1)
        imprint,
    ];
    if let Some(n) = nonce {
        fields.push(encode_integer_u64(n));
    }
    if cert_req {
        fields.push(vec![0x01, 0x01, 0xFF]); // BOOLEAN TRUE
    }
    Ok(encode_sequence(&fields))
}

/// Sends an RFC 3161 `TimeStampReq` over HTTPS/HTTP to a TSA URL and returns raw DER `TimeStampResp` (FR-13.9).
pub fn request_rfc3161_timestamp(
    tsa_url: &str,
    sha256_digest: &[u8; 32],
    nonce: Option<u64>,
    timeout_secs: u64,
) -> Result<Vec<u8>> {
    let req_der = build_rfc3161_timestamp_req(sha256_digest, nonce, true)?;
    let resp = build_agent(timeout_secs)
        .post(tsa_url)
        .set("Content-Type", "application/timestamp-query")
        .send_bytes(&req_der)
        .map_err(|e| anyhow!("RFC 3161 TSA request to '{}' failed: {}", tsa_url, e))?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_RESPONSE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| anyhow!("Failed reading TSA response body: {}", e))?;
    Ok(bytes)
}

/// Downloads a DER-encoded Certificate Revocation List (CRL) over HTTPS/HTTP (FR-13.8).
pub fn fetch_crl_der(crl_url: &str, timeout_secs: u64) -> Result<Vec<u8>> {
    let resp = build_agent(timeout_secs)
        .get(crl_url)
        .call()
        .map_err(|e| anyhow!("CRL fetch from '{}' failed: {}", crl_url, e))?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_RESPONSE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| anyhow!("Failed reading CRL response body: {}", e))?;
    Ok(bytes)
}

/// Posts a DER-encoded RFC 6960 `OCSPRequest` to an OCSP responder and returns raw `OCSPResponse` (FR-13.8).
pub fn post_ocsp_request(
    ocsp_url: &str,
    ocsp_request_der: &[u8],
    timeout_secs: u64,
) -> Result<Vec<u8>> {
    let resp = build_agent(timeout_secs)
        .post(ocsp_url)
        .set("Content-Type", "application/ocsp-request")
        .send_bytes(ocsp_request_der)
        .map_err(|e| anyhow!("OCSP request to '{}' failed: {}", ocsp_url, e))?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_RESPONSE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| anyhow!("Failed reading OCSP response body: {}", e))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asn1::{parse_tlv, TAG_SEQUENCE};

    #[test]
    fn test_build_rfc3161_timestamp_req_structure() {
        let digest = [0xABu8; 32];
        let der = build_rfc3161_timestamp_req(&digest, Some(42), true).expect("build ts req");
        let (tag, inner, rem) = parse_tlv(&der).expect("outer seq");
        assert_eq!(tag, TAG_SEQUENCE);
        assert!(rem.is_empty());

        let (v_tag, v_bytes, after_v) = parse_tlv(inner).expect("version");
        assert_eq!(v_tag, 0x02);
        assert_eq!(v_bytes, &[1]);

        let (mi_tag, _, after_mi) = parse_tlv(after_v).expect("message imprint");
        assert_eq!(mi_tag, TAG_SEQUENCE);

        let (n_tag, n_bytes, after_n) = parse_tlv(after_mi).expect("nonce");
        assert_eq!(n_tag, 0x02);
        assert_eq!(n_bytes, &[42]);

        let (cr_tag, cr_bytes, end) = parse_tlv(after_n).expect("certReq");
        assert_eq!(cr_tag, 0x01);
        assert_eq!(cr_bytes, &[0xFF]);
        assert!(end.is_empty());
    }
}
