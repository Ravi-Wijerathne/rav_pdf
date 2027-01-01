//! RavPDF 2D Rendering Engine — Content stream interpretation and rasterization.
//!
//! Traceability:
//! - FR-01.1 (Document Rendering)
//! - FR-01.2.3 (Page thumbnail generation)
//! - FR-01.3.1 (Zoom levels 1% to 6400%)
//! - FR-01.3.4 (Page rotation)
//! - NFR-01.2 (Sub-second page rendering performance)

pub mod annotation;
pub mod cache;
pub mod color;
pub mod interpreter;

pub use annotation::render_page_annotations;
pub use cache::RenderCache;
pub use color::PdfColor;
pub use interpreter::{ContentInterpreter, GraphicsState, RenderOptions};
pub use tiny_skia::{Color, Pixmap};

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};

/// A sub-rectangle in rotated full-page pixel coordinates for viewport-clipped rendering (FR-01.3.1, NFR-01.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Rotates a Pixmap by 0, 90, 180, or 270 degrees clockwise (FR-01.3.4, FR-06.6).
pub fn rotate_pixmap(src: Pixmap, angle: i64) -> Result<Pixmap> {
    let rot = angle.rem_euclid(360);
    if rot == 0 {
        return Ok(src);
    }

    let w = src.width() as usize;
    let h = src.height() as usize;

    let (dst_w, dst_h) = match rot {
        90 | 270 => (h, w),
        _ => (w, h),
    };

    let mut dst = Pixmap::new(dst_w as u32, dst_h as u32)
        .ok_or_else(|| PdfError::ParseError("Failed to allocate rotated Pixmap buffer".into()))?;

    let src_pixels = src.pixels();
    let dst_pixels = dst.pixels_mut();

    match rot {
        90 => {
            for y in 0..h {
                for x in 0..w {
                    let src_idx = y * w + x;
                    let dst_idx = x * h + (h - 1 - y);
                    dst_pixels[dst_idx] = src_pixels[src_idx];
                }
            }
        }
        180 => {
            for y in 0..h {
                for x in 0..w {
                    let src_idx = y * w + x;
                    let dst_idx = (h - 1 - y) * w + (w - 1 - x);
                    dst_pixels[dst_idx] = src_pixels[src_idx];
                }
            }
        }
        270 => {
            for y in 0..h {
                for x in 0..w {
                    let src_idx = y * w + x;
                    let dst_idx = (w - 1 - x) * h + y;
                    dst_pixels[dst_idx] = src_pixels[src_idx];
                }
            }
        }
        _ => {
            dst_pixels.copy_from_slice(src_pixels);
        }
    }

    Ok(dst)
}

/// Maximum total pixels allowed for a single rendered page pixmap (256 MiB RGBA).
const MAX_RENDER_PIXELS: u64 = 64 * 1024 * 1024;

/// Renders a single PDF page into a high-resolution software `tiny_skia::Pixmap`.
pub fn render_page(
    doc: &PdfDocument,
    page_index: usize,
    options: &RenderOptions,
) -> Result<Pixmap> {
    render_page_internal(doc, page_index, options, None, None, false)
}

/// Renders a single PDF page using a shared [`RenderCache`] to avoid re-decoding images and fonts.
pub fn render_page_with_cache(
    doc: &PdfDocument,
    page_index: usize,
    options: &RenderOptions,
    cache: &RenderCache,
) -> Result<Pixmap> {
    render_page_internal(doc, page_index, options, None, Some(cache), false)
}

/// Renders a single PDF page (or just `region` in rotated full-page pixel space)
/// using an optional shared [`RenderCache`]. Enables crisp rendering even at 6400% zoom
/// while allocating only viewport-sized pixel buffers (FR-01.3.1, NFR-01.2, NFR-01.6).
pub fn render_page_region(
    doc: &PdfDocument,
    page_index: usize,
    options: &RenderOptions,
    region: Option<RenderRegion>,
    cache: Option<&RenderCache>,
) -> Result<Pixmap> {
    render_page_internal(doc, page_index, options, region, cache, false)
}

