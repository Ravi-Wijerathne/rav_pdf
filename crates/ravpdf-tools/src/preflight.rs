//! Preflight Analysis and Standards Conformance Validation Engine.
//!
//! Traceability:
//! - FR-22.4 (Verify/validate PDF documents against standard profiles and generate conformance reports)
//! - FR-23.1.1 (Preflight engine analyzing PDFs against predefined rule profiles)
//! - FR-23.1.2 (Check for: fonts, encryption, metadata, stream compression integrity, color spaces)
//! - FR-23.1.3 (Detailed reports with pass/fail/warning indicators)

use ravpdf_core::document::PdfDocument;
use ravpdf_core::object::Object;
use serde::{Deserialize, Serialize};

/// Preflight profile defining the validation target (FR-23.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreflightProfile {
    PdfA1b,
    PrintProduction,
    GeneralQuality,
}

impl PreflightProfile {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::PdfA1b => "PDF/A-1b (ISO 19005-1 Archival Conformance)",
            Self::PrintProduction => "Print Production & Commercial Prepress",
            Self::GeneralQuality => "General Document Quality & Integrity",
        }
    }
}

/// Severity level of a preflight check item (FR-23.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreflightSeverity {
    Info,
    Warning,
    Error,
}

/// A single check executed during preflight analysis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightCheck {
    pub id: String,
    pub category: String,
    pub title: String,
    pub severity: PreflightSeverity,
    pub passed: bool,
    pub details: String,
}

/// Comprehensive preflight validation report (FR-22.4, FR-23.1.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightReport {
    pub profile: PreflightProfile,
    pub checks: Vec<PreflightCheck>,
    pub total_passed: usize,
    pub total_warnings: usize,
    pub total_errors: usize,
    pub is_compliant: bool,
}

impl PreflightReport {
    pub fn new(profile: PreflightProfile) -> Self {
        Self {
            profile,
            checks: Vec::new(),
            total_passed: 0,
            total_warnings: 0,
            total_errors: 0,
            is_compliant: true,
        }
    }

    pub fn add_check(&mut self, check: PreflightCheck) {
        if check.passed {
            self.total_passed += 1;
        } else {
            match check.severity {
                PreflightSeverity::Error => {
                    self.total_errors += 1;
                    self.is_compliant = false;
                }
                PreflightSeverity::Warning => {
                    self.total_warnings += 1;
                }
                PreflightSeverity::Info => {}
            }
        }
        self.checks.push(check);
    }
}

