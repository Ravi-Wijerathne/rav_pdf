//! Watermarking operations conforming to ISO 32000-1 Clause 8.11 and Section 14.8.
//!
//! Traceability: FR-18.2.1 - FR-18.2.6, FR-37.2 (ravpdf watermark).

use std::path::Path;

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfStream, PdfString};
use serde::{Deserialize, Serialize};

use crate::header_footer::{remove_tagged_streams, PageSelection};

const WATERMARK_TAG: &str = "Watermark";

/// Placement layer relative to existing page content (FR-18.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WatermarkLayer {
    /// Draw watermark behind existing page contents.
    Behind,
    /// Draw watermark in front of existing page contents.
    #[default]
    InFront,
}

/// Anchor position for a text or image watermark (FR-18.2.1, FR-18.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum WatermarkPosition {
    #[default]
    Center,
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    Custom {
        x: f64,
        y: f64,
    },
}

impl WatermarkPosition {
    fn resolve_center(&self, page_w: f64, page_h: f64, item_w: f64, item_h: f64) -> (f64, f64) {
        let margin = 36.0;
        match *self {
            Self::Center => (page_w * 0.5, page_h * 0.5),
            Self::TopLeft => (margin + item_w * 0.5, page_h - margin - item_h * 0.5),
            Self::TopCenter => (page_w * 0.5, page_h - margin - item_h * 0.5),
            Self::TopRight => (
                page_w - margin - item_w * 0.5,
                page_h - margin - item_h * 0.5,
            ),
            Self::BottomLeft => (margin + item_w * 0.5, margin + item_h * 0.5),
            Self::BottomCenter => (page_w * 0.5, margin + item_h * 0.5),
            Self::BottomRight => (page_w - margin - item_w * 0.5, margin + item_h * 0.5),
            Self::Custom { x, y } => (x, y),
        }
    }
}

/// Extended options for text watermarks (FR-18.2.1, FR-18.2.3 - FR-18.2.6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextWatermarkOptions {
    pub text: String,
    pub font_name: String,
    pub font_size: f64,
    pub color: (f32, f32, f32),
    pub opacity: f32,
    pub angle_degrees: f64,
    pub position: WatermarkPosition,
    pub layer: WatermarkLayer,
    pub pages: PageSelection,
    pub appear_on_screen: bool,
    pub appear_when_printed: bool,
}

impl Default for TextWatermarkOptions {
    fn default() -> Self {
        Self {
            text: "WATERMARK".into(),
            font_name: "Helvetica-Bold".into(),
            font_size: 48.0,
            color: (0.6, 0.6, 0.6),
            opacity: 0.3,
            angle_degrees: 45.0,
            position: WatermarkPosition::Center,
            layer: WatermarkLayer::InFront,
            pages: PageSelection::All,
            appear_on_screen: true,
            appear_when_printed: true,
        }
    }
}

/// Options for image watermarks (FR-18.2.2 - FR-18.2.6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageWatermarkOptions {
    pub opacity: f32,
    pub scale: f64,
    pub angle_degrees: f64,
    pub position: WatermarkPosition,
    pub layer: WatermarkLayer,
    pub pages: PageSelection,
    pub appear_on_screen: bool,
    pub appear_when_printed: bool,
}

impl Default for ImageWatermarkOptions {
    fn default() -> Self {
        Self {
            opacity: 0.3,
            scale: 1.0,
            angle_degrees: 0.0,
            position: WatermarkPosition::Center,
            layer: WatermarkLayer::Behind,
            pages: PageSelection::All,
            appear_on_screen: true,
            appear_when_printed: true,
        }
    }
}

/// Removes all previously applied RavPDF watermark content streams (FR-18.2.5).
pub fn remove_watermarks(doc: &mut PdfDocument) -> Result<usize> {
    remove_tagged_streams(doc, WATERMARK_TAG)
}