fn map_rotated_region_to_unrotated(
    region: RenderRegion,
    unrot_w: u32,
    unrot_h: u32,
    effective_rotation: i64,
) -> Result<(u32, u32, u32, u32)> {
    let (rot_w, rot_h) = match effective_rotation {
        90 | 270 => (unrot_h, unrot_w),
        _ => (unrot_w, unrot_h),
    };
    if region.x >= rot_w || region.y >= rot_h || region.width == 0 || region.height == 0 {
        return Err(PdfError::InvalidStructure(
            "Requested render region is empty or out of bounds".into(),
        ));
    }
    let rx0 = region.x;
    let ry0 = region.y;
    let rw = region.width.min(rot_w - rx0);
    let rh = region.height.min(rot_h - ry0);
    let rx1 = rx0 + rw;
    let ry1 = ry0 + rh;

    let (ux, uy, uw, uh) = match effective_rotation {
        90 => (ry0, unrot_h - rx1, rh, rw),
        180 => (unrot_w - rx1, unrot_h - ry1, rw, rh),
        270 => (unrot_w - ry1, rx0, rh, rw),
        _ => (rx0, ry0, rw, rh),
    };
    Ok((ux, uy, uw, uh))
}

fn render_page_internal(
    doc: &PdfDocument,
    page_index: usize,
    options: &RenderOptions,
    region: Option<RenderRegion>,
    cache: Option<&RenderCache>,
    fast_images: bool,
) -> Result<Pixmap> {
    let page = doc
        .get_page(page_index)
        .ok_or_else(|| PdfError::InvalidStructure(format!("Page {} out of range", page_index)))?;

    if !options.zoom.is_finite() || options.zoom <= 0.0 {
        return Err(PdfError::InvalidStructure(format!(
            "Invalid render zoom factor: {}",
            options.zoom
        )));
    }

    let box_width = (page.crop_box[2] - page.crop_box[0]).abs();
    let box_height = (page.crop_box[3] - page.crop_box[1]).abs();
    if !box_width.is_finite() || !box_height.is_finite() {
        return Err(PdfError::InvalidStructure(
            "Invalid non-finite page CropBox dimensions".into(),
        ));
    }

    let raw_w = (box_width * options.zoom as f64).round().max(1.0);
    let raw_h = (box_height * options.zoom as f64).round().max(1.0);
    if !raw_w.is_finite()
        || !raw_h.is_finite()
        || raw_w > u32::MAX as f64
        || raw_h > u32::MAX as f64
    {
        return Err(PdfError::InvalidStructure(
            "Requested page render dimensions overflow u32".into(),
        ));
    }

    let full_w = raw_w as u32;
    let full_h = raw_h as u32;
    let effective_rotation = (page.rotate + options.rotation).rem_euclid(360);

    let (offset_x, offset_y, px_width, px_height) = if let Some(reg) = region {
        map_rotated_region_to_unrotated(reg, full_w, full_h, effective_rotation)?
    } else {
        (0, 0, full_w, full_h)
    };

    let total_pixels = (px_width as u64)
        .checked_mul(px_height as u64)
        .ok_or_else(|| {
            PdfError::InvalidStructure("Requested page render dimensions overflow".into())
        })?;
    if total_pixels > MAX_RENDER_PIXELS {
        return Err(PdfError::InvalidStructure(format!(
            "Requested page render dimensions {}x{} exceed safe limit ({} pixels)",
            px_width, px_height, MAX_RENDER_PIXELS
        )));
    }

    let mut pixmap = Pixmap::new(px_width, px_height)
        .ok_or_else(|| PdfError::ParseError("Failed to allocate Pixmap buffer".into()))?;

    pixmap.fill(options.background_color);

    let viewport_offset = (offset_x as f32, offset_y as f32);

    // Reuse cached decoded page content stream when available to skip Flate decompression on zoom/pan.
    let owned_content;
    let content_bytes: &[u8] = if let Some(cached) = cache.and_then(|c| c.get_content(page.id)) {
        owned_content = cached;
        &owned_content
    } else {
        let mut buf = Vec::new();
        for content_id in &page.contents_ids {
            if let Some(stream) = doc.get_object(*content_id).and_then(|o| o.as_stream()) {
                if let Ok(decoded) = stream.decode() {
                    if !buf.is_empty() {
                        buf.push(b'\n');
                    }
                    buf.extend_from_slice(&decoded);
                }
            }
        }
        let arc: std::sync::Arc<[u8]> = std::sync::Arc::from(buf);
        if let Some(c) = cache {
            c.insert_content(page.id, std::sync::Arc::clone(&arc));
        }
        owned_content = arc;
        &owned_content
    };

    if !content_bytes.is_empty() {
        let mut interpreter = ContentInterpreter::with_doc_and_viewport(
            &mut pixmap,
            doc,
            page.crop_box,
            options.zoom,
            viewport_offset,
            cache,
            &options.hidden_ocgs,
            fast_images,
        );
        if let Err(err) = interpreter.interpret(content_bytes, page.resources.as_ref()) {
            tracing::warn!(
                page = page_index,
                error = %err,
                "Content stream interpretation failed; returning partial render"
            );
        }
    }

    // Render annotations on top of content streams (FR-01.1.1, FR-08, FR-09, FR-10),
    // reusing the already-fetched page dictionary (avoids a third /Pages tree traversal).
    if let Some(page_dict) = doc.get_object(page.id).and_then(|o| o.as_dict()) {
        annotation::render_page_dict_annotations_with_ocgs(
            &mut pixmap,
            doc,
            page_dict,
            page.crop_box,
            options.zoom,
            &options.hidden_ocgs,
            viewport_offset,
            cache,
        );
    }

    rotate_pixmap(pixmap, effective_rotation)
}

