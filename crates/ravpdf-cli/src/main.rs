//! RavPDF Command-Line Interface (CLI).
//!
//! Traceability: FR-37.1 - FR-37.6 (Complete CLI command suite).

use anyhow::{anyhow, Result};
use clap::{Parser as ClapParser, Subcommand};
use ravpdf_annot::{
    add_annotation_to_page, add_callout_annotation, add_ink_annotation, add_shape_annotation,
    add_stamp_annotation, add_typewriter_annotation, erase_ink_strokes, Annotation, AnnotationType,
    BorderEffect, BorderStyle, CalloutConfig, InkAnnotationConfig, LineEndingStyle,
    ShapeAnnotationConfig, ShapeType, StampConfig, StandardStamp, TypewriterConfig,
};
use ravpdf_core::destinations::{
    add_named_destination, get_named_destinations, remove_named_destination, DestinationView,
};
use ravpdf_core::document::PdfDocument;
use ravpdf_crypto::{
    apply_rc4_legacy, decrypt_document, derive_object_key_rc4, encrypt_document_with_algorithm,
    ltv_client, sign_pdf_document_advanced, DigitalId, DocMdpPermission, EncryptionAlgorithm,
    Permissions, SigningOptions,
};
use ravpdf_edit::{
    create_pdf_from_images, create_pdf_from_markdown, create_pdf_from_text, crop_page_image,
    delete_page_image, extract_all_images_to_dir, extract_page_images, extract_page_text_spans,
    get_page_boxes, insert_pages_from_document, merge_documents, reorder_page_image, replace_page,
    replace_page_image_from_file, replace_text_span_in_page, rotate_page, set_page_box,
    set_page_image_opacity, split_document, split_document_by_bookmarks, split_document_by_size,
    split_document_into_single_pages, transform_page_image, ImagePdfOptions, ImageTransformOptions,
    MarkdownPdfOptions, PageBoxType, TextPdfOptions, ZOrderAction,
};
use ravpdf_forms::{
    apply_auto_detected_fields, apply_page_tab_order, auto_detect_form_fields, export_form_data,
    flatten_form, import_form_data, FormDataFormat, TabOrder,
};
use ravpdf_render::{pixmap_to_png, render_page, Color, RenderOptions};
use ravpdf_tools::{
    add_3d_annotation, add_measurement_line_annotation, add_printer_marks,
    add_rich_media_annotation, apply_bates_numbering_with_options, apply_image_watermark,
    apply_text_watermark_with_options, audit_accessibility, batch_scan_to_pdf, build_folder_index,
    calculate_distance, compare_documents, convert_document_colors, convert_to_pdfa_and_pdfua,
    convert_to_standard, create_pdf_from_rtf, create_portfolio, embed_output_intent,
    execute_all_field_calculations, execute_batch_cancellable, execute_preflight_fixup,
    execute_script, export_comments_to_csv, export_page_to_image, export_to_csv_table,
    export_to_html, export_to_rtf, extract_3d_stream, extract_all_text, extract_portfolio_item,
    extract_rich_media_content, filter_comments, flatten_document_transparency,
    generate_comparison_pdf_report, generate_postscript, get_3d_annotations, get_comment_threads,
    get_document_comments, get_document_info, get_document_inks, get_document_javascript,
    get_output_intents, get_portfolio, get_rich_media_annotations, get_trap_presets,
    optimize_document_to_bytes, perform_ocr_document, redact_pattern, remediate_all_automatic,
    remove_watermarks, run_preflight, search_document_all_sources, search_document_with_options,
    search_folder, search_proximity, set_trap_presets, sort_comments, validate_pdfa_and_pdfua,
    validate_standard_compliance, AccessibilityStatus, ActionSequence, BatchJob, BatesOptions,
    BatesPosition, BookletBinding, CleanUpOptions, CommentFilter, CommentSortKey,
    DiscardObjectsOptions, DiscardUserDataOptions, DownsampleMethod, ExportImageFormat,
    ExportTextEncoding, FullTextIndex, ImageOptimizationOptions, ImageWatermarkOptions,
    JsExecutionContext, LinearUnit, MediaContent, NUpCount, NUpOrder, OcrConfig, OcrOutputMode,
    OptimizationOptions, PageSelection, PluginPermission, PluginRegistry, PortfolioItem,
    PortfolioLayout, PreflightFixup, PreflightProfile, PrintJobConfig, PrintLayoutMode,
    PrinterMarksConfig, RichMediaActivation, RichMediaConfig, RichMediaDeactivation,
    SampleWatermarkPlugin, ScaleRatio, ScannerJobConfig, StandardConversionConfig, StandardFormat,
    StandardIccProfile, TextWatermarkOptions, ThreeDConfig, ThreeDFormat, ThreeDLighting,
    ThreeDRenderMode, ThreeDView, TransparencyFlattenConfig, TrapPreset, WatermarkLayer,
    WatermarkPosition,
};
use std::fs;
use std::path::PathBuf;

#[derive(ClapParser)]
#[command(
    name = "ravpdf",
    version = "1.0",
    about = "RavPDF Command-Line Utility"
)]
struct Cli {
    #[arg(long, global = true, help = "Output results in JSON format")]
    json: bool,

    #[arg(short, long, global = true, help = "Verbose diagnostic logging")]
    verbose: bool,

