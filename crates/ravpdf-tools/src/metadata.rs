//! Document Metadata and Properties conforming to ISO 32000-1 Section 14.3.3.
//!
//! Traceability: FR-33.1 - FR-33.3.

use chrono::Utc;
use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, PdfString};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocumentInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub mod_date: Option<String>,
}

/// Reads the `/Info` metadata dictionary from the PDF document.
pub fn get_document_info(doc: &PdfDocument) -> Result<DocumentInfo> {
    let info_id = match doc.info_id {
        Some(id) => id,
        None => return Ok(DocumentInfo::default()),
    };

    let dict = doc
        .objects
        .get(&info_id)
        .and_then(Object::as_dict)
        .ok_or_else(|| PdfError::InvalidStructure("Missing /Info object".into()))?;

    Ok(DocumentInfo {
        title: dict.get_str("Title"),
        author: dict.get_str("Author"),
        subject: dict.get_str("Subject"),
        keywords: dict.get_str("Keywords"),
        creator: dict.get_str("Creator"),
        producer: dict.get_str("Producer"),
        creation_date: dict.get_str("CreationDate"),
        mod_date: dict.get_str("ModDate"),
    })
}

/// Sets or updates the `/Info` metadata dictionary.
pub fn set_document_info(doc: &mut PdfDocument, info: &DocumentInfo) -> Result<()> {
    let info_id = doc.info_id.unwrap_or_else(|| {
        let id = doc.next_object_id();
        doc.info_id = Some(id);
        doc.trailer.insert("Info", id);
        id
    });

    let mut dict = doc
        .objects
        .get(&info_id)
        .and_then(Object::as_dict)
        .cloned()
        .unwrap_or_default();

    if let Some(ref t) = info.title {
        dict.insert("Title", PdfString::from_str(t));
    } else {
        dict.remove("Title");
    }
    if let Some(ref a) = info.author {
        dict.insert("Author", PdfString::from_str(a));
    } else {
        dict.remove("Author");
    }
    if let Some(ref s) = info.subject {
        dict.insert("Subject", PdfString::from_str(s));
    } else {
        dict.remove("Subject");
    }
    if let Some(ref k) = info.keywords {
        dict.insert("Keywords", PdfString::from_str(k));
    } else {
        dict.remove("Keywords");
    }
    dict.insert(
        "Creator",
        PdfString::from_str(info.creator.as_deref().unwrap_or("RavPDF")),
    );
    dict.insert(
        "Producer",
        PdfString::from_str(info.producer.as_deref().unwrap_or("RavPDF 1.0 (Rust)")),
    );

    let now_str = Utc::now().format("D:%Y%m%d%H%M%SZ").to_string();
    dict.insert(
        "ModDate",
        PdfString::from_str(info.mod_date.as_deref().unwrap_or(&now_str)),
    );
    dict.insert(
        "CreationDate",
        PdfString::from_str(info.creation_date.as_deref().unwrap_or(&now_str)),
    );

    doc.objects.insert(info_id, Object::Dictionary(dict));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::object::PdfDictionary;

    #[test]
    fn test_set_document_info_preserves_custom_keys_and_mod_date() {
        let mut doc = PdfDocument::new();
        let info_id = doc.next_object_id();
        doc.info_id = Some(info_id);
        doc.trailer.insert("Info", info_id);

        let mut initial = PdfDictionary::new();
        initial.insert("Title", PdfString::from_str("Old Title"));
        initial.insert("CustomKey", PdfString::from_str("Preserve Me"));
        initial.insert("Trapped", ravpdf_core::object::PdfName::new("False"));
        doc.objects.insert(info_id, Object::Dictionary(initial));

        let updated = DocumentInfo {
            title: Some("New Title".into()),
            mod_date: Some("D:20250102030405Z".into()),
            creation_date: Some("D:20240101000000Z".into()),
            ..Default::default()
        };
        set_document_info(&mut doc, &updated).expect("set doc info");

        let dict = doc
            .objects
            .get(&info_id)
            .and_then(Object::as_dict)
            .expect("info dict");
        assert_eq!(dict.get_str("Title").as_deref(), Some("New Title"));
        assert_eq!(dict.get_str("CustomKey").as_deref(), Some("Preserve Me"));
        assert_eq!(dict.get_name("Trapped"), Some("False"));
        assert_eq!(
            dict.get_str("ModDate").as_deref(),
            Some("D:20250102030405Z")
        );
        assert_eq!(
            dict.get_str("CreationDate").as_deref(),
            Some("D:20240101000000Z")
        );
    }
}