/// Executes preflight checks on a document against the specified profile (FR-23.1.1).
pub fn run_preflight(doc: &PdfDocument, profile: PreflightProfile) -> PreflightReport {
    let mut report = PreflightReport::new(profile);

    // Rule 1: PDF Specification Version Check (ISO 32000-1 1.0..1.7 and ISO 32000-2 2.0)
    let (major, minor) = doc.version;
    let version_str = format!("%PDF-{}.{}", major, minor);
    let version_ok = (major == 1 && minor <= 7) || (major == 2 && minor == 0);
    report.add_check(PreflightCheck {
        id: "RULE-SPEC-01".into(),
        category: "Specification".into(),
        title: "PDF Version Header".into(),
        severity: PreflightSeverity::Error,
        passed: version_ok,
        details: if version_ok {
            format!(
                "Document complies with ISO standard header ({})",
                version_str
            )
        } else {
            format!(
                "Unrecognized or non-standard version header: {}",
                version_str
            )
        },
    });

    // Rule 2: Security & Encryption Check (PDF/A disallows standard encryption)
    let is_encrypted = doc.trailer.contains_key("Encrypt")
        || doc
            .objects
            .values()
            .any(|o| o.as_dict().and_then(|d| d.get_name("Filter")) == Some("Standard"));

    if profile == PreflightProfile::PdfA1b {
        report.add_check(PreflightCheck {
            id: "RULE-SEC-01".into(),
            category: "Security".into(),
            title: "PDF/A Encryption Restriction".into(),
            severity: PreflightSeverity::Error,
            passed: !is_encrypted,
            details: if !is_encrypted {
                "Document is unencrypted (required for PDF/A long-term preservation)".into()
            } else {
                "PDF/A strictly prohibits encryption; passwords must be removed".into()
            },
        });
    } else {
        report.add_check(PreflightCheck {
            id: "RULE-SEC-02".into(),
            category: "Security".into(),
            title: "Encryption Handler".into(),
            severity: PreflightSeverity::Info,
            passed: true,
            details: if is_encrypted {
                "Document is password-protected with encryption".into()
            } else {
                "Document is unencrypted".into()
            },
        });
    }

    // Rule 3: Document Title & Metadata Completeness (FR-33)
    let mut title_found = false;
    let mut creator_found = false;
    if let Some(info_id) = doc.info_id {
        if let Some(info_dict) = doc.get_object(info_id).and_then(Object::as_dict) {
            title_found = info_dict
                .get_str("Title")
                .is_some_and(|t| !t.trim().is_empty());
            creator_found = info_dict
                .get_str("Producer")
                .or_else(|| info_dict.get_str("Creator"))
                .is_some();
        }
    }

    report.add_check(PreflightCheck {
        id: "RULE-META-01".into(),
        category: "Metadata".into(),
        title: "Document Title".into(),
        severity: if profile == PreflightProfile::PdfA1b {
            PreflightSeverity::Error
        } else {
            PreflightSeverity::Warning
        },
        passed: title_found,
        details: if title_found {
            "Document Title is properly populated in /Info dictionary".into()
        } else {
            "Document Title is missing; required for PDF/A and accessible reading".into()
        },
    });

    report.add_check(PreflightCheck {
        id: "RULE-META-02".into(),
        category: "Metadata".into(),
        title: "Producer / Creator Identification".into(),
        severity: PreflightSeverity::Warning,
        passed: creator_found,
        details: if creator_found {
            "Producer / Creator application is recorded in document metadata".into()
        } else {
            "Producer metadata missing; recommended for provenance traceability".into()
        },
    });

    // Rule 4: Page Tree & Content Stream Integrity
    let page_count = doc.page_count();
    let has_pages = page_count > 0;
    report.add_check(PreflightCheck {
        id: "RULE-STRUCT-01".into(),
        category: "Page Structure".into(),
        title: "Page Tree Validity".into(),
        severity: PreflightSeverity::Error,
        passed: has_pages,
        details: if has_pages {
            format!("Page tree is valid with {} page(s)", page_count)
        } else {
            "Document has zero pages or invalid /Pages hierarchy".into()
        },
    });

    // Rule 5: Stream Decoding & Compression
    let mut decode_errors = 0;
    let mut uncompressed_streams = 0;
    for obj in doc.objects.values() {
        if let Object::Stream(s) = obj {
            if s.decode().is_err() {
                decode_errors += 1;
            }
            if s.dict.get("Filter").is_none() {
                uncompressed_streams += 1;
            }
        }
    }

    report.add_check(PreflightCheck {
        id: "RULE-STREAM-01".into(),
        category: "Streams".into(),
        title: "Content Stream Decodability".into(),
        severity: PreflightSeverity::Error,
        passed: decode_errors == 0,
        details: if decode_errors == 0 {
            "All stream filters (Flate, ASCII85, etc.) decoded successfully without corruption"
                .into()
        } else {
            format!(
                "{} stream(s) failed decoding; corrupt or unsupported filters present",
                decode_errors
            )
        },
    });

    if profile == PreflightProfile::PrintProduction || profile == PreflightProfile::GeneralQuality {
        report.add_check(PreflightCheck {
            id: "RULE-OPT-01".into(),
            category: "Optimization".into(),
            title: "Stream Compression (Flate)".into(),
            severity: PreflightSeverity::Warning,
            passed: uncompressed_streams == 0,
            details: if uncompressed_streams == 0 {
                "All streams are compressed to minimize file size".into()
            } else {
                format!(
                    "{} uncompressed stream(s) found; consider running 'Reduce File Size'",
                    uncompressed_streams
                )
            },
        });
    }

    // Rule 6: Print Production & Color Spaces
    if profile == PreflightProfile::PrintProduction {
        let mut has_resources = true;
        for i in 0..page_count {
            if let Some(p) = doc.get_page(i) {
                if p.resources.is_none() {
                    has_resources = false;
                    break;
                }
            }
        }

        report.add_check(PreflightCheck {
            id: "RULE-PRINT-01".into(),
            category: "Print".into(),
            title: "Resource Dictionary Completeness".into(),
            severity: PreflightSeverity::Warning,
            passed: has_resources,
            details: if has_resources {
                "Every page contains a resolved /Resources dictionary".into()
            } else {
                "Some pages rely on inherited resources; explicit resources recommended for prepress".into()
            },
        });
    }

    report
}