    #[arg(
        short,
        long,
        global = true,
        help = "Suppress non-error informational output (FR-37.6)"
    )]
    quiet: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    #[command(about = "Display document metadata and structure information")]
    Info {
        #[arg(help = "Path to the input PDF file")]
        input: PathBuf,
    },

    #[command(about = "Merge multiple PDF documents into a single document")]
    Merge {
        #[arg(required = true, help = "Input PDF files to merge in order")]
        inputs: Vec<PathBuf>,

        #[arg(short, long, required = true, help = "Output merged PDF path")]
        output: PathBuf,
    },

    #[command(about = "Split a PDF document into multiple documents (FR-07.4, FR-07.5)")]
    Split {
        #[arg(help = "Input PDF file to split")]
        input: PathBuf,

        #[arg(
            long,
            help = "Page ranges (e.g., '1-3,4-5' 1-based)",
            default_value = "1-1"
        )]
        pages: String,

        #[arg(short, long, required = true, help = "Output directory")]
        output: PathBuf,

        #[arg(long, help = "Split into individual 1-page documents (FR-07.5)")]
        single_pages: bool,

        #[arg(
            long,
            help = "Split by top-level bookmark section boundaries (FR-07.4)"
        )]
        by_bookmarks: bool,

        #[arg(
            long,
            help = "Split document chunks by maximum serialized bytes (FR-07.4)"
        )]
        max_size: Option<usize>,
    },

    #[command(about = "Rotate pages in a PDF document")]
    Rotate {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 90, help = "Angle in degrees (90, 180, 270)")]
        angle: i64,

        #[arg(long, help = "Comma-separated list of 1-based page numbers")]
        pages: Option<String>,
    },

    #[command(about = "Apply a semi-transparent text watermark")]
    Watermark {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value = "DRAFT", help = "Watermark text string")]
        text: String,

        #[arg(
            long,
            help = "Image watermark file path (overrides --text) (FR-18.2.2)"
        )]
        image: Option<PathBuf>,

        #[arg(long, default_value_t = 0.3, help = "Opacity from 0.0 to 1.0")]
        opacity: f32,

        #[arg(long, default_value_t = 45.0, help = "Angle in degrees")]
        angle: f64,

        #[arg(
            long,
            default_value_t = 54.0,
            help = "Font size in points (text watermark)"
        )]
        font_size: f64,

        #[arg(long, default_value_t = 1.0, help = "Scale factor (image watermark)")]
        scale: f64,

        #[arg(
            long,
            default_value = "center",
            help = "Position: center, top-left, top-center, top-right, bottom-left, bottom-center, bottom-right"
        )]
        position: String,

        #[arg(
            long,
            default_value = "front",
            help = "Layer: front or behind (FR-18.2.3)"
        )]
        layer: String,

        #[arg(
            long,
            default_value = "all",
            help = "Pages: all, odd, even, or comma-separated 1-based list/ranges (FR-18.2.4)"
        )]
        pages: String,

        #[arg(long, help = "Show watermark only when printed (FR-18.2.6)")]
        print_only: bool,

        #[arg(long, help = "Show watermark only on screen (FR-18.2.6)")]
        screen_only: bool,

        #[arg(
            long,
            help = "Remove existing watermarks instead of adding (FR-18.2.5)"
        )]
        remove: bool,
    },

    #[command(about = "Apply Bates numbering across pages")]
    Bates {
        #[arg(required = true, help = "Input PDF file(s)")]
        inputs: Vec<PathBuf>,

        #[arg(long, default_value = "DOC", help = "Bates prefix")]
        prefix: String,

        #[arg(long, default_value_t = 1, help = "Starting number")]
        start: u32,

        #[arg(long, default_value_t = 6, help = "Digit count (zero-padded)")]
        digits: usize,

        #[arg(long, default_value = "", help = "Bates suffix")]
        suffix: String,

        #[arg(
            long,
            default_value = "bottom-right",
            help = "Position: top-left, top-center, top-right, bottom-left, bottom-center, bottom-right (FR-18.3.3)"
        )]
        position: String,

        #[arg(long, default_value_t = 10.0, help = "Font size in points")]
        font_size: f64,

        #[arg(
            long,
            default_value = "all",
            help = "Pages: all, odd, even, or comma-separated 1-based list/ranges"
        )]
        pages: String,

        #[arg(
            short,
            long,
            help = "Output PDF file (for single input) or directory (for multiple inputs)"
        )]
        output: Option<PathBuf>,
    },

    #[command(about = "Flatten interactive form fields into static graphics")]
    Flatten {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,
    },

    #[command(about = "Extract plain text from document")]
    ExtractText {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            short,
            long,
            help = "Output text file path (prints to stdout if omitted)"
        )]
        output: Option<PathBuf>,
    },

    #[command(about = "Redact text matching a regular expression")]
    Redact {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, required = true, help = "Regex pattern to redact")]
        pattern: String,

        #[arg(long, default_value = "[REDACTED]", help = "Replacement string")]
        replacement: String,
    },

    #[command(about = "Encrypt a PDF file with password protection")]
    Encrypt {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, required = true, help = "User password")]
        password: String,

        #[arg(long, default_value = "", help = "Owner password (optional)")]
        owner_password: String,

        #[arg(
            long,
            default_value = "aes256",
            help = "Encryption algorithm: aes128, aes256 (FR-14.4, FR-14.5)"
        )]
        algorithm: String,

        #[arg(
            long,
            help = "Comma-separated permissions: print,modify,copy,annotate,forms,accessibility,assemble,print-high,all,none (defaults to all)"
        )]
        permissions: Option<String>,
    },

    #[command(about = "Decrypt a password-protected PDF")]
    Decrypt {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, required = true, help = "Password")]
        password: String,
    },

    #[command(about = "Render a PDF page to a PNG image")]
    Render {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PNG image file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(long, default_value_t = 1.0, help = "Zoom factor")]
        zoom: f32,
    },

    #[command(about = "Export document to HTML, plain text, RTF, CSV, or image (FR-03.2)")]
    Export {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output file path")]
        output: PathBuf,

        #[arg(
            long,
            default_value = "html",
            help = "Export format: docx, xlsx, pptx, ps, html, txt, rtf, csv, png, jpg, tiff, bmp, webp"
        )]
        format: String,

        #[arg(
            long,
            default_value = "utf8",
            help = "Text encoding for txt export: utf8, utf16le, latin1 (FR-03.2.5)"
        )]
        encoding: String,

        #[arg(
            long,
            default_value_t = 1,
            help = "1-based page index for image export"
        )]
        page: usize,

        #[arg(
            long,
            default_value_t = 300.0,
            help = "Resolution DPI for image export"
        )]
        dpi: f32,
    },

    #[command(about = "Audit and remediate PDF/UA and WCAG 2.1 accessibility (FR-21)")]
    Audit {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, help = "Automatically remediate accessibility violations")]
        auto_fix: bool,

        #[arg(short, long, help = "Output path for remediated PDF")]
        output: Option<PathBuf>,
    },

    #[command(about = "Summarize and export review comments as CSV (FR-31.5)")]
    Comments {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, help = "Output CSV file path")]
        output: Option<PathBuf>,

        #[arg(long, help = "Filter by author substring (FR-08.3.4)")]
        author: Option<String>,

        #[arg(long, help = "Filter by review status (FR-08.3.4)")]
        status: Option<String>,

        #[arg(long = "type", help = "Filter by annotation subtype (FR-08.3.4)")]
        annot_type: Option<String>,

        #[arg(long, help = "Sort by: page, date, author, type (FR-08.3.5)")]
        sort: Option<String>,

        #[arg(long, help = "Sort in descending order (FR-08.3.5)")]
        desc: bool,

        #[arg(long, help = "Output recursive reply threads via /IRT (FR-08.3.2)")]
        threads: bool,
    },

    #[command(about = "Measure linear distance between two points on a PDF page (FR-26.1)")]
    Measure {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(long, required = true, help = "Start X coordinate in PDF user points")]
        x1: f64,

        #[arg(long, required = true, help = "Start Y coordinate in PDF user points")]
        y1: f64,

        #[arg(long, required = true, help = "End X coordinate in PDF user points")]
        x2: f64,

        #[arg(long, required = true, help = "End Y coordinate in PDF user points")]
        y2: f64,

        #[arg(
            long,
            default_value = "in",
            help = "Measurement unit: pt, in, cm, mm, ft, m, yd"
        )]
        unit: String,

        #[arg(long, help = "Configurable scale ratio e.g. '1:100' or '1in=10ft'")]
        scale: Option<String>,

        #[arg(
            short,
            long,
            help = "Output path to save PDF with dimension line annotation"
        )]
        output: Option<PathBuf>,
    },

    #[command(about = "Create, list, or extract files from a PDF Portfolio (FR-29.2)")]
    Portfolio {
        #[command(subcommand)]
        action: PortfolioCommands,
    },

    #[command(about = "Optimize, compress, or linearize PDF for fast web view (FR-25, FR-02.8)")]
    Optimize {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(
            long,
            help = "Linearize document for fast web view streaming (FR-02.8)"
        )]
        linearize: bool,

        #[arg(
            long,
            help = "Compress indirect objects into PDF 1.5+ /ObjStm and /XRef streams (FR-25.11)"
        )]
        objstm: bool,

        #[arg(
            long,
            help = "Target DPI for bilinear downsampling of eligible 8-bpc images (FR-25.3)"
        )]
        downsample_dpi: Option<f64>,

        #[arg(long, help = "Discard document structure tags (FR-25.6)")]
        discard_tags: bool,

        #[arg(
            long,
            help = "Discard non-widget/non-link comment annotations (FR-25.7)"
        )]
        discard_comments: bool,

        #[arg(long, help = "Discard form field values (FR-25.7)")]
        discard_form_data: bool,

        #[arg(long, help = "Discard page thumbnails (FR-25.6)")]
        discard_thumbnails: bool,

        #[arg(long, help = "Discard embedded file attachments (FR-25.7)")]
        discard_attachments: bool,

        #[arg(long, help = "Discard private /PieceInfo metadata (FR-25.7)")]
        discard_private_metadata: bool,

        #[arg(
            long,
            help = "Discard external URI/GoToR/Launch link annotations (FR-25.7)"
        )]
        discard_external_links: bool,

        #[arg(long, help = "Consolidate byte-identical duplicate streams (FR-25.8)")]
        consolidate_duplicates: bool,

        #[arg(long, help = "Remove broken bookmark outline destinations (FR-25.8)")]
        remove_invalid_bookmarks: bool,

        #[arg(long, help = "Remove broken internal link annotations (FR-25.8)")]
        remove_invalid_links: bool,

        #[arg(
            long,
            help = "Target PDF version compatibility (1.3-1.7 or 2.0) (FR-25.10)"
        )]
        target_version: Option<String>,
    },

    #[command(about = "Execute sandboxed Acrobat JavaScript or form calculations (FR-12)")]
    Js {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, help = "JavaScript expression or statement to evaluate")]
        eval: Option<String>,

        #[arg(long, help = "Run all AcroForm field calculation scripts")]
        calculate_all: bool,

        #[arg(short, long, help = "Output path to save updated PDF")]
        output: Option<PathBuf>,
    },

    #[command(about = "Enhance, deskew, despeckle, and convert scanned images to PDF (FR-32)")]
    ScanCleanup {
        #[arg(required = true, help = "Input scanned image files (PNG, JPG, TIFF)")]
        inputs: Vec<PathBuf>,

        #[arg(short, long, required = true, help = "Output PDF file path")]
        output: PathBuf,

        #[arg(long, help = "Disable automatic deskew rotation")]
        no_deskew: bool,

        #[arg(long, help = "Disable automatic page boundary cropping")]
        no_crop: bool,

        #[arg(long, help = "Convert to pure black and white via Otsu binarization")]
        binarize: bool,
    },

    #[command(
        about = "Generate PostScript or calculate print imposition (Booklet, N-Up, Poster) (FR-35)"
    )]
    Print {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            short,
            long,
            help = "Output PostScript (.ps) file path (optional when --submit is passed)"
        )]
        output: Option<PathBuf>,

        #[arg(
            long,
            default_value = "all",
            help = "Page range (e.g. 'all', '1-3, 5')"
        )]
        pages: String,

        #[arg(long, help = "Saddle-stitch booklet imposition")]
        booklet: bool,

        #[arg(long, help = "N-up pages per sheet (2, 4, 6, 9, 16)")]
        nup: Option<usize>,

        #[arg(
            long,
            help = "Submit the PDF directly to the host OS print spooler (FR-35.1)"
        )]
        submit: bool,

        #[arg(
            long,
            help = "Target OS printer name (defaults to system default printer)"
        )]
        printer: Option<String>,

        #[arg(long, default_value_t = 1, help = "Number of copies for OS printing")]
        copies: u32,
    },

    #[command(
        about = "List registered plugins or execute a sandboxed WASM plugin module (FR-36.2, FR-36.3)"
    )]
    Plugins {
        #[arg(
            long,
            help = "Optional WebAssembly (.wasm) plugin binary to execute inside wasmi sandbox (FR-36.3)"
        )]
        wasm: Option<PathBuf>,

        #[arg(
            long,
            default_value = "add",
            help = "Exported WASM function name (() -> i32 or (i32, i32) -> i32)"
        )]
        export: String,

        #[arg(
            long,
            help = "Optional comma-separated pair of i32 arguments (e.g. '19,23')"
        )]
        args: Option<String>,

        #[arg(
            long,
            default_value_t = 1_000_000,
            help = "Instruction fuel cap for sandboxed WASM execution (FR-36.6)"
        )]
        max_fuel: u64,

        #[arg(
            long,
            default_value_t = 16,
            help = "Linear memory limit in MiB for sandboxed WASM execution (FR-36.6)"
        )]
        max_memory_mb: usize,
    },

    #[command(
        about = "Manage AcroForm fields, import/export data, autodetect, and tab order (FR-11)"
    )]
    Form {
        #[command(subcommand)]
        action: FormCommands,
    },

    #[command(about = "Embed, inspect, or extract multimedia and rich media annotations (FR-27)")]
    Media {
        #[command(subcommand)]
        action: MediaCommands,
    },

    #[command(about = "Embed, inspect, or extract 3D U3D and PRC models (FR-28)")]
    ThreeD {
        #[command(subcommand)]
        action: ThreeDCommands,
    },

    #[command(about = "Action Wizard batch processing and template recipes (FR-30)")]
    Batch {
        #[command(subcommand)]
        action: BatchCommands,
    },

    #[command(
        about = "Perform Optical Character Recognition (OCR) and generate searchable text layer (FR-16)"
    )]
    Ocr {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output PDF file path with searchable text layer"
        )]
        output: PathBuf,

        #[arg(
            long,
            alias = "language",
            default_value = "eng",
            help = "Recognition language code (e.g. eng, spa, fra, deu) (FR-16.3)"
        )]
        lang: String,

        #[arg(
            long,
            default_value = "searchable-image",
            help = "Output mode: searchable-image, exact, editable (FR-16.4)"
        )]
        mode: String,

        #[arg(
            long,
            default_value_t = 300,
            help = "Processing DPI resolution (72-600) (FR-16.8)"
        )]
        dpi: u32,

        #[arg(long, help = "Disable automatic page orientation correction")]
        no_rotate: bool,

        #[arg(
            long,
            help = "Page range to process (e.g. '1-3, 5' 1-based, default all)"
        )]
        pages: Option<String>,
    },

    #[command(
        about = "Digitally sign a PDF using PKCS#7/CMS detached cryptographic signatures (FR-13.1, FR-13.6)"
    )]
    Sign {
        #[arg(help = "Input PDF file to sign")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output signed PDF file path")]
        output: PathBuf,

        #[arg(long, default_value = "Authorized Signer", help = "Signer full name")]
        signer: String,

        #[arg(long, default_value = "RavPDF Authority", help = "Signer organization")]
        org: String,

        #[arg(
            long,
            default_value = "signer@ravpdf.org",
            help = "Signer email address"
        )]
        email: String,

        #[arg(long, default_value = "Document Approval", help = "Reason for signing")]
        reason: String,

        #[arg(long, default_value = "Headquarters", help = "Location of signing")]
        location: String,

        #[arg(
            long,
            default_value_t = 1,
            help = "1-based page index for visible signature box"
        )]
        page: usize,

        #[arg(long, help = "Render a visible signature box on the specified page")]
        visible: bool,

        #[arg(
            long,
            help = "Author certification signature with DocMDP restrictions (FR-13.3)"
        )]
        certify: bool,

        #[arg(
            long,
            default_value = "no-changes",
            help = "Certification permission: no-changes, form-filling, annotations"
        )]
        permission: String,

        #[arg(
            long,
            help = "Embed Document Security Store (/DSS) for Long-Term Validation (LTV) (FR-13.8)"
        )]
        ltv: bool,

        #[arg(
            long,
            help = "Load signing identity from an RFC 7292 PKCS#12 (.p12/.pfx) archive (FR-13.1)"
        )]
        p12: Option<PathBuf>,

        #[arg(
            long,
            help = "Export the signing Digital ID as an RFC 7292 PKCS#12 (.p12/.pfx) archive (FR-13.1)"
        )]
        export_p12: Option<PathBuf>,

        #[arg(
            long,
            default_value = "",
            help = "Password for --p12 or --export-p12 archives"
        )]
        p12_password: String,

        #[arg(
            long,
            help = "Optional RFC 3161 Time Stamp Authority URL; saves raw TimeStampResp to <output>.tsr (FR-13.9)"
        )]
        tsa_url: Option<String>,
    },

    #[command(
        about = "Preflight standards validation (PDF/A, Print Prepress) and automated fixups (FR-22, FR-23)"
    )]
    Preflight {
        #[arg(help = "Input PDF file to audit")]
        input: PathBuf,

        #[arg(
            long,
            default_value = "pdfa1b",
            help = "Validation profile: pdfa1b, print, quality"
        )]
        profile: String,

        #[arg(
            long,
            help = "Automatically execute preflight fixups on non-compliant documents (FR-23.1.4)"
        )]
        fix: bool,

        #[arg(
            short,
            long,
            help = "Output path for fixed PDF (required if --fix is set)"
        )]
        output: Option<PathBuf>,
    },

    #[command(
        about = "Color management, ICC profiles, Output Intent, and color conversions (FR-24)"
    )]
    Color {
        #[command(subcommand)]
        action: ColorCommands,
    },

    #[command(
        about = "Commercial print production, printer marks, ink management, and trap presets (FR-23.3)"
    )]
    Prepress {
        #[command(subcommand)]
        action: PrepressCommands,
    },

    #[command(
        about = "Standards compliance conversion and verification for PDF/A, PDF/X, and PDF/E (FR-22)"
    )]
    Standards {
        #[command(subcommand)]
        action: StandardsCommands,
    },

    #[command(
        about = "Extract text spans with coordinates, font, size, and color on a page (FR-04.1, FR-04.3)"
    )]
    TextSpans {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, default_value_t = 1, help = "Page number (1-based)")]
        page: usize,
    },

    #[command(
        about = "In-place text editing and font/color replacement on a page (FR-04.1, FR-04.3, FR-04.12)"
    )]
    EditText {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(short, long, default_value_t = 1, help = "Page number (1-based)")]
        page: usize,

        #[arg(long, required = true, help = "Target text to find")]
        find: String,

        #[arg(long, required = true, help = "Replacement text")]
        replace: String,

        #[arg(
            long,
            help = "New font name (e.g. Helvetica-Bold, Times-Roman, Courier)"
        )]
        font: Option<String>,

        #[arg(long, help = "New font size in points")]
        font_size: Option<f64>,

        #[arg(long, help = "New color as comma-separated RGB (e.g. '0.2,0.4,0.8')")]
        color: Option<String>,
    },

    #[command(
        about = "Create a multi-page PDF document from Markdown with headings, lists, quotes, and code blocks (FR-02.5, FR-02.6, FR-03.1.6)"
    )]
    FromMarkdown {
        #[arg(help = "Input Markdown file path")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file path")]
        output: PathBuf,

        #[arg(long, help = "Document title header")]
        title: Option<String>,

        #[arg(long, default_value_t = 11.0, help = "Base font size in points")]
        font_size: f64,

        #[arg(long, default_value_t = 54.0, help = "Page margin in points")]
        margin: f64,
    },

    #[command(
        about = "Inspect and list image XObjects on a page or document (FR-05.1 - FR-05.12)"
    )]
    Images {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, help = "Page number (1-based, or all pages if omitted)")]
        page: Option<usize>,
    },

    #[command(
        about = "Edit, transform, replace, crop, or delete images on a page (FR-05.2 - FR-05.11)"
    )]
    EditImage {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(long, required = true, help = "Image XObject name (e.g. Im1)")]
        name: String,

        #[arg(long, help = "Replace image with new image file (FR-05.2)")]
        replace: Option<PathBuf>,

        #[arg(long, help = "Delete the image from the page (FR-05.3)")]
        delete: bool,

        #[arg(long, help = "Translate to new coordinates: 'x,y' (FR-05.8)")]
        position: Option<String>,

        #[arg(long, help = "Resize to new width and height: 'w,h' (FR-05.4)")]
        size: Option<String>,

        #[arg(long, help = "Rotation angle in degrees (0-360) (FR-05.5)")]
        rotate: Option<f64>,

        #[arg(long, help = "Flip image horizontally (FR-05.7)")]
        flip_h: bool,

        #[arg(long, help = "Flip image vertically (FR-05.7)")]
        flip_v: bool,

        #[arg(long, help = "Vector crop frame: 'x,y,w,h' (FR-05.6)")]
        crop: Option<String>,

        #[arg(long, help = "Opacity from 0.0 to 1.0 (FR-05.10)")]
        opacity: Option<f32>,

        #[arg(
            long,
            help = "Z-order adjustment: front, back, forward, backward (FR-05.11)"
        )]
        z_order: Option<String>,
    },

    #[command(about = "Apply a standard, dynamic, or sign-here rubber stamp (FR-10.1 - FR-10.7)")]
    Stamp {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            default_value = "Approved",
            help = "Stamp type: Approved, Draft, Confidential, Void, SignHere, etc."
        )]
        stamp_type: String,

        #[arg(long, help = "Author / reviewer identity name")]
        author: Option<String>,

        #[arg(long, help = "Embed dynamic current date and timestamp (FR-10.3)")]
        dynamic: bool,

        #[arg(long, help = "Custom stamp text override")]
        text: Option<String>,

        #[arg(
            long,
            default_value = "72,650,180,56",
            help = "Stamp rectangle: 'x,y,w,h'"
        )]
        rect: String,

        #[arg(long, default_value_t = -8.0, help = "Tilt rotation in degrees (e.g. -8.0)")]
        tilt: f64,

        #[arg(long, default_value_t = 0.92, help = "Alpha opacity (0.0 - 1.0)")]
        opacity: f32,

        #[arg(long, help = "Optional pop-up note comment (FR-10.7)")]
        note: Option<String>,
    },

    #[command(
        about = "Compare two PDF documents and generate a difference report (FR-17, FR-37.2)"
    )]
    Compare {
        #[arg(help = "Path to original / reference PDF document")]
        original: PathBuf,

        #[arg(help = "Path to modified / revised PDF document")]
        modified: PathBuf,

        #[arg(
            short,
            long,
            help = "Output path for difference report (.pdf or .json)"
        )]
        output: Option<PathBuf>,
    },

    #[command(
        about = "Extract embedded image XObjects from a PDF into an output directory (FR-05.9, FR-37.2)"
    )]
    ExtractImages {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output directory for extracted images"
        )]
        output: PathBuf,

        #[arg(
            long,
            help = "1-based page number to extract from (extracts all pages if omitted)"
        )]
        page: Option<usize>,
    },

    #[command(
        about = "Convert an external document or image (TXT, MD, RTF, DOCX, XLSX, PPTX, PNG, JPG, BMP) to PDF (FR-02.2, FR-03.1, FR-37.2)"
    )]
    Convert {
        #[arg(
            help = "Input file to convert (.txt, .md, .rtf, .svg, .html, .docx, .xlsx, .pptx, .png, .jpg, etc.)"
        )]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file path")]
        output: PathBuf,

        #[arg(long, help = "Document title header")]
        title: Option<String>,

        #[arg(
            long,
            default_value_t = 150.0,
            help = "Rasterization DPI for SVG imports (FR-03.1.4)"
        )]
        dpi: f32,
    },

    #[command(
        about = "Validate document against ISO standard profile (pdfa-1b, pdfa-2b, pdfx-1a, pdfx-4, pdfe-1, etc.) (FR-22.4, FR-37.2)"
    )]
    Validate {
        #[arg(help = "Input PDF file to validate")]
        input: PathBuf,

        #[arg(
            long,
            default_value = "pdfa-1b",
            help = "ISO Standard: pdfa-1b, pdfa-2b, pdfa-3b, pdfx-1a, pdfx-3, pdfx-4, pdfe-1"
        )]
        standard: String,
    },

    #[command(
        about = "Add vector shapes (Rectangle, Circle, Line, Arrow, Polygon, Polyline) to a page (FR-09, FR-37.2)"
    )]
    Shape {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            default_value = "rect",
            help = "Shape type: rect, circle, line, arrow, polygon, polyline"
        )]
        shape: String,

        #[arg(
            long,
            default_value = "72,600,200,700",
            help = "Bounding box: 'x1,y1,x2,y2' (or line start/end: 'x1,y1,x2,y2')"
        )]
        rect: String,

        #[arg(long, help = "Polygon/polyline vertices: 'x1,y1;x2,y2;x3,y3'")]
        vertices: Option<String>,

        #[arg(
            long,
            default_value = "0.8,0.1,0.1",
            help = "Stroke RGB color: 'r,g,b'"
        )]
        color: String,

        #[arg(long, help = "Fill RGB color: 'r,g,b'")]
        fill: Option<String>,

        #[arg(long, default_value_t = 2.0, help = "Stroke width in points")]
        stroke_width: f64,

        #[arg(long, default_value_t = 1.0, help = "Opacity (0.0 to 1.0)")]
        opacity: f32,

        #[arg(long, help = "Cloudy / scalloped border effect with intensity")]
        cloudy: Option<f64>,

        #[arg(long, help = "Lock annotation from editing")]
        locked: bool,
    },

    #[command(about = "Add freehand ink drawing annotations to a page (FR-09.1, FR-37.2)")]
    Ink {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            required = true,
            help = "Strokes coordinates: 'x1,y1;x2,y2;... | x3,y3;x4,y4'"
        )]
        strokes: String,

        #[arg(long, default_value = "0.1,0.3,0.8", help = "Ink RGB color: 'r,g,b'")]
        color: String,

        #[arg(long, default_value_t = 2.0, help = "Stroke width in points")]
        stroke_width: f64,

        #[arg(long, default_value_t = 1.0, help = "Opacity (0.0 to 1.0)")]
        opacity: f32,

        #[arg(long, help = "Apply Catmull-Rom smoothing to ink points")]
        smooth: bool,

        #[arg(long, help = "Author name")]
        author: Option<String>,
    },

    #[command(about = "Erase intersecting freehand ink strokes at coordinates (FR-09.2, FR-37.2)")]
    EraseInk {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(long, required = true, help = "Eraser X coordinate")]
        x: f64,

        #[arg(long, required = true, help = "Eraser Y coordinate")]
        y: f64,

        #[arg(long, default_value_t = 15.0, help = "Eraser radius in points")]
        radius: f64,
    },

    #[command(
        about = "Add a callout annotation with text box and leader line pointing to an area (FR-08.1.3, FR-37.2)"
    )]
    Callout {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(long, required = true, help = "Callout text content")]
        text: String,

        #[arg(
            long,
            default_value = "200,600,160,40",
            help = "Text box rectangle: 'x,y,w,h'"
        )]
        rect: String,

        #[arg(
            long,
            default_value = "100,500",
            help = "Leader line target point: 'x,y'"
        )]
        leader: String,

        #[arg(
            long,
            help = "Leader line knee point: 'x,y' (optional intermediate bend)"
        )]
        knee: Option<String>,

        #[arg(
            long,
            default_value = "0.2,0.5,0.8",
            help = "Border & line RGB color: 'r,g,b'"
        )]
        color: String,
    },

    #[command(
        about = "Add a typewriter text annotation directly onto a page (FR-08.1.4, FR-37.2)"
    )]
    Typewriter {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(long, required = true, help = "Typewriter text string")]
        text: String,

        #[arg(long, default_value = "72,700", help = "Placement position: 'x,y'")]
        pos: String,

        #[arg(long, default_value_t = 12.0, help = "Font size in points")]
        font_size: f64,

        #[arg(long, default_value = "0.0,0.0,0.0", help = "Text RGB color: 'r,g,b'")]
        color: String,
    },

    #[command(
        about = "Add standard text annotations and markups (Note, Highlight, Underline, StrikeOut, Square, Circle) (FR-08, FR-09, FR-37.2)"
    )]
    Annot {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            default_value = "highlight",
            help = "Annotation subtype: note, highlight, underline, strikeout, square, circle"
        )]
        annot_type: String,

        #[arg(
            long,
            default_value = "72,700,200,720",
            help = "Annotation rectangle: 'x1,y1,x2,y2'"
        )]
        rect: String,

        #[arg(long, help = "Text content / comment string")]
        contents: Option<String>,

        #[arg(long, help = "Author / reviewer name")]
        author: Option<String>,

        #[arg(long, help = "Annotation color as RGB: 'r,g,b'")]
        color: Option<String>,

        #[arg(long, default_value_t = 1.0, help = "Opacity (0.0 to 1.0)")]
        opacity: f32,
    },

    #[command(about = "Replace a page in a document with a page from another document (FR-06.10)")]
    ReplacePage {
        #[arg(help = "Target PDF document")]
        input: PathBuf,

        #[arg(
            long,
            default_value_t = 1,
            help = "Target 1-based page number to replace"
        )]
        target_page: usize,

        #[arg(long, required = true, help = "Source PDF document to take page from")]
        source_doc: PathBuf,

        #[arg(long, default_value_t = 1, help = "Source 1-based page number")]
        source_page: usize,

        #[arg(short, long, required = true, help = "Output PDF file path")]
        output: PathBuf,
    },

    #[command(about = "Insert pages from an external document into a target document (FR-06.3)")]
    InsertPages {
        #[arg(help = "Target PDF document")]
        input: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based insertion position index")]
        target_page: usize,

        #[arg(long, required = true, help = "Source PDF document to take pages from")]
        source_doc: PathBuf,

        #[arg(
            long,
            help = "Comma-separated 1-based source page numbers (e.g. '1,2,3', default all)"
        )]
        source_pages: Option<String>,

        #[arg(short, long, required = true, help = "Output PDF file path")]
        output: PathBuf,
    },

    #[command(about = "Manage ISO 32000-1 Named Destinations (FR-20.4)")]
    Destinations {
        #[command(subcommand)]
        action: DestCommands,
    },

    #[command(
        about = "Inspect and configure page boundary boxes: MediaBox, CropBox, BleedBox, TrimBox, ArtBox (FR-06.8)"
    )]
    PageBoxes {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(long, help = "Box type to set: media, crop, bleed, trim, art")]
        set_box: Option<String>,

        #[arg(long, help = "Box coordinates 'x1,y1,x2,y2'")]
        rect: Option<String>,

        #[arg(short, long, help = "Output PDF file (if setting box)")]
        output: Option<PathBuf>,
    },

    #[command(about = "Search a PDF file, folder of PDFs, or full-text index (FR-34.1 - FR-34.6)")]
    Search {
        #[arg(help = "Input PDF file or folder path")]
        target: PathBuf,

        #[arg(long, default_value = "", help = "Search text or regular expression")]
        query: String,

        #[arg(long, help = "Treat query as a regular expression (FR-34.2)")]
        regex: bool,

        #[arg(long, help = "Case-sensitive matching (FR-34.2)")]
        case_sensitive: bool,

        #[arg(long, help = "Whole-word matching only (FR-34.2)")]
        whole_word: bool,

        #[arg(
            long,
            help = "Search page text, bookmarks, annotations, and form fields (FR-34.4)"
        )]
        all_sources: bool,

        #[arg(
            long,
            help = "Recurse into subdirectories when searching/indexing a folder (FR-34.3)"
        )]
        recursive: bool,

        #[arg(
            long,
            help = "Second term for word-distance proximity search (FR-34.5)"
        )]
        proximity_with: Option<String>,

        #[arg(
            long,
            default_value_t = 5,
            help = "Maximum word distance for proximity search (FR-34.5)"
        )]
        max_distance: usize,

        #[arg(
            long,
            help = "Build and save a JSON full-text catalog index from target folder (FR-34.6)"
        )]
        build_index: Option<PathBuf>,

        #[arg(
            long,
            help = "Query an existing JSON full-text catalog index (FR-34.6)"
        )]
        use_index: Option<PathBuf>,
    },

    #[command(
        about = "Shape Unicode text using OpenType GSUB/GPOS tables via rustybuzz (FR-04, NFR-09.1)"
    )]
    ShapeText {
        #[arg(long, required = true, help = "Path to a TrueType/OpenType font file")]
        font: PathBuf,

        #[arg(long, required = true, help = "Unicode text run to shape")]
        text: String,

        #[arg(long, default_value_t = 12.0, help = "Font size in PDF points")]
        size: f32,
    },

    #[command(
        about = "Render multiple PDF pages concurrently to PNG files using Rayon (NFR-01.4)"
    )]
    RenderBatch {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output directory for PNG images")]
        output_dir: PathBuf,

        #[arg(
            long,
            default_value = "all",
            help = "Page selector ('all', 'odd', 'even', or '1-3,5')"
        )]
        pages: String,

        #[arg(long, default_value_t = 150.0, help = "Render DPI")]
        dpi: f32,
    },

    #[command(
        about = "RFC 3161 timestamping, CRL fetching, and OCSP HTTPS clients (FR-13.8, FR-13.9)"
    )]
    Ltv {
        #[command(subcommand)]
        action: LtvCommands,
    },

    #[command(about = "Build (.eml) or send a PDF review email over SMTP with rustls TLS (FR-31)")]
    ReviewEmail {
        #[arg(long, required = true, help = "Sender email address")]
        from: String,

        #[arg(long, required = true, help = "Recipient email address")]
        to: String,

        #[arg(long, required = true, help = "Email subject line")]
        subject: String,

        #[arg(
            long,
            default_value = "Please review the attached PDF document.",
            help = "Plain-text email body"
        )]
        body: String,

        #[arg(long, help = "Optional PDF file path to attach")]
        attach: Option<PathBuf>,

        #[arg(
            long,
            help = "Write RFC 5322 message offline to an .eml file instead of SMTP"
        )]
        output_eml: Option<PathBuf>,

        #[arg(long, help = "SMTP relay host (required unless --output-eml is set)")]
        smtp_host: Option<String>,

        #[arg(long, default_value_t = 587, help = "SMTP relay port")]
        smtp_port: u16,

        #[arg(long, default_value = "", help = "SMTP username")]
        smtp_user: String,

        #[arg(long, default_value = "", help = "SMTP password")]
        smtp_pass: String,
    },

    #[command(
        about = "Legacy RC4-40/128 stream cipher interoperability tool (weak cipher; FR-14.6, FR-14.7)"
    )]
    Rc4Legacy {
        #[arg(
            long,
            required = true,
            help = "Hex-encoded RC4 key (10 hex chars=40-bit, 20=80-bit, 32=128-bit)"
        )]
        key_hex: String,

        #[arg(short, long, required = true, help = "Input raw bytes file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output raw bytes file")]
        output: PathBuf,

        #[arg(
            long,
            help = "Optional PDF object number for ISO 32000-1 Alg. 1 key derivation"
        )]
        obj: Option<u32>,

        #[arg(long, default_value_t = 0, help = "PDF object generation number")]
        r#gen: u16,
    },
}

#[derive(Subcommand)]
enum LtvCommands {
    #[command(about = "Build an offline DER RFC 3161 TimeStampReq (.tsq) from a file (FR-13.9)")]
    TimestampReq {
        #[arg(short, long, required = true, help = "Input file to hash with SHA-256")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output .tsq DER file path")]
        output: PathBuf,

        #[arg(long, help = "Optional integer nonce")]
        nonce: Option<u64>,
    },