/// Replaces existing watermarks with a new text watermark configuration (FR-18.2.5).
pub fn update_text_watermark(
    doc: &mut PdfDocument,
    options: &TextWatermarkOptions,
) -> Result<usize> {
    let _ = remove_watermarks(doc)?;
    apply_text_watermark_with_options(doc, options)
}

/// Registers an ISO 32000-1 Clause 8.11 Optional Content Group controlling View/Print visibility (FR-18.2.6).
fn ensure_visibility_ocg(
    doc: &mut PdfDocument,
    appear_on_screen: bool,
    appear_when_printed: bool,
) -> Option<ObjectId> {
    if appear_on_screen && appear_when_printed {
        return None;
    }

    let ocg_id = doc.next_object_id();
    let mut view_dict = PdfDictionary::new();
    view_dict.insert(
        "ViewState",
        PdfName::new(if appear_on_screen { "ON" } else { "OFF" }),
    );
    let mut print_dict = PdfDictionary::new();
    print_dict.insert(
        "PrintState",
        PdfName::new(if appear_when_printed { "ON" } else { "OFF" }),
    );
    let mut usage = PdfDictionary::new();
    usage.insert("View", Object::Dictionary(view_dict));
    usage.insert("Print", Object::Dictionary(print_dict));

    let mut ocg = PdfDictionary::new();
    ocg.insert("Type", PdfName::new("OCG"));
    ocg.insert("Name", PdfString::from_str("Watermark"));
    ocg.insert("Usage", Object::Dictionary(usage));
    doc.objects.insert(ocg_id, Object::Dictionary(ocg));

    let root_id = doc.root_id;
    if let Some(catalog) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
        let mut oc_props = catalog
            .get_dict("OCProperties")
            .cloned()
            .unwrap_or_default();
        let mut ocgs = oc_props
            .get_array("OCGs")
            .map(|a| a.to_vec())
            .unwrap_or_default();
        ocgs.push(Object::Reference(ocg_id));
        oc_props.insert("OCGs", Object::Array(ocgs));

        let mut d_cfg = oc_props.get_dict("D").cloned().unwrap_or_default();
        let state_key = if appear_on_screen { "ON" } else { "OFF" };
        let mut state_arr = d_cfg
            .get_array(state_key)
            .map(|a| a.to_vec())
            .unwrap_or_default();
        state_arr.push(Object::Reference(ocg_id));
        d_cfg.insert(state_key, Object::Array(state_arr));

        // Usage Application Dictionaries per ISO 32000-1 Table 102
        let mut as_arr = d_cfg
            .get_array("AS")
            .map(|a| a.to_vec())
            .unwrap_or_default();
        for (event, cat) in [("View", "View"), ("Print", "Print")] {
            let mut app_dict = PdfDictionary::new();
            app_dict.insert("Event", PdfName::new(event));
            app_dict.insert("OCGs", Object::Array(vec![Object::Reference(ocg_id)]));
            app_dict.insert(
                "Category",
                Object::Array(vec![Object::Name(PdfName::new(cat))]),
            );
            as_arr.push(Object::Dictionary(app_dict));
        }
        d_cfg.insert("AS", Object::Array(as_arr));
        oc_props.insert("D", Object::Dictionary(d_cfg));
        catalog.insert("OCProperties", Object::Dictionary(oc_props));
    }

    Some(ocg_id)
}

