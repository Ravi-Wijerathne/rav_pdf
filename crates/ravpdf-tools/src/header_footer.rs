//! Headers and Footers implementation conforming to ISO 32000-1.
//!
//! Traceability: FR-18.1.1 - FR-18.1.5.

use chrono::Utc;
use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfStream};
use serde::{Deserialize, Serialize};

const HEADER_FOOTER_TAG: &str = "HeaderFooter";

/// Page selection filter shared by Headers/Footers, Watermarks, and Bates Numbering (FR-18.1.4, FR-18.2.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageSelection {
    #[default]
    All,
    /// Odd-numbered 1-based pages (1, 3, 5, ...).
    Odd,
    /// Even-numbered 1-based pages (2, 4, 6, ...).
    Even,
    /// Specific 1-based page numbers.
    Range(Vec<usize>),
}

impl PageSelection {
    /// Returns true if the 0-based `page_index` matches this selection.
    pub fn matches_page(&self, page_index: usize) -> bool {
        let page_num = page_index + 1;
        match self {
            Self::All => true,
            Self::Odd => page_num % 2 == 1,
            Self::Even => page_num % 2 == 0,
            Self::Range(pages) => pages.contains(&page_num),
        }
    }
}

/// Configuration for adding headers and footers to document pages (FR-18.1.1 - FR-18.1.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeaderFooterConfig {
    pub left_header: Option<String>,
    pub center_header: Option<String>,
    pub right_header: Option<String>,
    pub left_footer: Option<String>,
    pub center_footer: Option<String>,
    pub right_footer: Option<String>,
    pub font_size: f64,
    pub color: (f32, f32, f32),
    pub top_margin: f64,
    pub bottom_margin: f64,
    pub side_margin: f64,
}

impl Default for HeaderFooterConfig {
    fn default() -> Self {
        Self {
            left_header: None,
            center_header: None,
            right_header: None,
            left_footer: None,
            center_footer: Some("Page <<Page>> of <<TotalPages>>".into()),
            right_footer: None,
            font_size: 9.0,
            color: (0.3, 0.3, 0.3), // Subdued dark gray
            top_margin: 30.0,
            bottom_margin: 25.0,
            side_margin: 36.0,
        }
    }
}

/// Extended options for Headers and Footers including font selection and page range filtering (FR-18.1.3 - FR-18.1.5).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeaderFooterOptions {
    pub config: HeaderFooterConfig,
    /// Standard PDF Type1 base font name (e.g., `Helvetica`, `Times-Roman`, `Courier`).
    pub font_name: String,
    pub pages: PageSelection,
    pub title: Option<String>,
    pub author: Option<String>,
}

impl Default for HeaderFooterOptions {
    fn default() -> Self {
        Self {
            config: HeaderFooterConfig::default(),
            font_name: "Helvetica".into(),
            pages: PageSelection::All,
            title: None,
            author: None,
        }
    }
}

/// Removes all previously applied RavPDF header/footer content streams (FR-18.1.5).
///
/// Returns the number of header/footer streams removed.
pub fn remove_headers_and_footers(doc: &mut PdfDocument) -> Result<usize> {
    remove_tagged_streams(doc, HEADER_FOOTER_TAG)
}

/// Shared helper to unlink and delete content streams tagged with `/RavPdfTag /<tag>`.
pub(crate) fn remove_tagged_streams(doc: &mut PdfDocument, tag: &str) -> Result<usize> {
    let page_ids = doc.page_ids();
    let mut removed_ids: Vec<ObjectId> = Vec::new();

    for page_id in page_ids {
        let is_tagged = |d: &PdfDocument, obj: &Object| -> bool {
            d.resolve(obj)
                .and_then(|o| o.as_stream())
                .and_then(|s| s.dict.get_name("RavPdfTag"))
                == Some(tag)
        };

        let contents_entry = doc
            .get_object(page_id)
            .and_then(Object::as_dict)
            .and_then(|pd| pd.get("Contents"))
            .cloned();

        match contents_entry {
            Some(Object::Reference(cid)) => {
                if doc
                    .get_object(cid)
                    .and_then(Object::as_stream)
                    .and_then(|s| s.dict.get_name("RavPdfTag"))
                    == Some(tag)
                {
                    removed_ids.push(cid);
                    if let Some(pd) = doc.get_object_mut(page_id).and_then(Object::as_dict_mut) {
                        pd.remove("Contents");
                    }
                } else if let Some(arr) = doc
                    .get_object(cid)
                    .and_then(Object::as_array)
                    .map(|a| a.to_vec())
                {
                    let mut kept = Vec::new();
                    for item in arr {
                        if is_tagged(doc, &item) {
                            if let Some(rid) = item.as_reference() {
                                removed_ids.push(rid);
                            }
                        } else {
                            kept.push(item);
                        }
                    }
                    if let Some(Object::Array(a)) = doc.get_object_mut(cid) {
                        *a = kept;
                    }
                }
            }
            Some(Object::Array(arr)) => {
                let mut kept = Vec::new();
                for item in arr {
                    if is_tagged(doc, &item) {
                        if let Some(rid) = item.as_reference() {
                            removed_ids.push(rid);
                        }
                    } else {
                        kept.push(item);
                    }
                }
                if let Some(pd) = doc.get_object_mut(page_id).and_then(Object::as_dict_mut) {
                    if kept.is_empty() {
                        pd.remove("Contents");
                    } else {
                        pd.insert("Contents", Object::Array(kept));
                    }
                }
            }
            _ => {}
        }
    }

    let removed_count = removed_ids.len();
    for id in removed_ids {
        doc.objects.remove(&id);
    }
    Ok(removed_count)
}

