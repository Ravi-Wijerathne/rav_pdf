//! Irreversible Content Redaction and Sanitization conforming to ISO 32000-1.
//!
//! Traceability: FR-15.1 - FR-15.4, FR-37.2 (ravpdf redact).

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};
use regex::Regex;
use serde::{Deserialize, Serialize};

/// Configurable options for redaction box appearance (FR-15.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RedactionAppearance {
    /// Fill color RGB [0.0..1.0]. Default is black [0.0, 0.0, 0.0].
    pub fill_color: [f32; 3],
    /// Overlay text (e.g. `"[REDACTED]"`, `"CONFIDENTIAL"`). `None` for solid fill without text.
    pub overlay_text: Option<String>,
    /// Text color RGB [0.0..1.0]. Default is white [1.0, 1.0, 1.0].
    pub text_color: [f32; 3],
    /// Font size (points). If None, automatically scaled to fit height.
    pub font_size: Option<f64>,
}

impl Default for RedactionAppearance {
    fn default() -> Self {
        Self {
            fill_color: [0.0, 0.0, 0.0],
            overlay_text: Some("[REDACTED]".into()),
            text_color: [1.0, 1.0, 1.0],
            font_size: None,
        }
    }
}

/// Options for Document Sanitization conforming to ISO 32000-1 / ISO 32000-2 (FR-15.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizeOptions {
    /// Remove document metadata (Author, Title, Subject, Keywords, Creator, Producer, Dates, and XMP stream).
    pub remove_metadata: bool,
    /// Remove all annotations, comments, and markup across all pages.
    pub remove_annotations: bool,
    /// Remove embedded file attachments.
    pub remove_attachments: bool,
    /// Remove document-level, page-level, and field-level JavaScript actions.
    pub remove_javascript: bool,
    /// Remove document outline/bookmarks.
    pub remove_bookmarks: bool,
    /// Flatten interactive form fields into permanent page content.
    pub flatten_forms: bool,
}

impl Default for SanitizeOptions {
    fn default() -> Self {
        Self {
            remove_metadata: true,
            remove_annotations: true,
            remove_attachments: true,
            remove_javascript: true,
            remove_bookmarks: false,
            flatten_forms: true,
        }
    }
}

/// Detailed report resulting from document sanitization (FR-15.5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizeReport {
    pub metadata_fields_removed: usize,
    pub xmp_metadata_removed: bool,
    pub annotations_removed: usize,
    pub attachments_removed: usize,
    pub javascript_scripts_removed: usize,
    pub bookmarks_removed: bool,
    pub forms_flattened: bool,
}

/// Redacts occurrences matching `pattern` regex across all page content streams,
/// replacing sensitive characters with redaction markers.
pub fn redact_pattern(doc: &mut PdfDocument, pattern: &str, replacement: &str) -> Result<usize> {
    let regex = Regex::new(pattern)
        .map_err(|e| PdfError::ParseError(format!("Invalid redaction regex: {}", e)))?;

    let mut total_redactions = 0;
    let page_ids = doc.page_ids();

    for &page_id in &page_ids {
        let page_obj = match doc.objects.get(&page_id) {
            Some(obj) => obj,
            None => continue,
        };
        let page_dict = match page_obj.as_dict() {
            Some(dict) => dict,
            None => continue,
        };

        let mut contents_ids = Vec::new();
        if let Some(contents_obj) = page_dict.get("Contents") {
            match contents_obj {
                Object::Reference(id) => contents_ids.push(*id),
                Object::Array(arr) => {
                    for item in arr {
                        if let Some(id) = item.as_reference() {
                            contents_ids.push(id);
                        }
                    }
                }
                _ => {}
            }
        }

        for content_id in contents_ids {
            if let Some(Object::Stream(ref mut stream)) = doc.objects.get_mut(&content_id) {
                if let Ok(decoded) = stream.decode() {
                    let content_str = String::from_utf8_lossy(&decoded);
                    if regex.is_match(&content_str) {
                        let count = regex.find_iter(&content_str).count();
                        total_redactions += count;
                        let replaced = regex.replace_all(&content_str, replacement);
                        stream.raw_data = replaced.as_bytes().to_vec();
                        let _ = stream.compress_flate();
                        stream.update_length();
                    }
                }
            }
        }
    }

    Ok(total_redactions)
}

