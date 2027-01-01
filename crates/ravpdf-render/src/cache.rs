//! Thread-safe render cache for decoded image XObjects, parsed fonts,
//! rasterized glyph alpha bitmaps, and decoded page content streams.
//!
//! Scoped per `(tab_id, doc_revision)` so edits invalidate cleanly without
//! re-decoding JPEGs, Flate streams, CMaps, TTF/OTF tables, or repeated glyphs
//! on every zoom/pan frame (NFR-01.2, NFR-01.6, NFR-01.8).

use ab_glyph::FontVec;
use ravpdf_core::cmap::FontEncodingInfo;
use ravpdf_core::object::ObjectId;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tiny_skia::Pixmap;

/// Maximum memory held by cached decoded PDF image XObjects (96 MiB).
const MAX_IMAGE_CACHE_BYTES: usize = 96 * 1024 * 1024;
const MAX_IMAGE_CACHE_ENTRIES: usize = 128;
const MAX_FONT_CACHE_ENTRIES: usize = 128;
/// Maximum memory held by cached rasterized glyph coverage masks (16 MiB).
const MAX_GLYPH_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_GLYPH_CACHE_ENTRIES: usize = 8192;
/// Maximum memory held by cached decompressed page content streams (32 MiB).
const MAX_CONTENT_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_CONTENT_CACHE_ENTRIES: usize = 64;

static NEXT_FONT_UID: AtomicU64 = AtomicU64::new(1000);

/// Pre-parsed font metadata and optional owned `ab_glyph::FontVec` so fonts are
/// never re-decompressed or re-parsed on every `Tj`/`TJ` operator.
pub struct CachedFont {
    /// Unique identifier distinguishing this font from static system/fallback fonts (`>= 1000`).
    pub uid: u64,
    pub info: FontEncodingInfo,
    pub parsed_font: Option<Arc<FontVec>>,
    pub is_bold: bool,
    pub is_italic: bool,
    pub is_mono: bool,
    pub is_serif: bool,
    pub is_type0: bool,
}

impl CachedFont {
    pub fn from_info(info: FontEncodingInfo) -> Self {
        let parsed_font = info
            .font_data
            .as_ref()
            .and_then(|bytes| FontVec::try_from_vec(bytes.clone()).ok())
            .map(Arc::new);
        let lower = info.base_font.to_ascii_lowercase();
        let is_bold = lower.contains("bold") || lower.contains("black") || lower.contains("heavy");
        let is_italic = lower.contains("italic") || lower.contains("oblique");
        let is_mono = lower.contains("courier") || lower.contains("mono");
        let is_serif = lower.contains("times")
            || lower.contains("serif")
            || lower.contains("georgia")
            || lower.contains("garamond");
        let is_type0 = info.subtype == "Type0"
            || info.base_font.contains("Identity-H")
            || info
                .to_unicode
                .as_ref()
                .map(|c| c.is_16bit)
                .unwrap_or(false);
        Self {
            uid: NEXT_FONT_UID.fetch_add(1, Ordering::Relaxed),
            info,
            parsed_font,
            is_bold,
            is_italic,
            is_mono,
            is_serif,
            is_type0,
        }
    }
}

/// Cache key for a rasterized glyph alpha-coverage mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphCacheKey {
    pub font_uid: u64,
    pub glyph_id: u16,
    /// Quantized `font_px_scale` in 0.25 px steps.
    pub scale_q: u32,
    /// Subpixel X/Y phase in 1/4-pixel bins (0..4).
    pub subpx_x: u8,
    pub subpx_y: u8,
}

/// Cached stem-darkened 8-bit coverage mask relative to `(cur_x.floor(), baseline_y.floor())`.
pub struct CachedGlyph {
    pub offset_x: i32,
    pub offset_y: i32,
    pub width: u32,
    pub height: u32,
    pub alpha: Box<[u8]>,
}

#[derive(Default)]
struct ImageCacheState {
    entries: HashMap<ObjectId, (Arc<Pixmap>, usize)>,
    order: VecDeque<ObjectId>,
    total_bytes: usize,
}

#[derive(Default)]
struct FontCacheState {
    entries: HashMap<ObjectId, Arc<CachedFont>>,
    order: VecDeque<ObjectId>,
}

#[derive(Default)]
struct GlyphCacheState {
    entries: HashMap<GlyphCacheKey, Arc<CachedGlyph>>,
    order: VecDeque<GlyphCacheKey>,
    total_bytes: usize,
}

#[derive(Default)]
struct ContentCacheState {
    entries: HashMap<ObjectId, Arc<[u8]>>,
    order: VecDeque<ObjectId>,
    total_bytes: usize,
}

/// Shared render cache safe to pass across background worker threads.
#[derive(Default)]
pub struct RenderCache {
    images: Mutex<ImageCacheState>,
    fonts: Mutex<FontCacheState>,
    glyphs: Mutex<GlyphCacheState>,
    contents: Mutex<ContentCacheState>,
}

