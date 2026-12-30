//! PDF Optimization, Size Reduction, and Space Usage Audit.
//!
//! Traceability:
//! - FR-25.1 (One-click Reduce File Size)
//! - FR-25.2 (Advanced PDF Optimizer granular panel options)
//! - FR-25.3 (Images Panel: configurable downsampling & Flate recompression)
//! - FR-25.5 (Transparency Panel: flatten transparency with raster/vector balance)
//! - FR-25.6 (Discard Objects Panel: submissions, indexes, thumbnails, tags, smooth lines, alternates, print settings)
//! - FR-25.7 (Discard User Data Panel: comments, form data, private metadata, attachments, unreferenced objects, external links)
//! - FR-25.8 (Clean Up Panel: invalid bookmarks/links, compress streams, linearize, consolidate duplicate resources)
//! - FR-25.9 (Audit Space Usage by component)
//! - FR-25.10 (Configurable target PDF version 1.3-2.0)

use anyhow::{anyhow, Result};
use image::imageops::{resize, FilterType};
use image::{GrayImage, RgbImage};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::linearize::linearize_document;
use crate::print_production::{flatten_document_transparency, TransparencyFlattenConfig};

/// Space usage breakdown of a PDF document (FR-25.9).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpaceAudit {
    pub total_bytes: usize,
    pub content_stream_bytes: usize,
    pub image_bytes: usize,
    pub font_bytes: usize,
    pub metadata_bytes: usize,
    pub structure_bytes: usize,
}

impl SpaceAudit {
    pub fn content_percent(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.content_stream_bytes as f64 / self.total_bytes as f64) * 100.0
        }
    }

    pub fn image_percent(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.image_bytes as f64 / self.total_bytes as f64) * 100.0
        }
    }

    pub fn font_percent(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.font_bytes as f64 / self.total_bytes as f64) * 100.0
        }
    }

    pub fn metadata_percent(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.metadata_bytes as f64 / self.total_bytes as f64) * 100.0
        }
    }

    pub fn structure_percent(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.structure_bytes as f64 / self.total_bytes as f64) * 100.0
        }
    }
}

/// Resampling filter used for image downsampling (FR-25.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DownsampleMethod {
    #[default]
    None,
    Subsample,
    Bilinear,
    Bicubic,
}

/// Image optimization panel settings (FR-25.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageOptimizationOptions {
    /// Target resolution in DPI when downsampling is triggered.
    pub target_dpi: f64,
    /// Only downsample images whose placed DPI exceeds this threshold.
    pub threshold_dpi: f64,
    /// Downsampling algorithm.
    pub method: DownsampleMethod,
    /// Compress uncompressed Image XObjects using FlateDecode.
    pub recompress_flate: bool,
}

impl Default for ImageOptimizationOptions {
    fn default() -> Self {
        Self {
            target_dpi: 150.0,
            threshold_dpi: 225.0,
            method: DownsampleMethod::None,
            recompress_flate: true,
        }
    }
}

/// Discard Objects panel settings (FR-25.6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardObjectsOptions {
    pub remove_form_submissions: bool,
    pub remove_search_indexes: bool,
    pub remove_thumbnails: bool,
    pub remove_document_tags: bool,
    pub remove_alternate_images: bool,
    pub remove_print_settings: bool,
    pub remove_smooth_lines: bool,
}

/// Discard User Data panel settings (FR-25.7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardUserDataOptions {
    pub remove_comments: bool,
    pub remove_form_data: bool,
    pub remove_private_metadata: bool,
    pub remove_attachments: bool,
    pub remove_unreferenced_objects: bool,
    pub remove_external_links: bool,
}

impl Default for DiscardUserDataOptions {
    fn default() -> Self {
        Self {
            remove_comments: false,
            remove_form_data: false,
            remove_private_metadata: false,
            remove_attachments: false,
            remove_unreferenced_objects: true,
            remove_external_links: false,
        }
    }
}

/// Clean Up panel settings (FR-25.8, FR-25.10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanUpOptions {
    pub remove_invalid_bookmarks: bool,
    pub remove_invalid_links: bool,
    pub compress_streams: bool,
    pub consolidate_duplicate_resources: bool,
    /// Linearize output when using [`optimize_document_to_bytes`].
    pub linearize: bool,
    /// Pack eligible indirect objects into PDF 1.5+ `/ObjStm` object streams with an `/XRef` stream (FR-25.11).
    pub use_object_streams: bool,
    /// Optional target PDF compatibility version (`(1, 3)` through `(1, 7)` or `(2, 0)`).
    pub target_pdf_version: Option<(u8, u8)>,
}

impl Default for CleanUpOptions {
    fn default() -> Self {
        Self {
            remove_invalid_bookmarks: false,
            remove_invalid_links: false,
            compress_streams: true,
            consolidate_duplicate_resources: false,
            linearize: false,
            use_object_streams: false,
            target_pdf_version: None,
        }
    }
}

/// Complete configuration for the Advanced PDF Optimizer (FR-25.2 - FR-25.10).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OptimizationOptions {
    pub images: ImageOptimizationOptions,
    pub flatten_transparency: Option<TransparencyFlattenConfig>,
    pub discard_objects: DiscardObjectsOptions,
    pub discard_user_data: DiscardUserDataOptions,
    pub clean_up: CleanUpOptions,
}

/// Results and metrics from optimizing a PDF document (FR-25.1 - FR-25.10).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OptimizationStats {
    pub original_bytes: usize,
    pub optimized_bytes: usize,
    pub streams_compressed: usize,
    pub objects_removed: usize,
    #[serde(default)]
    pub images_downsampled: usize,
    #[serde(default)]
    pub duplicates_consolidated: usize,
    #[serde(default)]
    pub objects_discarded: usize,
    #[serde(default)]
    pub invalid_items_removed: usize,
    #[serde(default)]
    pub extgstate_flattened: usize,
    #[serde(default)]
    pub transparency_groups_removed: usize,
}

impl OptimizationStats {
    pub fn saved_bytes(&self) -> usize {
        self.original_bytes.saturating_sub(self.optimized_bytes)
    }

    pub fn reduction_percent(&self) -> f64 {
        if self.original_bytes == 0 {
            0.0
        } else {
            (self.saved_bytes() as f64 / self.original_bytes as f64) * 100.0
        }
    }
}

/// Recursively discovers all `ObjectId` references within an `Object`.
fn collect_references(obj: &Object, refs: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => refs.push(*id),
        Object::Array(arr) => {
            for item in arr {
                collect_references(item, refs);
            }
        }
        Object::Dictionary(dict) => {
            for val in dict.map.values() {
                collect_references(val, refs);
            }
        }
        Object::Stream(stream) => {
            for val in stream.dict.map.values() {
                collect_references(val, refs);
            }
        }
        _ => {}
    }
}

/// Estimates the serialized byte footprint of a PDF dictionary/object for space auditing.
fn estimate_object_bytes(obj: &Object) -> usize {
    match obj {
        Object::Null => 4,
        Object::Boolean(true) => 4,
        Object::Boolean(false) => 5,
        Object::Integer(i) => i.to_string().len(),
        Object::Real(r) => format!("{:.4}", r).len(),
        Object::Name(n) => 1 + n.as_str().len(),
        Object::String(s) => s.bytes.len() + 2,
        Object::Reference(id) => format!("{} {} R", id.number, id.generation).len(),
        Object::Array(arr) => {
            2 + arr
                .iter()
                .map(|item| estimate_object_bytes(item) + 1)
                .sum::<usize>()
        }
        Object::Dictionary(dict) => {
            4 + dict
                .map
                .iter()
                .map(|(k, v)| k.as_str().len() + 2 + estimate_object_bytes(v) + 1)
                .sum::<usize>()
        }
        Object::Stream(stream) => {
            let dict_est = 4 + stream
                .dict
                .map
                .iter()
                .map(|(k, v)| k.as_str().len() + 2 + estimate_object_bytes(v) + 1)
                .sum::<usize>();
            dict_est + stream.raw_data.len() + 18
        }
    }
}