/// Replaces existing headers and footers with a new configuration (FR-18.1.5).
pub fn update_headers_and_footers(
    doc: &mut PdfDocument,
    options: &HeaderFooterOptions,
) -> Result<usize> {
    let _ = remove_headers_and_footers(doc)?;
    apply_headers_and_footers_with_options(doc, options)
}

/// Applies headers and footers using extended font and page-range options (FR-18.1.1 - FR-18.1.4).
///
/// Returns the number of pages modified.
pub fn apply_headers_and_footers_with_options(
    doc: &mut PdfDocument,
    options: &HeaderFooterOptions,
) -> Result<usize> {
    let config = &options.config;
    if !config.font_size.is_finite() || config.font_size <= 0.0 {
        return Err(PdfError::InvalidStructure(
            "Header/footer font size must be positive".into(),
        ));
    }
    let font_name = options.font_name.trim();
    if font_name.is_empty() {
        return Err(PdfError::InvalidStructure(
            "Header/footer font name cannot be empty".into(),
        ));
    }

    let total_pages = doc.page_count();
    let date_str = Utc::now().format("%Y-%m-%d").to_string();
    let title_str = options.title.as_deref().unwrap_or("Document");
    let author_str = options.author.as_deref().unwrap_or("");
    let page_ids = doc.page_ids();
    let mut applied = 0;

    for (i, &page_id) in page_ids.iter().enumerate() {
        if !options.pages.matches_page(i) {
            continue;
        }
        let page = match doc.get_page(i) {
            Some(p) => p,
            None => continue,
        };

        let page_num = (i + 1).to_string();
        let total_str = total_pages.to_string();
        let width = (page.crop_box[2] - page.crop_box[0]).abs();
        let height = (page.crop_box[3] - page.crop_box[1]).abs();

        let replace_tokens = |tmpl: &str| -> String {
            tmpl.replace("<<Page>>", &page_num)
                .replace("<<TotalPages>>", &total_str)
                .replace("<<Date>>", &date_str)
                .replace("<<Title>>", title_str)
                .replace("<<Author>>", author_str)
        };

        let mut commands = Vec::new();
        commands.push(format!(
            "q\nBT\n/F_HF {:.2} Tf\n{:.3} {:.3} {:.3} rg\n",
            config.font_size, config.color.0, config.color.1, config.color.2
        ));

        // Top Header
        let header_y = height - config.top_margin;
        if let Some(ref left) = config.left_header {
            let text = replace_tokens(left);
            commands.push(format!(
                "1 0 0 1 {:.2} {:.2} Tm ({}) Tj\n",
                config.side_margin,
                header_y,
                escape_pdf_text(&text)
            ));
        }
        if let Some(ref center) = config.center_header {
            let text = replace_tokens(center);
            let est_w = (text.len() as f64) * config.font_size * 0.55;
            let cx = (width - est_w) * 0.5;
            commands.push(format!(
                "1 0 0 1 {:.2} {:.2} Tm ({}) Tj\n",
                cx,
                header_y,
                escape_pdf_text(&text)
            ));
        }
        if let Some(ref right) = config.right_header {
            let text = replace_tokens(right);
            let est_w = (text.len() as f64) * config.font_size * 0.55;
            let rx = width - config.side_margin - est_w;
            commands.push(format!(
                "1 0 0 1 {:.2} {:.2} Tm ({}) Tj\n",
                rx,
                header_y,
                escape_pdf_text(&text)
            ));
        }

        // Bottom Footer
        let footer_y = config.bottom_margin;
        if let Some(ref left) = config.left_footer {
            let text = replace_tokens(left);
            commands.push(format!(
                "1 0 0 1 {:.2} {:.2} Tm ({}) Tj\n",
                config.side_margin,
                footer_y,
                escape_pdf_text(&text)
            ));
        }
        if let Some(ref center) = config.center_footer {
            let text = replace_tokens(center);
            let est_w = (text.len() as f64) * config.font_size * 0.55;
            let cx = (width - est_w) * 0.5;
            commands.push(format!(
                "1 0 0 1 {:.2} {:.2} Tm ({}) Tj\n",
                cx,
                footer_y,
                escape_pdf_text(&text)
            ));
        }
        if let Some(ref right) = config.right_footer {
            let text = replace_tokens(right);
            let est_w = (text.len() as f64) * config.font_size * 0.55;
            let rx = width - config.side_margin - est_w;
            commands.push(format!(
                "1 0 0 1 {:.2} {:.2} Tm ({}) Tj\n",
                rx,
                footer_y,
                escape_pdf_text(&text)
            ));
        }

        commands.push("ET\nQ\n".into());
        let stream_bytes = commands.concat().into_bytes();

        let stream_id = doc.next_object_id();
        let mut s_dict = PdfDictionary::new();
        s_dict.insert("RavPdfTag", PdfName::new(HEADER_FOOTER_TAG));
        let mut stream = PdfStream::with_plain_data(s_dict, stream_bytes);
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
                fonts.insert("F_HF", font_entry);
            }
        }
        applied += 1;
    }

    Ok(applied)
}