impl RenderCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        if let Ok(mut img) = self.images.lock() {
            img.entries.clear();
            img.order.clear();
            img.total_bytes = 0;
        }
        if let Ok(mut fnt) = self.fonts.lock() {
            fnt.entries.clear();
            fnt.order.clear();
        }
        if let Ok(mut gl) = self.glyphs.lock() {
            gl.entries.clear();
            gl.order.clear();
            gl.total_bytes = 0;
        }
        if let Ok(mut ct) = self.contents.lock() {
            ct.entries.clear();
            ct.order.clear();
            ct.total_bytes = 0;
        }
    }

    pub fn get_image(&self, id: ObjectId) -> Option<Arc<Pixmap>> {
        let mut state = self.images.lock().ok()?;
        let pixmap = state.entries.get(&id).map(|(p, _)| Arc::clone(p))?;
        if let Some(pos) = state.order.iter().position(|&k| k == id) {
            state.order.remove(pos);
            state.order.push_back(id);
        }
        Some(pixmap)
    }

    pub fn insert_image(&self, id: ObjectId, pixmap: Arc<Pixmap>) {
        let bytes = (pixmap.width() as usize)
            .saturating_mul(pixmap.height() as usize)
            .saturating_mul(4);
        if bytes > MAX_IMAGE_CACHE_BYTES / 2 {
            return;
        }
        let Ok(mut state) = self.images.lock() else {
            return;
        };
        if let Some((_, old_bytes)) = state.entries.remove(&id) {
            state.total_bytes = state.total_bytes.saturating_sub(old_bytes);
            if let Some(pos) = state.order.iter().position(|&k| k == id) {
                state.order.remove(pos);
            }
        }
        while (state.total_bytes.saturating_add(bytes) > MAX_IMAGE_CACHE_BYTES
            || state.order.len() >= MAX_IMAGE_CACHE_ENTRIES)
            && !state.order.is_empty()
        {
            if let Some(oldest) = state.order.pop_front() {
                if let Some((_, old_bytes)) = state.entries.remove(&oldest) {
                    state.total_bytes = state.total_bytes.saturating_sub(old_bytes);
                }
            }
        }
        state.total_bytes = state.total_bytes.saturating_add(bytes);
        state.entries.insert(id, (pixmap, bytes));
        state.order.push_back(id);
    }

    pub fn get_font(&self, id: ObjectId) -> Option<Arc<CachedFont>> {
        let mut state = self.fonts.lock().ok()?;
        let font = state.entries.get(&id).map(Arc::clone)?;
        if let Some(pos) = state.order.iter().position(|&k| k == id) {
            state.order.remove(pos);
            state.order.push_back(id);
        }
        Some(font)
    }

    pub fn insert_font(&self, id: ObjectId, font: Arc<CachedFont>) {
        let Ok(mut state) = self.fonts.lock() else {
            return;
        };
        if state.entries.contains_key(&id) {
            return;
        }
        while state.order.len() >= MAX_FONT_CACHE_ENTRIES {
            if let Some(oldest) = state.order.pop_front() {
                state.entries.remove(&oldest);
            }
        }
        state.entries.insert(id, font);
        state.order.push_back(id);
    }

    pub fn get_glyph(&self, key: GlyphCacheKey) -> Option<Arc<CachedGlyph>> {
        let state = self.glyphs.lock().ok()?;
        state.entries.get(&key).map(Arc::clone)
    }

    pub fn insert_glyph(&self, key: GlyphCacheKey, glyph: Arc<CachedGlyph>) {
        let bytes = glyph.alpha.len();
        if bytes == 0 || bytes > 128 * 128 {
            return;
        }
        let Ok(mut state) = self.glyphs.lock() else {
            return;
        };
        if state.entries.contains_key(&key) {
            return;
        }
        while (state.total_bytes.saturating_add(bytes) > MAX_GLYPH_CACHE_BYTES
            || state.order.len() >= MAX_GLYPH_CACHE_ENTRIES)
            && !state.order.is_empty()
        {
            if let Some(oldest) = state.order.pop_front() {
                if let Some(old) = state.entries.remove(&oldest) {
                    state.total_bytes = state.total_bytes.saturating_sub(old.alpha.len());
                }
            }
        }
        state.total_bytes = state.total_bytes.saturating_add(bytes);
        state.entries.insert(key, glyph);
        state.order.push_back(key);
    }

    pub fn get_content(&self, page_id: ObjectId) -> Option<Arc<[u8]>> {
        let mut state = self.contents.lock().ok()?;
        let data = state.entries.get(&page_id).map(Arc::clone)?;
        if let Some(pos) = state.order.iter().position(|&k| k == page_id) {
            state.order.remove(pos);
            state.order.push_back(page_id);
        }
        Some(data)
    }

    pub fn insert_content(&self, page_id: ObjectId, bytes: Arc<[u8]>) {
        let len = bytes.len();
        if len > MAX_CONTENT_CACHE_BYTES / 2 {
            return;
        }
        let Ok(mut state) = self.contents.lock() else {
            return;
        };
        if let Some(old) = state.entries.remove(&page_id) {
            state.total_bytes = state.total_bytes.saturating_sub(old.len());
            if let Some(pos) = state.order.iter().position(|&k| k == page_id) {
                state.order.remove(pos);
            }
        }
        while (state.total_bytes.saturating_add(len) > MAX_CONTENT_CACHE_BYTES
            || state.order.len() >= MAX_CONTENT_CACHE_ENTRIES)
            && !state.order.is_empty()
        {
            if let Some(oldest) = state.order.pop_front() {
                if let Some(old) = state.entries.remove(&oldest) {
                    state.total_bytes = state.total_bytes.saturating_sub(old.len());
                }
            }
        }
        state.total_bytes = state.total_bytes.saturating_add(len);
        state.entries.insert(page_id, bytes);
        state.order.push_back(page_id);
    }
}
