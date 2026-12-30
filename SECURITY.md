# Security Policy & Cryptographic Notice

## Supported Versions

RavPDF is currently under active pre-release / `0.1.x` development on the `edit` branch. Security fixes are applied on the latest commit.

## Reporting a Vulnerability

Please report suspected vulnerabilities privately to the repository maintainers via GitHub Security Advisories rather than opening a public issue.

## Cryptographic Software Notice (NFR-10.3)

This distribution includes cryptographic software (implemented in `crates/ravpdf-crypto` using audited RustCrypto crates: `aes`, `cbc`, `cipher`, `sha2`, `md-5`, `rsa`, `rand`, and `zeroize`).

- **Algorithms included:** AES-128-CBC, AES-256-CBC / AES-256-ECB (ISO 32000-2 Revision 6), SHA-256/384/512, MD5 (legacy PDF key derivation compatibility), and 2048-bit RSA PKCS#1 v1.5 signing/verification.
- **Publicly available source:** Because RavPDF source code is publicly available, jurisdictions with encryption export controls (e.g., US EAR ECCN 5D002 / TSU exemption under 15 CFR § 740.13(e)) require maintainers to submit any applicable public-availability notifications prior to commercial distribution or export.
- **Local laws:** Users are responsible for complying with applicable local laws regarding the import, possession, use, and re-export of cryptographic software.

## Known Security Limitations

See [`docs/SRS.md`](docs/SRS.md) and the active gap analysis before relying on RavPDF for legally binding signatures or classified redactions:
- `ravpdf-crypto` currently uses RustCrypto crates rather than `ring`/`rustls`/`OpenSSL`.
- RFC 7292 encrypted PKCS#12 (`.p12`/`.pfx`) parsing, X.509 certificate chain/trust verification, RFC 3161 TSA timestamping, OCSP/CRL revocation checking, and PKCS#11 hardware tokens are not yet implemented.
- Redaction removes intersecting text-showing operators and masks overlapping RGB/Gray image regions, but does not yet sanitize hidden layers, embedded search indexes, or vector path vertices partially crossing a redaction box.
- JavaScript runs in an isolated `boa_engine` VM with no host filesystem/network APIs, but does not yet enforce CPU instruction/timeout or memory caps.