    #[command(about = "Request an RFC 3161 timestamp token over HTTPS/HTTP (FR-13.9)")]
    Timestamp {
        #[arg(long, required = true, help = "TSA endpoint URL")]
        url: String,

        #[arg(short, long, required = true, help = "Input file to hash with SHA-256")]
        input: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output TimeStampResp (.tsr) file path"
        )]
        output: PathBuf,

        #[arg(long, default_value_t = 15, help = "Timeout in seconds")]
        timeout: u64,
    },

    #[command(about = "Download a DER-encoded CRL over HTTPS/HTTP (FR-13.8)")]
    FetchCrl {
        #[arg(long, required = true, help = "CRL endpoint URL")]
        url: String,

        #[arg(short, long, required = true, help = "Output .crl file path")]
        output: PathBuf,

        #[arg(long, default_value_t = 15, help = "Timeout in seconds")]
        timeout: u64,
    },

    #[command(about = "POST a DER-encoded OCSPRequest to an OCSP responder (FR-13.8)")]
    Ocsp {
        #[arg(long, required = true, help = "OCSP responder URL")]
        url: String,

        #[arg(long, required = true, help = "DER-encoded OCSPRequest file path")]
        request: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output OCSPResponse DER file path"
        )]
        output: PathBuf,

        #[arg(long, default_value_t = 15, help = "Timeout in seconds")]
        timeout: u64,
    },
}

#[derive(Subcommand)]
enum DestCommands {
    #[command(about = "List named destinations defined in document (FR-20.4)")]
    List {
        #[arg(help = "Input PDF file")]
        input: PathBuf,
    },

    #[command(about = "Add a named destination to a page (FR-20.4)")]
    Add {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, required = true, help = "Destination name identifier")]
        name: String,

        #[arg(long, default_value_t = 1, help = "1-based target page index")]
        page: usize,

        #[arg(
            long,
            default_value = "fit",
            help = "View fit mode: fit, fith, fitv, xyz"
        )]
        fit: String,
    },

    #[command(about = "Remove a named destination from document (FR-20.4)")]
    Remove {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, required = true, help = "Destination name identifier to remove")]
        name: String,
    },
}

#[derive(Subcommand)]
enum PrepressCommands {
    #[command(
        about = "Add prepress printer marks (trim, bleed, registration bullseyes, color bars, page info) (FR-23.3.4)"
    )]
    Marks {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output PDF file with printer marks"
        )]
        output: PathBuf,

        #[arg(long, default_value_t = true, help = "Include trim corner ticks")]
        trim: bool,

        #[arg(long, default_value_t = true, help = "Include bleed corner ticks")]
        bleed: bool,

        #[arg(
            long,
            default_value_t = true,
            help = "Include registration bullseye targets"
        )]
        registration: bool,

        #[arg(
            long,
            default_value_t = true,
            help = "Include CMYK tint step color bars"
        )]
        color_bars: bool,

        #[arg(
            long,
            default_value_t = true,
            help = "Include page title and numbering info in slug"
        )]
        info: bool,

        #[arg(
            long,
            default_value_t = 36.0,
            help = "Slug margin in points added outside the page (default: 36.0 pt = 0.5 in)"
        )]
        slug_margin: f64,

        #[arg(
            long,
            default_value_t = 9.0,
            help = "Bleed offset in points (default: 9.0 pt = 1/8 in)"
        )]
        bleed_offset: f64,
    },

    #[command(about = "Inspect process and spot color ink plates in document (FR-23.3.2)")]
    Inks {
        #[arg(help = "Input PDF file")]
        input: PathBuf,
    },

    #[command(
        about = "Flatten document transparency across ExtGState and page groups (FR-23.3.3)"
    )]
    Flatten {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output PDF file with flattened transparency"
        )]
        output: PathBuf,

        #[arg(
            long,
            default_value_t = 75,
            help = "Raster/Vector balance from 0 (all raster) to 100 (keep vectors)"
        )]
        balance: u8,
    },

    #[command(about = "Configure or inspect prepress ink trap presets (FR-23.3.5)")]
    Trap {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, help = "Output PDF file (if setting presets)")]
        output: Option<PathBuf>,

        #[arg(long, help = "Trap width in points (e.g. 0.25)")]
        trap_width: Option<f64>,

        #[arg(long, help = "Black width in points (e.g. 0.50)")]
        black_width: Option<f64>,

        #[arg(long, help = "Trap preset name")]
        name: Option<String>,
    },
}

#[derive(Subcommand)]
enum StandardsCommands {
    #[command(
        about = "Convert document to ISO standard format (PDF/A, PDF/X, PDF/E) (FR-22.1, FR-22.2, FR-22.3, FR-22.5)"
    )]
    Convert {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output conformant PDF file")]
        output: PathBuf,

        #[arg(
            long,
            default_value = "pdfa-1b",
            help = "Target format: pdfa-1a, pdfa-1b, pdfa-2a, pdfa-2b, pdfa-2u, pdfa-3a, pdfa-3b, pdfa-4, pdfx-1a, pdfx-3, pdfx-4, pdfx-5, pdfe-1"
        )]
        format: String,

        #[arg(
            long,
            default_value = "srgb",
            help = "ICC profile for OutputIntent: srgb, swop, fogra39, gracol, japancolor"
        )]
        icc: String,

        #[arg(
            long,
            help = "Enforce simultaneous PDF/A and PDF/UA-1 compliance (FR-22.7)"
        )]
        with_pdfua: bool,
    },

    #[command(about = "Validate document against ISO standard profile rules (FR-22.4)")]
    Validate {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            long,
            default_value = "pdfa-1b",
            help = "Target format: pdfa-1a, pdfa-1b, pdfa-2a, pdfa-2b, pdfa-2u, pdfa-3a, pdfa-3b, pdfa-4, pdfx-1a, pdfx-3, pdfx-4, pdfx-5, pdfe-1"
        )]
        format: String,

        #[arg(
            long,
            help = "Validate simultaneous PDF/A and PDF/UA-1 compliance (FR-22.7)"
        )]
        with_pdfua: bool,
    },
}

#[derive(Subcommand)]
enum ColorCommands {
    #[command(about = "Embed ISO-compliant Output Intent and ICC profile (FR-24.1, FR-24.4)")]
    EmbedOutputIntent {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(
            long,
            default_value = "swop",
            help = "ICC Profile: srgb, adobergb, p3, swop, fogra39, gracol, japancolor, dotgain20"
        )]
        profile: String,

        #[arg(
            long,
            default_value = "U.S. Web Coated (SWOP) v2",
            help = "Output condition identifier"
        )]
        condition: String,

        #[arg(long, default_value = "http://www.color.org", help = "Registry name")]
        registry: String,
    },

    #[command(about = "List Output Intent profiles configured in document catalog (FR-24.4)")]
    ListOutputIntents {
        #[arg(help = "Input PDF file")]
        input: PathBuf,
    },

    #[command(about = "Convert document colors to target color space (FR-24.6)")]
    Convert {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(
            long,
            default_value = "DeviceCMYK",
            help = "Target color space: DeviceCMYK, DeviceRGB, DeviceGray"
        )]
        target: String,
    },
}

#[derive(Subcommand)]
enum FormCommands {
    #[command(about = "Export form data to FDF, XFDF, CSV, XML, or JSON (FR-11.3.2)")]
    Export {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output data file path")]
        output: PathBuf,

        #[arg(
            long,
            default_value = "json",
            help = "Data format: fdf, xfdf, csv, xml, json"
        )]
        format: String,
    },

    #[command(about = "Import form data into PDF fields (FR-11.3.2)")]
    Import {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Data file to import")]
        data: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file path")]
        output: PathBuf,

        #[arg(
            long,
            help = "Data format: fdf, xfdf, csv, xml, json (inferred from extension if omitted)"
        )]
        format: Option<String>,
    },

    #[command(about = "Automatically detect form fields from static content layout (FR-11.3.1)")]
    AutoDetect {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output PDF file with fields applied"
        )]
        output: PathBuf,

        #[arg(
            long,
            help = "1-based page number to detect on (or all pages if omitted)"
        )]
        page: Option<usize>,
    },

    #[command(about = "Set or recalculate tab order for page form fields (FR-11.2.7)")]
    TabOrder {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(
            long,
            default_value = "row",
            help = "Tab order strategy: row, column, structure, manual"
        )]
        order: String,

        #[arg(long, help = "1-based page number (or all pages if omitted)")]
        page: Option<usize>,
    },
}

#[derive(Subcommand)]
enum MediaCommands {
    #[command(about = "Embed audio or video into a PDF page (FR-27.1 - FR-27.6)")]
    Embed {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(
            long,
            required = true,
            help = "Media file path (MP4, MP3, MOV, AAC) or streaming URL"
        )]
        media: String,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            default_value = "72,400,360,600",
            help = "Annotation bounding box: x1,y1,x2,y2"
        )]
        rect: String,

        #[arg(long, help = "Auto-play on activation")]
        autoplay: bool,

        #[arg(long, help = "Loop playback continuously")]
        loop_playback: bool,

        #[arg(long, help = "Optional poster image file")]
        poster: Option<PathBuf>,

        #[arg(long, default_value = "Embedded Media", help = "Media title")]
        title: String,
    },

    #[command(about = "List rich media annotations in a PDF (FR-27.1)")]
    List {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, help = "1-based page index (lists all pages if omitted)")]
        page: Option<usize>,
    },

    #[command(about = "Extract embedded media stream from a rich media annotation (FR-27.1)")]
    Extract {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            default_value_t = 0,
            help = "0-based annotation index on the page"
        )]
        index: usize,

        #[arg(short, long, required = true, help = "Output media file path")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum ThreeDCommands {
    #[command(about = "Embed 3D U3D/PRC model into a PDF page (FR-28.1 - FR-28.7)")]
    Embed {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output PDF file")]
        output: PathBuf,

        #[arg(long, required = true, help = "Path to 3D model file (.u3d or .prc)")]
        model: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            default_value = "72,300,400,600",
            help = "Annotation bounding box: x1,y1,x2,y2"
        )]
        rect: String,

        #[arg(
            long,
            default_value = "solid",
            help = "Render mode: solid, wireframe, transparent, shaded, etc."
        )]
        render_mode: String,

        #[arg(
            long,
            default_value = "day",
            help = "Lighting preset: day, night, white, cad, headlamp, etc."
        )]
        lighting: String,
    },

    #[command(about = "List 3D annotations in a PDF (FR-28.1)")]
    List {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, help = "1-based page index (lists all pages if omitted)")]
        page: Option<usize>,
    },

    #[command(about = "Extract 3D model stream from annotation (FR-28.1)")]
    Extract {
        #[arg(help = "Input PDF file")]
        input: PathBuf,

        #[arg(long, default_value_t = 1, help = "1-based page index")]
        page: usize,

        #[arg(
            long,
            default_value_t = 0,
            help = "0-based annotation index on the page"
        )]
        index: usize,

        #[arg(
            short,
            long,
            required = true,
            help = "Output model file path (.u3d or .prc)"
        )]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum BatchCommands {
    #[command(
        about = "Execute a multi-step Action Wizard sequence across PDF files (FR-30.1, FR-30.2)"
    )]
    Run {
        #[arg(required = true, help = "Input PDF files to process")]
        inputs: Vec<PathBuf>,

        #[arg(
            short,
            long,
            required = true,
            help = "Path to ActionSequence JSON recipe file"
        )]
        sequence: PathBuf,

        #[arg(
            short,
            long,
            required = true,
            help = "Output directory for processed files"
        )]
        output: PathBuf,
    },

    #[command(
        about = "Generate a predefined Action Wizard sequence template JSON (FR-30.3, FR-30.7)"
    )]
    Template {
        #[arg(
            long,
            default_value = "distribute",
            help = "Template name: distribute, archive, web"
        )]
        name: String,

        #[arg(short, long, required = true, help = "Output JSON file path")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum PortfolioCommands {
    #[command(about = "Create a new PDF Portfolio bundling multiple files (FR-29.2.1)")]
    Create {
        #[arg(short, long, required = true, help = "Output PDF portfolio file")]
        output: PathBuf,

        #[arg(long, default_value = "PDF Portfolio", help = "Portfolio title")]
        title: String,

        #[arg(long, default_value = "tile", help = "Portfolio layout: tile, details")]
        layout: String,

        #[arg(required = true, help = "Files to bundle into the portfolio")]
        inputs: Vec<PathBuf>,
    },

    #[command(about = "List embedded files in a PDF Portfolio (FR-29.2.3)")]
    List {
        #[arg(help = "Input PDF Portfolio file")]
        input: PathBuf,
    },

    #[command(about = "Extract files from a PDF Portfolio (FR-29.2.4)")]
    Extract {
        #[arg(help = "Input PDF Portfolio file")]
        input: PathBuf,

        #[arg(short, long, required = true, help = "Output directory")]
        output: PathBuf,

        #[arg(long, help = "Specific filename to extract (extracts all if omitted)")]
        filename: Option<String>,
    },
}

