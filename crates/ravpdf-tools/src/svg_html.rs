//! SVG and HTML/CSS to PDF Import Converters.
//!
//! Traceability:
//! - FR-03.1.4 (Import SVG files to PDF via `resvg`)
//! - FR-03.1.5 (Import HTML/CSS web pages to PDF with link preservation via `scraper`)

use anyhow::{anyhow, Result};
use ravpdf_annot::{add_annotation_to_page, Annotation};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};
use ravpdf_edit::{create_pdf_from_text, TextPdfOptions};
use scraper::{Html, Selector};

/// Renders an SVG document via `resvg` and embeds it as a PDF page sized to the SVG viewBox (FR-03.1.4).
pub fn create_pdf_from_svg(svg_bytes: &[u8], dpi: f32) -> Result<PdfDocument> {
    let mut opt = resvg::usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();

    let tree = resvg::usvg::Tree::from_data(svg_bytes, &opt)
        .map_err(|e| anyhow!("Failed to parse SVG document: {}", e))?;

    let size = tree.size();
    let page_w = (size.width() as f64).max(1.0);
    let page_h = (size.height() as f64).max(1.0);
    let scale = (dpi / 72.0).clamp(0.5, 8.0);
    let px_w = (page_w as f32 * scale).ceil().max(1.0) as u32;
    let px_h = (page_h as f32 * scale).ceil().max(1.0) as u32;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(px_w, px_h).ok_or_else(|| {
        anyhow!(
            "Failed to allocate pixmap ({}x{}) for SVG render",
            px_w,
            px_h
        )
    })?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);

    let transform = resvg::tiny_skia::Transform::from_scale(
        px_w as f32 / size.width().max(1.0),
        px_h as f32 / size.height().max(1.0),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // Convert premultiplied RGBA (over white) to packed RGB24 for DeviceRGB XObject
    let mut rgb = Vec::with_capacity((px_w * px_h * 3) as usize);
    for px in pixmap.pixels() {
        rgb.push(px.red());
        rgb.push(px.green());
        rgb.push(px.blue());
    }

    let mut doc = PdfDocument::new();
    let mut img_dict = PdfDictionary::new();
    img_dict.insert("Type", PdfName::new("XObject"));
    img_dict.insert("Subtype", PdfName::new("Image"));
    img_dict.insert("Width", Object::Integer(px_w as i64));
    img_dict.insert("Height", Object::Integer(px_h as i64));
    img_dict.insert("ColorSpace", PdfName::new("DeviceRGB"));
    img_dict.insert("BitsPerComponent", Object::Integer(8));
    let mut img_stream = PdfStream::with_plain_data(img_dict, rgb);
    let _ = img_stream.compress_flate();

    let img_id = doc.next_object_id();
    doc.objects.insert(img_id, Object::Stream(img_stream));

    let content = format!("q {:.3} 0 0 {:.3} 0 0 cm /Im0 Do Q\n", page_w, page_h);
    doc.add_page_with_content(page_w, page_h, content.into_bytes());
    let pid = doc.page_ids()[0];

    let mut xobj = PdfDictionary::new();
    xobj.insert("Im0", Object::Reference(img_id));
    let mut resources = PdfDictionary::new();
    resources.insert("XObject", Object::Dictionary(xobj));
    if let Some(pd) = doc.get_object_mut(pid).and_then(Object::as_dict_mut) {
        pd.insert("Resources", Object::Dictionary(resources));
    }

    Ok(doc)
}

