//! Accessibility Checker and Tagged PDF Remediation Engine conforming to ISO 14289 (PDF/UA) and WCAG 2.1.
//!
//! Traceability:
//! - FR-21.1 (Accessibility Checker auditing against PDF/UA ISO 14289 and WCAG 2.1)
//! - FR-21.2 (Accessibility report categorizing issues as Passed, Failed, or Needs Manual Check)
//! - FR-21.3 (Document structure tree root, RoleMap with all standard PDF tags, and tag CRUD)
//! - FR-21.4 (Logical reading order inspection and reordering)
//! - FR-21.5 (Alternative text descriptions for images and figures)
//! - FR-21.6 (Document language and per-element language overrides)
//! - FR-21.7 (Table headers, row/column scope, and table summaries)
//! - FR-21.8 (Decorative artifacts marking)
//! - FR-21.9 (Document title display preference in ViewerPreferences and metadata)
//! - FR-21.10 (Page tab order validation for keyboard navigation)

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfString};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// All standard PDF/UA structure tags mandated by FR-21.3 (ISO 32000-1 Clause 14.8.4).
pub const STANDARD_ROLE_MAP_TAGS: &[&str] = &[
    "Document",
    "Part",
    "Sect",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "P",
    "L",
    "LI",
    "Table",
    "TR",
    "TH",
    "TD",
    "Figure",
    "Formula",
    "Link",
    "Note",
    "Span",
    "Quote",
    "BlockQuote",
    "Code",
    "TOC",
    "TOCI",
    "Index",
    "Artifact",
];

/// Typed PDF/UA structure element tag (FR-21.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StructureTag {
    Document,
    Part,
    Sect,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    P,
    L,
    LI,
    Table,
    TR,
    TH,
    TD,
    Figure,
    Formula,
    Link,
    Note,
    Span,
    Quote,
    BlockQuote,
    Code,
    TOC,
    TOCI,
    Index,
    Artifact,
    Custom(String),
}

impl StructureTag {
    pub fn as_pdf_name(&self) -> &str {
        match self {
            Self::Document => "Document",
            Self::Part => "Part",
            Self::Sect => "Sect",
            Self::H1 => "H1",
            Self::H2 => "H2",
            Self::H3 => "H3",
            Self::H4 => "H4",
            Self::H5 => "H5",
            Self::H6 => "H6",
            Self::P => "P",
            Self::L => "L",
            Self::LI => "LI",
            Self::Table => "Table",
            Self::TR => "TR",
            Self::TH => "TH",
            Self::TD => "TD",
            Self::Figure => "Figure",
            Self::Formula => "Formula",
            Self::Link => "Link",
            Self::Note => "Note",
            Self::Span => "Span",
            Self::Quote => "Quote",
            Self::BlockQuote => "BlockQuote",
            Self::Code => "Code",
            Self::TOC => "TOC",
            Self::TOCI => "TOCI",
            Self::Index => "Index",
            Self::Artifact => "Artifact",
            Self::Custom(name) => name.as_str(),
        }
    }

    pub fn from_pdf_name(name: &str) -> Self {
        match name {
            "Document" => Self::Document,
            "Part" => Self::Part,
            "Sect" => Self::Sect,
            "H1" => Self::H1,
            "H2" => Self::H2,
            "H3" => Self::H3,
            "H4" => Self::H4,
            "H5" => Self::H5,
            "H6" => Self::H6,
            "P" => Self::P,
            "L" => Self::L,
            "LI" => Self::LI,
            "Table" => Self::Table,
            "TR" => Self::TR,
            "TH" => Self::TH,
            "TD" => Self::TD,
            "Figure" => Self::Figure,
            "Formula" => Self::Formula,
            "Link" => Self::Link,
            "Note" => Self::Note,
            "Span" => Self::Span,
            "Quote" => Self::Quote,
            "BlockQuote" => Self::BlockQuote,
            "Code" => Self::Code,
            "TOC" => Self::TOC,
            "TOCI" => Self::TOCI,
            "Index" => Self::Index,
            "Artifact" => Self::Artifact,
            other => Self::Custom(other.to_string()),
        }
    }
}

/// Scope attribute for table header (`/TH`) structure elements per ISO 32000-1 Table 349 (FR-21.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TableScope {
    Row,
    Column,
    Both,
}

impl TableScope {
    pub fn as_pdf_name(&self) -> &'static str {
        match self {
            Self::Row => "Row",
            Self::Column => "Column",
            Self::Both => "Both",
        }
    }

    pub fn from_pdf_name(name: &str) -> Option<Self> {
        match name {
            "Row" => Some(Self::Row),
            "Column" => Some(Self::Column),
            "Both" => Some(Self::Both),
            _ => None,
        }
    }
}

/// Snapshot node of the document logical structure tree (FR-21.3, FR-21.4).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructElementInfo {
    pub id: ObjectId,
    pub tag: StructureTag,
    pub alt: Option<String>,
    pub lang: Option<String>,
    pub page_id: Option<ObjectId>,
    pub scope: Option<TableScope>,
    pub summary: Option<String>,
    pub children: Vec<StructElementInfo>,
}

/// Conformance status of a single accessibility audit rule (FR-21.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessibilityStatus {
    Passed,
    Failed,
    NeedsManualCheck,
}

impl AccessibilityStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Failed => "Failed",
            Self::NeedsManualCheck => "Needs Manual Check",
        }
    }
}

/// Category of accessibility check (FR-21.1, FR-21.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessibilityCategory {
    Document,
    PageOrder,
    AlternateText,
    HeadingsAndStructure,
    Tables,
    ColorAndContrast,
}

impl AccessibilityCategory {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Document => "Document & Metadata",
            Self::PageOrder => "Page & Keyboard Navigation",
            Self::AlternateText => "Figures & Alternative Text",
            Self::HeadingsAndStructure => "Document Structure & Tags",
            Self::Tables => "Tables & Data Grid",
            Self::ColorAndContrast => "Color & Visual Contrast",
        }
    }
}