/// Renders a fast preview thumbnail for page navigation panels.
pub fn render_thumbnail(
    doc: &PdfDocument,
    page_index: usize,
    max_dimension: u32,
) -> Result<Pixmap> {
    render_thumbnail_with_cache(doc, page_index, max_dimension, None)
}

/// Renders a fast preview thumbnail using an optional shared [`RenderCache`].
pub fn render_thumbnail_with_cache(
    doc: &PdfDocument,
    page_index: usize,
    max_dimension: u32,
    cache: Option<&RenderCache>,
) -> Result<Pixmap> {
    let page = doc
        .get_page(page_index)
        .ok_or_else(|| PdfError::InvalidStructure(format!("Page {} out of range", page_index)))?;

    let box_width = (page.crop_box[2] - page.crop_box[0]).abs().max(1.0) as f32;
    let box_height = (page.crop_box[3] - page.crop_box[1]).abs().max(1.0) as f32;

    let max_box = box_width.max(box_height);
    let zoom = (max_dimension as f32) / max_box;

    let options = RenderOptions {
        zoom,
        rotation: 0,
        background_color: Color::WHITE,
        hidden_ocgs: std::collections::HashSet::new(),
    };

    render_page_internal(doc, page_index, &options, None, cache, true)
}

/// Renders multiple pages concurrently across available CPU cores using Rayon (NFR-01.4).
pub fn render_pages_parallel(
    doc: &PdfDocument,
    page_indices: &[usize],
    options: &RenderOptions,
) -> Vec<(usize, Result<Pixmap>)> {
    use rayon::prelude::*;
    page_indices
        .par_iter()
        .map(|&idx| (idx, render_page(doc, idx, options)))
        .collect()
}