fn parse_scale_ratio(s: &str) -> ScaleRatio {
    let s = s.trim();
    if let Some((left, right)) = s.split_once(':') {
        if let (Ok(l), Ok(r)) = (left.trim().parse::<f64>(), right.trim().parse::<f64>()) {
            if l > 0.0 && r > 0.0 {
                return ScaleRatio::dimensionless(r / l);
            }
        }
    } else if let Some((left, right)) = s.split_once('=') {
        let parse_val_unit = |text: &str| -> (f64, LinearUnit) {
            let num_str: String = text
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let unit_str: String = text
                .chars()
                .skip_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let val = num_str.parse::<f64>().unwrap_or(1.0);
            let unit = LinearUnit::parse_str(&unit_str).unwrap_or(LinearUnit::Inches);
            (val, unit)
        };
        let (d_val, d_unit) = parse_val_unit(left.trim());
        let (w_val, w_unit) = parse_val_unit(right.trim());
        return ScaleRatio::new(d_val, d_unit, w_val, w_unit);
    }
    ScaleRatio::default()
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.verbose {
        tracing_subscriber::fmt()
            .with_env_filter("ravpdf=debug")
            .init();
    }

    match cli.command {
        Commands::Info { input } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let info = get_document_info(&doc)?;
            let count = doc.page_count();

            if cli.json {
                let json = serde_json::json!({
                    "path": input.to_string_lossy(),
                    "version": format!("{}.{}", doc.version.0, doc.version.1),
                    "page_count": count,
                    "metadata": info,
                });
                println!("{}", serde_json::to_string_pretty(&json).unwrap());
            } else if !cli.quiet {
                println!("=== RavPDF Document Info ===");
                println!("File: {}", input.display());
                println!("Version: PDF {}.{}", doc.version.0, doc.version.1);
                println!("Total Pages: {}", count);
                if let Some(t) = info.title {
                    println!("Title: {}", t);
                }
                if let Some(a) = info.author {
                    println!("Author: {}", a);
                }
                if let Some(s) = info.subject {
                    println!("Subject: {}", s);
                }
            }
        }

        Commands::Merge { inputs, output } => {
            let mut docs = Vec::new();
            for p in &inputs {
                docs.push(PdfDocument::load_from_file(p)?);
            }
            let merged = merge_documents(&docs)?;
            merged.save_to_file(&output)?;

            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "success",
                        "merged_files": inputs.len(),
                        "output": output.to_string_lossy(),
                    })
                );
            } else if !cli.quiet {
                println!(
                    "Successfully merged {} documents into {}",
                    inputs.len(),
                    output.display()
                );
            }
        }

        Commands::Split {
            input,
            pages,
            output,
            single_pages,
            by_bookmarks,
            max_size,
        } => {
            let doc = PdfDocument::load_from_file(&input)?;
            fs::create_dir_all(&output)?;

            let (split_docs, names): (Vec<PdfDocument>, Vec<String>) = if single_pages {
                let docs = split_document_into_single_pages(&doc)?;
                let names = (1..=docs.len())
                    .map(|i| format!("page_{}.pdf", i))
                    .collect();
                (docs, names)
            } else if by_bookmarks {
                let named_docs = split_document_by_bookmarks(&doc)?;
                let mut docs = Vec::new();
                let mut names = Vec::new();
                for (i, (title, d)) in named_docs.into_iter().enumerate() {
                    let sanitized: String = title
                        .chars()
                        .map(|c| {
                            if c.is_alphanumeric() || c == '-' || c == '_' {
                                c
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    names.push(format!("part_{}_{}.pdf", i + 1, sanitized));
                    docs.push(d);
                }
                (docs, names)
            } else if let Some(max_bytes) = max_size {
                let docs = split_document_by_size(&doc, max_bytes)?;
                let names = (1..=docs.len())
                    .map(|i| format!("part_{}.pdf", i))
                    .collect();
                (docs, names)
            } else {
                let mut ranges = Vec::new();
                for raw_part in pages.split(',') {
                    let part = raw_part.trim();
                    if part.is_empty() {
                        return Err(anyhow!(
                            "Malformed --pages entry: empty segment in '{}'",
                            pages
                        ));
                    }
                    if let Some((start_s, end_s)) = part.split_once('-') {
                        let s = start_s.trim().parse::<usize>().map_err(|_| {
                            anyhow!("Malformed --pages range '{}': invalid start page", part)
                        })?;
                        let e = end_s.trim().parse::<usize>().map_err(|_| {
                            anyhow!("Malformed --pages range '{}': invalid end page", part)
                        })?;
                        if s == 0 || e < s {
                            return Err(anyhow!(
                                "Invalid --pages range '{}': expected 1-based start<=end",
                                part
                            ));
                        }
                        ranges.push((s - 1, e - 1));
                    } else {
                        let s = part.parse::<usize>().map_err(|_| {
                            anyhow!(
                                "Malformed --pages entry '{}': expected page number or start-end range",
                                part
                            )
                        })?;
                        if s == 0 {
                            return Err(anyhow!(
                                "Invalid --pages entry '{}': page numbers are 1-based",
                                part
                            ));
                        }
                        ranges.push((s - 1, s - 1));
                    }
                }
                if ranges.is_empty() {
                    return Err(anyhow!("No page ranges provided in --pages '{}'", pages));
                }
                let docs = split_document(&doc, &ranges)?;
                let names = (1..=docs.len())
                    .map(|i| format!("part_{}.pdf", i))
                    .collect();
                (docs, names)
            };

            for (d, filename) in split_docs.iter().zip(names.iter()) {
                let out_file = output.join(filename);
                d.save_to_file(&out_file)?;
            }

            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "success",
                        "parts": split_docs.len(),
                        "output": output.to_string_lossy(),
                    })
                );
            } else if !cli.quiet {
                println!(
                    "Successfully split document into {} parts in {}",
                    split_docs.len(),
                    output.display()
                );
            }
        }

        Commands::Rotate {
            input,
            output,
            angle,
            pages,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total = doc.page_count();

            let target_pages: Vec<usize> = if let Some(p_str) = pages {
                p_str
                    .split(',')
                    .filter_map(|s| s.trim().parse::<usize>().ok())
                    .filter(|&p| p >= 1 && p <= total)
                    .map(|p| p - 1)
                    .collect()
            } else {
                (0..total).collect()
            };

            for p_idx in target_pages {
                rotate_page(&mut doc, p_idx, angle)?;
            }

            doc.save_to_file(&output)?;
            if !cli.quiet {
                println!(
                    "Rotated pages by {}° and saved to {}",
                    angle,
                    output.display()
                );
            }
        }

        Commands::Watermark {
            input,
            output,
            text,
            image,
            opacity,
            angle,
            font_size,
            scale,
            position,
            layer,
            pages,
            print_only,
            screen_only,
            remove,
        } => {
            if print_only && screen_only {
                return Err(anyhow!("Cannot combine --print-only and --screen-only"));
            }
            let mut doc = PdfDocument::load_from_file(&input)?;
            if remove {
                let removed = remove_watermarks(&mut doc)?;
                doc.save_to_file(&output)?;
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({ "status": "success", "removed": removed, "output": output.to_string_lossy() })
                    );
                } else if !cli.quiet {
                    println!(
                        "Removed {} watermark stream(s) -> {}",
                        removed,
                        output.display()
                    );
                }
            } else {
                let pos = parse_watermark_position(&position)?;
                let wm_layer = match layer.to_ascii_lowercase().as_str() {
                    "behind" | "under" => WatermarkLayer::Behind,
                    "front" | "over" => WatermarkLayer::InFront,
                    _ => {
                        return Err(anyhow!(
                            "Unknown --layer '{}'. Expected front or behind",
                            layer
                        ))
                    }
                };
                let page_sel = parse_page_selection(&pages)?;
                let appear_on_screen = !print_only;
                let appear_when_printed = !screen_only;

                let applied = if let Some(img_path) = image {
                    let opts = ImageWatermarkOptions {
                        opacity,
                        scale,
                        angle_degrees: angle,
                        position: pos,
                        layer: wm_layer,
                        pages: page_sel,
                        appear_on_screen,
                        appear_when_printed,
                    };
                    apply_image_watermark(&mut doc, &img_path, &opts)?
                } else {
                    let opts = TextWatermarkOptions {
                        text,
                        font_size,
                        opacity,
                        angle_degrees: angle,
                        position: pos,
                        layer: wm_layer,
                        pages: page_sel,
                        appear_on_screen,
                        appear_when_printed,
                        ..Default::default()
                    };
                    apply_text_watermark_with_options(&mut doc, &opts)?
                };
                doc.save_to_file(&output)?;
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({ "status": "success", "pages_watermarked": applied, "output": output.to_string_lossy() })
                    );
                } else if !cli.quiet {
                    println!(
                        "Watermark applied to {} page(s) and saved to {}",
                        applied,
                        output.display()
                    );
                }
            }
        }

        Commands::Bates {
            inputs,
            prefix,
            start,
            digits,
            suffix,
            position,
            font_size,
            pages,
            output,
        } => {
            let bates_pos = parse_bates_position(&position)?;
            let page_sel = parse_page_selection(&pages)?;
            if inputs.len() == 1 {
                let out_path = output.unwrap_or_else(|| PathBuf::from("bates_output.pdf"));
                let mut doc = PdfDocument::load_from_file(&inputs[0])?;
                let opts = BatesOptions {
                    prefix,
                    start_num: start,
                    digits,
                    suffix,
                    position: bates_pos,
                    font_size,
                    pages: page_sel,
                    ..Default::default()
                };
                let next_num = apply_bates_numbering_with_options(&mut doc, &opts)?;
                let applied = next_num.saturating_sub(start);
                doc.save_to_file(&out_path)?;
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "files": [{
                                "input": inputs[0].to_string_lossy(),
                                "output": out_path.to_string_lossy(),
                                "start": start,
                                "pages": applied,
                            }],
                            "next_number": next_num,
                        })
                    );
                } else if !cli.quiet {
                    println!("Bates numbering applied to {}", out_path.display());
                }
            } else {
                let out_dir = output.unwrap_or_else(|| PathBuf::from("bates_output"));
                fs::create_dir_all(&out_dir)?;
                let mut next_num = start;
                let mut used_names = std::collections::HashSet::new();
                let mut file_reports = Vec::new();
                for (idx, input_path) in inputs.iter().enumerate() {
                    let mut doc = PdfDocument::load_from_file(input_path)?;
                    let file_start = next_num;
                    let opts = BatesOptions {
                        prefix: prefix.clone(),
                        start_num: file_start,
                        digits,
                        suffix: suffix.clone(),
                        position: bates_pos,
                        font_size,
                        pages: page_sel.clone(),
                        ..Default::default()
                    };
                    next_num = apply_bates_numbering_with_options(&mut doc, &opts)?;
                    let applied = next_num.saturating_sub(file_start);
                    let base_name = input_path
                        .file_name()
                        .ok_or_else(|| {
                            anyhow!("Input path '{}' has no file name", input_path.display())
                        })?
                        .to_string_lossy()
                        .to_string();
                    let out_name = if used_names.insert(base_name.clone()) {
                        base_name
                    } else {
                        let dedup = format!("{}_{}", idx + 1, base_name);
                        used_names.insert(dedup.clone());
                        dedup
                    };
                    let out_file = out_dir.join(out_name);
                    doc.save_to_file(&out_file)?;
                    file_reports.push(serde_json::json!({
                        "input": input_path.to_string_lossy(),
                        "output": out_file.to_string_lossy(),
                        "start": file_start,
                        "pages": applied,
                    }));
                }
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "files": file_reports,
                            "output_dir": out_dir.to_string_lossy(),
                            "next_number": next_num,
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Bates numbering applied across {} files in {} (numbers {}-{})",
                        inputs.len(),
                        out_dir.display(),
                        start,
                        next_num.saturating_sub(1)
                    );
                }
            }
        }

        Commands::Flatten { input, output } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            flatten_form(&mut doc)?;
            doc.save_to_file(&output)?;
            if !cli.quiet {
                println!("Form fields flattened in {}", output.display());
            }
        }

        Commands::ExtractText { input, output } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let text = extract_all_text(&doc)?;

            if let Some(out_path) = output {
                fs::write(out_path, text)?;
            } else {
                println!("{}", text);
            }
        }

        Commands::Redact {
            input,
            output,
            pattern,
            replacement,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let count = redact_pattern(&mut doc, &pattern, &replacement)?;
            doc.save_to_file(&output)?;
            if !cli.quiet {
                println!(
                    "Redacted {} matching instances; saved to {}",
                    count,
                    output.display()
                );
            }
        }

        Commands::Encrypt {
            input,
            output,
            password,
            owner_password,
            algorithm,
            permissions,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let owner = if owner_password.is_empty() {
                &password
            } else {
                &owner_password
            };
            let algo = match algorithm.to_ascii_lowercase().as_str() {
                "aes128" | "128" => EncryptionAlgorithm::Aes128,
                _ => EncryptionAlgorithm::Aes256,
            };
            let perms = match permissions.as_deref() {
                Some(spec) => parse_permissions(spec)?,
                None => Permissions::all_permitted(),
            };
            encrypt_document_with_algorithm(&mut doc, &password, owner, perms, algo)?;
            doc.save_to_file(&output)?;
            if !cli.quiet {
                println!(
                    "Document encrypted with {}: {}",
                    algo.display_name(),
                    output.display()
                );
            }
        }

        Commands::Decrypt {
            input,
            output,
            password,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            decrypt_document(&mut doc, &password)?;
            doc.save_to_file(&output)?;
            if !cli.quiet {
                println!("Document decrypted: {}", output.display());
            }
        }

        Commands::Render {
            input,
            output,
            page,
            zoom,
        } => {
            let doc = PdfDocument::load_from_file(&input)?;
            if page == 0 || page > doc.page_count() {
                eprintln!("Error: page number out of range (1-{})", doc.page_count());
                std::process::exit(1);
            }

            let options = RenderOptions {
                zoom,
                rotation: 0,
                background_color: Color::WHITE,
                hidden_ocgs: std::collections::HashSet::new(),
            };

            let pixmap = render_page(&doc, page - 1, &options)?;
            let png_bytes = pixmap_to_png(&pixmap)?;
            fs::write(&output, png_bytes)?;
            if !cli.quiet {
                println!("Rendered page {} to {}", page, output.display());
            }
        }

        Commands::Export {
            input,
            output,
            format,
            encoding,
            page,
            dpi,
        } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let fmt_lower = format.to_lowercase();
            match fmt_lower.as_str() {
                "docx" | "word" => {
                    let bytes = ravpdf_tools::export_pdf_to_docx(&doc)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!("Exported Word document (.docx) to {}", output.display());
                    }
                }
                "xlsx" | "excel" => {
                    let bytes = ravpdf_tools::export_pdf_to_xlsx(&doc)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!("Exported Excel spreadsheet (.xlsx) to {}", output.display());
                    }
                }
                "pptx" | "powerpoint" => {
                    let bytes = ravpdf_tools::export_pdf_to_pptx(&doc)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!(
                            "Exported PowerPoint presentation (.pptx) to {}",
                            output.display()
                        );
                    }
                }
                "ps" | "postscript" => {
                    let config = ravpdf_tools::PrintJobConfig::default();
                    let ps = ravpdf_tools::generate_postscript(&doc, &config)?;
                    fs::write(&output, ps)?;
                    if !cli.quiet {
                        println!("Exported PostScript (.ps) to {}", output.display());
                    }
                }
                "html" => {
                    let html = export_to_html(&doc, None)?;
                    fs::write(&output, html)?;
                    if !cli.quiet {
                        println!("Exported HTML to {}", output.display());
                    }
                }
                "txt" | "text" => {
                    let enc = match encoding.to_lowercase().as_str() {
                        "utf8" | "utf-8" => ExportTextEncoding::Utf8,
                        "utf16le" | "utf-16le" | "utf16" => ExportTextEncoding::Utf16Le,
                        "latin1" | "iso-8859-1" => ExportTextEncoding::Latin1,
                        other => {
                            eprintln!(
                                "Error: Unsupported text encoding '{}'. Choose from: utf8, utf16le, latin1",
                                other
                            );
                            std::process::exit(1);
                        }
                    };
                    let bytes = ravpdf_tools::export_to_plain_text_encoded(&doc, None, enc)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!("Exported text ({:?}) to {}", enc, output.display());
                    }
                }
                "rtf" => {
                    let rtf = export_to_rtf(&doc, None)?;
                    fs::write(&output, rtf)?;
                    if !cli.quiet {
                        println!("Exported RTF to {}", output.display());
                    }
                }
                "csv" => {
                    let csv = export_to_csv_table(&doc, None)?;
                    fs::write(&output, csv)?;
                    if !cli.quiet {
                        println!("Exported CSV table to {}", output.display());
                    }
                }
                "png" => {
                    if page == 0 || page > doc.page_count() {
                        eprintln!("Error: page number out of range (1-{})", doc.page_count());
                        std::process::exit(1);
                    }
                    let bytes = export_page_to_image(&doc, page - 1, dpi, ExportImageFormat::Png)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!(
                            "Exported page {} as PNG ({:.0} DPI) to {}",
                            page,
                            dpi,
                            output.display()
                        );
                    }
                }
                "jpg" | "jpeg" => {
                    if page == 0 || page > doc.page_count() {
                        eprintln!("Error: page number out of range (1-{})", doc.page_count());
                        std::process::exit(1);
                    }
                    let bytes = export_page_to_image(&doc, page - 1, dpi, ExportImageFormat::Jpeg)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!(
                            "Exported page {} as JPEG ({:.0} DPI) to {}",
                            page,
                            dpi,
                            output.display()
                        );
                    }
                }
                "tiff" | "tif" => {
                    if page == 0 || page > doc.page_count() {
                        eprintln!("Error: page number out of range (1-{})", doc.page_count());
                        std::process::exit(1);
                    }
                    let bytes = export_page_to_image(&doc, page - 1, dpi, ExportImageFormat::Tiff)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!(
                            "Exported page {} as TIFF ({:.0} DPI) to {}",
                            page,
                            dpi,
                            output.display()
                        );
                    }
                }
                "bmp" => {
                    if page == 0 || page > doc.page_count() {
                        eprintln!("Error: page number out of range (1-{})", doc.page_count());
                        std::process::exit(1);
                    }
                    let bytes = export_page_to_image(&doc, page - 1, dpi, ExportImageFormat::Bmp)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!(
                            "Exported page {} as BMP ({:.0} DPI) to {}",
                            page,
                            dpi,
                            output.display()
                        );
                    }
                }
                "webp" => {
                    if page == 0 || page > doc.page_count() {
                        eprintln!("Error: page number out of range (1-{})", doc.page_count());
                        std::process::exit(1);
                    }
                    let bytes = export_page_to_image(&doc, page - 1, dpi, ExportImageFormat::Webp)?;
                    fs::write(&output, bytes)?;
                    if !cli.quiet {
                        println!(
                            "Exported page {} as WebP ({:.0} DPI) to {}",
                            page,
                            dpi,
                            output.display()
                        );
                    }
                }
                other => {
                    eprintln!(
                        "Error: Unsupported export format '{}'. Choose from: docx, xlsx, pptx, ps, html, txt, rtf, csv, png, jpg, tiff, bmp, webp",
                        other
                    );
                    std::process::exit(1);
                }
            }
        }

        Commands::Audit {
            input,
            auto_fix,
            output,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let report = if auto_fix {
                let out_path = output.as_ref().ok_or_else(|| {
                    anyhow!("--output path is required when --auto-fix is specified")
                })?;
                let default_title = input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Accessible Document");
                let remediated = remediate_all_automatic(&mut doc, default_title, "en-US")?;
                doc.save_to_file(out_path)?;
                if !cli.json && !cli.quiet {
                    println!("Saved remediated PDF to {}", out_path.display());
                }
                remediated
            } else {
                audit_accessibility(&doc)?
            };

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else if !cli.quiet {
                println!("=== PDF/UA & WCAG 2.1 Accessibility Audit ===");
                println!("Document: {}", input.display());
                println!(
                    "Status: {}",
                    if report.is_compliant {
                        "COMPLIANT"
                    } else {
                        "NON-COMPLIANT"
                    }
                );
                println!(
                    "Results: {} Passed, {} Failed, {} Needs Manual Check\n",
                    report.passed_count, report.failed_count, report.manual_check_count
                );

                for rule in &report.rules {
                    let tag = match rule.status {
                        AccessibilityStatus::Passed => "[PASS]",
                        AccessibilityStatus::Failed => "[FAIL]",
                        AccessibilityStatus::NeedsManualCheck => "[WARN]",
                    };
                    println!("{} {}: {}", tag, rule.title, rule.description);
                }
            }
        }

        Commands::Comments {
            input,
            output,
            author,
            status,
            annot_type,
            sort,
            desc,
            threads,
        } => {
            let doc = PdfDocument::load_from_file(&input)?;
            if threads {
                let thread_tree = get_comment_threads(&doc)?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&thread_tree)?);
                } else if !cli.quiet {
                    println!("=== Comment Threads (Roots: {}) ===", thread_tree.len());
                    for t in &thread_tree {
                        println!(
                            "[Page {}] {}: {} - \"{}\" ({} direct replies)",
                            t.root.page_index + 1,
                            t.root.comment_type,
                            t.root.author,
                            t.root.contents,
                            t.replies.len()
                        );
                    }
                }
            } else {
                let raw_comments = get_document_comments(&doc)?;
                let filter = CommentFilter {
                    annot_type,
                    author,
                    status,
                    ..Default::default()
                };
                let mut comments = filter_comments(&raw_comments, &filter);
                if let Some(ref key_str) = sort {
                    let key = match key_str.to_ascii_lowercase().as_str() {
                        "page" => CommentSortKey::Page,
                        "date" => CommentSortKey::Date,
                        "author" => CommentSortKey::Author,
                        "type" => CommentSortKey::Type,
                        _ => {
                            return Err(anyhow!(
                                "Unknown --sort '{}'. Expected: page, date, author, type",
                                key_str
                            ))
                        }
                    };
                    sort_comments(&mut comments, key, !desc);
                }

                if let Some(ref out_path) = output {
                    let csv = export_comments_to_csv(&comments);
                    fs::write(out_path, csv)?;
                    if cli.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "status": "success",
                                "comments": comments.len(),
                                "output": out_path.to_string_lossy(),
                            })
                        );
                    } else if !cli.quiet {
                        println!(
                            "Exported {} comments to CSV: {}",
                            comments.len(),
                            out_path.display()
                        );
                    }
                } else if cli.json {
                    println!("{}", serde_json::to_string_pretty(&comments)?);
                } else if !cli.quiet {
                    println!(
                        "=== Document Review Comments (Total: {}) ===",
                        comments.len()
                    );
                    for (i, c) in comments.iter().enumerate() {
                        println!(
                            "#{}. [Page {}] {}: {} - \"{}\"",
                            i + 1,
                            c.page_index + 1,
                            c.comment_type,
                            c.author,
                            c.contents
                        );
                    }
                }
            }
        }

        Commands::Measure {
            input,
            page,
            x1,
            y1,
            x2,
            y2,
            unit,
            scale,
            output,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let page_idx = page.saturating_sub(1);
            let linear_unit = LinearUnit::parse_str(&unit).unwrap_or(LinearUnit::Inches);
            let scale_ratio = match scale {
                Some(ref s) => parse_scale_ratio(s),
                None => ScaleRatio::default(),
            };

            let dist_res = calculate_distance([x1, y1], [x2, y2], &scale_ratio, linear_unit);

            if let Some(ref out_path) = output {
                add_measurement_line_annotation(&mut doc, page_idx, &dist_res, (0.0, 0.45, 0.85))?;
                doc.save_to_file(out_path)?;
                if !cli.json && !cli.quiet {
                    println!("Saved measured and annotated PDF to {}", out_path.display());
                }
            }

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&dist_res).unwrap());
            } else if !cli.quiet {
                println!("=== RavPDF Dimension Measurement ===");
                println!("Document: {}", input.display());
                println!("Page: {}", page);
                println!(
                    "From: ({:.1}, {:.1}) pt -> To: ({:.1}, {:.1}) pt",
                    x1, y1, x2, y2
                );
                println!("Scale: {}", scale_ratio.to_display_string());
                println!("Raw Distance: {:.2} pt", dist_res.points_distance);
                println!("Measured Result: {}", dist_res.formatted);
                println!("Angle: {:.1}°", dist_res.angle_degrees);
            }
        }

        Commands::Portfolio { action } => match action {
            PortfolioCommands::Create {
                output,
                title,
                layout,
                inputs,
            } => {
                let mut items = Vec::new();
                for in_path in inputs {
                    let item = PortfolioItem::from_file_path(&in_path, None)?;
                    items.push(item);
                }

                let port_layout = match layout.to_lowercase().as_str() {
                    "details" | "table" => PortfolioLayout::Details,
                    _ => PortfolioLayout::Tile,
                };

                let doc = create_portfolio(&items, port_layout, &title, None)?;
                doc.save_to_file(&output)?;
                if !cli.quiet {
                    println!(
                        "Created PDF Portfolio with {} files: {}",
                        items.len(),
                        output.display()
                    );
                }
            }

            PortfolioCommands::List { input } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let portfolio = get_portfolio(&doc)?;

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&portfolio).unwrap());
                } else if !cli.quiet {
                    println!("=== PDF Portfolio: \"{}\" ===", portfolio.title);
                    if let Some(ref desc) = portfolio.description {
                        println!("Description: {}", desc);
                    }
                    println!("Total Embedded Files: {}\n", portfolio.items.len());

                    for (i, item) in portfolio.items.iter().enumerate() {
                        let size_kb = (item.size as f64) / 1024.0;
                        let desc_str = item.description.as_deref().unwrap_or("-");
                        println!(
                            "#{}. {} | {:.1} KB | {}",
                            i + 1,
                            item.filename,
                            size_kb,
                            desc_str
                        );
                    }
                }
            }

            PortfolioCommands::Extract {
                input,
                output,
                filename,
            } => {
                let doc = PdfDocument::load_from_file(&input)?;
                fs::create_dir_all(&output)?;

                if let Some(ref target_name) = filename {
                    if let Some(data) = extract_portfolio_item(&doc, target_name)? {
                        let target_path = output.join(target_name);
                        fs::write(&target_path, data)?;
                        if !cli.quiet {
                            println!("Extracted {} to {}", target_name, target_path.display());
                        }
                    } else {
                        eprintln!("Error: File '{}' not found in portfolio", target_name);
                        std::process::exit(1);
                    }
                } else {
                    let portfolio = get_portfolio(&doc)?;
                    let mut extracted_count = 0;
                    for item in &portfolio.items {
                        let target_path = output.join(&item.filename);
                        fs::write(&target_path, &item.data)?;
                        extracted_count += 1;
                    }
                    if !cli.quiet {
                        println!(
                            "Extracted all {} files to {}",
                            extracted_count,
                            output.display()
                        );
                    }
                }
            }
        },

        Commands::Optimize {
            input,
            output,
            linearize,
            objstm,
            downsample_dpi,
            discard_tags,
            discard_comments,
            discard_form_data,
            discard_thumbnails,
            discard_attachments,
            discard_private_metadata,
            discard_external_links,
            consolidate_duplicates,
            remove_invalid_bookmarks,
            remove_invalid_links,
            target_version,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let parsed_ver = match target_version {
                Some(ref v) => Some(parse_target_version(v)?),
                None => None,
            };
            let images = match downsample_dpi {
                Some(dpi) => ImageOptimizationOptions {
                    target_dpi: dpi,
                    threshold_dpi: dpi * 1.25,
                    method: DownsampleMethod::Bilinear,
                    recompress_flate: true,
                },
                None => ImageOptimizationOptions::default(),
            };
            let opts = OptimizationOptions {
                images,
                flatten_transparency: None,
                discard_objects: DiscardObjectsOptions {
                    remove_thumbnails: discard_thumbnails,
                    remove_document_tags: discard_tags,
                    ..Default::default()
                },
                discard_user_data: DiscardUserDataOptions {
                    remove_comments: discard_comments,
                    remove_form_data: discard_form_data,
                    remove_private_metadata: discard_private_metadata,
                    remove_attachments: discard_attachments,
                    remove_unreferenced_objects: true,
                    remove_external_links: discard_external_links,
                },
                clean_up: CleanUpOptions {
                    remove_invalid_bookmarks,
                    remove_invalid_links,
                    compress_streams: true,
                    consolidate_duplicate_resources: consolidate_duplicates,
                    linearize,
                    use_object_streams: objstm,
                    target_pdf_version: parsed_ver,
                },
            };

            let (out_bytes, stats) = optimize_document_to_bytes(&mut doc, &opts)?;
            fs::write(&output, out_bytes)?;

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else if !cli.quiet {
                println!("Optimized PDF written to {}", output.display());
                println!("=== Optimization Summary ===");
                println!("Original Size: {} bytes", stats.original_bytes);
                println!("Optimized Size: {} bytes", stats.optimized_bytes);
                println!(
                    "Saved: {} bytes ({:.1}% reduction)",
                    stats.saved_bytes(),
                    stats.reduction_percent()
                );
                println!("Streams Compressed: {}", stats.streams_compressed);
                println!("Dead Objects Pruned: {}", stats.objects_removed);
                if stats.images_downsampled > 0 {
                    println!("Images Downsampled: {}", stats.images_downsampled);
                }
                if stats.duplicates_consolidated > 0 {
                    println!("Duplicates Consolidated: {}", stats.duplicates_consolidated);
                }
            }
        }

        Commands::Search {
            target,
            query,
            regex,
            case_sensitive,
            whole_word,
            all_sources,
            recursive,
            proximity_with,
            max_distance,
            build_index,
            use_index,
        } => {
            if let Some(index_out) = build_index {
                let index = build_folder_index(&target, recursive)?;
                let json = index.to_json()?;
                fs::write(&index_out, json)?;
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "documents": index.documents.len(),
                            "terms": index.postings.len(),
                            "output": index_out.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Indexed {} PDF(s) ({} unique terms) -> {}",
                        index.documents.len(),
                        index.postings.len(),
                        index_out.display()
                    );
                }
            } else if let Some(index_path) = use_index {
                let json = fs::read_to_string(&index_path)?;
                let index = FullTextIndex::from_json(&json)?;
                let hits = index.search(&query);
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&hits)?);
                } else if !cli.quiet {
                    println!("Found {} indexed page hit(s)", hits.len());
                    for h in &hits {
                        println!("  {} (Page {})", h.doc_id, h.page_index + 1);
                    }
                }
            } else if target.is_dir() {
                let hits = search_folder(
                    &target,
                    recursive,
                    &query,
                    regex,
                    case_sensitive,
                    whole_word,
                )?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&hits)?);
                } else if !cli.quiet {
                    println!(
                        "Found {} match(es) across folder '{}'",
                        hits.len(),
                        target.display()
                    );
                    for h in &hits {
                        println!(
                            "  {} [Page {}]: {}",
                            h.path.display(),
                            h.match_info.page_index + 1,
                            h.match_info.context_snippet
                        );
                    }
                }
            } else {
                let doc = PdfDocument::load_from_file(&target)?;
                if let Some(ref term_b) = proximity_with {
                    let hits =
                        search_proximity(&doc, &query, term_b, max_distance, case_sensitive)?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&hits)?);
                    } else if !cli.quiet {
                        println!("Found {} proximity match(es)", hits.len());
                        for h in &hits {
                            println!(
                                "  [Page {}, distance {}]: {}",
                                h.page_index + 1,
                                h.word_distance,
                                h.context_snippet
                            );
                        }
                    }
                } else if all_sources {
                    let hits = search_document_all_sources(
                        &doc,
                        &query,
                        regex,
                        case_sensitive,
                        whole_word,
                    )?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&hits)?);
                    } else if !cli.quiet {
                        println!("Found {} match(es) across all sources", hits.len());
                        for h in &hits {
                            println!("  [{:?}] {}: {}", h.source, h.label, h.context_snippet);
                        }
                    }
                } else {
                    let hits = search_document_with_options(
                        &doc,
                        &query,
                        regex,
                        case_sensitive,
                        whole_word,
                    )?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&hits)?);
                    } else if !cli.quiet {
                        println!("Found {} match(es)", hits.len());
                        for h in &hits {
                            println!("  [Page {}]: {}", h.page_index + 1, h.context_snippet);
                        }
                    }
                }
            }
        }

        Commands::Js {
            input,
            eval,
            calculate_all,
            output,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let mut ctx = JsExecutionContext::new();
            ctx.sync_from_document(&doc)?;

            // Run document-level scripts if any
            let doc_scripts = get_document_javascript(&doc)?;
            let scripts_count = doc_scripts.len();
            for (name, s) in doc_scripts {
                execute_script(&mut ctx, &s)?;
                if !cli.json && !cli.quiet {
                    println!("Executed document script '{}'", name);
                }
            }

            let eval_result = if let Some(code) = eval {
                let res = execute_script(&mut ctx, &code)?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else if !cli.quiet {
                    println!("Result: {:?}", res);
                }
                Some(res)
            } else {
                None
            };

            let calc_count = if calculate_all {
                let count = execute_all_field_calculations(&mut ctx)?;
                if !cli.json && !cli.quiet {
                    println!("Calculated {} form field(s)", count);
                }
                Some(count)
            } else {
                None
            };

            if !cli.json && !cli.quiet {
                for msg in &ctx.console_log {
                    println!("[JS Console] {}", msg);
                }
            }

            if let Some(ref out_path) = output {
                ctx.sync_to_document(&mut doc)?;
                doc.save_to_file(out_path)?;
                if !cli.json && !cli.quiet {
                    println!("Updated PDF saved to {}", out_path.display());
                }
            }

            if cli.json && eval_result.is_none() {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "success",
                        "scripts_executed": scripts_count,
                        "calculations_run": calc_count,
                        "console_log": ctx.console_log,
                        "output": output.as_ref().map(|p| p.to_string_lossy().to_string()),
                    })
                );
            }
        }

        Commands::ScanCleanup {
            inputs,
            output,
            no_deskew,
            no_crop,
            binarize,
        } => {
            let mut images = Vec::new();
            for p in &inputs {
                let img = image::open(p)?.to_rgba8();
                images.push(img);
            }

            let config = ScannerJobConfig {
                auto_deskew: !no_deskew,
                auto_crop: !no_crop,
                binarize,
                ..Default::default()
            };

            let doc = batch_scan_to_pdf(&images, &config)?;
            doc.save_to_file(&output)?;
            if !cli.quiet {
                println!(
                    "Processed {} scanned page(s) -> {}",
                    inputs.len(),
                    output.display()
                );
            }
        }

        Commands::Print {
            input,
            output,
            pages,
            booklet,
            nup,
            submit,
            printer,
            copies,
        } => {
            if submit {
                ravpdf_tools::submit_pdf_to_os_printer(&input, printer.as_deref(), copies)?;
                if !cli.quiet {
                    println!(
                        "Submitted '{}' ({} copy/copies) to OS print spooler",
                        input.display(),
                        copies.max(1)
                    );
                }
            }
            if let Some(out_path) = output {
                let doc = PdfDocument::load_from_file(&input)?;
                let layout_mode = if booklet {
                    PrintLayoutMode::Booklet {
                        binding: BookletBinding::LeftToRight,
                        subset: ravpdf_tools::BookletSubset::BothSides,
                    }
                } else if let Some(n) = nup {
                    let nup_count = match n {
                        2 => NUpCount::TwoUp,
                        4 => NUpCount::FourUp,
                        6 => NUpCount::SixUp,
                        9 => NUpCount::NineUp,
                        16 => NUpCount::SixteenUp,
                        _ => NUpCount::TwoUp,
                    };
                    PrintLayoutMode::NUp {
                        count: nup_count,
                        order: NUpOrder::Horizontal,
                        draw_border: true,
                    }
                } else {
                    PrintLayoutMode::Standard
                };
                let config = PrintJobConfig {
                    page_range_str: pages,
                    layout_mode,
                    ..Default::default()
                };

                let ps = generate_postscript(&doc, &config)?;
                fs::write(&out_path, ps)?;
                if !cli.quiet {
                    println!("PostScript print job written to {}", out_path.display());
                }
            } else if !submit {
                return Err(anyhow!(
                    "Either --output <file.ps> or --submit is required for 'ravpdf print'"
                ));
            }
        }

        Commands::Plugins {
            wasm,
            export,
            args,
            max_fuel,
            max_memory_mb,
        } => {
            if let Some(wasm_path) = wasm {
                let wasm_bytes = fs::read(&wasm_path)?;
                let limits = ravpdf_tools::WasmExecutionLimits {
                    max_fuel,
                    max_memory_bytes: max_memory_mb.saturating_mul(1024 * 1024),
                };
                let runtime = ravpdf_tools::WasmPluginRuntime::from_bytes(&wasm_bytes, limits)?;
                let result = if let Some(arg_str) = args {
                    let parts: Vec<&str> = arg_str.split(',').map(str::trim).collect();
                    if parts.len() != 2 {
                        return Err(anyhow!(
                            "--args expects exactly two comma-separated i32 values (e.g. '19,23')"
                        ));
                    }
                    let a: i32 = parts[0]
                        .parse()
                        .map_err(|_| anyhow!("Invalid i32 argument '{}'", parts[0]))?;
                    let b: i32 = parts[1]
                        .parse()
                        .map_err(|_| anyhow!("Invalid i32 argument '{}'", parts[1]))?;
                    runtime.call_i32_i32_to_i32(&export, a, b)?
                } else {
                    runtime.call_i32(&export)?
                };
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "wasm": wasm_path.display().to_string(),
                            "export": export,
                            "result": result,
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "WASM '{}' -> {}() = {}",
                        wasm_path.display(),
                        export,
                        result
                    );
                }
            } else {
                let mut registry = PluginRegistry::new();
                let sample = Box::new(SampleWatermarkPlugin::new());
                let permissions = [
                    PluginPermission::UiExtension,
                    PluginPermission::DocumentTransform,
                ];
                registry.register_plugin(sample, &permissions)?;

                let plugins = registry.list_plugins();
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&plugins)?);
                } else if !cli.quiet {
                    println!("=== Registered RavPDF Extensions ===");
                    for p in plugins {
                        println!("ID: {}", p.manifest.id);
                        println!("Name: {}", p.manifest.name);
                        println!(
                            "Version: {} (Min RavPDF: {})",
                            p.manifest.version, p.manifest.min_ravpdf_version
                        );
                        println!("Author: {}", p.manifest.author);
                        println!("Description: {}", p.manifest.description);
                        println!("Enabled: {}", p.enabled);
                        println!("Permissions: {:?}", p.granted_permissions);
                        println!("------------------------------------");
                    }
                }
            }
        }

        Commands::Form { action } => match action {
            FormCommands::Export {
                input,
                output,
                format,
            } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let fmt = parse_form_format(&format).unwrap_or(FormDataFormat::Json);
                let exported = export_form_data(&doc, fmt)?;
                fs::write(&output, exported)?;
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "format": format!("{:?}", fmt),
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!("Exported form data ({:?}) to {}", fmt, output.display());
                }
            }

            FormCommands::Import {
                input,
                data,
                output,
                format,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let raw_data = fs::read_to_string(&data)?;
                let fmt = format
                    .as_deref()
                    .and_then(parse_form_format)
                    .or_else(|| {
                        let ext = data.extension().and_then(|e| e.to_str()).unwrap_or("");
                        parse_form_format(ext)
                    })
                    .unwrap_or(FormDataFormat::Json);
                let updated = import_form_data(&mut doc, &raw_data, fmt)?;
                doc.save_to_file(&output)?;
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "fields_updated": updated,
                            "format": format!("{:?}", fmt),
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Imported {} form field(s) ({:?}) -> {}",
                        updated,
                        fmt,
                        output.display()
                    );
                }
            }

            FormCommands::AutoDetect {
                input,
                output,
                page,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let total_pages = doc.page_count();
                let pages_to_check: Vec<usize> = if let Some(p) = page {
                    if p >= 1 && p <= total_pages {
                        vec![p - 1]
                    } else {
                        eprintln!("Error: page number out of range (1-{})", total_pages);
                        std::process::exit(1);
                    }
                } else {
                    (0..total_pages).collect()
                };

                let mut detected_count = 0;
                for p_idx in pages_to_check {
                    let detected = auto_detect_form_fields(&doc, p_idx)?;
                    let count = detected.len();
                    apply_auto_detected_fields(&mut doc, p_idx, &detected)?;
                    detected_count += count;
                }
                doc.save_to_file(&output)?;

                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "fields_detected": detected_count,
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Auto-detected and applied {} form field(s) -> {}",
                        detected_count,
                        output.display()
                    );
                }
            }

            FormCommands::TabOrder {
                input,
                output,
                order,
                page,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let total_pages = doc.page_count();
                let tab_order = parse_tab_order(&order);
                let pages_to_check: Vec<usize> = if let Some(p) = page {
                    if p >= 1 && p <= total_pages {
                        vec![p - 1]
                    } else {
                        eprintln!("Error: page number out of range (1-{})", total_pages);
                        std::process::exit(1);
                    }
                } else {
                    (0..total_pages).collect()
                };

                for p_idx in pages_to_check {
                    apply_page_tab_order(&mut doc, p_idx, tab_order)?;
                }
                doc.save_to_file(&output)?;

                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "tab_order": format!("{:?}", tab_order),
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Applied {:?} tab order and saved to {}",
                        tab_order,
                        output.display()
                    );
                }
            }
        },

        Commands::Media { action } => match action {
            MediaCommands::Embed {
                input,
                output,
                media,
                page,
                rect,
                autoplay,
                loop_playback,
                poster,
                title,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let p_idx = page.saturating_sub(1);
                let parsed_rect = parse_rect(&rect).unwrap_or([72.0, 400.0, 360.0, 600.0]);
                let poster_bytes = if let Some(p) = poster {
                    Some(fs::read(p)?)
                } else {
                    None
                };

                let content = if media.starts_with("http://") || media.starts_with("https://") {
                    let mime = if media.ends_with(".mp3") || media.ends_with(".aac") {
                        "audio/mpeg".to_string()
                    } else {
                        "video/mp4".to_string()
                    };
                    MediaContent::ExternalUrl {
                        url: media.clone(),
                        mime_type: mime,
                    }
                } else {
                    let media_path = PathBuf::from(&media);
                    let file_bytes = fs::read(&media_path)?;
                    let fname = media_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("media.mp4")
                        .to_string();
                    let mime = if fname.ends_with(".mp3") || fname.ends_with(".aac") {
                        "audio/mpeg".to_string()
                    } else {
                        "video/mp4".to_string()
                    };
                    MediaContent::Embedded {
                        data: file_bytes,
                        mime_type: mime,
                        filename: fname,
                    }
                };

                let config = RichMediaConfig {
                    title,
                    content,
                    rect: parsed_rect,
                    poster_image: poster_bytes,
                    auto_play: autoplay,
                    loop_playback,
                    show_controls: true,
                    volume: 1.0,
                    activation: if autoplay {
                        RichMediaActivation::PageVisible
                    } else {
                        RichMediaActivation::UserClick
                    },
                    deactivation: RichMediaDeactivation::PageClose,
                };

                let annot_id = add_rich_media_annotation(&mut doc, p_idx, &config)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "annotation_id": format!("{} {}", annot_id.number, annot_id.generation),
                            "page": page,
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Embedded rich media annotation ({:?}) on page {} -> {}",
                        annot_id,
                        page,
                        output.display()
                    );
                }
            }

            MediaCommands::List { input, page } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let total_pages = doc.page_count();
                let pages_to_check: Vec<usize> = if let Some(p) = page {
                    if p >= 1 && p <= total_pages {
                        vec![p - 1]
                    } else {
                        eprintln!("Error: page number out of range (1-{})", total_pages);
                        std::process::exit(1);
                    }
                } else {
                    (0..total_pages).collect()
                };

                let mut all_media = Vec::new();
                for p in pages_to_check {
                    let annots = get_rich_media_annotations(&doc, p)?;
                    for a in annots {
                        all_media.push((p + 1, a));
                    }
                }

                if cli.json {
                    let json: Vec<_> = all_media
                        .iter()
                        .map(|(p, a)| {
                            serde_json::json!({
                                "page": p,
                                "id": format!("{} {}", a.id.number, a.id.generation),
                                "title": a.title,
                                "rect": a.rect,
                                "is_embedded": a.is_embedded,
                                "external_url": a.external_url,
                                "mime_type": a.mime_type,
                                "auto_play": a.auto_play,
                                "loop": a.loop_playback,
                                "volume": a.volume,
                            })
                        })
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&json)?);
                } else if !cli.quiet {
                    println!(
                        "=== Rich Media Annotations (Total: {}) ===",
                        all_media.len()
                    );
                    for (p, a) in all_media {
                        let src = if a.is_embedded {
                            "Embedded Stream"
                        } else {
                            a.external_url.as_deref().unwrap_or("URL")
                        };
                        println!(
                            "Page {}: \"{}\" [{}] (ID {:?}) - {}",
                            p, a.title, a.mime_type, a.id, src
                        );
                    }
                }
            }

            MediaCommands::Extract {
                input,
                page,
                index,
                output,
            } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let p_idx = page.saturating_sub(1);
                let annots = get_rich_media_annotations(&doc, p_idx)?;
                if let Some(target) = annots.get(index) {
                    if let Some(bytes) = extract_rich_media_content(&doc, target.id)? {
                        fs::write(&output, bytes)?;
                        if !cli.quiet {
                            println!("Extracted media stream to {}", output.display());
                        }
                    } else {
                        eprintln!("Error: Annotation does not contain an embedded stream (may be external URL)");
                        std::process::exit(1);
                    }
                } else {
                    eprintln!(
                        "Error: Annotation index {} out of range (found {} on page {})",
                        index,
                        annots.len(),
                        page
                    );
                    std::process::exit(1);
                }
            }
        },

        Commands::ThreeD { action } => match action {
            ThreeDCommands::Embed {
                input,
                output,
                model,
                page,
                rect,
                render_mode,
                lighting,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let p_idx = page.saturating_sub(1);
                let parsed_rect = parse_rect(&rect).unwrap_or([72.0, 300.0, 400.0, 600.0]);
                let model_bytes = fs::read(&model)?;
                let ext = model.extension().and_then(|e| e.to_str()).unwrap_or("");
                let fmt = if ext.eq_ignore_ascii_case("prc") {
                    ThreeDFormat::Prc
                } else {
                    ThreeDFormat::U3d
                };

                let render_m = parse_render_mode(&render_mode);
                let light_p = parse_lighting(&lighting);

                let view = ThreeDView {
                    render_mode: render_m,
                    lighting: light_p,
                    ..Default::default()
                };

                let config = ThreeDConfig {
                    format: fmt,
                    model_data: model_bytes,
                    rect: parsed_rect,
                    views: vec![view],
                    default_view_index: 0,
                    model_tree: None,
                };

                let annot_id = add_3d_annotation(&mut doc, p_idx, &config)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "annotation_id": format!("{} {}", annot_id.number, annot_id.generation),
                            "format": format!("{:?}", fmt),
                            "page": page,
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Embedded 3D model ({:?}) annotation ({:?}) on page {} -> {}",
                        fmt,
                        annot_id,
                        page,
                        output.display()
                    );
                }
            }

            ThreeDCommands::List { input, page } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let total_pages = doc.page_count();
                let pages_to_check: Vec<usize> = if let Some(p) = page {
                    if p >= 1 && p <= total_pages {
                        vec![p - 1]
                    } else {
                        eprintln!("Error: page number out of range (1-{})", total_pages);
                        std::process::exit(1);
                    }
                } else {
                    (0..total_pages).collect()
                };

                let mut all_3d = Vec::new();
                for p in pages_to_check {
                    let annots = get_3d_annotations(&doc, p)?;
                    for a in annots {
                        all_3d.push((p + 1, a));
                    }
                }

                if cli.json {
                    let json: Vec<_> = all_3d
                        .iter()
                        .map(|(p, a)| {
                            serde_json::json!({
                                "page": p,
                                "id": format!("{} {}", a.id.number, a.id.generation),
                                "format": format!("{:?}", a.format),
                                "rect": a.rect,
                                "views_count": a.views_count,
                                "stream_size_bytes": a.stream_size_bytes,
                            })
                        })
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&json)?);
                } else if !cli.quiet {
                    println!("=== 3D Annotations (Total: {}) ===", all_3d.len());
                    for (p, a) in all_3d {
                        println!(
                            "Page {}: {:?} model [{} bytes] (ID {:?})",
                            p, a.format, a.stream_size_bytes, a.id
                        );
                    }
                }
            }

            ThreeDCommands::Extract {
                input,
                page,
                index,
                output,
            } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let p_idx = page.saturating_sub(1);
                let annots = get_3d_annotations(&doc, p_idx)?;
                if let Some(target) = annots.get(index) {
                    if let Some(bytes) = extract_3d_stream(&doc, target.id)? {
                        fs::write(&output, &bytes)?;
                        if !cli.quiet {
                            println!(
                                "Extracted 3D stream ({} bytes) to {}",
                                bytes.len(),
                                output.display()
                            );
                        }
                    } else {
                        eprintln!("Error: 3D stream not found on annotation");
                        std::process::exit(1);
                    }
                } else {
                    eprintln!(
                        "Error: Annotation index {} out of range (found {} on page {})",
                        index,
                        annots.len(),
                        page
                    );
                    std::process::exit(1);
                }
            }
        },

        Commands::Batch { action } => match action {
            BatchCommands::Run {
                inputs,
                sequence,
                output,
            } => {
                let recipe_str = fs::read_to_string(&sequence)?;
                let seq: ActionSequence = serde_json::from_str(&recipe_str)
                    .map_err(|e| anyhow!("Failed to parse ActionSequence JSON: {}", e))?;
                fs::create_dir_all(&output)?;

                let job = BatchJob {
                    input_files: inputs.clone(),
                    output_directory: output.clone(),
                    actions: seq.actions,
                };

                if !cli.json && !cli.quiet {
                    println!("=== Action Wizard Batch Runner ===");
                    println!("Sequence: \"{}\"", seq.name);
                    println!("Description: {}", seq.description);
                    println!(
                        "Files: {} -> Destination: {}",
                        inputs.len(),
                        output.display()
                    );
                }

                let result = execute_batch_cancellable(
                    &job,
                    None,
                    Some(&|current, total, file| {
                        if !cli.json && !cli.quiet {
                            let fname = file.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                            println!("[{}/{}] Processing: {}", current, total, fname);
                        }
                    }),
                );

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&result)?);
                } else if !cli.quiet {
                    println!("\n=== Execution Summary ===");
                    println!("Total Files: {}", result.total_files);
                    println!("Succeeded: {}", result.successful_files);
                    println!("Failed: {}", result.failed_files);
                    if result.cancelled {
                        println!("Status: CANCELLED");
                    }
                    for item in &result.details {
                        let fname = item
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("?");
                        if item.success {
                            println!("  [OK] {}", fname);
                        } else {
                            println!(
                                "  [FAIL] {} - {}",
                                fname,
                                item.error_message.as_deref().unwrap_or("Error")
                            );
                        }
                    }
                }
            }

            BatchCommands::Template { name, output } => {
                let template = match name.to_lowercase().as_str() {
                    "archive" | "archiving" => ActionSequence::template_prepare_for_archiving(),
                    "web" | "web-optimize" => ActionSequence::template_optimize_for_web(),
                    _ => ActionSequence::template_prepare_for_distribution(),
                };
                let json = serde_json::to_string_pretty(&template)?;
                fs::write(&output, json)?;
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "template": template.name,
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Saved \"{}\" template recipe to {}",
                        template.name,
                        output.display()
                    );
                }
            }
        },

        Commands::Ocr {
            input,
            output,
            lang,
            mode,
            dpi,
            no_rotate,
            pages,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let page_indices: Option<Vec<usize>> = pages.map(|p_str| {
                p_str
                    .split(',')
                    .filter_map(|s| s.trim().parse::<usize>().ok().map(|n| n.saturating_sub(1)))
                    .collect()
            });

            let out_mode = match mode.to_lowercase().as_str() {
                "exact" | "searchable-image-exact" => OcrOutputMode::SearchableImageExact,
                "editable" | "editable-text" => OcrOutputMode::EditableText,
                _ => OcrOutputMode::SearchableImage,
            };

            let config = OcrConfig {
                language: lang.clone(),
                output_mode: out_mode,
                dpi,
                auto_rotate: !no_rotate,
                ..Default::default()
            };

            let result = perform_ocr_document(&mut doc, &config, page_indices.as_deref())?;
            doc.save_to_file(&output)?;

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else if !cli.quiet {
                println!("Successfully performed OCR on '{}'", input.display());
                println!("  Processed pages: {}", result.pages.len());
                println!("  Total words recognized: {}", result.total_words);
                println!(
                    "  Average confidence: {:.1}%",
                    result.average_confidence * 100.0
                );
                println!("  Uncertain words: {}", result.total_uncertain_words);
                println!("  Saved searchable PDF to '{}'", output.display());
            }
        }

        Commands::Sign {
            input,
            output,
            signer,
            org,
            email,
            reason,
            location,
            page,
            visible,
            certify,
            permission,
            ltv,
            p12,
            export_p12,
            p12_password,
            tsa_url,
        } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let curr_page = page.saturating_sub(1);
            let rect = if visible {
                Some([72.0, 72.0, 260.0, 130.0])
            } else {
                None
            };
            let digital_id = if let Some(ref p12_path) = p12 {
                let bytes = fs::read(p12_path)?;
                DigitalId::from_rfc7292_pkcs12(&bytes, &p12_password)?
            } else {
                DigitalId::generate(&signer, &org, &email, 365)?
            };
            if let Some(ref out_p12) = export_p12 {
                let p12_bytes = digital_id.to_rfc7292_pkcs12(&p12_password)?;
                fs::write(out_p12, p12_bytes)?;
            }

            let doc_mdp_perm = match permission.to_ascii_lowercase().as_str() {
                "form-filling" | "forms" => DocMdpPermission::FormFilling,
                "annotations" | "annot" => DocMdpPermission::AnnotationsAndFormFilling,
                _ => DocMdpPermission::NoChanges,
            };

            let opts = SigningOptions {
                field_name: "Signature1".to_string(),
                reason: reason.clone(),
                location: location.clone(),
                contact_info: Some(digital_id.email.clone()),
                rect,
                is_certification: certify,
                certification_permission: if certify { Some(doc_mdp_perm) } else { None },
                embed_ltv: ltv,
            };

            let signed_bytes = sign_pdf_document_advanced(doc, curr_page, &digital_id, &opts)?;
            fs::write(&output, &signed_bytes)?;

            let mut tsr_output: Option<String> = None;
            if let Some(ref url) = tsa_url {
                use sha2::{Digest, Sha256};
                let digest: [u8; 32] = Sha256::digest(&signed_bytes).into();
                let tsr = ltv_client::request_rfc3161_timestamp(url, &digest, None, 15)?;
                let tsr_path = output.with_extension("tsr");
                fs::write(&tsr_path, tsr)?;
                tsr_output = Some(tsr_path.display().to_string());
            }

            if cli.json {
                let info = serde_json::json!({
                    "status": "success",
                    "signer": digital_id.common_name,
                    "organization": digital_id.organization,
                    "email": digital_id.email,
                    "reason": reason,
                    "location": location,
                    "page": page,
                    "visible": visible,
                    "is_certification": certify,
                    "certification_permission": if certify { Some(doc_mdp_perm.description()) } else { None },
                    "has_ltv": ltv,
                    "p12_imported": p12.is_some(),
                    "p12_exported": export_p12.as_ref().map(|p| p.display().to_string()),
                    "tsa_response": tsr_output,
                    "output": output.display().to_string(),
                });
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else if !cli.quiet {
                println!(
                    "Successfully digitally signed document '{}'",
                    input.display()
                );
                println!("  Signer: {}", digital_id.common_name);
                println!("  Organization: {}", digital_id.organization);
                println!("  Reason: {}", reason);
                println!("  Location: {}", location);
                println!(
                    "  Certification (DocMDP): {}",
                    if certify {
                        doc_mdp_perm.description()
                    } else {
                        "None (Approval Signature)"
                    }
                );
                println!(
                    "  Long-Term Validation (LTV /DSS): {}",
                    if ltv { "Embedded" } else { "No" }
                );
                println!("  Standard: ISO 32000-1 Section 12.8 / PKCS#7 detached");
                println!("  Saved signed PDF to '{}'", output.display());
            }
        }

        Commands::Preflight {
            input,
            profile,
            fix,
            output,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let p_enum = match profile.to_lowercase().as_str() {
                "pdfa1b" | "pdfa-1b" | "pdf/a-1b" => PreflightProfile::PdfA1b,
                "print" | "printproduction" => PreflightProfile::PrintProduction,
                "quality" | "generalquality" => PreflightProfile::GeneralQuality,
                _ => {
                    return Err(anyhow!(
                        "Unknown preflight profile '{}'. Expected one of: pdfa1b, print, quality",
                        profile
                    ));
                }
            };

            let report = run_preflight(&doc, p_enum);

            let mut fixup_summary = None;
            if fix {
                let out_path = output
                    .ok_or_else(|| anyhow!("--output path is required when --fix is specified"))?;
                let summary = execute_preflight_fixup(&mut doc, PreflightFixup::FixAll)?;
                doc.save_to_file(&out_path)?;
                fixup_summary = Some(summary);
            }

            if cli.json {
                let mut val = serde_json::to_value(&report)?;
                if let Some(ref s) = fixup_summary {
                    val["fixup_applied"] = serde_json::Value::String(s.clone());
                }
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else if !cli.quiet {
                println!(
                    "Preflight Audit for '{}' [{}]",
                    input.display(),
                    p_enum.display_name()
                );
                println!(
                    "  Status: {}",
                    if report.is_compliant {
                        "✓ COMPLIANT"
                    } else {
                        "✗ NON-COMPLIANT"
                    }
                );
                println!(
                    "  Passed: {}, Warnings: {}, Errors: {}",
                    report.total_passed, report.total_warnings, report.total_errors
                );
                for c in &report.checks {
                    let mark = if c.passed { "✓" } else { "✗" };
                    println!("    {} [{}] {}: {}", mark, c.category, c.title, c.details);
                }
                if let Some(ref s) = fixup_summary {
                    println!("\n  Fixups applied: {}", s);
                }
            }

            if !report.is_compliant {
                std::process::exit(1);
            }
        }

        Commands::Color { action } => match action {
            ColorCommands::EmbedOutputIntent {
                input,
                output,
                profile,
                condition,
                registry,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let p_enum = match profile.to_lowercase().as_str() {
                    "srgb" => StandardIccProfile::SRgb,
                    "adobergb" | "adobe" => StandardIccProfile::AdobeRgb1998,
                    "p3" | "displayp3" => StandardIccProfile::DisplayP3,
                    "fogra39" => StandardIccProfile::FOGRA39,
                    "gracol" => StandardIccProfile::GRACoL2006,
                    "japancolor" | "japan" => StandardIccProfile::JapanColor2001Coated,
                    "dotgain20" | "dotgain" => StandardIccProfile::DotGain20,
                    _ => StandardIccProfile::USWebCoatedSWOP,
                };

                let oi_id = embed_output_intent(&mut doc, p_enum, &condition, &registry)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    let info = serde_json::json!({
                        "status": "success",
                        "profile": p_enum.display_name(),
                        "condition": condition,
                        "registry": registry,
                        "output_intent_id": oi_id.to_string(),
                        "output": output.display().to_string(),
                    });
                    println!("{}", serde_json::to_string_pretty(&info)?);
                } else if !cli.quiet {
                    println!(
                        "Successfully embedded Output Intent in '{}'",
                        input.display()
                    );
                    println!("  Profile: {}", p_enum.display_name());
                    println!("  Condition: {}", condition);
                    println!("  Registry: {}", registry);
                    println!("  Saved PDF to '{}'", output.display());
                }
            }

            ColorCommands::ListOutputIntents { input } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let intents = get_output_intents(&doc)?;

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&intents)?);
                } else if !cli.quiet {
                    println!("Output Intents in '{}':", input.display());
                    if intents.is_empty() {
                        println!("  (No output intents configured)");
                    } else {
                        for (i, oi) in intents.iter().enumerate() {
                            println!("  {}. Subtype: {}", i + 1, oi.subtype);
                            println!("     Condition: {}", oi.output_condition_identifier);
                            println!("     Registry: {}", oi.registry_name);
                            if let Some(ref inf) = oi.info {
                                println!("     Info: {}", inf);
                            }
                        }
                    }
                }
            }

            ColorCommands::Convert {
                input,
                output,
                target,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let modified = convert_document_colors(&mut doc, &target)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    let info = serde_json::json!({
                        "status": "success",
                        "target_color_space": target,
                        "modified_streams": modified,
                        "output": output.display().to_string(),
                    });
                    println!("{}", serde_json::to_string_pretty(&info)?);
                } else if !cli.quiet {
                    println!("Converted document colors for '{}'", input.display());
                    println!("  Target Color Space: {}", target);
                    println!("  Modified Content Streams: {}", modified);
                    println!("  Saved converted PDF to '{}'", output.display());
                }
            }
        },

        Commands::Prepress { action } => match action {
            PrepressCommands::Marks {
                input,
                output,
                trim,
                bleed,
                registration,
                color_bars,
                info,
                slug_margin,
                bleed_offset,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let cfg = PrinterMarksConfig {
                    trim_marks: trim,
                    bleed_marks: bleed,
                    registration_marks: registration,
                    color_bars,
                    page_information: info,
                    slug_margin,
                    bleed_offset,
                    ..Default::default()
                };
                let pages_marked = add_printer_marks(&mut doc, &cfg)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    let res = serde_json::json!({
                        "status": "success",
                        "pages_marked": pages_marked,
                        "slug_margin": slug_margin,
                        "bleed_offset": bleed_offset,
                        "output": output.display().to_string(),
                    });
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else if !cli.quiet {
                    println!("Added prepress printer marks to '{}'", input.display());
                    println!("  Pages Marked: {}", pages_marked);
                    println!(
                        "  Slug Margin: {} pt, Bleed Offset: {} pt",
                        slug_margin, bleed_offset
                    );
                    println!("  Saved marked PDF to '{}'", output.display());
                }
            }

            PrepressCommands::Inks { input } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let inks = get_document_inks(&doc);

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&inks)?);
                } else if !cli.quiet {
                    println!("Document Ink Plates in '{}':", input.display());
                    for (i, ink) in inks.iter().enumerate() {
                        let kind = if ink.is_spot {
                            "Spot Plate"
                        } else {
                            "Process Plate"
                        };
                        println!(
                            "  {}. {} [{}] CMYK: ({:.2}, {:.2}, {:.2}, {:.2})",
                            i + 1,
                            ink.name,
                            kind,
                            ink.process_cmyk.0,
                            ink.process_cmyk.1,
                            ink.process_cmyk.2,
                            ink.process_cmyk.3
                        );
                    }
                }
            }

            PrepressCommands::Flatten {
                input,
                output,
                balance,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let cfg = TransparencyFlattenConfig {
                    raster_vector_balance: balance,
                    ..Default::default()
                };
                let rep = flatten_document_transparency(&mut doc, &cfg)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else if !cli.quiet {
                    println!("Flattened document transparency in '{}'", input.display());
                    println!("  ExtGState Flattened: {}", rep.extgstate_flattened);
                    println!("  Transparency Groups Removed: {}", rep.groups_removed);
                    println!("  Pages Processed: {}", rep.total_pages_processed);
                    println!("  Saved flattened PDF to '{}'", output.display());
                }
            }

            PrepressCommands::Trap {
                input,
                output,
                trap_width,
                black_width,
                name,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                if let Some(out) = output {
                    let preset = TrapPreset {
                        name: name.unwrap_or_else(|| "Prepress Trap Preset".into()),
                        trap_width: trap_width.unwrap_or(0.25),
                        black_width: black_width.unwrap_or(0.50),
                        ..Default::default()
                    };
                    set_trap_presets(&mut doc, std::slice::from_ref(&preset))?;
                    doc.save_to_file(&out)?;

                    if cli.json {
                        let res = serde_json::json!({
                            "status": "success",
                            "preset": preset,
                            "output": out.display().to_string(),
                        });
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else if !cli.quiet {
                        println!("Configured trap preset in '{}'", input.display());
                        println!("  Name: {}", preset.name);
                        println!(
                            "  Trap Width: {} pt, Black Width: {} pt",
                            preset.trap_width, preset.black_width
                        );
                        println!("  Saved PDF to '{}'", out.display());
                    }
                } else {
                    let presets = get_trap_presets(&doc);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&presets)?);
                    } else if !cli.quiet {
                        println!("Trap Presets in '{}':", input.display());
                        for (i, p) in presets.iter().enumerate() {
                            println!(
                                "  {}. '{}': trap_width={} pt, black_width={} pt",
                                i + 1,
                                p.name,
                                p.trap_width,
                                p.black_width
                            );
                        }
                    }
                }
            }
        },

        Commands::Standards { action } => match action {
            StandardsCommands::Convert {
                input,
                output,
                format,
                icc,
                with_pdfua,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let std_enum = parse_standard_format(&format)?;

                let icc_enum = match icc.to_lowercase().as_str() {
                    "swop" => StandardIccProfile::USWebCoatedSWOP,
                    "fogra39" | "fogra" => StandardIccProfile::FOGRA39,
                    "gracol" => StandardIccProfile::GRACoL2006,
                    "japancolor" | "japan" => StandardIccProfile::JapanColor2001Coated,
                    _ if std_enum.is_pdf_x() => StandardIccProfile::USWebCoatedSWOP,
                    _ => StandardIccProfile::SRgb,
                };

                let cfg = StandardConversionConfig {
                    target: std_enum,
                    icc_profile: icc_enum,
                    ..Default::default()
                };

                let rep = if with_pdfua {
                    convert_to_pdfa_and_pdfua(&mut doc, &cfg, "Accessible Document", "en-US")?
                } else {
                    convert_to_standard(&mut doc, &cfg)?
                };
                doc.save_to_file(&output)?;

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else if !cli.quiet {
                    println!(
                        "Converted document to standard '{}'",
                        std_enum.display_name()
                    );
                    println!(
                        "  Version: %PDF-{}.{}",
                        rep.target_version.0, rep.target_version.1
                    );
                    for a in &rep.actions_applied {
                        println!("  • {}", a);
                    }
                    println!("  Saved compliant PDF to '{}'", output.display());
                }
            }

            StandardsCommands::Validate {
                input,
                format,
                with_pdfua,
            } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let std_enum = parse_standard_format(&format)?;

                let rep = if with_pdfua {
                    validate_pdfa_and_pdfua(&doc, std_enum)
                } else {
                    validate_standard_compliance(&doc, std_enum)
                };

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else if !cli.quiet {
                    let status = if rep.is_compliant {
                        "COMPLIANT"
                    } else {
                        "NON-COMPLIANT"
                    };
                    println!(
                        "Standards Compliance Audit for '{}': {}",
                        std_enum.display_name(),
                        status
                    );
                    for check in &rep.checks {
                        let sym = if check.passed { "✓ PASS" } else { "✗ FAIL" };
                        println!("  {} [{}]: {}", sym, check.code, check.description);
                        println!("     Details: {}", check.details);
                    }
                }

                if !rep.is_compliant {
                    std::process::exit(1);
                }
            }
        },

        Commands::TextSpans { input, page } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let page_idx = page.saturating_sub(1);
            let spans = extract_page_text_spans(&doc, page_idx)?;

            if cli.json {
                let json_spans: Vec<_> = spans
                    .iter()
                    .map(|s| {
                        serde_json::json!({
                            "text": s.text,
                            "x": s.x,
                            "y": s.y,
                            "font_name": s.font_name,
                            "font_size": s.font_size,
                            "color": [s.color.0, s.color.1, s.color.2],
                            "char_spacing": s.char_spacing,
                            "word_spacing": s.word_spacing,
                        })
                    })
                    .collect();
                let json = serde_json::json!({
                    "path": input.to_string_lossy(),
                    "page": page,
                    "span_count": spans.len(),
                    "spans": json_spans,
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!("=== Extracted Text Spans (Page {}) ===", page);
                println!("Found {} text spans:", spans.len());
                for (i, span) in spans.iter().enumerate() {
                    println!(
                        "[{}] \"{}\" at ({:.1}, {:.1}) | Font: {} {:.1}pt | RGB: ({:.2}, {:.2}, {:.2})",
                        i + 1, span.text, span.x, span.y, span.font_name, span.font_size, span.color.0, span.color.1, span.color.2
                    );
                }
            }
        }

        Commands::EditText {
            input,
            output,
            page,
            find,
            replace,
            font,
            font_size,
            color,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let page_idx = page.saturating_sub(1);

            let parsed_color = color.and_then(|c_str| {
                let parts: Vec<&str> = c_str.split(',').collect();
                if parts.len() == 3 {
                    if let (Ok(r), Ok(g), Ok(b)) = (
                        parts[0].trim().parse::<f32>(),
                        parts[1].trim().parse::<f32>(),
                        parts[2].trim().parse::<f32>(),
                    ) {
                        return Some((r, g, b));
                    }
                }
                None
            });

            let count = replace_text_span_in_page(
                &mut doc,
                page_idx,
                &find,
                &replace,
                font.as_deref(),
                font_size,
                parsed_color,
            )?;

            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "find": find,
                    "replace": replace,
                    "font": font,
                    "replacements_count": count,
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Replaced {} occurrence(s) of '{}' with '{}' on page {}.",
                    count, find, replace, page
                );
                println!("Saved updated document to: {}", output.display());
            }
        }

        Commands::FromMarkdown {
            input,
            output,
            title,
            font_size,
            margin,
        } => {
            let md_content = fs::read_to_string(&input)?;
            let options = MarkdownPdfOptions {
                page_size: ravpdf_core::document::paper_sizes::A4,
                margin,
                base_font_size: font_size,
                line_spacing: font_size * 1.36,
                title,
                include_page_numbers: true,
            };

            let doc = create_pdf_from_markdown(&md_content, &options)?;
            let count = doc.page_count();
            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page_count": count,
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Generated {} page(s) PDF document from Markdown: {}",
                    count,
                    output.display()
                );
            }
        }

        Commands::Images { input, page } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            let pages_to_scan: Vec<usize> = match page {
                Some(p) if p >= 1 && p <= total_pages => vec![p - 1],
                Some(p) => return Err(anyhow!("Page {} out of range (1..={})", p, total_pages)),
                None => (0..total_pages).collect(),
            };

            let mut all_page_images = Vec::new();
            for p_idx in pages_to_scan {
                let images = extract_page_images(&doc, p_idx)?;
                for im in images {
                    all_page_images.push((p_idx + 1, im));
                }
            }

            if cli.json {
                let json_items: Vec<_> = all_page_images
                    .iter()
                    .map(|(p, im)| {
                        serde_json::json!({
                            "page": p,
                            "name": im.name,
                            "object_id": format!("{} {} R", im.obj_id.number, im.obj_id.generation),
                            "pixel_width": im.pixel_width,
                            "pixel_height": im.pixel_height,
                            "color_space": im.color_space,
                            "bits_per_component": im.bits_per_component,
                            "filter": im.filter,
                            "display": {
                                "x": im.display_x,
                                "y": im.display_y,
                                "width": im.display_width,
                                "height": im.display_height,
                                "rotation_deg": im.rotation_deg,
                                "flipped_h": im.flipped_h,
                                "flipped_v": im.flipped_v,
                                "opacity": im.opacity,
                                "clip_rect": im.clip_rect,
                            }
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&json_items)?);
            } else if !cli.quiet {
                println!("=== RavPDF Page Images ({}) ===", all_page_images.len());
                for (p, im) in &all_page_images {
                    println!(
                        "Page {}: /{:<6} | Pixels: {}x{} | Bounds: ({:.1}, {:.1}, {:.1}x{:.1} pt) | Color: {} ({}bpc) | Rot: {:.1}° | Opacity: {:.2}",
                        p, im.name, im.pixel_width, im.pixel_height, im.display_x, im.display_y, im.display_width, im.display_height, im.color_space, im.bits_per_component, im.rotation_deg, im.opacity
                    );
                }
            }
        }

        Commands::EditImage {
            input,
            output,
            page,
            name,
            replace,
            delete,
            position,
            size,
            rotate,
            flip_h,
            flip_v,
            crop,
            opacity,
            z_order,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            if delete {
                delete_page_image(&mut doc, page_idx, &name)?;
            } else {
                if let Some(ref rep_path) = replace {
                    replace_page_image_from_file(&mut doc, page_idx, &name, rep_path)?;
                }

                let parsed_pos = position.as_deref().and_then(|s| {
                    s.split_once(',').and_then(|(x, y)| {
                        if let (Ok(px), Ok(py)) = (x.trim().parse::<f64>(), y.trim().parse::<f64>())
                        {
                            Some((px, py))
                        } else {
                            None
                        }
                    })
                });

                let parsed_size = size.as_deref().and_then(|s| {
                    s.split_once(',').and_then(|(w, h)| {
                        if let (Ok(pw), Ok(ph)) = (w.trim().parse::<f64>(), h.trim().parse::<f64>())
                        {
                            Some((pw, ph))
                        } else {
                            None
                        }
                    })
                });

                if parsed_pos.is_some()
                    || parsed_size.is_some()
                    || rotate.is_some()
                    || flip_h
                    || flip_v
                {
                    let transform_opts = ImageTransformOptions {
                        position: parsed_pos,
                        size: parsed_size,
                        rotation_deg: rotate,
                        flip_h,
                        flip_v,
                        lock_aspect_ratio: false,
                    };
                    transform_page_image(&mut doc, page_idx, &name, &transform_opts)?;
                }

                if let Some(ref crop_str) = crop {
                    if let Some(cr) = parse_rect(crop_str) {
                        crop_page_image(&mut doc, page_idx, &name, cr)?;
                    }
                }

                if let Some(op) = opacity {
                    set_page_image_opacity(&mut doc, page_idx, &name, op)?;
                }

                if let Some(ref zo) = z_order {
                    let action = match zo.to_lowercase().as_str() {
                        "front" | "bringtofront" => ZOrderAction::BringToFront,
                        "back" | "sendtoback" => ZOrderAction::SendToBack,
                        "forward" | "moveforward" => ZOrderAction::MoveForward,
                        "backward" | "movebackward" => ZOrderAction::MoveBackward,
                        _ => ZOrderAction::BringToFront,
                    };
                    reorder_page_image(&mut doc, page_idx, &name, action)?;
                }
            }

            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "image": name,
                    "deleted": delete,
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Successfully updated image '/{}' on page {} -> {}",
                    name,
                    page,
                    output.display()
                );
            }
        }

        Commands::Stamp {
            input,
            output,
            page,
            stamp_type,
            author,
            dynamic,
            text,
            rect,
            tilt,
            opacity,
            note,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            let parsed_rect = parse_rect(&rect).unwrap_or([72.0, 650.0, 180.0, 56.0]);
            let s_type = StandardStamp::from_str_loose(&stamp_type);

            let config = StampConfig {
                stamp_type: s_type.clone(),
                rect: parsed_rect,
                author,
                dynamic_date: if dynamic {
                    Some(chrono::Utc::now())
                } else {
                    None
                },
                custom_text: text,
                color: None,
                opacity,
                rotation_deg: tilt,
                popup_note: note,
            };

            let stamp_id = add_stamp_annotation(&mut doc, page_idx, &config)?;
            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "stamp_type": s_type.pdf_name(),
                    "stamp_label": s_type.label(),
                    "object_id": format!("{} {} R", stamp_id.number, stamp_id.generation),
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Applied '{}' stamp on page {} -> {}",
                    s_type.label(),
                    page,
                    output.display()
                );
            }
        }

        Commands::Compare {
            original,
            modified,
            output,
        } => {
            let doc_a = PdfDocument::load_from_file(&original)?;
            let doc_b = PdfDocument::load_from_file(&modified)?;
            let report = compare_documents(&doc_a, &doc_b);

            if let Some(out_path) = &output {
                if out_path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                {
                    let name_a = original.file_name().unwrap_or_default().to_string_lossy();
                    let name_b = modified.file_name().unwrap_or_default().to_string_lossy();
                    let rep_doc = generate_comparison_pdf_report(&report, &name_a, &name_b)?;
                    rep_doc.save_to_file(out_path)?;
                    if !cli.json && !cli.quiet {
                        println!("Comparison report PDF generated: {}", out_path.display());
                    }
                } else if out_path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                {
                    let json = serde_json::to_string_pretty(&report)?;
                    fs::write(out_path, json)?;
                    if !cli.json && !cli.quiet {
                        println!("Comparison report JSON saved: {}", out_path.display());
                    }
                } else {
                    return Err(anyhow!(
                        "Unsupported comparison output extension for '{}'. Expected .pdf or .json",
                        out_path.display()
                    ));
                }
            }

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else if !cli.quiet
                && output.as_ref().map_or(true, |p| {
                    !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                })
            {
                println!("=== RavPDF Document Comparison ===");
                println!("Original: {}", original.display());
                println!("Modified: {}", modified.display());
                println!("Total Differences: {}", report.total_differences);
                println!(
                    "Status: {}",
                    if report.is_identical() {
                        "Identical"
                    } else {
                        "Differences Found"
                    }
                );
                for m in &report.metadata_diffs {
                    println!("Metadata: {}", m);
                }
                for p in &report.page_diffs {
                    if p.has_differences {
                        println!("Page {}: {}", p.page_number, p.summary);
                    }
                }
            }
        }

        Commands::ExtractImages {
            input,
            output,
            page,
        } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let page_idx = page.map(|p| p.saturating_sub(1));
            let saved = extract_all_images_to_dir(&doc, page_idx, &output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output_dir": output.to_string_lossy(),
                    "images_extracted": saved.len(),
                    "files": saved.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Extracted {} images into '{}'",
                    saved.len(),
                    output.display()
                );
            }
        }

        Commands::Convert {
            input,
            output,
            title,
            dpi,
        } => {
            let ext = input
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            let doc = match ext.as_str() {
                "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tiff" => create_pdf_from_images(
                    std::slice::from_ref(&input),
                    &ImagePdfOptions::default(),
                )?,
                "md" | "markdown" => {
                    let content = fs::read_to_string(&input)?;
                    let opts = MarkdownPdfOptions {
                        title: title.clone(),
                        ..Default::default()
                    };
                    create_pdf_from_markdown(&content, &opts)?
                }
                "rtf" => {
                    let content = fs::read_to_string(&input)?;
                    let opts = TextPdfOptions::default();
                    create_pdf_from_rtf(&content, &opts)?
                }
                "docx" | "doc" => {
                    let bytes = fs::read(&input)?;
                    ravpdf_tools::import_docx_from_bytes(
                        &bytes,
                        &ravpdf_tools::OfficeImportOptions::default(),
                    )?
                }
                "xlsx" | "xls" => {
                    let bytes = fs::read(&input)?;
                    ravpdf_tools::import_xlsx_from_bytes(
                        &bytes,
                        &ravpdf_tools::OfficeImportOptions::default(),
                    )?
                }
                "pptx" | "ppt" => {
                    let bytes = fs::read(&input)?;
                    ravpdf_tools::import_pptx_from_bytes(
                        &bytes,
                        &ravpdf_tools::OfficeImportOptions::default(),
                    )?
                }
                "svg" => {
                    let bytes = fs::read(&input)?;
                    ravpdf_tools::create_pdf_from_svg(&bytes, dpi)?
                }
                "html" | "htm" => {
                    let content = fs::read_to_string(&input)?;
                    let opts = TextPdfOptions::default();
                    ravpdf_tools::create_pdf_from_html(&content, &opts)?
                }
                _ => {
                    let content = fs::read_to_string(&input)?;
                    let opts = TextPdfOptions::default();
                    create_pdf_from_text(&content, &opts)?
                }
            };

            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "pages": doc.page_count(),
                    "status": "success",
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Converted '{}' -> '{}' ({} pages)",
                    input.display(),
                    output.display(),
                    doc.page_count()
                );
            }
        }

        Commands::Validate { input, standard } => {
            let doc = PdfDocument::load_from_file(&input)?;
            let std_enum = parse_standard_format(&standard)?;
            let rep = validate_standard_compliance(&doc, std_enum);

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else if !cli.quiet {
                let status = if rep.is_compliant {
                    "COMPLIANT"
                } else {
                    "NON-COMPLIANT"
                };
                println!(
                    "=== ISO Standard Validation ({}) ===",
                    std_enum.display_name()
                );
                println!("File: {}", input.display());
                println!("Status: {}", status);
                for c in &rep.checks {
                    println!("[{}] {} (Passed: {})", c.code, c.description, c.passed);
                }
            }

            if !rep.is_compliant {
                std::process::exit(1);
            }
        }

        Commands::Shape {
            input,
            output,
            page,
            shape,
            rect,
            vertices,
            color,
            fill,
            stroke_width,
            opacity,
            cloudy,
            locked,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            let parsed_rect = parse_rect(&rect).unwrap_or([72.0, 600.0, 200.0, 700.0]);
            let stroke_col = parse_rgb(&color).unwrap_or((0.8, 0.1, 0.1));
            let fill_col = fill.as_deref().and_then(parse_rgb);

            let border_effect = if let Some(intensity) = cloudy {
                BorderEffect::Cloudy { intensity }
            } else {
                BorderEffect::None
            };

            let shape_type = match shape.to_lowercase().as_str() {
                "circle" | "oval" | "ellipse" => ShapeType::Circle,
                "line" => ShapeType::Line {
                    start: [parsed_rect[0], parsed_rect[1]],
                    end: [parsed_rect[2], parsed_rect[3]],
                    start_style: LineEndingStyle::None,
                    end_style: LineEndingStyle::None,
                },
                "arrow" => ShapeType::Line {
                    start: [parsed_rect[0], parsed_rect[1]],
                    end: [parsed_rect[2], parsed_rect[3]],
                    start_style: LineEndingStyle::None,
                    end_style: LineEndingStyle::OpenArrow,
                },
                "polygon" => {
                    let verts = vertices.as_deref().map(parse_vertices).unwrap_or_else(|| {
                        vec![
                            [parsed_rect[0], parsed_rect[1]],
                            [(parsed_rect[0] + parsed_rect[2]) * 0.5, parsed_rect[3]],
                            [parsed_rect[2], parsed_rect[1]],
                        ]
                    });
                    ShapeType::Polygon { vertices: verts }
                }
                "polyline" => {
                    let verts = vertices.as_deref().map(parse_vertices).unwrap_or_else(|| {
                        vec![
                            [parsed_rect[0], parsed_rect[1]],
                            [parsed_rect[2], parsed_rect[3]],
                        ]
                    });
                    ShapeType::PolyLine {
                        vertices: verts,
                        start_style: LineEndingStyle::None,
                        end_style: LineEndingStyle::None,
                    }
                }
                _ => ShapeType::Rectangle,
            };

            let config = ShapeAnnotationConfig {
                shape_type,
                rect: parsed_rect,
                stroke_color: Some(stroke_col),
                fill_color: fill_col,
                stroke_width,
                border_style: BorderStyle::Solid,
                border_effect,
                opacity,
                author: Some("CLI".into()),
                locked,
                popup_note: None,
            };

            let obj_id = add_shape_annotation(&mut doc, page_idx, &config)?;
            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "shape": shape,
                    "object_id": format!("{} {} R", obj_id.number, obj_id.generation),
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Added shape '{}' on page {} -> {}",
                    shape,
                    page,
                    output.display()
                );
            }
        }

        Commands::Ink {
            input,
            output,
            page,
            strokes,
            color,
            stroke_width,
            opacity,
            smooth,
            author,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            let parsed_strokes = parse_strokes(&strokes);
            if parsed_strokes.is_empty() {
                return Err(anyhow!(
                    "No valid stroke coordinates parsed from: {}",
                    strokes
                ));
            }

            let ink_col = parse_rgb(&color).unwrap_or((0.1, 0.3, 0.8));

            let config = InkAnnotationConfig {
                strokes: parsed_strokes,
                stroke_width,
                color: ink_col,
                opacity,
                smooth,
                author: author.or(Some("CLI".into())),
                locked: false,
                popup_note: None,
            };

            let obj_id = add_ink_annotation(&mut doc, page_idx, &config)?;
            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "object_id": format!("{} {} R", obj_id.number, obj_id.generation),
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Added freehand ink on page {} -> {}",
                    page,
                    output.display()
                );
            }
        }

        Commands::EraseInk {
            input,
            output,
            page,
            x,
            y,
            radius,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            let annots = ravpdf_annot::get_page_annotations(&doc, page_idx)?;
            let mut erased_any = false;
            for a in annots {
                if matches!(a.annot_type, AnnotationType::Ink) {
                    if let Some(id) = a.id {
                        if erase_ink_strokes(&mut doc, page_idx, id, [x, y], radius)? {
                            erased_any = true;
                        }
                    }
                }
            }

            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "erased": erased_any,
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Erased ink strokes at ({}, {}) on page {} (modified: {}) -> {}",
                    x,
                    y,
                    page,
                    erased_any,
                    output.display()
                );
            }
        }

        Commands::Callout {
            input,
            output,
            page,
            text,
            rect,
            leader,
            knee,
            color,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            let parsed_rect = parse_rect(&rect).unwrap_or([200.0, 600.0, 160.0, 40.0]);
            let leader_pt = parse_point(&leader).unwrap_or((100.0, 500.0));
            let knee_pt = knee.as_deref().and_then(parse_point).unwrap_or(leader_pt);
            let col = parse_rgb(&color).unwrap_or((0.2, 0.5, 0.8));

            let config = CalloutConfig {
                text: text.clone(),
                text_rect: parsed_rect,
                leader_start: leader_pt,
                leader_knee: knee_pt,
                border_color: col,
                fill_color: None,
                text_color: (0.0, 0.0, 0.0),
                font_size: 10.0,
                author: Some("CLI".into()),
            };

            let obj_id = add_callout_annotation(&mut doc, page_idx, &config)?;
            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "object_id": format!("{} {} R", obj_id.number, obj_id.generation),
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Added callout '{}' on page {} -> {}",
                    text,
                    page,
                    output.display()
                );
            }
        }

        Commands::Typewriter {
            input,
            output,
            page,
            text,
            pos,
            font_size,
            color,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            let parsed_pos = parse_point(&pos).unwrap_or((72.0, 700.0));
            let col = parse_rgb(&color).unwrap_or((0.0, 0.0, 0.0));

            let config = TypewriterConfig {
                text: text.clone(),
                pos: parsed_pos,
                font_size,
                color: col,
                author: Some("CLI".into()),
            };

            let obj_id = add_typewriter_annotation(&mut doc, page_idx, &config)?;
            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "object_id": format!("{} {} R", obj_id.number, obj_id.generation),
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Added typewriter text '{}' on page {} -> {}",
                    text,
                    page,
                    output.display()
                );
            }
        }

        Commands::Annot {
            input,
            output,
            page,
            annot_type,
            rect,
            contents,
            author,
            color,
            opacity,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total_pages = doc.page_count();
            if page == 0 || page > total_pages {
                return Err(anyhow!("Page {} out of range (1..={})", page, total_pages));
            }
            let page_idx = page - 1;

            let parsed_rect = parse_rect(&rect).unwrap_or([72.0, 700.0, 200.0, 720.0]);
            let parsed_col = color.as_deref().and_then(parse_rgb);

            let at = match annot_type.to_lowercase().as_str() {
                "highlight" => AnnotationType::Highlight,
                "underline" => AnnotationType::Underline,
                "squiggly" | "wave" => AnnotationType::Squiggly,
                "strikeout" | "strike" => AnnotationType::StrikeOut,
                "square" | "rect" => AnnotationType::Square,
                "circle" | "oval" => AnnotationType::Circle,
                _ => AnnotationType::Text,
            };

            let mut annot = Annotation::new(at, parsed_rect);
            annot.contents = contents;
            annot.author = author;
            annot.color = parsed_col;
            annot.opacity = opacity;

            let obj_id = add_annotation_to_page(&mut doc, page_idx, &annot)?;
            doc.save_to_file(&output)?;

            if cli.json {
                let json = serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": output.to_string_lossy(),
                    "page": page,
                    "annot_type": annot_type,
                    "object_id": format!("{} {} R", obj_id.number, obj_id.generation),
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            } else if !cli.quiet {
                println!(
                    "Added '{}' annotation on page {} -> {}",
                    annot_type,
                    page,
                    output.display()
                );
            }
        }

        Commands::ReplacePage {
            input,
            target_page,
            source_doc,
            source_page,
            output,
        } => {
            let mut target = PdfDocument::load_from_file(&input)?;
            let source = PdfDocument::load_from_file(&source_doc)?;
            let total_target = target.page_count();
            let total_source = source.page_count();

            if target_page == 0 || target_page > total_target {
                return Err(anyhow!(
                    "Target page {} out of range (1..={})",
                    target_page,
                    total_target
                ));
            }
            if source_page == 0 || source_page > total_source {
                return Err(anyhow!(
                    "Source page {} out of range (1..={})",
                    source_page,
                    total_source
                ));
            }

            replace_page(&mut target, target_page - 1, &source, source_page - 1)?;
            target.save_to_file(&output)?;

            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "success",
                        "replaced_page": target_page,
                        "source_page": source_page,
                        "output": output.to_string_lossy(),
                    })
                );
            } else if !cli.quiet {
                println!(
                    "Replaced page {} with page {} from '{}' -> {}",
                    target_page,
                    source_page,
                    source_doc.display(),
                    output.display()
                );
            }
        }

        Commands::InsertPages {
            input,
            target_page,
            source_doc,
            source_pages,
            output,
        } => {
            let mut target = PdfDocument::load_from_file(&input)?;
            let source = PdfDocument::load_from_file(&source_doc)?;
            let total_source = source.page_count();

            let pages_vec: Vec<usize> = if let Some(p_str) = source_pages {
                p_str
                    .split(',')
                    .filter_map(|s| s.trim().parse::<usize>().ok())
                    .filter(|&p| p >= 1 && p <= total_source)
                    .map(|p| p - 1)
                    .collect()
            } else {
                (0..total_source).collect()
            };

            let at_index = target_page.saturating_sub(1);
            let count = insert_pages_from_document(&mut target, at_index, &source, &pages_vec)?;
            target.save_to_file(&output)?;

            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "success",
                        "inserted_count": count.len(),
                        "at_page": target_page,
                        "output": output.to_string_lossy(),
                    })
                );
            } else if !cli.quiet {
                println!(
                    "Inserted {} page(s) at position {} -> {}",
                    count.len(),
                    target_page,
                    output.display()
                );
            }
        }

        Commands::Destinations { action } => match action {
            DestCommands::List { input } => {
                let doc = PdfDocument::load_from_file(&input)?;
                let dests = get_named_destinations(&doc)?;

                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&dests)?);
                } else if !cli.quiet {
                    println!("=== Named Destinations ({}) ===", dests.len());
                    for (i, d) in dests.iter().enumerate() {
                        let page_str = format!("Page {}", d.page_index + 1);
                        println!("#{}. \"{}\" -> {} ({:?})", i + 1, d.name, page_str, d.view);
                    }
                }
            }

            DestCommands::Add {
                input,
                output,
                name,
                page,
                fit,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let total = doc.page_count();
                if page == 0 || page > total {
                    return Err(anyhow!("Page {} out of range (1..={})", page, total));
                }

                let view = match fit.to_lowercase().as_str() {
                    "fith" => DestinationView::FitH { top: None },
                    "fitv" => DestinationView::FitV { left: None },
                    "xyz" => DestinationView::Xyz {
                        left: Some(0.0),
                        top: Some(792.0),
                        zoom: Some(1.0),
                    },
                    _ => DestinationView::Fit,
                };

                add_named_destination(&mut doc, &name, page - 1, &view)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "name": name,
                            "page": page,
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Added named destination '{}' on page {} -> {}",
                        name,
                        page,
                        output.display()
                    );
                }
            }

            DestCommands::Remove {
                input,
                output,
                name,
            } => {
                let mut doc = PdfDocument::load_from_file(&input)?;
                let removed = remove_named_destination(&mut doc, &name)?;
                doc.save_to_file(&output)?;

                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "name": name,
                            "removed": removed,
                            "output": output.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Removed named destination '{}' (found: {}) -> {}",
                        name,
                        removed,
                        output.display()
                    );
                }
            }
        },

        Commands::PageBoxes {
            input,
            page,
            set_box,
            rect,
            output,
        } => {
            let mut doc = PdfDocument::load_from_file(&input)?;
            let total = doc.page_count();
            if page == 0 || page > total {
                return Err(anyhow!("Page {} out of range (1..={})", page, total));
            }
            let page_idx = page - 1;

            if let Some(box_name) = set_box {
                let box_type = match box_name.to_lowercase().as_str() {
                    "crop" | "cropbox" => PageBoxType::CropBox,
                    "bleed" | "bleedbox" => PageBoxType::BleedBox,
                    "trim" | "trimbox" => PageBoxType::TrimBox,
                    "art" | "artbox" => PageBoxType::ArtBox,
                    _ => PageBoxType::MediaBox,
                };

                let coords = rect.as_deref().and_then(parse_rect).ok_or_else(|| {
                    anyhow!("--rect 'x1,y1,x2,y2' is required when setting a page box")
                })?;

                set_page_box(&mut doc, page_idx, box_type, coords)?;

                let out_path = output
                    .ok_or_else(|| anyhow!("--output path is required when setting a page box"))?;
                doc.save_to_file(&out_path)?;

                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "success",
                            "page": page,
                            "box_type": format!("{:?}", box_type),
                            "rect": coords,
                            "output": out_path.to_string_lossy(),
                        })
                    );
                } else if !cli.quiet {
                    println!(
                        "Set {:?} on page {} to {:?} -> {}",
                        box_type,
                        page,
                        coords,
                        out_path.display()
                    );
                }
            } else {
                let boxes = get_page_boxes(&doc, page_idx)?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&boxes)?);
                } else if !cli.quiet {
                    println!("=== Page {} Boundary Boxes ===", page);
                    println!("MediaBox: {:?}", boxes.media_box);
                    println!("CropBox:  {:?}", boxes.crop_box);
                    println!("BleedBox: {:?}", boxes.bleed_box);
                    println!("TrimBox:  {:?}", boxes.trim_box);
                    println!("ArtBox:   {:?}", boxes.art_box);
                }
            }
        }

        Commands::ShapeText { font, text, size } => {
            let font_bytes = fs::read(&font)?;
            let run = ravpdf_tools::shape_text_run(&font_bytes, &text, size)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&run)?);
            } else if !cli.quiet {
                println!(
                    "Shaped {} glyph(s) (upem={}, rtl={}, advance={:.2}pt)",
                    run.glyphs.len(),
                    run.units_per_em,
                    run.is_rtl,
                    run.total_x_advance
                );
                for g in &run.glyphs {
                    println!(
                        "  gid={} cluster={} adv=({:.2}, {:.2}) off=({:.2}, {:.2})",
                        g.glyph_id, g.cluster, g.x_advance, g.y_advance, g.x_offset, g.y_offset
                    );
                }
            }
        }

        Commands::RenderBatch {
            input,
            output_dir,
            pages,
            dpi,
        } => {
            let doc = PdfDocument::load_from_file(&input)?;
            fs::create_dir_all(&output_dir)?;
            let total = doc.page_count();
            let sel = parse_page_selection(&pages)?;
            let indices: Vec<usize> = (0..total).filter(|&i| sel.matches_page(i)).collect();
            let opts = ravpdf_render::RenderOptions {
                zoom: (dpi / 72.0).clamp(0.25, 33.33),
                rotation: 0,
                background_color: ravpdf_render::Color::WHITE,
                hidden_ocgs: std::collections::HashSet::new(),
            };
            let rendered = ravpdf_render::render_pages_parallel(&doc, &indices, &opts);
            let mut count = 0usize;
            for (idx, res) in rendered {
                let pm = res?;
                let png = ravpdf_render::pixmap_to_png(&pm)?;
                let out_file = output_dir.join(format!("page_{}.png", idx + 1));
                fs::write(&out_file, png)?;
                count += 1;
            }
            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "success",
                        "rendered_pages": count,
                        "output_dir": output_dir.display().to_string(),
                    })
                );
            } else if !cli.quiet {
                println!(
                    "Rendered {} page(s) in parallel to '{}'",
                    count,
                    output_dir.display()
                );
            }
        }

        Commands::Ltv { action } => match action {
            LtvCommands::TimestampReq {
                input,
                output,
                nonce,
            } => {
                use sha2::{Digest, Sha256};
                let bytes = fs::read(&input)?;
                let digest: [u8; 32] = Sha256::digest(&bytes).into();
                let req = ltv_client::build_rfc3161_timestamp_req(&digest, nonce, true)?;
                fs::write(&output, &req)?;
                if !cli.quiet {
                    println!(
                        "Wrote RFC 3161 TimeStampReq ({} bytes) to {}",
                        req.len(),
                        output.display()
                    );
                }
            }
            LtvCommands::Timestamp {
                url,
                input,
                output,
                timeout,
            } => {
                use sha2::{Digest, Sha256};
                let bytes = fs::read(&input)?;
                let digest: [u8; 32] = Sha256::digest(&bytes).into();
                let resp = ltv_client::request_rfc3161_timestamp(&url, &digest, None, timeout)?;
                fs::write(&output, &resp)?;
                if !cli.quiet {
                    println!(
                        "Saved RFC 3161 TimeStampResp ({} bytes) to {}",
                        resp.len(),
                        output.display()
                    );
                }
            }
            LtvCommands::FetchCrl {
                url,
                output,
                timeout,
            } => {
                let crl = ltv_client::fetch_crl_der(&url, timeout)?;
                fs::write(&output, &crl)?;
                if !cli.quiet {
                    println!("Saved CRL ({} bytes) to {}", crl.len(), output.display());
                }
            }
            LtvCommands::Ocsp {
                url,
                request,
                output,
                timeout,
            } => {
                let req_der = fs::read(&request)?;
                let resp = ltv_client::post_ocsp_request(&url, &req_der, timeout)?;
                fs::write(&output, &resp)?;
                if !cli.quiet {
                    println!(
                        "Saved OCSPResponse ({} bytes) to {}",
                        resp.len(),
                        output.display()
                    );
                }
            }
        },

        Commands::ReviewEmail {
            from,
            to,
            subject,
            body,
            attach,
            output_eml,
            smtp_host,
            smtp_port,
            smtp_user,
            smtp_pass,
        } => {
            let attachment = if let Some(ref p) = attach {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("document.pdf")
                    .to_string();
                let data = fs::read(p)?;
                Some((name, data))
            } else {
                None
            };
            let attach_ref = attachment.as_ref().map(|(n, b)| (n.as_str(), b.clone()));
            let msg =
                ravpdf_tools::build_review_email_message(&from, &to, &subject, &body, attach_ref)?;
            if let Some(eml_path) = output_eml {
                fs::write(&eml_path, msg.formatted())?;
                if !cli.quiet {
                    println!("Wrote RFC 5322 review email to {}", eml_path.display());
                }
            } else if let Some(host) = smtp_host {
                let cfg = ravpdf_tools::ReviewEmailConfig {
                    smtp_host: host,
                    smtp_port,
                    username: smtp_user,
                    password: smtp_pass,
                    from_address: from,
                };
                ravpdf_tools::send_review_email(&cfg, &msg)?;
                if !cli.quiet {
                    println!("Sent review email to {}", to);
                }
            } else {
                return Err(anyhow!(
                    "Either --output-eml <path> or --smtp-host <host> is required"
                ));
            }
        }

        Commands::Rc4Legacy {
            key_hex,
            input,
            output,
            obj,
            r#gen,
        } => {
            if !cli.quiet {
                eprintln!(
                    "Warning: RC4 is cryptographically weak and provided strictly for legacy PDF interoperability (FR-14.6, FR-14.7)."
                );
            }
            let raw_key = parse_hex_bytes(&key_hex)?;
            let eff_key = if let Some(obj_num) = obj {
                derive_object_key_rc4(&raw_key, obj_num, r#gen)
            } else {
                raw_key
            };
            let data = fs::read(&input)?;
            let out_bytes = apply_rc4_legacy(&eff_key, &data)?;
            fs::write(&output, out_bytes)?;
            if !cli.quiet {
                println!(
                    "Processed {} bytes with legacy RC4 -> {}",
                    data.len(),
                    output.display()
                );
            }
        }
    }

    Ok(())
}