/// Deterministic canonical string fingerprint for deduplicating PDF objects/streams.
fn write_object_fingerprint(obj: &Object, out: &mut String) {
    match obj {
        Object::Null => out.push_str("N;"),
        Object::Boolean(b) => out.push_str(if *b { "B1;" } else { "B0;" }),
        Object::Integer(i) => {
            out.push('I');
            out.push_str(&i.to_string());
            out.push(';');
        }
        Object::Real(r) => {
            out.push('F');
            out.push_str(&r.to_bits().to_string());
            out.push(';');
        }
        Object::Name(n) => {
            out.push('M');
            out.push_str(&n.as_str().len().to_string());
            out.push(':');
            out.push_str(n.as_str());
            out.push(';');
        }
        Object::String(s) => {
            out.push('S');
            let bytes = &s.bytes;
            out.push_str(&bytes.len().to_string());
            out.push(':');
            for b in bytes {
                out.push_str(&format!("{:02x}", b));
            }
            out.push(';');
        }
        Object::Reference(id) => {
            out.push('R');
            out.push_str(&id.number.to_string());
            out.push(':');
            out.push_str(&id.generation.to_string());
            out.push(';');
        }
        Object::Array(arr) => {
            out.push('[');
            for item in arr {
                write_object_fingerprint(item, out);
            }
            out.push(']');
        }
        Object::Dictionary(dict) => {
            out.push('{');
            for (k, v) in &dict.map {
                out.push_str(&k.as_str().len().to_string());
                out.push(':');
                out.push_str(k.as_str());
                out.push('=');
                write_object_fingerprint(v, out);
            }
            out.push('}');
        }
        Object::Stream(stream) => {
            out.push('T');
            out.push('{');
            for (k, v) in &stream.dict.map {
                out.push_str(&k.as_str().len().to_string());
                out.push(':');
                out.push_str(k.as_str());
                out.push('=');
                write_object_fingerprint(v, out);
            }
            out.push('}');
        }
    }
}

/// Recursively remaps `Object::Reference` targets using `remap`.
fn remap_references(obj: &mut Object, remap: &HashMap<ObjectId, ObjectId>) {
    match obj {
        Object::Reference(id) => {
            if let Some(&target) = remap.get(id) {
                *id = target;
            }
        }
        Object::Array(arr) => {
            for item in arr {
                remap_references(item, remap);
            }
        }
        Object::Dictionary(dict) => {
            for val in dict.map.values_mut() {
                remap_references(val, remap);
            }
        }
        Object::Stream(stream) => {
            for val in stream.dict.map.values_mut() {
                remap_references(val, remap);
            }
        }
        _ => {}
    }
}

/// Audits the space usage breakdown of a PDF document (FR-25.9).
pub fn audit_space_usage(doc: &PdfDocument) -> SpaceAudit {
    let mut audit = SpaceAudit::default();
    let doc_bytes = doc.to_bytes().unwrap_or_default();
    audit.total_bytes = doc_bytes.len();

    let mut accounted_bytes = 0usize;

    for (id, obj) in &doc.objects {
        match obj {
            Object::Stream(s) => {
                let len = s.raw_data.len();
                accounted_bytes += len;
                let subtype = s.dict.get_name("Subtype").unwrap_or_default();
                let obj_type = s.dict.get_name("Type").unwrap_or_default();

                if subtype.eq_ignore_ascii_case("Image") {
                    audit.image_bytes += len;
                } else if obj_type.eq_ignore_ascii_case("Font")
                    || subtype.eq_ignore_ascii_case("Type1C")
                    || subtype.eq_ignore_ascii_case("CIDFontType0C")
                {
                    audit.font_bytes += len;
                } else if Some(*id) == doc.info_id
                    || obj_type.eq_ignore_ascii_case("Metadata")
                    || subtype.eq_ignore_ascii_case("XML")
                {
                    audit.metadata_bytes += len;
                } else {
                    audit.content_stream_bytes += len;
                }
            }
            Object::Dictionary(d)
                if Some(*id) == doc.info_id
                    || d.get_name("Type")
                        .unwrap_or_default()
                        .eq_ignore_ascii_case("Metadata") =>
            {
                let est = estimate_object_bytes(obj);
                audit.metadata_bytes += est;
                accounted_bytes += est;
            }
            _ => {}
        }
    }

    audit.structure_bytes = audit.total_bytes.saturating_sub(accounted_bytes);
    audit
}

/// Validates target PDF compatibility version (`1.3`..=`1.7` or `2.0`).
fn validate_target_version(ver: (u8, u8)) -> Result<()> {
    let ok = (ver.0 == 1 && (3..=7).contains(&ver.1)) || (ver.0 == 2 && ver.1 == 0);
    if ok {
        Ok(())
    } else {
        Err(anyhow!(
            "Unsupported target PDF version {}.{}; expected 1.3-1.7 or 2.0",
            ver.0,
            ver.1
        ))
    }
}

/// Returns true if `action_obj` resolves to an action dict with `/S == target_s`.
fn action_has_subtype(doc: &PdfDocument, action_obj: &Object, target_s: &str) -> bool {
    doc.resolve(action_obj)
        .and_then(Object::as_dict)
        .and_then(|d| d.get_name("S"))
        == Some(target_s)
}