/// Permanently redacts a rectangular region on a page with custom appearance (FR-15.1, FR-15.3, FR-15.4).
pub fn redact_page_area_with_appearance(
    doc: &mut PdfDocument,
    page_index: usize,
    rect: [f64; 4],
    appearance: &RedactionAppearance,
) -> Result<()> {
    let page_ids = doc.page_ids();
    let page_id = *page_ids
        .get(page_index)
        .ok_or_else(|| PdfError::InvalidStructure(format!("Page {} out of range", page_index)))?;

    let x = rect[0].min(rect[2]);
    let y = rect[1].min(rect[3]);
    let w = (rect[2] - rect[0]).abs();
    let h = (rect[3] - rect[1]).abs();
    let redact_box = [x, y, x + w, y + h];

    // Scrub underlying text-showing operators intersecting the redaction rect from existing streams (FR-15.3)
    let existing_contents: Vec<ravpdf_core::object::ObjectId> = doc
        .objects
        .get(&page_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get("Contents"))
        .map(|c| match c {
            Object::Reference(id) => vec![*id],
            Object::Array(arr) => arr.iter().filter_map(Object::as_reference).collect(),
            _ => Vec::new(),
        })
        .unwrap_or_default();

    for cid in existing_contents {
        if let Some(Object::Stream(ref mut stream)) = doc.objects.get_mut(&cid) {
            if let Ok(decoded) = stream.decode() {
                let (scrubbed, removed_count) = scrub_text_in_rect(&decoded, redact_box);
                if removed_count > 0 {
                    stream.raw_data = scrubbed;
                    let _ = stream.compress_flate();
                    stream.update_length();
                }
            }
        }
    }

    // Mask pixels of any Image XObject overlapping the redaction rectangle (FR-15.3)
    mask_overlapping_images(doc, page_index, redact_box, appearance.fill_color);

    let [fr, fg, fb] = appearance.fill_color;
    let mut instructions =
        if (fr - 0.0).abs() < 1e-4 && (fg - 0.0).abs() < 1e-4 && (fb - 0.0).abs() < 1e-4 {
            format!(
                "\nq\n0.0 0.0 0.0 rg\n{:.2} {:.2} {:.2} {:.2} re\nf\n",
                x, y, w, h
            )
        } else {
            format!(
                "\nq\n{:.3} {:.3} {:.3} rg\n{:.2} {:.2} {:.2} {:.2} re\nf\n",
                fr, fg, fb, x, y, w, h
            )
        };

    if let Some(ref text) = appearance.overlay_text {
        if !text.is_empty() {
            let font_size = appearance
                .font_size
                .unwrap_or_else(|| (h * 0.5).clamp(8.0, 14.0));
            let approx_char_w = font_size * 0.55;
            let text_w = text.len() as f64 * approx_char_w;
            let text_x = (x + (w - text_w) / 2.0).max(x + 2.0);
            let text_y = y + (h - font_size) / 2.0 + font_size * 0.2;

            let mut escaped = String::new();
            for c in text.chars() {
                match c {
                    '(' => escaped.push_str("\\("),
                    ')' => escaped.push_str("\\)"),
                    '\\' => escaped.push_str("\\\\"),
                    _ => escaped.push(c),
                }
            }

            let [tr, tg, tb] = appearance.text_color;
            instructions.push_str(&format!(
                "BT\n/F1 {:.2} Tf\n{:.3} {:.3} {:.3} rg\n{:.2} {:.2} Td\n({}) Tj\nET\n",
                font_size, tr, tg, tb, text_x, text_y, escaped
            ));
        }
    }

    instructions.push_str("Q\n");

    let stream_id = doc.next_object_id();
    let mut stream = PdfStream::with_plain_data(PdfDictionary::new(), instructions.into_bytes());
    let _ = stream.compress_flate();
    doc.objects.insert(stream_id, Object::Stream(stream));

    // Append to page Contents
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
        Some(Object::Reference(orig_id)) => {
            let orig = *orig_id;
            page_dict.insert(
                "Contents",
                vec![Object::Reference(orig), Object::Reference(stream_id)],
            );
        }
        _ => {
            page_dict.insert("Contents", stream_id);
        }
    }

    if appearance.overlay_text.is_some() {
        ensure_font_f1(page_dict);
    }

    Ok(())
}