fn parse_hex_bytes(hex: &str) -> Result<Vec<u8>> {
    let cleaned = hex.trim();
    if cleaned.is_empty() || cleaned.len() % 2 != 0 {
        return Err(anyhow!(
            "Hex key must have a non-zero even number of digits"
        ));
    }
    let mut out = Vec::with_capacity(cleaned.len() / 2);
    for i in (0..cleaned.len()).step_by(2) {
        let byte = u8::from_str_radix(&cleaned[i..i + 2], 16)
            .map_err(|_| anyhow!("Invalid hex byte '{}'", &cleaned[i..i + 2]))?;
        out.push(byte);
    }
    Ok(out)
}

fn parse_standard_format(s: &str) -> Result<StandardFormat> {
    match s.to_lowercase().replace(['-', '/'], "").as_str() {
        "pdfa1a" | "a1a" => Ok(StandardFormat::PdfA1a),
        "pdfa1b" | "a1b" => Ok(StandardFormat::PdfA1b),
        "pdfa2a" | "a2a" => Ok(StandardFormat::PdfA2a),
        "pdfa2b" | "a2b" => Ok(StandardFormat::PdfA2b),
        "pdfa2u" | "a2u" => Ok(StandardFormat::PdfA2u),
        "pdfa3a" | "a3a" => Ok(StandardFormat::PdfA3a),
        "pdfa3b" | "a3b" => Ok(StandardFormat::PdfA3b),
        "pdfa4" | "a4" => Ok(StandardFormat::PdfA4),
        "pdfx1a" | "x1a" => Ok(StandardFormat::PdfX1a),
        "pdfx3" | "x3" => Ok(StandardFormat::PdfX3),
        "pdfx4" | "x4" => Ok(StandardFormat::PdfX4),
        "pdfx5" | "x5" => Ok(StandardFormat::PdfX5),
        "pdfe1" | "e1" => Ok(StandardFormat::PdfE1),
        _ => Err(anyhow!(
            "Unknown standard format '{}'. Expected one of: pdfa-1a, pdfa-1b, pdfa-2a, pdfa-2b, pdfa-2u, pdfa-3a, pdfa-3b, pdfa-4, pdfx-1a, pdfx-3, pdfx-4, pdfx-5, pdfe-1",
            s
        )),
    }
}

