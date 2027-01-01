//! Multi-threaded background PDF rasterization worker pool (NFR-01.3, NFR-01.4, NFR-01.6).
//!
//! Coalesces rapid zoom/scroll requests per [`RenderSlot`], prioritizes visible active
//! content over continuous prefetch and sidebar thumbnails, and converts `tiny_skia::Pixmap`
//! premultiplied RGBA buffers directly into `egui::ColorImage` off the UI thread.

use eframe::egui::{self, Color32};
use ravpdf_core::document::PdfDocument;
use ravpdf_render::{
    render_page_region, render_thumbnail_with_cache, Color, RenderCache, RenderOptions,
    RenderRegion,
};
use ravpdf_tools::{
    apply_plate_separations, apply_soft_proof, PlateSeparationConfig, SeparationAnalysis,
    SoftProofConfig,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

/// Identifies a logical texture target inside a document tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderKind {
    /// Active single-page full or viewport-clipped region texture (highest priority).
    MainPage,
    /// High-zoom 512x512 tile texture for instant O(1) panning (highest priority).
    Tile {
        page_index: usize,
        tx: u32,
        ty: u32,
        scale_q: u32,
    },
    /// Moderate-resolution full-page fallback texture shown beneath high-zoom tiles/regions.
    BasePage,
    /// Continuous / facing / split-view page texture or single-page adjacent prefetch (normal priority).
    ContinuousPage(usize),
    /// Sidebar / organize-pages thumbnail (lowest priority).
    Thumbnail(usize),
}

impl RenderKind {
    fn priority_bucket(self) -> u8 {
        match self {
            RenderKind::MainPage | RenderKind::Tile { .. } => 0,
            RenderKind::BasePage => 1,
            RenderKind::ContinuousPage(_) => 2,
            RenderKind::Thumbnail(_) => 3,
        }
    }
}

/// Unique coalescing key for pending background render jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderSlot {
    pub tab_id: usize,
    pub kind: RenderKind,
}

/// Specification of a single asynchronous render job.
pub struct RenderJob {
    pub slot: RenderSlot,
    pub generation: u64,
    pub doc: Arc<PdfDocument>,
    pub doc_revision: u64,
    pub cache: Arc<RenderCache>,
    pub page_index: usize,
    /// Effective render scale (`logical_zoom * pixels_per_point`).
    pub render_zoom: f32,
    /// Logical UI zoom (`tab.zoom`).
    pub logical_zoom: f32,
    pub rotation: i64,
    pub hidden_ocgs: HashSet<String>,
    pub region: Option<RenderRegion>,
    pub full_page_size_px: (u32, u32),
    pub plate_config: Option<PlateSeparationConfig>,
    pub soft_proof_config: Option<SoftProofConfig>,
    pub thumb_max_dim: u32,
}

/// Completed raster image ready to upload on the UI thread with minimal work.
pub struct RenderResult {
    pub slot: RenderSlot,
    pub generation: u64,
    pub doc_revision: u64,
    pub page_index: usize,
    pub render_zoom: f32,
    pub logical_zoom: f32,
    pub rotation: i64,
    pub region: Option<RenderRegion>,
    pub full_page_size_px: (u32, u32),
    pub plate_config: Option<PlateSeparationConfig>,
    pub soft_proof_config: Option<SoftProofConfig>,
    pub color_image: egui::ColorImage,
    pub separation_analysis: Option<SeparationAnalysis>,
}

const MAX_TILE_QUEUE: usize = 48;
const MAX_CONTINUOUS_QUEUE: usize = 24;
const MAX_THUMBNAIL_QUEUE: usize = 32;

#[derive(Default)]
struct QueueState {
    /// Latest assigned generation per slot (used to cancel stale jobs before/after raster).
    latest_gen: HashMap<RenderSlot, u64>,
    /// Coalesced job map holding only the newest pending job per slot.
    pending: HashMap<RenderSlot, RenderJob>,
    /// Four LIFO queues ordered by priority: Main, Base, Continuous, Thumbnail.
    order: [VecDeque<RenderSlot>; 4],
    egui_ctx: Option<egui::Context>,
    shutdown: bool,
}

impl QueueState {
    fn pop_next(&mut self) -> Option<RenderJob> {
        for q in &mut self.order {
            while let Some(slot) = q.pop_back() {
                if let Some(job) = self.pending.remove(&slot) {
                    return Some(job);
                }
            }
        }
        None
    }

    fn is_current(&self, slot: RenderSlot, generation: u64) -> bool {
        self.latest_gen.get(&slot).copied() == Some(generation)
    }