/// An individual accessibility verification rule (FR-21.1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessibilityRule {
    pub id: String,
    pub standard: String,
    pub category: AccessibilityCategory,
    pub title: String,
    pub status: AccessibilityStatus,
    pub description: String,
    pub remediation_hint: String,
    pub can_auto_fix: bool,
}

/// Comprehensive accessibility audit report (FR-21.1, FR-21.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessibilityReport {
    pub rules: Vec<AccessibilityRule>,
    pub passed_count: usize,
    pub failed_count: usize,
    pub manual_check_count: usize,
    pub is_compliant: bool,
}

impl AccessibilityReport {
    pub fn summary_text(&self) -> String {
        format!(
            "Accessibility Audit: {} Passed, {} Failed, {} Needs Manual Check (Status: {})",
            self.passed_count,
            self.failed_count,
            self.manual_check_count,
            if self.is_compliant {
                "COMPLIANT"
            } else {
                "NON-COMPLIANT"
            }
        )
    }
}

/// Runs a full PDF/UA (ISO 14289) and WCAG 2.1 accessibility audit on the document (FR-21.1 - FR-21.10).
pub fn audit_accessibility(doc: &PdfDocument) -> Result<AccessibilityReport> {
    let mut rules = Vec::new();

    let catalog = doc.catalog().cloned().unwrap_or_default();
    let info_dict = doc
        .info_id
        .and_then(|id| doc.get_object(id))
        .and_then(Object::as_dict);

    // 1. FR-21.9: Document Title in Metadata
    let title_opt = info_dict.and_then(|d| d.get_str("Title"));
    let has_valid_title = title_opt
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    rules.push(AccessibilityRule {
        id: "PDF-UA-DocTitle".into(),
        standard: "PDF/UA 7.1 & WCAG 2.4.2".into(),
        category: AccessibilityCategory::Document,
        title: "Document Title Specified in Metadata".into(),
        status: if has_valid_title {
            AccessibilityStatus::Passed
        } else {
            AccessibilityStatus::Failed
        },
        description: if has_valid_title {
            format!(
                "Document title is defined: \"{}\"",
                title_opt.unwrap_or_default()
            )
        } else {
            "Document lacks a non-empty /Title entry in the /Info metadata dictionary.".into()
        },
        remediation_hint: "Set a meaningful, descriptive title in Document Properties.".into(),
        can_auto_fix: true,
    });

    // 2. FR-21.9: DisplayDocTitle preference in ViewerPreferences
    let display_doc_title = catalog
        .get("ViewerPreferences")
        .and_then(|pref| doc.resolve(pref))
        .and_then(Object::as_dict)
        .and_then(|dict| dict.get_bool("DisplayDocTitle"))
        .unwrap_or(false);

    rules.push(AccessibilityRule {
        id: "PDF-UA-DisplayDocTitle".into(),
        standard: "PDF/UA 7.1 & WCAG 2.4.2".into(),
        category: AccessibilityCategory::Document,
        title: "Display Document Title Preference".into(),
        status: if display_doc_title { AccessibilityStatus::Passed } else { AccessibilityStatus::Failed },
        description: if display_doc_title {
            "ViewerPreferences specifies /DisplayDocTitle true.".into()
        } else {
            "ViewerPreferences does not set /DisplayDocTitle true; viewer titlebars may show raw filenames.".into()
        },
        remediation_hint: "Enable 'Display Document Title' in ViewerPreferences.".into(),
        can_auto_fix: true,
    });

    // 3. FR-21.6: Document Natural Language
    let lang_opt = catalog.get_str("Lang");
    let has_lang = lang_opt
        .as_ref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    rules.push(AccessibilityRule {
        id: "PDF-UA-Lang".into(),
        standard: "PDF/UA 7.2 & WCAG 3.1.1".into(),
        category: AccessibilityCategory::Document,
        title: "Document Primary Natural Language".into(),
        status: if has_lang {
            AccessibilityStatus::Passed
        } else {
            AccessibilityStatus::Failed
        },
        description: if has_lang {
            format!(
                "Primary language is set to '{}'.",
                lang_opt.unwrap_or_default()
            )
        } else {
            "Document Catalog lacks a /Lang entry (RFC 3066 / BCP 47 language code).".into()
        },
        remediation_hint: "Specify document language (e.g., 'en-US', 'en-GB', 'es', 'fr').".into(),
        can_auto_fix: true,
    });

    // 4. FR-21.3: Tagged PDF (MarkInfo dictionary)
    let is_marked = catalog
        .get("MarkInfo")
        .and_then(|mark| doc.resolve(mark))
        .and_then(Object::as_dict)
        .and_then(|dict| dict.get_bool("Marked"))
        .unwrap_or(false);

    rules.push(AccessibilityRule {
        id: "PDF-UA-Marked".into(),
        standard: "ISO 32000-1 Clause 14.8 & PDF/UA 7.1".into(),
        category: AccessibilityCategory::HeadingsAndStructure,
        title: "Tagged PDF Conformance (MarkInfo)".into(),
        status: if is_marked {
            AccessibilityStatus::Passed
        } else {
            AccessibilityStatus::Failed
        },
        description: if is_marked {
            "Document catalog contains /MarkInfo << /Marked true >>.".into()
        } else {
            "Document is not tagged. Screen readers cannot reliably ascertain reading structure."
                .into()
        },
        remediation_hint: "Tag document structure and enable Marked flag in MarkInfo.".into(),
        can_auto_fix: true,
    });

    // 5. FR-21.3: Structure Tree Root (/StructTreeRoot)
    let has_struct_tree = catalog.get("StructTreeRoot").is_some();
    rules.push(AccessibilityRule {
        id: "PDF-UA-StructTreeRoot".into(),
        standard: "ISO 32000-1 Clause 14.7.2".into(),
        category: AccessibilityCategory::HeadingsAndStructure,
        title: "Document Structure Tree Root".into(),
        status: if has_struct_tree {
            AccessibilityStatus::Passed
        } else {
            AccessibilityStatus::Failed
        },
        description: if has_struct_tree {
            "Document contains a /StructTreeRoot structure hierarchy.".into()
        } else {
            "Document Catalog does not reference a /StructTreeRoot dictionary.".into()
        },
        remediation_hint: "Generate logical document structure tree.".into(),
        can_auto_fix: true,
    });

    // 6. FR-21.10: Page Tab Order for Keyboard Navigation
    let page_ids = doc.page_ids();
    let mut non_structure_tab_pages = Vec::new();

    for (idx, &page_id) in page_ids.iter().enumerate() {
        if let Some(page_dict) = doc.get_object(page_id).and_then(Object::as_dict) {
            let tab_order = page_dict.get_name("Tabs").unwrap_or("");
            if tab_order != "S" {
                non_structure_tab_pages.push(idx + 1);
            }
        }
    }

    let tab_order_passed = non_structure_tab_pages.is_empty();
    rules.push(AccessibilityRule {
        id: "PDF-UA-TabOrder".into(),
        standard: "PDF/UA 7.1 & WCAG 2.4.3".into(),
        category: AccessibilityCategory::PageOrder,
        title: "Page Tab Order Set to Structure (/Tabs /S)".into(),
        status: if tab_order_passed {
            AccessibilityStatus::Passed
        } else {
            AccessibilityStatus::Failed
        },
        description: if tab_order_passed {
            "All pages specify /Tabs /S ensuring keyboard navigation matches document structure."
                .into()
        } else {
            format!(
                "Pages {:?} do not have /Tabs set to Structure (/S).",
                non_structure_tab_pages
            )
        },
        remediation_hint: "Update page dictionaries with /Tabs /S (Structure order).".into(),
        can_auto_fix: true,
    });

    // 7. FR-21.5 & FR-21.8: Figures Alternative Text (skip decorative /Artifact true images)
    let mut missing_alt_images = 0;
    let mut artifact_images = 0;
    let mut total_images = 0;

    for &page_id in &page_ids {
        let Some(xobj_dict) = doc
            .get_object(page_id)
            .and_then(Object::as_dict)
            .and_then(|pd| pd.get("Resources"))
            .and_then(|r| doc.resolve(r))
            .and_then(Object::as_dict)
            .and_then(|rd| rd.get("XObject"))
            .and_then(|x| doc.resolve(x))
            .and_then(Object::as_dict)
        else {
            continue;
        };

        for xobj_ref in xobj_dict.map.values() {
            if let Some(dict) = doc.resolve(xobj_ref).and_then(Object::as_dict) {
                if dict.get_name("Subtype") == Some("Image") {
                    total_images += 1;
                    let is_artifact = dict.get_bool("Artifact") == Some(true);
                    let has_alt = dict
                        .get_str("Alt")
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false);
                    if is_artifact {
                        artifact_images += 1;
                    } else if !has_alt {
                        missing_alt_images += 1;
                    }
                }
            }
        }
    }

    let alt_status = if missing_alt_images == 0 {
        AccessibilityStatus::Passed
    } else {
        AccessibilityStatus::Failed
    };

    rules.push(AccessibilityRule {
        id: "PDF-UA-AltText".into(),
        standard: "PDF/UA 7.3 & WCAG 1.1.1".into(),
        category: AccessibilityCategory::AlternateText,
        title: "Figures & Images Alternative Text".into(),
        status: alt_status,
        description: if total_images == 0 {
            "No image objects detected in document pages.".into()
        } else if missing_alt_images == 0 {
            format!(
                "All {} image object(s) have alternative text or are marked as artifacts ({} artifact(s)).",
                total_images, artifact_images
            )
        } else {
            format!(
                "{} of {} image object(s) lack alternative text descriptions (/Alt) or /Artifact marking.",
                missing_alt_images, total_images
            )
        },
        remediation_hint: "Add /Alt descriptions to all meaningful figures or mark decorative graphics as /Artifact.".into(),
        can_auto_fix: false,
    });

    // 8. FR-21.4: Logical Reading Order Inspection
    rules.push(AccessibilityRule {
        id: "WCAG-2.1-ReadingOrder".into(),
        standard: "WCAG 1.3.2 Meaningful Sequence".into(),
        category: AccessibilityCategory::HeadingsAndStructure,
        title: "Logical Reading Order Verification".into(),
        status: AccessibilityStatus::NeedsManualCheck,
        description: "Verify that multi-column layouts, sidebars, and callouts read sequentially for screen readers.".into(),
        remediation_hint: "Use Reading Order panel to verify block sequence.".into(),
        can_auto_fix: false,
    });

    // 9. FR-21.7: Data Tables Markup
    rules.push(AccessibilityRule {
        id: "PDF-UA-TableStructure".into(),
        standard: "PDF/UA 7.5 & WCAG 1.3.1".into(),
        category: AccessibilityCategory::Tables,
        title: "Table Header & Cell Association".into(),
        status: AccessibilityStatus::NeedsManualCheck,
        description:
            "Verify that tabular content uses /Table, /TR, /TH header cells, and /TD data cells."
                .into(),
        remediation_hint: "Ensure data tables designate column/row header cells (/TH).".into(),
        can_auto_fix: false,
    });

    // 10. WCAG 1.4.3: Color and Contrast
    rules.push(AccessibilityRule {
        id: "WCAG-2.1-Contrast".into(),
        standard: "WCAG 1.4.3 Contrast Minimum".into(),
        category: AccessibilityCategory::ColorAndContrast,
        title: "Color Contrast Ratio (4.5:1 minimum)".into(),
        status: AccessibilityStatus::NeedsManualCheck,
        description: "Verify text and background colors achieve at least 4.5:1 contrast for normal text and 3:1 for large text.".into(),
        remediation_hint: "Inspect color swatches and adjust foreground or background shades as needed.".into(),
        can_auto_fix: false,
    });

    let mut passed_count = 0;
    let mut failed_count = 0;
    let mut manual_check_count = 0;

    for rule in &rules {
        match rule.status {
            AccessibilityStatus::Passed => passed_count += 1,
            AccessibilityStatus::Failed => failed_count += 1,
            AccessibilityStatus::NeedsManualCheck => manual_check_count += 1,
        }
    }

    let is_compliant = failed_count == 0;

    Ok(AccessibilityReport {
        rules,
        passed_count,
        failed_count,
        manual_check_count,
        is_compliant,
    })
}

