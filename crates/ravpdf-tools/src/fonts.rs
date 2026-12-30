//! Embedded Font Auditing and TrueType/OpenType Inspection via `ttf-parser`.
//!
//! Traceability:
//! - FR-22.5 (Font embedding and Unicode mapping verification for PDF/A & PDF/A-2u)
//! - FR-25.4 (Font inspection prior to subsetting/unembedding)

use anyhow::{anyhow, Result};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::object::Object;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Structural metadata extracted from a TrueType/OpenType font binary via `ttf-parser`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontInspection {
    pub num_glyphs: u16,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    /// OS/2 `fsType` embedding permission classification (e.g., `Installable`, `Editable`, `PreviewAndPrint`, `Restricted`).
    pub embedding_permission: Option<String>,
    pub subsetting_allowed: bool,
    pub embedding_allowed: bool,
    /// Whether printable ASCII (`0x20..=0x7E`) is fully mapped in the font's `cmap` table.
    pub covers_ascii_printable: bool,
}

/// Summary of a font dictionary referenced in a PDF document (FR-22.5, FR-25.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentFontInfo {
    pub resource_name: String,
    pub base_font: String,
    pub subtype: String,
    pub is_embedded: bool,
    pub has_to_unicode: bool,
    pub is_subset_name: bool,
    pub inspection: Option<FontInspection>,
}

/// Parses TrueType/OpenType font bytes and reports metrics, glyph count, and embedding rights.
pub fn inspect_font_bytes(bytes: &[u8]) -> Result<FontInspection> {
    let face = ttf_parser::Face::parse(bytes, 0)
        .map_err(|e| anyhow!("Failed to parse TrueType/OpenType font: {:?}", e))?;
    let os2 = face.tables().os2;
    let perms = os2.and_then(|t| t.permissions());
    let embedding_permission = perms.map(|p| format!("{:?}", p));
    let embedding_allowed = !matches!(perms, Some(ttf_parser::Permissions::Restricted));
    let subsetting_allowed = os2.map_or(true, |t| t.is_subsetting_allowed());
    let covers_ascii_printable = (b' '..=b'~').all(|b| face.glyph_index(b as char).is_some());

    Ok(FontInspection {
        num_glyphs: face.number_of_glyphs(),
        units_per_em: face.units_per_em(),
        ascender: face.ascender(),
        descender: face.descender(),
        embedding_permission,
        subsetting_allowed,
        embedding_allowed,
        covers_ascii_printable,
    })
}

fn is_subset_prefix(base_font: &str) -> bool {
    let bytes = base_font.as_bytes();
    bytes.len() > 7 && bytes[6] == b'+' && bytes[..6].iter().all(|b| b.is_ascii_uppercase())
}

/// Audits all font dictionaries across every page's `/Resources /Font` entry.
pub fn audit_document_fonts(doc: &PdfDocument) -> Vec<DocumentFontInfo> {
    let mut by_key: BTreeMap<(String, String), DocumentFontInfo> = BTreeMap::new();

    for pid in doc.page_ids() {
        let Some(fonts) = doc
            .get_object(pid)
            .and_then(Object::as_dict)
            .and_then(|pd| pd.get("Resources"))
            .and_then(|r| doc.resolve(r))
            .and_then(Object::as_dict)
            .and_then(|rd| rd.get("Font"))
            .and_then(|f| doc.resolve(f))
            .and_then(Object::as_dict)
        else {
            continue;
        };

        for (res_name, font_obj) in &fonts.map {
            let Some(f_dict) = doc.resolve(font_obj).and_then(Object::as_dict) else {
                continue;
            };
            let base_font = f_dict.get_name("BaseFont").unwrap_or("Unknown").to_string();
            let subtype = f_dict.get_name("Subtype").unwrap_or("Unknown").to_string();
            let has_to_unicode = f_dict.contains_key("ToUnicode");

            // Check direct descriptor or Type0 DescendantFonts[0] descriptor
            let descriptor = f_dict
                .get("FontDescriptor")
                .and_then(|d| doc.resolve(d))
                .and_then(Object::as_dict)
                .or_else(|| {
                    f_dict
                        .get("DescendantFonts")
                        .and_then(|df| doc.resolve(df))
                        .and_then(Object::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|df0| doc.resolve(df0))
                        .and_then(Object::as_dict)
                        .and_then(|d| d.get("FontDescriptor"))
                        .and_then(|fd| doc.resolve(fd))
                        .and_then(Object::as_dict)
                });

            let mut is_embedded = false;
            let mut inspection = None;
            if let Some(desc) = descriptor {
                if let Some(ff2) = desc.get("FontFile2").and_then(|o| doc.resolve(o)) {
                    is_embedded = true;
                    if let Object::Stream(s) = ff2 {
                        if let Ok(raw) = s.decode() {
                            inspection = inspect_font_bytes(&raw).ok();
                        }
                    }
                } else if desc.contains_key("FontFile") || desc.contains_key("FontFile3") {
                    is_embedded = true;
                }
            }

            let key = (res_name.0.clone(), base_font.clone());
            by_key.entry(key).or_insert_with(|| DocumentFontInfo {
                resource_name: res_name.0.clone(),
                is_subset_name: is_subset_prefix(&base_font),
                base_font,
                subtype,
                is_embedded,
                has_to_unicode,
                inspection,
            });
        }
    }

    by_key.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::object::{PdfDictionary, PdfName};

    #[test]
    fn test_audit_document_fonts_detects_standard_and_subset_names() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        let pid = doc.page_ids()[0];

        let mut f1 = PdfDictionary::new();
        f1.insert("Type", PdfName::new("Font"));
        f1.insert("Subtype", PdfName::new("Type1"));
        f1.insert("BaseFont", PdfName::new("ABCDEF+Helvetica"));
        let mut fonts = PdfDictionary::new();
        fonts.insert("F1", Object::Dictionary(f1));
        let mut res = PdfDictionary::new();
        res.insert("Font", Object::Dictionary(fonts));
        doc.get_object_mut(pid)
            .and_then(Object::as_dict_mut)
            .unwrap()
            .insert("Resources", Object::Dictionary(res));

        let audit = audit_document_fonts(&doc);
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].base_font, "ABCDEF+Helvetica");
        assert!(audit[0].is_subset_name);
        assert!(!audit[0].is_embedded);
        assert!(!audit[0].has_to_unicode);

        // Invalid font bytes fail cleanly
        assert!(inspect_font_bytes(b"not a ttf").is_err());

        // Real OS font check when present (gracefully skipped on minimal containers)
        #[cfg(target_os = "windows")]
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\arial.ttf") {
            let info = inspect_font_bytes(&bytes).expect("parse arial.ttf");
            assert!(info.num_glyphs > 100);
            assert!(info.units_per_em > 0);
            assert!(info.covers_ascii_printable);
        }
    }
}
