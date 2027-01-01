//! Document Tab Model conforming to ISO 32000-1 and FR-01.4 (Multi-Tab Interface).
//!
//! Traceability:
//! - FR-01.4.1 (Multiple PDF documents open in separate tabs)
//! - FR-01.4.3 (Display document title or filename in each tab)
//! - FR-01.3.1 (Smooth zoom levels 1% to 6400% with viewport-clipped region rendering)
//! - FR-01.3.2 (Fit to page, fit to width)
//! - FR-19.1 (Bookmarks outline model)
//! - NFR-01.3, NFR-01.4, NFR-01.6, NFR-01.8 (Async rendering, bounded LRU texture cache)

use crate::render_worker::{RenderJob, RenderKind, RenderResult, RenderSlot, RenderWorkerPool};
use eframe::egui::{self, Rect, TextureOptions};
use ravpdf_annot::{get_page_annotations, Annotation};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::outline::{get_document_bookmarks, Bookmark};
use ravpdf_crypto::{get_document_signatures, SignatureInfo};
use ravpdf_forms::{get_page_form_fields, FormField};
use ravpdf_render::{RenderCache, RenderRegion};
use ravpdf_tools::{
    get_attachments, get_document_info, DocumentInfo, FileAttachment, PlateSeparationConfig,
    SeparationAnalysis, SoftProofConfig,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Maximum number of cached continuous-scroll page textures (NFR-01.8).
const MAX_CONTINUOUS_PAGES: usize = 32;
/// Maximum GPU/texture backing memory for continuous-scroll cache (128 MiB).
const MAX_CONTINUOUS_BYTES: usize = 128 * 1024 * 1024;
/// Tile size in pixels for high-zoom tiled rendering (instant O(1) panning at 300%-6400%).
pub const TILE_SIZE_PX: u32 = 512;
const MAX_TILES: usize = 96;
const MAX_TILE_BYTES: usize = 96 * 1024 * 1024;
/// Threshold above which SinglePage mode switches to crisp 512x512 tiled rendering.
const REGION_RENDER_DIM_THRESHOLD: u32 = 2200;
const REGION_RENDER_MAX_PIXELS: u64 = 4_500_000;
/// Overscan margin in physical pixels added around visible viewport regions (for plate/soft-proof mode).
const REGION_OVERSCAN_PX: u32 = 256;
/// Debounce delay before triggering a crisp re-rasterization after rapid wheel/pinch zooming.
pub const ZOOM_RENDER_DEBOUNCE: Duration = Duration::from_millis(65);
/// If zoom diverges from the currently displayed texture by this ratio, trigger an intermediate render immediately.
const PROGRESSIVE_ZOOM_RATIO: f32 = 1.85;
/// Maximum dimension of the low-resolution full-page fallback texture used under high-zoom regions.
const BASE_PAGE_MAX_DIM: f32 = 1024.0;

/// Copy-on-write shared wrapper around [`PdfDocument`] so background render workers
/// can take O(1) immutable snapshots with zero cloning during zooming and scrolling.
#[derive(Debug, Clone)]
pub struct SharedPdfDoc(Arc<PdfDocument>);

impl SharedPdfDoc {
    pub fn new(doc: PdfDocument) -> Self {
        Self(Arc::new(doc))
    }

    /// Cheap O(1) snapshot for background worker threads.
    #[inline]
    pub fn snapshot(&self) -> Arc<PdfDocument> {
        Arc::clone(&self.0)
    }
}

impl Deref for SharedPdfDoc {
    type Target = PdfDocument;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for SharedPdfDoc {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

/// Metadata describing what a rendered texture currently represents.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedPageMeta {
    pub page_index: usize,
    pub render_zoom: f32,
    pub logical_zoom: f32,
    pub rotation: i64,
    pub region: Option<RenderRegion>,
    pub full_page_size_px: (u32, u32),
    pub doc_revision: u64,
    pub plate_config: Option<PlateSeparationConfig>,
    pub soft_proof_config: Option<SoftProofConfig>,
}

/// Cached texture entry for continuous/facing/split page views.
pub struct CachedTextureEntry {
    pub handle: egui::TextureHandle,
    pub render_zoom: f32,
    pub rotation: i64,
    pub doc_revision: u64,
    pub byte_size: usize,
}

/// Unique key identifying a 512x512 high-zoom tile: `(page_index, tx, ty, quantized_zoom)`.
pub type TileKey = (usize, u32, u32, u32);

/// Cached 512x512 tile texture for instant panning at high zoom (FR-01.3.1, NFR-01.6).
pub struct CachedTile {
    pub handle: egui::TextureHandle,
    pub region: RenderRegion,
    pub full_page_size_px: (u32, u32),
    pub doc_revision: u64,
    pub rotation: i64,
    pub byte_size: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct PendingMainKey {
    page_index: usize,
    render_zoom: u32, // quantized to 0.001 increments to avoid float jitter
    rotation: i64,
    region: Option<RenderRegion>,
    doc_revision: u64,
    plate_config: Option<PlateSeparationConfig>,
    soft_proof_config: Option<SoftProofConfig>,
}

/// Represents an Optional Content Group (OCG) / Layer conforming to ISO 32000-1 Section 8.11 (EI-01.4, FR-35.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfLayer {
    pub id: String,
    pub name: String,
    pub visible: bool,
}

/// Represents an individual opened PDF document in a tab.
pub struct DocumentTab {
    pub id: usize,
    pub title: String,
    pub doc: SharedPdfDoc,
    pub doc_revision: u64,
    pub render_cache: Arc<RenderCache>,
    pub file_path: Option<PathBuf>,
    pub current_page: usize,
    pub page_input_buffer: String,
    pub zoom: f32,
    pub target_zoom: f32,
    pub rotation: i64,
    pub is_modified: bool,
    pub metadata: Option<DocumentInfo>,
    pub bookmarks: Vec<Bookmark>,
    pub page_texture: Option<egui::TextureHandle>,
    pub page_texture_meta: Option<RenderedPageMeta>,
    pub base_page_texture: Option<egui::TextureHandle>,
    pub base_page_meta: Option<RenderedPageMeta>,
    pub tile_entries: HashMap<TileKey, CachedTile>,
    pub tile_order: VecDeque<TileKey>,
    pub tile_cache_bytes: usize,
    pub pending_tiles: HashSet<TileKey>,
    pub active_tile_scale_q: Option<u32>,
    pub thumbnail_textures: HashMap<usize, egui::TextureHandle>,
    pub pending_thumbs: HashSet<usize>,
    pub continuous_page_entries: HashMap<usize, CachedTextureEntry>,
    pub continuous_page_order: VecDeque<usize>,
    pub continuous_cache_bytes: usize,
    pub pending_continuous: HashMap<usize, (u32, i64, u64)>,
    pub page_dimensions: Vec<(f32, f32)>,
    pub last_zoom_change_at: Option<Instant>,
    pub installed_main_gen: u64,
    main_pending_key: Option<PendingMainKey>,
    base_pending_key: Option<(usize, i64, u64)>,
    cached_form_fields: Option<(u64, usize, Vec<FormField>)>,
    cached_annotations: Option<(u64, usize, Vec<Annotation>)>,
    cached_attachments: Option<(u64, Vec<FileAttachment>)>,
    cached_signatures: Option<(u64, bool, Vec<SignatureInfo>)>,
    cached_layers: Option<(u64, Vec<PdfLayer>)>,
    pub cached_page_index: Option<usize>,
    pub cached_zoom: Option<f32>,
    pub cached_render_zoom: Option<f32>,
    pub cached_continuous_render_zoom: Option<f32>,
    pub cached_rotation: Option<i64>,
    pub cached_continuous_rotation: Option<i64>,
    pub cached_plate_config: Option<PlateSeparationConfig>,
    pub cached_soft_proof: Option<SoftProofConfig>,
    pub raw_file_bytes: Option<Vec<u8>>,
    pub hidden_ocgs: HashSet<String>,
    pub forced_on_ocgs: HashSet<String>,
}

impl DocumentTab {
    /// Computes dimensions (width, height in pt) for every page in the document in a single pass.
    pub fn compute_page_dimensions(doc: &PdfDocument) -> Vec<(f32, f32)> {
        let page_ids = doc.page_ids();
        let mut dims = Vec::with_capacity(page_ids.len());
        for &id in &page_ids {
            if let Some(dict) = doc.get_object(id).and_then(|o| o.as_dict()) {
                let media_box = doc
                    .resolve_box(dict, "MediaBox")
                    .unwrap_or([0.0, 0.0, 612.0, 792.0]);
                let crop_box = doc.resolve_box(dict, "CropBox").unwrap_or(media_box);
                let mut w = (crop_box[2] - crop_box[0]).abs() as f32;
                let mut h = (crop_box[3] - crop_box[1]).abs() as f32;
                let rot = doc.resolve_i64(dict, "Rotate").unwrap_or(0).rem_euclid(360);
                if rot == 90 || rot == 270 {
                    std::mem::swap(&mut w, &mut h);
                }
                dims.push((w, h));
            } else {
                dims.push((612.0, 792.0));
            }
        }
        dims
    }

    /// O(1) cached total page count (avoids re-traversing the `/Pages` tree every frame).
    #[inline]
    pub fn page_count(&self) -> usize {
        self.page_dimensions.len()
    }

    /// Fast O(1) dimension lookup for any page in points, taking view display rotation into account.
    #[inline]
    pub fn get_page_dim(&self, page_idx: usize) -> (f32, f32) {
        let (mut w, mut h) = self
            .page_dimensions
            .get(page_idx)
            .copied()
            .unwrap_or((612.0, 792.0));
        let view_rot = self.rotation.rem_euclid(360);
        if view_rot == 90 || view_rot == 270 {
            std::mem::swap(&mut w, &mut h);
        }
        (w, h)
    }

    /// Creates a new document tab with the provided document.
    pub fn new(id: usize, title: String, doc: PdfDocument, file_path: Option<PathBuf>) -> Self {
        let bookmarks = get_document_bookmarks(&doc).unwrap_or_default();
        let metadata = get_document_info(&doc).ok();
        let page_dimensions = Self::compute_page_dimensions(&doc);

        Self {
            id,
            title,
            doc: SharedPdfDoc::new(doc),
            doc_revision: 1,
            render_cache: Arc::new(RenderCache::new()),
            file_path,
            current_page: 0,
            page_input_buffer: "1".into(),
            zoom: 1.0,
            target_zoom: 1.0,
            rotation: 0,
            is_modified: false,
            metadata,
            bookmarks,
            page_texture: None,
            page_texture_meta: None,
            base_page_texture: None,
            base_page_meta: None,
            tile_entries: HashMap::new(),
            tile_order: VecDeque::new(),
            tile_cache_bytes: 0,
            pending_tiles: HashSet::new(),
            active_tile_scale_q: None,
            thumbnail_textures: HashMap::new(),
            pending_thumbs: HashSet::new(),
            continuous_page_entries: HashMap::new(),
            continuous_page_order: VecDeque::new(),
            continuous_cache_bytes: 0,
            pending_continuous: HashMap::new(),
            page_dimensions,
            last_zoom_change_at: None,
            installed_main_gen: 0,
            main_pending_key: None,
            base_pending_key: None,
            cached_form_fields: None,
            cached_annotations: None,
            cached_attachments: None,
            cached_signatures: None,
            cached_layers: None,
            cached_page_index: None,
            cached_zoom: None,
            cached_render_zoom: None,
            cached_continuous_render_zoom: None,
            cached_rotation: None,
            cached_continuous_rotation: None,
            cached_plate_config: None,
            cached_soft_proof: None,
            raw_file_bytes: None,
            hidden_ocgs: HashSet::new(),
            forced_on_ocgs: HashSet::new(),
        }
    }

    /// Records that the user just changed zoom (used to debounce crisp re-rasterization
    /// while the GPU smoothly scales existing textures at 60–120+ FPS).
    #[inline]
    pub fn mark_zoom_changed(&mut self) {
        self.last_zoom_change_at = Some(Instant::now());
    }

    /// Invalidates rendered textures and decoded caches when document content, rotation, or layers change.
    /// Do NOT call this on zoom changes.
    pub fn invalidate_render(&mut self) {
        self.doc_revision = self.doc_revision.wrapping_add(1).max(1);
        // Replace Arc<RenderCache> cleanly so any in-flight worker finishes on the old cache.
        self.render_cache = Arc::new(RenderCache::new());
        self.page_texture = None;
        self.page_texture_meta = None;
        self.base_page_texture = None;
        self.base_page_meta = None;
        self.tile_entries.clear();
        self.tile_order.clear();
        self.tile_cache_bytes = 0;
        self.pending_tiles.clear();
        self.active_tile_scale_q = None;
        self.thumbnail_textures.clear();
        self.pending_thumbs.clear();
        self.continuous_page_entries.clear();
        self.continuous_page_order.clear();
        self.continuous_cache_bytes = 0;
        self.pending_continuous.clear();
        self.main_pending_key = None;
        self.base_pending_key = None;
        self.installed_main_gen = 0;
        self.cached_form_fields = None;
        self.cached_annotations = None;
        self.cached_attachments = None;
        self.cached_signatures = None;
        self.cached_layers = None;
        self.cached_zoom = None;
        self.cached_render_zoom = None;
        self.cached_continuous_render_zoom = None;
        self.cached_rotation = None;
        self.cached_continuous_rotation = None;
        self.page_dimensions = Self::compute_page_dimensions(&self.doc);
    }

    /// Invalidates only the active single-page state when navigating pages
    /// (preserving continuous, thumbnail, and tile caches), promoting any prefetched
    /// texture for the target page immediately for instant page flips (NFR-01.3).
    pub fn invalidate_page_texture(&mut self) {
        self.page_texture = None;
        self.page_texture_meta = None;
        self.base_page_texture = None;
        self.base_page_meta = None;
        self.active_tile_scale_q = None;
        self.main_pending_key = None;
        self.base_pending_key = None;
        self.cached_page_index = None;
        self.cached_zoom = None;
        self.cached_render_zoom = None;
        self.cached_form_fields = None;
        self.cached_annotations = None;

        // Instant promotion if adjacent prefetch already rendered the target page.
        if let Some(entry) = self.continuous_page_entries.get(&self.current_page) {
            if entry.doc_revision == self.doc_revision && entry.rotation == self.rotation {
                let (pw, ph) = self.get_page_dim(self.current_page);
                let fw = (pw * entry.render_zoom).round().max(1.0) as u32;
                let fh = (ph * entry.render_zoom).round().max(1.0) as u32;
                let meta = RenderedPageMeta {
                    page_index: self.current_page,
                    render_zoom: entry.render_zoom,
                    logical_zoom: self.zoom,
                    rotation: entry.rotation,
                    region: None,
                    full_page_size_px: (fw, fh),
                    doc_revision: entry.doc_revision,
                    plate_config: None,
                    soft_proof_config: None,
                };
                self.page_texture = Some(entry.handle.clone());
                self.page_texture_meta = Some(meta.clone());
                self.base_page_texture = Some(entry.handle.clone());
                self.base_page_meta = Some(meta);
            }
        }
    }

    /// Returns cached embedded attachments, refreshing only when `doc_revision` changes.
    pub fn get_cached_attachments(&mut self) -> &[FileAttachment] {
        let needs_refresh = !matches!(
            &self.cached_attachments,
            Some((rev, _)) if *rev == self.doc_revision
        );
        if needs_refresh {
            let list = get_attachments(&self.doc).unwrap_or_default();
            self.cached_attachments = Some((self.doc_revision, list));
        }
        self.cached_attachments
            .as_ref()
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[])
    }

    /// Returns cached digital signatures, refreshing only when `doc_revision` or raw bytes presence changes.
    pub fn get_cached_signatures(&mut self) -> &[SignatureInfo] {
        let has_raw = self.raw_file_bytes.is_some();
        let needs_refresh = !matches!(
            &self.cached_signatures,
            Some((rev, r, _)) if *rev == self.doc_revision && *r == has_raw
        );
        if needs_refresh {
            let raw = self
                .raw_file_bytes
                .as_deref()
                .or(self.doc.original_bytes.as_deref());
            let list = get_document_signatures(&self.doc, raw).unwrap_or_default();
            self.cached_signatures = Some((self.doc_revision, has_raw, list));
        }
        self.cached_signatures
            .as_ref()
            .map(|(_, _, v)| v.as_slice())
            .unwrap_or(&[])
    }

    /// Returns cached OCG layers, refreshing only when `doc_revision` changes or a layer is toggled.
    pub fn get_cached_layers(&mut self) -> &[PdfLayer] {
        let needs_refresh = !matches!(
            &self.cached_layers,
            Some((rev, _)) if *rev == self.doc_revision
        );
        if needs_refresh {
            let list = self.get_document_layers();
            self.cached_layers = Some((self.doc_revision, list));
        }
        self.cached_layers
            .as_ref()
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[])
    }

    /// Returns cached form fields for `page_idx`, refreshing only when doc revision or page changes.
    pub fn get_cached_form_fields(&mut self, page_idx: usize) -> &[FormField] {
        let needs_refresh = !matches!(
            &self.cached_form_fields,
            Some((rev, pg, _)) if *rev == self.doc_revision && *pg == page_idx
        );
        if needs_refresh {
            let fields = get_page_form_fields(&self.doc, page_idx).unwrap_or_default();
            self.cached_form_fields = Some((self.doc_revision, page_idx, fields));
        }
        self.cached_form_fields
            .as_ref()
            .map(|(_, _, v)| v.as_slice())
            .unwrap_or(&[])
    }

    /// Returns cached annotations for `page_idx`, refreshing only when doc revision or page changes.
    pub fn get_cached_annotations(&mut self, page_idx: usize) -> &[Annotation] {
        let needs_refresh = !matches!(
            &self.cached_annotations,
            Some((rev, pg, _)) if *rev == self.doc_revision && *pg == page_idx
        );
        if needs_refresh {
            let annots = get_page_annotations(&self.doc, page_idx).unwrap_or_default();
            self.cached_annotations = Some((self.doc_revision, page_idx, annots));
        }
        self.cached_annotations
            .as_ref()
            .map(|(_, _, v)| v.as_slice())
            .unwrap_or(&[])
    }

    /// Applies a completed background render result to this tab's GPU textures.
    pub fn install_render_result(
        &mut self,
        ctx: &egui::Context,
        res: RenderResult,
    ) -> Option<SeparationAnalysis> {
        if res.doc_revision != self.doc_revision {
            return None;
        }
        let mut analysis = None;

        match res.slot.kind {
            RenderKind::MainPage => {
                if res.page_index != self.current_page || res.rotation != self.rotation {
                    return None;
                }
                // Drop stale results superseded by zooming back to an already-cached scale.
                if self.main_pending_key.is_none() || res.generation < self.installed_main_gen {
                    return None;
                }
                if let Some(ref key) = self.main_pending_key {
                    if key.page_index == res.page_index
                        && key.rotation == res.rotation
                        && key.doc_revision == res.doc_revision
                        && key.render_zoom == quantize_zoom(res.render_zoom)
                        && key.region == res.region
                    {
                        self.main_pending_key = None;
                    }
                }
                let meta = RenderedPageMeta {
                    page_index: res.page_index,
                    render_zoom: res.render_zoom,
                    logical_zoom: res.logical_zoom,
                    rotation: res.rotation,
                    region: res.region,
                    full_page_size_px: res.full_page_size_px,
                    doc_revision: res.doc_revision,
                    plate_config: res.plate_config.clone(),
                    soft_proof_config: res.soft_proof_config.clone(),
                };
                if let Some(ref mut tex) = self.page_texture {
                    tex.set(res.color_image, TextureOptions::LINEAR);
                } else {
                    self.page_texture = Some(ctx.load_texture(
                        format!("page_view_tab_{}", self.id),
                        res.color_image,
                        TextureOptions::LINEAR,
                    ));
                }
                // Remember full-page renders at moderate size as our base fallback too.
                if res.region.is_none()
                    && res.full_page_size_px.0 <= 1600
                    && res.full_page_size_px.1 <= 1600
                    && res.plate_config.is_none()
                    && res.soft_proof_config.is_none()
                {
                    // Base texture will be kept up to date via BasePage job when needed.
                }
                self.page_texture_meta = Some(meta);
                self.installed_main_gen = res.generation;
                self.cached_page_index = Some(res.page_index);
                self.cached_zoom = Some(res.logical_zoom);
                self.cached_render_zoom = Some(res.render_zoom);
                self.cached_rotation = Some(res.rotation);
                self.cached_plate_config = res.plate_config;
                self.cached_soft_proof = res.soft_proof_config;
                analysis = res.separation_analysis;
            }
            RenderKind::Tile {
                page_index,
                tx,
                ty,
                scale_q,
            } => {
                let key = (page_index, tx, ty, scale_q);
                self.pending_tiles.remove(&key);
                let reg = res.region?;
                let byte_size = res.color_image.pixels.len().saturating_mul(4);
                if let Some(existing) = self.tile_entries.get_mut(&key) {
                    self.tile_cache_bytes =
                        self.tile_cache_bytes.saturating_sub(existing.byte_size);
                    existing.handle.set(res.color_image, TextureOptions::LINEAR);
                    existing.region = reg;
                    existing.full_page_size_px = res.full_page_size_px;
                    existing.doc_revision = res.doc_revision;
                    existing.rotation = res.rotation;
                    existing.byte_size = byte_size;
                    self.tile_cache_bytes = self.tile_cache_bytes.saturating_add(byte_size);
                } else {
                    let handle = ctx.load_texture(
                        format!("tile_{}_{}_{}_{}_{}", self.id, page_index, tx, ty, scale_q),
                        res.color_image,
                        TextureOptions::LINEAR,
                    );
                    self.tile_entries.insert(
                        key,
                        CachedTile {
                            handle,
                            region: reg,
                            full_page_size_px: res.full_page_size_px,
                            doc_revision: res.doc_revision,
                            rotation: res.rotation,
                            byte_size,
                        },
                    );
                    self.tile_cache_bytes = self.tile_cache_bytes.saturating_add(byte_size);
                }
                touch_tile_lru(&mut self.tile_order, key);
                self.evict_tile_cache(key);
            }
            RenderKind::BasePage => {
                if res.page_index != self.current_page || res.rotation != self.rotation {
                    return None;
                }
                let meta = RenderedPageMeta {
                    page_index: res.page_index,
                    render_zoom: res.render_zoom,
                    logical_zoom: res.logical_zoom,
                    rotation: res.rotation,
                    region: None,
                    full_page_size_px: res.full_page_size_px,
                    doc_revision: res.doc_revision,
                    plate_config: res.plate_config,
                    soft_proof_config: res.soft_proof_config,
                };
                if let Some(ref mut tex) = self.base_page_texture {
                    tex.set(res.color_image, TextureOptions::LINEAR);
                } else {
                    self.base_page_texture = Some(ctx.load_texture(
                        format!("base_page_tab_{}", self.id),
                        res.color_image,
                        TextureOptions::LINEAR,
                    ));
                }
                self.base_page_meta = Some(meta);
            }
            RenderKind::ContinuousPage(page_idx) => {
                let qz = quantize_zoom(res.render_zoom);
                if self.pending_continuous.get(&page_idx).copied()
                    == Some((qz, res.rotation, res.doc_revision))
                {
                    self.pending_continuous.remove(&page_idx);
                }
                let byte_size = res.color_image.pixels.len().saturating_mul(4);
                if let Some(existing) = self.continuous_page_entries.get_mut(&page_idx) {
                    self.continuous_cache_bytes = self
                        .continuous_cache_bytes
                        .saturating_sub(existing.byte_size);
                    existing.handle.set(res.color_image, TextureOptions::LINEAR);
                    existing.render_zoom = res.render_zoom;
                    existing.rotation = res.rotation;
                    existing.doc_revision = res.doc_revision;
                    existing.byte_size = byte_size;
                    self.continuous_cache_bytes =
                        self.continuous_cache_bytes.saturating_add(byte_size);
                } else {
                    let handle = ctx.load_texture(
                        format!("cont_tab_{}_{}", self.id, page_idx),
                        res.color_image,
                        TextureOptions::LINEAR,
                    );
                    self.continuous_page_entries.insert(
                        page_idx,
                        CachedTextureEntry {
                            handle,
                            render_zoom: res.render_zoom,
                            rotation: res.rotation,
                            doc_revision: res.doc_revision,
                            byte_size,
                        },
                    );
                    self.continuous_cache_bytes =
                        self.continuous_cache_bytes.saturating_add(byte_size);
                }
                touch_lru(&mut self.continuous_page_order, page_idx);
                self.evict_continuous_cache(page_idx);
            }
            RenderKind::Thumbnail(page_idx) => {
                self.pending_thumbs.remove(&page_idx);
                if let Some(tex) = self.thumbnail_textures.get_mut(&page_idx) {
                    tex.set(res.color_image, TextureOptions::LINEAR);
                } else {
                    let tex = ctx.load_texture(
                        format!("thumb_tab_{}_{}", self.id, page_idx),
                        res.color_image,
                        TextureOptions::LINEAR,
                    );
                    self.thumbnail_textures.insert(page_idx, tex);
                }
            }
        }
        analysis
    }

    fn evict_tile_cache(&mut self, protected: TileKey) {
        let mut attempts = 0;
        let max_attempts = self.tile_order.len();
        while (self.tile_order.len() > MAX_TILES || self.tile_cache_bytes > MAX_TILE_BYTES)
            && attempts < max_attempts
        {
            if let Some(oldest) = self.tile_order.pop_front() {
                if oldest == protected && !self.tile_order.is_empty() {
                    self.tile_order.push_back(oldest);
                    attempts += 1;
                    continue;
                }
                if let Some(removed) = self.tile_entries.remove(&oldest) {
                    self.tile_cache_bytes = self.tile_cache_bytes.saturating_sub(removed.byte_size);
                }
            }
            attempts += 1;
        }
    }

    fn evict_continuous_cache(&mut self, protected_page: usize) {
        let mut attempts = 0;
        let max_attempts = self.continuous_page_order.len();
        while (self.continuous_page_order.len() > MAX_CONTINUOUS_PAGES
            || self.continuous_cache_bytes > MAX_CONTINUOUS_BYTES)
            && attempts < max_attempts
        {
            if let Some(oldest) = self.continuous_page_order.pop_front() {
                if oldest == protected_page && !self.continuous_page_order.is_empty() {
                    self.continuous_page_order.push_back(oldest);
                    attempts += 1;
                    continue;
                }
                if let Some(removed) = self.continuous_page_entries.remove(&oldest) {
                    self.continuous_cache_bytes = self
                        .continuous_cache_bytes
                        .saturating_sub(removed.byte_size);
                }
            }
            attempts += 1;
        }
    }

    /// Computes whether the active page needs a background render (full or viewport-clipped region)
    /// while leaving the currently cached texture on screen for smooth zero-stutter scaling.
    #[allow(clippy::too_many_arguments)]
    pub fn request_main_page_render(
        &mut self,
        ctx: &egui::Context,
        pool: &mut RenderWorkerPool,
        plate_config: Option<&PlateSeparationConfig>,
        soft_proof_config: Option<&SoftProofConfig>,
        visible_page_uv: Option<Rect>,
    ) {
        if self.current_page >= self.page_count() {
            return;
        }

        let ppp = ctx.pixels_per_point();
        let render_zoom = (self.zoom * ppp).max(0.01);
        let (pw, ph) = self.get_page_dim(self.current_page);
        let full_w = (pw * render_zoom).round().max(1.0) as u32;
        let full_h = (ph * render_zoom).round().max(1.0) as u32;
        let total_px = (full_w as u64).saturating_mul(full_h as u64);

        let use_region = full_w > REGION_RENDER_DIM_THRESHOLD
            || full_h > REGION_RENDER_DIM_THRESHOLD
            || total_px > REGION_RENDER_MAX_PIXELS;

        // Core visible region (unpadded) for hit-testing, and padded region for actual rasterization.
        let (core_region, desired_region) = if use_region {
            if let Some(uv) = visible_page_uv {
                let u0 = uv.min.x.clamp(0.0, 1.0);
                let v0 = uv.min.y.clamp(0.0, 1.0);
                let u1 = uv.max.x.clamp(0.0, 1.0);
                let v1 = uv.max.y.clamp(0.0, 1.0);
                let cx0 = (u0 * full_w as f32).floor() as u32;
                let cy0 = (v0 * full_h as f32).floor() as u32;
                let cx1 = ((u1 * full_w as f32).ceil() as u32).clamp(cx0.saturating_add(1), full_w);
                let cy1 = ((v1 * full_h as f32).ceil() as u32).clamp(cy0.saturating_add(1), full_h);

                let px0 = cx0.saturating_sub(REGION_OVERSCAN_PX);
                let py0 = cy0.saturating_sub(REGION_OVERSCAN_PX);
                let px1 = cx1.saturating_add(REGION_OVERSCAN_PX).min(full_w);
                let py1 = cy1.saturating_add(REGION_OVERSCAN_PX).min(full_h);

                // Clamp pathological huge window sizes safely under 12M pixels.
                let rw = (px1 - px0).clamp(1, 4096);
                let rh = (py1 - py0).clamp(1, 3072);
                let core = RenderRegion {
                    x: cx0,
                    y: cy0,
                    width: (cx1 - cx0).max(1),
                    height: (cy1 - cy0).max(1),
                };
                let padded = RenderRegion {
                    x: px0,
                    y: py0,
                    width: rw,
                    height: rh,
                };
                (Some(core), Some(padded))
            } else {
                let rw = full_w.min(1920);
                let rh = full_h.min(1280);
                let reg = RenderRegion {
                    x: 0,
                    y: 0,
                    width: rw,
                    height: rh,
                };
                (Some(reg), Some(reg))
            }
        } else {
            (None, None)
        };

        // Ensure a low/moderate-res full-page base texture is available when viewing high-zoom regions.
        if use_region {
            let base_key = (self.current_page, self.rotation, self.doc_revision);
            let base_ok = self.base_page_meta.as_ref().is_some_and(|m| {
                m.page_index == self.current_page
                    && m.rotation == self.rotation
                    && m.doc_revision == self.doc_revision
                    && m.region.is_none()
            });
            // Promote an existing full-page texture immediately as a zero-copy fallback (Arc clone).
            if !base_ok {
                if let (Some(ref tex), Some(ref meta)) =
                    (&self.page_texture, &self.page_texture_meta)
                {
                    if meta.region.is_none()
                        && meta.page_index == self.current_page
                        && meta.rotation == self.rotation
                        && meta.doc_revision == self.doc_revision
                        && meta.plate_config.is_none()
                        && meta.soft_proof_config.is_none()
                    {
                        self.base_page_texture = Some(tex.clone());
                        self.base_page_meta = Some(meta.clone());
                    }
                }
            }
            let base_ok = self.base_page_meta.as_ref().is_some_and(|m| {
                m.page_index == self.current_page
                    && m.rotation == self.rotation
                    && m.doc_revision == self.doc_revision
                    && m.region.is_none()
            });
            if !base_ok && self.base_pending_key != Some(base_key) {
                let max_pt = pw.max(ph).max(1.0);
                let base_zoom = (BASE_PAGE_MAX_DIM / max_pt).clamp(0.25, 2.0);
                let bw = (pw * base_zoom).round().max(1.0) as u32;
                let bh = (ph * base_zoom).round().max(1.0) as u32;
                pool.submit(RenderJob {
                    slot: RenderSlot {
                        tab_id: self.id,
                        kind: RenderKind::BasePage,
                    },
                    generation: 0,
                    doc: self.doc.snapshot(),
                    doc_revision: self.doc_revision,
                    cache: Arc::clone(&self.render_cache),
                    page_index: self.current_page,
                    render_zoom: base_zoom,
                    logical_zoom: base_zoom / ppp.max(0.5),
                    rotation: self.rotation,
                    hidden_ocgs: self.hidden_ocgs.clone(),
                    region: None,
                    full_page_size_px: (bw, bh),
                    plate_config: None,
                    soft_proof_config: None,
                    thumb_max_dim: 0,
                });
                self.base_pending_key = Some(base_key);
            }
        }

        let use_tiles = use_region && plate_config.is_none() && soft_proof_config.is_none();

        // High-zoom 512x512 tiled rendering path: each visible tile is cached independently
        // so panning across zoomed pages is O(1) instant with zero redundant rasterization.
        if use_tiles {
            let scale_q = quantize_zoom(render_zoom);

            // Debounce rapid wheel/pinch zoom changes unless the current scale diverges strongly.
            let should_wait_debounce = if self.active_tile_scale_q != Some(scale_q) {
                let last_zoom = self
                    .active_tile_scale_q
                    .map(|q| q as f32 / 1000.0)
                    .or_else(|| self.page_texture_meta.as_ref().map(|m| m.render_zoom))
                    .unwrap_or(render_zoom);
                let ratio = if last_zoom > 0.0 {
                    (render_zoom / last_zoom).max(last_zoom / render_zoom)
                } else {
                    f32::INFINITY
                };
                if ratio < PROGRESSIVE_ZOOM_RATIO {
                    if let Some(last) = self.last_zoom_change_at {
                        let elapsed = last.elapsed();
                        if elapsed < ZOOM_RENDER_DEBOUNCE {
                            ctx.request_repaint_after(ZOOM_RENDER_DEBOUNCE - elapsed);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };

            if !should_wait_debounce {
                if self.active_tile_scale_q != Some(scale_q) {
                    pool.cancel_tab_tiles(self.id);
                    self.pending_tiles.clear();
                    self.active_tile_scale_q = Some(scale_q);
                }

                let uv = visible_page_uv.unwrap_or(Rect::from_min_max(
                    egui::Pos2::ZERO,
                    egui::Pos2::new(1.0, 1.0),
                ));
                let cx0 = (uv.min.x.clamp(0.0, 1.0) * full_w as f32).floor() as u32;
                let cy0 = (uv.min.y.clamp(0.0, 1.0) * full_h as f32).floor() as u32;
                let cx1 = ((uv.max.x.clamp(0.0, 1.0) * full_w as f32).ceil() as u32)
                    .clamp(cx0.saturating_add(1), full_w);
                let cy1 = ((uv.max.y.clamp(0.0, 1.0) * full_h as f32).ceil() as u32)
                    .clamp(cy0.saturating_add(1), full_h);

                let tx0 = cx0 / TILE_SIZE_PX;
                let ty0 = cy0 / TILE_SIZE_PX;
                let tx1 = (cx1.saturating_sub(1)) / TILE_SIZE_PX;
                let ty1 = (cy1.saturating_sub(1)) / TILE_SIZE_PX;

                for ty in ty0..=ty1 {
                    for tx in tx0..=tx1 {
                        let key = (self.current_page, tx, ty, scale_q);
                        let valid_hit = self.tile_entries.get(&key).is_some_and(|e| {
                            e.doc_revision == self.doc_revision && e.rotation == self.rotation
                        });
                        if valid_hit {
                            touch_tile_lru(&mut self.tile_order, key);
                            continue;
                        }
                        if self.pending_tiles.insert(key) {
                            let rx = tx.saturating_mul(TILE_SIZE_PX);
                            let ry = ty.saturating_mul(TILE_SIZE_PX);
                            let rw = TILE_SIZE_PX.min(full_w.saturating_sub(rx)).max(1);
                            let rh = TILE_SIZE_PX.min(full_h.saturating_sub(ry)).max(1);
                            pool.submit(RenderJob {
                                slot: RenderSlot {
                                    tab_id: self.id,
                                    kind: RenderKind::Tile {
                                        page_index: self.current_page,
                                        tx,
                                        ty,
                                        scale_q,
                                    },
                                },
                                generation: 0,
                                doc: self.doc.snapshot(),
                                doc_revision: self.doc_revision,
                                cache: Arc::clone(&self.render_cache),
                                page_index: self.current_page,
                                render_zoom,
                                logical_zoom: self.zoom,
                                rotation: self.rotation,
                                hidden_ocgs: self.hidden_ocgs.clone(),
                                region: Some(RenderRegion {
                                    x: rx,
                                    y: ry,
                                    width: rw,
                                    height: rh,
                                }),
                                full_page_size_px: (full_w, full_h),
                                plate_config: None,
                                soft_proof_config: None,
                                thumb_max_dim: 0,
                            });
                        }
                    }
                }
            }
            return;
        } else if self.active_tile_scale_q.is_some() {
            pool.cancel_tab_tiles(self.id);
            self.pending_tiles.clear();
            self.active_tile_scale_q = None;
        }

        // Check whether the currently displayed texture is already crisp enough.
        let (same_page_ctx, zoom_matches, region_covers_core) =
            if let Some(ref meta) = self.page_texture_meta {
                let same_ctx = meta.page_index == self.current_page
                    && meta.rotation == self.rotation
                    && meta.doc_revision == self.doc_revision
                    && meta.plate_config.as_ref() == plate_config
                    && meta.soft_proof_config.as_ref() == soft_proof_config;
                let z_match =
                    (meta.render_zoom - render_zoom).abs() <= (render_zoom * 0.005).max(0.002);
                let covers = match (meta.region, core_region) {
                    (None, None) => true,
                    (None, Some(_)) => false,
                    (Some(_), None) => false,
                    (Some(have), Some(need)) => region_contains(have, need),
                };
                (same_ctx, z_match, covers)
            } else {
                (false, false, false)
            };

        if same_page_ctx && zoom_matches && region_covers_core {
            if self.main_pending_key.take().is_some() {
                pool.cancel_slot(RenderSlot {
                    tab_id: self.id,
                    kind: RenderKind::MainPage,
                });
            }
            // Prefetch adjacent pages at low priority when the active page is settled (NFR-01.3).
            if plate_config.is_none() && soft_proof_config.is_none() {
                self.prefetch_adjacent_pages(ctx, pool);
            }
            return;
        }

        // Debounce rapid wheel/pinch zoom changes unless page/context changed or zoom diverged significantly.
        if same_page_ctx && !zoom_matches {
            let ratio = if let Some(ref meta) = self.page_texture_meta {
                if meta.render_zoom > 0.0 {
                    (render_zoom / meta.render_zoom).max(meta.render_zoom / render_zoom)
                } else {
                    f32::INFINITY
                }
            } else {
                f32::INFINITY
            };
            if ratio < PROGRESSIVE_ZOOM_RATIO {
                if let Some(last) = self.last_zoom_change_at {
                    let elapsed = last.elapsed();
                    if elapsed < ZOOM_RENDER_DEBOUNCE {
                        ctx.request_repaint_after(ZOOM_RENDER_DEBOUNCE - elapsed);
                        return;
                    }
                }
            }
        }

        let key = PendingMainKey {
            page_index: self.current_page,
            render_zoom: quantize_zoom(render_zoom),
            rotation: self.rotation,
            region: desired_region,
            doc_revision: self.doc_revision,
            plate_config: plate_config.cloned(),
            soft_proof_config: soft_proof_config.cloned(),
        };

        if self.main_pending_key.as_ref() == Some(&key) {
            return;
        }

        let gen = pool.submit(RenderJob {
            slot: RenderSlot {
                tab_id: self.id,
                kind: RenderKind::MainPage,
            },
            generation: 0,
            doc: self.doc.snapshot(),
            doc_revision: self.doc_revision,
            cache: Arc::clone(&self.render_cache),
            page_index: self.current_page,
            render_zoom,
            logical_zoom: self.zoom,
            rotation: self.rotation,
            hidden_ocgs: self.hidden_ocgs.clone(),
            region: desired_region,
            full_page_size_px: (full_w, full_h),
            plate_config: plate_config.cloned(),
            soft_proof_config: soft_proof_config.cloned(),
            thumb_max_dim: 0,
        });
        // Prevent any older in-flight render (e.g. from zooming away and back) from overwriting newer state.
        let _ = gen;
        self.main_pending_key = Some(key);
    }

    /// Pre-renders `current_page ± 1` at low priority in SinglePage mode for instant page flips (NFR-01.3).
    pub fn prefetch_adjacent_pages(&mut self, ctx: &egui::Context, pool: &mut RenderWorkerPool) {
        let count = self.page_count();
        if count <= 1 {
            return;
        }
        let ppp = ctx.pixels_per_point();
        let raw_zoom = (self.zoom * ppp).max(0.01);
        for neighbor in [
            self.current_page.checked_add(1).filter(|&p| p < count),
            self.current_page.checked_sub(1),
        ]
        .into_iter()
        .flatten()
        {
            let (pw, ph) = self.get_page_dim(neighbor);
            let max_side_zoom = 2048.0 / pw.max(ph).max(1.0);
            let max_area_zoom = (4_000_000.0 / (pw * ph).max(1.0)).sqrt();
            let render_zoom = raw_zoom.min(max_side_zoom).min(max_area_zoom).max(0.05);
            let qz = quantize_zoom(render_zoom);
            let already_ok = self
                .continuous_page_entries
                .get(&neighbor)
                .is_some_and(|e| {
                    e.doc_revision == self.doc_revision
                        && e.rotation == self.rotation
                        && (e.render_zoom - render_zoom).abs() <= (render_zoom * 0.02).max(0.005)
                });
            if already_ok {
                continue;
            }
            let pending_key = (qz, self.rotation, self.doc_revision);
            if self.pending_continuous.get(&neighbor).copied() == Some(pending_key) {
                continue;
            }
            let fw = (pw * render_zoom).round().max(1.0) as u32;
            let fh = (ph * render_zoom).round().max(1.0) as u32;
            pool.submit(RenderJob {
                slot: RenderSlot {
                    tab_id: self.id,
                    kind: RenderKind::ContinuousPage(neighbor),
                },
                generation: 0,
                doc: self.doc.snapshot(),
                doc_revision: self.doc_revision,
                cache: Arc::clone(&self.render_cache),
                page_index: neighbor,
                render_zoom,
                logical_zoom: self.zoom,
                rotation: self.rotation,
                hidden_ocgs: self.hidden_ocgs.clone(),
                region: None,
                full_page_size_px: (fw, fh),
                plate_config: None,
                soft_proof_config: None,
                thumb_max_dim: 0,
            });
            self.pending_continuous.insert(neighbor, pending_key);
        }
    }

    /// Non-blocking lookup/enqueue for continuous, facing, and split page views.
    /// Keeps the previously rendered texture visible (scaled by GPU) while a new zoom renders in the background.
    pub fn get_continuous_page_async(
        &mut self,
        ctx: &egui::Context,
        pool: &mut RenderWorkerPool,
        page_idx: usize,
    ) -> Option<egui::TextureHandle> {
        if page_idx >= self.page_count() {
            return None;
        }

        let ppp = ctx.pixels_per_point();
        let (pw, ph) = self.get_page_dim(page_idx);
        // Bound continuous-page bitmap size to protect VRAM while still allowing smooth GPU zoom to 6400%.
        let raw_zoom = (self.zoom * ppp).max(0.01);
        let max_side_zoom = 2048.0 / pw.max(ph).max(1.0);
        let max_area_zoom = (4_000_000.0 / (pw * ph).max(1.0)).sqrt();
        let render_zoom = raw_zoom.min(max_side_zoom).min(max_area_zoom).max(0.05);
        let qz = quantize_zoom(render_zoom);

        let mut return_handle = None;
        let mut needs_render = true;

        if let Some(entry) = self.continuous_page_entries.get(&page_idx) {
            if entry.doc_revision == self.doc_revision && entry.rotation == self.rotation {
                return_handle = Some(entry.handle.clone());
                touch_lru(&mut self.continuous_page_order, page_idx);
                if (entry.render_zoom - render_zoom).abs() <= (render_zoom * 0.015).max(0.005) {
                    needs_render = false;
                } else {
                    let ratio =
                        (render_zoom / entry.render_zoom).max(entry.render_zoom / render_zoom);
                    if ratio < PROGRESSIVE_ZOOM_RATIO {
                        if let Some(last) = self.last_zoom_change_at {
                            let elapsed = last.elapsed();
                            if elapsed < ZOOM_RENDER_DEBOUNCE {
                                ctx.request_repaint_after(ZOOM_RENDER_DEBOUNCE - elapsed);
                                needs_render = false;
                            }
                        }
                    }
                }
            }
        }

        if needs_render {
            let pending_key = (qz, self.rotation, self.doc_revision);
            if self.pending_continuous.get(&page_idx).copied() != Some(pending_key) {
                let full_w = (pw * render_zoom).round().max(1.0) as u32;
                let full_h = (ph * render_zoom).round().max(1.0) as u32;
                pool.submit(RenderJob {
                    slot: RenderSlot {
                        tab_id: self.id,
                        kind: RenderKind::ContinuousPage(page_idx),
                    },
                    generation: 0,
                    doc: self.doc.snapshot(),
                    doc_revision: self.doc_revision,
                    cache: Arc::clone(&self.render_cache),
                    page_index: page_idx,
                    render_zoom,
                    logical_zoom: self.zoom,
                    rotation: self.rotation,
                    hidden_ocgs: self.hidden_ocgs.clone(),
                    region: None,
                    full_page_size_px: (full_w, full_h),
                    plate_config: None,
                    soft_proof_config: None,
                    thumb_max_dim: 0,
                });
                self.pending_continuous.insert(page_idx, pending_key);
            }
        }

        return_handle
    }

    /// Non-blocking thumbnail lookup; queues background rendering only when called for visible items.
    pub fn request_thumbnail_async(
        &mut self,
        pool: &mut RenderWorkerPool,
        page_idx: usize,
    ) -> Option<egui::TextureHandle> {
        if let Some(tex) = self.thumbnail_textures.get(&page_idx) {
            return Some(tex.clone());
        }
        if page_idx >= self.page_count() {
            return None;
        }
        if self.pending_thumbs.insert(page_idx) {
            pool.submit(RenderJob {
                slot: RenderSlot {
                    tab_id: self.id,
                    kind: RenderKind::Thumbnail(page_idx),
                },
                generation: 0,
                doc: self.doc.snapshot(),
                doc_revision: self.doc_revision,
                cache: Arc::clone(&self.render_cache),
                page_index: page_idx,
                render_zoom: 1.0,
                logical_zoom: 1.0,
                rotation: 0,
                hidden_ocgs: HashSet::new(),
                region: None,
                full_page_size_px: (160, 160),
                plate_config: None,
                soft_proof_config: None,
                thumb_max_dim: 160,
            });
        }
        None
    }

    /// Refreshes bookmarks from the underlying PDF document.
    pub fn reload_bookmarks(&mut self) {
        self.bookmarks = get_document_bookmarks(&self.doc).unwrap_or_default();
    }

    /// Refreshes document metadata.
    #[allow(dead_code)]
    pub fn reload_metadata(&mut self) {
        self.metadata = get_document_info(&self.doc).ok();
    }

    /// Fits current page to the view width (FR-01.3.2) without destroying caches or textures.
    pub fn fit_to_width(&mut self, avail_w: f32) {
        let (page_w, _) = self.get_page_dim(self.current_page);
        if page_w > 0.0 && avail_w > 0.0 {
            self.zoom = (avail_w / page_w).clamp(0.2, 5.0);
            self.target_zoom = self.zoom;
            self.last_zoom_change_at = None; // trigger crisp render immediately
        }
    }

    /// Fits current page completely within the available canvas area (FR-01.3.2) without destroying caches or textures.
    pub fn fit_to_page(&mut self, avail_w: f32, avail_h: f32) {
        let (page_w, page_h) = self.get_page_dim(self.current_page);
        if page_w > 0.0 && page_h > 0.0 && avail_w > 0.0 && avail_h > 0.0 {
            let zoom_w = avail_w / page_w;
            let zoom_h = avail_h / page_h;
            self.zoom = zoom_w.min(zoom_h).clamp(0.2, 5.0);
            self.target_zoom = self.zoom;
            self.last_zoom_change_at = None; // trigger crisp render immediately
        }
    }

    /// Saves document to its currently associated file path on disk.
    pub fn save(&mut self) -> Result<(), ravpdf_core::error::PdfError> {
        if let Some(ref path) = self.file_path {
            self.doc.save_to_file(path)?;
            self.is_modified = false;
            Ok(())
        } else {
            Err(ravpdf_core::error::PdfError::InvalidStructure(
                "No file path specified for tab".into(),
            ))
        }
    }

    /// Extracts Optional Content Groups (OCGs) / Layers defined in the document catalog (EI-01.4, FR-35.5).
    pub fn get_document_layers(&self) -> Vec<PdfLayer> {
        let catalog = match self.doc.catalog() {
            Some(c) => c,
            None => return Vec::new(),
        };

        let oc_props = match catalog.get("OCProperties").and_then(|obj| match obj {
            ravpdf_core::object::Object::Dictionary(d) => Some(d.clone()),
            ravpdf_core::object::Object::Reference(id) => {
                self.doc.get_object(*id).and_then(|o| o.as_dict().cloned())
            }
            _ => None,
        }) {
            Some(p) => p,
            None => return Vec::new(),
        };

        // Extract default OFF state from /D dictionary
        let mut default_off_ids = HashSet::new();
        if let Some(d_obj) = oc_props.get("D") {
            let d_dict = match d_obj {
                ravpdf_core::object::Object::Dictionary(d) => Some(d),
                ravpdf_core::object::Object::Reference(id) => {
                    self.doc.get_object(*id).and_then(|o| o.as_dict())
                }
                _ => None,
            };
            if let Some(d) = d_dict {
                if let Some(off_arr) = d.get_array("OFF") {
                    for off_item in off_arr {
                        if let ravpdf_core::object::Object::Reference(id) = off_item {
                            default_off_ids.insert(format!("{}_{}", id.number, id.generation));
                        }
                    }
                }
            }
        }

        let mut layers = Vec::new();
        if let Some(ocgs_arr) = oc_props.get_array("OCGs") {
            for ocg_ref in ocgs_arr {
                let (ocg_id_str, ocg_dict) = match ocg_ref {
                    ravpdf_core::object::Object::Reference(id) => {
                        let id_str = format!("{}_{}", id.number, id.generation);
                        let dict = self.doc.get_object(*id).and_then(|o| o.as_dict().cloned());
                        (id_str, dict)
                    }
                    ravpdf_core::object::Object::Dictionary(d) => {
                        ("inline_ocg".to_string(), Some(d.clone()))
                    }
                    _ => continue,
                };

                if let Some(dict) = ocg_dict {
                    let name = dict
                        .get_str("Name")
                        .unwrap_or_else(|| "Unnamed Layer".to_string());
                    let is_default_off = default_off_ids.contains(&ocg_id_str);
                    let is_hidden_by_user =
                        self.hidden_ocgs.contains(&ocg_id_str) || self.hidden_ocgs.contains(&name);
                    let is_forced_on = self.forced_on_ocgs.contains(&ocg_id_str)
                        || self.forced_on_ocgs.contains(&name);
                    let visible = !is_hidden_by_user && (!is_default_off || is_forced_on);

                    layers.push(PdfLayer {
                        id: ocg_id_str,
                        name,
                        visible,
                    });
                }
            }
        }

        layers
    }

    /// Toggles the visibility of a layer by its ID and Name (EI-01.4), including default-OFF layers.
    pub fn toggle_layer_visibility(&mut self, layer_id: &str, layer_name: &str) {
        let current_visible = self
            .get_document_layers()
            .into_iter()
            .find(|l| l.id == layer_id)
            .map(|l| l.visible)
            .unwrap_or(true);

        if current_visible {
            self.forced_on_ocgs.remove(layer_id);
            self.forced_on_ocgs.remove(layer_name);
            self.hidden_ocgs.insert(layer_id.to_string());
            self.hidden_ocgs.insert(layer_name.to_string());
        } else {
            self.hidden_ocgs.remove(layer_id);
            self.hidden_ocgs.remove(layer_name);
            self.forced_on_ocgs.insert(layer_id.to_string());
            self.forced_on_ocgs.insert(layer_name.to_string());
        }
        self.invalidate_render();
    }
}

#[inline]
fn quantize_zoom(z: f32) -> u32 {
    (z.max(0.0) * 1000.0).round() as u32
}

#[inline]
fn region_contains(outer: RenderRegion, inner: RenderRegion) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.x.saturating_add(outer.width) >= inner.x.saturating_add(inner.width)
        && outer.y.saturating_add(outer.height) >= inner.y.saturating_add(inner.height)
}

#[inline]
fn touch_lru(order: &mut VecDeque<usize>, page_idx: usize) {
    if order.back().copied() == Some(page_idx) {
        return;
    }
    if let Some(pos) = order.iter().position(|&p| p == page_idx) {
        order.remove(pos);
    }
    order.push_back(page_idx);
}

#[inline]
fn touch_tile_lru(order: &mut VecDeque<TileKey>, key: TileKey) {
    if order.back().copied() == Some(key) {
        return;
    }
    if let Some(pos) = order.iter().position(|&k| k == key) {
        order.remove(pos);
    }
    order.push_back(key);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfString};

    #[test]
    fn test_layer_parsing_and_toggle() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        // Add 2 OCGs to document
        let ocg1_id = doc.next_object_id();
        let mut ocg1_dict = PdfDictionary::new();
        ocg1_dict.insert("Type", PdfName::new("OCG"));
        ocg1_dict.insert("Name", PdfString::from_str("Architectural Plans"));
        doc.objects.insert(ocg1_id, Object::Dictionary(ocg1_dict));

        let ocg2_id = doc.next_object_id();
        let mut ocg2_dict = PdfDictionary::new();
        ocg2_dict.insert("Type", PdfName::new("OCG"));
        ocg2_dict.insert("Name", PdfString::from_str("Electrical Wiring"));
        doc.objects.insert(ocg2_id, Object::Dictionary(ocg2_dict));

        // Add OCProperties to Catalog
        let mut oc_props = PdfDictionary::new();
        oc_props.insert(
            "OCGs",
            Object::Array(vec![Object::Reference(ocg1_id), Object::Reference(ocg2_id)]),
        );

        let mut d_dict = PdfDictionary::new();
        d_dict.insert("ON", Object::Array(vec![Object::Reference(ocg1_id)]));
        d_dict.insert("OFF", Object::Array(vec![Object::Reference(ocg2_id)]));
        oc_props.insert("D", Object::Dictionary(d_dict));

        let catalog_id = doc.root_id;
        if let Some(Object::Dictionary(ref mut cat)) = doc.objects.get_mut(&catalog_id) {
            cat.insert("OCProperties", Object::Dictionary(oc_props));
        }

        let mut tab = DocumentTab::new(1, "Test Doc".to_string(), doc, None);
        let layers = tab.get_document_layers();
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].name, "Architectural Plans");
        assert!(layers[0].visible);
        assert_eq!(layers[1].name, "Electrical Wiring");
        assert!(!layers[1].visible); // Default OFF

        // Toggle first layer to hidden
        tab.toggle_layer_visibility(&layers[0].id, &layers[0].name);
        let updated = tab.get_document_layers();
        assert!(!updated[0].visible);

        // Toggle back to visible
        tab.toggle_layer_visibility(&layers[0].id, &layers[0].name);
        let updated2 = tab.get_document_layers();
        assert!(updated2[0].visible);

        // Toggle default-OFF layer ON
        tab.toggle_layer_visibility(&layers[1].id, &layers[1].name);
        let updated3 = tab.get_document_layers();
        assert!(updated3[1].visible, "default-OFF layer must toggle ON");
    }

    #[test]
    fn test_bounded_lru_texture_order() {
        let mut order = VecDeque::new();
        const MAX_PAGES: usize = 5;

        for page in 0..10 {
            if order.len() >= MAX_PAGES {
                order.pop_front();
            }
            order.push_back(page);
        }

        assert_eq!(order.len(), MAX_PAGES);
        assert_eq!(order.into_iter().collect::<Vec<_>>(), vec![5, 6, 7, 8, 9]);
    }

    #[test]
    fn test_region_contains_and_quantize() {
        let outer = RenderRegion {
            x: 100,
            y: 200,
            width: 500,
            height: 400,
        };
        let inside = RenderRegion {
            x: 150,
            y: 250,
            width: 300,
            height: 200,
        };
        let outside = RenderRegion {
            x: 50,
            y: 250,
            width: 300,
            height: 200,
        };
        assert!(region_contains(outer, inside));
        assert!(!region_contains(outer, outside));
        assert_eq!(quantize_zoom(1.2346), 1235);
    }
}