// ---------------------------------------------------------------------------
// Accessibility Auto-Remediation / Quick Fix Functions (FR-21.3 - FR-21.10)
// ---------------------------------------------------------------------------

/// Sets or updates the document title and viewer preferences, preserving existing indirect keys (FR-21.9).
pub fn fix_document_title(doc: &mut PdfDocument, title: &str) -> Result<()> {
    if title.trim().is_empty() {
        return Err(PdfError::InvalidStructure("Title cannot be empty".into()));
    }

    // 1. Update /Info dictionary
    let info_id = doc.info_id.unwrap_or_else(|| {
        let id = doc.next_object_id();
        doc.info_id = Some(id);
        doc.trailer.insert("Info", id);
        id
    });

    if let Some(dict) = doc.get_object_mut(info_id).and_then(Object::as_dict_mut) {
        dict.insert("Title", PdfString::from_str(title));
    } else {
        let mut dict = PdfDictionary::new();
        dict.insert("Title", PdfString::from_str(title));
        doc.objects.insert(info_id, Object::Dictionary(dict));
    }

    // 2. Set /ViewerPreferences << /DisplayDocTitle true >> without clobbering indirect dicts
    let root_id = doc.root_id;
    let vp_ref = doc
        .catalog()
        .and_then(|c| c.get("ViewerPreferences"))
        .and_then(Object::as_reference);

    if let Some(vp_id) = vp_ref {
        if let Some(vp) = doc.get_object_mut(vp_id).and_then(Object::as_dict_mut) {
            vp.insert("DisplayDocTitle", true);
        } else {
            let mut vp = PdfDictionary::new();
            vp.insert("DisplayDocTitle", true);
            doc.objects.insert(vp_id, Object::Dictionary(vp));
        }
    } else if let Some(catalog) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
        let mut pref_dict = match catalog.get("ViewerPreferences") {
            Some(Object::Dictionary(d)) => d.clone(),
            _ => PdfDictionary::new(),
        };
        pref_dict.insert("DisplayDocTitle", true);
        catalog.insert("ViewerPreferences", pref_dict);
    }

    Ok(())
}

