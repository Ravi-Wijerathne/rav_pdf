//! Bates Numbering for legal production conforming to ISO 32000-1.
//!
//! Traceability: FR-18.4, FR-37.2 (ravpdf bates).

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

/// Applies sequential Bates numbering across all pages in the document.
pub fn apply_bates_numbering(
    doc: &mut PdfDocument,
    prefix: &str,
    start_num: u32,
    digits: usize,
    suffix: &str,
) -> Result<()> {
    let page_ids = doc.page_ids();

    for (i, &page_id) in page_ids.iter().enumerate() {
        let bates_number = start_num + (i as u32);
        let bates_str = format!(
            "{}{:0width$}{}",
            prefix,
            bates_number,
            suffix,
            width = digits
        );

        let page = match doc.get_page(i) {
            Some(p) => p,
            None => continue,
        };

        let width = (page.crop_box[2] - page.crop_box[0]).abs();
        let x = width - 130.0;
        let y = 30.0; // 30 points above bottom edge

        let escaped_bates = escape_pdf_literal(&bates_str);
        let bates_cmd = format!(
            "\nq\nBT\n/F_BATES 10 Tf\n0 0 0 rg\n{:.2} {:.2} Td\n({}) Tj\nET\nQ\n",
            x, y, escaped_bates
        );

        let stream_id = doc.next_object_id();
        let mut stream = PdfStream::with_plain_data(PdfDictionary::new(), bates_cmd.into_bytes());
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

        // Add standard font to Resources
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
                if !fonts.contains_key("F_BATES") {
                    let mut font_entry = PdfDictionary::new();
                    font_entry.insert("Type", PdfName::new("Font"));
                    font_entry.insert("Subtype", PdfName::new("Type1"));
                    font_entry.insert("BaseFont", PdfName::new("Courier-Bold"));
                    fonts.insert("F_BATES", font_entry);
                }
            }
        }
    }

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
}