fn attach_stream_with_layer(
    page_dict: &mut PdfDictionary,
    stream_id: ObjectId,
    layer: WatermarkLayer,
) {
    match (page_dict.get_mut("Contents"), layer) {
        (Some(Object::Array(arr)), WatermarkLayer::Behind) => {
            arr.insert(0, Object::Reference(stream_id));
        }
        (Some(Object::Array(arr)), WatermarkLayer::InFront) => {
            arr.push(Object::Reference(stream_id));
        }
        (Some(Object::Reference(orig)), WatermarkLayer::Behind) => {
            let orig_id = *orig;
            page_dict.insert(
                "Contents",
                vec![Object::Reference(stream_id), Object::Reference(orig_id)],
            );
        }
        (Some(Object::Reference(orig)), WatermarkLayer::InFront) => {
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
}

/// Applies a configurable text watermark supporting font, color, position, layer, page ranges, and View/Print visibility (FR-18.2.1, FR-18.2.3 - FR-18.2.6).
pub fn apply_text_watermark_with_options(
    doc: &mut PdfDocument,
    options: &TextWatermarkOptions,
) -> Result<usize> {
    if !options.font_size.is_finite() || options.font_size <= 0.0 {
        return Err(PdfError::InvalidStructure(
            "Watermark font size must be positive".into(),
        ));
    }
    let font_name = options.font_name.trim();
    if font_name.is_empty() {
        return Err(PdfError::InvalidStructure(
            "Watermark font name cannot be empty".into(),
        ));
    }
    let page_ids = doc.page_ids();
    if page_ids.is_empty() {
        return Ok(0);
    }

    let rad = options.angle_degrees.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let opacity = options.opacity.clamp(0.0, 1.0) as f64;

    let gs_id = doc.next_object_id();
    let mut gs_dict = PdfDictionary::new();
    gs_dict.insert("Type", PdfName::new("ExtGState"));
    gs_dict.insert("ca", Object::Real(opacity));
    gs_dict.insert("CA", Object::Real(opacity));
    doc.objects.insert(gs_id, Object::Dictionary(gs_dict));

    let ocg_id = ensure_visibility_ocg(doc, options.appear_on_screen, options.appear_when_printed);
    let escaped_text = escape_pdf_literal(&options.text);
    let est_text_width = (options.text.len() as f64) * options.font_size * 0.55;
    let est_text_height = options.font_size;
    let offset_x = -est_text_width * 0.5;
    let offset_y = -options.font_size * 0.3;

    let mut applied = 0;
    for (page_idx, &page_id) in page_ids.iter().enumerate() {
        if !options.pages.matches_page(page_idx) {
            continue;
        }
        let page = match doc.get_page(page_idx) {
            Some(p) => p,
            None => continue,
        };

        let width = (page.crop_box[2] - page.crop_box[0]).abs();
        let height = (page.crop_box[3] - page.crop_box[1]).abs();
        let (center_x, center_y) =
            options
                .position
                .resolve_center(width, height, est_text_width, est_text_height);

        let body = format!(
            "q\n/GS_WM gs\n{:.3} {:.3} {:.3} rg\n{:.4} {:.4} {:.4} {:.4} {:.2} {:.2} cm\nBT\n/F_WM {:.2} Tf\n{:.2} {:.2} Td\n({}) Tj\nET\nQ\n",
            options.color.0,
            options.color.1,
            options.color.2,
            cos_a,
            sin_a,
            -sin_a,
            cos_a,
            center_x,
            center_y,
            options.font_size,
            offset_x,
            offset_y,
            escaped_text
        );
        let watermark_cmd = if ocg_id.is_some() {
            format!("\n/OC /OC_WM BDC\n{}EMC\n", body)
        } else {
            format!("\n{}", body)
        };

        let stream_id = doc.next_object_id();
        let mut s_dict = PdfDictionary::new();
        s_dict.insert("RavPdfTag", PdfName::new(WATERMARK_TAG));
        let mut stream = PdfStream::with_plain_data(s_dict, watermark_cmd.into_bytes());
        let _ = stream.compress_flate();
        doc.objects.insert(stream_id, Object::Stream(stream));

        let page_obj = doc
            .objects
            .get_mut(&page_id)
            .ok_or(PdfError::ObjectNotFound(page_id.number, page_id.generation))?;
        let page_dict = page_obj
            .as_dict_mut()
            .ok_or_else(|| PdfError::InvalidStructure("Expected page dictionary".into()))?;

        attach_stream_with_layer(page_dict, stream_id, options.layer);

        let resources = page_dict
            .map
            .entry(PdfName::new("Resources"))
            .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));

        if let Object::Dictionary(res) = resources {
            let ext_g_state = res
                .map
                .entry(PdfName::new("ExtGState"))
                .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
            if let Object::Dictionary(gs) = ext_g_state {
                gs.insert("GS_WM", gs_id);
            }

            let font_dict = res
                .map
                .entry(PdfName::new("Font"))
                .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
            if let Object::Dictionary(fonts) = font_dict {
                let mut font_entry = PdfDictionary::new();
                font_entry.insert("Type", PdfName::new("Font"));
                font_entry.insert("Subtype", PdfName::new("Type1"));
                font_entry.insert("BaseFont", PdfName::new(font_name));
                fonts.insert("F_WM", font_entry);
            }

            if let Some(oid) = ocg_id {
                let props = res
                    .map
                    .entry(PdfName::new("Properties"))
                    .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
                if let Object::Dictionary(pd) = props {
                    pd.insert("OC_WM", Object::Reference(oid));
                }
            }
        }
        applied += 1;
    }

    Ok(applied)
}