fn parse_page_selection(s: &str) -> Result<PageSelection> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("all") {
        return Ok(PageSelection::All);
    }
    if trimmed.eq_ignore_ascii_case("odd") {
        return Ok(PageSelection::Odd);
    }
    if trimmed.eq_ignore_ascii_case("even") {
        return Ok(PageSelection::Even);
    }
    let mut pages = Vec::new();
    for part in trimmed.split(',') {
        let p = part.trim();
        if let Some((a, b)) = p.split_once('-') {
            let start: usize = a
                .trim()
                .parse()
                .map_err(|_| anyhow!("Invalid page range '{}'", p))?;
            let end: usize = b
                .trim()
                .parse()
                .map_err(|_| anyhow!("Invalid page range '{}'", p))?;
            if start == 0 || end == 0 || start > end {
                return Err(anyhow!(
                    "Invalid page range '{}' (must be 1-based start<=end)",
                    p
                ));
            }
            for num in start..=end {
                pages.push(num);
            }
        } else {
            let num: usize = p
                .parse()
                .map_err(|_| anyhow!("Invalid page selector '{}'", p))?;
            if num == 0 {
                return Err(anyhow!("Page numbers must be >= 1"));
            }
            pages.push(num);
        }
    }
    Ok(PageSelection::Range(pages))
}

