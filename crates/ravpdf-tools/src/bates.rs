//! Bates Numbering for legal production conforming to ISO 32000-1.
//!
//! Traceability: FR-18.3.1 - FR-18.3.4, FR-37.2 (ravpdf bates).

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};
use serde::{Deserialize, Serialize};

use crate::header_footer::{remove_tagged_streams, PageSelection};

const BATES_TAG: &str = "BatesNumber";

/// Any of the 6 standard header/footer Bates number positions (FR-18.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BatesPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    #[default]
    BottomRight,
}

/// Configuration for configurable single- or multi-document Bates numbering (FR-18.3.1 - FR-18.3.4).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatesOptions {
    pub prefix: String,
    pub start_num: u32,
    pub digits: usize,
    pub suffix: String,
    pub position: BatesPosition,
    pub font_name: String,
    pub font_size: f64,
    pub color: (f32, f32, f32),
    pub margin_x: f64,
    pub margin_y: f64,
    pub pages: PageSelection,
}

impl Default for BatesOptions {
    fn default() -> Self {
        Self {
            prefix: String::new(),
            start_num: 1,
            digits: 6,
            suffix: String::new(),
            position: BatesPosition::BottomRight,
            font_name: "Courier-Bold".into(),
            font_size: 10.0,
            color: (0.0, 0.0, 0.0),
            margin_x: 36.0,
            margin_y: 30.0,
            pages: PageSelection::All,
        }
    }
}

/// Removes all previously applied RavPDF Bates number streams.
pub fn remove_bates_numbering(doc: &mut PdfDocument) -> Result<usize> {
    remove_tagged_streams(doc, BATES_TAG)
}

/// Applies sequential Bates numbering using configurable position, font, color, and margins (FR-18.3.2, FR-18.3.3).
///
/// Returns the next sequential Bates number to continue numbering across subsequent documents.
pub fn apply_bates_numbering_with_options(
    doc: &mut PdfDocument,
    options: &BatesOptions,
) -> Result<u32> {
    if !options.font_size.is_finite() || options.font_size <= 0.0 {
        return Err(PdfError::InvalidStructure(
            "Bates font size must be positive".into(),
        ));
    }
    let font_name = options.font_name.trim();
    if font_name.is_empty() {
        return Err(PdfError::InvalidStructure(
            "Bates font name cannot be empty".into(),
        ));
    }

    let page_ids = doc.page_ids();
    let mut next_num = options.start_num;

    for (i, &page_id) in page_ids.iter().enumerate() {
        if !options.pages.matches_page(i) {
            continue;
        }
        let bates_str = format!(
            "{}{:0width$}{}",
            options.prefix,
            next_num,
            options.suffix,
            width = options.digits
        );
        next_num = next_num.saturating_add(1);

        let page = match doc.get_page(i) {
            Some(p) => p,
            None => continue,
        };

        let width = (page.crop_box[2] - page.crop_box[0]).abs();
        let height = (page.crop_box[3] - page.crop_box[1]).abs();
        let est_w = (bates_str.len() as f64) * options.font_size * 0.6;

        let (x, y) = match options.position {
            BatesPosition::TopLeft => (options.margin_x, height - options.margin_y),
            BatesPosition::TopCenter => ((width - est_w) * 0.5, height - options.margin_y),
            BatesPosition::TopRight => {
                (width - options.margin_x - est_w, height - options.margin_y)
            }
            BatesPosition::BottomLeft => (options.margin_x, options.margin_y),
            BatesPosition::BottomCenter => ((width - est_w) * 0.5, options.margin_y),
            BatesPosition::BottomRight => (width - options.margin_x - est_w, options.margin_y),
        };

        let escaped_bates = escape_pdf_literal(&bates_str);
        let bates_cmd = format!(
            "\nq\nBT\n/F_BATES {:.2} Tf\n{:.3} {:.3} {:.3} rg\n1 0 0 1 {:.2} {:.2} Tm\n({}) Tj\nET\nQ\n",
            options.font_size, options.color.0, options.color.1, options.color.2, x, y, escaped_bates
        );

        let stream_id = doc.next_object_id();
        let mut s_dict = PdfDictionary::new();
        s_dict.insert("RavPdfTag", PdfName::new(BATES_TAG));
        let mut stream = PdfStream::with_plain_data(s_dict, bates_cmd.into_bytes());
        let _ = stream.compress_flate();
        doc.objects.insert(stream_id, Object::Stream(stream));

        let page_obj = doc
            .objects
            .get_mut(&page_id)
            .ok_or(PdfError::ObjectNotFound(page_id.number, page_id.generation))?;
        let page_dict = page_obj
            .as_dict_mut()
            .ok_or_else(|| PdfError::InvalidStructure("Expected page dictionary".into()))?;

        match page_dict.get_mut("Contents") {
            Some(Object::Array(arr)) => {
                arr.push(Object::Reference(stream_id));
            }
            Some(Object::Reference(orig)) => {
                let orig_id = *orig;
                page_dict.insert(
                    "Contents",
                    vec![Object::Reference(orig_id), Object::Reference(stream_id)],
                );
            }
            _ => {
                page_dict.insert("Contents", stream_id);
            }
        }

        let resources = page_dict
            .map
            .entry(PdfName::new("Resources"))
            .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
        if let Object::Dictionary(res) = resources {
            let font_dict = res
                .map
                .entry(PdfName::new("Font"))
                .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
            if let Object::Dictionary(fonts) = font_dict {
                let mut font_entry = PdfDictionary::new();
                font_entry.insert("Type", PdfName::new("Font"));
                font_entry.insert("Subtype", PdfName::new("Type1"));
                font_entry.insert("BaseFont", PdfName::new(font_name));
                fonts.insert("F_BATES", font_entry);
            }
        }
    }

    Ok(next_num)
}