/// Applies a semi-transparent text watermark centered diagonally across every page (FR-18.2.1).
pub fn apply_text_watermark(
    doc: &mut PdfDocument,
    text: &str,
    opacity: f32,
    angle_degrees: f64,
    font_size: f64,
) -> Result<()> {
    let options = TextWatermarkOptions {
        text: text.to_string(),
        opacity,
        angle_degrees,
        font_size,
        ..Default::default()
    };
    let _ = apply_text_watermark_with_options(doc, &options)?;
    Ok(())
}

/// Applies an image watermark from encoded image bytes (PNG/JPEG/TIFF/BMP/GIF/WebP) (FR-18.2.2 - FR-18.2.6).
pub fn apply_image_watermark_from_bytes(
    doc: &mut PdfDocument,
    image_bytes: &[u8],
    options: &ImageWatermarkOptions,
) -> Result<usize> {
    if !options.scale.is_finite() || options.scale <= 0.0 {
        return Err(PdfError::InvalidStructure(
            "Watermark image scale must be positive".into(),
        ));
    }
    let page_ids = doc.page_ids();
    if page_ids.is_empty() {
        return Ok(0);
    }

    let dyn_img = image::load_from_memory(image_bytes).map_err(|e| {
        PdfError::InvalidStructure(format!("Failed to decode watermark image: {}", e))
    })?;
    let rgba = dyn_img.to_rgba8();
    let (img_w, img_h) = rgba.dimensions();
    let mut rgb = Vec::with_capacity((img_w * img_h * 3) as usize);
    let mut alpha = Vec::with_capacity((img_w * img_h) as usize);
    let mut has_alpha = false;
    for px in rgba.pixels() {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
        if px[3] < 255 {
            has_alpha = true;
        }
        alpha.push(px[3]);
    }

    let smask_id = if has_alpha {
        let sid = doc.next_object_id();
        let mut s_dict = PdfDictionary::new();
        s_dict.insert("Type", PdfName::new("XObject"));
        s_dict.insert("Subtype", PdfName::new("Image"));
        s_dict.insert("Width", Object::Integer(img_w as i64));
        s_dict.insert("Height", Object::Integer(img_h as i64));
        s_dict.insert("ColorSpace", PdfName::new("DeviceGray"));
        s_dict.insert("BitsPerComponent", Object::Integer(8));
        let mut s_stream = PdfStream::with_plain_data(s_dict, alpha);
        let _ = s_stream.compress_flate();
        doc.objects.insert(sid, Object::Stream(s_stream));
        Some(sid)
    } else {
        None
    };

    let im_id = doc.next_object_id();
    let mut im_dict = PdfDictionary::new();
    im_dict.insert("Type", PdfName::new("XObject"));
    im_dict.insert("Subtype", PdfName::new("Image"));
    im_dict.insert("Width", Object::Integer(img_w as i64));
    im_dict.insert("Height", Object::Integer(img_h as i64));
    im_dict.insert("ColorSpace", PdfName::new("DeviceRGB"));
    im_dict.insert("BitsPerComponent", Object::Integer(8));
    if let Some(sid) = smask_id {
        im_dict.insert("SMask", Object::Reference(sid));
    }
    let mut im_stream = PdfStream::with_plain_data(im_dict, rgb);
    let _ = im_stream.compress_flate();
    doc.objects.insert(im_id, Object::Stream(im_stream));

    let gs_id = doc.next_object_id();
    let mut gs_dict = PdfDictionary::new();
    gs_dict.insert("Type", PdfName::new("ExtGState"));
    let opacity = options.opacity.clamp(0.0, 1.0) as f64;
    gs_dict.insert("ca", Object::Real(opacity));
    gs_dict.insert("CA", Object::Real(opacity));
    doc.objects.insert(gs_id, Object::Dictionary(gs_dict));

    let ocg_id = ensure_visibility_ocg(doc, options.appear_on_screen, options.appear_when_printed);
    let rad = options.angle_degrees.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let draw_w = img_w as f64 * options.scale;
    let draw_h = img_h as f64 * options.scale;

    let mut applied = 0;
    for (page_idx, &page_id) in page_ids.iter().enumerate() {
        if !options.pages.matches_page(page_idx) {
            continue;
        }
        let page = match doc.get_page(page_idx) {
            Some(p) => p,
            None => continue,
        };
        let pw = (page.crop_box[2] - page.crop_box[0]).abs();
        let ph = (page.crop_box[3] - page.crop_box[1]).abs();
        let (cx, cy) = options.position.resolve_center(pw, ph, draw_w, draw_h);

        let body = format!(
            "q\n/GS_WM gs\n{:.4} {:.4} {:.4} {:.4} {:.2} {:.2} cm\n{:.2} 0 0 {:.2} {:.2} {:.2} cm\n/Im_WM Do\nQ\n",
            cos_a,
            sin_a,
            -sin_a,
            cos_a,
            cx,
            cy,
            draw_w,
            draw_h,
            -draw_w * 0.5,
            -draw_h * 0.5
        );
        let cmd = if ocg_id.is_some() {
            format!("\n/OC /OC_WM BDC\n{}EMC\n", body)
        } else {
            format!("\n{}", body)
        };

        let stream_id = doc.next_object_id();
        let mut s_dict = PdfDictionary::new();
        s_dict.insert("RavPdfTag", PdfName::new(WATERMARK_TAG));
        let mut stream = PdfStream::with_plain_data(s_dict, cmd.into_bytes());
        let _ = stream.compress_flate();
        doc.objects.insert(stream_id, Object::Stream(stream));

        let page_obj = doc
            .objects
            .get_mut(&page_id)
            .ok_or(PdfError::ObjectNotFound(page_id.number, page_id.generation))?;
        let page_dict = page_obj
            .as_dict_mut()
            .ok_or_else(|| PdfError::InvalidStructure("Expected page dictionary".into()))?;

        attach_stream_with_layer(page_dict, stream_id, options.layer);

        let resources = page_dict
            .map
            .entry(PdfName::new("Resources"))
            .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
        if let Object::Dictionary(res) = resources {
            let ext_g_state = res
                .map
                .entry(PdfName::new("ExtGState"))
                .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
            if let Object::Dictionary(gs) = ext_g_state {
                gs.insert("GS_WM", gs_id);
            }
            let xobj = res
                .map
                .entry(PdfName::new("XObject"))
                .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
            if let Object::Dictionary(xd) = xobj {
                xd.insert("Im_WM", Object::Reference(im_id));
            }
            if let Some(oid) = ocg_id {
                let props = res
                    .map
                    .entry(PdfName::new("Properties"))
                    .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
                if let Object::Dictionary(pd) = props {
                    pd.insert("OC_WM", Object::Reference(oid));
                }
            }
        }
        applied += 1;
    }

    Ok(applied)
}

