//! Non-blocking background job runner for long-running document operations
//! (full-text search, folder search, index building, OCR, and batch actions) (EI-01.8, NFR-01.9).

use eframe::egui;
use ravpdf_core::document::PdfDocument;
use ravpdf_tools::{
    build_folder_index, execute_batch, perform_ocr_document, search_document_with_options,
    search_folder, BatchJob, BatchResult, FolderSearchMatch, OcrConfig, OcrDocumentResult,
    SearchMatch,
};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

/// Result emitted by a completed background tool job.
pub enum BackgroundJobResult {
    Search {
        tab_id: usize,
        job_id: u64,
        result: Result<Vec<SearchMatch>, String>,
    },
    FolderSearch {
        result: Result<Vec<FolderSearchMatch>, String>,
    },
    BuildIndex {
        dest: PathBuf,
        result: Result<(usize, usize), String>,
    },
    Ocr {
        tab_id: usize,
        base_doc_revision: u64,
        result: Result<(PdfDocument, OcrDocumentResult), String>,
    },
    Batch {
        result: BatchResult,
    },
}

/// Manages background tool threads and non-blocking result collection.
pub struct BackgroundJobManager {
    tx: Sender<BackgroundJobResult>,
    rx: Receiver<BackgroundJobResult>,
    next_id: u64,
    pub active_label: Option<String>,
    pub active_count: usize,
    pub latest_search_job_id: u64,
}

impl Default for BackgroundJobManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundJobManager {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            next_id: 1,
            active_label: None,
            active_count: 0,
            latest_search_job_id: 0,
        }
    }

    fn alloc_id(&mut self, label: impl Into<String>) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.active_count += 1;
        self.active_label = Some(label.into());
        id
    }

    pub fn drain(&mut self) -> Vec<BackgroundJobResult> {
        let mut out = Vec::new();
        while let Ok(res) = self.rx.try_recv() {
            self.active_count = self.active_count.saturating_sub(1);
            if self.active_count == 0 {
                self.active_label = None;
            }
            out.push(res);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_search(
        &mut self,
        ctx: &egui::Context,
        tab_id: usize,
        doc: Arc<PdfDocument>,
        pattern: String,
        is_regex: bool,
        case_sensitive: bool,
        whole_word: bool,
    ) {
        let job_id = self.alloc_id("Searching document...");
        self.latest_search_job_id = job_id;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("ravpdf-search".into())
            .spawn(move || {
                let result = search_document_with_options(
                    &doc,
                    &pattern,
                    is_regex,
                    case_sensitive,
                    whole_word,
                )
                .map_err(|e| e.to_string());
                let _ = tx.send(BackgroundJobResult::Search {
                    tab_id,
                    job_id,
                    result,
                });
                ctx.request_repaint();
            })
            .ok();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_folder_search(
        &mut self,
        ctx: &egui::Context,
        folder: PathBuf,
        recursive: bool,
        pattern: String,
        is_regex: bool,
        case_sensitive: bool,
        whole_word: bool,
    ) {
        let _job_id = self.alloc_id("Searching folder...");
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("ravpdf-folder-search".into())
            .spawn(move || {
                let result = search_folder(
                    &folder,
                    recursive,
                    &pattern,
                    is_regex,
                    case_sensitive,
                    whole_word,
                )
                .map_err(|e| e.to_string());
                let _ = tx.send(BackgroundJobResult::FolderSearch { result });
                ctx.request_repaint();
            })
            .ok();
    }

    pub fn spawn_build_index(
        &mut self,
        ctx: &egui::Context,
        folder: PathBuf,
        recursive: bool,
        dest: PathBuf,
    ) {
        let _job_id = self.alloc_id("Building search index...");
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("ravpdf-build-index".into())
            .spawn(move || {
                let result = build_folder_index(&folder, recursive)
                    .and_then(|idx| {
                        let json = idx.to_json()?;
                        std::fs::write(&dest, json)?;
                        Ok((idx.documents.len(), idx.postings.len()))
                    })
                    .map_err(|e| e.to_string());
                let _ = tx.send(BackgroundJobResult::BuildIndex { dest, result });
                ctx.request_repaint();
            })
            .ok();
    }

    pub fn spawn_ocr(
        &mut self,
        ctx: &egui::Context,
        tab_id: usize,
        base_doc_revision: u64,
        doc: Arc<PdfDocument>,
        config: OcrConfig,
        page_range: Option<Vec<usize>>,
    ) {
        let _job_id = self.alloc_id("Running OCR...");
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("ravpdf-ocr".into())
            .spawn(move || {
                let mut owned_doc = (*doc).clone();
                let result =
                    perform_ocr_document(&mut owned_doc, &config, page_range.as_deref())
                        .map(|res| (owned_doc, res))
                        .map_err(|e| e.to_string());
                let _ = tx.send(BackgroundJobResult::Ocr {
                    tab_id,
                    base_doc_revision,
                    result,
                });
                ctx.request_repaint();
            })
            .ok();
    }

    pub fn spawn_batch(&mut self, ctx: &egui::Context, job: BatchJob) {
        let _job_id = self.alloc_id("Running batch action...");
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("ravpdf-batch".into())
            .spawn(move || {
                let result = execute_batch(&job);
                let _ = tx.send(BackgroundJobResult::Batch { result });
                ctx.request_repaint();
            })
            .ok();
    }
}