/// Converts HTML/CSS markup into a PDF document while preserving `<a href="...">` hyperlinks
/// as clickable PDF `/Subtype /Link` URI annotations (FR-03.1.5).
pub fn create_pdf_from_html(html: &str, options: &TextPdfOptions) -> Result<PdfDocument> {
    let parsed = Html::parse_document(html);

    let title_sel = Selector::parse("title").expect("valid title selector");
    let body_sel = Selector::parse("body").expect("valid body selector");
    let link_sel = Selector::parse("a[href]").expect("valid link selector");

    let doc_title = parsed
        .select(&title_sel)
        .next()
        .map(|el| el.text().collect::<Vec<_>>().join(" ").trim().to_string())
        .filter(|s| !s.is_empty());

    let mut lines = Vec::new();
    if let Some(ref title) = doc_title {
        lines.push(title.clone());
        lines.push(String::new());
    }

    let body_root = parsed
        .select(&body_sel)
        .next()
        .unwrap_or_else(|| parsed.root_element());
    let raw_text = body_root.text().collect::<Vec<_>>().join(" ");
    for chunk in raw_text.split('\n') {
        let trimmed = chunk.split_whitespace().collect::<Vec<_>>().join(" ");
        if !trimmed.is_empty() {
            lines.push(trimmed);
        }
    }

    let mut links: Vec<(String, String)> = Vec::new();
    for a in parsed.select(&link_sel) {
        if let Some(href) = a.value().attr("href") {
            let href = href.trim();
            if href.starts_with("http://")
                || href.starts_with("https://")
                || href.starts_with("mailto:")
            {
                let label = a.text().collect::<Vec<_>>().join(" ").trim().to_string();
                let label = if label.is_empty() {
                    href.to_string()
                } else {
                    label
                };
                links.push((label, href.to_string()));
            }
        }
    }

    let plain = lines.join("\n");
    let mut doc = create_pdf_from_text(&plain, options)?;
    if let Some(title) = doc_title {
        let _ = crate::metadata::set_document_info(
            &mut doc,
            &crate::metadata::DocumentInfo {
                title: Some(title),
                ..Default::default()
            },
        );
    }

    // Attach clickable PDF Link URI annotations at the bottom of page 1 (or a dedicated Links page)
    if !links.is_empty() {
        let (page_w, page_h) = options.page_size;
        let margin = options.margin;
        let mut content = String::from("BT /F1 12 Tf 72 720 Td (Document Links) Tj ET\n");
        let page_idx = doc.page_count();
        doc.add_blank_page(page_w, page_h);

        let mut y = page_h - margin - 40.0;
        for (label, href) in links.iter().take(30) {
            if y < margin + 20.0 {
                break;
            }
            let escaped = format!("{} ({})", label, href)
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            content.push_str(&format!(
                "BT /F1 10 Tf {:.1} {:.1} Td ({}) Tj ET\n",
                margin, y, escaped
            ));
            let link_annot = Annotation::new_link_uri(
                [margin, y - 2.0, page_w - margin, y + 12.0],
                href.clone(),
            );
            let _ = add_annotation_to_page(&mut doc, page_idx, &link_annot);
            y -= 18.0;
        }

        let pid = doc.page_ids()[page_idx];
        let mut f1 = PdfDictionary::new();
        f1.insert("Type", PdfName::new("Font"));
        f1.insert("Subtype", PdfName::new("Type1"));
        f1.insert("BaseFont", PdfName::new("Helvetica"));
        let mut fonts = PdfDictionary::new();
        fonts.insert("F1", Object::Dictionary(f1));
        let mut res = PdfDictionary::new();
        res.insert("Font", Object::Dictionary(fonts));

        let c_id = doc.next_object_id();
        doc.objects.insert(
            c_id,
            Object::Stream(PdfStream::with_plain_data(
                PdfDictionary::new(),
                content.into_bytes(),
            )),
        );
        if let Some(pd) = doc.get_object_mut(pid).and_then(Object::as_dict_mut) {
            pd.insert("Contents", Object::Reference(c_id));
            pd.insert("Resources", Object::Dictionary(res));
        }
    }

    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_annot::{get_page_annotations, AnnotationType, LinkAction};

    #[test]
    fn test_create_pdf_from_svg_and_html_with_links() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
            <rect x="0" y="0" width="120" height="80" fill="white"/>
            <rect x="10" y="10" width="100" height="60" fill="blue"/>
        </svg>"#;
        let svg_doc = create_pdf_from_svg(svg, 72.0).expect("svg to pdf");
        assert_eq!(svg_doc.page_count(), 1);

        let html = r#"<!doctype html><html><head><title>Spec Page</title></head>
            <body><h1>Heading</h1><p>Read <a href="https://example.org/spec">the spec</a>.</p></body></html>"#;
        let html_doc = create_pdf_from_html(html, &TextPdfOptions::default()).expect("html to pdf");
        assert!(html_doc.page_count() >= 2);
        let annots = get_page_annotations(&html_doc, html_doc.page_count() - 1).expect("annots");
        assert!(annots.iter().any(|a| matches!(
            &a.annot_type,
            AnnotationType::Link {
                action: LinkAction::Uri(u),
                ..
            } if u == "https://example.org/spec"
        )));
    }
}