/// Sets the document natural primary language in the Catalog (FR-21.6).
pub fn fix_document_language(doc: &mut PdfDocument, lang: &str) -> Result<()> {
    let clean_lang = lang.trim();
    if clean_lang.is_empty() {
        return Err(PdfError::InvalidStructure(
            "Language code cannot be empty".into(),
        ));
    }

    let root_id = doc.root_id;
    if let Some(catalog) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
        catalog.insert("Lang", PdfString::from_str(clean_lang));
        return Ok(());
    }
    Err(PdfError::InvalidStructure(
        "Missing document root catalog".into(),
    ))
}

/// Sets /Tabs /S (Structure order) on all pages in the document (FR-21.10).
pub fn fix_tab_order_to_structure(doc: &mut PdfDocument) -> Result<usize> {
    let page_ids = doc.page_ids();
    let mut updated_count = 0;

    for page_id in page_ids {
        if let Some(dict) = doc.get_object_mut(page_id).and_then(Object::as_dict_mut) {
            dict.insert("Tabs", PdfName::new("S"));
            updated_count += 1;
        }
    }

    Ok(updated_count)
}

fn build_standard_role_map(existing: Option<&PdfDictionary>) -> PdfDictionary {
    let mut role_map = existing.cloned().unwrap_or_default();
    for &tag in STANDARD_ROLE_MAP_TAGS {
        if !role_map.contains_key(tag) {
            role_map.insert(tag, PdfName::new(tag));
        }
    }
    role_map
}