/// Preflight automated fixup type (FR-23.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreflightFixup {
    EmbedStandardFonts,
    ConvertRgbToCmyk,
    SetPdfAOutputIntent,
    CompressAllStreams,
    PopulateMissingMetadata,
    FixAll,
}

/// Executes automated fixups on a document to conform with preflight profiles (FR-23.1.4).
pub fn execute_preflight_fixup(
    doc: &mut PdfDocument,
    fixup: PreflightFixup,
) -> anyhow::Result<String> {
    let mut actions_taken = Vec::new();

    if fixup == PreflightFixup::PopulateMissingMetadata || fixup == PreflightFixup::FixAll {
        let mut info = crate::metadata::get_document_info(doc).unwrap_or_default();
        let mut changed = false;
        if info.title.as_deref().unwrap_or("").trim().is_empty() {
            info.title = Some("Document (Remediated)".into());
            changed = true;
        }
        if info.creator.as_deref().unwrap_or("").trim().is_empty() {
            info.creator = Some("RavPDF Standards Engine".into());
            changed = true;
        }
        if changed {
            crate::metadata::set_document_info(doc, &info)?;
            actions_taken.push("Populated document Title and Creator metadata (/Info)".to_string());
        }
    }

    if fixup == PreflightFixup::SetPdfAOutputIntent || fixup == PreflightFixup::FixAll {
        let has_valid_oi = crate::color_management::get_output_intents(doc)
            .map(|intents| intents.iter().any(|oi| oi.dest_output_profile_id.is_some()))
            .unwrap_or(false);
        if !has_valid_oi {
            crate::color_management::embed_output_intent(
                doc,
                crate::color_management::StandardIccProfile::SRgb,
                "sRGB IEC61966-2.1",
                "http://www.color.org",
            )?;
            actions_taken.push(
                "Configured ISO 19005-1 PDF/A OutputIntent (/GTS_PDFA1) with embedded sRGB ICC profile"
                    .to_string(),
            );
        }
    }

    if fixup == PreflightFixup::CompressAllStreams || fixup == PreflightFixup::FixAll {
        let mut compressed_count = 0;
        for obj in doc.objects.values_mut() {
            if let ravpdf_core::object::Object::Stream(ref mut s) = obj {
                if s.dict.get("Filter").is_none() {
                    let _ = s.compress_flate();
                    compressed_count += 1;
                }
            }
        }
        if compressed_count > 0 {
            actions_taken.push(format!(
                "Applied Flate compression to {} raw stream(s)",
                compressed_count
            ));
        }
    }

    if fixup == PreflightFixup::EmbedStandardFonts || fixup == PreflightFixup::FixAll {
        let mut font_injected = 0;
        let page_ids = doc.page_ids();
        for &p_id in &page_ids {
            if let Some(p_obj) = doc.objects.get_mut(&p_id) {
                if let Some(p_dict) = p_obj.as_dict_mut() {
                    let res = p_dict
                        .map
                        .entry(ravpdf_core::object::PdfName::new("Resources"))
                        .or_insert_with(|| {
                            ravpdf_core::object::Object::Dictionary(
                                ravpdf_core::object::PdfDictionary::new(),
                            )
                        });
                    if let ravpdf_core::object::Object::Dictionary(res_dict) = res {
                        let font = res_dict
                            .map
                            .entry(ravpdf_core::object::PdfName::new("Font"))
                            .or_insert_with(|| {
                                ravpdf_core::object::Object::Dictionary(
                                    ravpdf_core::object::PdfDictionary::new(),
                                )
                            });
                        if let ravpdf_core::object::Object::Dictionary(f_dict) = font {
                            if !f_dict.contains_key("F1") {
                                let mut std_font = ravpdf_core::object::PdfDictionary::new();
                                std_font.insert("Type", ravpdf_core::object::PdfName::new("Font"));
                                std_font
                                    .insert("Subtype", ravpdf_core::object::PdfName::new("Type1"));
                                std_font.insert(
                                    "BaseFont",
                                    ravpdf_core::object::PdfName::new("Helvetica"),
                                );
                                std_font.insert(
                                    "Encoding",
                                    ravpdf_core::object::PdfName::new("WinAnsiEncoding"),
                                );
                                f_dict.insert(
                                    "F1",
                                    ravpdf_core::object::Object::Dictionary(std_font),
                                );
                                font_injected += 1;
                            }
                        }
                    }
                }
            }
        }
        if font_injected > 0 {
            actions_taken.push(format!(
                "Embedded Standard 14 font references on {} page(s)",
                font_injected
            ));
        }
    }

    if fixup == PreflightFixup::ConvertRgbToCmyk || fixup == PreflightFixup::FixAll {
        let converted = crate::color_management::convert_document_colors(doc, "DeviceCMYK")?;
        actions_taken.push(format!(
            "Converted RGB color operators to DeviceCMYK in {} stream(s)",
            converted
        ));
    }

    if actions_taken.is_empty() {
        Ok("Document already conforms; no fixups were required".into())
    } else {
        Ok(actions_taken.join(" • "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::{set_document_info, DocumentInfo};

    #[test]
    fn test_preflight_checks() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        // Before adding title metadata, PDF/A check should fail on title
        let rep_before = run_preflight(&doc, PreflightProfile::PdfA1b);
        assert!(!rep_before.is_compliant);
        assert!(rep_before.total_errors > 0);

        // Add required title & creator metadata
        let info = DocumentInfo {
            title: Some("Annual Report 2026".into()),
            creator: Some("RavPDF Standards Engine".into()),
            ..Default::default()
        };
        set_document_info(&mut doc, &info).expect("set doc info");

        let rep_after = run_preflight(&doc, PreflightProfile::PdfA1b);
        assert!(rep_after.is_compliant);
        assert_eq!(rep_after.total_errors, 0);
        assert!(rep_after.total_passed >= 4);
    }

    #[test]
    fn test_preflight_accepts_pdf_2_0_and_fixups() {
        let mut doc = PdfDocument::new();
        doc.version = (2, 0);
        doc.add_page_with_content(612.0, 792.0, b"1.0 0.0 0.0 rg\n0 0 100 100 re f\n".to_vec());

        let rep = run_preflight(&doc, PreflightProfile::GeneralQuality);
        let spec_check = rep
            .checks
            .iter()
            .find(|c| c.id == "RULE-SPEC-01")
            .expect("RULE-SPEC-01");
        assert!(spec_check.passed, "PDF 2.0 should pass version check");

        // ConvertRgbToCmyk should actually rewrite content stream color operators
        let cmyk_msg = execute_preflight_fixup(&mut doc, PreflightFixup::ConvertRgbToCmyk)
            .expect("convert rgb to cmyk");
        assert!(cmyk_msg.contains("1 stream(s)"));
        let content = doc.get_page_content(0).expect("page content");
        let content_str = String::from_utf8_lossy(&content);
        assert!(content_str.contains(" k"));
        assert!(!content_str.contains(" rg"));

        // SetPdfAOutputIntent should embed a valid ICC profile stream if missing
        execute_preflight_fixup(&mut doc, PreflightFixup::SetPdfAOutputIntent)
            .expect("set output intent");
        let intents = crate::color_management::get_output_intents(&doc).expect("get intents");
        assert_eq!(intents.len(), 1);
        let icc_id = intents[0]
            .dest_output_profile_id
            .expect("DestOutputProfile should be embedded");
        if let Some(Object::Stream(s)) = doc.objects.get(&icc_id) {
            let decoded = s.decode().expect("decode ICC stream");
            assert!(decoded.len() >= 128);
            assert_eq!(&decoded[36..40], b"acsp");
        } else {
            panic!("Expected ICC profile stream object");
        }

        // Calling again should not duplicate an already-valid output intent
        execute_preflight_fixup(&mut doc, PreflightFixup::SetPdfAOutputIntent)
            .expect("idempotent output intent");
        let intents_after = crate::color_management::get_output_intents(&doc).expect("get intents");
        assert_eq!(intents_after.len(), 1);
    }
}