fn parse_watermark_position(s: &str) -> Result<WatermarkPosition> {
    match s.to_ascii_lowercase().as_str() {
        "center" => Ok(WatermarkPosition::Center),
        "top-left" => Ok(WatermarkPosition::TopLeft),
        "top-center" => Ok(WatermarkPosition::TopCenter),
        "top-right" => Ok(WatermarkPosition::TopRight),
        "bottom-left" => Ok(WatermarkPosition::BottomLeft),
        "bottom-center" => Ok(WatermarkPosition::BottomCenter),
        "bottom-right" => Ok(WatermarkPosition::BottomRight),
        _ => Err(anyhow!(
            "Unknown watermark position '{}'. Expected center, top-left, top-center, top-right, bottom-left, bottom-center, bottom-right",
            s
        )),
    }
}

fn parse_bates_position(s: &str) -> Result<BatesPosition> {
    match s.to_ascii_lowercase().as_str() {
        "top-left" => Ok(BatesPosition::TopLeft),
        "top-center" => Ok(BatesPosition::TopCenter),
        "top-right" => Ok(BatesPosition::TopRight),
        "bottom-left" => Ok(BatesPosition::BottomLeft),
        "bottom-center" => Ok(BatesPosition::BottomCenter),
        "bottom-right" => Ok(BatesPosition::BottomRight),
        _ => Err(anyhow!(
            "Unknown Bates position '{}'. Expected top-left, top-center, top-right, bottom-left, bottom-center, bottom-right",
            s
        )),
    }
}