/// Removes matching `/S` actions from an `/AA` dictionary (inline or indirect).
fn strip_aa_by_subtype(doc: &mut PdfDocument, owner_id: ObjectId, target_s: &str) -> usize {
    let aa_ref = doc
        .get_object(owner_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get("AA"))
        .and_then(Object::as_reference);

    let mut removed = 0;
    if let Some(aa_id) = aa_ref {
        let keys_to_remove: Vec<PdfName> = doc
            .get_object(aa_id)
            .and_then(Object::as_dict)
            .map(|aa| {
                aa.map
                    .iter()
                    .filter(|(_, v)| action_has_subtype(doc, v, target_s))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        if !keys_to_remove.is_empty() {
            let empty = if let Some(aa) = doc.get_object_mut(aa_id).and_then(Object::as_dict_mut) {
                for k in &keys_to_remove {
                    aa.map.remove(k);
                    removed += 1;
                }
                aa.map.is_empty()
            } else {
                false
            };
            if empty {
                if let Some(owner) = doc.get_object_mut(owner_id).and_then(Object::as_dict_mut) {
                    owner.remove("AA");
                }
            }
        }
    } else {
        let keys_to_remove: Vec<PdfName> = doc
            .get_object(owner_id)
            .and_then(Object::as_dict)
            .and_then(|d| d.get_dict("AA"))
            .map(|aa| {
                aa.map
                    .iter()
                    .filter(|(_, v)| action_has_subtype(doc, v, target_s))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        if !keys_to_remove.is_empty() {
            if let Some(owner) = doc.get_object_mut(owner_id).and_then(Object::as_dict_mut) {
                let empty = if let Some(aa) = owner.get_dict_mut("AA") {
                    for k in &keys_to_remove {
                        aa.map.remove(k);
                        removed += 1;
                    }
                    aa.map.is_empty()
                } else {
                    false
                };
                if empty {
                    owner.remove("AA");
                }
            }
        }
    }
    removed
}

/// Checks if a destination object targets a missing page ObjectId or invalid reference.
fn dest_is_invalid(
    doc: &PdfDocument,
    dest: &Object,
    valid_pages: &HashSet<ObjectId>,
    page_count: usize,
) -> bool {
    let resolved = match dest {
        Object::Reference(id) => match doc.get_object(*id) {
            Some(o) => o,
            None => return true,
        },
        other => other,
    };
    match resolved {
        Object::Array(arr) => match arr.first() {
            Some(Object::Reference(pid)) => !valid_pages.contains(pid),
            Some(Object::Integer(idx)) => *idx < 0 || (*idx as usize) >= page_count,
            Some(Object::Null) | None => true,
            _ => false,
        },
        Object::Dictionary(d) => {
            if let Some(inner) = d.get("D") {
                dest_is_invalid(doc, inner, valid_pages, page_count)
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Checks whether a bookmark outline item points to a missing/invalid destination.
fn outline_item_is_invalid(
    doc: &PdfDocument,
    item_id: ObjectId,
    valid_pages: &HashSet<ObjectId>,
    page_count: usize,
) -> bool {
    let Some(dict) = doc.get_object(item_id).and_then(Object::as_dict) else {
        return true;
    };
    if let Some(dest) = dict.get("Dest") {
        if dest_is_invalid(doc, dest, valid_pages, page_count) {
            return true;
        }
    }
    if let Some(action_obj) = dict.get("A") {
        if let Some(action_dict) = doc.resolve(action_obj).and_then(Object::as_dict) {
            if action_dict.get_name("S") == Some("GoTo") {
                match action_dict.get("D") {
                    Some(d) => return dest_is_invalid(doc, d, valid_pages, page_count),
                    None => return true,
                }
            }
        } else if matches!(action_obj, Object::Reference(_)) {
            return true;
        }
    }
    false
}

/// Recursively removes invalid outline items under `parent_id`, preserving sibling links and counts.
fn prune_outline_children(
    doc: &mut PdfDocument,
    parent_id: ObjectId,
    valid_pages: &HashSet<ObjectId>,
    page_count: usize,
    visited: &mut HashSet<ObjectId>,
) -> usize {
    if !visited.insert(parent_id) {
        return 0;
    }

    let first_id = doc
        .get_object(parent_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get("First"))
        .and_then(Object::as_reference);

    let mut siblings = Vec::new();
    let mut seen = HashSet::new();
    let mut curr = first_id;
    while let Some(item_id) = curr {
        if !seen.insert(item_id) {
            break;
        }
        siblings.push(item_id);
        curr = doc
            .get_object(item_id)
            .and_then(Object::as_dict)
            .and_then(|d| d.get("Next"))
            .and_then(Object::as_reference);
    }

    let mut removed = 0;
    let mut kept = Vec::new();
    for item_id in siblings {
        removed += prune_outline_children(doc, item_id, valid_pages, page_count, visited);
        if outline_item_is_invalid(doc, item_id, valid_pages, page_count) {
            removed += 1;
        } else {
            kept.push(item_id);
        }
    }

    // Re-link surviving sibling chain
    for (idx, &item_id) in kept.iter().enumerate() {
        let prev = if idx > 0 { Some(kept[idx - 1]) } else { None };
        let next = kept.get(idx + 1).copied();
        if let Some(d) = doc.get_object_mut(item_id).and_then(Object::as_dict_mut) {
            match prev {
                Some(p) => d.insert("Prev", Object::Reference(p)),
                None => {
                    d.remove("Prev");
                }
            }
            match next {
                Some(n) => d.insert("Next", Object::Reference(n)),
                None => {
                    d.remove("Next");
                }
            }
            d.insert("Parent", Object::Reference(parent_id));
        }
    }

    let prev_count = doc
        .get_object(parent_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get_i64("Count"))
        .unwrap_or(0);
    let visible_total = kept.len() as i64;
    let new_count = if prev_count < 0 {
        -visible_total
    } else {
        visible_total
    };

    if let Some(parent_dict) = doc.get_object_mut(parent_id).and_then(Object::as_dict_mut) {
        if let (Some(&first), Some(&last)) = (kept.first(), kept.last()) {
            parent_dict.insert("First", Object::Reference(first));
            parent_dict.insert("Last", Object::Reference(last));
            parent_dict.insert("Count", Object::Integer(new_count));
        } else {
            parent_dict.remove("First");
            parent_dict.remove("Last");
            parent_dict.insert("Count", Object::Integer(0));
        }
    }

    removed
}

/// Applies a predicate-based filter to every page's `/Annots` array (inline or indirect).
fn filter_page_annotations<F>(doc: &mut PdfDocument, mut should_remove: F) -> usize
where
    F: FnMut(&PdfDocument, &Object) -> bool,
{
    let page_ids = doc.page_ids();
    let mut removed = 0;

    for pid in page_ids {
        let annots_ref = doc
            .get_object(pid)
            .and_then(Object::as_dict)
            .and_then(|d| d.get("Annots"))
            .and_then(Object::as_reference);

        if let Some(aid) = annots_ref {
            let items: Vec<Object> = doc
                .get_object(aid)
                .and_then(Object::as_array)
                .map(|a| a.to_vec())
                .unwrap_or_default();
            if items.is_empty() {
                continue;
            }
            let kept: Vec<Object> = items
                .into_iter()
                .filter(|item| {
                    if should_remove(doc, item) {
                        removed += 1;
                        false
                    } else {
                        true
                    }
                })
                .collect();
            if let Some(Object::Array(arr)) = doc.get_object_mut(aid) {
                *arr = kept;
            }
        } else {
            let items: Vec<Object> = doc
                .get_object(pid)
                .and_then(Object::as_dict)
                .and_then(|d| d.get_array("Annots"))
                .map(|a| a.to_vec())
                .unwrap_or_default();
            if items.is_empty() {
                continue;
            }
            let kept: Vec<Object> = items
                .into_iter()
                .filter(|item| {
                    if should_remove(doc, item) {
                        removed += 1;
                        false
                    } else {
                        true
                    }
                })
                .collect();
            if let Some(p_dict) = doc.get_object_mut(pid).and_then(Object::as_dict_mut) {
                if kept.is_empty() {
                    p_dict.remove("Annots");
                } else {
                    p_dict.insert("Annots", Object::Array(kept));
                }
            }
        }
    }

    removed
}

/// Clears form field values (`/V`, `/DV`, `/AS`) recursively across a field dictionary and its `/Kids`.
fn clear_form_field_values(
    doc: &mut PdfDocument,
    field_id: ObjectId,
    visited: &mut HashSet<ObjectId>,
) -> usize {
    if !visited.insert(field_id) {
        return 0;
    }
    let kids: Vec<ObjectId> = doc
        .get_object(field_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get_array("Kids"))
        .map(|arr| arr.iter().filter_map(Object::as_reference).collect())
        .unwrap_or_default();

    let mut cleared = 0;
    if let Some(dict) = doc.get_object_mut(field_id).and_then(Object::as_dict_mut) {
        let mut changed = false;
        if dict.remove("V").is_some() {
            changed = true;
        }
        if dict.remove("DV").is_some() {
            changed = true;
        }
        if dict.remove("AS").is_some() {
            changed = true;
        }
        if changed {
            cleared += 1;
        }
    }

    for kid_id in kids {
        cleared += clear_form_field_values(doc, kid_id, visited);
    }
    cleared
}

/// Resolves image color space name (supports direct name or ICC/CalRGB? Only Device* are downsampled).
fn simple_image_channels(dict: &PdfDictionary) -> Option<(usize, bool)> {
    let cs = dict.get_name("ColorSpace")?;
    match cs {
        "DeviceGray" => Some((1, true)),
        "DeviceRGB" => Some((3, false)),
        "DeviceCMYK" => Some((4, false)),
        _ => None,
    }
}

/// Downsamples eligible 8-bpc Image XObjects whose maximum placed DPI exceeds `threshold_dpi` (FR-25.3).
fn downsample_images(doc: &mut PdfDocument, options: &ImageOptimizationOptions) -> usize {
    if options.method == DownsampleMethod::None
        || !options.target_dpi.is_finite()
        || options.target_dpi <= 0.0
        || !options.threshold_dpi.is_finite()
        || options.threshold_dpi <= 0.0
    {
        return 0;
    }

    let filter_type = match options.method {
        DownsampleMethod::None => return 0,
        DownsampleMethod::Subsample => FilterType::Nearest,
        DownsampleMethod::Bilinear => FilterType::Triangle,
        DownsampleMethod::Bicubic => FilterType::CatmullRom,
    };

    let mut max_dpi_by_obj: HashMap<ObjectId, f64> = HashMap::new();
    let page_count = doc.page_count();
    for page_idx in 0..page_count {
        if let Ok(images) = ravpdf_edit::extract_page_images(doc, page_idx) {
            for img in images {
                if img.display_width <= 0.0 || img.display_height <= 0.0 {
                    continue;
                }
                let dpi_x = img.pixel_width as f64 / (img.display_width / 72.0);
                let dpi_y = img.pixel_height as f64 / (img.display_height / 72.0);
                let placed_dpi = dpi_x.max(dpi_y);
                if placed_dpi.is_finite() && placed_dpi > 0.0 {
                    max_dpi_by_obj
                        .entry(img.obj_id)
                        .and_modify(|prev| {
                            if placed_dpi > *prev {
                                *prev = placed_dpi;
                            }
                        })
                        .or_insert(placed_dpi);
                }
            }
        }
    }

    let mut downsampled = 0;
    for (obj_id, max_dpi) in max_dpi_by_obj {
        if max_dpi <= options.threshold_dpi {
            continue;
        }
        let scale = (options.target_dpi / max_dpi).clamp(0.01, 1.0);
        if scale >= 0.999 {
            continue;
        }

        let Some(Object::Stream(stream)) = doc.get_object_mut(obj_id) else {
            continue;
        };
        if stream.dict.get_name("Subtype") != Some("Image") {
            continue;
        }
        if stream.dict.get_bool("ImageMask") == Some(true) || stream.dict.contains_key("Decode") {
            continue;
        }
        let bpc = stream.dict.get_i64("BitsPerComponent").unwrap_or(0);
        if bpc != 8 {
            continue;
        }
        let Some((channels, _)) = simple_image_channels(&stream.dict) else {
            continue;
        };
        let (Some(w_i), Some(h_i)) = (stream.dict.get_i64("Width"), stream.dict.get_i64("Height"))
        else {
            continue;
        };
        if w_i <= 1 || h_i <= 1 {
            continue;
        }
        let (w, h) = (w_i as u32, h_i as u32);
        let new_w = ((w as f64 * scale).round() as u32).max(1);
        let new_h = ((h as f64 * scale).round() as u32).max(1);
        if new_w >= w && new_h >= h {
            continue;
        }

        let expected_len = match (w as usize)
            .checked_mul(h as usize)
            .and_then(|px| px.checked_mul(channels))
        {
            Some(n) => n,
            None => continue,
        };

        let raw_pixels = match stream.decode() {
            Ok(data) if data.len() == expected_len => data,
            _ => {
                // Fall back to image crate decoding for DCTDecode JPEG streams
                let is_dct = stream.dict.get_name("Filter") == Some("DCTDecode")
                    || stream
                        .dict
                        .get_array("Filter")
                        .map(|arr| arr.iter().any(|f| f.as_name() == Some("DCTDecode")))
                        .unwrap_or(false);
                if !is_dct {
                    continue;
                }
                let Ok(dyn_img) = image::load_from_memory(&stream.raw_data) else {
                    continue;
                };
                match channels {
                    1 => dyn_img.to_luma8().into_raw(),
                    3 => dyn_img.to_rgb8().into_raw(),
                    _ => continue,
                }
            }
        };

        if raw_pixels.len() != expected_len {
            continue;
        }

        let resized_pixels: Vec<u8> = match channels {
            1 => {
                let Some(img) = GrayImage::from_raw(w, h, raw_pixels) else {
                    continue;
                };
                resize(&img, new_w, new_h, filter_type).into_raw()
            }
            3 => {
                let Some(img) = RgbImage::from_raw(w, h, raw_pixels) else {
                    continue;
                };
                resize(&img, new_w, new_h, filter_type).into_raw()
            }
            4 => {
                let px_count = (w as usize) * (h as usize);
                let out_px = (new_w as usize) * (new_h as usize);
                let mut out = vec![0u8; out_px * 4];
                let mut ok = true;
                for ch in 0..4 {
                    let plane: Vec<u8> = (0..px_count).map(|i| raw_pixels[i * 4 + ch]).collect();
                    let Some(img) = GrayImage::from_raw(w, h, plane) else {
                        ok = false;
                        break;
                    };
                    let res = resize(&img, new_w, new_h, filter_type).into_raw();
                    for i in 0..out_px {
                        out[i * 4 + ch] = res[i];
                    }
                }
                if !ok {
                    continue;
                }
                out
            }
            _ => continue,
        };

        let Ok(compressed) = ravpdf_core::filter::encode_flate(&resized_pixels) else {
            continue;
        };
        stream.dict.insert("Width", Object::Integer(new_w as i64));
        stream.dict.insert("Height", Object::Integer(new_h as i64));
        stream.dict.insert("Filter", PdfName::new("FlateDecode"));
        stream.dict.remove("DecodeParms");
        stream.raw_data = compressed;
        stream.update_length();
        downsampled += 1;
    }

    downsampled
}

/// Consolidates byte-identical streams (dictionary + encoded bytes) and remaps references (FR-25.8).
fn consolidate_duplicate_streams(doc: &mut PdfDocument) -> usize {
    let mut seen: BTreeMap<(String, Vec<u8>), ObjectId> = BTreeMap::new();
    let mut remap: HashMap<ObjectId, ObjectId> = HashMap::new();

    let mut stream_ids: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter_map(|(&id, obj)| match obj {
            Object::Stream(s) => {
                if id == doc.root_id || Some(id) == doc.info_id {
                    return None;
                }
                let ty = s.dict.get_name("Type").unwrap_or("");
                if matches!(ty, "ObjStm" | "XRef" | "Sig" | "Metadata") {
                    return None;
                }
                Some(id)
            }
            _ => None,
        })
        .collect();
    stream_ids.sort_by_key(|id| (id.number, id.generation));

    for id in stream_ids {
        let Some(Object::Stream(s)) = doc.objects.get(&id) else {
            continue;
        };
        let mut fp = String::new();
        write_object_fingerprint(&Object::Stream(s.clone()), &mut fp);
        let key = (fp, s.raw_data.clone());
        if let Some(&canonical_id) = seen.get(&key) {
            if canonical_id != id {
                remap.insert(id, canonical_id);
            }
        } else {
            seen.insert(key, id);
        }
    }

    if remap.is_empty() {
        return 0;
    }

    for obj in doc.objects.values_mut() {
        remap_references(obj, &remap);
    }
    for val in doc.trailer.map.values_mut() {
        remap_references(val, &remap);
    }

    remap.len()
}

/// Optimizes a PDF document using granular panel options (FR-25.2 - FR-25.10).
pub fn optimize_document_with_options(
    doc: &mut PdfDocument,
    options: &OptimizationOptions,
) -> Result<OptimizationStats> {
    if let Some(ver) = options.clean_up.target_pdf_version {
        validate_target_version(ver)?;
    }

    let original_bytes = doc.to_bytes()?.len();
    let is_encrypted = doc.trailer.contains_key("Encrypt");
    let mut stats = OptimizationStats {
        original_bytes,
        ..Default::default()
    };

    // 1. Target compatibility version (FR-25.10)
    if let Some(ver) = options.clean_up.target_pdf_version {
        doc.version = ver;
    }

    // 2. Transparency flattening panel (FR-25.5)
    if let Some(ref flat_cfg) = options.flatten_transparency {
        let flat_report = flatten_document_transparency(doc, flat_cfg)?;
        stats.extgstate_flattened = flat_report.extgstate_flattened;
        stats.transparency_groups_removed = flat_report.groups_removed;
    }

    // 3. Discard Objects panel (FR-25.6)
    let do_opts = &options.discard_objects;
    if do_opts.remove_form_submissions {
        let all_ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
        for id in all_ids {
            let remove_a = doc
                .get_object(id)
                .and_then(Object::as_dict)
                .and_then(|d| d.get("A"))
                .map(|a| action_has_subtype(doc, a, "SubmitForm"))
                .unwrap_or(false);
            if remove_a {
                if let Some(d) = doc.get_object_mut(id).and_then(Object::as_dict_mut) {
                    d.remove("A");
                    stats.objects_discarded += 1;
                }
            }
            stats.objects_discarded += strip_aa_by_subtype(doc, id, "SubmitForm");
        }
    }

    if do_opts.remove_search_indexes {
        let root_id = doc.root_id;
        if let Some(cat) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
            if cat.remove("Search").is_some() {
                stats.objects_discarded += 1;
            }
            if cat.remove("Indexes").is_some() {
                stats.objects_discarded += 1;
            }
        }
        // Remove embedded .pdx search index files from /Names /EmbeddedFiles
        let ef_id_opt = doc
            .catalog()
            .and_then(|c| c.get("Names"))
            .and_then(|n| doc.resolve(n))
            .and_then(Object::as_dict)
            .and_then(|n| n.get("EmbeddedFiles"))
            .and_then(Object::as_reference);
        if let Some(ef_id) = ef_id_opt {
            let names_vec: Vec<Object> = doc
                .get_object(ef_id)
                .and_then(Object::as_dict)
                .and_then(|d| d.get_array("Names"))
                .map(|a| a.to_vec())
                .unwrap_or_default();
            if names_vec.len() >= 2 {
                let mut kept = Vec::new();
                for pair in names_vec.chunks(2) {
                    if pair.len() == 2 {
                        let name_s = pair[0].as_str().unwrap_or("").to_ascii_lowercase();
                        let file_s = doc
                            .resolve(&pair[1])
                            .and_then(Object::as_dict)
                            .and_then(|d| d.get_str("UF").or_else(|| d.get_str("F")))
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if name_s.ends_with(".pdx") || file_s.ends_with(".pdx") {
                            stats.objects_discarded += 1;
                        } else {
                            kept.push(pair[0].clone());
                            kept.push(pair[1].clone());
                        }
                    }
                }
                if let Some(ef_dict) = doc.get_object_mut(ef_id).and_then(Object::as_dict_mut) {
                    if kept.is_empty() {
                        ef_dict.remove("Names");
                    } else {
                        ef_dict.insert("Names", Object::Array(kept));
                    }
                }
            }
        }
    }

    if do_opts.remove_thumbnails {
        for pid in doc.page_ids() {
            if let Some(p_dict) = doc.get_object_mut(pid).and_then(Object::as_dict_mut) {
                if p_dict.remove("Thumb").is_some() {
                    stats.objects_discarded += 1;
                }
            }
        }
    }

    if do_opts.remove_document_tags {
        let root_id = doc.root_id;
        if let Some(cat) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
            for key in ["StructTreeRoot", "MarkInfo", "ParentTree"] {
                if cat.remove(key).is_some() {
                    stats.objects_discarded += 1;
                }
            }
        }
        for obj in doc.objects.values_mut() {
            if let Some(d) = obj.as_dict_mut() {
                if d.remove("StructParents").is_some() {
                    stats.objects_discarded += 1;
                }
                if d.remove("StructParent").is_some() {
                    stats.objects_discarded += 1;
                }
            }
        }
    }

    if do_opts.remove_alternate_images {
        for obj in doc.objects.values_mut() {
            if let Object::Stream(s) = obj {
                if s.dict.get_name("Subtype") == Some("Image")
                    && s.dict.remove("Alternates").is_some()
                {
                    stats.objects_discarded += 1;
                }
            }
        }
    }

    if do_opts.remove_print_settings {
        let print_keys = [
            "PrintArea",
            "PrintClip",
            "PrintScaling",
            "Duplex",
            "PickTrayByPDFSize",
            "PrintPageRange",
            "NumCopies",
        ];
        let vp_ref = doc
            .catalog()
            .and_then(|c| c.get("ViewerPreferences"))
            .and_then(Object::as_reference);
        if let Some(vp_id) = vp_ref {
            if let Some(vp) = doc.get_object_mut(vp_id).and_then(Object::as_dict_mut) {
                for key in print_keys {
                    if vp.remove(key).is_some() {
                        stats.objects_discarded += 1;
                    }
                }
            }
        } else {
            let root_id = doc.root_id;
            if let Some(cat) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
                if let Some(vp) = cat.get_dict_mut("ViewerPreferences") {
                    for key in print_keys {
                        if vp.remove(key).is_some() {
                            stats.objects_discarded += 1;
                        }
                    }
                }
            }
        }
    }

    if do_opts.remove_smooth_lines {
        let mut ext_ids: HashSet<ObjectId> = HashSet::new();
        for pid in doc.page_ids() {
            let ext_dict_opt = doc
                .get_object(pid)
                .and_then(Object::as_dict)
                .and_then(|p| p.get("Resources"))
                .and_then(|r| doc.resolve(r))
                .and_then(Object::as_dict)
                .and_then(|r| r.get("ExtGState"))
                .and_then(|e| doc.resolve(e))
                .and_then(Object::as_dict);
            if let Some(ext_dict) = ext_dict_opt {
                for val in ext_dict.map.values() {
                    if let Some(id) = val.as_reference() {
                        ext_ids.insert(id);
                    }
                }
            }
        }
        let all_ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
        for id in all_ids {
            let is_gs = ext_ids.contains(&id)
                || doc
                    .get_object(id)
                    .and_then(Object::as_dict)
                    .and_then(|d| d.get_name("Type"))
                    == Some("ExtGState");
            if is_gs {
                if let Some(d) = doc.get_object_mut(id).and_then(Object::as_dict_mut) {
                    if d.remove("SM").is_some() {
                        stats.objects_discarded += 1;
                    }
                    if d.remove("SA").is_some() {
                        stats.objects_discarded += 1;
                    }
                }
            }
        }
    }

    // 4. Discard User Data panel (FR-25.7)
    let du_opts = &options.discard_user_data;
    if du_opts.remove_comments {
        stats.objects_discarded += filter_page_annotations(doc, |d, item| {
            match d
                .resolve(item)
                .and_then(Object::as_dict)
                .and_then(|a| a.get_name("Subtype"))
            {
                Some("Widget") | Some("Link") => false,
                Some(_) => true,
                None => false,
            }
        });
    }

    if du_opts.remove_form_data {
        let mut field_ids: Vec<ObjectId> = Vec::new();
        let acro_ref = doc
            .catalog()
            .and_then(|c| c.get("AcroForm"))
            .and_then(Object::as_reference);
        if let Some(acro_dict) = doc
            .catalog()
            .and_then(|c| c.get("AcroForm"))
            .and_then(|a| doc.resolve(a))
            .and_then(Object::as_dict)
        {
            if let Some(fields) = acro_dict.get_array("Fields") {
                for f in fields {
                    if let Some(fid) = f.as_reference() {
                        field_ids.push(fid);
                    }
                }
            }
        }
        // Also catch orphan widget annotations on pages
        for pid in doc.page_ids() {
            let annots_opt = doc
                .get_object(pid)
                .and_then(Object::as_dict)
                .and_then(|p| p.get("Annots"))
                .and_then(|a| doc.resolve(a))
                .and_then(Object::as_array);
            if let Some(annots) = annots_opt {
                for a in annots {
                    if let Some(aid) = a.as_reference() {
                        if doc
                            .get_object(aid)
                            .and_then(Object::as_dict)
                            .and_then(|d| d.get_name("Subtype"))
                            == Some("Widget")
                        {
                            field_ids.push(aid);
                        }
                    }
                }
            }
        }
        let mut visited = HashSet::new();
        for fid in field_ids {
            stats.objects_discarded += clear_form_field_values(doc, fid, &mut visited);
        }
        if let Some(acro_id) = acro_ref {
            if let Some(acro) = doc.get_object_mut(acro_id).and_then(Object::as_dict_mut) {
                acro.remove("NeedAppearances");
            }
        } else {
            let root_id = doc.root_id;
            if let Some(cat) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
                if let Some(acro) = cat.get_dict_mut("AcroForm") {
                    acro.remove("NeedAppearances");
                }
            }
        }
    }

    if du_opts.remove_private_metadata {
        for obj in doc.objects.values_mut() {
            if let Some(d) = obj.as_dict_mut() {
                if d.remove("PieceInfo").is_some() {
                    stats.objects_discarded += 1;
                }
            }
        }
    }

    if du_opts.remove_attachments {
        let names_ref = doc
            .catalog()
            .and_then(|c| c.get("Names"))
            .and_then(Object::as_reference);
        if let Some(nid) = names_ref {
            if let Some(nd) = doc.get_object_mut(nid).and_then(Object::as_dict_mut) {
                if nd.remove("EmbeddedFiles").is_some() {
                    stats.objects_discarded += 1;
                }
            }
        } else {
            let root_id = doc.root_id;
            if let Some(cat) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
                if let Some(nd) = cat.get_dict_mut("Names") {
                    if nd.remove("EmbeddedFiles").is_some() {
                        stats.objects_discarded += 1;
                    }
                }
            }
        }
        stats.objects_discarded += filter_page_annotations(doc, |d, item| {
            d.resolve(item)
                .and_then(Object::as_dict)
                .and_then(|a| a.get_name("Subtype"))
                == Some("FileAttachment")
        });
    }

    if du_opts.remove_external_links {
        stats.objects_discarded += filter_page_annotations(doc, |d, item| {
            let Some(dict) = d.resolve(item).and_then(Object::as_dict) else {
                return false;
            };
            if dict.get_name("Subtype") != Some("Link") {
                return false;
            }
            dict.get("A")
                .map(|a| {
                    action_has_subtype(d, a, "URI")
                        || action_has_subtype(d, a, "GoToR")
                        || action_has_subtype(d, a, "Launch")
                })
                .unwrap_or(false)
        });
    }

    // 5. Clean Up panel (FR-25.8)
    let cu_opts = &options.clean_up;
    let valid_pages: HashSet<ObjectId> = doc.page_ids().into_iter().collect();
    let page_count = valid_pages.len();

    if cu_opts.remove_invalid_bookmarks {
        if let Some(outlines_id) = doc
            .catalog()
            .and_then(|c| c.get("Outlines"))
            .and_then(Object::as_reference)
        {
            let mut visited = HashSet::new();
            stats.invalid_items_removed +=
                prune_outline_children(doc, outlines_id, &valid_pages, page_count, &mut visited);
        }
    }

    if cu_opts.remove_invalid_links {
        stats.invalid_items_removed += filter_page_annotations(doc, |d, item| {
            let Some(dict) = d.resolve(item).and_then(Object::as_dict) else {
                return false;
            };
            if dict.get_name("Subtype") != Some("Link") {
                return false;
            }
            if let Some(dest) = dict.get("Dest") {
                if dest_is_invalid(d, dest, &valid_pages, page_count) {
                    return true;
                }
            }
            if let Some(action_obj) = dict.get("A") {
                if let Some(ad) = d.resolve(action_obj).and_then(Object::as_dict) {
                    if ad.get_name("S") == Some("GoTo") {
                        return match ad.get("D") {
                            Some(dest) => dest_is_invalid(d, dest, &valid_pages, page_count),
                            None => true,
                        };
                    }
                } else if matches!(action_obj, Object::Reference(_)) {
                    return true;
                }
            }
            false
        });
    }

    // Skip stream-payload mutations on encrypted documents so ciphertext is never corrupted.
    if !is_encrypted {
        // 6. Image downsampling (FR-25.3)
        stats.images_downsampled = downsample_images(doc, &options.images);

        // 7. Compress uncompressed streams (FR-25.8 / FR-25.3)
        if cu_opts.compress_streams || options.images.recompress_flate {
            for obj in doc.objects.values_mut() {
                if let Object::Stream(s) = obj {
                    let is_image = s.dict.get_name("Subtype") == Some("Image");
                    let should_compress =
                        cu_opts.compress_streams || (is_image && options.images.recompress_flate);
                    if should_compress
                        && s.dict.get("Filter").is_none()
                        && s.compress_flate().is_ok()
                    {
                        stats.streams_compressed += 1;
                    }
                }
            }
        }

        // 8. Consolidate duplicate stream resources (FR-25.8)
        if cu_opts.consolidate_duplicate_resources {
            stats.duplicates_consolidated = consolidate_duplicate_streams(doc);
        }
    }

    // 9. Garbage-collect unreachable / orphaned objects (FR-25.6 / FR-25.7)
    if du_opts.remove_unreferenced_objects {
        let mut reachable = HashSet::new();
        let mut queue = VecDeque::new();

        reachable.insert(doc.root_id);
        queue.push_back(doc.root_id);

        if let Some(info_id) = doc.info_id {
            reachable.insert(info_id);
            queue.push_back(info_id);
        }

        for val in doc.trailer.map.values() {
            let mut refs = Vec::new();
            collect_references(val, &mut refs);
            for r in refs {
                if reachable.insert(r) {
                    queue.push_back(r);
                }
            }
        }

        while let Some(curr_id) = queue.pop_front() {
            if let Some(obj) = doc.objects.get(&curr_id) {
                let mut refs = Vec::new();
                collect_references(obj, &mut refs);
                for r in refs {
                    if reachable.insert(r) {
                        queue.push_back(r);
                    }
                }
            }
        }

        let before_count = doc.objects.len();
        doc.objects.retain(|id, _| reachable.contains(id));
        stats.objects_removed = before_count.saturating_sub(doc.objects.len());
    }

    stats.optimized_bytes = doc.to_bytes()?.len();
    Ok(stats)
}

/// Optimizes a PDF document using default settings (compress uncompressed streams and remove dead objects).
pub fn optimize_document(doc: &mut PdfDocument) -> Result<OptimizationStats> {
    optimize_document_with_options(doc, &OptimizationOptions::default())
}

/// Optimizes a PDF document and serializes to bytes, optionally using `/ObjStm`+`/XRef` streams or linearization (FR-25.8, FR-25.11).
pub fn optimize_document_to_bytes(
    doc: &mut PdfDocument,
    options: &OptimizationOptions,
) -> Result<(Vec<u8>, OptimizationStats)> {
    if options.clean_up.use_object_streams {
        if let Some(ver) = options.clean_up.target_pdf_version {
            if ver.0 == 1 && ver.1 < 5 {
                return Err(anyhow!(
                    "Object streams and cross-reference streams (FR-25.11) require PDF 1.5 or newer"
                ));
            }
        }
    }
    let mut stats = optimize_document_with_options(doc, options)?;
    let bytes = if options.clean_up.linearize {
        linearize_document(doc)?
    } else if options.clean_up.use_object_streams {
        ravpdf_core::writer::PdfWriter::write_document_compressed(
            &doc.objects,
            doc.root_id,
            doc.info_id,
            doc.version,
            Some(&doc.trailer),
        )?
    } else {
        doc.to_bytes()?
    };
    stats.optimized_bytes = bytes.len();
    Ok((bytes, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::object::{PdfDictionary, PdfName, PdfStream, PdfString};

    #[test]
    fn test_space_audit_and_optimization() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        // Add an uncompressed plain stream object attached to page 0 Contents
        let uncompressed_data =
            b"q 1 0 0 1 50 750 cm /F1 24 Tf (Hello Uncompressed World!) Tj Q ".repeat(20);
        let stream_obj = Object::Stream(PdfStream::with_plain_data(
            PdfDictionary::new(),
            uncompressed_data.clone(),
        ));
        let stream_id = ObjectId::new(100, 0);
        doc.objects.insert(stream_id, stream_obj);
        let page_id = doc.page_ids()[0];
        if let Some(Object::Dictionary(page_dict)) = doc.objects.get_mut(&page_id) {
            page_dict.insert("Contents", stream_id);
        }

        // Add an unreachable orphan object
        let orphan_id = ObjectId::new(999, 0);
        let mut orphan_dict = PdfDictionary::new();
        orphan_dict.insert("Type", PdfName::new("OrphanData"));
        doc.objects
            .insert(orphan_id, Object::Dictionary(orphan_dict));

        // Audit before optimization
        let audit_before = audit_space_usage(&doc);
        assert!(audit_before.total_bytes > 0);

        // Run optimization
        let stats = optimize_document(&mut doc).expect("optimize document");
        assert_eq!(stats.objects_removed, 1);
        assert_eq!(stats.streams_compressed, 1);
        assert!(stats.optimized_bytes < stats.original_bytes);
        assert!(stats.reduction_percent() > 0.0);

        // Confirm orphan is gone
        assert!(!doc.objects.contains_key(&orphan_id));
        // Confirm stream is compressed
        if let Some(Object::Stream(s)) = doc.objects.get(&stream_id) {
            assert_eq!(s.dict.get_name("Filter"), Some("FlateDecode"));
        } else {
            panic!("Stream missing");
        }
    }

    #[test]
    fn test_audit_space_usage_classifies_metadata_stream() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        let xml = b"<x:xmpmeta>hello world</x:xmpmeta>".to_vec();
        let meta_id = doc.next_object_id();
        let mut meta_dict = PdfDictionary::new();
        meta_dict.insert("Type", PdfName::new("Metadata"));
        meta_dict.insert("Subtype", PdfName::new("XML"));
        doc.objects.insert(
            meta_id,
            Object::Stream(PdfStream::with_plain_data(meta_dict, xml.clone())),
        );
        let root_id = doc.root_id;
        doc.get_object_mut(root_id)
            .and_then(Object::as_dict_mut)
            .expect("catalog")
            .insert("Metadata", Object::Reference(meta_id));

        let audit = audit_space_usage(&doc);
        assert_eq!(audit.metadata_bytes, xml.len());
        assert_eq!(audit.content_stream_bytes, 0);
    }

    #[test]
    fn test_consolidate_duplicate_resources() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        doc.add_blank_page(612.0, 792.0);
        let payload = b"q 0 0 1 rg 10 10 50 50 re f Q".to_vec();
        let s1 = doc.next_object_id();
        doc.objects.insert(
            s1,
            Object::Stream(PdfStream::with_plain_data(
                PdfDictionary::new(),
                payload.clone(),
            )),
        );
        let s2 = doc.next_object_id();
        doc.objects.insert(
            s2,
            Object::Stream(PdfStream::with_plain_data(PdfDictionary::new(), payload)),
        );
        let page_ids = doc.page_ids();
        doc.get_object_mut(page_ids[0])
            .and_then(Object::as_dict_mut)
            .unwrap()
            .insert("Contents", Object::Reference(s1));
        doc.get_object_mut(page_ids[1])
            .and_then(Object::as_dict_mut)
            .unwrap()
            .insert("Contents", Object::Reference(s2));

        let opts = OptimizationOptions {
            clean_up: CleanUpOptions {
                consolidate_duplicate_resources: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let stats = optimize_document_with_options(&mut doc, &opts).expect("optimize");
        assert_eq!(stats.duplicates_consolidated, 1);
        assert_eq!(stats.objects_removed, 1);
        let c0 = doc
            .get_object(page_ids[0])
            .and_then(Object::as_dict)
            .and_then(|d| d.get("Contents"))
            .and_then(Object::as_reference);
        let c1 = doc
            .get_object(page_ids[1])
            .and_then(Object::as_dict)
            .and_then(|d| d.get("Contents"))
            .and_then(Object::as_reference);
        assert_eq!(c0, c1);
    }

    #[test]
    fn test_image_downsampling_panel() {
        let mut doc = PdfDocument::new();
        doc.add_page_with_content(612.0, 792.0, b"q 72 0 0 72 0 0 cm /Im1 Do Q".to_vec());

        // 400x400 RGB placed at 72x72 pt = 400 DPI
        let (w, h) = (400u32, 400u32);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                rgb.push((x % 256) as u8);
                rgb.push((y % 256) as u8);
                rgb.push(((x + y) % 256) as u8);
            }
        }
        let img_id = doc.next_object_id();
        let mut img_dict = PdfDictionary::new();
        img_dict.insert("Type", PdfName::new("XObject"));
        img_dict.insert("Subtype", PdfName::new("Image"));
        img_dict.insert("Width", Object::Integer(w as i64));
        img_dict.insert("Height", Object::Integer(h as i64));
        img_dict.insert("ColorSpace", PdfName::new("DeviceRGB"));
        img_dict.insert("BitsPerComponent", Object::Integer(8));
        doc.objects.insert(
            img_id,
            Object::Stream(PdfStream::with_plain_data(img_dict, rgb)),
        );

        let page_id = doc.page_ids()[0];
        let mut xobjs = PdfDictionary::new();
        xobjs.insert("Im1", Object::Reference(img_id));
        let mut res = PdfDictionary::new();
        res.insert("XObject", Object::Dictionary(xobjs));
        doc.get_object_mut(page_id)
            .and_then(Object::as_dict_mut)
            .unwrap()
            .insert("Resources", Object::Dictionary(res));

        let opts = OptimizationOptions {
            images: ImageOptimizationOptions {
                target_dpi: 100.0,
                threshold_dpi: 150.0,
                method: DownsampleMethod::Bilinear,
                recompress_flate: true,
            },
            ..Default::default()
        };
        let stats = optimize_document_with_options(&mut doc, &opts).expect("optimize");
        assert_eq!(stats.images_downsampled, 1);
        if let Some(Object::Stream(s)) = doc.objects.get(&img_id) {
            assert_eq!(s.dict.get_i64("Width"), Some(100));
            assert_eq!(s.dict.get_i64("Height"), Some(100));
            assert_eq!(s.dict.get_name("Filter"), Some("FlateDecode"));
        } else {
            panic!("image missing");
        }
    }

    #[test]
    fn test_discard_panels_cleanup_and_target_version() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        let page_id = doc.page_ids()[0];
        let root_id = doc.root_id;

        // Add thumbnail, tags, private metadata, print prefs, comment, external link, invalid link
        let thumb_id = doc.next_object_id();
        doc.objects.insert(
            thumb_id,
            Object::Stream(PdfStream::with_plain_data(
                PdfDictionary::new(),
                vec![1, 2, 3],
            )),
        );
        let mut comment = PdfDictionary::new();
        comment.insert("Type", PdfName::new("Annot"));
        comment.insert("Subtype", PdfName::new("Text"));
        comment.insert("Contents", PdfString::from_str("Review note"));
        let comment_id = doc.next_object_id();
        doc.objects.insert(comment_id, Object::Dictionary(comment));

        let mut uri_action = PdfDictionary::new();
        uri_action.insert("S", PdfName::new("URI"));
        uri_action.insert("URI", PdfString::from_str("https://example.com"));
        let mut ext_link = PdfDictionary::new();
        ext_link.insert("Type", PdfName::new("Annot"));
        ext_link.insert("Subtype", PdfName::new("Link"));
        ext_link.insert("A", Object::Dictionary(uri_action));
        let ext_link_id = doc.next_object_id();
        doc.objects
            .insert(ext_link_id, Object::Dictionary(ext_link));

        let mut bad_link = PdfDictionary::new();
        bad_link.insert("Type", PdfName::new("Annot"));
        bad_link.insert("Subtype", PdfName::new("Link"));
        bad_link.insert(
            "Dest",
            Object::Array(vec![
                Object::Reference(ObjectId::new(888, 0)),
                Object::Name(PdfName::new("Fit")),
            ]),
        );
        let bad_link_id = doc.next_object_id();
        doc.objects
            .insert(bad_link_id, Object::Dictionary(bad_link));

        // Outlines with one valid and one broken item
        let outlines_id = doc.next_object_id();
        let good_bm = ObjectId::new(outlines_id.number + 1, 0);
        let bad_bm = ObjectId::new(outlines_id.number + 2, 0);
        let mut bm1 = PdfDictionary::new();
        bm1.insert("Title", PdfString::from_str("Good"));
        bm1.insert("Parent", Object::Reference(outlines_id));
        bm1.insert("Next", Object::Reference(bad_bm));
        bm1.insert(
            "Dest",
            Object::Array(vec![
                Object::Reference(page_id),
                Object::Name(PdfName::new("Fit")),
            ]),
        );
        let mut bm2 = PdfDictionary::new();
        bm2.insert("Title", PdfString::from_str("Broken"));
        bm2.insert("Parent", Object::Reference(outlines_id));
        bm2.insert("Prev", Object::Reference(good_bm));
        bm2.insert(
            "Dest",
            Object::Array(vec![
                Object::Reference(ObjectId::new(777, 0)),
                Object::Name(PdfName::new("Fit")),
            ]),
        );
        let mut outlines = PdfDictionary::new();
        outlines.insert("Type", PdfName::new("Outlines"));
        outlines.insert("First", Object::Reference(good_bm));
        outlines.insert("Last", Object::Reference(bad_bm));
        outlines.insert("Count", Object::Integer(2));
        doc.objects.insert(good_bm, Object::Dictionary(bm1));
        doc.objects.insert(bad_bm, Object::Dictionary(bm2));
        doc.objects
            .insert(outlines_id, Object::Dictionary(outlines));

        if let Some(p) = doc.get_object_mut(page_id).and_then(Object::as_dict_mut) {
            p.insert("Thumb", Object::Reference(thumb_id));
            p.insert("PieceInfo", Object::Dictionary(PdfDictionary::new()));
            p.insert(
                "Annots",
                Object::Array(vec![
                    Object::Reference(comment_id),
                    Object::Reference(ext_link_id),
                    Object::Reference(bad_link_id),
                ]),
            );
        }
        let mut vp = PdfDictionary::new();
        vp.insert("Duplex", PdfName::new("Simplex"));
        vp.insert("DisplayDocTitle", Object::Boolean(true));
        if let Some(c) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
            c.insert("StructTreeRoot", Object::Dictionary(PdfDictionary::new()));
            c.insert("MarkInfo", Object::Dictionary(PdfDictionary::new()));
            c.insert("ViewerPreferences", Object::Dictionary(vp));
            c.insert("Outlines", Object::Reference(outlines_id));
        }

        let opts = OptimizationOptions {
            discard_objects: DiscardObjectsOptions {
                remove_thumbnails: true,
                remove_document_tags: true,
                remove_print_settings: true,
                ..Default::default()
            },
            discard_user_data: DiscardUserDataOptions {
                remove_comments: true,
                remove_private_metadata: true,
                remove_external_links: true,
                remove_unreferenced_objects: true,
                ..Default::default()
            },
            clean_up: CleanUpOptions {
                remove_invalid_bookmarks: true,
                remove_invalid_links: true,
                target_pdf_version: Some((1, 5)),
                ..Default::default()
            },
            ..Default::default()
        };
        let stats = optimize_document_with_options(&mut doc, &opts).expect("optimize");
        assert_eq!(doc.version, (1, 5));
        assert!(stats.objects_discarded >= 5);
        assert!(stats.invalid_items_removed >= 1);

        let cat = doc.catalog().unwrap();
        assert!(cat.get("StructTreeRoot").is_none());
        assert!(cat.get("MarkInfo").is_none());
        let vp_after = cat.get_dict("ViewerPreferences").unwrap();
        assert!(vp_after.get("Duplex").is_none());
        assert_eq!(vp_after.get_bool("DisplayDocTitle"), Some(true));

        let page_after = doc.get_object(page_id).and_then(Object::as_dict).unwrap();
        assert!(page_after.get("Thumb").is_none());
        assert!(page_after.get("PieceInfo").is_none());
        assert!(page_after.get("Annots").is_none());

        let outlines_after = doc
            .get_object(outlines_id)
            .and_then(Object::as_dict)
            .unwrap();
        assert_eq!(outlines_after.get_i64("Count"), Some(1));
        assert_eq!(
            outlines_after.get("Last").and_then(Object::as_reference),
            Some(good_bm)
        );
        assert!(!doc.objects.contains_key(&bad_bm));

        // Invalid version rejected
        let bad_opts = OptimizationOptions {
            clean_up: CleanUpOptions {
                target_pdf_version: Some((1, 9)),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(optimize_document_with_options(&mut doc, &bad_opts).is_err());
    }

    #[test]
    fn test_optimize_document_to_bytes_object_streams() {
        let mut doc = PdfDocument::new();
        doc.add_page_with_content(
            612.0,
            792.0,
            b"BT /F1 12 Tf 72 720 Td (Compressed XRef) Tj ET".to_vec(),
        );

        let opts = OptimizationOptions {
            clean_up: CleanUpOptions {
                use_object_streams: true,
                target_pdf_version: Some((1, 7)),
                ..Default::default()
            },
            ..Default::default()
        };
        let (bytes, stats) = optimize_document_to_bytes(&mut doc, &opts).expect("objstm bytes");
        assert_eq!(stats.optimized_bytes, bytes.len());
        let raw = String::from_utf8_lossy(&bytes);
        assert!(raw.contains("/ObjStm"));
        assert!(raw.contains("/XRef"));

        let reloaded = PdfDocument::load_from_bytes(&bytes).expect("reload objstm");
        assert_eq!(reloaded.page_count(), 1);

        let bad_ver = OptimizationOptions {
            clean_up: CleanUpOptions {
                use_object_streams: true,
                target_pdf_version: Some((1, 4)),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(optimize_document_to_bytes(&mut doc, &bad_ver).is_err());
    }
}