/// Permanently redacts a rectangular region on a page (FR-15.1, FR-15.2, FR-15.3).
pub fn redact_page_area(
    doc: &mut PdfDocument,
    page_index: usize,
    rect: [f64; 4],
    overlay_text: Option<&str>,
) -> Result<()> {
    redact_page_area_with_appearance(
        doc,
        page_index,
        rect,
        &RedactionAppearance {
            overlay_text: overlay_text.map(String::from),
            ..Default::default()
        },
    )
}

/// Permanently applies a batch of marked redactions across pages (FR-15.1, FR-15.3, FR-15.6).
pub fn apply_batch_redactions(
    doc: &mut PdfDocument,
    redactions: &[(usize, [f64; 4], RedactionAppearance)],
) -> Result<usize> {
    for (page_idx, rect, appearance) in redactions {
        redact_page_area_with_appearance(doc, *page_idx, *rect, appearance)?;
    }
    Ok(redactions.len())
}

/// Automatically removes sensitive metadata, comments, attachments, scripts, and hidden content (FR-15.5).
pub fn sanitize_document(
    doc: &mut PdfDocument,
    options: &SanitizeOptions,
) -> Result<SanitizeReport> {
    let mut report = SanitizeReport::default();

    // 1. Remove metadata
    if options.remove_metadata {
        if let Some(info_id) = doc.info_id {
            if let Some(Object::Dictionary(info_dict)) = doc.objects.remove(&info_id) {
                report.metadata_fields_removed = info_dict.map.len();
            }
            doc.info_id = None;
        }

        let mut meta_stream_id = None;
        if let Some(catalog) = doc.catalog_mut() {
            if let Some(meta_obj) = catalog.remove("Metadata") {
                meta_stream_id = meta_obj.as_reference();
                report.xmp_metadata_removed = true;
            }
        }
        if let Some(meta_id) = meta_stream_id {
            doc.objects.remove(&meta_id);
        }
    }

    // 2. Remove annotations
    if options.remove_annotations {
        let mut annot_ids_to_remove = Vec::new();
        let page_ids = doc.page_ids();
        for pid in page_ids {
            if let Some(page_dict) = doc.objects.get_mut(&pid).and_then(Object::as_dict_mut) {
                if let Some(Object::Array(annots)) = page_dict.remove("Annots") {
                    report.annotations_removed += annots.len();
                    for a in annots {
                        if let Some(aid) = a.as_reference() {
                            annot_ids_to_remove.push(aid);
                        }
                    }
                }
            }
        }
        for aid in annot_ids_to_remove {
            doc.objects.remove(&aid);
        }
    }

    // 3. Remove embedded file attachments
    if options.remove_attachments {
        let mut ef_id = None;
        if let Some(catalog) = doc.catalog_mut() {
            if let Some(names_dict) = catalog.get_dict_mut("Names") {
                if let Some(ef_obj) = names_dict.remove("EmbeddedFiles") {
                    ef_id = ef_obj.as_reference();
                    report.attachments_removed += 1;
                }
            }
            if let Some(af_obj) = catalog.remove("AF") {
                if let Some(arr) = af_obj.as_array() {
                    report.attachments_removed += arr.len();
                }
            }
        }
        if let Some(eid) = ef_id {
            doc.objects.remove(&eid);
        }
    }

    // 4. Remove JavaScript
    if options.remove_javascript {
        let mut js_id = None;
        if let Some(catalog) = doc.catalog_mut() {
            if let Some(names_dict) = catalog.get_dict_mut("Names") {
                if let Some(js_obj) = names_dict.remove("JavaScript") {
                    js_id = js_obj.as_reference();
                    report.javascript_scripts_removed += 1;
                }
            }
            if catalog.remove("OpenAction").is_some() {
                report.javascript_scripts_removed += 1;
            }
            if catalog.remove("AA").is_some() {
                report.javascript_scripts_removed += 1;
            }
        }
        if let Some(jid) = js_id {
            doc.objects.remove(&jid);
        }

        let page_ids = doc.page_ids();
        for pid in page_ids {
            if let Some(page_dict) = doc.objects.get_mut(&pid).and_then(Object::as_dict_mut) {
                if page_dict.remove("AA").is_some() {
                    report.javascript_scripts_removed += 1;
                }
            }
        }
    }

    // 5. Remove bookmarks
    if options.remove_bookmarks {
        let mut outlines_id = None;
        if let Some(catalog) = doc.catalog_mut() {
            if let Some(outlines) = catalog.remove("Outlines") {
                outlines_id = outlines.as_reference();
                report.bookmarks_removed = true;
            }
        }
        if let Some(oid) = outlines_id {
            doc.objects.remove(&oid);
        }
    }

    // 6. Flatten form fields
    if options.flatten_forms {
        ravpdf_forms::flatten_form(doc)?;
        report.forms_flattened = true;
    }

    Ok(report)
}

