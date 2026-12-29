//! Form Flattening conforming to ISO 32000-1.
//!
//! Traceability: FR-11.6, FR-37.2 (ravpdf flatten).

use crate::field::{get_form_fields, FormFieldType};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::Result;
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

fn escape_pdf_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

fn ensure_font_f1(page_dict: &mut PdfDictionary) {
    let resources = page_dict
        .map
        .entry(PdfName::new("Resources"))
        .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));

    if let Object::Dictionary(res_dict) = resources {
        let fonts = res_dict
            .map
            .entry(PdfName::new("Font"))
            .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));

        if let Object::Dictionary(font_dict) = fonts {
            if !font_dict.contains_key("F1") {
                let mut f1 = PdfDictionary::new();
                f1.insert("Type", PdfName::new("Font"));
                f1.insert("Subtype", PdfName::new("Type1"));
                f1.insert("BaseFont", PdfName::new("Helvetica"));
                font_dict.insert("F1", f1);
            }
        }
    }
}

/// Flattens all interactive form fields into permanent page content and removes AcroForms.
pub fn flatten_form(doc: &mut PdfDocument) -> Result<()> {
    let fields = get_form_fields(doc)?;
    let page_ids = doc.page_ids();

    for field in &fields {
        // Locate page containing this widget (remove from /Annots even when value is None)
        let mut target_page_idx = None;
        for (idx, &p_id) in page_ids.iter().enumerate() {
            if let Some(p_dict) = doc.objects.get(&p_id).and_then(Object::as_dict) {
                if let Some(annots) = p_dict.get_array("Annots") {
                    if annots.iter().any(|a| a.as_reference() == field.id) {
                        target_page_idx = Some(idx);
                        break;
                    }
                }
            }
        }

        if let Some(idx) = target_page_idx {
            let page_id = page_ids[idx];

            if let Some(ref val) = field.value {
                let x = field.rect[0] + 2.0;
                let y = field.rect[1] + 2.0;
                let text_val = match field.field_type {
                    FormFieldType::Checkbox => {
                        if val == "Yes" {
                            "[X]"
                        } else {
                            "[ ]"
                        }
                    }
                    _ => val.as_str(),
                };

                let escaped = escape_pdf_literal(text_val);
                let stream_cmd = format!(
                    "\nq\nBT\n/F1 10 Tf\n0 0 0 rg\n{:.2} {:.2} Td\n({}) Tj\nET\nQ\n",
                    x, y, escaped
                );

                let stream_id = doc.next_object_id();
                let mut stream =
                    PdfStream::with_plain_data(PdfDictionary::new(), stream_cmd.into_bytes());
                let _ = stream.compress_flate();
                doc.objects.insert(stream_id, Object::Stream(stream));

                if let Some(p_dict) = doc
                    .objects
                    .get_mut(&page_id)
                    .and_then(Object::as_dict_mut)
                {
                    match p_dict.get_mut("Contents") {
                        Some(Object::Array(arr)) => {
                            arr.push(Object::Reference(stream_id));
                        }
                        Some(Object::Reference(orig)) => {
                            let orig_id = *orig;
                            p_dict.insert(
                                "Contents",
                                vec![Object::Reference(orig_id), Object::Reference(stream_id)],
                            );
                        }
                        _ => {
                            p_dict.insert("Contents", stream_id);
                        }
                    }
                    ensure_font_f1(p_dict);
                }
            }

            // Always remove widget reference from page /Annots to prevent dangling refs
            if let Some(field_id) = field.id {
                if let Some(p_dict) = doc
                    .objects
                    .get_mut(&page_id)
                    .and_then(Object::as_dict_mut)
                {
                    if let Some(annots) = p_dict.get_array_mut("Annots") {
                        annots.retain(|a| a.as_reference() != Some(field_id));
                    }
                }
            }
        }

        // Remove field object itself
        if let Some(field_id) = field.id {
            doc.objects.remove(&field_id);
        }
    }

    // Remove /AcroForm from catalog
    let root_id = doc.root_id;
    if let Some(catalog) = doc
        .objects
        .get_mut(&root_id)
        .and_then(Object::as_dict_mut)
    {
        catalog.remove("AcroForm");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field::{add_form_field, FormField};

    #[test]
    fn test_flatten_escapes_text_registers_font_and_cleans_annots() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let mut filled = FormField::new_text("Parens", [50.0, 700.0, 200.0, 720.0]);
        filled.value = Some("A(B)\\C".into());
        add_form_field(&mut doc, 0, &filled).expect("add filled field");

        let empty = FormField::new_text("EmptyField", [50.0, 650.0, 200.0, 670.0]);
        add_form_field(&mut doc, 0, &empty).expect("add empty field");

        flatten_form(&mut doc).expect("flatten form");

        let content = String::from_utf8_lossy(&doc.get_page_content(0).unwrap()).into_owned();
        assert!(content.contains("(A\\(B\\)\\\\C) Tj"), "must escape PDF literal: {}", content);

        let page_id = doc.page_ids()[0];
        let page_dict = doc.objects.get(&page_id).unwrap().as_dict().unwrap();
        let fonts = page_dict
            .get_dict("Resources")
            .and_then(|r| r.get_dict("Font"))
            .expect("Resources/Font registered");
        assert!(fonts.contains_key("F1"));
        assert!(page_dict.get_array("Annots").map_or(true, |a| a.is_empty()));
    }
}