    fn enqueue(&mut self, job: RenderJob) {
        let slot = job.slot;
        self.latest_gen.insert(slot, job.generation);
        let bucket = slot.kind.priority_bucket() as usize;

        // Bound background queue growth so fast scrolling/zooming never builds stale work.
        if bucket == 0 && self.order[0].len() >= MAX_TILE_QUEUE {
            if let Some(evicted) = self.order[0].pop_front() {
                self.pending.remove(&evicted);
            }
        } else if bucket == 2 && self.order[2].len() >= MAX_CONTINUOUS_QUEUE {
            if let Some(evicted) = self.order[2].pop_front() {
                self.pending.remove(&evicted);
            }
        } else if bucket == 3 && self.order[3].len() >= MAX_THUMBNAIL_QUEUE {
            if let Some(evicted) = self.order[3].pop_front() {
                self.pending.remove(&evicted);
            }
        }

        let is_new = self.pending.insert(slot, job).is_none();
        if !is_new {
            // Move existing slot to the back so newest requests run first.
            if let Some(pos) = self.order[bucket].iter().position(|&s| s == slot) {
                self.order[bucket].remove(pos);
            }
        }
        self.order[bucket].push_back(slot);
    }
}

/// Shared background renderer owned by `RavPdfApp`.
pub struct RenderWorkerPool {
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    result_rx: Receiver<RenderResult>,
    workers: Vec<thread::JoinHandle<()>>,
    next_gen: u64,
}

impl RenderWorkerPool {
    pub fn new() -> Self {
        let (result_tx, result_rx) = mpsc::channel();
        let shared = Arc::new((Mutex::new(QueueState::default()), Condvar::new()));

        let worker_count = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .saturating_sub(1)
            .clamp(1, 4);

        let mut workers = Vec::with_capacity(worker_count);
        for idx in 0..worker_count {
            let shared_clone = Arc::clone(&shared);
            let tx = result_tx.clone();
            if let Ok(handle) = thread::Builder::new()
                .name(format!("ravpdf-render-{}", idx))
                .spawn(move || worker_loop(shared_clone, tx))
            {
                workers.push(handle);
            }
        }

        Self {
            shared,
            result_rx,
            workers,
            next_gen: 1,
        }
    }

    /// Registers the egui context so finished renders immediately wake the UI loop.
    pub fn set_context(&self, ctx: &egui::Context) {
        if let Ok(mut guard) = self.shared.0.lock() {
            if guard.egui_ctx.is_none() {
                guard.egui_ctx = Some(ctx.clone());
            }
        }
    }

    /// Enqueues a render job (coalescing any older pending job for the same slot)
    /// and returns its monotonic generation ID.
    pub fn submit(&mut self, mut job: RenderJob) -> u64 {
        let gen = self.next_gen;
        self.next_gen = self.next_gen.wrapping_add(1).max(1);
        job.generation = gen;

        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.enqueue(job);
            cvar.notify_one();
        }
        gen
    }

    /// Removes pending jobs belonging to a closed tab or invalidated document revision.
    pub fn cancel_tab(&self, tab_id: usize) {
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.pending.retain(|slot, _| slot.tab_id != tab_id);
            state.latest_gen.retain(|slot, _| slot.tab_id != tab_id);
            for q in &mut state.order {
                q.retain(|slot| slot.tab_id != tab_id);
            }
        }
    }

    /// Cancels any pending job for a specific slot (e.g. when user zooms back to an already-cached scale).
    pub fn cancel_slot(&self, slot: RenderSlot) {
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.pending.remove(&slot);
            state.latest_gen.remove(&slot);
            let bucket = slot.kind.priority_bucket() as usize;
            state.order[bucket].retain(|&s| s != slot);
        }
    }

    /// Cancels queued tile jobs for a tab when zooming away or changing pages.
    pub fn cancel_tab_tiles(&self, tab_id: usize) {
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.pending.retain(|slot, _| {
                !(slot.tab_id == tab_id && matches!(slot.kind, RenderKind::Tile { .. }))
            });
            state.latest_gen.retain(|slot, _| {
                !(slot.tab_id == tab_id && matches!(slot.kind, RenderKind::Tile { .. }))
            });
            state.order[0].retain(|slot| {
                !(slot.tab_id == tab_id && matches!(slot.kind, RenderKind::Tile { .. }))
            });
        }
    }

    /// Cancels queued continuous jobs for a tab when leaving continuous view modes.
    pub fn cancel_tab_continuous(&self, tab_id: usize) {
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.pending.retain(|slot, _| {
                !(slot.tab_id == tab_id && matches!(slot.kind, RenderKind::ContinuousPage(_)))
            });
            state.latest_gen.retain(|slot, _| {
                !(slot.tab_id == tab_id && matches!(slot.kind, RenderKind::ContinuousPage(_)))
            });
            state.order[2].retain(|slot| slot.tab_id != tab_id);
        }
    }

    /// Non-blocking drain of all completed textures ready for GPU upload.
    pub fn drain_results(&self) -> Vec<RenderResult> {
        let mut results = Vec::new();
        while let Ok(res) = self.result_rx.try_recv() {
            results.push(res);
        }
        results
    }
}