/// Permanently overwrites pixel data inside any Image XObject region overlapping `redact_box`
/// (supports 8-bpc `DeviceRGB`, `DeviceGray`, and `DeviceCMYK` images; FR-15.3).
fn mask_overlapping_images(
    doc: &mut PdfDocument,
    page_index: usize,
    redact_box: [f64; 4],
    fill_color: [f32; 3],
) {
    let images = match ravpdf_edit::extract_page_images(doc, page_index) {
        Ok(list) => list,
        Err(_) => return,
    };

    let fr_u8 = (fill_color[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let fg_u8 = (fill_color[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let fb_u8 = (fill_color[2].clamp(0.0, 1.0) * 255.0).round() as u8;

    for img in images {
        if img.bits_per_component != 8
            || img.pixel_width == 0
            || img.pixel_height == 0
            || img.display_width <= 0.0
            || img.display_height <= 0.0
        {
            continue;
        }
        let img_x0 = img.display_x;
        let img_y0 = img.display_y;
        let img_x1 = img.display_x + img.display_width;
        let img_y1 = img.display_y + img.display_height;

        let ix0 = redact_box[0].max(img_x0);
        let iy0 = redact_box[1].max(img_y0);
        let ix1 = redact_box[2].min(img_x1);
        let iy1 = redact_box[3].min(img_y1);
        if ix1 <= ix0 || iy1 <= iy0 {
            continue;
        }

        let channels: usize = match img.color_space.as_str() {
            "DeviceRGB" => 3,
            "DeviceGray" => 1,
            "DeviceCMYK" => 4,
            _ => continue,
        };
        let pw = img.pixel_width as usize;
        let ph = img.pixel_height as usize;
        let expected_len = match pw.checked_mul(ph).and_then(|v| v.checked_mul(channels)) {
            Some(n) => n,
            None => continue,
        };

        // PDF image rows are stored top-to-bottom while user space Y grows bottom-to-top.
        let px0 = (((ix0 - img_x0) / img.display_width) * pw as f64)
            .floor()
            .clamp(0.0, pw as f64) as usize;
        let px1 = (((ix1 - img_x0) / img.display_width) * pw as f64)
            .ceil()
            .clamp(0.0, pw as f64) as usize;
        let py0 = (((img_y1 - iy1) / img.display_height) * ph as f64)
            .floor()
            .clamp(0.0, ph as f64) as usize;
        let py1 = (((img_y1 - iy0) / img.display_height) * ph as f64)
            .ceil()
            .clamp(0.0, ph as f64) as usize;

        if let Some(Object::Stream(ref mut stream)) = doc.objects.get_mut(&img.obj_id) {
            if let Ok(mut pixels) = stream.decode() {
                if pixels.len() != expected_len {
                    continue;
                }
                for row in py0..py1 {
                    for col in px0..px1 {
                        let base = (row * pw + col) * channels;
                        match channels {
                            3 => {
                                pixels[base] = fr_u8;
                                pixels[base + 1] = fg_u8;
                                pixels[base + 2] = fb_u8;
                            }
                            1 => {
                                let lum = ((0.299 * fill_color[0]
                                    + 0.587 * fill_color[1]
                                    + 0.114 * fill_color[2])
                                    .clamp(0.0, 1.0)
                                    * 255.0)
                                    .round() as u8;
                                pixels[base] = lum;
                            }
                            4 => {
                                let r = fill_color[0].clamp(0.0, 1.0);
                                let g = fill_color[1].clamp(0.0, 1.0);
                                let b = fill_color[2].clamp(0.0, 1.0);
                                let k = 1.0 - r.max(g).max(b);
                                let (c, m, y) = if k < 1.0 - 1e-6 {
                                    (
                                        (1.0 - r - k) / (1.0 - k),
                                        (1.0 - g - k) / (1.0 - k),
                                        (1.0 - b - k) / (1.0 - k),
                                    )
                                } else {
                                    (0.0, 0.0, 0.0)
                                };
                                pixels[base] = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                                pixels[base + 1] = (m.clamp(0.0, 1.0) * 255.0).round() as u8;
                                pixels[base + 2] = (y.clamp(0.0, 1.0) * 255.0).round() as u8;
                                pixels[base + 3] = (k.clamp(0.0, 1.0) * 255.0).round() as u8;
                            }
                            _ => {}
                        }
                    }
                }
                stream.dict.map.remove(&PdfName::new("Filter"));
                stream.dict.map.remove(&PdfName::new("DecodeParms"));
                stream.raw_data = pixels;
                let _ = stream.compress_flate();
                stream.update_length();
            }
        }
    }
}

/// Removes text-showing operators (`Tj`, `TJ`, `'`, `"`) whose tracked position intersects `rect`
/// from a decoded PDF content stream so redacted text cannot be recovered (FR-15.3).
fn scrub_text_in_rect(data: &[u8], rect: [f64; 4]) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(data.len());
    let mut removed = 0usize;
    let mut state_stack: Vec<([f64; 6], f64)> = Vec::new();
    let mut ctm = [1.0f64, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tm = [1.0f64, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tlm = [1.0f64, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut font_size = 12.0f64;
    let mut leading = 0.0f64;

    let mut i = 0usize;
    // Track (raw_bytes, numeric_value_if_number, text_len_if_string) for the current operator
    let mut operands: Vec<(Vec<u8>, Option<f64>, Option<usize>)> = Vec::new();

    while i < data.len() {
        // Preserve whitespace while collecting tokens
        if data[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if data[i] == b'%' {
            let start = i;
            while i < data.len() && data[i] != b'\r' && data[i] != b'\n' {
                i += 1;
            }
            out.extend_from_slice(&data[start..i]);
            out.push(b'\n');
            continue;
        }

        // Tokenize next operand or operator
        let start = i;
        let (tok_bytes, num_val, str_len, is_op) = if data[i] == b'(' {
            i += 1;
            let mut depth = 1usize;
            let mut esc = false;
            while i < data.len() && depth > 0 {
                let c = data[i];
                if esc {
                    esc = false;
                } else if c == b'\\' {
                    esc = true;
                } else if c == b'(' {
                    depth += 1;
                } else if c == b')' {
                    depth -= 1;
                }
                i += 1;
            }
            let raw = data[start..i].to_vec();
            let approx_chars = raw.len().saturating_sub(2);
            (raw, None, Some(approx_chars), false)
        } else if data[i] == b'<' && i + 1 < data.len() && data[i + 1] != b'<' {
            i += 1;
            while i < data.len() && data[i] != b'>' {
                i += 1;
            }
            if i < data.len() {
                i += 1;
            }
            let raw = data[start..i].to_vec();
            let approx_chars = raw.len().saturating_sub(2) / 2;
            (raw, None, Some(approx_chars), false)
        } else if data[i] == b'[' {
            i += 1;
            let mut depth = 1usize;
            let mut in_str = false;
            let mut str_depth = 0usize;
            let mut esc = false;
            let mut approx_chars = 0usize;
            while i < data.len() && depth > 0 {
                let c = data[i];
                if in_str {
                    if esc {
                        esc = false;
                    } else if c == b'\\' {
                        esc = true;
                    } else if c == b'(' {
                        str_depth += 1;
                    } else if c == b')' {
                        str_depth -= 1;
                        if str_depth == 0 {
                            in_str = false;
                        }
                    } else {
                        approx_chars += 1;
                    }
                } else if c == b'(' {
                    in_str = true;
                    str_depth = 1;
                } else if c == b'[' {
                    depth += 1;
                } else if c == b']' {
                    depth -= 1;
                }
                i += 1;
            }
            (data[start..i].to_vec(), None, Some(approx_chars), false)
        } else if data[i] == b'/' {
            i += 1;
            while i < data.len()
                && !data[i].is_ascii_whitespace()
                && !matches!(data[i], b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']')
            {
                i += 1;
            }
            (data[start..i].to_vec(), None, None, false)
        } else if data[i] == b'<' && i + 1 < data.len() && data[i + 1] == b'<' {
            i += 2;
            let mut depth = 1usize;
            while i + 1 < data.len() && depth > 0 {
                if data[i] == b'<' && data[i + 1] == b'<' {
                    depth += 1;
                    i += 2;
                } else if data[i] == b'>' && data[i + 1] == b'>' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            (data[start..i].to_vec(), None, None, false)
        } else {
            while i < data.len()
                && !data[i].is_ascii_whitespace()
                && !matches!(
                    data[i],
                    b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'%'
                )
            {
                i += 1;
            }
            if i == start {
                i += 1;
            }
            let raw = data[start..i].to_vec();
            let s = String::from_utf8_lossy(&raw);
            let num = s.parse::<f64>().ok();
            let op = num.is_none() && !matches!(s.as_ref(), "true" | "false" | "null");
            (raw, num, None, op)
        };

        if !is_op {
            operands.push((tok_bytes, num_val, str_len));
            continue;
        }

        let op_str = String::from_utf8_lossy(&tok_bytes).into_owned();
        let nums: Vec<f64> = operands.iter().filter_map(|o| o.1).collect();
        let mut drop_op = false;

        match op_str.as_str() {
            "q" => state_stack.push((ctm, font_size)),
            "Q" => {
                if let Some((prev_ctm, prev_fs)) = state_stack.pop() {
                    ctm = prev_ctm;
                    font_size = prev_fs;
                }
            }
            "cm" if nums.len() >= 6 => {
                let m = [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]];
                ctm = mul_mat6(m, ctm);
            }
            "BT" => {
                tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                tlm = tm;
            }
            "Tf" if !nums.is_empty() => {
                font_size = nums[nums.len() - 1].abs().max(1.0);
            }
            "TL" if !nums.is_empty() => {
                leading = nums[nums.len() - 1];
            }
            "Td" if nums.len() >= 2 => {
                let (tx, ty) = (nums[nums.len() - 2], nums[nums.len() - 1]);
                tlm = mul_mat6([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                tm = tlm;
            }
            "TD" if nums.len() >= 2 => {
                let (tx, ty) = (nums[nums.len() - 2], nums[nums.len() - 1]);
                leading = -ty;
                tlm = mul_mat6([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                tm = tlm;
            }
            "T*" => {
                tlm = mul_mat6([1.0, 0.0, 0.0, 1.0, 0.0, -leading], tlm);
                tm = tlm;
            }
            "Tm" if nums.len() >= 6 => {
                let n = nums.len();
                tm = [
                    nums[n - 6],
                    nums[n - 5],
                    nums[n - 4],
                    nums[n - 3],
                    nums[n - 2],
                    nums[n - 1],
                ];
                tlm = tm;
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if op_str == "'" || op_str == "\"" {
                    tlm = mul_mat6([1.0, 0.0, 0.0, 1.0, 0.0, -leading], tlm);
                    tm = tlm;
                }
                let combined = mul_mat6(tm, ctm);
                let tx = combined[4];
                let ty = combined[5];
                let scale_y = (combined[1].hypot(combined[3])).max(1.0);
                let scale_x = (combined[0].hypot(combined[2])).max(1.0);
                let approx_chars = operands.iter().filter_map(|o| o.2).sum::<usize>() as f64;
                let text_w = (approx_chars * font_size * 0.55 * scale_x).max(font_size * 0.5);
                let text_h = font_size * scale_y;
                let text_box = [tx, ty - text_h * 0.25, tx + text_w, ty + text_h * 0.95];

                let intersects = text_box[0] < rect[2]
                    && text_box[2] > rect[0]
                    && text_box[1] < rect[3]
                    && text_box[3] > rect[1];
                if intersects {
                    drop_op = true;
                    removed += 1;
                }
            }
            _ => {}
        }

        if !drop_op {
            for (ob, _, _) in &operands {
                out.extend_from_slice(ob);
                out.push(b' ');
            }
            out.extend_from_slice(&tok_bytes);
            out.push(b'\n');
        } else if op_str == "'" || op_str == "\"" {
            // Preserve line advance when dropping ' or " so subsequent text stays aligned
            out.extend_from_slice(b"T*\n");
        }
        operands.clear();
    }

    (out, removed)
}

fn mul_mat6(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn ensure_font_f1(page_dict: &mut PdfDictionary) {
    let resources = page_dict
        .map
        .entry(PdfName::new("Resources"))
        .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));

    if let Object::Dictionary(res_dict) = resources {
        let font_dict = res_dict
            .map
            .entry(PdfName::new("Font"))
            .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));

        if let Object::Dictionary(fonts) = font_dict {
            if !fonts.contains_key("F1") {
                let mut f1 = PdfDictionary::new();
                f1.insert("Type", PdfName::new("Font"));
                f1.insert("Subtype", PdfName::new("Type1"));
                f1.insert("BaseFont", PdfName::new("Helvetica"));
                fonts.insert("F1", f1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::object::PdfString;

    #[test]
    fn test_redact_page_area() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        redact_page_area(
            &mut doc,
            0,
            [100.0, 200.0, 300.0, 250.0],
            Some("[REDACTED]"),
        )
        .expect("redact page area");

        let content = doc.get_page_content(0).unwrap_or_default();
        let content_str = String::from_utf8_lossy(&content);
        assert!(content_str.contains("0.0 0.0 0.0 rg"));
        assert!(content_str.contains("([REDACTED]) Tj"));
    }

    #[test]
    fn test_redact_appearance_and_batch() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let app = RedactionAppearance {
            fill_color: [0.8, 0.1, 0.1],
            overlay_text: Some("CONFIDENTIAL".into()),
            text_color: [1.0, 1.0, 0.0],
            font_size: Some(10.0),
        };

        let batch = vec![
            (0, [50.0, 100.0, 200.0, 130.0], app.clone()),
            (0, [250.0, 100.0, 400.0, 130.0], app),
        ];

        let count = apply_batch_redactions(&mut doc, &batch).expect("apply batch redactions");
        assert_eq!(count, 2);

        let content = doc.get_page_content(0).unwrap_or_default();
        let content_str = String::from_utf8_lossy(&content);
        assert!(content_str.contains("0.800 0.100 0.100 rg"));
        assert!(content_str.contains("1.000 1.000 0.000 rg"));
        assert!(content_str.contains("(CONFIDENTIAL) Tj"));
    }

    #[test]
    fn test_sanitize_document_full_lifecycle() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        // Add metadata
        let info_id = doc.next_object_id();
        let mut info_dict = PdfDictionary::new();
        info_dict.insert("Author", PdfString::from_str("Secret Agent"));
        info_dict.insert("Title", PdfString::from_str("Classified Report"));
        doc.objects.insert(info_id, Object::Dictionary(info_dict));
        doc.info_id = Some(info_id);

        // Add annotation
        let annot_id = doc.next_object_id();
        let mut annot_dict = PdfDictionary::new();
        annot_dict.insert("Type", PdfName::new("Annot"));
        annot_dict.insert("Subtype", PdfName::new("Text"));
        doc.objects.insert(annot_id, Object::Dictionary(annot_dict));
        let page0 = doc.page_ids()[0];
        if let Some(page_dict) = doc.objects.get_mut(&page0).and_then(Object::as_dict_mut) {
            page_dict.insert("Annots", vec![Object::Reference(annot_id)]);
        }

        // Add form field
        let field = ravpdf_forms::FormField::new_text("SSN", [100.0, 200.0, 250.0, 220.0]);
        let _ = ravpdf_forms::add_form_field(&mut doc, 0, &field);

        let options = SanitizeOptions::default();
        let report = sanitize_document(&mut doc, &options).expect("sanitize doc");

        assert_eq!(report.metadata_fields_removed, 2);
        assert_eq!(report.annotations_removed, 2);
        assert!(report.forms_flattened);
        assert!(doc.info_id.is_none());
    }

    #[test]
    fn test_redact_area_scrubs_underlying_text_operators() {
        let mut doc = PdfDocument::new();
        doc.add_page_with_content(
            612.0,
            792.0,
            b"BT /F1 12 Tf 100 205 Td (SSN 123-45-6789) Tj 0 200 Td (Public Header) Tj ET".to_vec(),
        );

        redact_page_area(&mut doc, 0, [95.0, 195.0, 260.0, 225.0], Some("[REDACTED]"))
            .expect("redact area");

        let content_str = String::from_utf8_lossy(&doc.get_page_content(0).unwrap()).into_owned();
        assert!(
            !content_str.contains("123-45-6789"),
            "redacted text must be removed from stream: {}",
            content_str
        );
        assert!(
            content_str.contains("Public Header"),
            "non-overlapping text must remain: {}",
            content_str
        );
    }

    #[test]
    fn test_redact_area_masks_overlapping_image_pixels() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        // White 10x10 RGB image placed at [100, 100, 200, 200]
        let white_rgb = vec![255u8; 10 * 10 * 3];
        ravpdf_edit::insert_raw_image(&mut doc, 0, white_rgb, 10, 10, 100.0, 100.0, 100.0, 100.0)
            .expect("insert image");

        // Redact the top-left quadrant [100, 150, 150, 200] in solid black
        redact_page_area(&mut doc, 0, [100.0, 150.0, 150.0, 200.0], None).expect("redact image");

        let images = ravpdf_edit::extract_page_images(&doc, 0).expect("extract images");
        assert_eq!(images.len(), 1);
        let pixels = match doc.objects.get(&images[0].obj_id) {
            Some(Object::Stream(s)) => s.decode().expect("decode masked image"),
            _ => panic!("missing image stream"),
        };
        // Top-left pixel (row 0, col 0) must be black (0, 0, 0)
        assert_eq!(&pixels[0..3], &[0, 0, 0]);
        // Bottom-right pixel (row 9, col 9) must remain white (255, 255, 255)
        let br = (9 * 10 + 9) * 3;
        assert_eq!(&pixels[br..br + 3], &[255, 255, 255]);
    }
}