fn parse_target_version(s: &str) -> Result<(u8, u8)> {
    let trimmed = s.trim();
    let (maj_s, min_s) = trimmed.split_once('.').ok_or_else(|| {
        anyhow!(
            "Invalid PDF version '{}'; expected format like 1.5 or 2.0",
            s
        )
    })?;
    let maj: u8 = maj_s
        .parse()
        .map_err(|_| anyhow!("Invalid major PDF version in '{}'", s))?;
    let min: u8 = min_s
        .parse()
        .map_err(|_| anyhow!("Invalid minor PDF version in '{}'", s))?;
    Ok((maj, min))
}

fn parse_permissions(s: &str) -> Result<Permissions> {
    let trimmed = s.trim();
    if trimmed.eq_ignore_ascii_case("all") {
        return Ok(Permissions::all_permitted());
    }
    if trimmed.eq_ignore_ascii_case("none") || trimmed.is_empty() {
        return Ok(Permissions::new(0));
    }
    let mut flags: i32 = 0;
    for token in trimmed.split(',') {
        match token.trim().to_ascii_lowercase().as_str() {
            "" => {}
            "all" => return Ok(Permissions::all_permitted()),
            "none" => flags = 0,
            "print" => flags |= Permissions::PRINT,
            "modify" => flags |= Permissions::MODIFY,
            "copy" => flags |= Permissions::COPY,
            "annotate" => flags |= Permissions::ANNOTATE,
            "forms" | "fill-forms" => flags |= Permissions::FILL_FORMS,
            "accessibility" => flags |= Permissions::ACCESSIBILITY,
            "assemble" => flags |= Permissions::ASSEMBLE,
            "print-high" | "printhigh" => flags |= Permissions::PRINT_HIGH_RES,
            other => {
                return Err(anyhow!(
                    "Unknown permission '{}'. Valid values: print, modify, copy, annotate, forms, accessibility, assemble, print-high, all, none",
                    other
                ));
            }
        }
    }
    Ok(Permissions::new(flags))
}

fn parse_rect(s: &str) -> Option<[f64; 4]> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() == 4 {
        if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
            parts[0].trim().parse::<f64>(),
            parts[1].trim().parse::<f64>(),
            parts[2].trim().parse::<f64>(),
            parts[3].trim().parse::<f64>(),
        ) {
            return Some([x1, y1, x2, y2]);
        }
    }
    None
}

fn parse_form_format(s: &str) -> Option<FormDataFormat> {
    match s.to_lowercase().as_str() {
        "fdf" => Some(FormDataFormat::Fdf),
        "xfdf" => Some(FormDataFormat::Xfdf),
        "csv" => Some(FormDataFormat::Csv),
        "xml" => Some(FormDataFormat::Xml),
        "json" => Some(FormDataFormat::Json),
        _ => None,
    }
}

fn parse_tab_order(s: &str) -> TabOrder {
    match s.to_lowercase().as_str() {
        "col" | "column" => TabOrder::Column,
        "struct" | "structure" => TabOrder::Structure,
        "manual" => TabOrder::Manual,
        _ => TabOrder::Row,
    }
}

fn parse_render_mode(s: &str) -> ThreeDRenderMode {
    match s.to_lowercase().as_str() {
        "wireframe" => ThreeDRenderMode::Wireframe,
        "solidwireframe" => ThreeDRenderMode::SolidWireframe,
        "transparent" => ThreeDRenderMode::Transparent,
        "transparentwireframe" => ThreeDRenderMode::TransparentWireframe,
        "shaded" | "shadedillustration" => ThreeDRenderMode::ShadedIllustration,
        "hiddenline" => ThreeDRenderMode::HiddenLine,
        "boundingbox" => ThreeDRenderMode::BoundingBox,
        _ => ThreeDRenderMode::Solid,
    }
}

fn parse_lighting(s: &str) -> ThreeDLighting {
    match s.to_lowercase().as_str() {
        "white" => ThreeDLighting::White,
        "night" => ThreeDLighting::Night,
        "hard" => ThreeDLighting::Hard,
        "primary" => ThreeDLighting::Primary,
        "blue" => ThreeDLighting::Blue,
        "red" => ThreeDLighting::Red,
        "cube" => ThreeDLighting::Cube,
        "cad" => ThreeDLighting::Cad,
        "headlamp" => ThreeDLighting::Headlamp,
        "none" => ThreeDLighting::None,
        _ => ThreeDLighting::Day,
    }
}

fn parse_point(s: &str) -> Option<(f64, f64)> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() == 2 {
        if let (Ok(x), Ok(y)) = (
            parts[0].trim().parse::<f64>(),
            parts[1].trim().parse::<f64>(),
        ) {
            return Some((x, y));
        }
    }
    None
}

fn parse_rgb(s: &str) -> Option<(f32, f32, f32)> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() == 3 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            parts[0].trim().parse::<f32>(),
            parts[1].trim().parse::<f32>(),
            parts[2].trim().parse::<f32>(),
        ) {
            return Some((r, g, b));
        }
    }
    None
}

fn parse_vertices(s: &str) -> Vec<[f64; 2]> {
    s.split(';')
        .filter_map(|pair| {
            let p: Vec<&str> = pair.split(',').map(str::trim).collect();
            if p.len() == 2 {
                if let (Ok(x), Ok(y)) = (p[0].parse::<f64>(), p[1].parse::<f64>()) {
                    return Some([x, y]);
                }
            }
            None
        })
        .collect()
}

fn parse_strokes(s: &str) -> Vec<Vec<[f64; 2]>> {
    s.split('|')
        .map(parse_vertices)
        .filter(|stroke| !stroke.is_empty())
        .collect()
}