/// Encodes a Pixmap to PNG byte buffer.
pub fn pixmap_to_png(pixmap: &Pixmap) -> Result<Vec<u8>> {
    pixmap
        .encode_png()
        .map_err(|e| PdfError::ParseError(format!("PNG encoding failed: {}", e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_real_cids_pdf() {
        let path = std::path::Path::new("/Users/ravi/Library/CloudStorage/OneDrive-SriLankaInstituteofInformationTechnology/GenAI tools for your Studies.pdf");
        if path.exists() {
            let doc = PdfDocument::load_from_file(path).expect("load real doc");
            let options = RenderOptions::default();
            let pixmap = render_page(&doc, 0, &options).expect("render real page");
            assert!(pixmap.width() > 0);
        }
    }

    #[test]
    fn test_render_blank_page() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let options = RenderOptions::default();
        let pixmap = render_page(&doc, 0, &options).expect("render blank page");

        assert_eq!(pixmap.width(), 612);
        assert_eq!(pixmap.height(), 792);

        let png = pixmap_to_png(&pixmap).expect("encode png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn test_render_vector_content() {
        let mut doc = PdfDocument::new();
        // Draw a red rectangle and blue line in PDF operators
        let content =
            b"1 0 0 rg\n 50 50 100 100 re\n f\n 0 0 1 RG\n 2 w\n 50 50 m\n 150 150 l\n S\n";
        doc.add_page_with_content(612.0, 792.0, content.to_vec());

        let options = RenderOptions::default();
        let pixmap = render_page(&doc, 0, &options).expect("render vector content");
        assert_eq!(pixmap.width(), 612);
    }

    #[test]
    fn test_render_pages_parallel() {
        let mut doc = PdfDocument::new();
        for _ in 0..4 {
            doc.add_blank_page(200.0, 200.0);
        }
        let results = render_pages_parallel(&doc, &[0, 1, 2, 3], &RenderOptions::default());
        assert_eq!(results.len(), 4);
        for (i, (idx, res)) in results.into_iter().enumerate() {
            assert_eq!(idx, i);
            let pm = res.expect("parallel render");
            assert_eq!((pm.width(), pm.height()), (200, 200));
        }
    }

    #[test]
    fn test_render_annotations() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName};

        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        // Add a Highlight annotation object to the page
        let annot_id = doc.next_object_id();
        let mut annot_dict = PdfDictionary::new();
        annot_dict.insert("Type", PdfName::new("Annot"));
        annot_dict.insert("Subtype", PdfName::new("Highlight"));
        annot_dict.insert(
            "Rect",
            vec![
                Object::Real(100.0),
                Object::Real(500.0),
                Object::Real(300.0),
                Object::Real(540.0),
            ],
        );
        doc.objects.insert(annot_id, Object::Dictionary(annot_dict));

        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            page_dict.insert("Annots", vec![Object::Reference(annot_id)]);
        }

        let options = RenderOptions::default();
        let pixmap = render_page(&doc, 0, &options).expect("render page with annotation");
        assert_eq!(pixmap.width(), 612);
        assert_eq!(pixmap.height(), 792);
    }

    #[test]
    fn test_render_text_and_image_xobject() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

        let mut doc = PdfDocument::new();

        // 1. Create a 2x2 RGB image XObject
        let img_id = doc.next_object_id();
        let mut img_dict = PdfDictionary::new();
        img_dict.insert("Type", PdfName::new("XObject"));
        img_dict.insert("Subtype", PdfName::new("Image"));
        img_dict.insert("Width", 2);
        img_dict.insert("Height", 2);
        img_dict.insert("ColorSpace", PdfName::new("DeviceRGB"));
        img_dict.insert("BitsPerComponent", 8);

        // 2x2 red image (6 bytes: [255, 0, 0] x 4)
        let red_bytes = vec![255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0];
        let stream = PdfStream::with_plain_data(img_dict, red_bytes);
        doc.objects.insert(img_id, Object::Stream(stream));

        // 2. Build content stream invoking text and the image XObject
        let content = b"BT\n /F1 16 Tf\n 100 700 Td\n (Hello RavPDF) Tj\n ET\n q\n 50 0 0 50 100 500 cm\n /Im1 Do\n Q\n";
        doc.add_page_with_content(612.0, 792.0, content.to_vec());

        // Register XObject /Im1 in page resources
        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            let mut res = PdfDictionary::new();
            let mut xobjs = PdfDictionary::new();
            xobjs.insert("Im1", img_id);
            res.insert("XObject", Object::Dictionary(xobjs));
            page_dict.insert("Resources", Object::Dictionary(res));
        }

        let options = RenderOptions::default();
        let pixmap = render_page(&doc, 0, &options).expect("render text and image");
        assert_eq!(pixmap.width(), 612);
        assert_eq!(pixmap.height(), 792);

        // Verify that pixels around the rendered image (x: 100..150, y: 792-550=242) contain red
        let px = pixmap.pixel(120, 260).unwrap();
        assert_eq!(px.red(), 255);
        assert_eq!(px.green(), 0);
        assert_eq!(px.blue(), 0);
    }

    #[test]
    fn test_render_clipping_path_w_operator() {
        let mut doc = PdfDocument::new();
        // Set a 50x50 clipping rectangle, then try to fill a 200x200 red rectangle
        let content = b"q\n 0 0 50 50 re\n W\n n\n 1 0 0 rg\n 0 0 200 200 re\n f\n Q\n";
        doc.add_page_with_content(200.0, 200.0, content.to_vec());

        let options = RenderOptions::default();
        let pixmap = render_page(&doc, 0, &options).expect("render clipping");

        // Pixel inside clipping region (e.g. at x: 25, y: 200 - 25 = 175) should be red
        let inside = pixmap.pixel(25, 175).unwrap();
        assert_eq!(inside.red(), 255);
        assert_eq!(inside.green(), 0);

        // Pixel outside clipping region (e.g. at x: 100, y: 100) should remain white background
        let outside = pixmap.pixel(100, 100).unwrap();
        assert_eq!(outside.red(), 255);
        assert_eq!(outside.green(), 255);
        assert_eq!(outside.blue(), 255);
    }

    #[test]
    fn test_render_optional_content_layer_suppression() {
        let mut doc = PdfDocument::new();
        // Layer1 has a green rectangle; outside has a blue rectangle
        let content = b"/OC /HiddenLayer BDC\n 0 1 0 rg\n 0 0 100 100 re\n f\n EMC\n";
        doc.add_page_with_content(100.0, 100.0, content.to_vec());

        let mut hidden = std::collections::HashSet::new();
        hidden.insert("HiddenLayer".to_string());

        let options = RenderOptions {
            hidden_ocgs: hidden,
            ..Default::default()
        };
        let pixmap = render_page(&doc, 0, &options).expect("render hidden layer");

        // The layer was suppressed, so the canvas remains white
        let px = pixmap.pixel(50, 50).unwrap();
        assert_eq!(px.red(), 255);
        assert_eq!(px.green(), 255);
        assert_eq!(px.blue(), 255);
    }

    #[test]
    fn test_rotate_pixmap_dimensions_and_pixels() {
        let mut src = Pixmap::new(10, 20).unwrap();
        src.fill(Color::WHITE);
        // Paint pixel at x: 2, y: 4 with red
        src.pixels_mut()[4 * 10 + 2] =
            tiny_skia::PremultipliedColorU8::from_rgba(255, 0, 0, 255).unwrap();

        // 90 deg clockwise: dimensions swap to 20x10.
        // Formula: x' = h - 1 - y = 20 - 1 - 4 = 15; y' = x = 2
        let rot90 = rotate_pixmap(src.clone(), 90).unwrap();
        assert_eq!(rot90.width(), 20);
        assert_eq!(rot90.height(), 10);
        let px90 = rot90.pixel(15, 2).unwrap();
        assert_eq!(px90.red(), 255);
        assert_eq!(px90.green(), 0);

        // 180 deg: dimensions 10x20.
        // Formula: x' = w - 1 - x = 10 - 1 - 2 = 7; y' = h - 1 - y = 20 - 1 - 4 = 15
        let rot180 = rotate_pixmap(src.clone(), 180).unwrap();
        assert_eq!(rot180.width(), 10);
        assert_eq!(rot180.height(), 20);
        let px180 = rot180.pixel(7, 15).unwrap();
        assert_eq!(px180.red(), 255);
        assert_eq!(px180.green(), 0);

        // 270 deg clockwise (90 deg CCW): dimensions swap to 20x10.
        // Formula: x' = y = 4; y' = w - 1 - x = 10 - 1 - 2 = 7
        let rot270 = rotate_pixmap(src.clone(), 270).unwrap();
        assert_eq!(rot270.width(), 20);
        assert_eq!(rot270.height(), 10);
        let px270 = rot270.pixel(4, 7).unwrap();
        assert_eq!(px270.red(), 255);
        assert_eq!(px270.green(), 0);
    }

    #[test]
    fn test_render_page_with_rotation() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(100.0, 200.0);

        // Unrotated: 100x200
        let opt0 = RenderOptions::default();
        let p0 = render_page(&doc, 0, &opt0).unwrap();
        assert_eq!(p0.width(), 100);
        assert_eq!(p0.height(), 200);

        // Rotated 90 deg: 200x100
        let opt90 = RenderOptions {
            rotation: 90,
            ..Default::default()
        };
        let p90 = render_page(&doc, 0, &opt90).unwrap();
        assert_eq!(p90.width(), 200);
        assert_eq!(p90.height(), 100);

        // Rotated 180 deg: 100x200
        let opt180 = RenderOptions {
            rotation: 180,
            ..Default::default()
        };
        let p180 = render_page(&doc, 0, &opt180).unwrap();
        assert_eq!(p180.width(), 100);
        assert_eq!(p180.height(), 200);

        // Rotated 270 deg: 200x100
        let opt270 = RenderOptions {
            rotation: 270,
            ..Default::default()
        };
        let p270 = render_page(&doc, 0, &opt270).unwrap();
        assert_eq!(p270.width(), 200);
        assert_eq!(p270.height(), 100);
    }

    #[test]
    fn test_render_page_dimension_guard() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(20_000.0, 20_000.0);
        let err = render_page(&doc, 0, &RenderOptions::default());
        assert!(err.is_err(), "oversized page render must return Err");

        let mut doc2 = PdfDocument::new();
        doc2.add_blank_page(612.0, 792.0);
        let bad_zoom = RenderOptions {
            zoom: 1000.0,
            ..Default::default()
        };
        assert!(render_page(&doc2, 0, &bad_zoom).is_err());
        let nan_zoom = RenderOptions {
            zoom: f32::NAN,
            ..Default::default()
        };
        assert!(render_page(&doc2, 0, &nan_zoom).is_err());
    }

    #[test]
    fn test_render_cs_calrgb_and_indexed() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfString};

        let mut doc = PdfDocument::new();
        let content =
            b"/CS_CAL cs\n 1 0 0 scn\n 0 0 50 50 re\n f\n /CS_IDX cs\n 1 scn\n 50 0 50 50 re\n f\n";
        doc.add_page_with_content(100.0, 50.0, content.to_vec());

        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            let mut cs_dict = PdfDictionary::new();

            let mut cal_dict = PdfDictionary::new();
            cal_dict.insert(
                "WhitePoint",
                Object::Array(vec![
                    Object::Real(0.95047),
                    Object::Real(1.0),
                    Object::Real(1.08883),
                ]),
            );
            cal_dict.insert(
                "Matrix",
                Object::Array(vec![
                    Object::Real(0.4124),
                    Object::Real(0.2126),
                    Object::Real(0.0193),
                    Object::Real(0.3576),
                    Object::Real(0.7152),
                    Object::Real(0.1192),
                    Object::Real(0.1805),
                    Object::Real(0.0722),
                    Object::Real(0.9505),
                ]),
            );
            cs_dict.insert(
                "CS_CAL",
                Object::Array(vec![
                    Object::Name(PdfName::new("CalRGB")),
                    Object::Dictionary(cal_dict),
                ]),
            );

            // Index 0 = black, Index 1 = pure green (0, 255, 0)
            cs_dict.insert(
                "CS_IDX",
                Object::Array(vec![
                    Object::Name(PdfName::new("Indexed")),
                    Object::Name(PdfName::new("DeviceRGB")),
                    Object::Integer(1),
                    Object::String(PdfString::from_bytes(vec![0, 0, 0, 0, 255, 0])),
                ]),
            );

            let mut res = PdfDictionary::new();
            res.insert("ColorSpace", Object::Dictionary(cs_dict));
            page_dict.insert("Resources", Object::Dictionary(res));
        }

        let pixmap = render_page(&doc, 0, &RenderOptions::default()).expect("render cs");
        let cal_px = pixmap.pixel(25, 25).unwrap();
        assert!(cal_px.red() > 150 && cal_px.red() > cal_px.blue());

        let idx_px = pixmap.pixel(75, 25).unwrap();
        assert_eq!(idx_px.red(), 0);
        assert_eq!(idx_px.green(), 255);
        assert_eq!(idx_px.blue(), 0);
    }

    #[test]
    fn test_render_dash_pattern_operator() {
        let mut doc = PdfDocument::new();
        // Horizontal line at y=25 from x=0 to x=100 with dash [10 10] phase 0
        let content = b"1 0 0 RG\n 4 w\n [10 10] 0 d\n 0 25 m\n 100 25 l\n S\n";
        doc.add_page_with_content(100.0, 50.0, content.to_vec());

        let pixmap = render_page(&doc, 0, &RenderOptions::default()).expect("render dashed line");
        let on_dash = pixmap.pixel(5, 25).unwrap();
        let off_gap = pixmap.pixel(15, 25).unwrap();
        assert_eq!(on_dash.red(), 255);
        assert_eq!(on_dash.green(), 0);
        assert_eq!(off_gap.red(), 255);
        assert_eq!(off_gap.green(), 255);
        assert_eq!(off_gap.blue(), 255);
    }

    #[test]
    fn test_render_axial_shading_color_stops() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName};

        let mut doc = PdfDocument::new();
        let content = b"/Sh1 sh\n";
        doc.add_page_with_content(100.0, 50.0, content.to_vec());

        let mut func = PdfDictionary::new();
        func.insert("FunctionType", 2);
        func.insert(
            "Domain",
            Object::Array(vec![Object::Real(0.0), Object::Real(1.0)]),
        );
        func.insert(
            "C0",
            Object::Array(vec![
                Object::Real(1.0),
                Object::Real(0.0),
                Object::Real(0.0),
            ]),
        );
        func.insert(
            "C1",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(1.0),
            ]),
        );
        func.insert("N", Object::Real(1.0));

        let mut sh = PdfDictionary::new();
        sh.insert("ShadingType", 2);
        sh.insert("ColorSpace", PdfName::new("DeviceRGB"));
        sh.insert(
            "Coords",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(25.0),
                Object::Real(100.0),
                Object::Real(25.0),
            ]),
        );
        sh.insert("Function", Object::Dictionary(func));

        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            let mut shadings = PdfDictionary::new();
            shadings.insert("Sh1", Object::Dictionary(sh));
            let mut res = PdfDictionary::new();
            res.insert("Shading", Object::Dictionary(shadings));
            page_dict.insert("Resources", Object::Dictionary(res));
        }

        let pixmap = render_page(&doc, 0, &RenderOptions::default()).expect("render axial shading");
        let left = pixmap.pixel(2, 25).unwrap();
        let right = pixmap.pixel(98, 25).unwrap();
        assert!(
            left.red() > left.blue(),
            "left stop should be reddish: {:?}",
            left
        );
        assert!(
            right.blue() > right.red(),
            "right stop should be bluish: {:?}",
            right
        );
    }

    #[test]
    fn test_render_ocg_nested_bmc_emc_stays_hidden() {
        let mut doc = PdfDocument::new();
        let content =
            b"/OC /HiddenLayer BDC\n /Span BMC\n EMC\n 0 1 0 rg\n 0 0 100 100 re\n f\n EMC\n";
        doc.add_page_with_content(100.0, 100.0, content.to_vec());

        let mut hidden = std::collections::HashSet::new();
        hidden.insert("HiddenLayer".to_string());

        let options = RenderOptions {
            hidden_ocgs: hidden,
            ..Default::default()
        };
        let pixmap = render_page(&doc, 0, &options).expect("render nested ocg");
        let px = pixmap.pixel(50, 50).unwrap();
        assert_eq!((px.red(), px.green(), px.blue()), (255, 255, 255));
    }

    #[test]
    fn test_render_form_xobject_recursion_guard() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

        let mut doc = PdfDocument::new();
        let form_id = doc.next_object_id();
        let mut form_dict = PdfDictionary::new();
        form_dict.insert("Type", PdfName::new("XObject"));
        form_dict.insert("Subtype", PdfName::new("Form"));
        form_dict.insert(
            "BBox",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(100.0),
                Object::Real(100.0),
            ]),
        );
        let mut form_xobjs = PdfDictionary::new();
        form_xobjs.insert("SelfForm", form_id);
        let mut form_res = PdfDictionary::new();
        form_res.insert("XObject", Object::Dictionary(form_xobjs));
        form_dict.insert("Resources", Object::Dictionary(form_res));

        let form_stream = PdfStream::with_plain_data(form_dict, b"/SelfForm Do\n".to_vec());
        doc.objects.insert(form_id, Object::Stream(form_stream));

        doc.add_page_with_content(100.0, 100.0, b"/SelfForm Do\n".to_vec());
        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            let mut xobjs = PdfDictionary::new();
            xobjs.insert("SelfForm", form_id);
            let mut res = PdfDictionary::new();
            res.insert("XObject", Object::Dictionary(xobjs));
            page_dict.insert("Resources", Object::Dictionary(res));
        }

        let pixmap = render_page(&doc, 0, &RenderOptions::default()).expect("bounded recursion");
        assert_eq!(pixmap.width(), 100);
    }

    #[test]
    fn test_render_image_dimension_overflow_guard() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

        let mut doc = PdfDocument::new();
        let img_id = doc.next_object_id();
        let mut img_dict = PdfDictionary::new();
        img_dict.insert("Type", PdfName::new("XObject"));
        img_dict.insert("Subtype", PdfName::new("Image"));
        img_dict.insert("Width", Object::Integer(100_000));
        img_dict.insert("Height", Object::Integer(100_000));
        img_dict.insert("ColorSpace", PdfName::new("DeviceRGB"));
        img_dict.insert("BitsPerComponent", 8);
        doc.objects.insert(
            img_id,
            Object::Stream(PdfStream::with_plain_data(img_dict, vec![255, 0, 0])),
        );

        doc.add_page_with_content(100.0, 100.0, b"/Huge Do\n".to_vec());
        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            let mut xobjs = PdfDictionary::new();
            xobjs.insert("Huge", img_id);
            let mut res = PdfDictionary::new();
            res.insert("XObject", Object::Dictionary(xobjs));
            page_dict.insert("Resources", Object::Dictionary(res));
        }

        let pixmap = render_page(&doc, 0, &RenderOptions::default()).expect("skip huge image");
        let px = pixmap.pixel(50, 50).unwrap();
        assert_eq!((px.red(), px.green(), px.blue()), (255, 255, 255));
    }

    #[test]
    fn test_render_1bit_image_default_decode_polarity() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

        let mut doc = PdfDocument::new();
        let img_id = doc.next_object_id();
        let mut img_dict = PdfDictionary::new();
        img_dict.insert("Type", PdfName::new("XObject"));
        img_dict.insert("Subtype", PdfName::new("Image"));
        img_dict.insert("Width", 2);
        img_dict.insert("Height", 1);
        img_dict.insert("ColorSpace", PdfName::new("DeviceGray"));
        img_dict.insert("BitsPerComponent", 1);
        // Bit 0 (left) = 1 -> white under default /Decode [0 1]; Bit 1 (right) = 0 -> black
        doc.objects.insert(
            img_id,
            Object::Stream(PdfStream::with_plain_data(img_dict, vec![0b1000_0000])),
        );

        doc.add_page_with_content(
            100.0,
            100.0,
            b"q\n 100 0 0 100 0 0 cm\n /Mono Do\n Q\n".to_vec(),
        );
        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            let mut xobjs = PdfDictionary::new();
            xobjs.insert("Mono", img_id);
            let mut res = PdfDictionary::new();
            res.insert("XObject", Object::Dictionary(xobjs));
            page_dict.insert("Resources", Object::Dictionary(res));
        }

        let pixmap = render_page(&doc, 0, &RenderOptions::default()).expect("render 1-bit image");
        let left = pixmap.pixel(5, 50).unwrap();
        let right = pixmap.pixel(95, 50).unwrap();
        assert_eq!((left.red(), left.green(), left.blue()), (255, 255, 255));
        assert_eq!((right.red(), right.green(), right.blue()), (0, 0, 0));
    }

    #[test]
    fn test_render_annotation_ap_n_state_and_bbox() {
        use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

        let mut doc = PdfDocument::new();
        doc.add_blank_page(100.0, 100.0);

        let ap_yes_id = doc.next_object_id();
        let mut ap_dict = PdfDictionary::new();
        ap_dict.insert("Type", PdfName::new("XObject"));
        ap_dict.insert("Subtype", PdfName::new("Form"));
        ap_dict.insert(
            "BBox",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(20.0),
                Object::Real(20.0),
            ]),
        );
        // Draws oversized red rect; /BBox must clip to [0,0,20,20] mapped onto /Rect [10,10,50,50]
        let ap_stream =
            PdfStream::with_plain_data(ap_dict, b"1 0 0 rg\n -10 -10 100 100 re\n f\n".to_vec());
        doc.objects.insert(ap_yes_id, Object::Stream(ap_stream));

        let annot_id = doc.next_object_id();
        let mut annot = PdfDictionary::new();
        annot.insert("Type", PdfName::new("Annot"));
        annot.insert("Subtype", PdfName::new("Widget"));
        annot.insert(
            "Rect",
            Object::Array(vec![
                Object::Real(10.0),
                Object::Real(10.0),
                Object::Real(50.0),
                Object::Real(50.0),
            ]),
        );
        annot.insert("AS", PdfName::new("Yes"));
        let mut states = PdfDictionary::new();
        states.insert("Yes", ap_yes_id);
        let mut ap = PdfDictionary::new();
        ap.insert("N", Object::Dictionary(states));
        annot.insert("AP", Object::Dictionary(ap));
        doc.objects.insert(annot_id, Object::Dictionary(annot));

        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            page_dict.insert("Annots", Object::Array(vec![Object::Reference(annot_id)]));
        }

        let pixmap = render_page(&doc, 0, &RenderOptions::default()).expect("render annot ap");
        // Inside Rect [10..50, PDF y 10..50 -> pixmap y 50..90] should be red
        let inside = pixmap.pixel(30, 70).unwrap();
        assert_eq!((inside.red(), inside.green(), inside.blue()), (255, 0, 0));
        // Outside Rect should stay white (clipped by /BBox)
        let outside = pixmap.pixel(70, 70).unwrap();
        assert_eq!(
            (outside.red(), outside.green(), outside.blue()),
            (255, 255, 255)
        );
    }

    #[test]
    fn test_render_page_region_matches_full_page_all_rotations() {
        let mut doc = PdfDocument::new();
        let content = b"1 0 0 rg\n 10 20 30 40 re\n f\n 0 0 1 rg\n 60 100 25 50 re\n f\n";
        doc.add_page_with_content(120.0, 180.0, content.to_vec());

        for rotation in [0, 90, 180, 270] {
            let opts = RenderOptions {
                zoom: 2.0,
                rotation,
                ..Default::default()
            };
            let full = render_page(&doc, 0, &opts).expect("full render");
            let reg = RenderRegion {
                x: 20,
                y: 30,
                width: 110,
                height: 120,
            };
            let partial = render_page_region(&doc, 0, &opts, Some(reg), None).expect("region");
            assert_eq!(partial.width(), reg.width);
            assert_eq!(partial.height(), reg.height);
            for y in 0..reg.height {
                for x in 0..reg.width {
                    let expected = full.pixel(reg.x + x, reg.y + y).unwrap();
                    let actual = partial.pixel(x, y).unwrap();
                    assert_eq!(
                        actual, expected,
                        "mismatch at rot={rotation} ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn test_render_page_region_high_zoom_succeeds() {
        let mut doc = PdfDocument::new();
        doc.add_page_with_content(612.0, 792.0, b"0 0.5 0 rg\n 100 100 50 50 re\n f\n".to_vec());
        // Full page at 6400% zoom would exceed 64M pixel limit (~2 billion px),
        // but rendering just a 512x512 viewport region must succeed crisply.
        let opts = RenderOptions {
            zoom: 64.0,
            ..Default::default()
        };
        let reg = RenderRegion {
            x: 6400,
            y: 41000,
            width: 512,
            height: 512,
        };
        let partial = render_page_region(&doc, 0, &opts, Some(reg), None).expect("6400% region");
        assert_eq!((partial.width(), partial.height()), (512, 512));
    }
}