/// Applies continuous sequential Bates numbering across a batch of documents (FR-18.3.1, FR-18.3.4).
///
/// Returns the next unused Bates number after the final document.
pub fn apply_bates_numbering_batch(
    docs: &mut [PdfDocument],
    options: &BatesOptions,
) -> Result<u32> {
    let mut current_opts = options.clone();
    for doc in docs {
        current_opts.start_num = apply_bates_numbering_with_options(doc, &current_opts)?;
    }
    Ok(current_opts.start_num)
}

/// Applies sequential Bates numbering across all pages in the document (FR-18.3.1, FR-18.3.2).
pub fn apply_bates_numbering(
    doc: &mut PdfDocument,
    prefix: &str,
    start_num: u32,
    digits: usize,
    suffix: &str,
) -> Result<()> {
    let options = BatesOptions {
        prefix: prefix.to_string(),
        start_num,
        digits,
        suffix: suffix.to_string(),
        ..Default::default()
    };
    let _ = apply_bates_numbering_with_options(doc, &options)?;
    Ok(())
}

fn escape_pdf_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bates_escapes_pdf_literal_chars() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        apply_bates_numbering(&mut doc, "DOC(A)\\", 7, 4, ")\r\n").expect("apply bates");

        let content = doc.get_page_content(0).expect("page content");
        let content_str = String::from_utf8_lossy(&content);
        assert!(content_str.contains(r"(DOC\(A\)\\0007\)\r\n) Tj"));
    }

    #[test]
    fn test_bates_positions_and_batch_continuity() {
        let mut d1 = PdfDocument::new();
        d1.add_blank_page(612.0, 792.0);
        d1.add_blank_page(612.0, 792.0);
        let mut d2 = PdfDocument::new();
        d2.add_blank_page(612.0, 792.0);

        let opts = BatesOptions {
            prefix: "EX-".into(),
            start_num: 10,
            digits: 4,
            suffix: "-A".into(),
            position: BatesPosition::TopLeft,
            ..Default::default()
        };
        let mut docs = [d1, d2];
        let next = apply_bates_numbering_batch(&mut docs, &opts).expect("batch bates");
        assert_eq!(next, 13);

        let c0 = String::from_utf8_lossy(&docs[0].get_page_content(0).unwrap()).into_owned();
        let c1 = String::from_utf8_lossy(&docs[0].get_page_content(1).unwrap()).into_owned();
        let c2 = String::from_utf8_lossy(&docs[1].get_page_content(0).unwrap()).into_owned();
        assert!(c0.contains("EX-0010-A") && c0.contains("762.00 Tm"));
        assert!(c1.contains("EX-0011-A"));
        assert!(c2.contains("EX-0012-A"));

        assert_eq!(remove_bates_numbering(&mut docs[0]).unwrap(), 2);
        assert!(docs[0].get_page_content(0).unwrap_or_default().is_empty());
    }
}