/// Applies an image watermark from a file path on disk (FR-18.2.2).
pub fn apply_image_watermark(
    doc: &mut PdfDocument,
    image_path: impl AsRef<Path>,
    options: &ImageWatermarkOptions,
) -> Result<usize> {
    let bytes = std::fs::read(image_path)?;
    apply_image_watermark_from_bytes(doc, &bytes, options)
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
    use image::{ImageBuffer, Rgba};
    use std::io::Cursor;

    #[test]
    fn test_watermark_escapes_pdf_literal_chars() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        apply_text_watermark(&mut doc, "DRAFT (v1)\\Line\nNext\r", 0.3, 45.0, 48.0)
            .expect("apply watermark");

        let content = doc.get_page_content(0).expect("page content");
        let content_str = String::from_utf8_lossy(&content);
        assert!(content_str.contains(r"(DRAFT \(v1\)\\Line\nNext\r) Tj"));
    }

    #[test]
    fn test_watermark_behind_ocg_print_only_and_remove() {
        let mut doc = PdfDocument::new();
        doc.add_page_with_content(
            612.0,
            792.0,
            b"BT /F1 12 Tf 72 720 Td (Body) Tj ET".to_vec(),
        );

        let opts = TextWatermarkOptions {
            text: "PRINT ONLY".into(),
            color: (0.8, 0.1, 0.1),
            position: WatermarkPosition::TopRight,
            layer: WatermarkLayer::Behind,
            pages: PageSelection::All,
            appear_on_screen: false,
            appear_when_printed: true,
            ..Default::default()
        };
        assert_eq!(
            apply_text_watermark_with_options(&mut doc, &opts).unwrap(),
            1
        );

        let content = String::from_utf8_lossy(&doc.get_page_content(0).unwrap()).into_owned();
        let wm_pos = content.find("PRINT ONLY").unwrap();
        let body_pos = content.find("Body").unwrap();
        assert!(wm_pos < body_pos, "Behind layer should precede page body");
        assert!(content.contains("/OC /OC_WM BDC"));

        let oc_props = doc
            .catalog()
            .and_then(|c| c.get_dict("OCProperties"))
            .expect("OCProperties");
        let d_cfg = oc_props.get_dict("D").expect("default OC config");
        assert_eq!(d_cfg.get_array("OFF").map(|a| a.len()), Some(1));

        assert_eq!(remove_watermarks(&mut doc).unwrap(), 1);
        let after = String::from_utf8_lossy(&doc.get_page_content(0).unwrap()).into_owned();
        assert!(!after.contains("PRINT ONLY"));
        assert!(after.contains("Body"));
    }

    #[test]
    fn test_image_watermark_with_alpha_smask() {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(4, 4, Rgba([255, 0, 0, 128]));
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("encode png");

        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        let opts = ImageWatermarkOptions {
            scale: 2.0,
            layer: WatermarkLayer::Behind,
            ..Default::default()
        };
        assert_eq!(
            apply_image_watermark_from_bytes(&mut doc, &png_bytes, &opts).unwrap(),
            1
        );
        let content = String::from_utf8_lossy(&doc.get_page_content(0).unwrap()).into_owned();
        assert!(content.contains("/Im_WM Do"));
        let page_id = doc.page_ids()[0];
        let im_ref = doc
            .get_object(page_id)
            .and_then(Object::as_dict)
            .and_then(|pd| pd.get_dict("Resources"))
            .and_then(|r| r.get_dict("XObject"))
            .and_then(|x| x.get("Im_WM"))
            .and_then(Object::as_reference)
            .expect("Im_WM ref");
        let im_dict = doc.get_object(im_ref).and_then(Object::as_dict).unwrap();
        assert!(im_dict.contains_key("SMask"));
    }
}