impl Default for RenderWorkerPool {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RenderWorkerPool {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            state.pending.clear();
            cvar.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(shared: Arc<(Mutex<QueueState>, Condvar)>, tx: Sender<RenderResult>) {
    let (lock, cvar) = &*shared;
    loop {
        let (job, egui_ctx) = {
            let mut state = match lock.lock() {
                Ok(s) => s,
                Err(_) => return,
            };
            let next_job = loop {
                if state.shutdown {
                    return;
                }
                if let Some(j) = state.pop_next() {
                    break j;
                }
                state = match cvar.wait(state) {
                    Ok(s) => s,
                    Err(_) => return,
                };
            };
            (next_job, state.egui_ctx.clone())
        };

        // Execute rasterization without holding the queue lock.
        let render_outcome = match job.slot.kind {
            RenderKind::Thumbnail(_) => render_thumbnail_with_cache(
                &job.doc,
                job.page_index,
                job.thumb_max_dim.max(64),
                Some(&job.cache),
            ),
            RenderKind::MainPage
            | RenderKind::Tile { .. }
            | RenderKind::BasePage
            | RenderKind::ContinuousPage(_) => {
                let options = RenderOptions {
                    zoom: job.render_zoom,
                    rotation: job.rotation,
                    background_color: Color::WHITE,
                    hidden_ocgs: job.hidden_ocgs.clone(),
                };
                render_page_region(
                    &job.doc,
                    job.page_index,
                    &options,
                    job.region,
                    Some(&job.cache),
                )
            }
        };

        let Ok(pixmap) = render_outcome else {
            continue;
        };

        // Drop stale renders before paying for post-processing or ColorImage conversion.
        let still_current = lock
            .lock()
            .map(|s| s.is_current(job.slot, job.generation))
            .unwrap_or(false);
        if !still_current {
            continue;
        }

        let width = pixmap.width() as usize;
        let height = pixmap.height() as usize;

        let (color_image, separation_analysis) =
            if job.plate_config.is_some() || job.soft_proof_config.is_some() {
                let (mut processed, ana) = if let Some(ref cfg) = job.plate_config {
                    let (data, a) = apply_plate_separations(
                        pixmap.data(),
                        pixmap.width(),
                        pixmap.height(),
                        cfg,
                    );
                    (data, Some(a))
                } else {
                    (pixmap.data().to_vec(), None)
                };
                if let Some(ref sp_cfg) = job.soft_proof_config {
                    processed =
                        apply_soft_proof(&processed, width as u32, height as u32, sp_cfg);
                }
                (rgba_bytes_to_color_image(width, height, &processed), ana)
            } else {
                // Zero intermediate clone: read directly from tiny-skia premultiplied RGBA8 buffer.
                (rgba_bytes_to_color_image(width, height, pixmap.data()), None)
            };

        let result = RenderResult {
            slot: job.slot,
            generation: job.generation,
            doc_revision: job.doc_revision,
            page_index: job.page_index,
            render_zoom: job.render_zoom,
            logical_zoom: job.logical_zoom,
            rotation: job.rotation,
            region: job.region,
            full_page_size_px: job.full_page_size_px,
            plate_config: job.plate_config,
            soft_proof_config: job.soft_proof_config,
            color_image,
            separation_analysis,
        };

        if tx.send(result).is_err() {
            return;
        }
        if let Some(ctx) = egui_ctx {
            ctx.request_repaint();
        }
    }
}

/// Converts premultiplied RGBA8 bytes (from `tiny_skia::Pixmap`) directly to `egui::ColorImage`.
#[inline]
pub fn rgba_bytes_to_color_image(width: usize, height: usize, data: &[u8]) -> egui::ColorImage {
    let pixels: Vec<Color32> = data
        .chunks_exact(4)
        .map(|rgba| Color32::from_rgba_premultiplied(rgba[0], rgba[1], rgba[2], rgba[3]))
        .collect();
    egui::ColorImage {
        size: [width, height],
        pixels,
    }
}