/// Applies headers and footers to all pages in the document (FR-18.1.1, FR-18.1.2).
pub fn apply_headers_and_footers(
    doc: &mut PdfDocument,
    config: &HeaderFooterConfig,
    title: Option<&str>,
    author: Option<&str>,
) -> Result<()> {
    let options = HeaderFooterOptions {
        config: config.clone(),
        font_name: "Helvetica".into(),
        pages: PageSelection::All,
        title: title.map(ToOwned::to_owned),
        author: author.map(ToOwned::to_owned),
    };
    let _ = apply_headers_and_footers_with_options(doc, &options)?;
    Ok(())
}

fn escape_pdf_text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\\' => out.push_str("\\\\"),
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
    fn test_apply_headers_and_footers() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        doc.add_blank_page(612.0, 792.0);

        let config = HeaderFooterConfig {
            center_header: Some("CONFIDENTIAL - <<Title>>".into()),
            center_footer: Some("Page <<Page>> of <<TotalPages>>".into()),
            ..Default::default()
        };

        apply_headers_and_footers(&mut doc, &config, Some("Project Plan"), None).expect("apply");

        let p1_content = doc.get_page_content(0).expect("content p1");
        let p1_str = String::from_utf8_lossy(&p1_content);
        assert!(p1_str.contains("Page 1 of 2"));
        assert!(p1_str.contains("CONFIDENTIAL - Project Plan"));
    }

    #[test]
    fn test_headers_and_footers_use_absolute_tm() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let config = HeaderFooterConfig {
            left_header: Some("LH".into()),
            center_header: Some("CH".into()),
            right_header: Some("RH".into()),
            left_footer: Some("LF".into()),
            center_footer: Some("CF".into()),
            right_footer: Some("RF".into()),
            ..Default::default()
        };

        apply_headers_and_footers(&mut doc, &config, None, None).expect("apply all slots");

        let p1_content = doc.get_page_content(0).expect("content p1");
        let p1_str = String::from_utf8_lossy(&p1_content);
        assert_eq!(p1_str.matches("1 0 0 1 ").count(), 6);
        assert_eq!(p1_str.matches(" Tm (").count(), 6);
        assert!(!p1_str.contains(" Td "));
        assert!(p1_str.contains("1 0 0 1 36.00 762.00 Tm (LH) Tj"));
        assert!(p1_str.contains("1 0 0 1 36.00 25.00 Tm (LF) Tj"));
    }

    #[test]
    fn test_headers_footers_page_selection_update_and_remove() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        doc.add_blank_page(612.0, 792.0);
        doc.add_blank_page(612.0, 792.0);

        let opts = HeaderFooterOptions {
            config: HeaderFooterConfig {
                left_header: Some("ODD-HDR".into()),
                center_footer: None,
                ..Default::default()
            },
            font_name: "Times-Roman".into(),
            pages: PageSelection::Odd,
            title: Some("Spec".into()),
            author: Some("QA".into()),
        };

        assert_eq!(
            apply_headers_and_footers_with_options(&mut doc, &opts).expect("apply odd"),
            2
        );
        assert!(String::from_utf8_lossy(&doc.get_page_content(0).unwrap()).contains("ODD-HDR"));
        assert!(doc.get_page_content(1).unwrap_or_default().is_empty());
        assert!(String::from_utf8_lossy(&doc.get_page_content(2).unwrap()).contains("ODD-HDR"));

        let new_opts = HeaderFooterOptions {
            config: HeaderFooterConfig {
                right_footer: Some("UPDATED-<<Page>>".into()),
                center_footer: None,
                ..Default::default()
            },
            pages: PageSelection::Range(vec![2]),
            ..Default::default()
        };
        assert_eq!(
            update_headers_and_footers(&mut doc, &new_opts).expect("update"),
            1
        );
        assert!(doc.get_page_content(0).unwrap_or_default().is_empty());
        assert!(String::from_utf8_lossy(&doc.get_page_content(1).unwrap()).contains("UPDATED-2"));

        assert_eq!(remove_headers_and_footers(&mut doc).expect("remove"), 1);
        assert!(doc.get_page_content(1).unwrap_or_default().is_empty());
    }
}