/// Ensures the document is tagged with `/MarkInfo << /Marked true >>`, `/StructTreeRoot`, and all standard RoleMap entries (FR-21.3).
pub fn fix_ensure_tagged_pdf(doc: &mut PdfDocument) -> Result<()> {
    let root_id = doc.root_id;

    // 1. Set /MarkInfo << /Marked true >> without clobbering indirect dicts
    let mark_ref = doc
        .catalog()
        .and_then(|c| c.get("MarkInfo"))
        .and_then(Object::as_reference);
    if let Some(mid) = mark_ref {
        if let Some(md) = doc.get_object_mut(mid).and_then(Object::as_dict_mut) {
            md.insert("Marked", true);
        } else {
            let mut md = PdfDictionary::new();
            md.insert("Marked", true);
            doc.objects.insert(mid, Object::Dictionary(md));
        }
    } else if let Some(catalog) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
        let mut mark_dict = match catalog.get("MarkInfo") {
            Some(Object::Dictionary(d)) => d.clone(),
            _ => PdfDictionary::new(),
        };
        mark_dict.insert("Marked", true);
        catalog.insert("MarkInfo", mark_dict);
    }

    // 2. Ensure /StructTreeRoot exists as an indirect object with full standard RoleMap
    let struct_entry = doc.catalog().and_then(|c| c.get("StructTreeRoot")).cloned();

    match struct_entry {
        Some(Object::Reference(st_id)) => {
            let rm_ref = doc
                .get_object(st_id)
                .and_then(Object::as_dict)
                .and_then(|d| d.get("RoleMap"))
                .and_then(Object::as_reference);
            if let Some(rm_id) = rm_ref {
                let updated = {
                    let existing = doc.get_object(rm_id).and_then(Object::as_dict);
                    build_standard_role_map(existing)
                };
                doc.objects.insert(rm_id, Object::Dictionary(updated));
            } else if let Some(st) = doc.get_object_mut(st_id).and_then(Object::as_dict_mut) {
                let updated = build_standard_role_map(st.get_dict("RoleMap"));
                st.insert("RoleMap", Object::Dictionary(updated));
            }
        }
        Some(Object::Dictionary(mut st_dict)) => {
            let updated_rm = build_standard_role_map(st_dict.get_dict("RoleMap"));
            st_dict.insert("RoleMap", Object::Dictionary(updated_rm));
            let st_id = doc.next_object_id();
            doc.objects.insert(st_id, Object::Dictionary(st_dict));
            if let Some(catalog) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
                catalog.insert("StructTreeRoot", Object::Reference(st_id));
            }
        }
        _ => {
            let struct_tree_id = doc.next_object_id();
            let mut struct_tree = PdfDictionary::new();
            struct_tree.insert("Type", PdfName::new("StructTreeRoot"));
            struct_tree.insert("RoleMap", build_standard_role_map(None));
            struct_tree.insert("K", Vec::<Object>::new());

            doc.objects
                .insert(struct_tree_id, Object::Dictionary(struct_tree));

            if let Some(catalog) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
                catalog.insert("StructTreeRoot", Object::Reference(struct_tree_id));
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Structure Tree Editing, Reading Order, Alt Text, Language, Table Scope, Artifacts
// ---------------------------------------------------------------------------

fn get_struct_tree_root_id(doc: &PdfDocument) -> Result<ObjectId> {
    doc.catalog()
        .and_then(|c| c.get("StructTreeRoot"))
        .and_then(Object::as_reference)
        .ok_or_else(|| PdfError::InvalidStructure("Missing indirect /StructTreeRoot".into()))
}

/// Adds a structure element (`/Type /StructElem`) under `parent_id` (or `/StructTreeRoot` when `None`) (FR-21.3).
pub fn add_structure_element(
    doc: &mut PdfDocument,
    parent_id: Option<ObjectId>,
    tag: StructureTag,
    alt_text: Option<&str>,
    lang: Option<&str>,
    page_index: Option<usize>,
) -> Result<ObjectId> {
    fix_ensure_tagged_pdf(doc)?;
    let root_tree_id = get_struct_tree_root_id(doc)?;
    let target_parent_id = parent_id.unwrap_or(root_tree_id);

    if doc
        .get_object(target_parent_id)
        .and_then(Object::as_dict)
        .is_none()
    {
        return Err(PdfError::InvalidStructure(
            "Target structure parent object does not exist".into(),
        ));
    }

    let page_ref = if let Some(idx) = page_index {
        let page_ids = doc.page_ids();
        let pid = page_ids.get(idx).copied().ok_or_else(|| {
            PdfError::InvalidStructure(format!("Page index {} out of range", idx))
        })?;
        Some(pid)
    } else {
        None
    };

    let elem_id = doc.next_object_id();
    let mut elem = PdfDictionary::new();
    elem.insert("Type", PdfName::new("StructElem"));
    elem.insert("S", PdfName::new(tag.as_pdf_name()));
    elem.insert("P", Object::Reference(target_parent_id));
    if let Some(alt) = alt_text.filter(|s| !s.trim().is_empty()) {
        elem.insert("Alt", PdfString::from_str(alt));
    }
    if let Some(l) = lang.filter(|s| !s.trim().is_empty()) {
        elem.insert("Lang", PdfString::from_str(l));
    }
    if let Some(pid) = page_ref {
        elem.insert("Pg", Object::Reference(pid));
    }
    doc.objects.insert(elem_id, Object::Dictionary(elem));

    if let Some(parent_dict) = doc
        .get_object_mut(target_parent_id)
        .and_then(Object::as_dict_mut)
    {
        let mut kids = match parent_dict.remove("K") {
            Some(Object::Array(arr)) => arr,
            Some(single) => vec![single],
            None => Vec::new(),
        };
        kids.push(Object::Reference(elem_id));
        parent_dict.insert("K", Object::Array(kids));
    }

    Ok(elem_id)
}

fn extract_table_attrs(
    doc: &PdfDocument,
    dict: &PdfDictionary,
) -> (Option<TableScope>, Option<String>) {
    let mut scope = None;
    let mut summary = None;

    let inspect_attr =
        |ad: &PdfDictionary, scope: &mut Option<TableScope>, summary: &mut Option<String>| {
            if let Some(s) = ad.get_name("Scope").and_then(TableScope::from_pdf_name) {
                *scope = Some(s);
            }
            if let Some(sum) = ad.get_str("Summary") {
                *summary = Some(sum);
            }
        };

    if let Some(a_obj) = dict.get("A") {
        match doc.resolve(a_obj) {
            Some(Object::Dictionary(ad)) => inspect_attr(ad, &mut scope, &mut summary),
            Some(Object::Array(arr)) => {
                for item in arr {
                    if let Some(ad) = doc.resolve(item).and_then(Object::as_dict) {
                        inspect_attr(ad, &mut scope, &mut summary);
                    }
                }
            }
            _ => {}
        }
    }

    (scope, summary)
}

fn collect_struct_node(
    doc: &PdfDocument,
    id: ObjectId,
    visited: &mut HashSet<ObjectId>,
) -> Option<StructElementInfo> {
    if !visited.insert(id) {
        return None;
    }
    let dict = doc.get_object(id).and_then(Object::as_dict)?;
    let tag_name = dict.get_name("S")?;
    let (scope, summary) = extract_table_attrs(doc, dict);

    let mut children = Vec::new();
    if let Some(k_obj) = dict.get("K") {
        match k_obj {
            Object::Reference(child_id) => {
                if let Some(node) = collect_struct_node(doc, *child_id, visited) {
                    children.push(node);
                }
            }
            Object::Array(arr) => {
                for item in arr {
                    if let Some(child_id) = item.as_reference() {
                        if let Some(node) = collect_struct_node(doc, child_id, visited) {
                            children.push(node);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    Some(StructElementInfo {
        id,
        tag: StructureTag::from_pdf_name(tag_name),
        alt: dict.get_str("Alt"),
        lang: dict.get_str("Lang"),
        page_id: dict.get("Pg").and_then(Object::as_reference),
        scope,
        summary,
        children,
    })
}

/// Reads the logical structure tree rooted at `/StructTreeRoot /K` (FR-21.3, FR-21.4).
pub fn get_structure_tree(doc: &PdfDocument) -> Result<Vec<StructElementInfo>> {
    let Some(root_obj) = doc.catalog().and_then(|c| c.get("StructTreeRoot")) else {
        return Ok(Vec::new());
    };
    let Some(root_dict) = doc.resolve(root_obj).and_then(Object::as_dict) else {
        return Ok(Vec::new());
    };

    let mut visited = HashSet::new();
    let mut nodes = Vec::new();
    if let Some(k_obj) = root_dict.get("K") {
        match k_obj {
            Object::Reference(id) => {
                if let Some(node) = collect_struct_node(doc, *id, &mut visited) {
                    nodes.push(node);
                }
            }
            Object::Array(arr) => {
                for item in arr {
                    if let Some(id) = item.as_reference() {
                        if let Some(node) = collect_struct_node(doc, id, &mut visited) {
                            nodes.push(node);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(nodes)
}

/// Reorders indirect structure children under `parent_id` (or `/StructTreeRoot` when `None`) for Reading Order (FR-21.4).
pub fn reorder_structure_children(
    doc: &mut PdfDocument,
    parent_id: Option<ObjectId>,
    new_order: &[ObjectId],
) -> Result<()> {
    let target_parent_id = match parent_id {
        Some(id) => id,
        None => get_struct_tree_root_id(doc)?,
    };

    let existing_items: Vec<Object> = {
        let parent_dict = doc
            .get_object(target_parent_id)
            .and_then(Object::as_dict)
            .ok_or_else(|| {
                PdfError::InvalidStructure("Target structure parent not found".into())
            })?;
        match parent_dict.get("K") {
            Some(Object::Array(arr)) => arr.clone(),
            Some(single) => vec![single.clone()],
            None => Vec::new(),
        }
    };

    let existing_refs: HashSet<ObjectId> = existing_items
        .iter()
        .filter_map(Object::as_reference)
        .collect();
    let mut seen_new = HashSet::new();
    for &id in new_order {
        if !seen_new.insert(id) {
            return Err(PdfError::InvalidStructure(
                "Duplicate ObjectId in new reading order".into(),
            ));
        }
        if !existing_refs.contains(&id) {
            return Err(PdfError::InvalidStructure(format!(
                "Object {} {} R is not a child of target parent",
                id.number, id.generation
            )));
        }
    }
    if seen_new.len() != existing_refs.len() {
        return Err(PdfError::InvalidStructure(
            "New reading order must include every existing child structure element".into(),
        ));
    }

    let mut reordered: Vec<Object> = new_order.iter().copied().map(Object::Reference).collect();
    for item in existing_items {
        if !matches!(item, Object::Reference(_)) {
            reordered.push(item);
        }
    }

    if let Some(parent_dict) = doc
        .get_object_mut(target_parent_id)
        .and_then(Object::as_dict_mut)
    {
        parent_dict.insert("K", Object::Array(reordered));
    }

    Ok(())
}

/// Sets `/Alt` alternative text description on an Image XObject (FR-21.5).
pub fn set_figure_alt_text(doc: &mut PdfDocument, xobj_id: ObjectId, alt_text: &str) -> Result<()> {
    let clean = alt_text.trim();
    if clean.is_empty() {
        return Err(PdfError::InvalidStructure(
            "Alternative text cannot be empty; use mark_image_as_artifact for decorative images"
                .into(),
        ));
    }

    let dict = doc
        .get_object_mut(xobj_id)
        .and_then(Object::as_dict_mut)
        .ok_or_else(|| PdfError::InvalidStructure("Image XObject not found".into()))?;
    if dict.get_name("Subtype") != Some("Image") {
        return Err(PdfError::InvalidStructure(
            "Target object is not an Image XObject".into(),
        ));
    }
    dict.insert("Alt", PdfString::from_str(clean));
    dict.remove("Artifact");
    Ok(())
}

/// Sets a per-element `/Lang` override on a structure element (`/StructElem`) (FR-21.6).
pub fn set_element_language(doc: &mut PdfDocument, elem_id: ObjectId, lang: &str) -> Result<()> {
    let clean = lang.trim();
    if clean.is_empty() {
        return Err(PdfError::InvalidStructure(
            "Element language code cannot be empty".into(),
        ));
    }

    let dict = doc
        .get_object_mut(elem_id)
        .and_then(Object::as_dict_mut)
        .ok_or_else(|| PdfError::InvalidStructure("Structure element not found".into()))?;
    if dict.get_name("S").is_none() {
        return Err(PdfError::InvalidStructure(
            "Target object is not a structure element".into(),
        ));
    }
    dict.insert("Lang", PdfString::from_str(clean));
    Ok(())
}

/// Sets ISO 32000-1 Table 349 header attributes (`/O /Table`, `/Scope`, optional `/Summary`) on a structure element (FR-21.7).
pub fn set_table_header_attributes(
    doc: &mut PdfDocument,
    th_elem_id: ObjectId,
    scope: TableScope,
    summary: Option<&str>,
) -> Result<()> {
    let dict = doc
        .get_object_mut(th_elem_id)
        .and_then(Object::as_dict_mut)
        .ok_or_else(|| PdfError::InvalidStructure("Table header element not found".into()))?;
    if dict.get_name("S").is_none() {
        return Err(PdfError::InvalidStructure(
            "Target object is not a structure element".into(),
        ));
    }

    let mut table_attr = PdfDictionary::new();
    table_attr.insert("O", PdfName::new("Table"));
    table_attr.insert("Scope", PdfName::new(scope.as_pdf_name()));
    if let Some(sum) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        table_attr.insert("Summary", PdfString::from_str(sum));
    }

    match dict.remove("A") {
        Some(Object::Array(mut arr)) => {
            let mut replaced = false;
            for item in &mut arr {
                if let Some(existing) = item.as_dict_mut() {
                    if existing.get_name("O") == Some("Table") {
                        *existing = table_attr.clone();
                        replaced = true;
                        break;
                    }
                }
            }
            if !replaced {
                arr.push(Object::Dictionary(table_attr));
            }
            dict.insert("A", Object::Array(arr));
        }
        Some(Object::Dictionary(existing)) => {
            if existing.get_name("O") == Some("Table") {
                dict.insert("A", Object::Dictionary(table_attr));
            } else {
                dict.insert(
                    "A",
                    Object::Array(vec![
                        Object::Dictionary(existing),
                        Object::Dictionary(table_attr),
                    ]),
                );
            }
        }
        _ => {
            dict.insert("A", Object::Dictionary(table_attr));
        }
    }

    Ok(())
}

/// Marks a decorative Image XObject on `page_index` as `/Artifact true`, removing it from alt-text failures (FR-21.8).
pub fn mark_image_as_artifact(
    doc: &mut PdfDocument,
    page_index: usize,
    xobj_name: &str,
) -> Result<()> {
    let key = xobj_name.strip_prefix('/').unwrap_or(xobj_name);
    let page_ids = doc.page_ids();
    let page_id = page_ids.get(page_index).copied().ok_or_else(|| {
        PdfError::InvalidStructure(format!("Page index {} out of range", page_index))
    })?;

    let target_id = doc
        .get_object(page_id)
        .and_then(Object::as_dict)
        .and_then(|pd| pd.get("Resources"))
        .and_then(|r| doc.resolve(r))
        .and_then(Object::as_dict)
        .and_then(|rd| rd.get("XObject"))
        .and_then(|x| doc.resolve(x))
        .and_then(Object::as_dict)
        .and_then(|xd| xd.get(key))
        .and_then(Object::as_reference)
        .ok_or_else(|| {
            PdfError::InvalidStructure(format!(
                "Image XObject '{}' not found on page {}",
                key,
                page_index + 1
            ))
        })?;

    let dict = doc
        .get_object_mut(target_id)
        .and_then(Object::as_dict_mut)
        .ok_or_else(|| PdfError::InvalidStructure("Image XObject not found".into()))?;
    if dict.get_name("Subtype") != Some("Image") {
        return Err(PdfError::InvalidStructure(format!(
            "XObject '{}' is not an Image",
            key
        )));
    }
    dict.insert("Artifact", Object::Boolean(true));
    dict.remove("Alt");
    Ok(())
}

/// Applies all standard automatic accessibility remediations in a single invocation (FR-21.1 - FR-21.10).
pub fn remediate_all_automatic(
    doc: &mut PdfDocument,
    default_title: &str,
    default_lang: &str,
) -> Result<AccessibilityReport> {
    // 1. Ensure title and display preference
    let current_info = doc
        .info_id
        .and_then(|id| doc.get_object(id))
        .and_then(Object::as_dict);
    let title_to_use = current_info
        .and_then(|d| d.get_str("Title"))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_title.to_string());

    fix_document_title(doc, &title_to_use)?;

    // 2. Ensure natural language
    let current_lang = doc.catalog().and_then(|c| c.get_str("Lang"));
    let lang_to_use = current_lang
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_lang.to_string());

    fix_document_language(doc, &lang_to_use)?;

    // 3. Set tab order to Structure (/Tabs /S)
    fix_tab_order_to_structure(doc)?;

    // 4. Ensure Marked and StructTreeRoot
    fix_ensure_tagged_pdf(doc)?;

    // 5. Re-audit and return updated status
    audit_accessibility(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::object::PdfStream;

    #[test]
    fn test_accessibility_audit_and_auto_remediation() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        // Initially untagged, missing title and language
        let report_initial = audit_accessibility(&doc).expect("audit initial");
        assert!(!report_initial.is_compliant);
        assert!(report_initial.failed_count > 0);

        // Apply one-click full remediation
        let report_remediated =
            remediate_all_automatic(&mut doc, "Accessible Test Report", "en-US")
                .expect("remediate all");

        assert_eq!(report_remediated.failed_count, 0);
        assert!(report_remediated.is_compliant);
        assert!(report_remediated.passed_count >= 5);

        // Verify document attributes were written accurately
        let catalog = doc.catalog().expect("catalog");
        assert_eq!(catalog.get_str("Lang").as_deref(), Some("en-US"));
        assert!(catalog.get("StructTreeRoot").is_some());
        assert!(catalog.get("MarkInfo").is_some());

        // Verify all 28 standard PDF/UA RoleMap entries
        let st_dict = catalog
            .get("StructTreeRoot")
            .and_then(|s| doc.resolve(s))
            .and_then(Object::as_dict)
            .expect("StructTreeRoot");
        let rm = st_dict.get_dict("RoleMap").expect("RoleMap");
        for &tag in STANDARD_ROLE_MAP_TAGS {
            assert_eq!(rm.get_name(tag), Some(tag), "missing RoleMap entry {}", tag);
        }

        // Verify page tabs
        let page_id = doc.page_ids()[0];
        let page_dict = doc
            .get_object(page_id)
            .and_then(Object::as_dict)
            .expect("page dict");
        assert_eq!(page_dict.get_name("Tabs"), Some("S"));
    }

    #[test]
    fn test_preserves_indirect_markinfo_and_viewer_preferences() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let vp_id = doc.next_object_id();
        let mut vp = PdfDictionary::new();
        vp.insert("HideToolbar", Object::Boolean(true));
        doc.objects.insert(vp_id, Object::Dictionary(vp));

        let mi_id = doc.next_object_id();
        let mut mi = PdfDictionary::new();
        mi.insert("Suspects", Object::Boolean(false));
        doc.objects.insert(mi_id, Object::Dictionary(mi));

        let root_id = doc.root_id;
        let cat = doc
            .get_object_mut(root_id)
            .and_then(Object::as_dict_mut)
            .unwrap();
        cat.insert("ViewerPreferences", Object::Reference(vp_id));
        cat.insert("MarkInfo", Object::Reference(mi_id));

        fix_document_title(&mut doc, "Preserved Prefs").expect("fix title");
        fix_ensure_tagged_pdf(&mut doc).expect("fix tagged");

        let vp_after = doc.get_object(vp_id).and_then(Object::as_dict).unwrap();
        assert_eq!(vp_after.get_bool("HideToolbar"), Some(true));
        assert_eq!(vp_after.get_bool("DisplayDocTitle"), Some(true));

        let mi_after = doc.get_object(mi_id).and_then(Object::as_dict).unwrap();
        assert_eq!(mi_after.get_bool("Suspects"), Some(false));
        assert_eq!(mi_after.get_bool("Marked"), Some(true));
    }

    #[test]
    fn test_structure_tree_crud_reorder_lang_table_and_artifacts() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let doc_elem =
            add_structure_element(&mut doc, None, StructureTag::Document, None, None, Some(0))
                .expect("add Document");
        let p_elem = add_structure_element(
            &mut doc,
            Some(doc_elem),
            StructureTag::P,
            None,
            Some("en-US"),
            Some(0),
        )
        .expect("add P");
        let h1_elem = add_structure_element(
            &mut doc,
            Some(doc_elem),
            StructureTag::H1,
            None,
            None,
            Some(0),
        )
        .expect("add H1");
        let th_elem = add_structure_element(
            &mut doc,
            Some(doc_elem),
            StructureTag::TH,
            None,
            None,
            Some(0),
        )
        .expect("add TH");

        // Reorder reading order so H1 precedes P
        reorder_structure_children(&mut doc, Some(doc_elem), &[h1_elem, p_elem, th_elem])
            .expect("reorder");
        set_element_language(&mut doc, h1_elem, "fr-FR").expect("set element lang");
        set_table_header_attributes(
            &mut doc,
            th_elem,
            TableScope::Column,
            Some("Quarterly Revenue"),
        )
        .expect("table header attrs");

        let tree = get_structure_tree(&doc).expect("get tree");
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].tag, StructureTag::Document);
        let kids = &tree[0].children;
        assert_eq!(kids.len(), 3);
        assert_eq!(kids[0].tag, StructureTag::H1);
        assert_eq!(kids[0].lang.as_deref(), Some("fr-FR"));
        assert_eq!(kids[1].tag, StructureTag::P);
        assert_eq!(kids[2].scope, Some(TableScope::Column));
        assert_eq!(kids[2].summary.as_deref(), Some("Quarterly Revenue"));

        // Duplicate ID rejected
        assert!(
            reorder_structure_children(&mut doc, Some(doc_elem), &[h1_elem, h1_elem, th_elem])
                .is_err()
        );

        // Attach two images: one with alt text, one decorative artifact
        let img1_id = doc.next_object_id();
        let mut im_dict = PdfDictionary::new();
        im_dict.insert("Type", PdfName::new("XObject"));
        im_dict.insert("Subtype", PdfName::new("Image"));
        im_dict.insert("Width", Object::Integer(1));
        im_dict.insert("Height", Object::Integer(1));
        doc.objects.insert(
            img1_id,
            Object::Stream(PdfStream::with_plain_data(im_dict.clone(), vec![0, 0, 0])),
        );
        let img2_id = doc.next_object_id();
        doc.objects.insert(
            img2_id,
            Object::Stream(PdfStream::with_plain_data(im_dict, vec![255, 255, 255])),
        );
        let mut xobjs = PdfDictionary::new();
        xobjs.insert("Im1", Object::Reference(img1_id));
        xobjs.insert("Im2", Object::Reference(img2_id));
        let mut res = PdfDictionary::new();
        res.insert("XObject", Object::Dictionary(xobjs));
        let page_id = doc.page_ids()[0];
        doc.get_object_mut(page_id)
            .and_then(Object::as_dict_mut)
            .unwrap()
            .insert("Resources", Object::Dictionary(res));

        // Before setting alt/artifact, PDF-UA-AltText fails
        let before = audit_accessibility(&doc).unwrap();
        assert!(before
            .rules
            .iter()
            .any(|r| r.id == "PDF-UA-AltText" && r.status == AccessibilityStatus::Failed));

        set_figure_alt_text(&mut doc, img1_id, "Company logo").expect("set alt");
        mark_image_as_artifact(&mut doc, 0, "Im2").expect("mark artifact");

        let after = audit_accessibility(&doc).unwrap();
        let alt_rule = after
            .rules
            .iter()
            .find(|r| r.id == "PDF-UA-AltText")
            .unwrap();
        assert_eq!(alt_rule.status, AccessibilityStatus::Passed);
        assert!(alt_rule.description.contains("1 artifact"));
    }
}
