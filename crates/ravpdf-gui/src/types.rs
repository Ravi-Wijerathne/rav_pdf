//! Shared GUI state enums, tool identifiers, selection models, and page-range parsing.

use crate::i18n;
use eframe::egui::Pos2;
use ravpdf_annot::AnnotationType;
use ravpdf_core::object::ObjectId;
use ravpdf_edit::TextSpan;
use ravpdf_forms::FormFieldType;
use ravpdf_tools::RedactionAppearance;

/// Action triggered on a page from the thumbnail sidebar (FR-01.2.3, FR-06).
#[derive(Debug, Clone, Copy)]
pub(crate) enum PageAction {
    Select(usize),
    Rotate(usize),
    Delete(usize),
    Duplicate(usize),
    Crop(usize),
    MoveUp(usize),
    MoveDown(usize),
    Extract(usize),
}

/// Action triggered on pages in Organize Pages grid mode (FR-06.1 - FR-06.11).
#[derive(Debug, Clone, Copy)]
pub(crate) enum OrganizeAction {
    InsertBlank,
    RotateCW,
    RotateCCW,
    Extract,
    Duplicate,
    Delete,
    SingleRotate(usize, i64),
    SingleDelete(usize),
    MoveLeft(usize),
    MoveRight(usize),
}

/// Parses 1-based page range string (e.g. "1-2, 3, 5-6") into 0-based index pairs (start, end) inclusive (FR-07.3).
pub(crate) fn parse_page_ranges(input: &str, total_pages: usize) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for part in input.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((start_s, end_s)) = part.split_once('-') {
            if let (Ok(s), Ok(e)) = (
                start_s.trim().parse::<usize>(),
                end_s.trim().parse::<usize>(),
            ) {
                if s >= 1 && e >= s && s <= total_pages {
                    let end_bounded = e.min(total_pages);
                    ranges.push((s - 1, end_bounded - 1));
                }
            }
        } else if let Ok(p) = part.parse::<usize>() {
            if p >= 1 && p <= total_pages {
                ranges.push((p - 1, p - 1));
            }
        }
    }
    ranges
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum SidebarTab {
    Thumbnails,
    Bookmarks,
    Destinations,
    Annotations,
    Layers,
    Attachments,
    Signatures,
    Forms,
    Properties,
    Search,
    Accessibility,
}

#[derive(Debug, PartialEq, Clone, Copy, Default)]
pub enum GuiLanguage {
    #[default]
    English,
    German,
    French,
    Spanish,
    Japanese,
    Chinese,
    Arabic,
}

impl GuiLanguage {
    /// Returns the BCP-47 locale identifier backing this language's Fluent bundle (NFR-09.2).
    pub fn locale_tag(&self) -> &'static str {
        match self {
            GuiLanguage::English => "en-US",
            GuiLanguage::German => "de",
            GuiLanguage::French => "fr",
            GuiLanguage::Spanish => "es",
            GuiLanguage::Japanese => "ja",
            GuiLanguage::Chinese => "zh-CN",
            GuiLanguage::Arabic => "ar",
        }
    }

    /// Returns whether this language uses right-to-left base direction (NFR-09.3).
    pub fn is_rtl(&self) -> bool {
        i18n::is_rtl_locale(self.locale_tag())
    }

    /// Looks up a localized UI string from the Project Fluent `.ftl` bundles (NFR-09.2, NFR-09.5).
    /// Applies UAX #9 visual bidi reordering for RTL locales (NFR-09.3).
    pub fn tr(&self, key: &str) -> String {
        let s = i18n::translate(self.locale_tag(), key);
        if self.is_rtl() {
            i18n::reorder_bidi_visual(&s)
        } else {
            s
        }
    }
}

/// Category tabs for primary toolbar (EI-01.2, NFR-05.1).
#[derive(Debug, PartialEq, Clone, Copy, Default)]
pub enum ToolbarCategory {
    #[default]
    View,
    Annotate,
    Edit,
    Forms,
    Tools,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum ActiveTool {
    Select,
    Hand,
    Loupe,
    MarqueeZoom,
    StickyNote,
    Highlight,
    Underline,
    Squiggly,
    StrikeOut,
    Rectangle,
    Circle,
    Line,
    Polygon,
    Polyline,
    Pencil,
    Eraser,
    Text,
    Typewriter,
    Callout,
    Link,
    Redact,
    MeasureDistance,
    MeasureArea,
    FormField(FormFieldType),
}

/// Page display layout mode conforming to FR-01.2.2 and FR-06.1.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum PageViewMode {
    SinglePage,
    ContinuousScroll,
    TwoPageFacing,
    TwoPageContinuous,
    OrganizePages,
}

/// Represents an active or selected annotation on the canvas conforming to FR-08.3 and FR-09.12.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedAnnotation {
    pub id: ObjectId,
    pub page_index: usize,
    pub annot_type: AnnotationType,
    pub rect: [f64; 4],
    pub contents: Option<String>,
    pub author: Option<String>,
    pub color: Option<(f32, f32, f32)>,
    pub opacity: f32,
    pub is_dragging: bool,
    pub drag_start_rect: [f64; 4],
    pub drag_start_pointer: Pos2,
}

/// Represents an active or selected interactive form field on the canvas conforming to FR-11.1 - FR-11.3.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedFormField {
    pub id: ObjectId,
    pub page_index: usize,
    pub field_type: FormFieldType,
    pub name: String,
    pub value: Option<String>,
    pub tooltip: Option<String>,
    pub default_value: Option<String>,
    pub rect: [f64; 4],
    pub read_only: bool,
    pub required: bool,
    pub font_size: Option<f32>,
    pub text_color: Option<[f32; 3]>,
    pub is_dragging: bool,
    pub drag_start_rect: [f64; 4],
    pub drag_start_pointer: Pos2,
}

/// Represents a marked redaction region awaiting irreversible execution conforming to FR-15.1, FR-15.6.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkedRedaction {
    pub id: usize,
    pub page_index: usize,
    pub rect: [f64; 4],
    pub appearance: RedactionAppearance,
}

/// State for interactive linear and box text selection conforming to FR-01.1.2, FR-04.6, and FR-04.7.
#[derive(Debug, Clone, Default)]
pub struct TextSelectionState {
    pub is_selecting: bool,
    pub start_pos: Option<Pos2>,
    pub current_pos: Option<Pos2>,
    pub selected_text: String,
    pub selected_spans: Vec<TextSpan>,
}
